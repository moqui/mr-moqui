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

//! The malware scan of git's files, with a stand-in for the scanner: a push, a mirror's fetch, an import and a Git LFS upload
//! of a file it finds something in are refused and nothing of them can be read; the same with no answer of the scanner; an
//! ordinary file passes each.

use super::tests::*;
use moqui_core::entity::EntityValue;
use moqui_core::resource::malware::stand_in::{eicar, StandIn};
use moqui_lib::object::{to_plain_string, Value};

/// The source of the mirror and the import: a `file://` repository with one file on `main`.
fn source(fixture: &Fixture, home: &std::path::Path, name: &str, content: &str) -> String {
    let dir = fixture.dir.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    git_ok(&dir, home, &["init"]);
    write_file(&dir, "docs/tool.txt", content);
    git_ok(&dir, home, &["add", "."]);
    git_ok(&dir, home, &["commit", "-m", "A file"]);
    format!("file://{}", dir.display())
}

fn define_remote(fixture: &Fixture, id: &str, url: &str) {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut row = EntityValue::make(&fixture.entity, crate::GIT_REPOSITORY).unwrap();
    row.set("repositoryId", Value::string(id));
    row.set("repositoryKind", Value::string("remote"));
    row.set(
        "localPath",
        Value::string(fixture.dir.join(format!("{id}.git")).to_string_lossy()),
    );
    row.set("remoteUrl", Value::string(url));
    row.create(&fixture.entity).unwrap();
}

/// The findings kept: the file, and whose it was.
fn findings(fixture: &Fixture) -> Vec<(String, bool)> {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let rows = fixture
        .entity
        .find("moqui.security.MalwareFinding")
        .unwrap()
        .list()
        .unwrap();
    let text = |row: &EntityValue, field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
    rows.iter()
        .map(|row| (text(row, "fileName"), !text(row, "userId").is_empty()))
        .collect()
}

fn scanned_fixture(name: &str, scanner: &StandIn) -> Fixture {
    fixture_with(
        name,
        std::path::PathBuf::from("."),
        &format!(
            r#"<resource-facade><malware-scan address="{}"/></resource-facade><git-server webhook-private-network="true"/>"#,
            scanner.address()
        ),
    )
}

#[test]
fn a_push_a_fetch_and_an_import_of_a_refused_file_move_no_ref() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let scanner = StandIn::start().unwrap();
    let fixture = scanned_fixture("malware-git", &scanner);
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let base = http_server(fixture.context.factory());
    let main = "refs/heads/main";

    // a push: the bad file, then the scanner down with an ordinary one, then that one
    define(&fixture, "pushed", "db");
    let url = url_with(&base, WRITER, "pushed");
    let clone = fixture.dir.join("clone");
    git_ok(&fixture.dir, &home, &["clone", &url, &clone.to_string_lossy()]);
    write_file(&clone, "docs/tool.txt", &eicar());
    git_ok(&clone, &home, &["add", "."]);
    git_ok(&clone, &home, &["commit", "-m", "A tool"]);
    let (ok, out) = git_in(&clone, &home, &["push", "origin", "main"]);
    assert!(
        !ok && out.contains("a file was refused by the check for malware"),
        "{out}"
    );
    assert!(out.contains("tool.txt"), "{out}");
    let kept = findings(&fixture);
    assert!(
        matches!(&kept[..], [(name, true)] if name.starts_with("tool.txt")),
        "{kept:?}"
    );
    assert_eq!(head_of(&fixture, "pushed", main), None);
    write_file(&clone, "docs/tool.txt", "ordinary");
    git_ok(&clone, &home, &["commit", "-a", "--amend", "-m", "Another tool"]);
    scanner.stop(true);
    let (ok, out) = git_in(&clone, &home, &["push", "origin", "main"]);
    assert!(!ok && out.contains("could not be checked for malware"), "{out}");
    assert_eq!(head_of(&fixture, "pushed", main), None);
    scanner.stop(false);
    git_ok(&clone, &home, &["push", "origin", "main"]);
    assert!(head_of(&fixture, "pushed", main).is_some());

    // a mirror's fetch and an import, each of a bad source and a good one
    for (name, content, passes) in [("bad", eicar(), false), ("good", "ordinary".to_string(), true)] {
        let url = source(&fixture, &home, &format!("source-{name}"), &content);
        let mirror = format!("mirror-{name}");
        define_remote(&fixture, &mirror, &url);
        let import = format!("import-{name}");
        define(&fixture, &import, "db");
        let (fetched, imported) = {
            let _entered = fixture.context.enter();
            let _authz = fixture.context.disable_authz();
            moqui_core::user::internal_login_user(WRITER).unwrap();
            let provider = crate::provider(fixture.context.factory()).unwrap();
            let done = (provider.fetch(&mirror), provider.import(&import, Some(&url)));
            moqui_core::user::logout().unwrap();
            done
        };
        // what a mirror's fetch brought is among its objects once it passed, and never before
        let blob = {
            let dir = fixture.dir.join(format!("source-{name}"));
            let (ok, id) = git_in(&dir, &home, &["rev-parse", "HEAD:docs/tool.txt"]);
            assert!(ok, "{id}");
            gix::ObjectId::from_hex(id.trim().as_bytes()).unwrap()
        };
        let at = fixture.dir.join(format!("{mirror}.git"));
        let kept = crate::fs::FsStore::open(&at).unwrap();
        assert_eq!(crate::store::GitStore::find(&kept, &blob).unwrap().is_some(), passes);
        assert!(!at.join("moqui-incoming").exists());
        for (id, error) in [(&mirror, fetched.err()), (&import, imported.err())] {
            let error = error.map(|err| err.message().to_string());
            assert_eq!(error.is_none(), passes, "{id}: {error:?}");
            if let Some(error) = error {
                assert!(
                    error.contains("the check for malware found something in it"),
                    "{id}: {error}"
                );
            }
            assert_eq!(head_of(&fixture, id, main).is_some(), passes, "{id}");
        }
    }
}

