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

//! `git://` locations through the resource facade, for each repository kind: the same scenario over a bare
//! repository on disk and over `GitObject`/`GitRef` rows, then export, import and a mirror fetch.

// A push runs the report definitions' git sync (moqui-report), as in the host; naming the crate links it here.
use moqui_report as _;
use std::path::{Path, PathBuf};

use moqui_lib::object::Value;
use moqui_lib::resource::SizeWalk;

use gix::objs::Kind;

use super::store::{GitStore, MemoryStore, RefEdit, RefOutcome};
use super::{fs, ops};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory, ResourceFacade};
use moqui_core::entity::{EntityFacade, EntityValue};

struct Fixture {
    context: ExecutionContext,
    entity: EntityFacade,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The tests' repositories are at absolute places under the system's temporary directory: the conf lists it as a
/// root a `localPath` may be under (`git-server@repository-roots`), for this process.
pub(crate) fn allow_temp_roots() {
    moqui_lib::env::set_property(
        "moqui_conf__git_server__repository_roots",
        std::env::temp_dir().to_string_lossy(),
    );
}

fn fixture(name: &str) -> Fixture {
    fixture_conf(name, None)
}

/// [`fixture`] with a conf of its own.
fn fixture_conf(name: &str, conf: Option<&str>) -> Fixture {
    let context = match conf {
        None => ExecutionContextFactory::test_context(),
        Some(conf) => ExecutionContextFactory::test_context_in(
            conf,
            moqui_core::service::ServicePools::idle(),
            moqui_core::context::framework_dir(),
        ),
    };
    let entity = moqui_core::testing::open();
    context.factory().set_entity(entity.clone());
    crate::install(context.factory()).unwrap();
    allow_temp_roots();
    let dir = std::env::temp_dir().join(format!("moqui-git-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Fixture { context, entity, dir }
}

fn define(entity: &EntityFacade, id: &str, kind: &str, path: Option<&Path>, remote_url: Option<&str>) {
    let mut row = EntityValue::make(entity, super::GIT_REPOSITORY).unwrap();
    row.set("repositoryId", Value::string(id));
    row.set("repositoryKind", Value::string(kind));
    if let Some(path) = path {
        row.set("localPath", Value::string(path.to_string_lossy()));
    }
    if let Some(url) = remote_url {
        row.set("remoteUrl", Value::string(url));
    }
    row.create(entity).unwrap();
}

fn page(edit: usize) -> String {
    (1..=12)
        .map(|line| {
            if line == edit {
                format!("line {line} edited\n")
            } else {
                format!("line {line}\n")
            }
        })
        .collect()
}

/// Writes, reads, lists, versions, a diff, a move and deletes under `git://<id>/`. The first version's id.
fn scenario(resources: &ResourceFacade, id: &str) -> String {
    let a = format!("git://{id}/notes/a.md");
    let b = format!("git://{id}/notes/b.md");
    let root = format!("git://{id}/");
    assert_eq!(
        resources.stat(&root).unwrap().map(|stat| stat.is_file),
        Some(false),
        "empty root is a directory"
    );
    assert!(resources.list(&root).unwrap().is_empty());
    assert_eq!(resources.stat(&a).unwrap(), None);

    resources.write_bytes(&a, page(0).as_bytes()).unwrap();
    resources.write_bytes(&b, b"other\n").unwrap();
    resources.write_bytes(&a, page(5).as_bytes()).unwrap();
    // the same bytes again make no commit
    resources.write_bytes(&a, page(5).as_bytes()).unwrap();
    assert_eq!(resources.get(&a).unwrap().read_text().unwrap(), page(5));
    let stat = resources.stat(&a).unwrap().expect("a.md");
    assert!(stat.is_file);
    assert_eq!(stat.size, page(5).len() as u64);
    assert!(stat.last_modified.is_some());
    let names: Vec<String> = resources
        .list(&root)
        .unwrap()
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(names, ["notes"]);
    let notes: Vec<(String, bool)> = resources
        .list(&format!("git://{id}/notes"))
        .unwrap()
        .into_iter()
        .map(|entry| (entry.location, entry.is_file))
        .collect();
    assert_eq!(notes, [(a.clone(), true), (b.clone(), true)]);

    assert!(resources.supports_version(&a));
    let history = resources.version_history(&a).unwrap();
    assert_eq!(history.len(), 2, "{history:?}");
    let (second, first) = (history[0].version_name.clone(), history[1].version_name.clone());
    assert_eq!(history[0].previous_version_name.as_deref(), Some(first.as_str()));
    assert_eq!(resources.current_version(&a).unwrap().unwrap().version_name, second);
    assert_eq!(resources.root_version(&a).unwrap().unwrap().version_name, first);
    let next: Vec<String> = resources
        .next_versions(&a, &first)
        .unwrap()
        .into_iter()
        .map(|version| version.version_name)
        .collect();
    assert_eq!(next, std::slice::from_ref(&second));
    assert_eq!(
        resources.version_text(&a, &first).unwrap().as_deref(),
        Some(page(0).as_str())
    );
    assert_eq!(
        resources.version_text(&a, &first[..10]).unwrap().as_deref(),
        Some(page(0).as_str())
    );
    assert_eq!(resources.version_text(&a, "0000000").unwrap(), None);
    assert_eq!(resources.location_text(&format!("{a}#{first}")).unwrap(), page(0));
    let diff = resources.version_diff(&a, &first, &second).unwrap();
    assert_eq!((diff.stats.insertions, diff.stats.deletions), (1, 1));
    assert_eq!(resources.version_history(&b).unwrap().len(), 1);

    resources.rename(&a, &a).unwrap();
    assert_eq!(
        resources.version_history(&a).unwrap().len(),
        2,
        "a move onto itself makes no commit"
    );
    let moved = format!("git://{id}/archive/a.md");
    resources.rename(&a, &moved).unwrap();
    assert_eq!(resources.stat(&a).unwrap(), None);
    assert_eq!(resources.get(&moved).unwrap().read_text().unwrap(), page(5));
    let err = resources.delete(&format!("git://{id}/notes")).unwrap_err();
    assert!(err.to_string().contains("not empty"), "{err}");
    assert!(resources.delete(&moved).unwrap());
    assert!(!resources.delete(&moved).unwrap());
    let names: Vec<String> = resources
        .list(&root)
        .unwrap()
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(names, ["notes"], "the emptied archive directory is gone");
    // the deleted file's old versions are still in the history of its path
    assert_eq!(
        resources.version_text(&a, &first).unwrap().as_deref(),
        Some(page(0).as_str())
    );
    first
}

/// A text that is not UTF-8 is not compared with its bytes replaced, as an old version or as the current one.
#[test]
fn two_versions_that_are_not_utf8_are_not_compared() {
    let fixture = fixture("latin");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "texts", "db", None, None);
    let resources = fixture.context.factory().resource();
    let latin = "git://texts/latin.txt";
    for bytes in [&b"caf\xe9 1"[..], b"caf\xe9 2", b"cafe 3"] {
        resources.write_bytes(latin, bytes).unwrap();
    }
    let latins: Vec<String> = resources
        .version_history(latin)
        .unwrap()
        .into_iter()
        .map(|v| v.version_name)
        .collect();
    for (lhs, rhs) in [
        (&latins[2], &latins[1]),
        (&latins[1], &latins[0]),
        (&latins[1], &String::new()),
    ] {
        let err = resources.version_diff(latin, lhs, rhs).unwrap_err().to_string();
        assert!(err.contains(&format!("version {lhs} is not UTF-8")), "{err}");
    }
}

/// A directory with the same files at two paths is one object in git: it counts at each path, and a walk that may not
/// count every file and directory says so rather than answer with a part.
#[test]
fn a_size_counts_a_directory_at_each_of_its_paths_or_is_not_known() {
    let fixture = fixture("size");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "sizes", "db", None, None);
    let resources = fixture.context.factory().resource();
    for path in ["one/notes/a.txt", "two/notes/a.txt"] {
        resources.write_bytes(&format!("git://sizes/{path}"), b"12345").unwrap();
    }
    resources.write_bytes("git://sizes/two/b.txt", b"123").unwrap();
    assert_eq!(resources.tree_size("git://sizes/").unwrap(), 13);
    assert_eq!(resources.tree_size("git://sizes/two").unwrap(), 8);
    assert_eq!(resources.tree_size("git://sizes/two/b.txt").unwrap(), 3);
    assert_eq!(resources.tree_size("git://sizes/three").unwrap(), 0);
    let mut walk = SizeWalk::new(3, None);
    assert!(resources.tree_size_within("git://sizes/", &mut walk).is_err());
    assert!(walk.stopped());
}

#[test]
fn a_local_repository_is_a_bare_repository_on_disk() {
    let fixture = fixture("local");
    let _entered = fixture.context.enter();
    let path = fixture.dir.join("local.git");
    define(&fixture.entity, "notes", "local", Some(&path), None);
    let resources = fixture.context.factory().resource();
    scenario(resources, "notes");
    assert!(path.join("HEAD").is_file(), "created on first use");
    let repo = gix::open(&path).unwrap();
    assert!(repo.is_bare());
    let head = repo
        .find_reference("refs/heads/main")
        .unwrap()
        .into_fully_peeled_id()
        .unwrap();
    let commit = repo.find_commit(head).unwrap();
    assert_eq!(
        commit.message_raw_sloppy().to_string().lines().next(),
        Some("Delete archive/a.md")
    );
    // the head is the repository's state (GitRepositoryState), not its configuration row (D4)
    let read = |name: &str| {
        let _rows = super::rows_guard();
        fixture
            .entity
            .find(name)
            .unwrap()
            .eq("repositoryId", Value::string("notes"))
            .use_cache(false)
            .one()
            .unwrap()
            .unwrap()
    };
    assert_eq!(
        super::text(read(super::GIT_REPOSITORY_STATE).get("headCommitId")),
        Some(head.to_string())
    );
    if let Some(log) = git(&["--git-dir", &path.to_string_lossy(), "log", "--format=%s", "main"]) {
        assert_eq!(log.lines().count(), 5, "{log}");
    }
    // a commit moves the state's head and leaves the repository's row (its lastUpdatedStamp) as it was
    let stamp = |row: &EntityValue| row.get("lastUpdatedStamp").map(moqui_lib::object::to_plain_string);
    let before = stamp(&read(super::GIT_REPOSITORY));
    resources.write_bytes("git://notes/notes/c.md", b"one more\n").unwrap();
    let after = read(super::GIT_REPOSITORY_STATE);
    assert_ne!(
        super::text(after.get("headCommitId")),
        Some(head.to_string()),
        "a new head"
    );
    assert_eq!(
        stamp(&read(super::GIT_REPOSITORY)),
        before,
        "the repository's row is not written"
    );
}

/// An import from a caller's http(s) source connects only to a public address, the kind its source was checked for: a
/// name that resolves to loopback by the time of the fetch is refused at resolution, with no connection made.
#[test]
fn an_import_from_an_https_source_connects_only_to_a_public_address() {
    let fixture = fixture("db");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "wiki", "db", None, None);
    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    // a server on loopback, where the name localhost leads: the import must not reach it
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let refused = provider.import("wiki", Some(&format!("http://localhost:{port}/repo.git")));
    assert!(refused.is_err());
    assert!(
        matches!(listener.accept(), Err(err) if err.kind() == std::io::ErrorKind::WouldBlock),
        "the fetch connected to loopback"
    );
}

