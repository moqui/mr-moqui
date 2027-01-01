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

use std::sync::Arc;
use std::time::Duration;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use super::*;
use crate::driver::{DbCancel, DbConnection, DbDriver, DbRow};
use crate::entity::EntityGroup;
use crate::transaction::{PoolConfig, TransactionManager};

struct NoCancel;

impl DbCancel for NoCancel {
    fn cancel(&self) -> Result<(), LibError> {
        Ok(())
    }
}

struct FakeConn;

impl DbConnection for FakeConn {
    fn execute(&mut self, _sql: &str, _params: &[Value]) -> Result<u64, LibError> {
        Ok(0)
    }

    fn query(&mut self, _sql: &str, _params: &[Value]) -> Result<Vec<DbRow>, LibError> {
        Ok(Vec::new())
    }

    fn query_once(&mut self, _sql: &str, _params: &[Value]) -> Result<Vec<DbRow>, LibError> {
        Ok(Vec::new())
    }

    fn open_stream(&mut self, _sql: &str, _params: &[Value]) -> Result<(), LibError> {
        Ok(())
    }

    fn next_row(&mut self) -> Result<Option<DbRow>, LibError> {
        Ok(None)
    }

    fn close_stream(&mut self) -> Result<(), LibError> {
        Ok(())
    }

    fn stream_open(&self) -> bool {
        false
    }

    fn begin(&mut self) -> Result<(), LibError> {
        Ok(())
    }

    fn commit(&mut self) -> Result<(), LibError> {
        Ok(())
    }

    fn rollback(&mut self) -> Result<(), LibError> {
        Ok(())
    }

    fn savepoint(&mut self, _name: &str) -> Result<(), LibError> {
        Ok(())
    }

    fn rollback_to_savepoint(&mut self, _name: &str) -> Result<(), LibError> {
        Ok(())
    }

    fn release_savepoint(&mut self, _name: &str) -> Result<(), LibError> {
        Ok(())
    }

    fn canceller(&self) -> Box<dyn DbCancel> {
        Box::new(NoCancel)
    }
}

struct FakeDriver;

impl DbDriver for FakeDriver {
    fn connect(&self) -> Result<Box<dyn DbConnection>, LibError> {
        Ok(Box::new(FakeConn))
    }
}

fn facade() -> ResourceFacade {
    let driver: Arc<dyn DbDriver> = Arc::new(FakeDriver);
    let transactions = TransactionManager::new(
        driver,
        PoolConfig {
            min: 0,
            max: 2,
            reserve: 1,
            acquire_timeout: Duration::from_secs(5),
            ..Default::default()
        },
    )
    .unwrap();
    let entity = EntityFacade::open(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework"),
        "transactional",
        vec![EntityGroup::new("transactional", "postgres", transactions)],
    )
    .unwrap();
    ResourceFacade::new(
        PathBuf::from("/tmp/moqui-resource-test"),
        HashMap::new(),
        Arc::new(RwLock::new(Some(entity))),
    )
}

fn empty_facade() -> ResourceFacade {
    ResourceFacade::new(
        PathBuf::from("/tmp/moqui-resource-test"),
        HashMap::new(),
        Arc::new(RwLock::new(None)),
    )
}

#[test]
fn relative_file_children_are_read_and_written_under_the_relative_root() {
    // relative to the crate a test runs in, in the repository's target/ so the crate is left as it was
    let root = format!("../../target/tmp/file-resource-{}", std::process::id());
    let resources = empty_facade();
    let location = format!("file:{root}/nested/value.txt");
    resources.write_bytes(&location, b"local").unwrap();
    let parent = resources.get(&format!("file:{root}/nested")).unwrap();
    let children = parent.children().unwrap();
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].location(), location);
    assert_eq!(resources.get(&location).unwrap().read_text().unwrap(), "local");
    assert_eq!(
        resources.get(&location).unwrap().file_path().unwrap(),
        std::path::Path::new(&format!("{root}/nested/value.txt"))
    );
    assert!(resources.get("file://remote/tmp/a").is_err());
    std::fs::remove_dir_all(root).unwrap();
}

