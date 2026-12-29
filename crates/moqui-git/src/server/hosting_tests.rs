/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! Hosting through Moqui against the git command line, on the in-memory database with the framework's services and
//! gitECA rules: branch rules refusing pushes, an archived repository, the tree, refs, compare and the four merge
//! methods (a conflict refused and listed), merge requests through reviews, checks and a moved source, webhooks
//! signed and retried, and commit statuses over REST with an access token. Each test is skipped when git is not
//! installed.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use moqui_lib::object::{to_plain_string, Value};

use super::tests::{
    create, define, fixture_in, fixture_with, git_available, git_in, git_ok, head_of, http_server, settled, url_with,
    user, write_file, Fixture, READER, WRITER,
};
use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityValue;

/// Every entity for both test users, as a screen's inherited authorization gives them; the repository rights stay
/// AT_GIT_REPOSITORY's.
pub(crate) fn grant_entities(fixture: &Fixture) {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    create(
        &fixture.entity,
        "moqui.security.ArtifactGroup",
        &[("artifactGroupId", "ENTITY_ALL")],
    );
    create(
        &fixture.entity,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", "ENTITY_ALL"),
            ("artifactName", ".*"),
            ("artifactTypeEnumId", "AT_ENTITY"),
            ("nameIsPattern", "Y"),
            ("inheritAuthz", "Y"),
        ],
    );
    for group in ["GIT_WRITERS", "GIT_READERS"] {
        create(
            &fixture.entity,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", &format!("ENT_{group}")),
                ("userGroupId", group),
                ("artifactGroupId", "ENTITY_ALL"),
                ("authzTypeEnumId", "AUTHZT_ALWAYS"),
                ("authzActionEnumId", "AUTHZA_ALL"),
            ],
        );
    }
}

/// The framework's own gitECA rules (`service/Git.gitecas.xml`), which a test factory without components does not
/// load: merge requests follow their branches, webhooks follow pushes. Not the report definitions' pull: a test factory
/// registers no report services, so it would fail on every push.
pub(crate) fn framework_rules(fixture: &Fixture) {
    framework_rules_with(fixture, "");
}

/// [`framework_rules`] with more rules (`extra`, `giteca` elements) beside them.
pub(crate) fn framework_rules_with(fixture: &Fixture, extra: &str) {
    let mut xml =
        std::fs::read_to_string(moqui_core::context::framework_dir().join("service/Git.gitecas.xml")).unwrap();
    let id = xml
        .find(r#"id="FrameworkPullDefinitionGitSyncs""#)
        .expect("Git.gitecas.xml has the report pull rule");
    let start = xml[..id]
        .rfind("<giteca ")
        .expect("the rule's element starts before its id");
    let end = id + xml[id..].find("</giteca>").expect("the rule's element ends") + "</giteca>".len();
    xml.replace_range(start..end, "");
    let close = xml.rfind("</gitecas>").expect("Git.gitecas.xml ends its rules");
    xml.insert_str(close, extra);
    moqui_core::service::git_eca::install(fixture.context.factory(), &xml);
}

/// Call a service as `user`: its result and the errors it left.
pub(crate) fn call(
    fixture: &Fixture,
    user: &str,
    name: &str,
    parameters: &[(&str, Value)],
) -> (BTreeMap<String, Value>, String) {
    let _entered = fixture.context.enter();
    moqui_core::user::internal_login_user(user).unwrap();
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let result = moqui_core::service::sync(name, &parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors_text().join("\n");
        ec.message().clear();
        text
    })
    .unwrap_or_default();
    moqui_core::user::logout().unwrap();
    match result {
        Ok(out) => (out, errors),
        Err(err) => (BTreeMap::new(), format!("{errors}\n{err}")),
    }
}

/// Call a service as `user`: the errors it left, and whether one is a fault (a 500 a client retries) rather than a
/// refusal (MD5-5).
fn call_classed(fixture: &Fixture, user: &str, name: &str, parameters: &[(&str, Value)]) -> (String, bool) {
    let _entered = fixture.context.enter();
    moqui_core::user::internal_login_user(user).unwrap();
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let result = moqui_core::service::sync(name, &parameters);
    let (errors, fault) = ExecutionContext::with_current(|ec| {
        let errors = ec.message().errors_text().join("\n");
        let fault = ec.message().has_fault();
        ec.message().clear();
        (errors, fault)
    })
    .unwrap_or_default();
    moqui_core::user::logout().unwrap();
    match result {
        Ok(_) => (errors, fault),
        Err(err) => (format!("{errors}\n{err}"), true),
    }
}

pub(crate) fn ok(fixture: &Fixture, user: &str, name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let (out, errors) = call(fixture, user, name, parameters);
    assert!(errors.trim().is_empty(), "{name}: {errors}");
    out
}

/// A second user with every repository action, beside the fixture's writer and reader.
const APPROVER: &str = "git.approver";

/// Set a reviewer's row of a merge request straight in the database (an approval left from before F132, or of a user
/// who has since lost the push right).
fn set_review(fixture: &Fixture, mr_id: &str, user: &str, status: &str) {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mr = fixture
        .entity
        .find("moqui.resource.GitMergeRequest")
        .unwrap()
        .eq("mergeRequestId", s(mr_id))
        .one()
        .unwrap()
        .unwrap();
    let mut row = fixture
        .entity
        .find("moqui.resource.GitMergeRequestReviewer")
        .unwrap()
        .eq("mergeRequestId", s(mr_id))
        .eq("userId", s(user))
        .one()
        .unwrap()
        .unwrap();
    row.set("statusId", s(status));
    row.set(
        "reviewedCommitId",
        mr.get("headCommitId").cloned().unwrap_or(Value::Null),
    );
    row.update(&fixture.entity).unwrap();
}

pub(crate) fn s(text: &str) -> Value {
    Value::string(text)
}

pub(crate) fn get<'a>(out: &'a BTreeMap<String, Value>, key: &str) -> &'a str {
    out.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub(crate) fn list<'a>(out: &'a BTreeMap<String, Value>, key: &str) -> &'a [Value] {
    match out.get(key) {
        Some(Value::List(items)) => items,
        _ => &[],
    }
}

pub(crate) fn entry<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Map(entries) => entries.get(key).unwrap_or(&Value::Null),
        _ => &Value::Null,
    }
}

pub(crate) fn text_of(value: &Value) -> String {
    to_plain_string(value)
}

/// How many refused uses of `repository` by `user` are recorded.
pub(crate) fn refusals(fixture: &Fixture, repository: &str, user: &str) -> i64 {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    fixture
        .entity
        .find("moqui.security.ArtifactAuthzFailure")
        .unwrap()
        .eq("artifactName", s(repository))
        .eq("userId", s(user))
        .count()
        .unwrap()
}

fn row(fixture: &Fixture, entity: &str, field: &str, id: &str) -> EntityValue {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    fixture
        .entity
        .find(entity)
        .unwrap()
        .eq(field, Value::string(id))
        .one()
        .unwrap()
        .unwrap_or_else(|| panic!("no {entity} {id}"))
}

fn field(row: &EntityValue, name: &str) -> String {
    row.get(name).map(to_plain_string).unwrap_or_default()
}

/// A clone of a repository with one commit on main, pushed.
pub(crate) struct Work {
    pub(crate) dir: std::path::PathBuf,
    pub(crate) home: std::path::PathBuf,
}

impl Work {
    pub(crate) fn clone(fixture: &Fixture, base: &str, id: &str, user: &str) -> Self {
        let home = fixture.dir.join(format!("home-{id}-{user}"));
        std::fs::create_dir_all(&home).unwrap();
        let dir = fixture.dir.join(format!("work-{id}-{user}"));
        git_ok(
            &fixture.dir,
            &home,
            &["clone", &url_with(base, user, id), &dir.to_string_lossy()],
        );
        Self { dir, home }
    }

    pub(crate) fn commit(&self, files: &[(&str, &str)], message: &str) -> String {
        for (name, text) in files {
            write_file(&self.dir, name, text);
        }
        git_ok(&self.dir, &self.home, &["add", "."]);
        git_ok(&self.dir, &self.home, &["commit", "-m", message]);
        self.head()
    }

    pub(crate) fn head(&self) -> String {
        git_ok(&self.dir, &self.home, &["rev-parse", "HEAD"]).trim().to_string()
    }

    pub(crate) fn run(&self, args: &[&str]) -> (bool, String) {
        git_in(&self.dir, &self.home, args)
    }

    pub(crate) fn ok(&self, args: &[&str]) -> String {
        git_ok(&self.dir, &self.home, args)
    }
}

const BASE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";