/// SEC-GIT-86: an import from a caller's source is fetched with no credential: a host that answers 401 is never offered
/// the token the administrator stored for the repository's own remoteUrl.
#[test]
fn an_import_from_a_callers_source_offers_no_stored_token() {
    use std::io::{Read as _, Write as _};
    let fixture = fixture_conf(
        "import-token",
        Some(r#"<moqui-conf><git-server webhook-private-network="true"/></moqui-conf>"#),
    );
    let _entered = fixture.context.enter();
    define(
        &fixture.entity,
        "tok",
        "db",
        None,
        Some("https://git.example.com/own.git"),
    );
    {
        let mut row = fixture
            .entity
            .find(super::GIT_REPOSITORY)
            .unwrap()
            .eq("repositoryId", Value::string("tok"))
            .one()
            .unwrap()
            .unwrap();
        row.set("username", Value::string("deploy"));
        row.set("accessToken", Value::string("STORED_TOKEN_9K"));
        row.update(&fixture.entity).unwrap();
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let kept = std::sync::Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming().take(4) {
            let Ok(mut stream) = stream else { break };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let mut head = [0u8; 8192];
            let read = stream.read(&mut head).unwrap_or(0);
            kept.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&head[..read]).into_owned());
            let _ = stream.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    let refused = provider.import("tok", Some(&format!("http://127.0.0.1:{port}/other.git")));
    assert!(refused.is_err());
    let token = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, "deploy:STORED_TOKEN_9K");
    let requests = seen.lock().unwrap().clone();
    assert!(!requests.is_empty(), "the source was asked");
    for request in &requests {
        assert!(
            !request.contains(&token) && !request.to_ascii_lowercase().contains("authorization:"),
            "{request}"
        );
    }
}

#[test]
fn a_db_repository_exports_and_imports_with_the_same_ids() {
    let fixture = fixture("db");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "wiki", "db", None, None);
    let resources = fixture.context.factory().resource();
    let first = scenario(resources, "wiki");
    let objects = fixture.entity.find(super::db::GIT_OBJECT).unwrap().list().unwrap();
    assert!(objects.len() > 10, "{} objects", objects.len());

    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    let export = fixture.dir.join("export.git");
    let (path, written) = provider.export("wiki", Some(&export.to_string_lossy())).unwrap();
    assert_eq!(path, export);
    assert!(written > 10);
    let store = fs::FsStore::open(&export).unwrap();
    let db_head = super::db::DbStore::new(fixture.entity.clone(), "wiki", super::db::object_cache())
        .read_ref("refs/heads/main")
        .unwrap();
    assert_eq!(store.read_ref("refs/heads/main").unwrap(), db_head);
    assert_eq!(
        ops::read_at(
            &store,
            &ObjectIdHex::parse(&first),
            &["notes".to_string(), "a.md".to_string()]
        )
        .unwrap(),
        Some(page(0).into_bytes())
    );
    if let Some(fsck) = git(&["--git-dir", &export.to_string_lossy(), "fsck", "--strict"]) {
        assert!(!fsck.contains("error"), "{fsck}");
    }

    define(&fixture.entity, "copy", "db", None, None);
    let (head, copied) = provider.import("copy", Some(&export.to_string_lossy())).unwrap();
    assert_eq!(Some(head.clone()), db_head.map(|id| id.to_string()));
    assert_eq!(copied, written);
    assert_eq!(
        resources.get("git://copy/notes/b.md").unwrap().read_text().unwrap(),
        "other\n"
    );
    define(&fixture.entity, "copy2", "db", None, None);
    let (head2, _) = provider.import("copy2", Some("git://copy")).unwrap();
    assert_eq!(head2, head);
    let err = provider.import("copy2", Some("git://copy2")).unwrap_err();
    assert!(err.to_string().contains("into itself"), "{err}");
}

/// A `db` repository's commit is written to a plain directory (plans/archive/Component-Deploy.md, Phase 3): the head of its
/// branch, or an earlier commit by a prefix of its id; the paths two commits differ by are named; a target that exists
/// is refused.
#[test]
fn write_tree_writes_a_commit_of_a_db_repository() {
    let fixture = fixture("write-tree");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "deploy", "db", None, None);
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    resources
        .write_bytes("git://deploy/component.xml", b"<component name=\"deploy\"/>")
        .unwrap();
    let first = provider.branch_head("deploy").unwrap().expect("a first commit");
    resources
        .write_bytes("git://deploy/service/deploy/DeployServices.xml", b"<services/>")
        .unwrap();
    let second = provider.branch_head("deploy").unwrap().expect("a second commit");
    assert_ne!(first, second);

    let head = fixture.dir.join("head");
    let written = provider.write_tree("deploy", None, &head).unwrap();
    assert_eq!(written.commit, second);
    assert_eq!(written.files, 2);
    assert!(written.skipped.is_empty(), "{:?}", written.skipped);
    assert_eq!(
        std::fs::read_to_string(head.join("component.xml")).unwrap(),
        "<component name=\"deploy\"/>"
    );
    assert_eq!(
        std::fs::read_to_string(head.join("service/deploy/DeployServices.xml")).unwrap(),
        "<services/>"
    );
    assert!(
        provider.write_tree("deploy", None, &head).is_err(),
        "a target that exists is refused"
    );

    let earlier = fixture.dir.join("earlier");
    let written = provider.write_tree("deploy", Some(&first[..12]), &earlier).unwrap();
    assert_eq!(written.commit, first);
    assert_eq!(written.files, 1);
    assert!(!earlier.join("service").exists());
    assert_eq!(
        provider.changed_paths("deploy", &first, &second).unwrap(),
        ["service/deploy/DeployServices.xml"]
    );
    assert!(provider.write_tree("nowhere", None, &fixture.dir.join("none")).is_err());
}