/// An input whose read fails.
struct Broken;

impl std::io::Read for Broken {
    fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("the connection ended"))
    }
}

/// `write_whole` makes a file and its folders, replaces one that is there, and when its input fails leaves the file as it
/// was and nothing beside it.
#[test]
fn a_file_is_written_whole_or_not_at_all() {
    use std::io::Read as _;
    let root = std::env::temp_dir().join(format!("moqui-write-whole-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let resources = empty_facade();
    let location = root.join("new/a.txt").display().to_string();
    let read = || std::fs::read_to_string(root.join("new/a.txt")).unwrap();
    assert_eq!(resources.write_whole(&location, &mut &b"first"[..]).unwrap(), 5);
    assert_eq!(read(), "first");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(root.join("new/a.txt"), std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    assert_eq!(resources.write_whole(&location, &mut &b"again"[..]).unwrap(), 5);
    assert_eq!(read(), "again");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(root.join("new/a.txt")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
    }
    let err = resources
        .write_whole(&location, &mut b"half of".chain(Broken))
        .unwrap_err();
    assert!(err.to_string().contains("the connection ended"), "{err}");
    assert_eq!(read(), "again");
    assert_eq!(std::fs::read_dir(root.join("new")).unwrap().count(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn dbresource_without_facade_is_not_available() {
    let err = empty_facade().get("dbresource://notes/hello.txt").unwrap_err();
    assert!(err.to_string().contains("not available"), "{err}");
}

#[test]
fn missing_dbresource_names_the_location() {
    let resources = facade();
    let root = resources.get("dbresource://").unwrap();
    assert!(root.exists());
    assert!(root.is_directory());
    let location = "dbresource://notes/hello.txt";
    let err = resources.get(location).unwrap_err();
    assert!(err.to_string().contains("resource not found"), "{err}");
    assert!(err.to_string().contains(location), "{err}");
}

/// ASVS 5.3.2: a file name joined to a folder's location stays in the folder, whoever checked the name: a `..` after a
/// named folder is refused in each scheme that is a directory of the install, for a read and for a write. Only a
/// `runtime://` that begins with it, as the demo's `runtime://../docs`, goes beside the runtime.
#[test]
fn a_name_that_climbs_out_of_its_folder_is_refused() {
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let resources = ResourceFacade::new(
        PathBuf::from("/tmp/moqui-resource-test"),
        HashMap::from([("framework".to_string(), framework)]),
        Arc::new(RwLock::new(None)),
    );
    let inside = resources.get("runtime://tmp/a..b/..c.txt").unwrap();
    assert!(inside.location().ends_with("..c.txt"));
    assert!(resources.get("runtime://../docs/README.md").is_ok());
    assert!(resources.get("runtime://./../docs/README.md").is_ok());
    for location in [
        "runtime://tmp/../conf/MoquiDevConf.xml",
        "runtime://db/snapshot/../../conf/MoquiDevConf.xml",
        "runtime:tmp/..",
        "runtime://../docs/../../etc/passwd",
        "runtime://../../etc/hosts",
        "runtime://../../../../../etc/hosts",
        "runtime://./../.././etc/hosts",
        "component://framework/../../../conf/MoquiDevConf.xml",
        "component://framework/template/../../secret.txt",
        "classpath://template/../../secret.txt",
    ] {
        let read = resources
            .get(location)
            .err()
            .map(|err| err.to_string())
            .unwrap_or_default();
        assert!(read.contains("has a '..' where none may be"), "{location}: {read}");
        if location.starts_with("classpath:") {
            continue; // not writable
        }
        let written = resources.write_bytes(location, b"x").unwrap_err().to_string();
        assert!(
            written.contains("has a '..' where none may be"),
            "{location}: {written}"
        );
    }
}

#[test]
fn db_scheme_stays_unsupported() {
    let err = empty_facade().get("db://notes/hello.txt").unwrap_err();
    assert!(err.to_string().contains("scheme db"), "{err}");
    let err = facade().get("db://notes/hello.txt").unwrap_err();
    assert!(err.to_string().contains("scheme db"), "{err}");
}

#[test]
fn a_location_splits_into_its_scheme_path_and_version() {
    assert_eq!(scheme_of("component://a/b.xml"), "component");
    assert_eq!(scheme_of("dbresource://x"), "dbresource");
    // one letter is a drive, a slash before the colon is a path
    assert_eq!(scheme_of("c:/tmp/a.txt"), "file");
    assert_eq!(scheme_of("runtime/a:b"), "file");
    assert_eq!(scheme_of("plain.txt"), "file");
    assert_eq!(scheme_of("é:x"), "é");

    assert_eq!(
        split_version("dbresource://a.txt#v2"),
        Some(("dbresource://a.txt", "v2"))
    );
    assert_eq!(split_version("a#b#c"), Some(("a", "b#c")));
    assert_eq!(split_version("a.txt#"), None);
    assert_eq!(split_version("#v2"), None);
    assert_eq!(split_version("a.txt"), None);

    assert_eq!(strip_hash("a.txt#v2"), "a.txt");
    assert_eq!(strip_hash("a.txt#"), "a.txt");
    assert_eq!(strip_hash("#v2"), "#v2");
    assert_eq!(strip_hash("é#ü"), "é");
}

/// A write, delete or move at a location with a `#` would change the file before the `#` (a reference cuts the
/// location there), or on `dbresource://` write a file no read finds, so it is refused on every storage, and the file
/// there is left as it was (SEC-PFS-82, SEC-BAP-82).
#[test]
fn a_write_at_a_location_with_a_hash_is_refused() {
    let root = format!("../../target/tmp/file-resource-hash-{}", std::process::id());
    let resources = empty_facade();
    let file = format!("file:{root}/screen/App.xml");
    resources.write_bytes(&file, b"<screen/>").unwrap();
    let cut = format!("{file}#");
    let refused = |result: Result<(), Error>| {
        let err = result.unwrap_err();
        assert!(err.to_string().contains("'#'"), "{err}");
    };
    refused(resources.write_bytes(&cut, b"replaced"));
    refused(resources.write_bytes(&format!("{file}#/release-notes.md"), b"replaced"));
    refused(resources.write_from(&cut, &mut std::io::Cursor::new(b"replaced".to_vec()), Some(8)));
    refused(resources.write_bytes_noted(&cut, b"replaced", Some("a note")));
    refused(resources.write_many(&[(cut.clone(), b"replaced".to_vec())]));
    refused(resources.make_directory(&cut));
    refused(resources.delete(&cut).map(|_| ()));
    refused(resources.rename(&cut, &format!("file:{root}/moved.xml")));
    refused(resources.rename(&file, &format!("file:{root}/moved.xml#")));
    refused(resources.restore_version(&cut, "1", None).map(|_| ()));
    refused(resources.write_bytes("runtime://conf/MoquiDevConf.xml#", b"replaced"));
    refused(resources.write_bytes("component://mr-boss/screen/Commons.xml#", b"replaced"));
    refused(resources.write_bytes("git://repo/ci.xml#", b"replaced"));
    refused(
        resources
            .apply_change_set(
                &format!("file:{root}/screen#"),
                &[ResourceChange::Write {
                    path: "a.txt".into(),
                    bytes: b"x".to_vec(),
                }],
                None,
            )
            .map(|_| ()),
    );
    let outcome = resources
        .apply_change_set(
            &format!("file:{root}/screen"),
            &[ResourceChange::Write {
                path: "App.xml#".into(),
                bytes: b"replaced".to_vec(),
            }],
            None,
        )
        .unwrap();
    assert!(outcome.applied.is_empty(), "{outcome:?}");
    assert_eq!(outcome.failures.len(), 1, "{outcome:?}");
    assert_eq!(resources.get(&file).unwrap().read_text().unwrap(), "<screen/>");
    // the database tree would keep the '#' in the name it writes, and every read stops at it
    assert!(super::refuse_cut_write("dbresource://mantle/content/order/1/Invoice #1.pdf").is_err());
    assert!(super::refuse_cut_write(&file).is_ok());
    std::fs::remove_dir_all(root).unwrap();
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-13.2.5 (docs/security/proofs/V13-Configuration.md), in-process, of a
/// Configuration row: the framework's part in keeping the server from loading what it should not. An `http(s)://`
/// resource location (the content location a record holds, a screen's or a script's) is read on a production instance
/// only from a public address: one at a loopback, private or link-local address (the metadata service's
/// 169.254.169.254 among them) is refused before a request is sent, while off production the same location is read. The
/// framework keeps no allowlist of the hosts a location may name, and the data loader takes any path: the deployer's
/// allowlist is an egress firewall or proxy that lets the server reach only the systems it is meant to, with
/// `instance@purpose` production.
#[test]
fn an_http_location_reaches_an_internal_address_only_off_production() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/inside.txt", listener.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            counted.fetch_add(1, Ordering::SeqCst);
            let mut buffer = [0_u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut buffer);
            let _ = std::io::Write::write_all(
                &mut stream,
                b"HTTP/1.1 200 OK\r\ncontent-length: 6\r\nconnection: close\r\n\r\ninside",
            );
        }
    });
    let read = |production: bool, url: &str| {
        crate::web::TEST_PRODUCTION.with(|flag| flag.set(Some(production)));
        let got = super::http_get(url, None);
        crate::web::TEST_PRODUCTION.with(|flag| flag.set(None));
        got
    };
    let refused = read(true, &url).unwrap_err();
    assert!(refused.contains("internal address"), "{refused}");
    for inside in [
        "http://169.254.169.254/latest/meta-data/",
        "http://10.1.2.3/x",
        "https://[::1]:9/x",
        "http://0x7f.1:9/x",
    ] {
        let refused = read(true, inside).unwrap_err();
        assert!(refused.contains("address"), "{inside}: {refused}");
    }
    assert_eq!(asked.load(Ordering::SeqCst), 0, "nothing was sent");
    assert_eq!(read(false, &url).as_deref(), Ok("inside"), "off production");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

/// A storage of one file with one version.
#[derive(Debug)]
struct Shelf;

impl crate::native::ResourceProvider for Shelf {
    fn read_bytes(&self, _location: &str) -> Result<Vec<u8>, Error> {
        Ok(b"kept".to_vec())
    }

    fn stat(&self, _location: &str) -> Result<Option<ResourceStat>, Error> {
        Ok(Some(ResourceStat {
            is_file: true,
            size: 4,
            last_modified: None,
        }))
    }

    fn list(&self, _location: &str) -> Result<Vec<ResourceEntry>, Error> {
        Ok(Vec::new())
    }

    fn supports_version(&self, _location: &str) -> bool {
        true
    }

    fn read_version(&self, _location: &str, _version_name: &str) -> Result<Option<Vec<u8>>, Error> {
        Ok(Some(b"first".to_vec()))
    }
}

/// A storage that notes each write it is given, with the size it is told.
#[derive(Debug, Default)]
struct Ledger(std::sync::Mutex<Vec<String>>);

impl crate::native::ResourceProvider for Ledger {
    fn read_bytes(&self, location: &str) -> Result<Vec<u8>, Error> {
        Err(Error::new(format!("nothing at {location}")))
    }

    fn stat(&self, _location: &str) -> Result<Option<ResourceStat>, Error> {
        Ok(None)
    }

    fn list(&self, _location: &str) -> Result<Vec<ResourceEntry>, Error> {
        Ok(Vec::new())
    }

    fn write_from(&self, location: &str, input: &mut dyn std::io::Read, size: Option<u64>) -> Result<(), Error> {
        let mut text = String::new();
        input.read_to_string(&mut text).unwrap();
        self.0.lock().unwrap().push(format!("{location} {size:?} {text}"));
        Ok(())
    }
}

/// `write_whole` to a storage other than files is one write of the complete content, its size known, and none when the
/// input fails; the temporary file is gone after both.
#[test]
fn another_storage_gets_the_complete_content_once() {
    let dir = std::env::temp_dir().join(format!("moqui-write-whole-ledger-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let resources = ResourceFacade::new(dir.clone(), HashMap::new(), Arc::new(RwLock::new(None)));
    let ledger = Arc::new(Ledger::default());
    resources.install_provider("ledger", ledger.clone()).unwrap();
    assert_eq!(
        resources.write_whole("ledger://a/b.txt", &mut &b"content"[..]).unwrap(),
        7
    );
    let err = resources
        .write_whole("ledger://a/c.txt", &mut std::io::Read::chain(&b"half of"[..], Broken))
        .unwrap_err();
    assert!(err.to_string().contains("the connection ended"), "{err}");
    assert_eq!(*ledger.0.lock().unwrap(), ["ledger://a/b.txt Some(7) content"]);
    assert_eq!(std::fs::read_dir(dir.join("tmp/write-whole")).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A component's storage of its own is read by the code of the server, in each way of the facade; while proposed code
/// runs none of them answers, and the files of components are read on.
#[test]
fn another_storage_is_not_open_to_proposed_code() {
    let dir = std::env::temp_dir().join(format!("moqui-proposed-storage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "own").unwrap();
    let real = std::fs::canonicalize(&dir).unwrap();
    let resources = ResourceFacade::new(
        dir.clone(),
        HashMap::from([("shelved".to_string(), dir.clone())]),
        Arc::new(RwLock::new(None)),
    );
    resources.install_provider("shelf", Arc::new(Shelf)).unwrap();
    let at = "shelf://a/b.txt";
    let asked = || -> Vec<Result<bool, Error>> {
        vec![
            resources
                .get(at)
                .and_then(|found| found.read_text())
                .map(|text| text == "kept"),
            resources.open(at).map(|found| found.is_some()),
            resources.stat(at).map(|found| found.is_some()),
            resources.list(at).map(|found| found.is_empty()),
            resources.location_text(&format!("{at}#1")).map(|text| text == "first"),
            resources.open(&format!("{at}#1")).map(|found| found.is_some()),
            resources.location_bytes(at).map(|found| found.is_some()),
            resources.read_version(at, "1").map(|found| found.is_some()),
            resources.version_history(at).map(|found| found.is_empty()),
            resources.version_diff(at, "1", "1").map(|_| true),
            resources.last_change(at).map(|found| found.is_some()),
            resources.change_log(at, 5).map(|_| true),
            resources.tree_size(at).map(|size| size == 4),
            resources.content_address(at).map(|found| found.is_none()),
        ]
    };
    for (n, answer) in asked().into_iter().enumerate() {
        assert!(answer.as_ref().is_ok_and(|right| *right), "{n}: {answer:?}");
    }
    let held = moqui_lib::proposal::enter(Arc::new(move |path| path.starts_with(&real)), true);
    for (n, answer) in asked().into_iter().enumerate() {
        let refused = answer
            .as_ref()
            .is_err_and(|err| err.to_string().contains("not open to proposed code"));
        assert!(refused, "{n}: {answer:?}");
    }
    let own = "component://shelved/a.txt";
    assert_eq!(resources.location_text(own).unwrap(), "own");
    assert!(resources.open(own).unwrap().is_some());
    drop(held);
    assert!(resources.open(at).unwrap().is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