#[test]
fn branch_rules_refuse_pushes_and_an_archived_repository_refuses_all() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture_in("hosting-rules", moqui_core::context::framework_dir());
    grant_entities(&fixture);
    define(&fixture, "guarded", "db");
    let base = http_server(fixture.context.factory());
    let work = Work::clone(&fixture, &base, "guarded", WRITER);
    work.commit(&[("a.txt", BASE)], "First");
    work.ok(&["push", "origin", "main"]);

    // main changes only through a merge request; release branches are neither forced nor deleted
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[
            ("repositoryId", s("guarded")),
            ("refPattern", s("main")),
            ("requireMergeRequest", s("Y")),
        ],
    );
    let release = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[("repositoryId", s("guarded")), ("refPattern", s("release/*"))],
    );
    let (_, errors) = call(
        &fixture,
        READER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[("repositoryId", s("guarded")), ("refPattern", s("*"))],
    );
    assert!(errors.contains("may not change the branch rules"), "{errors}");

    work.commit(&[("a.txt", &BASE.replace("one", "ONE"))], "Direct to main");
    let (pushed, out) = work.run(&["push", "origin", "main"]);
    assert!(
        !pushed && out.contains("protected branch: main changes through a merge request"),
        "{out}"
    );
    let main = head_of(&fixture, "guarded", "refs/heads/main");
    work.ok(&["push", "origin", "HEAD:refs/heads/topic"]);
    work.ok(&["push", "origin", "HEAD~1:refs/heads/release/1"]);
    work.ok(&["push", "origin", "HEAD:refs/heads/release/1"]);
    work.ok(&["commit", "--amend", "-m", "Rewritten"]);
    let (pushed, out) = work.run(&["push", "--force", "origin", "HEAD:refs/heads/release/1"]);
    assert!(!pushed && out.contains("may not be force-pushed"), "{out}");
    let (pushed, out) = work.run(&["push", "origin", "--delete", "release/1"]);
    assert!(!pushed && out.contains("may not be deleted"), "{out}");
    // the services keep the same rules
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.delete#GitRef",
        &[("repositoryId", s("guarded")), ("refName", s("release/1"))],
    );
    assert!(errors.contains("may not be deleted"), "{errors}");
    assert_eq!(head_of(&fixture, "guarded", "refs/heads/main"), main);

    // the release rule allows deletes now; the writers may push to main directly
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[
            ("branchRuleId", s(get(&release, "branchRuleId"))),
            ("repositoryId", s("guarded")),
            ("refPattern", s("release/*")),
            ("allowDelete", s("Y")),
        ],
    );
    work.ok(&["push", "origin", "--delete", "release/1"]);
    let rules = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitBranchRules",
        &[("repositoryId", s("guarded"))],
    );
    let main_rule = list(&rules, "ruleList")
        .iter()
        .find(|rule| text_of(entry(rule, "refPattern")) == "main")
        .map(|rule| text_of(entry(rule, "branchRuleId")))
        .unwrap();
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[
            ("branchRuleId", s(&main_rule)),
            ("repositoryId", s("guarded")),
            ("refPattern", s("main")),
            ("requireMergeRequest", s("Y")),
            ("pushUserGroupId", s("GIT_WRITERS")),
        ],
    );
    work.ok(&["push", "--force", "origin", "HEAD:refs/heads/topic"]);
    work.ok(&["pull", "--rebase", "origin", "main"]);
    let (pushed, out) = work.run(&["push", "origin", "HEAD:main"]);
    assert!(pushed, "a member of the push group pushes to main: {out}");

    // archived: no push, no ref write; open again, it takes both
    let archived = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.archive#GitRepository",
        &[("repositoryId", s("guarded"))],
    );
    assert_eq!(text_of(archived.get("closedMergeRequestCount").unwrap()), "0");
    work.commit(&[("b.txt", "b\n")], "After the archive");
    let (pushed, out) = work.run(&["push", "origin", "HEAD:refs/heads/topic"]);
    assert!(!pushed && out.contains("403"), "{out}");
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.create#GitRef",
        &[("repositoryId", s("guarded")), ("refName", s("late"))],
    );
    assert!(errors.contains("archived"), "{errors}");
    let listed = ok(&fixture, READER, "org.moqui.git.GitServices.find#GitRepositories", &[]);
    assert!(
        list(&listed, "repositoryList").is_empty(),
        "an archived repository is left out"
    );
    let listed = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.find#GitRepositories",
        &[("includeArchived", Value::Bool(true))],
    );
    assert_eq!(list(&listed, "repositoryList").len(), 1);
    // the remote URL only to who may change it, with no credential in it (SEC-GIT-16)
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        fixture
            .entity
            .find(crate::GIT_REPOSITORY)
            .unwrap()
            .eq("repositoryId", s("guarded"))
            .update_all([(
                "remoteUrl".to_string(),
                s("https://bot:t0ken@git.internal.example/app.git"),
            )])
            .unwrap();
    }
    let remote_of = |user: &str| {
        let listed = ok(
            &fixture,
            user,
            "org.moqui.git.GitServices.find#GitRepositories",
            &[("includeArchived", Value::Bool(true))],
        );
        text_of(entry(&list(&listed, "repositoryList")[0], "remoteUrl"))
    };
    assert_eq!(remote_of(READER), "");
    assert_eq!(remote_of(WRITER), "https://git.internal.example/app.git");
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.unarchive#GitRepository",
        &[("repositoryId", s("guarded"))],
    );
    work.ok(&["push", "origin", "HEAD:refs/heads/topic"]);
    settled(&fixture);
}