/// SEC-BOS-90: a mirror's fetch, a drive mirror's included, connects only to a public address: a URL that a drive's
/// manager pointed at an internal one is refused before anything is sent, unless `git-server`
/// `webhook-private-network` allows internal addresses, when the fetch tries to connect; and even then only to a host
/// of the deployer's list, if there is one, as a push mirror over ssh and a webhook.
#[test]
fn a_mirror_fetch_connects_only_to_public_addresses_unless_private_networks_are_allowed() {
    allow_temp_roots();
    moqui_lib::net::install_outbound_hosts(|| moqui_core::context::conf_env::setting("resource-facade@outbound-hosts"));
    for (conf, refused) in [
        ("", true),
        (
            r#"<moqui-conf><git-server webhook-private-network="true"/></moqui-conf>"#,
            false,
        ),
        (
            r#"<moqui-conf><git-server webhook-private-network="true"/>
                <resource-facade outbound-hosts="git.example.com"/></moqui-conf>"#,
            true,
        ),
        (
            r#"<moqui-conf><git-server webhook-private-network="true"/>
                <resource-facade outbound-hosts="127.0.0.1"/></moqui-conf>"#,
            false,
        ),
    ] {
        let context = ExecutionContextFactory::test_context_in(
            conf,
            moqui_core::service::ServicePools::idle(),
            moqui_core::context::framework_dir(),
        );
        let entity = moqui_core::testing::open();
        context.factory().set_entity(entity.clone());
        crate::install(context.factory()).unwrap();
        let dir = std::env::temp_dir().join(format!("moqui-git-mirror-internal-{refused}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let _entered = context.enter();
        // a listener on the loopback that answers nothing: whether the fetch connected is whether one is queued
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/x.git", listener.local_addr().unwrap());
        let mirror = dir.join("mirror.git");
        define(&entity, "mirror", "remote", Some(&mirror), Some(&url));
        let factory = std::sync::Arc::clone(context.factory());
        let fetched = std::thread::scope(|scope| {
            let fetch = scope.spawn(|| {
                let context = factory.new_context();
                let _entered = context.enter();
                let provider = crate::provider(&factory).expect("git provider");
                provider.fetch("mirror").map_err(|err| err.to_string())
            });
            // the client waits on the silent listener: once it connected, or was refused, close the listener's side
            let connected = loop {
                let ended = fetch.is_finished();
                if listener.accept().is_ok() {
                    break true;
                }
                if ended {
                    break false;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            drop(listener);
            (connected, fetch.join().unwrap())
        });
        let (connected, outcome) = fetched;
        assert!(outcome.is_err(), "nothing was fetched");
        assert_eq!(connected, !refused, "{outcome:?}");
        if conf.contains("outbound-hosts") {
            let named = |text: String| text.contains("resource-facade@outbound-hosts");
            assert_eq!(named(outcome.unwrap_err()), refused, "{conf}");
            let ssh = crate::mirror::ssh_address("127.0.0.1", true).map_err(|err| err.to_string());
            assert_eq!(ssh.err().is_some_and(named), refused, "{conf}");
            let hook = crate::service::hosting::deliver("http://127.0.0.1:1/hook", "push", "1", None, "{}");
            assert_eq!(hook.err().is_some_and(named), refused, "{conf}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_remote_repository_is_a_read_only_mirror_kept_by_fetch() {
    if git(&["--version"]).is_none() {
        eprintln!("skipped: a file:// fetch runs git-upload-pack, and git is not on the PATH");
        return;
    }
    // a file:// mirror is fetched only where private networks are allowed (SEC-BOS-90)
    let fixture = fixture_conf(
        "remote",
        Some(r#"<moqui-conf><git-server webhook-private-network="true"/></moqui-conf>"#),
    );
    let _entered = fixture.context.enter();
    let source = fixture.dir.join("source.git");
    define(&fixture.entity, "source", "local", Some(&source), None);
    let mirror = fixture.dir.join("mirror.git");
    let url = format!("file://{}", source.display());
    define(&fixture.entity, "mirror", "remote", Some(&mirror), Some(&url));
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    resources.write_bytes("git://source/doc.md", b"v1\n").unwrap();

    let err = resources.get("git://mirror/doc.md").unwrap().read_text().unwrap_err();
    assert!(err.to_string().contains("has not been fetched"), "{err}");
    let head = provider.fetch("mirror").unwrap().expect("a head");
    assert_eq!(
        resources.get("git://mirror/doc.md").unwrap().read_text().unwrap(),
        "v1\n"
    );
    let err = resources.write_bytes("git://mirror/doc.md", b"no").unwrap_err();
    assert!(err.to_string().contains("read-only mirror"), "{err}");

    resources.write_bytes("git://source/doc.md", b"v2\n").unwrap();
    // a fence that fails right before the refs move (a lease lost during the network read) moves none
    let fenced = fs::fetch(
        &mirror,
        &url,
        "main",
        &fs::Credentials::default(),
        Some(&fs::MirrorOptions::default()),
        None,
        &|| Err(moqui_core::context::Error::new("GitLeaseLost: fenced")),
    )
    .unwrap_err();
    assert!(fenced.message().starts_with("GitLeaseLost"), "{fenced}");
    assert_eq!(
        fs::FsStore::open(&mirror).unwrap().read_ref("refs/heads/main").unwrap(),
        Some(gix::ObjectId::from_hex(head.as_bytes()).unwrap()),
        "the mirror's branch did not move"
    );
    let newer = provider.fetch("mirror").unwrap().expect("a head");
    assert_ne!(newer, head);
    assert_eq!(
        resources.get("git://mirror/doc.md").unwrap().read_text().unwrap(),
        "v2\n"
    );
    assert_eq!(resources.version_history("git://mirror/doc.md").unwrap().len(), 2);

    // every branch and tag is mirrored, and one deleted at the source is deleted in the mirror
    let source_store = fs::FsStore::open(&source).unwrap();
    let head_id = gix::ObjectId::from_hex(newer.as_bytes()).unwrap();
    for name in ["refs/heads/feature", "refs/tags/v1.0"] {
        assert!(source_store.compare_and_set_ref(name, None, head_id).unwrap());
    }
    provider.fetch("mirror").unwrap();
    let mirrored = |prefix: &str| fs::FsStore::open(&mirror).unwrap().list_refs(prefix).unwrap();
    assert_eq!(
        mirrored("refs/"),
        [
            ("refs/heads/feature".to_string(), head_id),
            ("refs/heads/main".to_string(), head_id),
            ("refs/tags/v1.0".to_string(), head_id)
        ]
    );
    assert_eq!(
        source_store
            .update_refs(
                &[super::store::RefEdit {
                    name: "refs/heads/feature".into(),
                    expected: Some(head_id),
                    new: None
                }],
                true
            )
            .unwrap(),
        [RefOutcome::Updated]
    );
    provider.fetch("mirror").unwrap();
    assert_eq!(mirrored("refs/heads/"), [("refs/heads/main".to_string(), head_id)]);
    assert_eq!(mirrored("refs/tags/").len(), 1);

    fixture.entity.set_sim_active(true);
    let err = provider.fetch("mirror").unwrap_err();
    fixture.entity.set_sim_active(false);
    assert!(err.to_string().contains("sim mode"), "{err}");

    define(&fixture.entity, "imported", "db", None, Some(&url));
    let (imported, _) = provider.import("imported", None).unwrap();
    assert_eq!(imported, newer);
}

#[test]
fn refs_logs_commits_and_diffs_read_any_revision() {
    let fixture = fixture("browse");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "code", "db", None, None);
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    resources.write_bytes("git://code/src/a.rs", b"fn a() {}\n").unwrap();
    resources.write_bytes("git://code/README.md", b"# Code\n").unwrap();
    resources
        .write_bytes("git://code/src/a.rs", b"fn a() {\n    b();\n}\n")
        .unwrap();
    let head = provider.resolve_commit("code", "").unwrap().expect("a head");
    let store = super::db::DbStore::new(fixture.entity.clone(), "code", super::db::object_cache());
    assert!(store.compare_and_set_ref("refs/tags/v1", None, head).unwrap());

    let refs = provider.refs("code", "refs/").unwrap();
    assert_eq!(refs.branch, "main");
    assert_eq!(refs.head, Some(head));
    let names: Vec<(&str, super::browse::RefKind)> =
        refs.refs.iter().map(|info| (info.name.as_str(), info.kind)).collect();
    assert_eq!(
        names,
        [
            ("refs/heads/main", super::browse::RefKind::Branch),
            ("refs/tags/v1", super::browse::RefKind::Tag)
        ]
    );
    assert_eq!(refs.refs[1].commit.as_ref().map(|commit| commit.id), Some(head));
    // a ref outside the branches and tags (a mirror's fetch staged before its gate) is neither listed nor read by name
    assert!(store
        .compare_and_set_ref("refs/moqui-incoming/main", None, head)
        .unwrap());
    assert_eq!(provider.refs("code", "refs/").unwrap().refs.len(), 2);
    assert_eq!(
        provider.resolve_commit("code", "refs/moqui-incoming/main").unwrap(),
        None
    );
    assert_eq!(provider.resolve_commit("code", "refs/tags/v1").unwrap(), Some(head));

    let log = provider.log("code", "", &[], None, 50).unwrap();
    let summaries: Vec<&str> = log.commits.iter().map(|commit| commit.summary()).collect();
    assert_eq!(summaries, ["Update src/a.rs", "Create README.md", "Create src/a.rs"]);
    assert!(!log.more);
    let page = provider.log("code", "v1", &[], None, 1).unwrap();
    assert_eq!(page.commits.len(), 1);
    assert!(page.more);
    let next = provider
        .log("code", "v1", &[], Some(&page.commits[0].id.to_string()[..10]), 1)
        .unwrap();
    assert_eq!(next.commits[0].summary(), "Create README.md");
    let path = vec!["src".to_string(), "a.rs".to_string()];
    let of_path = provider.log("code", "", &path, None, 50).unwrap();
    assert_eq!(of_path.commits.len(), 2, "only the commits that changed src/a.rs");

    let short = &head.to_string()[..8];
    let (commit, changes) = provider.commit_changes("code", short).unwrap().expect("the head");
    assert_eq!(commit.id, head);
    assert!(commit.author.email.contains('@'), "{:?}", commit.author);
    assert_eq!(commit.committer, commit.author);
    let paths: Vec<&str> = changes.files.iter().map(|change| change.path.as_str()).collect();
    assert_eq!(paths, ["src/a.rs"]);
    let diffs = provider.commit_diffs("code", "HEAD", None).unwrap().unwrap();
    assert!(!diffs.cut);
    let one = provider
        .commit_diffs("code", "HEAD", Some("src/a.rs"))
        .unwrap()
        .unwrap();
    assert_eq!(one.files[0].0, diffs.files[0].0, "one file's diff by its path");
    let none = provider
        .commit_diffs("code", "HEAD", Some("README.md"))
        .unwrap()
        .unwrap();
    assert!(none.files.is_empty(), "a file the commit did not change");
    // a directory's files with their last commits, at the head and at an older commit named by its id
    let lasts = |revision: &str| {
        let listing = provider.tree("code", revision, &[], true).unwrap().unwrap();
        let named = |entry: &super::hosting::TreeEntry| {
            let last = entry.last.as_ref().expect("its last commit");
            (entry.name.clone(), last.summary().to_string())
        };
        listing.entries.iter().map(named).collect::<Vec<_>>()
    };
    let named = |name: &str, summary: &str| (name.to_string(), summary.to_string());
    let now = [named("src", "Update src/a.rs"), named("README.md", "Create README.md")];
    assert_eq!(lasts(""), now);
    assert_eq!(lasts(&head.to_string()), now);
    let listing = provider.tree("code", "", &[], false).unwrap().unwrap();
    assert!(
        listing.entries.iter().all(|entry| entry.last.is_none()),
        "not asked for"
    );
    let older = log.commits[1].id.to_string();
    assert_eq!(
        lasts(&older),
        [named("src", "Create src/a.rs"), named("README.md", "Create README.md")]
    );
    let diff = diffs.files[0].1.diff.as_ref().expect("a text diff");
    assert_eq!((diff.stats.insertions, diff.stats.deletions), (3, 1));
    assert_eq!(
        provider.blob_at("code", "v1", &["README.md".to_string()]).unwrap(),
        Some(b"# Code\n".to_vec())
    );
    assert_eq!(provider.resolve_commit("code", "no-such-branch").unwrap(), None);
}

#[test]
fn locations_name_their_repository_and_refuse_odd_paths() {
    let fixture = fixture("errors");
    let _entered = fixture.context.enter();
    let resources = fixture.context.factory().resource();
    let err = resources.stat("git://nosuch/x").unwrap_err();
    assert!(
        err.to_string().contains("git repository nosuch is not defined"),
        "{err}"
    );
    assert!(!resources.get("git://nosuch/x").unwrap().exists());
    let err = resources.stat("git://nosuch/../x").unwrap_err();
    assert!(err.to_string().contains("bad path"), "{err}");
    define(&fixture.entity, "odd", "elsewhere", None, None);
    let err = resources.stat("git://odd/x").unwrap_err();
    assert!(err.to_string().contains("must be remote, local or db"), "{err}");
    define(&fixture.entity, "plain", "db", None, None);
    let err = resources.rename("git://plain/a", "git://odd/a").unwrap_err();
    assert!(err.to_string().contains("between git repositories"), "{err}");
}

fn edit(name: &str, expected: Option<gix::ObjectId>, new: Option<gix::ObjectId>) -> RefEdit {
    RefEdit {
        name: name.to_string(),
        expected,
        new,
    }
}

/// Ref updates, ref listing and batch object operations, the same on each kind of store.
fn store_scenario(store: &dyn GitStore) {
    use RefOutcome::{Aborted, Stale, Updated};
    let a = store.write(Kind::Blob, b"a").unwrap();
    let b = store.write(Kind::Blob, b"b").unwrap();
    let c = store.write(Kind::Blob, b"c").unwrap();
    let main = "refs/heads/main";
    let tag = "refs/tags/v1_0";
    assert_eq!(
        store
            .update_refs(&[edit(tag, None, Some(b)), edit(main, None, Some(a))], true)
            .unwrap(),
        [Updated, Updated]
    );
    let all = |prefix: &str| store.list_refs(prefix).unwrap();
    assert_eq!(all("refs/"), [(main.to_string(), a), (tag.to_string(), b)]);
    assert_eq!(all("refs/tags/"), [(tag.to_string(), b)]);
    assert_eq!(
        all("refs/tags/v1_"),
        [(tag.to_string(), b)],
        "an underscore is not a wildcard"
    );
    assert!(all("refs/tags/v1x").is_empty());

    // one stale edit in an atomic update: nothing changes
    let mixed = [edit(main, Some(a), Some(c)), edit(tag, Some(c), Some(a))];
    assert_eq!(store.update_refs(&mixed, true).unwrap(), [Aborted, Stale]);
    assert_eq!(store.read_ref(main).unwrap(), Some(a));
    // the same edits one by one: the good one is made
    assert_eq!(store.update_refs(&mixed, false).unwrap(), [Updated, Stale]);
    assert_eq!(store.read_ref(main).unwrap(), Some(c));
    // a create of a ref that is there, a delete of one that is not
    assert_eq!(store.update_refs(&[edit(main, None, Some(a))], true).unwrap(), [Stale]);
    assert_eq!(
        store
            .update_refs(&[edit("refs/heads/gone", Some(a), None)], true)
            .unwrap(),
        [Stale]
    );
    assert_eq!(store.update_refs(&[edit(tag, Some(b), None)], true).unwrap(), [Updated]);
    assert_eq!(all("refs/"), [(main.to_string(), c)]);
    assert!(store.compare_and_set_ref(main, Some(c), a).unwrap());
    assert!(!store.compare_and_set_ref(main, Some(c), b).unwrap());

    let hex = a.to_string();
    assert_eq!(store.find_prefix(&hex[..8], 5).unwrap(), [a]);
    assert!(store.find_prefix("zz", 5).unwrap().is_empty());
    let unknown = gix::ObjectId::from_hex(b"0123456789012345678901234567890123456789").unwrap();
    let present = store.contains_many(&[a, unknown, c]).unwrap();
    assert_eq!(present, [a, c].into_iter().collect());
    let mut objects = [
        Ok((Kind::Blob, b"a".to_vec())),
        Ok((Kind::Blob, b"new 1".to_vec())),
        Ok((Kind::Blob, b"new 2".to_vec())),
        Ok((Kind::Blob, b"new 1".to_vec())),
    ]
    .into_iter();
    assert_eq!(
        store.write_batch(&mut objects).unwrap(),
        2,
        "two new objects, one repeated"
    );
    let new = super::store::object_id(Kind::Blob, b"new 2").unwrap();
    assert_eq!(store.find(&new).unwrap().map(|(_, data)| data), Some(b"new 2".to_vec()));
}

#[test]
fn ref_updates_and_batches_are_the_same_on_each_store() {
    store_scenario(&MemoryStore::default());
    let fixture = fixture("stores");
    let _entered = fixture.context.enter();
    let path = fixture.dir.join("store.git");
    let fs_store = fs::FsStore::init(&path, "main").unwrap();
    store_scenario(&fs_store);
    store_scenario(&super::db::DbStore::new(
        fixture.entity.clone(),
        "stores",
        super::db::object_cache(),
    ));

    // a delete of a packed ref (git pack-refs moves loose refs into packed-refs)
    let packed = fixture.dir.join("packed.git");
    let store = fs::FsStore::init(&packed, "main").unwrap();
    let a = store.write(Kind::Blob, b"a").unwrap();
    assert!(store.compare_and_set_ref("refs/tags/old", None, a).unwrap());
    if git(&["--git-dir", &packed.to_string_lossy(), "pack-refs", "--all"]).is_some() {
        assert!(!packed.join("refs/tags/old").exists(), "packed");
        let store = fs::FsStore::open(&packed).unwrap();
        assert_eq!(
            store.list_refs("refs/tags/").unwrap(),
            [("refs/tags/old".to_string(), a)]
        );
        assert_eq!(
            store
                .update_refs(&[edit("refs/tags/old", Some(a), None)], true)
                .unwrap(),
            [RefOutcome::Updated]
        );
        assert!(store.list_refs("refs/").unwrap().is_empty());
        assert_eq!(
            fs::FsStore::open(&packed).unwrap().read_ref("refs/tags/old").unwrap(),
            None
        );
    }
}

/// The output of the git command line, or `None` when git is not installed.
fn git(args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git").args(args).output().ok()?;
    Some(String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr))
}

struct ObjectIdHex;

impl ObjectIdHex {
    fn parse(hex: &str) -> gix::ObjectId {
        gix::ObjectId::from_hex(hex.as_bytes()).unwrap()
    }
}

/// The rows of a db repository: id to (storage, kind).
fn rows_of(entity: &EntityFacade, id: &str) -> std::collections::HashMap<String, (String, String)> {
    let _rows = super::rows_guard();
    entity
        .find("moqui.resource.GitObject")
        .unwrap()
        .eq("repositoryId", Value::string(id))
        .list()
        .unwrap()
        .iter()
        .map(|row| {
            let text = |name: &str| {
                row.get(name)
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            };
            (text("objectId"), (text("storage"), text("objectType")))
        })
        .collect()
}

fn gc_options(dry_run: bool) -> super::gc::GcOptions {
    let mut options = super::gc::GcOptions::from_conf(dry_run, std::time::Duration::from_secs(120));
    options.reflog_millis = 0;
    options
}

#[test]
fn protected_version_survives_removal_of_an_unreachable_git_object() {
    use moqui_core::resource::protected::{protect, read_verified, Evidence, Reliance};
    let fixture = fixture("protected");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "proofs", "db", None, None);
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let resources = fixture.context.factory().resource();
    let path = "git://proofs/proof.txt";
    resources.write_bytes(path, b"superseded").unwrap();
    let store = super::db::DbStore::new(fixture.entity.clone(), "proofs", super::db::object_cache());
    let issued = store.write(Kind::Blob, b"issued").unwrap();
    let (_, reviewed) = store.find(&issued).unwrap().unwrap();
    let use_ = Reliance {
        record_entity_name: "moqui.test.Action".into(),
        record_id: "A".into(),
        purpose: "decision".into(),
        audience: "reviewers".into(),
        retain_until: None,
    };
    let version = protect(&fixture.entity, &use_, Evidence::Current(&reviewed), |_, _| Ok(true)).unwrap();
    store.stamp_all(jiff::Timestamp::now().as_millisecond() - 30 * 24 * 60 * 60 * 1000);
    let outcome = provider.gc(Some("proofs"), &gc_options(false)).unwrap();
    assert_eq!(outcome[0].1.as_ref().unwrap().deleted, 1);
    assert!(!rows_of(&fixture.entity, "proofs").contains_key(&issued.to_string()));
    assert_eq!(
        read_verified(&fixture.entity, &version.use_id, |_, _| Ok(true)).unwrap(),
        b"issued"
    );
}

/// What a change brought is kept while who pushed it is read from its refs, however old it is.
#[test]
fn gc_keeps_the_tips_of_a_change_whose_pushers_are_not_all_noted() {
    let fixture = fixture("gc-pushers");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "pushers", "db", None, None);
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let resources = fixture.context.factory().resource();
    resources.write_bytes("git://pushers/a.txt", b"a").unwrap();
    let store = super::db::DbStore::new(fixture.entity.clone(), "pushers", super::db::object_cache());
    let s = Value::string;
    let mut brought = Vec::new();
    for (id, status, left_out) in [
        ("capped", "done", s("Y")),
        ("early", "failed", Value::Null),
        ("noted", "failed", s("N")),
        ("done", "done", Value::Null),
    ] {
        let tip = store.write(Kind::Blob, id.as_bytes()).unwrap().to_string();
        let mut update = fixture.entity.make_value("moqui.resource.GitUpdate").unwrap();
        for (name, value) in [
            ("updateId", s(id)),
            ("repositoryId", s("pushers")),
            ("userId", s("someone")),
            ("ecaStatus", s(status)),
            ("pushersLeftOut", left_out),
            ("updateDate", Value::I64(1_000_000_000_000)),
        ] {
            update.set(name, value);
        }
        update.create(&fixture.entity).unwrap();
        let mut reference = fixture.entity.make_value("moqui.resource.GitUpdateRef").unwrap();
        for (name, value) in [
            ("updateId", id),
            ("refName", "refs/heads/gone"),
            ("newObjectId", &tip),
            ("result", "ok"),
        ] {
            reference.set(name, Value::string(value));
        }
        reference.create(&fixture.entity).unwrap();
        brought.push((id, tip));
    }
    store.stamp_all(jiff::Timestamp::now().as_millisecond() - 30 * 24 * 60 * 60 * 1000);
    provider.gc(Some("pushers"), &gc_options(false)).unwrap()[0]
        .1
        .as_ref()
        .unwrap();
    let rows = rows_of(&fixture.entity, "pushers");
    let kept: Vec<&str> = brought
        .iter()
        .filter(|(_, tip)| rows.contains_key(tip))
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(kept, ["capped", "early"]);
}

#[test]
fn gc_deletes_what_no_ref_reaches_and_repacks_the_rest() {
    let fixture = fixture("gc");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "gc", "db", None, None);
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    // ten versions of a file, as a wiki page's saves are: whole rows
    let text = |version: usize| -> String {
        (0..400)
            .map(|line| {
                if line == version * 7 {
                    format!("line {line}, version {version}\n")
                } else {
                    format!("line {line} of a page\n")
                }
            })
            .collect()
    };
    for version in 0..10 {
        resources
            .write_bytes("git://gc/page.md", text(version).as_bytes())
            .unwrap();
    }
    let store = super::db::DbStore::new(fixture.entity.clone(), "gc", super::db::object_cache());
    // a branch with a file of its own, then the branch deleted: unreachable
    let author = ops::Author {
        name: "Test".into(),
        email: "test@example.com".into(),
        user_id: None,
        seconds: None,
    };
    let main = store.read_ref("refs/heads/main").unwrap().unwrap();
    store
        .update_refs(
            &[RefEdit {
                name: "refs/heads/feature".into(),
                expected: None,
                new: Some(main),
            }],
            true,
        )
        .unwrap();
    let lost = store.write(Kind::Blob, b"only on the feature branch\n").unwrap();
    ops::commit(&store, "feature", &author, |_| {
        Ok(Some((
            vec![ops::Edit::Put(
                vec!["feature.txt".into()],
                gix::objs::tree::EntryKind::Blob,
                lost,
            )],
            "Feature".into(),
        )))
    })
    .unwrap()
    .unwrap();
    let feature = store.read_ref("refs/heads/feature").unwrap().unwrap();
    store
        .update_refs(
            &[RefEdit {
                name: "refs/heads/feature".into(),
                expected: Some(feature),
                new: None,
            }],
            true,
        )
        .unwrap();
    // an unreachable blob that a writer references again keeps
    let kept = store.write(Kind::Blob, b"referenced again\n").unwrap();
    let month_ago = jiff::Timestamp::now().as_millisecond() - 30 * 24 * 60 * 60 * 1000;
    store.stamp_all(month_ago);
    store.freshen(&[kept]).unwrap();
    let before = rows_of(&fixture.entity, "gc");
    assert!(before.values().all(|(storage, _)| storage == "zlib"));

    // a dry run counts and changes nothing
    let dry = provider.gc(Some("gc"), &gc_options(true)).unwrap();
    let report = dry[0].1.as_ref().unwrap();
    assert_eq!(
        report.deleted, 3,
        "the blob, tree and commit of the feature: {report:?}"
    );
    assert_eq!(rows_of(&fixture.entity, "gc").len(), before.len());

    let outcome = provider.gc(Some("gc"), &gc_options(false)).unwrap();
    let report = outcome[0].1.as_ref().unwrap();
    assert_eq!(report.deleted, 3, "{report:?}");
    assert!(report.repacked >= 8, "{report:?}");
    assert!(report.saved_bytes > 0, "{report:?}");
    let after = rows_of(&fixture.entity, "gc");
    assert!(!after.contains_key(&lost.to_string()));
    assert!(!after.contains_key(&feature.to_string()));
    assert!(after.contains_key(&kept.to_string()));
    let deltas = after
        .values()
        .filter(|(storage, kind)| storage == "delta" && kind == "blob")
        .count();
    assert!(deltas >= 8, "{deltas} blob deltas");
    // every version still reads, through a cache of its own
    let fresh = super::db::DbStore::new(fixture.entity.clone(), "gc", super::db::object_cache());
    let history = resources.version_history("git://gc/page.md").unwrap();
    assert_eq!(history.len(), 10);
    for version in &history {
        let read = resources
            .read_version("git://gc/page.md", &version.version_name)
            .unwrap()
            .unwrap();
        assert!(String::from_utf8(read).unwrap().starts_with("line 0"));
    }
    assert_eq!(resources.get("git://gc/page.md").unwrap().read_text().unwrap(), text(9));
    for id in after.keys() {
        let id = gix::ObjectId::from_hex(id.as_bytes()).unwrap();
        assert!(fresh.find(&id).unwrap().is_some(), "{id} reads");
    }
    let fsck = provider
        .fsck("gc", std::time::Instant::now() + std::time::Duration::from_secs(60))
        .unwrap();
    assert!(fsck.errors.is_empty(), "{:?}", fsck.errors);
    assert_eq!(fsck.checked, after.len());
    {
        let _rows = super::rows_guard();
        let row = fixture
            .entity
            .find(super::GIT_REPOSITORY_STATE)
            .unwrap()
            .eq("repositoryId", Value::string("gc"))
            .one()
            .unwrap()
            .unwrap();
        assert_eq!(
            row.get("objectCount").map(moqui_lib::object::to_plain_string),
            Some(after.len().to_string())
        );
        assert!(row
            .get("lastGcResult")
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
            .contains("deleted 3"));
        assert!(moqui_core::cluster::lock::Name::new("GitCollect", "gc")
            .holder(&fixture.entity)
            .unwrap()
            .is_none());
    }

    // a second run has nothing to do
    let again = provider.gc(Some("gc"), &gc_options(false)).unwrap();
    let report = again[0].1.as_ref().unwrap();
    assert_eq!((report.deleted, report.repacked), (0, 0), "{report:?}");

    // a repository whose refs reach a missing object is not collected
    {
        let _rows = super::rows_guard();
        let head = store.read_ref("refs/heads/main").unwrap().unwrap();
        let tree = ops::read_commit(&store, &head).unwrap().tree;
        fixture
            .entity
            .find("moqui.resource.GitObject")
            .unwrap()
            .eq("repositoryId", Value::string("gc"))
            .eq("objectId", Value::string(tree.to_string()))
            .delete_all()
            .unwrap();
    }
    let damaged = provider.gc(Some("gc"), &gc_options(false)).unwrap();
    let err = damaged[0].1.as_ref().unwrap_err();
    assert!(err.message().contains("missing object"), "{}", err.message());
}

/// The patterns are added up to the lines that are read, and past them refused, with nothing committed. A file that is in
/// LFS already reads as its content whatever the attributes say.
#[test]
fn lfs_patterns_are_added_up_to_what_is_read() {
    let fixture = fixture("lfs-limits");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "many", "db", None, None);
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let lines = |count: usize| -> String { (0..count).map(|at| format!("media/{at}.bin filter=lfs\n")).collect() };
    let attributes = "git://many/.gitattributes";
    resources.write_bytes(attributes, lines(9_999).as_bytes()).unwrap();
    assert!(provider.setup_lfs("many", &["*.mp4"]).unwrap().is_some());
    let film = b"a film".repeat(100);
    resources.write_bytes("git://many/film.mp4", &film).unwrap();
    let err = provider.setup_lfs("many", &["*.mov"]).unwrap_err();
    assert!(
        err.message().contains("over 10000 lines on filter"),
        "{}",
        err.message()
    );
    let read = |location: &str| resources.get(location).unwrap().read_bytes().unwrap();
    assert_eq!(read(attributes).iter().filter(|&&byte| byte == b'\n').count(), 10_000);

    // one pushed past the limit is not read: what is in LFS reads on, and a new file is an ordinary object
    resources.write_bytes(attributes, lines(10_001).as_bytes()).unwrap();
    assert_eq!(read("git://many/film.mp4"), film);
    resources.write_bytes("git://many/media/1.bin", &film).unwrap();
    assert_eq!(read("git://many/media/1.bin"), film);
    let store = super::db::DbStore::new(fixture.entity.clone(), "many", super::db::object_cache());
    let head = store.read_ref("refs/heads/main").unwrap().unwrap();
    let tree = ops::read_commit(&store, &head).unwrap().tree;
    let object = |path: &[&str]| {
        let path: Vec<String> = path.iter().map(|part| (*part).to_string()).collect();
        let (_, blob) = ops::resolve(&store, &tree, &path).unwrap().unwrap();
        ops::object(&store, &blob, Kind::Blob).unwrap()
    };
    assert_eq!(object(&["media", "1.bin"]), film);
    assert_ne!(object(&["film.mp4"]), film, "its pointer");
}

#[test]
fn lfs_files_through_git_locations_are_content_blobs_behind_pointers() {
    let fixture = fixture("lfs-files");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "site", "db", None, None);
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let patterns = super::attributes::DEFAULT_LFS_PATTERNS;
    let before = provider.setup_lfs("site", &patterns).unwrap().unwrap();
    assert!(
        provider.setup_lfs("site", &patterns).unwrap().is_none(),
        "the patterns are there"
    );
    let image: Vec<u8> = (0..300_000u32).map(|n| (n * 17 % 253) as u8).collect();
    resources.write_bytes("git://site/images/logo.png", &image).unwrap();
    resources.write_bytes("git://site/readme.md", b"# Site\n").unwrap();

    // the commit holds a pointer; the content is a blob of the repository
    let store = super::db::DbStore::new(fixture.entity.clone(), "site", super::db::object_cache());
    let head = store.read_ref("refs/heads/main").unwrap().unwrap();
    let tree = ops::read_commit(&store, &head).unwrap().tree;
    let path = |text: &str| text.split('/').map(str::to_string).collect::<Vec<_>>();
    let (_, pointer_blob) = ops::resolve(&store, &tree, &path("images/logo.png")).unwrap().unwrap();
    let pointer = ops::object(&store, &pointer_blob, Kind::Blob).unwrap();
    let oid = moqui_core::resource::blob::blob_id(&image);
    assert_eq!(
        super::server::lfs::pointer(&pointer),
        Some((oid.clone(), image.len() as u64))
    );
    let (_, readme) = ops::resolve(&store, &tree, &path("readme.md")).unwrap().unwrap();
    assert_eq!(ops::object(&store, &readme, Kind::Blob).unwrap(), b"# Site\n");
    assert_eq!(
        provider.blob_at("site", "HEAD", &path("images/logo.png")).unwrap(),
        Some(image.clone())
    );
    let listing = provider.tree("site", "HEAD", &path("images"), true).unwrap().unwrap();
    assert_eq!(listing.entries[0].size, Some(image.len() as u64));
    assert_eq!(listing.entries[0].lfs_oid.as_deref(), Some(oid.as_str()));
    let unlinked = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 999999\n",
        "0".repeat(64)
    );
    resources
        .write_bytes("git://site/unlinked.txt", unlinked.as_bytes())
        .unwrap();
    assert_eq!(
        provider.blob_at("site", "HEAD", &path("unlinked.txt")).unwrap(),
        Some(unlinked.as_bytes().to_vec())
    );
    let listing = provider.tree("site", "HEAD", &[], true).unwrap().unwrap();
    let unlinked_entry = listing
        .entries
        .iter()
        .find(|entry| entry.name == "unlinked.txt")
        .unwrap();
    assert_eq!(unlinked_entry.size, Some(unlinked.len() as u64));
    assert!(unlinked_entry.lfs_oid.is_none());

    // read, stat and open give the content
    assert_eq!(
        resources
            .get("git://site/images/logo.png")
            .unwrap()
            .read_bytes()
            .unwrap(),
        image
    );
    assert_eq!(
        resources.stat("git://site/images/logo.png").unwrap().unwrap().size,
        image.len() as u64
    );
    let opened = resources.open("git://site/images/logo.png").unwrap().unwrap();
    assert_eq!(opened.source.read_at(299_990, 100).unwrap(), image[299_990..]);
    assert_eq!(opened.source.tag(), Some(format!("sha256-{oid}")));

    // the branch put back to before the file, and old, its LFS object goes, then its content
    let now = store.read_ref("refs/heads/main").unwrap();
    let edit = RefEdit {
        name: "refs/heads/main".into(),
        expected: now,
        new: Some(before),
    };
    assert_eq!(store.update_refs(&[edit], true).unwrap(), [RefOutcome::Updated]);
    {
        // as a push would leave it (the head is the repository's state)
        let _rows = super::rows_guard();
        let mut row = EntityValue::make(&fixture.entity, super::GIT_REPOSITORY_STATE).unwrap();
        row.set("repositoryId", Value::string("site"));
        row.set("headCommitId", Value::string(before.to_string()));
        row.create_or_update(&fixture.entity).unwrap();
    }
    provider.refresh("site");
    let month_ago = jiff::Timestamp::now().as_millisecond() - 30 * 24 * 60 * 60 * 1000;
    store.stamp_all(month_ago);
    {
        let _rows = super::rows_guard();
        let mut row = fixture
            .entity
            .find("moqui.resource.GitLfsObject")
            .unwrap()
            .eq("repositoryId", Value::string("site"))
            .one()
            .unwrap()
            .unwrap();
        row.set(
            "uploadedDate",
            moqui_lib::object::basic_convert(&Value::I64(month_ago), "Timestamp").value,
        );
        row.update(&fixture.entity).unwrap();
    }
    let outcome = provider.gc(Some("site"), &gc_options(false)).unwrap();
    let report = outcome[0].1.as_ref().unwrap();
    assert_eq!(report.lfs_deleted, 1, "{report:?}");
    let blobs = moqui_core::resource::blob::BlobStore::new(fixture.entity.clone());
    let gc = blobs
        .collect(jiff::Timestamp::now().as_millisecond() + 1000, false)
        .unwrap();
    assert_eq!((gc.blobs, gc.bytes), (1, image.len() as u64));
}

