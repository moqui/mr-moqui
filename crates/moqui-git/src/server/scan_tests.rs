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

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::tests::*;
use moqui_core::context::{Error, ExecutionContext};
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

/// A mirror has one fetch at a time: a second one is told so at once. While the scan of the first waits, with the mirror's
/// lock held and its worker lent, a job that waits for that lock takes the pool's one place, and both come to their end.
#[test]
fn a_second_fetch_is_told_at_once_and_a_wait_for_the_mirror_stops_no_fetch() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let scanner = StandIn::start().unwrap();
    let fixture = scanned_fixture("malware-turn", &scanner);
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let url = source(&fixture, &home, "source", "ordinary");
    define_remote(&fixture, "mirror", &url);
    let factory = fixture.context.factory();
    let pool = moqui_core::service::RequestPool::idle();
    pool.start(1, 8).unwrap();
    let fetch = || {
        let provider = crate::provider(factory).unwrap();
        pool.try_submit(Arc::clone(factory), move || {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            Ok::<_, Error>(provider.fetch("mirror").map_err(|err| err.message().to_string()))
        })
        .unwrap()
    };
    let soon = Duration::from_secs(10);
    scanner.slow(Duration::from_secs(1));
    let first = fetch();
    let until = Instant::now() + soon;
    while scanner.connections() == 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(scanner.connections(), 1);
    let second = fetch().recv_timeout(Duration::from_millis(700));
    let told = second
        .expect("a second fetch waits for the first")
        .unwrap()
        .unwrap_err();
    assert!(told.contains("is running"), "{told}");
    let waits = {
        let provider = crate::provider(factory).unwrap();
        pool.try_submit(Arc::clone(factory), move || {
            let lock = provider.lock_of("mirror");
            drop(moqui_lib::sync::lock(&lock));
            Ok::<_, Error>(())
        })
        .unwrap()
    };
    assert!(first.try_recv().is_err(), "the first was over before the others came");
    let head = first.recv_timeout(soon).expect("the fetch waits for a place").unwrap();
    assert!(head.unwrap().is_some());
    waits.recv_timeout(soon).unwrap().unwrap();
    // and its turn is over
    scanner.slow(Duration::ZERO);
    fetch().recv_timeout(soon).unwrap().unwrap().unwrap();
}