#[test]
fn the_tree_refs_compare_and_merge_methods_through_services() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture_in("hosting-merge", moqui_core::context::framework_dir());
    grant_entities(&fixture);
    framework_rules(&fixture);
    define(&fixture, "code", "db");
    let base = http_server(fixture.context.factory());
    let work = Work::clone(&fixture, &base, "code", WRITER);
    work.commit(&[("a.txt", BASE), ("dir/b.txt", "b\n")], "First");
    let second = work.commit(&[("dir/c.txt", "c\n")], "Second");
    work.ok(&["push", "origin", "main"]);

    // the tree: directories first, each entry with its last commit
    let tree = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitTree",
        &[("repositoryId", s("code"))],
    );
    let names: Vec<String> = list(&tree, "entryList")
        .iter()
        .map(|e| text_of(entry(e, "name")))
        .collect();
    assert_eq!(names, ["dir", "a.txt"]);
    let dir_last = text_of(entry(entry(&list(&tree, "entryList")[0], "lastCommit"), "commitId"));
    assert_eq!(dir_last, second, "dir changed last in the second commit");
    let file_last = text_of(entry(entry(&list(&tree, "entryList")[1], "lastCommit"), "summary"));
    assert_eq!(file_last, "First");
    assert_eq!(get(&tree, "branch"), "main");
    let sub = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitTree",
        &[
            ("repositoryId", s("code")),
            ("path", s("dir")),
            ("revision", s(&second[..12])),
        ],
    );
    assert_eq!(list(&sub, "entryList").len(), 2);
    // a revision expression: the commit before the head had only dir/b.txt, and it names a commit, not a branch
    for revision in ["main~1", "refs/heads/main~1"] {
        let before = ok(
            &fixture,
            READER,
            "org.moqui.git.GitServices.get#GitTree",
            &[
                ("repositoryId", s("code")),
                ("path", s("dir")),
                ("revision", s(revision)),
            ],
        );
        assert_eq!(list(&before, "entryList").len(), 1, "{before:?}");
        assert_eq!(get(&before, "branch"), "", "{revision}: {before:?}");
    }

    // refs: the reader may not make one; a branch and an annotated tag
    let (_, errors) = call(
        &fixture,
        READER,
        "org.moqui.git.GitServices.create#GitRef",
        &[("repositoryId", s("code")), ("refName", s("feature"))],
    );
    assert!(errors.contains("may not create"), "{errors}");
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.create#GitRef",
        &[("repositoryId", s("code")), ("refName", s("feature"))],
    );
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.create#GitRef",
        &[
            ("repositoryId", s("code")),
            ("refName", s("v1")),
            ("refType", s("tag")),
            ("message", s("Version one")),
        ],
    );
    let tags = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitRefs",
        &[("repositoryId", s("code")), ("refType", s("tag"))],
    );
    assert_eq!(list(&tags, "refList").len(), 1);
    assert_eq!(entry(&list(&tags, "refList")[0], "annotated"), &Value::Bool(true));

    // A ref made in a transaction that holds the repository row (a service that updated it, as a commit does) is
    // recorded in that transaction. Recorded in a new one, the insert's foreign key check waited on the caller's lock
    // on this same thread until the lock wait timeout (InnoDB's shared lock on the parent row, here key share against
    // FOR UPDATE), and the update was lost.
    {
        let _entered = fixture.context.enter();
        let tx = fixture.entity.transactions_for(crate::GIT_REPOSITORY).unwrap();
        let held: Result<(), moqui_lib::error::Error> = tx.run(
            moqui_core::transaction::TransactionAttribute::UseOrBegin,
            Some(std::time::Duration::from_secs(20)),
            || {
                {
                    let _authz = fixture.context.disable_authz();
                    fixture
                        .entity
                        .find(crate::GIT_REPOSITORY)?
                        .eq("repositoryId", s("code"))
                        .for_update(true)
                        .one()?;
                }
                ok(
                    &fixture,
                    WRITER,
                    "org.moqui.git.GitServices.create#GitRef",
                    &[("repositoryId", s("code")), ("refName", s("held"))],
                );
                Ok(())
            },
        );
        held.unwrap();
        let _authz = fixture.context.disable_authz();
        let recorded = fixture
            .entity
            .find("moqui.resource.GitUpdateRef")
            .unwrap()
            .eq("refName", s("refs/heads/held"))
            .list()
            .unwrap();
        assert_eq!(recorded.len(), 1, "the ref write is in the push log");
    }
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.create#GitRef",
        &[("repositoryId", s("code")), ("refName", s("feature"))],
    );
    assert!(errors.contains("already exists"), "{errors}");

    // diverge feature (first line) and main (last line)
    work.ok(&["fetch", "origin"]);
    work.ok(&["checkout", "-b", "feature", "origin/feature"]);
    work.commit(&[("a.txt", &BASE.replace("one", "ONE"))], "Feature: first line");
    work.ok(&["push", "origin", "feature"]);
    work.ok(&["checkout", "main"]);
    work.commit(&[("a.txt", &BASE.replace("seven", "SEVEN"))], "Main: last line");
    work.ok(&["push", "origin", "main"]);

    let compared = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitCompare",
        &[
            ("repositoryId", s("code")),
            ("base", s("main")),
            ("head", s("feature")),
            ("withDiffs", Value::Bool(true)),
            ("checkMergeable", Value::Bool(true)),
        ],
    );
    assert_eq!(text_of(compared.get("aheadBy").unwrap()), "1");
    assert_eq!(text_of(compared.get("behindBy").unwrap()), "1");
    assert_eq!(get(&compared, "mergeBaseId"), second);
    assert_eq!(compared.get("mergeable"), Some(&Value::Bool(true)));
    assert_eq!(compared.get("filesTruncated"), Some(&Value::Bool(false)));
    // the commits alone, for a list of branches
    let counted = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitCompare",
        &[
            ("repositoryId", s("code")),
            ("base", s("main")),
            ("head", s("feature")),
            ("withFiles", Value::Bool(false)),
            // as a page asks for a visitor: the same answer
            ("forVisitor", Value::Bool(true)),
        ],
    );
    assert_eq!(text_of(counted.get("aheadBy").unwrap()), "1");
    assert_eq!(text_of(counted.get("behindBy").unwrap()), "1");
    assert!(list(&counted, "fileList").is_empty());
    let files = list(&compared, "fileList");
    assert_eq!(files.len(), 1);
    assert_eq!(text_of(entry(&files[0], "path")), "a.txt");
    assert!(text_of(entry(&files[0], "html")).contains("moqui-diff"));
    let hunk = &match entry(&files[0], "hunks") {
        Value::List(hunks) => hunks.clone(),
        other => panic!("{other:?}"),
    }[0];
    let lines = match entry(hunk, "lines") {
        Value::List(lines) => lines.clone(),
        other => panic!("{other:?}"),
    };
    assert!(lines
        .iter()
        .any(|line| text_of(entry(line, "text")).contains("ONE") && text_of(entry(line, "newNo")) == "1"));

    // squash: one commit on main with both changes
    let main_before = head_of(&fixture, "code", "refs/heads/main").unwrap();
    let (_, errors) = call(
        &fixture,
        READER,
        "org.moqui.git.GitServices.merge#GitRefs",
        &[
            ("repositoryId", s("code")),
            ("source", s("feature")),
            ("target", s("main")),
        ],
    );
    assert!(errors.contains("may not update"), "{errors}");
    // a source that names no commit and a target that is not a branch are refusals, not faults a client retries
    for (source, target, said) in [
        ("no-such", "main", "names no commit"),
        ("feature", "refs/tags/x", "is not a branch"),
    ] {
        let (errors, fault) = call_classed(
            &fixture,
            WRITER,
            "org.moqui.git.GitServices.merge#GitRefs",
            &[
                ("repositoryId", s("code")),
                ("source", s(source)),
                ("target", s(target)),
            ],
        );
        assert!(errors.contains(said) && !fault, "{errors}");
    }
    let squashed = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.merge#GitRefs",
        &[
            ("repositoryId", s("code")),
            ("source", s("feature")),
            ("target", s("main")),
            ("method", s("GmmSquash")),
            ("message", s("Feature, squashed")),
        ],
    );
    let head = head_of(&fixture, "code", "refs/heads/main").unwrap();
    assert_eq!(get(&squashed, "commitId"), head);
    work.ok(&["fetch", "origin"]);
    assert_eq!(
        work.ok(&["rev-parse", "origin/main^"]).trim(),
        main_before,
        "one parent, the old main"
    );
    let text = work.ok(&["show", "origin/main:a.txt"]);
    assert!(
        text.starts_with("ONE\n") && text.trim_end().ends_with("SEVEN"),
        "{text}"
    );

    // a conflict: refused, and a trial merge lists the paths
    work.ok(&["checkout", "-b", "clash", "origin/main"]);
    work.commit(
        &[(
            "a.txt",
            &BASE
                .replace("one", "ONE")
                .replace("seven", "SEVEN")
                .replace("four", "four, clash"),
        )],
        "Clash",
    );
    work.ok(&["push", "origin", "clash"]);
    work.ok(&["checkout", "main"]);
    work.ok(&["reset", "--hard", "origin/main"]);
    work.commit(
        &[(
            "a.txt",
            &BASE
                .replace("one", "ONE")
                .replace("seven", "SEVEN")
                .replace("four", "four, main"),
        )],
        "Main four",
    );
    work.ok(&["push", "origin", "main"]);
    let trial = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.merge#GitRefs",
        &[
            ("repositoryId", s("code")),
            ("source", s("clash")),
            ("target", s("main")),
            ("checkOnly", Value::Bool(true)),
        ],
    );
    assert_eq!(trial.get("mergeable"), Some(&Value::Bool(false)));
    assert_eq!(
        list(&trial, "conflictPaths").iter().map(text_of).collect::<Vec<_>>(),
        ["a.txt"]
    );
    let main_now = head_of(&fixture, "code", "refs/heads/main");
    let (refused, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.merge#GitRefs",
        &[
            ("repositoryId", s("code")),
            ("source", s("clash")),
            ("target", s("main")),
        ],
    );
    assert!(errors.contains("conflicts in a.txt"), "{errors}");
    assert_eq!(list(&refused, "conflictPaths").len(), 1);
    assert_eq!(head_of(&fixture, "code", "refs/heads/main"), main_now, "nothing moved");

    // rebase: the source's commits replayed on main, committed by the writer
    work.ok(&["checkout", "-b", "topic", "origin/main~1"]);
    work.commit(&[("t1.txt", "1\n")], "Topic one");
    work.commit(&[("t2.txt", "2\n")], "Topic two");
    work.ok(&["push", "origin", "topic"]);
    let rebased = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.merge#GitRefs",
        &[
            ("repositoryId", s("code")),
            ("source", s("topic")),
            ("target", s("main")),
            ("method", s("GmmRebase")),
        ],
    );
    assert_eq!(list(&rebased, "madeCommitIds").len(), 2);
    work.ok(&["fetch", "origin"]);
    let log = work.ok(&["log", "--format=%s|%an|%cn", "-3", "origin/main"]);
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines[0], "Topic two|Test Pusher|Test git.writer", "{log}");
    assert_eq!(lines[1], "Topic one|Test Pusher|Test git.writer", "{log}");
    assert_eq!(lines[2], "Main four|Test Pusher|Test Pusher", "{log}");
    // a merge commit of a branch main already has is refused; a fast-forward of one it lacks is made
    let main_parent = work.ok(&["rev-parse", "origin/main~1"]).trim().to_string();
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.merge#GitRefs",
        &[
            ("repositoryId", s("code")),
            ("source", s(&main_parent)),
            ("target", s("main")),
        ],
    );
    assert!(errors.contains("already has"), "{errors}");
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.create#GitRef",
        &[
            ("repositoryId", s("code")),
            ("refName", s("behind")),
            ("revision", s(&main_parent)),
        ],
    );
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.merge#GitRefs",
        &[
            ("repositoryId", s("code")),
            ("source", s("main")),
            ("target", s("behind")),
            ("method", s("GmmFastForward")),
        ],
    );
    assert_eq!(
        head_of(&fixture, "code", "refs/heads/behind"),
        head_of(&fixture, "code", "refs/heads/main")
    );

    // deletes, and the push log of the writes
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.delete#GitRef",
        &[("repositoryId", s("code")), ("refName", s("feature"))],
    );
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.delete#GitRef",
        &[("repositoryId", s("code")), ("refName", s("main"))],
    );
    assert!(errors.contains("default branch"), "{errors}");
    settled(&fixture);
    let updates = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.find#GitUpdates",
        &[
            ("repositoryId", s("code")),
            ("source", s("write")),
            ("pageSize", Value::I64(50)),
        ],
    );
    let writes = list(&updates, "updateList");
    assert!(writes.len() >= 7, "{writes:?}");
    let delete = &writes[0];
    assert_eq!(text_of(entry(delete, "username")), WRITER);
    assert!(
        matches!(entry(delete, "refList"), Value::List(refs) if text_of(entry(&refs[0], "changeType")) == "delete")
    );
}