/// Content the database has as a blob already (a file that arrived in parts) is that blob in a `db` repository, as an LFS
/// object and as a large object, and is streamed into a repository on the disk.
#[test]
fn stored_content_is_committed_with_no_copy_where_the_database_keeps_it() {
    use moqui_core::resource::blob::{BlobStore, CONTENT_BLOB, CONTENT_BLOB_CHUNK};
    let fixture = fixture("stored-content");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "kept", "db", None, None);
    define(&fixture.entity, "disk", "local", None, None);
    let resources = fixture.context.factory().resource();
    crate::provider(fixture.context.factory())
        .unwrap()
        .setup_lfs("kept", &["*.mp4"])
        .unwrap();
    let blobs = BlobStore::new(fixture.entity.clone());
    let content: Vec<u8> = (0..9_000_000u32).map(|n| (n * 7 % 251) as u8).collect();
    let info = blobs.put_bytes(&content).unwrap();
    let rows = |entity: &str| {
        let _rows = super::rows_guard();
        fixture.entity.find(entity).unwrap().list().unwrap().len()
    };
    let before = (rows(CONTENT_BLOB), rows(CONTENT_BLOB_CHUNK));
    for location in ["git://kept/film.mp4", "git://kept/film.bin", "git://disk/film.mp4"] {
        resources
            .write_source(location, blobs.source(&info), Some("a film"), true)
            .unwrap();
        assert_eq!(
            (rows(CONTENT_BLOB), rows(CONTENT_BLOB_CHUNK)),
            before,
            "{location}: one blob"
        );
        assert!(
            resources.location_bytes(location).unwrap().unwrap() == content,
            "{location}"
        );
        let version = resources.current_version(location).unwrap().unwrap();
        assert_eq!(version.note.as_deref(), Some("a film"));
    }
}

