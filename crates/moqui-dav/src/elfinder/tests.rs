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

//! The connector commands through `run#Command` on the in-memory database, for a `dbresource://` volume and a `file:`
//! volume in a temporary directory. The transition, the multipart body and the file response over HTTP are
//! `moqui-host/tests/elfinder.rs`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use moqui_lib::object::{to_plain_string, Value};

use super::{parent_location, root_refused, safe_entry_name, unhash, Connector, RUN_COMMAND};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::service::ServicePools;
use moqui_core::web::multipart::UploadedFile;

struct Setup {
    facade: EntityFacade,
    context: ExecutionContext,
}

/// The connector on this test's thread is not production, whatever another test's boot left in
/// the process's `instance@purpose`.
fn setup() -> Setup {
    moqui_core::web::TEST_PRODUCTION.with(|flag| flag.set(Some(false)));
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    let context =
        ExecutionContextFactory::test_context_in("", ServicePools::idle(), moqui_core::context::framework_dir());
    context.factory().set_entity(facade.clone());
    Setup { facade, context }
}

fn install() {
    let services = moqui_core::context::framework_dir().join("service/org/moqui/resource/ElFinderServices.xml");
    let failures = moqui_core::service::lint(&[services]).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}

/// The hash Java makes of a path under the `db_` volume.
fn hash(path: &str) -> String {
    use base64::Engine as _;
    format!("db_{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(path))
}

/// Run one command. `other` holds the request parameters as `ec.web.parameters` would.
fn command(root: &str, cmd: &str, target: &str, other: Vec<(&str, Value)>) -> BTreeMap<String, Value> {
    let other: moqui_lib::object::ValueMap = other.into_iter().map(|(key, value)| (key.to_string(), value)).collect();
    let mut parameters = BTreeMap::new();
    parameters.insert("cmd".to_string(), Value::string(cmd));
    parameters.insert("target".to_string(), Value::string(target));
    parameters.insert("resourceRoot".to_string(), Value::string(root));
    parameters.insert("otherParameters".to_string(), Value::Map(other));
    moqui_core::service::sync(RUN_COMMAND, &parameters).unwrap()
}

fn response(out: &BTreeMap<String, Value>) -> serde_json::Value {
    let value = out.get("responseMap").cloned().unwrap_or(Value::Null);
    serde_json::from_str(&moqui_core::entity::query_rest::encode_json(&value)).unwrap()
}

fn names(list: &serde_json::Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn upload(name: &str, bytes: &[u8]) -> Value {
    UploadedFile::in_memory("upload[]", name, "text/plain", bytes.to_vec()).into_value()
}

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_dir(label: &str) -> TempDir {
    let dir = std::env::temp_dir().join(format!("moqui-elfinder-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

#[test]
fn a_parent_is_one_level_up_and_none_at_the_top_of_a_scheme() {
    assert_eq!(
        parent_location("dbresource://a/b/c"),
        Some("dbresource://a/b".to_string())
    );
    assert_eq!(parent_location("dbresource://a/b/"), Some("dbresource://a".to_string()));
    assert_eq!(parent_location("dbresource://a"), Some("dbresource://".to_string()));
    assert_eq!(parent_location("dbresource:///"), None);
    assert_eq!(parent_location("dbresource://"), Some("dbresource:".to_string()));
    assert_eq!(parent_location("file:/tmp/x"), Some("file:/tmp".to_string()));
    assert_eq!(parent_location("file:/tmp"), Some("file:".to_string()));
    assert_eq!(parent_location("component:"), None);
    assert_eq!(parent_location("a/b"), Some("a".to_string()));
    assert_eq!(parent_location("a"), Some(String::new()));
}

#[test]
fn hashes_are_the_java_hashes() {
    let connector = Connector {
        resource_root: "dbresource://mantle/content".to_string(),
        volume_id: "db_".to_string(),
    };
    // "root".bytes.encodeBase64() is cm9vdA== in Groovy, and the hash drops the padding.
    assert_eq!(connector.hash("root"), "db_cm9vdA");
    assert_eq!(connector.hash("a/b?c>"), "db_YS9iP2M-");
    assert_eq!(unhash("db_YS9iP2M-").as_deref(), Some("a/b?c>"));
    assert_eq!(unhash("db_cm9vdA..").as_deref(), Some("root"));
    assert_eq!(unhash("db_cm9vdA==").as_deref(), Some("root"));
    // Anything that is not a hash is no path at all, not the root.
    assert_eq!(unhash("db"), None);
    assert_eq!(unhash("db_!!!"), None);
    assert_eq!(unhash("db_gA"), None);
    assert_eq!(connector.location("").as_deref(), Some("dbresource://mantle/content"));
    // The volume ID alone decodes to the empty path, the root, as in Java.
    assert_eq!(unhash("db_").as_deref(), Some(""));
    assert_eq!(
        connector.location("db_").as_deref(),
        Some("dbresource://mantle/content")
    );
    assert_eq!(
        connector.location("db_cm9vdA").as_deref(),
        Some("dbresource://mantle/content")
    );
    assert_eq!(
        connector.location(&hash("docs/a.txt")).as_deref(),
        Some("dbresource://mantle/content/docs/a.txt")
    );
    assert_eq!(connector.location("garbage"), None);
    assert_eq!(connector.location(&hash("docs/../..")), None);
    assert_eq!(connector.relative_to_root("dbresource://mantle/content/docs/"), "docs");
    assert_eq!(safe_entry_name("C:\\temp\\a.txt"), Some("a.txt".to_string()));
    assert_eq!(safe_entry_name("../../a.txt"), Some("a.txt".to_string()));
    assert_eq!(safe_entry_name(".."), None);
    assert_eq!(safe_entry_name("a:b"), None);
    assert_eq!(safe_entry_name(""), None);
}

#[test]
fn commands_run_against_a_dbresource_volume() {
    let setup = setup();
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install();
    let root = "dbresource://elfinder";

    let opened = response(&command(
        root,
        "open",
        "",
        vec![("init", Value::string("1")), ("tree", Value::string("1"))],
    ));
    assert_eq!(opened["api"], "2.0", "{opened}");
    assert_eq!(opened["cwd"]["hash"], "db_cm9vdA", "{opened}");
    assert_eq!(opened["cwd"]["name"], root, "{opened}");
    assert_eq!(opened["cwd"]["mime"], "directory", "{opened}");
    assert_eq!(opened["cwd"]["volumeid"], "db_", "{opened}");
    assert_eq!(opened["options"]["path"], root, "{opened}");
    assert_eq!(names(&opened["files"]), vec![root.to_string()], "{opened}");

    let made = response(&command(
        root,
        "mkdir",
        "db_cm9vdA",
        vec![("name", Value::string("docs"))],
    ));
    assert_eq!(made["added"][0]["name"], "docs", "{made}");
    assert_eq!(made["added"][0]["hash"], hash("docs"), "{made}");
    assert_eq!(made["added"][0]["phash"], "db_cm9vdA", "{made}");
    assert_eq!(made["added"][0]["mime"], "directory", "{made}");

    let docs = hash("docs");
    let uploaded = response(&command(
        root,
        "upload",
        &docs,
        vec![(
            "_fileUploadList",
            Value::List(vec![upload("C:\\Users\\me\\a.txt", b"hello"), upload("..", b"skipped")]),
        )],
    ));
    assert_eq!(names(&uploaded["added"]), vec!["a.txt"], "{uploaded}");
    assert_eq!(uploaded["added"][0]["hash"], hash("docs/a.txt"), "{uploaded}");
    assert_eq!(uploaded["added"][0]["phash"], docs, "{uploaded}");
    assert_eq!(uploaded["added"][0]["mime"], "text/plain", "{uploaded}");
    assert_eq!(uploaded["added"][0]["size"], 5, "{uploaded}");

    let listed = response(&command(root, "ls", &docs, vec![]));
    assert_eq!(listed["list"], serde_json::json!(["a.txt"]), "{listed}");
    let opened = response(&command(root, "open", &docs, vec![]));
    assert_eq!(opened["cwd"]["name"], "docs", "{opened}");
    assert_eq!(names(&opened["files"]), vec!["docs", "a.txt"], "{opened}");
    let tree = response(&command(root, "tree", "db_cm9vdA", vec![]));
    assert_eq!(names(&tree["tree"]), vec![root, "docs"], "{tree}");
    let parents = response(&command(root, "parents", &docs, vec![]));
    assert_eq!(names(&parents["tree"]), vec![root, "docs"], "{parents}");
    // The root reports a child directory now.
    assert_eq!(parents["tree"][0]["dirs"], 1, "{parents}");

    let file = hash("docs/a.txt");
    let got = response(&command(root, "get", &file, vec![]));
    assert_eq!(got["content"], "hello", "{got}");
    let put = response(&command(
        root,
        "put",
        &file,
        vec![("content", Value::string("hello again"))],
    ));
    assert_eq!(put["changed"][0]["size"], 11, "{put}");
    let info = setup
        .facade
        .read_db_resource("dbresource://elfinder/docs/a.txt")
        .unwrap();
    assert_eq!(info.bytes, b"hello again");
    let sent = command(root, "file", &file, vec![("download", Value::string("1"))]);
    assert_eq!(
        sent.get("fileLocation").map(to_plain_string).as_deref(),
        Some("dbresource://elfinder/docs/a.txt")
    );
    assert_eq!(sent.get("fileInline"), Some(&Value::Bool(false)));

    let made = response(&command(
        root,
        "mkfile",
        &docs,
        vec![("name", Value::string("empty.md"))],
    ));
    assert_eq!(made["added"][0]["size"], 0, "{made}");

    let renamed = response(&command(root, "rename", &file, vec![("name", Value::string("b.txt"))]));
    assert_eq!(renamed["added"][0]["hash"], hash("docs/b.txt"), "{renamed}");
    assert_eq!(renamed["removed"], serde_json::json!([file]), "{renamed}");
    let listed = response(&command(root, "ls", &docs, vec![]));
    assert_eq!(listed["list"], serde_json::json!(["b.txt", "empty.md"]), "{listed}");
    let got = response(&command(root, "get", &hash("docs/b.txt"), vec![]));
    assert_eq!(got["content"], "hello again", "{got}");

    let missing = response(&command(root, "mkdir", &docs, vec![("name", Value::string(".."))]));
    assert_eq!(missing["error"], "No name specified for new directory", "{missing}");

    // A garbled target or the root hash removes nothing, rather than the whole volume.
    for (target, error) in [
        ("garbage", "errFileNotFound"),
        ("db_cm9vdA", "Operation not allowed on the root"),
        ("db_", "Operation not allowed on the root"),
    ] {
        let refused = response(&command(
            root,
            "rm",
            "",
            vec![("targets[]", Value::List(vec![Value::string(target)]))],
        ));
        assert_eq!(refused, serde_json::json!({ "error": error }), "{refused}");
        let listed = response(&command(root, "ls", &docs, vec![]));
        assert_eq!(listed["list"], serde_json::json!(["b.txt", "empty.md"]), "{listed}");
    }

    let removed = response(&command(
        root,
        "rm",
        "",
        vec![("targets[]", Value::List(vec![Value::string(&docs)]))],
    ));
    let removed: Vec<&str> = removed["removed"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        removed,
        vec![
            hash("docs/b.txt").as_str(),
            hash("docs/empty.md").as_str(),
            docs.as_str()
        ]
    );
    let listed = response(&command(root, "ls", "db_cm9vdA", vec![]));
    assert_eq!(listed["list"], serde_json::json!([]), "{listed}");
    assert!(
        !setup
            .facade
            .read_db_resource("dbresource://elfinder/docs")
            .unwrap()
            .exists
    );
    // a dbresource delete goes to the trash whole, with the history of its files (TrashServices.trash#Location)
    let trashed = setup
        .facade
        .find("moqui.resource.ResourceTrash")
        .unwrap()
        .eq("path", Value::string("dbresource://elfinder/docs"))
        .one()
        .unwrap()
        .expect("a trash row for the folder");
    let trash_location = to_plain_string(trashed.get("trashLocation").unwrap());
    let trash_id = to_plain_string(trashed.get("trashId").unwrap());
    assert_eq!(trash_location, format!("dbresource://.trash/{trash_id}/docs"));
    assert_eq!(to_plain_string(trashed.get("isDirectory").unwrap()), "Y", "{trashed:?}");
    let kept = setup
        .facade
        .read_db_resource(&format!("{trash_location}/b.txt"))
        .unwrap();
    assert_eq!(kept.bytes, b"hello again");
    let versions = setup
        .facade
        .db_resource_version_history(&format!("{trash_location}/b.txt"))
        .unwrap();
    assert_eq!(versions.len(), 2, "{versions:?}");
}

#[test]
fn a_target_outside_the_volume_is_an_error_and_a_name_stays_inside_it() {
    let setup = setup();
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install();
    let dir = temp_dir("traverse");
    let volume = dir.0.join("volume");
    std::fs::create_dir_all(volume.join("sub")).unwrap();
    std::fs::write(dir.0.join("secret.txt"), "outside").unwrap();
    std::fs::write(volume.join("sub/inside.txt"), "inside").unwrap();
    let root = format!("file:{}", volume.display());

    for path in [
        "../secret.txt",
        "sub/../../secret.txt",
        "..\\secret.txt",
        "/../secret.txt",
        "file:/etc/passwd",
    ] {
        let sent = command(&root, "file", &hash(path), vec![]);
        assert!(!sent.contains_key("fileLocation"), "{path}");
        assert_eq!(
            response(&sent),
            serde_json::json!({"error": "errFileNotFound"}),
            "{path}"
        );
        let got = response(&command(&root, "get", &hash(path), vec![]));
        assert_eq!(got, serde_json::json!({"error": "errFileNotFound"}), "{path}");
    }
    let listed = response(&command(&root, "ls", &hash("sub/../.."), vec![]));
    assert_eq!(listed, serde_json::json!({"error": "errFileNotFound"}), "{listed}");
    let listed = response(&command(&root, "ls", "garbage", vec![]));
    assert_eq!(listed, serde_json::json!({"error": "errFileNotFound"}), "{listed}");
    let got = response(&command(&root, "get", &hash("sub/./inside.txt"), vec![]));
    assert_eq!(got["content"], "inside", "{got}");

    // A name keeps only its last part, so a new directory or upload lands in the target.
    let made = response(&command(
        &root,
        "mkdir",
        &hash("sub"),
        vec![("name", Value::string("../../evil"))],
    ));
    assert_eq!(made["added"][0]["hash"], hash("sub/evil"), "{made}");
    assert!(volume.join("sub/evil").is_dir());
    assert!(!dir.0.join("evil").exists());
    let refused = response(&command(
        &root,
        "upload",
        &hash("../.."),
        vec![("_fileUploadList", Value::List(vec![upload("../up.txt", b"up")]))],
    ));
    assert_eq!(refused, serde_json::json!({"error": "errFileNotFound"}), "{refused}");
    assert!(!dir.0.join("up.txt").exists());
    let uploaded = response(&command(
        &root,
        "upload",
        "db_cm9vdA",
        vec![("_fileUploadList", Value::List(vec![upload("../up.txt", b"up")]))],
    ));
    assert_eq!(uploaded["added"][0]["hash"], hash("up.txt"), "{uploaded}");
    assert_eq!(std::fs::read_to_string(volume.join("up.txt")).unwrap(), "up");
    let renamed = response(&command(
        &root,
        "rename",
        &hash("up.txt"),
        vec![("name", Value::string("../moved.txt"))],
    ));
    assert_eq!(renamed["added"][0]["hash"], hash("moved.txt"), "{renamed}");
    assert!(volume.join("moved.txt").is_file());
    assert!(!dir.0.join("moved.txt").exists());

    // rm, rename and put with a garbled target or on the root itself are errors that touch nothing.
    for targets in [
        vec![Value::string("garbage")],
        vec![Value::string("db_!!!")],
        vec![Value::string(hash("../secret.txt"))],
        vec![Value::string(hash("sub/inside.txt")), Value::string("garbage")],
    ] {
        let removed = response(&command(&root, "rm", "", vec![("targets[]", Value::List(targets))]));
        assert_eq!(removed, serde_json::json!({"error": "errFileNotFound"}), "{removed}");
    }
    for target in ["db_cm9vdA", ""] {
        let removed = response(&command(
            &root,
            "rm",
            "",
            vec![("targets[]", Value::List(vec![Value::string(target)]))],
        ));
        assert_eq!(removed["error"], "Operation not allowed on the root", "{removed}");
    }
    let renamed = response(&command(
        &root,
        "rename",
        "db_cm9vdA",
        vec![("name", Value::string("x"))],
    ));
    assert_eq!(renamed["error"], "Operation not allowed on the root", "{renamed}");
    let renamed = response(&command(&root, "rename", "garbage", vec![("name", Value::string("x"))]));
    assert_eq!(renamed["error"], "errFileNotFound", "{renamed}");
    let put = response(&command(
        &root,
        "put",
        "db_cm9vdA",
        vec![("content", Value::string("x"))],
    ));
    assert_eq!(put["error"], "Operation not allowed on the root", "{put}");
    let put = response(&command(&root, "put", "garbage", vec![("content", Value::string("x"))]));
    assert_eq!(put["error"], "errFileNotFound", "{put}");
    assert_eq!(
        std::fs::read_to_string(volume.join("sub/inside.txt")).unwrap(),
        "inside"
    );
    assert!(volume.join("sub/evil").is_dir());
    assert!(volume.join("moved.txt").is_file());

    // A content:// root is an error that names it.
    let mut parameters = BTreeMap::new();
    parameters.insert("cmd".to_string(), Value::string("ls"));
    parameters.insert("target".to_string(), Value::string("db_cm9vdA"));
    parameters.insert("resourceRoot".to_string(), Value::string("content://main/files"));
    assert!(moqui_core::service::sync(RUN_COMMAND, &parameters).unwrap().is_empty());
    let errors = setup.context.message().errors().join("\n");
    assert!(errors.contains("content://main/files"), "{errors}");
    assert_eq!(std::fs::read_to_string(dir.0.join("secret.txt")).unwrap(), "outside");
}

#[cfg(unix)]
#[test]
fn removing_a_directory_removes_a_link_in_it_not_what_the_link_points_to() {
    let setup = setup();
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install();
    let dir = temp_dir("symlink");
    let volume = dir.0.join("volume");
    let outside = dir.0.join("outside");
    std::fs::create_dir_all(volume.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("keep.txt"), "keep").unwrap();
    std::os::unix::fs::symlink(&outside, volume.join("sub/link")).unwrap();
    std::os::unix::fs::symlink(&outside, volume.join("top")).unwrap();
    let root = format!("file:{}", volume.display());

    for target in ["sub", "top"] {
        let removed = response(&command(
            &root,
            "rm",
            "",
            vec![("targets[]", Value::List(vec![Value::string(hash(target))]))],
        ));
        assert!(removed.get("error").is_none(), "{removed}");
    }
    assert!(!volume.join("sub").exists());
    assert!(std::fs::symlink_metadata(volume.join("top")).is_err());
    assert_eq!(std::fs::read_to_string(outside.join("keep.txt")).unwrap(), "keep");
}

/// SEC-FIL-08: in production a file or code root is not served at all, a read (`get`, `file`) as well as a write, so
/// `/resources` cannot hand `runtime/.env` to an ADMIN user; a data root is served.
#[test]
fn a_file_root_is_not_served_in_production_and_a_data_root_is() {
    assert!(root_refused(true, "file:runtime"));
    assert!(root_refused(true, "runtime://.env"));
    assert!(root_refused(true, "component://webroot"));
    assert!(!root_refused(true, "dbresource://mantle/content"));
    assert!(!root_refused(true, "content://main"));
    assert!(!root_refused(true, "git://repo"));
    assert!(!root_refused(false, "file:runtime"));

    // A boot of the default conf leaves instance@purpose production for the process; the connector
    // reads it through the thread's override, so the other tests here are not production.
    let setup = setup();
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install();
    let dir = temp_dir("production");
    std::fs::create_dir_all(dir.0.join("sub")).unwrap();
    std::fs::write(dir.0.join(".env"), "MOQUI_SECRET=x").unwrap();
    let root = format!("file:{}", dir.0.display());
    let mkdir = || {
        response(&command(
            &root,
            "mkdir",
            &hash("sub"),
            vec![("name", Value::string("made"))],
        ))
    };
    let get = || response(&command(&root, "get", &hash(".env"), vec![]));
    moqui_core::web::TEST_PRODUCTION.with(|flag| flag.set(Some(true)));
    let refused = mkdir();
    let read = get();
    let file = command(&root, "file", &hash(".env"), vec![]);
    moqui_core::web::TEST_PRODUCTION.with(|flag| flag.set(Some(false)));
    let refusal = "This resource root is not served on a production instance";
    assert_eq!(refused["error"], refusal, "{refused}");
    assert_eq!(read["error"], refusal, "{read}");
    assert!(read.get("content").is_none(), "{read}");
    assert!(!file.contains_key("fileLocation"), "{file:?}");
    assert_eq!(get()["content"], "MOQUI_SECRET=x", "served on a dev instance");
    let made = mkdir();
    assert!(made.get("error").is_none(), "{made}");
    assert!(dir.0.join("sub/made").is_dir());
}

/// SEC-CLI-82: a write command runs only from the file manager's own request, its fetch or one with the session's
/// token: never from another site, and never from a link or an image of this site in a stored text, which a reader's
/// browser loads as a page or an image of this site with the session's cookie.
#[test]
fn a_file_change_runs_only_from_the_file_managers_own_request() {
    let request = |headers: &[(&str, &str)]| {
        let mut request = moqui_core::web::WebRequest::new("GET", "/resources");
        request.set_header("Host", "app.example.com");
        for (name, value) in headers {
            request.set_header(*name, *value);
        }
        request
    };
    let refused = |headers: &[(&str, &str)]| super::file_change_refused(&request(headers), "", false);
    let program_refused = |headers: &[(&str, &str)]| super::file_change_refused(&request(headers), "", true);
    let same = ("Sec-Fetch-Site", "same-origin");
    assert!(
        !refused(&[same, ("Sec-Fetch-Dest", "empty")]),
        "the file manager's fetch"
    );
    assert!(
        refused(&[same, ("Sec-Fetch-Dest", "document")]),
        "a link clicked in a stored text"
    );
    assert!(
        refused(&[same, ("Sec-Fetch-Dest", "image")]),
        "an image in a stored text"
    );
    assert!(
        refused(&[("Sec-Fetch-Site", "cross-site"), ("Sec-Fetch-Dest", "empty")]),
        "another site"
    );
    assert!(refused(&[]), "no fetch headers and no session token");
    // a program signed in by a request header (Basic, api_key) sends no fetch headers; a browser holding the same
    // credentials sends them when it loads a link or an image
    assert!(!program_refused(&[]), "a program's request");
    assert!(
        program_refused(&[same, ("Sec-Fetch-Dest", "image")]),
        "an image loaded by a browser with Basic credentials"
    );
    assert!(
        program_refused(&[same, ("Sec-Fetch-Dest", "document")]),
        "a link followed by a browser with Basic credentials"
    );
    assert!(
        program_refused(&[("Sec-Fetch-Site", "cross-site")]),
        "another site, whatever the credential"
    );
}

/// A text saved in the editor may be any kind of file, by its name: the malware scan has its say as at an upload.
#[test]
fn a_text_put_that_the_malware_scan_refuses_is_not_written() {
    use moqui_core::resource::malware::stand_in::{eicar, StandIn};
    let setup = setup();
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install();
    let root = "dbresource://scanned";
    let made = response(&command(
        root,
        "upload",
        "db_cm9vdA",
        vec![("_fileUploadList", Value::List(vec![upload("run.bat", b"rem")]))],
    ));
    assert_eq!(names(&made["added"]), vec!["run.bat"], "{made}");
    let scanner = StandIn::start().unwrap();
    let address = scanner.address();
    let factory = setup.context.factory();
    factory
        .set_conf_value("resource-facade/malware-scan@address", Some(&address), false)
        .unwrap();
    let file = hash("run.bat");
    let put = |text: &str| response(&command(root, "put", &file, vec![("content", Value::string(text))]));
    let refused = put(&eicar());
    let told = refused["error"].as_str().unwrap_or_default();
    assert!(
        told.contains("the check for malware found something in it"),
        "{refused}"
    );
    assert_eq!(response(&command(root, "get", &file, vec![]))["content"], "rem");
    let kept = put("rem two");
    assert_eq!(kept["changed"][0]["size"], 7, "{kept}");
}