#[test]
fn merge_requests_follow_reviews_checks_and_pushes() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture_in("hosting-review", moqui_core::context::framework_dir());
    grant_entities(&fixture);
    framework_rules(&fixture);
    define(&fixture, "review", "db");
    // a second user who may push, to approve the writer's merge request
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        user(&fixture.entity, APPROVER);
        let mut row = EntityValue::make(&fixture.entity, "moqui.security.UserGroupMember").unwrap();
        row.set("userId", s(APPROVER));
        row.set("userGroupId", s("GIT_WRITERS"));
        row.set(
            "fromDate",
            moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
        );
        row.create(&fixture.entity).unwrap();
    }
    let base = http_server(fixture.context.factory());
    let work = Work::clone(&fixture, &base, "review", WRITER);
    work.commit(&[("a.txt", BASE)], "First");
    work.ok(&["push", "origin", "main"]);
    work.ok(&["checkout", "-b", "topic"]);
    work.commit(&[("t.txt", "topic\n")], "Topic work");
    work.ok(&["push", "origin", "topic"]);
    // another branch, with no rule, to move the merge request to
    work.ok(&["push", "origin", "main:refs/heads/other"]);
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[
            ("repositoryId", s("review")),
            ("refPattern", s("main")),
            ("requireMergeRequest", s("Y")),
            ("requiredApprovals", Value::I64(1)),
            ("dismissStaleApprovals", s("Y")),
            ("requiredStatusContexts", s("ci/build")),
        ],
    );

    let (_, errors) = call(
        &fixture,
        READER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("review")),
            ("sourceRef", s("topic")),
            ("title", s("Topic")),
        ],
    );
    assert!(errors.contains("may not push"), "{errors}");
    let created = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("review")),
            ("sourceRef", s("topic")),
            ("title", s("Topic work")),
            ("deleteSourceBranch", Value::Bool(true)),
            ("reviewerUserIdList", Value::List(vec![s(READER)])),
        ],
    );
    let mr_id = get(&created, "mergeRequestId").to_string();
    assert_eq!(text_of(created.get("mergeRequestNum").unwrap()), "1");
    let mr = row(&fixture, "moqui.resource.GitMergeRequest", "mergeRequestId", &mr_id);
    assert_eq!(field(&mr, "statusId"), "GmrOpen");
    assert_eq!(field(&mr, "targetRef"), "main");
    assert_eq!(field(&mr, "mergeableEnumId"), "GmaMergeable");
    assert_eq!(field(&mr, "headCommitId"), work.head());
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("review")),
            ("sourceRef", s("topic")),
            ("title", s("Again")),
        ],
    );
    assert!(errors.contains("already open"), "{errors}");

    let waiting = ok(
        &fixture,
        READER,
        "org.moqui.git.GitReviewServices.find#MergeRequests",
        &[("waitingForUserId", s(READER))],
    );
    assert_eq!(list(&waiting, "mergeRequestList").len(), 1);
    let detail = ok(
        &fixture,
        READER,
        "org.moqui.git.GitReviewServices.get#MergeRequest",
        &[("mergeRequestId", s(&mr_id))],
    );
    let missing: Vec<String> = list(&detail, "missingList").iter().map(text_of).collect();
    assert!(missing.iter().any(|m| m.contains("0 of 1 approvals")), "{missing:?}");
    assert!(missing.iter().any(|m| m.contains("ci/build")), "{missing:?}");

    // not yet: no approval, then no check
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.merge#MergeRequest",
        &[("mergeRequestId", s(&mr_id))],
    );
    assert!(errors.contains("0 of 1 approvals"), "{errors}");
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.submit#MergeRequestReview",
        &[("mergeRequestId", s(&mr_id)), ("decision", s("approve"))],
    );
    assert!(errors.contains("your own"), "{errors}");
    // F132: a viewer reviews but does not approve, and an approval of one who may not push does not count
    let (_, errors) = call(
        &fixture,
        READER,
        "org.moqui.git.GitReviewServices.submit#MergeRequestReview",
        &[("mergeRequestId", s(&mr_id)), ("decision", s("approve"))],
    );
    assert!(errors.contains("right to push"), "{errors}");
    ok(
        &fixture,
        READER,
        "org.moqui.git.GitReviewServices.submit#MergeRequestReview",
        &[
            ("mergeRequestId", s(&mr_id)),
            ("decision", s("comment")),
            ("note", s("Looks good to me")),
        ],
    );
    set_review(&fixture, &mr_id, READER, "GmrrApproved");
    let detail = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.get#MergeRequest",
        &[("mergeRequestId", s(&mr_id))],
    );
    assert_eq!(
        text_of(detail.get("approvalCount").unwrap()),
        "0",
        "a viewer's approval row does not count"
    );
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.merge#MergeRequest",
        &[("mergeRequestId", s(&mr_id))],
    );
    assert!(errors.contains("0 of 1 approvals"), "{errors}");
    ok(
        &fixture,
        APPROVER,
        "org.moqui.git.GitReviewServices.submit#MergeRequestReview",
        &[
            ("mergeRequestId", s(&mr_id)),
            ("decision", s("approve")),
            ("expectedHeadCommitId", s(&work.head())),
            ("note", s("Looks good")),
        ],
    );
    let approvers = || -> Vec<String> {
        let approvals = ok(
            &fixture,
            READER,
            "org.moqui.git.GitReviewServices.get#MergeRequestApprovals",
            &[("mergeRequestId", s(&mr_id))],
        );
        list(&approvals, "approverUserIdList").iter().map(text_of).collect()
    };
    assert_eq!(approvers(), vec![APPROVER.to_string()]);
    // it counts while its reviewer's account is locked for a while after failed sign-ins
    super::tests::lock_for_a_while(&fixture, APPROVER);
    assert_eq!(approvers(), vec![APPROVER.to_string()]);
    // SEC-GIT-13: an approval was for the merge into main; moved to another branch and back, it is asked again
    for target in ["other", "main"] {
        ok(
            &fixture,
            WRITER,
            "org.moqui.git.GitReviewServices.update#MergeRequest",
            &[("mergeRequestId", s(&mr_id)), ("targetRef", s(target))],
        );
    }
    assert!(approvers().is_empty(), "the approval is asked again for a new target");
    ok(
        &fixture,
        APPROVER,
        "org.moqui.git.GitReviewServices.submit#MergeRequestReview",
        &[
            ("mergeRequestId", s(&mr_id)),
            ("decision", s("approve")),
            ("expectedHeadCommitId", s(&work.head())),
        ],
    );
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.merge#MergeRequest",
        &[("mergeRequestId", s(&mr_id))],
    );
    assert!(errors.contains("checks not passed: ci/build"), "{errors}");

    // the source moves: the head follows and the approval is dismissed
    let before = work.head();
    let moved = work.commit(&[("t.txt", "topic, more\n")], "More topic work");
    work.ok(&["push", "origin", "topic"]);
    settled(&fixture);
    let mr = row(&fixture, "moqui.resource.GitMergeRequest", "mergeRequestId", &mr_id);
    assert_eq!(field(&mr, "headCommitId"), moved);
    // a late event of the earlier change does not set the head back: the refresh reads the branch, not the event
    // (called as the rule calls it, with authorization disabled)
    let (_, errors) = crate::service::commit::tests::internal(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.refresh#MergeRequests",
        &[
            ("repositoryId", s("review")),
            ("refName", s("refs/heads/topic")),
            ("newId", s(&before)),
        ],
    );
    assert!(errors.trim().is_empty(), "{errors}");
    let mr = row(&fixture, "moqui.resource.GitMergeRequest", "mergeRequestId", &mr_id);
    assert_eq!(field(&mr, "headCommitId"), moved);
    let reviewer = {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        fixture
            .entity
            .find("moqui.resource.GitMergeRequestReviewer")
            .unwrap()
            .eq("mergeRequestId", s(&mr_id))
            .eq("userId", s(APPROVER))
            .one()
            .unwrap()
            .unwrap()
    };
    assert_eq!(
        field(&reviewer, "statusId"),
        "GmrrRequested",
        "a stale approval is dismissed"
    );

    // the check comes from CI, the approval again; then it merges and the source goes
    let (_, errors) = call(
        &fixture,
        READER,
        "org.moqui.git.GitServices.create#GitCommitStatus",
        &[
            ("repositoryId", s("review")),
            ("commitId", s(&moved)),
            ("state", s("success")),
            ("context", s("ci/build")),
        ],
    );
    assert!(errors.contains("push right"), "{errors}");
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.create#GitCommitStatus",
        &[
            ("repositoryId", s("review")),
            ("commitId", s(&moved)),
            ("state", s("success")),
            ("context", s("ci/build")),
            ("target_url", s("https://ci.example.com/run/1")),
        ],
    );
    ok(
        &fixture,
        APPROVER,
        "org.moqui.git.GitReviewServices.submit#MergeRequestReview",
        &[
            ("mergeRequestId", s(&mr_id)),
            ("decision", s("approve")),
            ("expectedHeadCommitId", s(&work.head())),
        ],
    );
    let detail = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.get#MergeRequest",
        &[("mergeRequestId", s(&mr_id))],
    );
    assert_eq!(detail.get("canMerge"), Some(&Value::Bool(true)), "{detail:?}");
    let merged = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.merge#MergeRequest",
        &[("mergeRequestId", s(&mr_id))],
    );
    let main = head_of(&fixture, "review", "refs/heads/main").unwrap();
    assert_eq!(get(&merged, "commitId"), main);
    assert_eq!(
        head_of(&fixture, "review", "refs/heads/topic"),
        None,
        "the source branch is deleted"
    );
    let mr = row(&fixture, "moqui.resource.GitMergeRequest", "mergeRequestId", &mr_id);
    assert_eq!(field(&mr, "statusId"), "GmrMerged");
    assert_eq!(field(&mr, "mergeCommitId"), main);
    assert_eq!(field(&mr, "mergedByUserId"), WRITER);
    settled(&fixture);
    let diff = ok(
        &fixture,
        READER,
        "org.moqui.git.GitReviewServices.get#MergeRequestDiff",
        &[("mergeRequestId", s(&mr_id))],
    );
    assert_eq!(list(&diff, "fileList").len(), 1, "{diff:?}");

    // a second request is !2; closed and reopened; merged when its head reaches the target by a push
    work.ok(&["fetch", "origin"]);
    work.ok(&["checkout", "-b", "second", &main]);
    work.commit(&[("s.txt", "second\n")], "Second work");
    work.ok(&["push", "origin", "second"]);
    let created = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("review")),
            ("sourceRef", s("second")),
            ("title", s("Second")),
            ("draft", Value::Bool(true)),
        ],
    );
    assert_eq!(text_of(created.get("mergeRequestNum").unwrap()), "2");
    let second_id = get(&created, "mergeRequestId").to_string();
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.merge#MergeRequest",
        &[("mergeRequestId", s(&second_id))],
    );
    assert!(errors.contains("draft"), "{errors}");
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.close#MergeRequest",
        &[("mergeRequestId", s(&second_id))],
    );
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.reopen#MergeRequest",
        &[("mergeRequestId", s(&second_id))],
    );
    // the writers may push to main directly: the request is merged when main holds its head
    {
        let rules = ok(
            &fixture,
            READER,
            "org.moqui.git.GitServices.get#GitBranchRules",
            &[("repositoryId", s("review")), ("refName", s("main"))],
        );
        let id = text_of(entry(&list(&rules, "ruleList")[0], "branchRuleId"));
        ok(
            &fixture,
            WRITER,
            "org.moqui.git.GitServices.delete#GitBranchRule",
            &[("branchRuleId", s(&id))],
        );
    }
    work.ok(&["push", "origin", "second:main"]);
    settled(&fixture);
    let second = row(&fixture, "moqui.resource.GitMergeRequest", "mergeRequestId", &second_id);
    assert_eq!(field(&second, "statusId"), "GmrMerged");
    assert_eq!(field(&second, "mergeableEnumId"), "GmaMerged");
}

/// Put `user` in `group` from long ago.
fn join_group(fixture: &Fixture, user: &str, group: &str) {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut row = EntityValue::make(&fixture.entity, "moqui.security.UserGroupMember").unwrap();
    row.set("userId", s(user));
    row.set("userGroupId", s(group));
    row.set(
        "fromDate",
        moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
    );
    row.create(&fixture.entity).unwrap();
}

/// A user who may push to every repository and not maintain it (no delete right).
const PUSHER: &str = "git.pusher";

/// Make [`PUSHER`], after [`grant_entities`].
fn pusher(fixture: &Fixture) {
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        user(&fixture.entity, PUSHER);
        create(
            &fixture.entity,
            "moqui.security.UserGroup",
            &[("userGroupId", "GIT_PUSHERS")],
        );
        for (artifacts, action) in [
            ("ENTITY_ALL", "AUTHZA_ALL"),
            ("GIT_ALL", "AUTHZA_VIEW"),
            ("GIT_ALL", "AUTHZA_CREATE"),
            ("GIT_ALL", "AUTHZA_UPDATE"),
        ] {
            create(
                &fixture.entity,
                "moqui.security.ArtifactAuthz",
                &[
                    ("artifactAuthzId", &format!("PUSH_{artifacts}_{action}")),
                    ("userGroupId", "GIT_PUSHERS"),
                    ("artifactGroupId", artifacts),
                    ("authzTypeEnumId", "AUTHZT_ALWAYS"),
                    ("authzActionEnumId", action),
                ],
            );
        }
    }
    join_group(fixture, PUSHER, "GIT_PUSHERS");
}