/// A pinned revision of an LFS file (`location#version`) opens by range from its content blob with its oid as the
/// strong tag, never read whole (`plans/archive/Maps.md` §5); the content address tells an LFS object from a git object, at
/// the head and at a version.
#[test]
fn a_version_of_an_lfs_file_opens_by_range_and_names_its_object() {
    use moqui_core::context::ContentKind;
    let fixture = fixture("lfs-version");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "maps", "db", None, None);
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    provider
        .setup_lfs("maps", &super::attributes::DEFAULT_LFS_PATTERNS)
        .unwrap();
    let first: Vec<u8> = (0..300_000u32).map(|n| (n * 7 % 251) as u8).collect();
    let second: Vec<u8> = first.iter().rev().copied().collect();
    let location = "git://maps/world.pmtiles";
    resources.write_bytes(location, &first).unwrap();
    let pinned = resources.current_version(location).unwrap().unwrap().version_name;
    resources.write_bytes(location, &second).unwrap();
    resources.write_bytes("git://maps/style.json", b"{}").unwrap();

    let (first_oid, second_oid) = (
        moqui_core::resource::blob::blob_id(&first),
        moqui_core::resource::blob::blob_id(&second),
    );
    let at_version = format!("{location}#{pinned}");
    let opened = resources.open(&at_version).unwrap().unwrap();
    assert_eq!(opened.stat.size, first.len() as u64);
    assert_eq!(
        opened.source.tag(),
        Some(format!("sha256-{first_oid}")),
        "a content blob, not the whole version"
    );
    assert_eq!(opened.source.read_at(123_456, 1000).unwrap(), first[123_456..124_456]);
    assert_eq!(resources.read_version(location, &pinned).unwrap(), Some(first.clone()));

    // each address has the tag its content is opened with, the checksum a pinned response compares
    let address = |location: &str| {
        let address = resources.content_address(location).unwrap().unwrap();
        let opened = resources.open(location).unwrap().unwrap();
        assert_eq!(opened.source.tag().as_deref(), Some(address.tag.as_str()), "{location}");
        assert_eq!(opened.stat.size, address.size, "{location}");
        address
    };
    let head = address(location);
    assert_eq!(
        (head.kind, head.id, head.size),
        (ContentKind::GitLfs, second_oid, second.len() as u64)
    );
    let old = address(&at_version);
    assert_eq!((old.kind, old.id), (ContentKind::GitLfs, first_oid.clone()));
    assert_eq!(old.tag, format!("sha256-{first_oid}"));
    let style = address("git://maps/style.json");
    assert_eq!((style.kind, style.size), (ContentKind::GitObject, 2));
    assert_eq!(style.tag, format!("git-{}", style.id));
    // an LFS pointer whose content the repository does not have is a git object: the pointer is what reads
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 999999\n",
        "0".repeat(64)
    );
    resources
        .write_bytes("git://maps/missing.txt", pointer.as_bytes())
        .unwrap();
    let missing = address("git://maps/missing.txt");
    assert_eq!(
        (missing.kind, missing.size),
        (ContentKind::GitObject, pointer.len() as u64)
    );
    assert!(resources.content_address("git://maps/none.pmtiles").unwrap().is_none());
    assert!(resources.open(&format!("{location}#0000000")).unwrap().is_none());

    // a `db` repository's large object that is not in LFS: a version of it is read by range from its content blob
    let raw = "git://maps/raw.bin";
    let large: Vec<u8> = (0..9 * 1024 * 1024u32).map(|n| (n * 13 % 251) as u8).collect();
    resources.write_bytes(raw, &large).unwrap();
    let pinned = resources.current_version(raw).unwrap().unwrap().version_name;
    resources.write_bytes(raw, b"replaced").unwrap();
    let opened = resources.open(&format!("{raw}#{pinned}")).unwrap().unwrap();
    assert_eq!(opened.stat.size, large.len() as u64);
    assert_eq!(
        opened.source.tag(),
        Some(format!("sha256-{}", moqui_core::resource::blob::blob_id(&large)))
    );
    assert_eq!(
        opened.source.read_at(8_000_000, 64).unwrap(),
        large[8_000_000..8_000_064]
    );
    let address = address(&format!("{raw}#{pinned}"));
    assert_eq!(
        (address.kind, address.size),
        (ContentKind::GitObject, large.len() as u64)
    );
    // a db repository's large object is opened from its content blob, and its address has that tag
    assert_eq!(
        address.tag,
        format!("sha256-{}", moqui_core::resource::blob::blob_id(&large))
    );
}