/// A scan that takes longer than a service's transaction has: the fetch has none around it. In one of its caller's the
/// scan ends in time for the caller to go on, and what the fetch did is on record whatever becomes of that one. What a
/// server that stopped left of a fetch is gone with the next, scanner or none.
#[test]
fn a_fetch_and_its_record_need_no_transaction_to_last() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let scanner = StandIn::start().unwrap();
    let fixture = scanned_fixture("malware-long", &scanner);
    let services = moqui_core::context::framework_dir().join("service/org/moqui/git/GitServices.xml");
    {
        let _entered = fixture.context.enter();
        let failures = moqui_core::service::lint(&[services]).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let url = source(&fixture, &home, "source", "ordinary");
    define_remote(&fixture, "mirror", &url);
    let second = Some(Duration::from_secs(1));
    let fetch = |options: &moqui_core::service::call::CallOptions| {
        let parameters = [("repositoryId".to_string(), Value::string("mirror"))].into();
        let name = "org.moqui.git.GitServices.fetch#GitRepository";
        let out = moqui_core::service::call::sync_with(name, &parameters, options);
        let errors = fixture.context.message().errors_text().join("; ");
        fixture.context.message().clear();
        (out, errors)
    };
    let state = |field: &str| {
        let states = crate::repository_states(&fixture.entity, &["mirror".to_string()]).unwrap();
        let state = states.get("mirror");
        state
            .and_then(|state| state.get(field))
            .map(to_plain_string)
            .unwrap_or_default()
    };
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    scanner.slow(Duration::from_millis(1200));
    let options = moqui_core::service::call::CallOptions {
        timeout: second,
        ..Default::default()
    };
    let (out, errors) = fetch(&options);
    assert!(errors.is_empty(), "{errors}");
    let head = out
        .unwrap()
        .get("headCommitId")
        .map(to_plain_string)
        .unwrap_or_default();
    assert_eq!(head.len(), 40);
    assert_eq!(state("headCommitId"), head);
    assert!(!state("lastFetchDate").is_empty());

    // a change, and a caller with a transaction that is shorter than the scan
    write_file(&fixture.dir.join("source"), "docs/tool.txt", "changed");
    git_ok(&fixture.dir.join("source"), &home, &["commit", "-a", "-m", "A change"]);
    let transactions = fixture.entity.transactions_for(crate::GIT_REPOSITORY).unwrap();
    let mut told = String::new();
    let mut left = None;
    let ran = transactions.run(moqui_core::transaction::TransactionAttribute::ForceNew, second, || {
        told = fetch(&Default::default()).1;
        left = transactions.time_remaining();
        Ok(())
    });
    // the service's error rolls it back, not its time
    assert!(ran.is_err() && left.is_some_and(|left| !left.is_zero()), "{left:?}");
    assert!(told.contains("could not be checked for malware"), "{told}");
    let error = state("lastFetchError");
    assert!(error.contains("could not be checked for malware"), "{error:?}");
    assert_eq!(state("headCommitId"), head);
    // and one with a transaction that comes to nothing
    scanner.slow(Duration::ZERO);
    let ran = transactions.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        let (fetched, errors) = fetch(&Default::default());
        assert!(fetched.is_ok() && errors.is_empty(), "{errors}");
        Err::<(), _>(moqui_lib::error::Error::new("the caller's own work fails"))
    });
    assert!(ran.is_err());
    let moved = head_of(&fixture, "mirror", "refs/heads/main").unwrap().to_string();
    assert_ne!(moved, head);
    assert_eq!(state("headCommitId"), moved);
    assert!(state("lastFetchError").is_empty());

    let left = fixture.dir.join("mirror.git").join("moqui-incoming");
    std::fs::create_dir_all(&left).unwrap();
    let credentials = crate::fs::Credentials::default();
    let path = fixture.dir.join("mirror.git");
    // and a pack half written straight to the mirror, as with no scanner
    let packs = path.join("objects").join("pack");
    let whole = std::fs::read_dir(&packs).unwrap().count();
    let half = packs.join(".tmpCutOff");
    std::fs::write(&half, b"PACK").unwrap();
    let off = moqui_core::context::ExecutionContextFactory::test_context();
    let _off = off.enter();
    crate::fs::fetch(
        &path,
        &url,
        "main",
        &credentials,
        Some(&crate::fs::MirrorOptions::default()),
        None,
        &|| Ok(()),
    )
    .unwrap();
    assert!(!left.exists() && !half.exists());
    assert_eq!(std::fs::read_dir(&packs).unwrap().count(), whole);
}

/// An import has no transaction while it fetches and scans, so a scan may take longer than one would have; what it writes
/// is in one of its own, or in its caller's, whose failure takes it along.
#[test]
fn an_import_needs_no_transaction_for_its_scan() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let scanner = StandIn::start().unwrap();
    let fixture = scanned_fixture("malware-import", &scanner);
    let services = moqui_core::context::framework_dir().join("service/org/moqui/git/GitServices.xml");
    {
        let _entered = fixture.context.enter();
        let failures = moqui_core::service::lint(&[services]).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let url = source(&fixture, &home, "source", "ordinary");
    define(&fixture, "copy", "db");
    define(&fixture, "undone", "db");
    let import = |id: &str, options: &moqui_core::service::call::CallOptions| {
        let parameters = [
            ("repositoryId".to_string(), Value::string(id)),
            ("source".to_string(), Value::string(&url)),
            ("trustedSource".to_string(), Value::Bool(true)),
        ]
        .into();
        let name = "org.moqui.git.GitServices.import#GitRepository";
        let out = moqui_core::service::call::sync_with(name, &parameters, options);
        let errors = fixture.context.message().errors_text().join("; ");
        fixture.context.message().clear();
        (out, errors)
    };
    let main = "refs/heads/main";
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        scanner.slow(Duration::from_millis(1200));
        let options = moqui_core::service::call::CallOptions {
            timeout: Some(Duration::from_secs(1)),
            ..Default::default()
        };
        let (out, errors) = import("copy", &options);
        assert!(errors.is_empty(), "{errors}");
        assert!(out.unwrap().contains_key("headCommitId"));
        scanner.slow(Duration::ZERO);
        let transactions = fixture.entity.transactions_for(crate::GIT_REPOSITORY).unwrap();
        let ran = transactions.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            let (_, errors) = import("undone", &Default::default());
            assert!(errors.is_empty(), "{errors}");
            Err::<(), _>(moqui_lib::error::Error::new("the caller's own work fails"))
        });
        assert!(ran.is_err());
    }
    assert!(head_of(&fixture, "copy", main).is_some());
    assert_eq!(head_of(&fixture, "undone", main), None);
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