#[test]
fn a_protected_path_merges_only_with_an_approval_of_the_head_by_the_rules_group_or_a_maintainer() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture_in("hosting-paths", moqui_core::context::framework_dir());
    grant_entities(&fixture);
    framework_rules(&fixture);
    define(&fixture, "paths", "db");
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        user(&fixture.entity, APPROVER);
        create(
            &fixture.entity,
            "moqui.security.UserGroup",
            &[("userGroupId", "RELEASE_OWNERS"), ("description", "Release Owners")],
        );
    }
    join_group(&fixture, APPROVER, "GIT_WRITERS");
    let base = http_server(fixture.context.factory());
    let work = Work::clone(&fixture, &base, "paths", WRITER);
    work.commit(
        &[("a.txt", BASE), ("test/journeys/Sales/Lead.transcript.txt", "step 1\n")],
        "First",
    );
    work.ok(&["push", "origin", "main"]);
    // stale approvals are kept by this rule: the path lock still asks for the current head
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[
            ("repositoryId", s("paths")),
            ("refPattern", s("main")),
            ("protectedPaths", s("test/journeys/*, ci.xml")),
            ("pathApproverGroupId", s("RELEASE_OWNERS")),
            ("pushUserGroupId", s("GIT_WRITERS")),
        ],
    );
    let rules = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitBranchRules",
        &[("repositoryId", s("paths")), ("refName", s("main"))],
    );
    let patterns: Vec<String> = list(&rules, "protectedPaths").iter().map(text_of).collect();
    assert_eq!(patterns, vec!["test/journeys/*", "ci.xml"]);
    // a change of the rule by a caller that does not name the protected paths and the groups leaves them
    let Value::Map(rule) = &list(&rules, "ruleList")[0] else {
        panic!("a rule is a map: {rules:?}");
    };
    let rule = text_of(&rule["branchRuleId"]);
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[
            ("branchRuleId", s(&rule)),
            ("repositoryId", s("paths")),
            ("refPattern", s("main")),
        ],
    );
    let rules = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitBranchRules",
        &[("repositoryId", s("paths")), ("refName", s("main"))],
    );
    assert_eq!(list(&rules, "protectedPaths").len(), 2, "{rules:?}");
    // which group is told to who maintains the repository, and to who views it that there is one
    let groups = |user: &str| {
        let rules = ok(
            &fixture,
            user,
            "org.moqui.git.GitServices.get#GitBranchRules",
            &[("repositoryId", s("paths")), ("refName", s("main"))],
        );
        let rule = &list(&rules, "ruleList")[0];
        [
            "pathApproverGroupSet",
            "pathApproverGroupId",
            "pushGroupSet",
            "pushUserGroupId",
        ]
        .map(|name| text_of(entry(rule, name)))
    };
    assert_eq!(groups(WRITER), ["true", "RELEASE_OWNERS", "true", "GIT_WRITERS"]);
    assert_eq!(groups(READER), ["true", "", "true", ""]);

    work.ok(&["checkout", "-b", "locked"]);
    work.commit(
        &[("test/journeys/Sales/Lead.transcript.txt", "step 1 changed\n")],
        "Change a transcript",
    );
    work.ok(&["push", "origin", "locked"]);
    let created = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("paths")),
            ("sourceRef", s("locked")),
            ("title", s("Locked")),
        ],
    );
    let mr_id = get(&created, "mergeRequestId").to_string();
    let merge = |user: &str| {
        call(
            &fixture,
            user,
            "org.moqui.git.GitReviewServices.merge#MergeRequest",
            &[("mergeRequestId", s(&mr_id))],
        )
        .1
    };
    // no approval: refused, naming the path and that a group approves it
    let errors = merge(WRITER);
    assert!(
        errors.contains(
            "GitProtectedPath: merge request !1 cannot merge yet: test/journeys/Sales/Lead.transcript.txt needs an \
             approval of the head from a member of the group the branch rule names"
        ),
        "{errors}"
    );
    // the page's words have no code, and name the group to who maintains the repository
    for (user, told, words) in [
        (WRITER, "RELEASE_OWNERS", "a member of Release Owners"),
        (READER, "", "a member of the group the branch rule names"),
    ] {
        let mr = [("mergeRequestId", s(&mr_id))];
        let approvals = ok(
            &fixture,
            user,
            "org.moqui.git.GitReviewServices.get#MergeRequestApprovals",
            &mr,
        );
        assert!(
            get(&approvals, "protectedPathRefusal").starts_with("GitProtectedPath"),
            "{approvals:?}"
        );
        let detail = ok(&fixture, user, "org.moqui.git.GitReviewServices.get#MergeRequest", &mr);
        for answer in [&approvals, &detail] {
            assert_eq!(text_of(&answer["protectedPathGroupSet"]), "true", "{user}");
            assert_eq!(get(answer, "protectedPathGroupId"), told, "{user}");
        }
        let reason =
            format!("test/journeys/Sales/Lead.transcript.txt needs an approval of the newest commit by {words}");
        assert_eq!(get(&detail, "protectedPathReason"), reason);
        assert!(
            list(&detail, "missingList").iter().any(|text| text_of(text) == reason),
            "{detail:?}"
        );
    }
    // what a reader is told by their rights is no refusal of theirs; a change they may not make is one
    ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitRepositoryAccess",
        &[("repositoryId", s("paths"))],
    );
    assert_eq!(refusals(&fixture, "paths", READER), 0);
    let (_, errors) = call(
        &fixture,
        READER,
        "org.moqui.git.GitServices.delete#GitRef",
        &[("repositoryId", s("paths")), ("refName", s("locked"))],
    );
    assert!(errors.contains("you may not delete"), "{errors}");
    assert_eq!(refusals(&fixture, "paths", READER), 1);
    // an approval of the head by one outside the group: refused
    ok(
        &fixture,
        APPROVER,
        "org.moqui.git.GitReviewServices.submit#MergeRequestReview",
        &[
            ("mergeRequestId", s(&mr_id)),
            ("decision", s("approve")),
            ("expectedHeadCommitId", s(&work.head())),
        ],
    );
    assert!(merge(WRITER).contains("GitProtectedPath"));
    // in the group, but the approval is of an older head
    join_group(&fixture, APPROVER, "RELEASE_OWNERS");
    work.commit(&[("b.txt", "more\n")], "More work");
    work.ok(&["push", "origin", "locked"]);
    settled(&fixture);
    assert!(
        merge(WRITER).contains("GitProtectedPath"),
        "an approval of an older head does not count"
    );
    // the group member approves the current head: it merges
    ok(
        &fixture,
        APPROVER,
        "org.moqui.git.GitReviewServices.submit#MergeRequestReview",
        &[
            ("mergeRequestId", s(&mr_id)),
            ("decision", s("approve")),
            ("expectedHeadCommitId", s(&work.head())),
        ],
    );
    let approvals = ok(
        &fixture,
        READER,
        "org.moqui.git.GitReviewServices.get#MergeRequestApprovals",
        &[("mergeRequestId", s(&mr_id))],
    );
    assert_eq!(get(&approvals, "protectedPathRefusal"), "", "{approvals:?}");
    let errors = merge(WRITER);
    assert!(errors.trim().is_empty(), "{errors}");

    // the approvals of one whose target is gone since are told, and that it cannot be compared
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[
            ("repositoryId", s("paths")),
            ("refPattern", s("release/*")),
            ("allowDelete", s("Y")),
            ("protectedPaths", s("ci.xml")),
            ("pathApproverGroupId", s("RELEASE_OWNERS")),
        ],
    );
    work.ok(&["push", "origin", "HEAD~1:refs/heads/release/1"]);
    let created = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("paths")),
            ("sourceRef", s("locked")),
            ("targetRef", s("release/1")),
            ("title", s("For a release")),
        ],
    );
    work.ok(&["push", "origin", "--delete", "release/1"]);
    settled(&fixture);
    let approvals = ok(
        &fixture,
        READER,
        "org.moqui.git.GitReviewServices.get#MergeRequestApprovals",
        &[("mergeRequestId", s(get(&created, "mergeRequestId")))],
    );
    assert!(
        get(&approvals, "protectedPathRefusal").contains("is gone"),
        "{approvals:?}"
    );

    // a change of no protected path merges with no approval
    work.ok(&["fetch", "origin"]);
    work.ok(&["checkout", "-b", "free", "origin/main"]);
    work.commit(&[("c.txt", "free\n")], "Free work");
    work.ok(&["push", "origin", "free"]);
    let created = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("paths")),
            ("sourceRef", s("free")),
            ("title", s("Free")),
        ],
    );
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.merge#MergeRequest",
        &[("mergeRequestId", s(get(&created, "mergeRequestId")))],
    );

    // the rule's group taken out: who maintains the repository approves, and who may only push does not
    pusher(&fixture);
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[
            ("branchRuleId", s(&rule)),
            ("repositoryId", s("paths")),
            ("refPattern", s("main")),
            ("pathApproverGroupId", s("")),
        ],
    );
    work.ok(&["fetch", "origin"]);
    work.ok(&["checkout", "-b", "maintained", "origin/main"]);
    work.commit(&[("ci.xml", "<ci/>\n")], "Pipeline");
    work.ok(&["push", "origin", "maintained"]);
    let created = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("paths")),
            ("sourceRef", s("maintained")),
            ("title", s("Maintained")),
        ],
    );
    let mr_id = get(&created, "mergeRequestId").to_string();
    let approve = |user: &str| {
        ok(
            &fixture,
            user,
            "org.moqui.git.GitReviewServices.submit#MergeRequestReview",
            &[
                ("mergeRequestId", s(&mr_id)),
                ("decision", s("approve")),
                ("expectedHeadCommitId", s(&work.head())),
            ],
        )
    };
    let merge = || {
        call(
            &fixture,
            WRITER,
            "org.moqui.git.GitReviewServices.merge#MergeRequest",
            &[("mergeRequestId", s(&mr_id))],
        )
        .1
    };
    let detail = || {
        ok(
            &fixture,
            WRITER,
            "org.moqui.git.GitReviewServices.get#MergeRequest",
            &[("mergeRequestId", s(&mr_id))],
        )
    };
    approve(PUSHER);
    let waiting = detail();
    assert_eq!(text_of(&waiting["approvalCount"]), "1", "{waiting:?}");
    let reason = "ci.xml needs an approval of the newest commit by a maintainer of the repository";
    assert_eq!(get(&waiting, "protectedPathReason"), reason, "{waiting:?}");
    assert_eq!(
        list(&waiting, "missingList").iter().map(text_of).collect::<Vec<_>>(),
        [reason]
    );
    let errors = merge();
    assert!(
        errors.contains("ci.xml needs an approval of the head from a maintainer of the repository"),
        "{errors}"
    );
    approve(APPROVER);
    assert_eq!(list(&detail(), "missingList").len(), 0);
    let errors = merge();
    assert!(errors.trim().is_empty(), "{errors}");
}