/// A version of a file in a `local` (filesystem) repository that is not in LFS: its object is deflated, so it is read
/// whole on the first read, tagged by its blob id, as its content address says.
#[test]
fn a_version_in_a_local_repository_is_read_whole_and_tagged_by_its_blob() {
    use moqui_core::context::ContentKind;
    let fixture = fixture("local-version");
    let _entered = fixture.context.enter();
    let path = fixture.dir.join("maps.git");
    define(&fixture.entity, "atlas", "local", Some(&path), None);
    let resources = fixture.context.factory().resource();
    let location = "git://atlas/style.json";
    resources.write_bytes(location, b"{\"v\":1}").unwrap();
    let pinned = resources.current_version(location).unwrap().unwrap().version_name;
    resources.write_bytes(location, b"{\"v\":22}").unwrap();
    let at_version = format!("{location}#{pinned}");
    let opened = resources.open(&at_version).unwrap().unwrap();
    let address = resources.content_address(&at_version).unwrap().unwrap();
    assert_eq!(
        (address.kind, address.size, opened.stat.size),
        (ContentKind::GitObject, 7, 7)
    );
    assert_eq!(opened.source.tag(), Some(format!("git-{}", address.id)));
    assert_eq!(address.tag, format!("git-{}", address.id));
    assert_eq!(opened.source.read_at(2, 100).unwrap(), b"v\":1}");
    assert_eq!(resources.content_address(location).unwrap().unwrap().size, 8);
}

type GcHook = std::sync::Arc<dyn Fn() + Send + Sync>;

static LOCAL_GC_HOOK: std::sync::Mutex<Option<(String, GcHook)>> = std::sync::Mutex::new(None);

/// Called by the gc of a local repository after its new pack is in place and before it deletes what that replaced.
pub(super) fn local_gc_hook(repository_id: &str) {
    let hook = moqui_lib::sync::lock(&LOCAL_GC_HOOK)
        .as_ref()
        .filter(|(id, _)| id == repository_id)
        .map(|(_, hook)| std::sync::Arc::clone(hook));
    if let Some(hook) = hook {
        hook();
    }
}

/// Run `hook` at [`local_gc_hook`] for `repository_id` (`None` to stop).
pub(super) fn set_local_gc_hook(repository_id: &str, hook: Option<GcHook>) {
    *moqui_lib::sync::lock(&LOCAL_GC_HOOK) = hook.map(|hook| (repository_id.to_string(), hook));
}