#[test]
fn an_lfs_object_that_is_refused_is_not_kept() {
    let scanner = StandIn::start().unwrap();
    let fixture = scanned_fixture("malware-lfs", &scanner);
    let _lfs_key = lfs_key("the key of the lfs scan test");
    define(&fixture, "art", "db");
    let base = http_server(fixture.context.factory());
    let auth = format!(
        "Basic {}",
        base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            format!("{WRITER}:{PASSWORD}")
        )
    );
    let object = |method: &str, content: &str| {
        let oid = moqui_core::resource::blob::blob_id(content.as_bytes());
        let path = format!("/git/art.git/info/lfs/objects/{oid}");
        let body = if method == "PUT" { content.as_bytes() } else { b"" };
        http(&base, method, &path, &[("Authorization", &auth)], body).0
    };
    assert_eq!(object("PUT", &eicar()), 422);
    assert_eq!(object("GET", &eicar()), 404);
    let kept = findings(&fixture);
    assert!(matches!(&kept[..], [(_, true)]), "{kept:?}");
    scanner.stop(true);
    assert_eq!(object("PUT", "ordinary"), 503);
    assert_eq!(object("GET", "ordinary"), 404);
    scanner.stop(false);
    assert_eq!(object("PUT", "ordinary"), 200);
    assert_eq!(object("GET", "ordinary"), 200);
}

/// A file saved to a repository through a page (`commit#GitFiles`) is scanned as a pushed one is.
#[test]
fn a_file_committed_through_a_page_is_scanned() {
    let scanner = StandIn::start().unwrap();
    let fixture = scanned_fixture("malware-commit", &scanner);
    let services = moqui_core::context::framework_dir().join("service/org/moqui/git/GitServices.xml");
    {
        let _entered = fixture.context.enter();
        let failures = moqui_core::service::lint(&[services]).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    define(&fixture, "paged", "db");
    let commit = |content: &str| {
        let files = [("docs/run.sh".to_string(), Value::string(content))];
        let parameters = [
            ("repositoryId", Value::string("paged")),
            ("message", Value::string("A page's save")),
            ("fileMap", Value::Map(files.into_iter().collect())),
        ];
        let name = "org.moqui.git.GitServices.commit#GitFiles";
        crate::service::commit::tests::internal(&fixture, WRITER, name, &parameters).1
    };
    let errors = commit(&eicar());
    assert!(
        errors.contains("the check for malware found something in it"),
        "{errors}"
    );
    assert_eq!(head_of(&fixture, "paged", "refs/heads/main"), None);
    let errors = commit("echo hello");
    assert!(errors.trim().is_empty(), "{errors}");
    assert!(head_of(&fixture, "paged", "refs/heads/main").is_some());
}