/// The check of a merge's result is asked, by every method, for the paths the target would change by, and before anything
/// is written.
#[test]
fn a_merge_is_asked_for_the_paths_it_changes_on_the_target() {
    use crate::hosting::{MergeOutcome, MergeSource};
    use crate::merge::Method;
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture_in("hosting-result", moqui_core::context::framework_dir());
    grant_entities(&fixture);
    define(&fixture, "result", "db");
    let base = http_server(fixture.context.factory());
    let work = Work::clone(&fixture, &base, "result", WRITER);
    work.commit(&[("a.txt", BASE), ("ci.xml", "<ci/>\n")], "First");
    work.ok(&["push", "origin", "main"]);
    work.ok(&["checkout", "-b", "topic"]);
    work.commit(&[("t.txt", "topic\n")], "Topic");
    work.commit(&[("ci.xml", "<ci name=\"b\"/>\n")], "Pipeline");
    work.ok(&["push", "origin", "topic"]);
    work.ok(&["checkout", "main"]);
    work.commit(&[("m.txt", "main\n")], "The target goes on");
    work.ok(&["push", "origin", "main"]);
    settled(&fixture);
    let target = head_of(&fixture, "result", "refs/heads/main");

    let _entered = fixture.context.enter();
    moqui_core::user::internal_login_user(WRITER).unwrap();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let merge = |method: Method, passes: bool| {
        let asked = std::cell::RefCell::new(Vec::new());
        let check = |paths: Vec<String>, cut: bool| {
            assert!(!cut);
            *asked.borrow_mut() = paths;
            if passes {
                Ok(())
            } else {
                Err("not these".to_string())
            }
        };
        let outcome = provider
            .merge_refs(
                "result",
                MergeSource::Revision("topic"),
                "main",
                method,
                None,
                None,
                false,
                None,
                None,
                Some(&check),
            )
            .unwrap();
        (outcome, asked.into_inner())
    };
    for method in [Method::Merge, Method::Squash, Method::Rebase] {
        let (outcome, asked) = merge(method, false);
        assert!(
            matches!(&outcome, MergeOutcome::Refused { reason, .. } if reason == "not these"),
            "{}",
            method.enum_id()
        );
        assert_eq!(asked, ["ci.xml", "t.txt"], "{}", method.enum_id());
        assert_eq!(head_of(&fixture, "result", "refs/heads/main"), target);
    }
    assert!(matches!(merge(Method::Rebase, true).0, MergeOutcome::Merged(_)));
    assert_ne!(head_of(&fixture, "result", "refs/heads/main"), target);
}

/// A user with no right on any repository.
const OUTSIDER: &str = "git.outsider";

/// With `excludePusherApprovals` the approval of who pushed commits to a merge request counts once another reviewer has
/// approved these commits; without it, as any.
#[test]
fn an_approval_of_who_pushed_counts_once_another_covers_the_commits() {
    const SECOND: &str = "git.second";
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture_in("hosting-pushers", moqui_core::context::framework_dir());
    grant_entities(&fixture);
    framework_rules(&fixture);
    define(&fixture, "review", "db");
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        for name in [APPROVER, SECOND] {
            user(&fixture.entity, name);
            let mut row = EntityValue::make(&fixture.entity, "moqui.security.UserGroupMember").unwrap();
            row.set("userId", s(name));
            row.set("userGroupId", s("GIT_WRITERS"));
            row.set(
                "fromDate",
                moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
            );
            row.create(&fixture.entity).unwrap();
        }
    }
    let base = http_server(fixture.context.factory());
    let work = Work::clone(&fixture, &base, "review", WRITER);
    work.commit(&[("a.txt", BASE)], "First");
    work.ok(&["push", "origin", "main"]);
    work.ok(&["checkout", "-b", "topic"]);
    work.commit(&[("t.txt", "topic\n")], "Topic work");
    work.ok(&["push", "origin", "topic"]);
    settled(&fixture);
    let rule = |more: &[(&str, Value)]| {
        let mut parameters = vec![
            ("repositoryId", s("review")),
            ("refPattern", s("main")),
            ("requiredApprovals", Value::I64(1)),
        ];
        parameters.extend(more.iter().cloned());
        let stored = ok(
            &fixture,
            WRITER,
            "org.moqui.git.GitServices.store#GitBranchRule",
            &parameters,
        );
        get(&stored, "branchRuleId").to_string()
    };
    let rule_id = rule(&[]);
    let created = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("review")),
            ("sourceRef", s("topic")),
            ("title", s("Topic work")),
        ],
    );
    let mr_id = get(&created, "mergeRequestId").to_string();
    // another person adds to the author's branch
    let theirs = Work::clone(&fixture, &base, "review", APPROVER);
    theirs.ok(&["checkout", "topic"]);
    theirs.commit(&[("more.txt", "more\n")], "More of it");
    theirs.ok(&["push", "origin", "topic"]);
    settled(&fixture);
    let head = theirs.head();
    let approve = |who: &str| {
        ok(
            &fixture,
            who,
            "org.moqui.git.GitReviewServices.submit#MergeRequestReview",
            &[
                ("mergeRequestId", s(&mr_id)),
                ("decision", s("approve")),
                ("expectedHeadCommitId", s(&head)),
            ],
        );
    };
    let counted = || {
        let out = ok(
            &fixture,
            WRITER,
            "org.moqui.git.GitReviewServices.get#MergeRequestApprovals",
            &[("mergeRequestId", s(&mr_id))],
        );
        let names = |name: &str| list(&out, name).iter().map(text_of).collect::<Vec<String>>();
        (names("approverUserIdList"), names("pusherUserIdList"))
    };
    let none: Vec<String> = Vec::new();
    approve(APPROVER);
    assert_eq!(counted(), (vec![APPROVER.to_string()], none.clone()), "the rule is off");
    rule(&[("branchRuleId", s(&rule_id)), ("excludePusherApprovals", s("Y"))]);
    // a change of the rule that does not name the setting keeps it
    rule(&[("branchRuleId", s(&rule_id)), ("allowDelete", s("Y"))]);
    let left_out = (none.clone(), vec![APPROVER.to_string()]);
    assert_eq!(counted(), left_out);
    // a change whose note is not whole (more commits than are noted, or one that failed) is read from its refs; without
    // that the commits are nobody's, as a mirror's are
    let change = |fields: &[(&str, Value)]| {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let theirs = fixture
            .entity
            .find("moqui.resource.GitUpdate")
            .unwrap()
            .eq("repositoryId", s("review"))
            .eq("userId", s(APPROVER));
        let fields = fields.iter().map(|(name, value)| (name.to_string(), value.clone()));
        assert_eq!(theirs.update_all(fields).unwrap(), 1);
    };
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let noted = fixture.entity.find("moqui.resource.GitCommitPush").unwrap();
        assert!(noted.eq("userId", s(APPROVER)).delete_all().unwrap() > 0);
    }
    // the note was whole, whatever became of the rules after it
    let not_theirs = (vec![APPROVER.to_string()], none.clone());
    assert_eq!(counted(), not_theirs);
    change(&[("ecaStatus", s("failed"))]);
    assert_eq!(counted(), not_theirs);
    change(&[("ecaStatus", s("done")), ("pushersLeftOut", s("Y"))]);
    assert_eq!(counted(), left_out);
    change(&[("pushersLeftOut", Value::Null), ("ecaStatus", s("failed"))]);
    assert_eq!(counted(), left_out);
    let shown = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.get#MergeRequest",
        &[("mergeRequestId", s(&mr_id))],
    );
    let reviewer = &list(&shown, "reviewerList")[0];
    let Value::Map(reviewer) = reviewer else {
        panic!("{reviewer:?}")
    };
    assert_eq!(
        reviewer.get("pushedUncovered"),
        Some(&Value::Bool(true)),
        "{reviewer:?}"
    );
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.merge#MergeRequest",
        &[("mergeRequestId", s(&mr_id))],
    );
    assert!(errors.contains("0 of 1 approvals"), "{errors}");
    approve(SECOND);
    assert_eq!(counted(), (vec![APPROVER.to_string(), SECOND.to_string()], none));
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.merge#MergeRequest",
        &[("mergeRequestId", s(&mr_id))],
    );
}

/// The reviewer rows of a merge request, by user.
fn reviewers_of(fixture: &Fixture, mr_id: &str) -> Vec<String> {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    fixture
        .entity
        .find("moqui.resource.GitMergeRequestReviewer")
        .unwrap()
        .eq("mergeRequestId", s(mr_id))
        .order_by("userId", false)
        .list()
        .unwrap()
        .iter()
        .map(|row| field(row, "userId"))
        .collect()
}