/// The Rust services register at the `moqui_git::` locations the service files name, and at no other.
#[test]
fn the_services_register_at_the_locations_the_service_files_name() {
    let mut map = std::collections::BTreeMap::new();
    crate::service::register(&mut map).unwrap();
    let registered: Vec<&str> = map.keys().copied().collect();
    let dir = moqui_core::context::framework_dir().join("service/org/moqui");
    let mut named = Vec::new();
    for file in [
        "git/GitServices.xml",
        "git/GitReviewServices.xml",
        "git/GitRestServices.xml",
    ] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        named.extend(
            text.split("location=\"")
                .skip(1)
                .filter_map(|rest| rest.split_once('"').map(|(location, _)| location.to_string()))
                .filter(|location| location.starts_with("moqui_git::")),
        );
    }
    named.sort_unstable();
    named.dedup();
    assert_eq!(registered, named);
}

fn cached(provider: &super::GitProvider, id: &str) -> bool {
    moqui_lib::sync::read(&provider.inner.repos).contains_key(id)
}

/// A transaction cache frame answers a find by key with the row it read before, so a repository opened in one can
/// be of a row another thread has changed and committed since (a gitECA rule's service, after the default branch
/// was switched for a commit and switched back): it is that transaction's alone, and the next open reads the row.
#[test]
fn a_repository_opened_in_a_transaction_cache_frame_is_not_kept_open() {
    use moqui_core::transaction::TransactionAttribute;
    let fixture = fixture("txcache");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "kept", "db", None, None);
    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    let tx = fixture.entity.transactions_for(super::GIT_REPOSITORY).unwrap();
    let result: Result<(), moqui_lib::error::Error> = tx.run(TransactionAttribute::Cache, None, || {
        assert!(tx.cache_frame().is_some(), "a transaction cache frame");
        // the frame reads the row, and keeps it
        assert_eq!(provider.definition("kept").unwrap().branch, super::DEFAULT_BRANCH);
        // another thread names another default branch, committed at once
        let (other, entity) = (provider.clone(), fixture.entity.clone());
        std::thread::spawn(move || {
            let mut row = EntityValue::make(&entity, super::GIT_REPOSITORY).unwrap();
            row.set("repositoryId", Value::string("kept"));
            row.set("branch", Value::string("work"));
            row.update(&entity).unwrap();
            other.refresh("kept");
        })
        .join()
        .unwrap();
        let opened = provider.repo("kept").unwrap();
        assert_eq!(
            opened.definition.branch,
            super::DEFAULT_BRANCH,
            "the frame still reads the row it kept"
        );
        assert!(
            !cached(&provider, "kept"),
            "what the frame opened is not kept for other threads"
        );
        Ok(())
    });
    result.unwrap();
    assert_eq!(provider.repo("kept").unwrap().definition.branch, "work");
    assert!(cached(&provider, "kept"), "kept open once read outside the frame");
}

#[test]
fn a_repository_whose_row_changes_in_a_transaction_is_not_kept_open_until_it_ends() {
    use moqui_core::transaction::TransactionAttribute;
    let fixture = fixture("refresh");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "flow", "db", None, None);
    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    provider.repo("flow").unwrap();
    assert!(cached(&provider, "flow"), "kept open outside a transaction");

    for commit in [true, false] {
        let tx = fixture.entity.transactions_for(super::GIT_REPOSITORY).unwrap();
        let result: Result<(), moqui_lib::error::Error> = tx.run(TransactionAttribute::UseOrBegin, None, || {
            provider.refresh("flow");
            provider.repo("flow").unwrap();
            assert!(!cached(&provider, "flow"), "not kept by the changing thread");
            // another thread (a gitECA post event) reads the committed row: it is not kept either
            let other = provider.clone();
            std::thread::spawn(move || {
                other.repo("flow").unwrap();
                assert!(!cached(&other, "flow"), "not kept by another thread");
            })
            .join()
            .unwrap();
            if commit {
                Ok(())
            } else {
                Err(moqui_lib::error::Error::new("roll back"))
            }
        });
        assert_eq!(result.is_ok(), commit);
        assert!(
            !cached(&provider, "flow"),
            "forgotten when the transaction ended (commit {commit})"
        );
        provider.repo("flow").unwrap();
        assert!(
            cached(&provider, "flow"),
            "kept open again once it ended (commit {commit})"
        );
    }
}

/// The provider refuses a write, delete, move or restore at a location with a `#` itself, for a call that reaches it
/// past the resource facade (a change set target, a native caller): the facade cuts a location at its `#`, so the write
/// would change another file (SEC-PFS-82).
#[test]
fn a_git_location_with_a_hash_is_not_written() {
    use moqui_core::native::ResourceProvider;
    let fixture = fixture("hash");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "hashes", "db", None, None);
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    provider.write_bytes("git://hashes/ci.xml", b"one\n").unwrap();
    let refused = |result: Result<(), moqui_core::context::Error>| {
        let err = result.unwrap_err();
        assert!(err.to_string().contains("'#'"), "{err}");
    };
    refused(provider.write_bytes("git://hashes/ci.xml#", b"two\n"));
    refused(provider.write_bytes_noted("git://hashes/ci.xml#/x", b"two\n", Some("note")));
    refused(provider.write_from(
        "git://hashes/ci.xml#",
        &mut std::io::Cursor::new(b"two\n".to_vec()),
        Some(4),
    ));
    refused(provider.make_directory("git://hashes/ci.xml#"));
    refused(provider.delete("git://hashes/ci.xml#").map(|_| ()));
    refused(provider.rename("git://hashes/ci.xml", "git://hashes/ci.xml#"));
    refused(
        provider
            .restore_version("git://hashes/ci.xml#", "HEAD", None)
            .map(|_| ()),
    );
    refused(resources.write_bytes("git://hashes/ci.xml#", b"two\n"));
    assert_eq!(
        resources.get("git://hashes/ci.xml").unwrap().read_text().unwrap(),
        "one\n"
    );
}

/// SEC-GIT-92: `gc#GitRepositories` removes the quarantine a killed push left in a local repository's objects
/// directory, an hour old and of no process here, and leaves its own process's.
#[test]
fn gc_removes_a_dead_pushs_quarantine() {
    let fixture = fixture("gc-leftovers");
    let _entered = fixture.context.enter();
    let path = fixture.dir.join("left.git");
    define(&fixture.entity, "left", "local", Some(&path), None);
    scenario(fixture.context.factory().resource(), "left");
    let old = std::time::SystemTime::now() - crate::leftovers::LEFT_FOR - std::time::Duration::from_secs(60);
    let made = |name: &str| {
        let dir = path.join("objects").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::File::open(&dir).unwrap().set_modified(old).unwrap();
        dir
    };
    // no Linux process has this pid (above the largest pid_max)
    let dead = made("incoming-4194999-0");
    let own = made(&format!("incoming-{}-0", std::process::id()));
    let provider = crate::provider(fixture.context.factory()).unwrap();
    provider.gc(Some("left"), &gc_options(false)).unwrap();
    assert!(!dead.exists(), "the dead push's quarantine is removed");
    assert!(own.exists(), "this process's is kept");
}

/// A read of one object is an equality on both columns of the primary key, and no other index of `GitObject` (nor a
/// foreign key's) leads with `repositoryId`: with one that did, Postgres read a repository added or grown since the
/// table was analyzed through that index, reckoning it at one row, and filtered every object of the repository for
/// each object read (a commit of 2,001 files took 10 s, a listing of them 14 s).
#[test]
fn an_object_is_read_by_its_primary_key() {
    let tape = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let entity = moqui_core::testing::open_with_tape(std::sync::Arc::clone(&tape));
    entity
        .with_entity(super::db::GIT_OBJECT, |definition, _, _| {
            for index in &definition.indexes {
                assert_ne!(
                    index.fields.first().map(String::as_str),
                    Some("repositoryId"),
                    "{}",
                    index.name
                );
            }
            for relationship in definition
                .relationships
                .iter()
                .filter(|rel| rel.relationship_type == "one")
            {
                let first = relationship.key_pairs.first().map(|(field, _)| field.as_str());
                assert_ne!(
                    first,
                    Some("repositoryId"),
                    "the foreign key to {}",
                    relationship.related
                );
            }
            Ok(())
        })
        .unwrap();
    let store = super::db::DbStore::new(entity, "code", super::db::object_cache());
    let id = gix::ObjectId::from_hex(b"8ab686eafeb1f44702738c8b0f24f2567c36da6d").unwrap();
    assert_eq!(store.object_size(&id).unwrap(), None);
    let statements = moqui_lib::sync::lock(&tape).clone();
    let read = statements
        .iter()
        .find(|sql| sql.contains("git_object") && sql.starts_with("SELECT"))
        .expect("a read of the object");
    assert!(read.contains(r#""object_id" = ?"#), "{read}");
    assert!(!read.contains(" IN ("), "{read}");
}

/// A repository's `localPath` names no place the server writes but under `runtime/git` or a root the conf lists
/// (plans/archive/Sealed-Secrets.md §3.7): a name lands under `runtime/git`, `git/<name>` too; a path that leaves its root and
/// an absolute one under no listed root are refused.
#[test]
fn a_local_path_is_a_name_under_runtime_git_or_under_a_listed_root() {
    let fixture = fixture("local-path-roots");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let git = fixture.context.factory().runtime_dir().join("git");
    assert_eq!(provider.path_of("a", None).unwrap(), git.join("a"));
    assert_eq!(provider.path_of("a", Some("x.git".into())).unwrap(), git.join("x.git"));
    assert_eq!(
        provider.path_of("a", Some("git/team/x.git".into())).unwrap(),
        git.join("team/x.git")
    );
    let listed = fixture.dir.join("listed.git");
    assert_eq!(
        provider
            .path_of("a", Some(listed.to_string_lossy().into_owned()))
            .unwrap(),
        listed
    );
    for refused in [
        "../outside.git",
        "git/../../outside.git",
        "/etc/moqui.git",
        "/srv/other.git",
    ] {
        assert!(provider.path_of("a", Some(refused.into())).is_err(), "{refused}");
    }
    let escape = format!("{}/../../etc/x.git", fixture.dir.display());
    assert!(provider.path_of("a", Some(escape.clone())).is_err(), "{escape}");
    // a row's refused localPath fails the repository's definition, naming it
    define(
        &fixture.entity,
        "elsewhere",
        "local",
        Some(std::path::Path::new("/etc/moqui.git")),
        None,
    );
    let err = provider.definition("elsewhere").unwrap_err();
    assert!(err.message().contains("repository-roots"), "{err}");
}

/// A relative `localPath` written before S8a meant a place under the runtime directory; it is now a name under
/// `runtime/git` (plans/archive/Sealed-Secrets.md S8a). A repository whose old place holds its directory and whose new place
/// holds nothing is not opened as a new, empty one: its definition is refused naming both places, until an administrator
/// moves the directory (then it opens) or gives `git/<name>`; a db repository's refused `localPath` still reads, its
/// export under `runtime/git/<id>`.
#[test]
fn a_repository_left_at_its_old_relative_place_is_refused_naming_both_places() {
    let fixture = fixture("local-path-moved");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    // the test runtime directory is shared between runs and tests: a name of this process's own, cleared before and
    // after
    let runtime = fixture.context.factory().runtime_dir();
    let name = format!("repos-before-{}/kept.git", std::process::id());
    let old = runtime.join(&name);
    let new = runtime.join("git").join(&name);
    let clear = || {
        let _ = std::fs::remove_dir_all(old.parent().unwrap());
        let _ = std::fs::remove_dir_all(new.parent().unwrap());
    };
    clear();
    std::fs::create_dir_all(&old).unwrap();
    define(&fixture.entity, "kept", "local", Some(Path::new(&name)), None);
    let err = provider.definition("kept").unwrap_err();
    let message = err.message();
    assert!(message.contains(&old.display().to_string()), "{message}");
    assert!(message.contains(&new.display().to_string()), "{message}");
    // moved by the administrator: it opens at its new place
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::rename(&old, &new).unwrap();
    let opened = provider.definition("kept").map(|definition| definition.path);
    clear();
    assert_eq!(opened.unwrap(), new);
    // a db repository's refused localPath falls back to runtime/git/<id>
    define(&fixture.entity, "dbkept", "db", Some(Path::new("/etc/moqui.git")), None);
    assert_eq!(provider.definition("dbkept").unwrap().path, runtime.join("git/dbkept"));
}

/// `fetch#AllGitRepositories` fetches a remote whose `remoteUrl` is not https only while its `trustedRemoteUrl` is that
/// URL, which the GitRepositoryRemoteUrl rule (Git.eecas.xml) sets for a holder of GIT_REPOSITORY_ADMIN or the system: a
/// row written without the rule (here with entity ECAs off) is skipped with an error, as a failure, and is not fetched.
#[test]
fn the_fetch_job_skips_a_host_remote_not_stored_by_its_rule() {
    if git(&["--version"]).is_none() {
        eprintln!("skipped: a file:// fetch runs git-upload-pack, and git is not on the PATH");
        return;
    }
    let fixture = fixture_conf(
        "fetch-due-host",
        Some(r#"<moqui-conf><git-server webhook-private-network="true"/></moqui-conf>"#),
    );
    let _entered = fixture.context.enter();
    let source = fixture.dir.join("source.git");
    define(&fixture.entity, "source", "local", Some(&source), None);
    let resources = fixture.context.factory().resource();
    resources.write_bytes("git://source/doc.md", b"v1\n").unwrap();
    let url = format!("file://{}", source.display());
    define(
        &fixture.entity,
        "planted",
        "remote",
        Some(&fixture.dir.join("planted.git")),
        Some(&url),
    );
    let set = |id: &str, field: &str, value: Value| {
        let mut row = fixture
            .entity
            .find(super::GIT_REPOSITORY)
            .unwrap()
            .eq("repositoryId", Value::string(id))
            .one()
            .unwrap()
            .unwrap();
        row.set(field, value);
        row.update(&fixture.entity).unwrap();
    };
    set("planted", "fetchIntervalMinutes", Value::I64(5));
    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    let (fetched, failed) = provider.fetch_due().unwrap();
    assert!(fetched.is_empty(), "{fetched:?}");
    assert_eq!(failed, ["planted"]);
    assert!(!fixture.dir.join("planted.git").join("HEAD").exists(), "not fetched");
    // another URL marked trusted is no mark for this one
    set("planted", "trustedRemoteUrl", Value::string("file:///elsewhere.git"));
    assert_eq!(provider.fetch_due().unwrap().1, ["planted"]);
    set("planted", "trustedRemoteUrl", Value::string(&url));
    let (fetched, failed) = provider.fetch_due().unwrap();
    assert_eq!(
        (fetched.as_slice(), failed.len()),
        (["planted".to_string()].as_slice(), 0)
    );
}

#[test]
fn an_http_url_is_one_by_its_scheme() {
    for url in ["https://git.example.com/x.git", " HTTP://h/x", "Https://h/x"] {
        assert!(super::http_url(url), "{url}");
    }
    for url in [
        "file:///srv/x.git",
        "ssh://git@h/x.git",
        "git@h:x.git",
        "/srv/x.git",
        "git://h/x",
        "httpsx://h",
    ] {
        assert!(!super::http_url(url), "{url}");
    }
}

/// A walk's pages are all of the commit the first one found; asked about an earlier commit it gives what differs, with
/// what was deleted named, and asks for the whole tree where that cannot be told.
#[test]
fn a_walk_is_of_one_commit_and_gives_what_changed_since_another() {
    use moqui_core::resource::walk::{WalkPage, WalkRequest};
    let fixture = fixture("walk");
    define(&fixture.entity, "WALK", "db", None, None);
    let context = &fixture.context;
    let resources = context.factory().resource();
    let write = |path: &str, text: &str| {
        resources
            .write_bytes(&format!("git://WALK/{path}"), text.as_bytes())
            .unwrap();
    };
    let walk = |location: &str, after: Option<&str>, limit: usize, since: Option<&str>| -> WalkPage {
        let request = WalkRequest {
            after: after.map(str::to_string),
            limit: Some(limit),
            since_version: since.map(str::to_string),
        };
        resources.walk_changes(location, &request).unwrap()
    };
    let paths = |page: &WalkPage| -> Vec<String> {
        let shown = page.files.iter();
        shown
            .map(|file| format!("{}{}", if file.is_deleted { "-" } else { "" }, file.path))
            .collect()
    };
    for path in ["lib/a/1.txt", "lib/b.txt", "lib/c.txt", "other.txt", "lib/.gitkeep"] {
        write(path, path);
    }
    let first = walk("git://WALK/lib", None, 2, None);
    assert_eq!(paths(&first), ["b.txt", "c.txt"]);
    assert!(first.is_whole_tree);
    let commit = first.version_name.clone().unwrap();
    let address = resources.content_address("git://WALK/lib/b.txt").unwrap().unwrap();
    let file = &first.files[0];
    assert_eq!((file.size, file.tag.as_ref()), (Some(address.size), Some(&address.tag)));
    let change = resources.last_change("git://WALK/lib/b.txt").unwrap().unwrap();
    assert_eq!((&file.version_name, file.date), (&change.version_name, change.date));

    // the branch goes on, the walk does not
    write("lib/a/1.txt", "changed");
    write("lib/a/2.txt", "new");
    write("other.txt", "beside it");
    assert!(resources.delete("git://WALK/lib/c.txt").unwrap());
    let rest = walk("git://WALK/lib", first.after.as_deref(), 10, None);
    assert_eq!(paths(&rest), ["a/1.txt"]);
    assert_eq!((rest.files[0].size, &rest.after), (Some(11), &None));
    assert_eq!(rest.version_name.as_ref(), Some(&commit));

    let page = walk("git://WALK/lib", None, 2, Some(&commit));
    assert_eq!(paths(&page), ["-c.txt", "a/1.txt"]);
    assert!(!page.is_whole_tree && !page.whole_tree_needed);
    let page = walk("git://WALK/lib", page.after.as_deref(), 2, Some(&commit));
    assert_eq!((paths(&page), &page.after), (vec!["a/2.txt".to_string()], &None));
    let head = page.version_name.clone().unwrap();
    assert!(walk("git://WALK/lib", None, 2, Some(&head)).files.is_empty());
    for unknown in ["0123456789012345678901234567890123456789", "none"] {
        let page = walk("git://WALK/lib", None, 2, Some(unknown));
        assert!(page.whole_tree_needed && page.files.is_empty());
    }
    let err = resources
        .walk_changes("git://WALK/none", &WalkRequest::default())
        .unwrap_err();
    assert_eq!(err.kind(), moqui_core::context::ErrorKind::NotFound);
}

/// A name that is not UTF-8 has no location: what changed since a commit tells it as a problem, as the whole tree does, and
/// a file whose name does have the replacement character is given.
#[test]
fn a_name_that_no_location_says_is_a_problem_of_the_walk() {
    use gix::objs::tree::{Entry, EntryKind};
    use gix::objs::WriteTo as _;
    use moqui_core::resource::walk::WalkRequest;
    let fixture = fixture("walk-names");
    let _entered = fixture.context.enter();
    define(&fixture.entity, "NAMES", "db", None, None);
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).expect("git provider");
    resources.write_bytes("git://NAMES/lib/ok.txt", b"ok").unwrap();
    let since = provider.branch_head("NAMES").unwrap();
    let repo = provider.repo("NAMES").unwrap();
    let blob = repo.store.write(gix::objs::Kind::Blob, b"named").unwrap();
    let entries = [&b"\xef\xbf\xbd.txt"[..], b"\xff.txt"].map(|name| Entry {
        mode: EntryKind::Blob.into(),
        filename: name.into(),
        oid: blob,
    });
    let mut tree = Vec::new();
    gix::objs::Tree {
        entries: entries.to_vec(),
    }
    .write_to(&mut tree)
    .unwrap();
    let tree = repo.store.write(gix::objs::Kind::Tree, &tree).unwrap();
    let put = super::Edit::Put(vec!["lib".to_string(), "new".to_string()], EntryKind::Tree, tree);
    provider
        .commit(&repo, |_| Ok(Some((vec![put.clone()], "names".to_string()))))
        .unwrap();
    for (since, given) in [
        (None, vec!["ok.txt", "new/\u{FFFD}.txt"]),
        (since, vec!["new/\u{FFFD}.txt"]),
    ] {
        let request = WalkRequest {
            since_version: since,
            ..WalkRequest::default()
        };
        let page = resources.walk_changes("git://NAMES/lib", &request).unwrap();
        let paths: Vec<_> = page.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!((paths, page.problems.len()), (given, 1));
    }
}