#[test]
fn a_reviewer_must_be_able_to_view_the_repository() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture_in("hosting-reviewers", moqui_core::context::framework_dir());
    grant_entities(&fixture);
    framework_rules(&fixture);
    define(&fixture, "reviewers", "db");
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        user(&fixture.entity, OUTSIDER);
    }
    let base = http_server(fixture.context.factory());
    let work = Work::clone(&fixture, &base, "reviewers", WRITER);
    work.commit(&[("a.txt", BASE)], "First");
    work.ok(&["push", "origin", "main"]);
    work.ok(&["checkout", "-b", "topic"]);
    work.commit(&[("t.txt", "topic\n")], "Topic work");
    work.ok(&["push", "origin", "topic"]);

    // another user's access: only with authorization disabled
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.get#GitRepositoryAccess",
        &[("repositoryId", s("reviewers")), ("userId", s(READER))],
    );
    assert!(errors.contains("only with authorization disabled"), "{errors}");
    let own = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitRepositoryAccess",
        &[("repositoryId", s("reviewers")), ("userId", s(READER))],
    );
    assert_eq!(own.get("canView"), Some(&Value::Bool(true)));
    assert_eq!(own.get("canUpdate"), Some(&Value::Bool(false)));
    let access_of = |user_id: &str| {
        let _entered = fixture.context.enter();
        moqui_core::user::internal_login_user(WRITER).unwrap();
        let parameters = BTreeMap::from([
            ("repositoryId".to_string(), s("reviewers")),
            ("userId".to_string(), s(user_id)),
        ]);
        let out = {
            let _authz = fixture.context.disable_authz();
            moqui_core::service::sync("org.moqui.git.GitServices.get#GitRepositoryAccess", &parameters).unwrap()
        };
        moqui_core::user::logout().unwrap();
        out
    };
    let reader = access_of(READER);
    assert_eq!(reader.get("canView"), Some(&Value::Bool(true)));
    assert_eq!(reader.get("canUpdate"), Some(&Value::Bool(false)));
    let outsider = access_of(OUTSIDER);
    assert_eq!(outsider.get("canView"), Some(&Value::Bool(false)));
    assert_eq!(access_of("no.such.user").get("canView"), Some(&Value::Bool(false)));

    // a merge request asking the outsider to review is not opened
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("reviewers")),
            ("sourceRef", s("topic")),
            ("title", s("Topic work")),
            ("reviewerUserIdList", Value::List(vec![s(OUTSIDER)])),
        ],
    );
    assert!(
        errors.contains(&format!("User {OUTSIDER} may not view repository reviewers")),
        "{errors}"
    );
    let created = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("reviewers")),
            ("sourceRef", s("topic")),
            ("title", s("Topic work")),
        ],
    );
    let mr_id = get(&created, "mergeRequestId").to_string();

    // the outsider is refused and no row is made, nor is the reader added beside them
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.set#MergeRequestReviewers",
        &[
            ("mergeRequestId", s(&mr_id)),
            ("addUserIdList", Value::List(vec![s(READER), s(OUTSIDER)])),
        ],
    );
    assert!(
        errors.contains(&format!("User {OUTSIDER} may not view repository reviewers")),
        "{errors}"
    );
    assert!(reviewers_of(&fixture, &mr_id).is_empty());
    // a viewer is added
    let set = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.set#MergeRequestReviewers",
        &[
            ("mergeRequestId", s(&mr_id)),
            ("addUserIdList", Value::List(vec![s(READER)])),
        ],
    );
    assert_eq!(
        list(&set, "reviewerUserIdList").iter().map(text_of).collect::<Vec<_>>(),
        vec![READER]
    );
    assert_eq!(reviewers_of(&fixture, &mr_id), vec![READER.to_string()]);
}

/// A listener that records each request's headers and body and answers with the statuses given, in turn (the last
/// one after that).
/// The requests a [`webhook_receiver`] took: headers and body.
type Seen = Arc<Mutex<Vec<(BTreeMap<String, String>, String)>>>;

fn webhook_receiver(statuses: Vec<u16>) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let recorded = Arc::clone(&seen);
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().flatten().enumerate() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let mut headers = BTreeMap::new();
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let header = header.trim_end();
                if header.is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':') {
                    headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
                }
            }
            let length: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            recorded
                .lock()
                .unwrap()
                .push((headers, String::from_utf8_lossy(&body).into_owned()));
            let status = statuses.get(index).or(statuses.last()).copied().unwrap_or(200);
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
            );
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}/hook"), seen)
}

fn produced(fixture: &Fixture) -> Vec<String> {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    fixture
        .entity
        .find("moqui.service.message.SystemMessage")
        .unwrap()
        .eq("systemMessageTypeId", s("GitWebhook"))
        .eq("statusId", s("SmsgProduced"))
        .list()
        .unwrap()
        .iter()
        .map(|row| field(row, "systemMessageId"))
        .collect()
}

#[test]
fn webhooks_are_signed_logged_and_retried() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture_with(
        "hosting-hooks",
        moqui_core::context::framework_dir(),
        r#"<git-server webhook-private-network="true"/>"#,
    );
    grant_entities(&fixture);
    framework_rules(&fixture);
    define(&fixture, "hooked", "db");
    {
        // the seed data of moqui.resource.GitWebhook and the SystemMessage status flow, which the test database does not
        // load
        moqui_core::testing::seed_status_flows(&fixture.entity);
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        create(
            &fixture.entity,
            "moqui.service.message.SystemMessageType",
            &[
                ("systemMessageTypeId", "GitWebhook"),
                ("sendServiceName", "org.moqui.git.GitServices.send#GitWebhookDelivery"),
            ],
        );
    }
    let (url, seen) = webhook_receiver(vec![500, 200, 503, 200]);
    let stored = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitWebhook",
        &[
            ("repositoryId", s("hooked")),
            ("url", s(&url)),
            ("events", s("push,tag")),
            ("secret", s("s3cret")),
        ],
    );
    let webhook_id = get(&stored, "webhookId").to_string();
    let (_, errors) = call(
        &fixture,
        READER,
        "org.moqui.git.GitServices.store#GitWebhook",
        &[("repositoryId", s("hooked")), ("url", s(&url))],
    );
    assert!(errors.contains("may not change the webhooks"), "{errors}");
    // a user and password in the URL would be kept in clear and sent as basic authorization (SEC-GIT-16)
    let with_user = url.replacen("http://", "http://hook:pw@", 1);
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitWebhook",
        &[("repositoryId", s("hooked")), ("url", s(&with_user))],
    );
    assert!(errors.contains("user or password"), "{errors}");
    let hook = row(&fixture, "moqui.resource.GitWebhook", "webhookId", &webhook_id);
    assert_eq!(
        field(&hook, "secret"),
        "s3cret",
        "the secret reads back, kept encrypted"
    );

    let base = http_server(fixture.context.factory());
    let work = Work::clone(&fixture, &base, "hooked", WRITER);
    let head = work.commit(&[("a.txt", "a\n")], "First");
    work.ok(&["push", "origin", "main"]);
    settled(&fixture);
    // the delivery is queued by the post-receive rule; it is sent here, as the job would
    let queued = produced(&fixture);
    assert_eq!(queued.len(), 1, "one push event");
    let (_, errors) = call(
        &fixture,
        WRITER,
        "org.moqui.impl.SystemMessageServices.send#ProducedSystemMessage",
        &[("systemMessageId", s(&queued[0]))],
    );
    assert!(errors.is_empty() || errors.contains("500"), "{errors}");
    let message = row(
        &fixture,
        "moqui.service.message.SystemMessage",
        "systemMessageId",
        &queued[0],
    );
    assert_eq!(field(&message, "statusId"), "SmsgProduced", "a 500 leaves it to retry");
    assert_eq!(field(&message, "failCount"), "1");
    assert_eq!(
        field(
            &row(&fixture, "moqui.resource.GitWebhookState", "webhookId", &webhook_id),
            "lastDeliveryStatus"
        ),
        "500"
    );
    ok(
        &fixture,
        WRITER,
        "org.moqui.impl.SystemMessageServices.send#ProducedSystemMessage",
        &[("systemMessageId", s(&queued[0]))],
    );
    let message = row(
        &fixture,
        "moqui.service.message.SystemMessage",
        "systemMessageId",
        &queued[0],
    );
    assert_eq!(field(&message, "statusId"), "SmsgSent");
    assert_eq!(field(&message, "remoteMessageId"), "200");

    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    let (headers, body) = &requests[1];
    assert_eq!(headers.get("x-moqui-event").map(String::as_str), Some("push"));
    assert_eq!(
        headers.get("x-hub-signature-256"),
        Some(&crate::service::hosting::signature("s3cret", body.as_bytes())),
        "signed with the secret"
    );
    let payload: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(payload["ref"], "refs/heads/main");
    assert_eq!(payload["after"], head.as_str());
    assert_eq!(payload["created"], true);
    assert_eq!(payload["commits"][0]["message"].as_str().map(str::trim), Some("First"));
    assert_eq!(payload["repository"]["name"], "hooked");

    let deliveries = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.find#GitWebhookDeliveries",
        &[("webhookId", s(&webhook_id))],
    );
    let delivery = &list(&deliveries, "deliveryList")[0];
    assert_eq!(text_of(entry(delivery, "statusId")), "SmsgSent");
    assert!(matches!(entry(delivery, "errorList"), Value::List(errors) if errors.len() == 1));

    let failed = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.test#GitWebhook",
        &[("webhookId", s(&webhook_id))],
    );
    assert_eq!(failed.get("delivered"), Some(&Value::Bool(false)), "{failed:?}");
    assert_eq!(get(&failed, "statusCode"), "503");
    assert!(get(&failed, "errorText").contains("HTTP 503"), "{failed:?}");
    assert_eq!(
        field(
            &row(
                &fixture,
                "moqui.service.message.SystemMessage",
                "systemMessageId",
                get(&failed, "systemMessageId")
            ),
            "statusId"
        ),
        "SmsgProduced"
    );

    let tested = ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.test#GitWebhook",
        &[("webhookId", s(&webhook_id))],
    );
    assert_eq!(tested.get("delivered"), Some(&Value::Bool(true)), "{tested:?}");
    assert_eq!(get(&tested, "statusCode"), "200");
    let last = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last.0.get("x-moqui-event").map(String::as_str), Some("ping"));
}

/// SEC-GIT-18: a repository has at most `git-server` `max-webhooks` webhooks (one more is refused, a change of one is
/// not), and a pass of the retries starts no send once `queue-pass-seconds` have gone by: the rest wait for the next.
#[test]
fn webhooks_are_capped_and_a_pass_of_the_retries_is_bounded_by_time() {
    let fixture = fixture_with(
        "hosting-hook-caps",
        moqui_core::context::framework_dir(),
        r#"<git-server webhook-private-network="true" max-webhooks="1" queue-pass-seconds="1"/>"#,
    );
    grant_entities(&fixture);
    framework_rules(&fixture);
    define(&fixture, "capped", "db");
    {
        moqui_core::testing::seed_status_flows(&fixture.entity);
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        create(
            &fixture.entity,
            "moqui.service.message.SystemMessageType",
            &[
                ("systemMessageTypeId", "GitWebhook"),
                ("sendServiceName", "org.moqui.git.GitServices.send#GitWebhookDelivery"),
            ],
        );
    }
    // a receiver that takes a second and a bit to answer, so one send fills the pass
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/hook", listener.local_addr().unwrap().port());
    let answered = Arc::new(Mutex::new(0));
    let counted = Arc::clone(&answered);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim_end().is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            std::thread::sleep(std::time::Duration::from_millis(1200));
            *counted.lock().unwrap() += 1;
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
            );
        }
    });
    let store = |webhook_id: Option<&str>| {
        let mut parameters = vec![("repositoryId", s("capped")), ("url", s(&url))];
        if let Some(id) = webhook_id {
            parameters.push(("webhookId", s(id)));
        }
        call(
            &fixture,
            WRITER,
            "org.moqui.git.GitServices.store#GitWebhook",
            &parameters,
        )
    };
    let (stored, errors) = store(None);
    assert!(errors.trim().is_empty(), "{errors}");
    let webhook_id = get(&stored, "webhookId").to_string();
    let (_, errors) = store(None);
    assert!(errors.contains("max-webhooks"), "{errors}");
    let (_, errors) = store(Some(&webhook_id));
    assert!(errors.trim().is_empty(), "a change is no new webhook: {errors}");

    // two deliveries that failed an hour ago, due again
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let hour_ago = moqui_core::user::stamp_value(moqui_core::user::now_millis() - 3_600_000);
        for id in ["HOOK_1", "HOOK_2"] {
            let mut message = EntityValue::make(&fixture.entity, "moqui.service.message.SystemMessage").unwrap();
            for (name, value) in [
                ("systemMessageId", s(id)),
                ("systemMessageTypeId", s("GitWebhook")),
                ("statusId", s("SmsgProduced")),
                ("isOutgoing", s("Y")),
                ("receiverId", s(&webhook_id)),
                ("messageText", s("{}")),
                ("failCount", Value::I64(1)),
                ("initDate", hour_ago.clone()),
                ("lastAttemptDate", hour_ago.clone()),
            ] {
                message.set(name, value);
            }
            message.create(&fixture.entity).unwrap();
        }
    }
    let (out, errors) = crate::service::commit::tests::internal(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.retry#GitWebhookDeliveries",
        &[],
    );
    assert!(errors.trim().is_empty(), "{errors}");
    assert_eq!(
        out.get("retriedCount").map(text_of).as_deref(),
        Some("1"),
        "the pass ran its second on the first: {out:?}"
    );
    assert_eq!(*answered.lock().unwrap(), 1);
    let produced = produced(&fixture);
    assert_eq!(produced.len(), 1, "the other waits for the next pass: {produced:?}");
    // the next run of the job, at once: within queue-pass-gap-seconds (300) of the last pass, it starts none
    let (again, errors) = crate::service::commit::tests::internal(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.retry#GitWebhookDeliveries",
        &[],
    );
    assert!(errors.trim().is_empty(), "{errors}");
    assert_eq!(
        again.get("retriedCount").map(text_of).as_deref(),
        Some("0"),
        "a pass so soon after the last starts no send: {again:?}"
    );
    assert_eq!(*answered.lock().unwrap(), 1);
}

#[test]
fn commit_statuses_post_over_rest_with_an_access_token() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture_in("hosting-rest", moqui_core::context::framework_dir());
    grant_entities(&fixture);
    define(&fixture, "ci", "db");
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        create(
            &fixture.entity,
            "moqui.security.ArtifactGroup",
            &[("artifactGroupId", "MOQUI_API_GIT")],
        );
        create(
            &fixture.entity,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "MOQUI_API_GIT"),
                ("artifactName", "/moqui/git"),
                ("artifactTypeEnumId", "AT_REST_PATH"),
                ("nameIsPattern", "N"),
                ("inheritAuthz", "Y"),
            ],
        );
        create(
            &fixture.entity,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", "MOQUI_API_GIT_USERS"),
                ("userGroupId", "ALL_USERS"),
                ("artifactGroupId", "MOQUI_API_GIT"),
                ("authzTypeEnumId", "AUTHZT_ALLOW"),
                ("authzActionEnumId", "AUTHZA_ALL"),
            ],
        );
    }
    let rest_file = moqui_core::context::framework_dir()
        .parent()
        .unwrap()
        .join("tools/service/moqui.rest.xml");
    moqui_core::service::install_rest(fixture.context.factory(), &[rest_file]);
    let base = http_server(fixture.context.factory());
    let work = Work::clone(&fixture, &base, "ci", WRITER);
    let head = work.commit(&[("a.txt", "a\n")], "First");
    work.ok(&["push", "origin", "main"]);
    let token_of = |user: &str| {
        let _entered = fixture.context.enter();
        moqui_core::user::internal_login_user(user).unwrap();
        let key = moqui_core::user::get_login_key(Some(1.0)).unwrap();
        moqui_core::user::logout().unwrap();
        key
    };
    let path = ["moqui", "git", "ci", "commits", head.as_str(), "statuses"];
    let post = |token: Option<&str>, state: &str| {
        let _entered = fixture.context.enter();
        if let Some(token) = token {
            moqui_core::user::login_user_key(token).unwrap();
        }
        let parameters: BTreeMap<String, Value> = [
            ("state", s(state)),
            ("target_url", s("https://ci.example.com/build/7")),
            ("description", s("Build")),
            ("context", s("ci/build")),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect();
        let posted = moqui_core::service::run(&path, "post", &parameters);
        let errors = ExecutionContext::with_current(|ec| {
            let text = ec.message().errors_text().join("\n");
            ec.message().clear();
            text
        })
        .unwrap_or_default();
        let listed = moqui_core::service::run(&path, "get", &BTreeMap::new());
        let _ = moqui_core::user::logout();
        (posted, errors, listed)
    };

    let (posted, errors, listed) = post(Some(&token_of(WRITER)), "success");
    let posted = posted.unwrap();
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(text_of(entry(&posted, "state")), "success");
    assert_eq!(text_of(entry(&posted, "target_url")), "https://ci.example.com/build/7");
    assert_eq!(text_of(entry(&posted, "creator")), WRITER);
    let listed = listed.unwrap();
    assert_eq!(text_of(entry(&listed, "state")), "success");

    // a viewer's token may not post one; no token is asked to log in
    let (posted, errors, _) = post(Some(&token_of(READER)), "failure");
    assert!(posted.is_err() || errors.contains("push right"), "{posted:?} {errors}");
    let (posted, _, _) = post(None, "failure");
    assert!(posted.is_err(), "{posted:?}");
    let statuses = ok(
        &fixture,
        READER,
        "org.moqui.git.GitServices.get#GitCommitStatuses",
        &[
            ("repositoryId", s("ci")),
            ("commitId", s("main")),
            ("allStatuses", Value::Bool(true)),
        ],
    );
    assert_eq!(list(&statuses, "statusList").len(), 1, "only the writer's status");
}

const OUTBOUND_CHECK: &str = r#"<services>
    <service verb="check" noun="Outbound">
        <implements service="org.moqui.git.GitServices.check#GitOutbound"/>
        <actions><script><![CDATA[
            allowed = repositoryId !== 'kept-hidden'
            if (!allowed) message = 'hidden by its owner (' + kind + ' ' + event + ')'
        ]]></script></actions>
    </service>
</services>"#;

/// `git-server` `outbound-check-service`: a repository the application holds (one it hides from all but its owners)
/// has no webhook delivery queued; one it allows sends as usual. Its push mirrors' check is `mirror_tests`'.
#[test]
fn the_outbound_check_holds_a_hidden_repositorys_webhooks() {
    let fixture = fixture_with(
        "hosting-outbound",
        moqui_core::context::framework_dir(),
        r#"<git-server webhook-private-network="true" outbound-check-service="test.GitOutbound.check#Outbound"/>"#,
    );
    grant_entities(&fixture);
    {
        moqui_core::testing::seed_status_flows(&fixture.entity);
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        std::fs::create_dir_all(fixture.dir.join("service/test")).unwrap();
        let stub = fixture.dir.join("service/test/GitOutbound.xml");
        std::fs::write(&stub, OUTBOUND_CHECK).unwrap();
        let failures = moqui_core::service::lint(&[
            moqui_core::context::framework_dir().join("service/org/moqui/git/GitServices.xml"),
            stub,
        ])
        .unwrap();
        assert!(failures.is_empty(), "{failures:?}");
        create(
            &fixture.entity,
            "moqui.service.message.SystemMessageType",
            &[
                ("systemMessageTypeId", "GitWebhook"),
                ("sendServiceName", "org.moqui.git.GitServices.send#GitWebhookDelivery"),
            ],
        );
    }
    let (url, _seen) = webhook_receiver(vec![200]);
    for id in ["kept-hidden", "shown"] {
        define(&fixture, id, "db");
        ok(
            &fixture,
            WRITER,
            "org.moqui.git.GitServices.store#GitWebhook",
            &[
                ("repositoryId", s(id)),
                ("url", s(&url)),
                ("events", s("merge_request")),
            ],
        );
    }
    // the delivery is sent at once on the service pool, which a test factory does not run: that error is not the
    // check's
    let queued = |id: &str| {
        let (out, _) = call(
            &fixture,
            WRITER,
            "org.moqui.git.GitServices.queue#GitWebhookEvent",
            &[
                ("repositoryId", s(id)),
                ("event", s("merge_request")),
                ("payload", Value::Map(Default::default())),
            ],
        );
        out.get("queuedCount").map(to_plain_string).unwrap_or_default()
    };
    assert_eq!(queued("kept-hidden"), "0");
    assert_eq!(queued("shown"), "1");
}
