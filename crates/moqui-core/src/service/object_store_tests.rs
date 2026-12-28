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

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use base64::Engine as _;
use moqui_lib::codec::hex_encode;
use moqui_lib::object::{to_plain_string, Value, ValueMap};
use sha2::{Digest as _, Sha256};

use super::{extract_parts, plain_segment, LocalStore, INTERNAL_DIR, UPLOAD_DAYS};
use crate::context::{conf_env, conf_schema, ExecutionContext, ExecutionContextFactory};
use crate::service::ServicePools;

const SERVICE_PREFIX: &str = "org.moqui.storage.ObjectStoreServices";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let mut raw = [0_u8; 8];
        getrandom::fill(&mut raw).unwrap();
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("moqui-object-store-{label}-{}", hex_encode(&raw)));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn setup_context(conf_xml: &str) -> ExecutionContext {
    let ctx = ExecutionContextFactory::test_context_in(conf_xml, ServicePools::idle(), crate::context::framework_dir());
    let facade = crate::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let path = crate::context::framework_dir().join("service/org/moqui/storage/ObjectStoreServices.xml");
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(
        failures.is_empty(),
        "ObjectStoreServices.xml lint failures: {failures:?}"
    );
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
    account.set("userId", Value::string("objuser"));
    account.set("username", Value::string("objuser"));
    account.set("userFullName", Value::string("Object Store User"));
    account.create(&facade).unwrap();
    drop(_authz);
    drop(_entered);
    ctx
}

fn call_ok(name: &str, params: impl IntoIterator<Item = (&'static str, Value)>) -> BTreeMap<String, Value> {
    let input: BTreeMap<String, Value> = params.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let out = crate::service::sync(&format!("{SERVICE_PREFIX}.{name}"), &input).unwrap();
    let errors = ExecutionContext::with_current(|ec| {
        let errs = ec.message().errors().to_vec();
        ec.message().clear_errors();
        errs
    })
    .unwrap_or_default();
    assert!(errors.is_empty(), "{name} failed unexpectedly: {errors:?}");
    out
}

fn call_expect_error(name: &str, params: impl IntoIterator<Item = (&'static str, Value)>) -> String {
    let input: BTreeMap<String, Value> = params.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let result = crate::service::sync(&format!("{SERVICE_PREFIX}.{name}"), &input);
    let msg_errors = ExecutionContext::with_current(|ec| {
        let errs = ec.message().errors().to_vec();
        ec.message().clear_errors();
        errs
    })
    .unwrap_or_default();
    match result {
        Err(err) => err.to_string(),
        Ok(_) => {
            assert!(
                !msg_errors.is_empty(),
                "{name} was expected to fail, but succeeded with no errors"
            );
            msg_errors.join("; ")
        }
    }
}

fn assert_no_secrets(text: &str, secrets: &[&str]) {
    for secret in secrets {
        assert!(!text.contains(secret), "secret leaked in output/error: {text}");
    }
}

fn exercise_ten_operations(store_name: &str, forbidden_secrets: &[&str]) {
    // 1. head#Object on absent key
    let missing = call_ok(
        "head#Object",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/absent.bin")),
        ],
    );
    assert_eq!(missing.get("exists"), Some(&Value::Bool(false)));

    // 2. put#Object with contentBase64 + valid sha256 + contentType
    let data = b"0123456789abcdef-object-payload".to_vec();
    let good_sha = hex_encode(&Sha256::digest(&data));
    let b64 = base64::engine::general_purpose::STANDARD.encode(&data);

    // Bad SHA-256 rejected before write
    let bad_sha_err = call_expect_error(
        "put#Object",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/bad.bin")),
            ("contentBase64", Value::string(&b64)),
            ("sha256", Value::string("0".repeat(64))),
        ],
    );
    assert!(
        bad_sha_err.to_ascii_lowercase().contains("sha-256") || bad_sha_err.to_ascii_lowercase().contains("checksum"),
        "{bad_sha_err}"
    );
    assert_no_secrets(&bad_sha_err, forbidden_secrets);

    // Payload exceeding max-part-bytes (128) rejected
    let oversized_err = call_expect_error(
        "put#Object",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/too-big.bin")),
            ("bytes", Value::Bytes(vec![b'x'; 200])),
        ],
    );
    assert!(oversized_err.contains("max-part-bytes"), "{oversized_err}");
    assert_no_secrets(&oversized_err, forbidden_secrets);

    let put = call_ok(
        "put#Object",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/hello.bin")),
            ("contentBase64", Value::string(&b64)),
            ("contentType", Value::string("application/octet-stream")),
            ("sha256", Value::string(&good_sha)),
        ],
    );
    assert_eq!(put.get("bytes"), Some(&Value::I64(data.len() as i64)));
    let etag = put
        .get("etag")
        .and_then(Value::as_str)
        .expect("etag expected")
        .to_string();
    assert_no_secrets(&format!("{put:?}"), forbidden_secrets);

    // 3. head#Object on existing key
    let head = call_ok(
        "head#Object",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/hello.bin")),
        ],
    );
    assert_eq!(head.get("exists"), Some(&Value::Bool(true)));
    assert_eq!(head.get("size"), Some(&Value::I64(data.len() as i64)));
    assert_eq!(head.get("etag").and_then(Value::as_str), Some(etag.as_str()));
    assert_eq!(
        head.get("contentType").and_then(Value::as_str),
        Some("application/octet-stream")
    );
    assert!(head.get("lastModified").and_then(Value::as_str).is_some());
    assert_no_secrets(&format!("{head:?}"), forbidden_secrets);

    // 4. get#ObjectRange full + partial + out-of-range + maxBytes bound
    let full = call_ok(
        "get#ObjectRange",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/hello.bin")),
        ],
    );
    assert_eq!(full.get("bytes"), Some(&Value::Bytes(data.clone())));
    assert_eq!(full.get("contentBase64").and_then(Value::as_str), Some(b64.as_str()));
    assert_eq!(full.get("size"), Some(&Value::I64(data.len() as i64)));
    assert_eq!(full.get("totalSize"), Some(&Value::I64(data.len() as i64)));
    assert_eq!(full.get("partial"), Some(&Value::Bool(false)));
    assert_no_secrets(&format!("{full:?}"), forbidden_secrets);

    let slice = call_ok(
        "get#ObjectRange",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/hello.bin")),
            ("startByte", Value::I64(4)),
            ("endByte", Value::I64(15)),
        ],
    );
    assert_eq!(slice.get("bytes"), Some(&Value::Bytes(data[4..=15].to_vec())));
    assert_eq!(slice.get("size"), Some(&Value::I64(12)));
    assert_eq!(slice.get("totalSize"), Some(&Value::I64(data.len() as i64)));
    assert_eq!(slice.get("partial"), Some(&Value::Bool(true)));
    assert_eq!(
        slice.get("contentRange").and_then(Value::as_str),
        Some(format!("bytes 4-15/{}", data.len()).as_str())
    );

    // Out-of-range fails
    let oor_err = call_expect_error(
        "get#ObjectRange",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/hello.bin")),
            ("startByte", Value::I64(500)),
            ("endByte", Value::I64(510)),
        ],
    );
    assert!(!oor_err.is_empty());
    assert_no_secrets(&oor_err, forbidden_secrets);

    // Hard memory cap enforced via maxBytes
    let cap_err = call_expect_error(
        "get#ObjectRange",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/hello.bin")),
            ("maxBytes", Value::I64(10)),
        ],
    );
    assert!(cap_err.contains("max_bytes"), "{cap_err}");
    assert_no_secrets(&cap_err, forbidden_secrets);

    // 5-8. Resumable multipart upload: start -> part 1 -> list -> part 2 -> complete -> read back
    let started = call_ok(
        "start#MultipartUpload",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/assembled.bin")),
            ("contentType", Value::string("video/mp4")),
        ],
    );
    let upload_id = started
        .get("uploadId")
        .and_then(Value::as_str)
        .expect("uploadId")
        .to_string();

    let part1_bytes = b"chunk-one-".to_vec();
    let part1_sha = hex_encode(&Sha256::digest(&part1_bytes));
    let part1 = call_ok(
        "put#MultipartPart",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/assembled.bin")),
            ("uploadId", Value::string(&upload_id)),
            ("partNumber", Value::I64(1)),
            ("bytes", Value::Bytes(part1_bytes.clone())),
            ("sha256", Value::string(&part1_sha)),
        ],
    );
    assert_eq!(part1.get("partNumber"), Some(&Value::I64(1)));
    assert_eq!(part1.get("size"), Some(&Value::I64(part1_bytes.len() as i64)));

    // Resumption check: list#MultipartParts sees part #1
    let listed1 = call_ok(
        "list#MultipartParts",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/assembled.bin")),
            ("uploadId", Value::string(&upload_id)),
        ],
    );
    let Some(Value::List(parts_after_1)) = listed1.get("parts") else {
        panic!("expected parts list, got {listed1:?}");
    };
    assert_eq!(parts_after_1.len(), 1);

    let part2_bytes = b"chunk-two-end".to_vec();
    let part2 = call_ok(
        "put#MultipartPart",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/assembled.bin")),
            ("uploadId", Value::string(&upload_id)),
            ("partNumber", Value::I64(2)),
            ("bytes", Value::Bytes(part2_bytes.clone())),
        ],
    );
    assert_eq!(part2.get("partNumber"), Some(&Value::I64(2)));

    let listed2 = call_ok(
        "list#MultipartParts",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/assembled.bin")),
            ("uploadId", Value::string(&upload_id)),
        ],
    );
    let parts_value = listed2.get("parts").cloned().expect("parts list");
    let completed = call_ok(
        "complete#MultipartUpload",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/assembled.bin")),
            ("uploadId", Value::string(&upload_id)),
            ("parts", parts_value),
        ],
    );
    let mut expected_combined = Vec::new();
    expected_combined.extend_from_slice(&part1_bytes);
    expected_combined.extend_from_slice(&part2_bytes);
    assert_eq!(
        completed.get("bytes"),
        Some(&Value::I64(expected_combined.len() as i64))
    );
    assert!(completed.get("etag").and_then(Value::as_str).is_some());

    let read_mp = call_ok(
        "get#ObjectRange",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/assembled.bin")),
        ],
    );
    assert_eq!(read_mp.get("bytes"), Some(&Value::Bytes(expected_combined)));
    assert_eq!(read_mp.get("contentType").and_then(Value::as_str), Some("video/mp4"));

    // 9. abort#MultipartUpload cleans up staged upload
    let aborted_start = call_ok(
        "start#MultipartUpload",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/cancelled.bin")),
        ],
    );
    let abort_id = aborted_start
        .get("uploadId")
        .and_then(Value::as_str)
        .expect("uploadId")
        .to_string();
    call_ok(
        "put#MultipartPart",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/cancelled.bin")),
            ("uploadId", Value::string(&abort_id)),
            ("partNumber", Value::I64(1)),
            ("bytes", Value::Bytes(b"temp".to_vec())),
        ],
    );
    let aborted = call_ok(
        "abort#MultipartUpload",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/cancelled.bin")),
            ("uploadId", Value::string(&abort_id)),
        ],
    );
    assert_eq!(aborted.get("aborted"), Some(&Value::Bool(true)));
    let after_abort_err = call_expect_error(
        "list#MultipartParts",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("mp/cancelled.bin")),
            ("uploadId", Value::string(&abort_id)),
        ],
    );
    assert!(!after_abort_err.is_empty());

    // 10. list#Objects & delete#Object
    let listed_all = call_ok("list#Objects", [("storeName", Value::string(store_name))]);
    let Some(Value::List(all_items)) = listed_all.get("objects") else {
        panic!("expected objects list");
    };
    let all_keys: Vec<String> = all_items
        .iter()
        .map(|entry| {
            let Value::Map(map) = entry else { panic!("expected map") };
            to_plain_string(map.get("key").unwrap())
        })
        .collect();
    assert_eq!(all_keys, vec!["docs/hello.bin", "mp/assembled.bin"]);
    assert!(!listed_all.contains_key("nextAfterKey"));

    // one at a time, from the last key on
    let keys_of = |listed: &BTreeMap<String, Value>| match listed.get("objects") {
        Some(Value::List(items)) => items
            .iter()
            .map(|entry| match entry {
                Value::Map(map) => to_plain_string(map.get("key").unwrap()),
                _ => panic!("expected map"),
            })
            .collect::<Vec<_>>(),
        _ => panic!("expected objects list"),
    };
    let page = |after: &str| {
        call_ok(
            "list#Objects",
            [
                ("storeName", Value::string(store_name)),
                ("maxCount", Value::I64(1)),
                ("afterKey", Value::string(after)),
            ],
        )
    };
    let first = page("");
    assert_eq!(keys_of(&first), vec!["docs/hello.bin"]);
    assert_eq!(first.get("nextAfterKey"), Some(&Value::string("docs/hello.bin")));
    let second = page("docs/hello.bin");
    assert_eq!(keys_of(&second), vec!["mp/assembled.bin"]);
    assert!(!second.contains_key("nextAfterKey"));

    let listed_prefix = call_ok(
        "list#Objects",
        [
            ("storeName", Value::string(store_name)),
            ("prefix", Value::string("docs/")),
        ],
    );
    let Some(Value::List(prefix_items)) = listed_prefix.get("objects") else {
        panic!("expected objects list");
    };
    assert_eq!(prefix_items.len(), 1);

    let deleted = call_ok(
        "delete#Object",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/hello.bin")),
        ],
    );
    assert_eq!(deleted.get("deleted"), Some(&Value::Bool(true)));
    let after_delete = call_ok(
        "head#Object",
        [
            ("storeName", Value::string(store_name)),
            ("objectKey", Value::string("docs/hello.bin")),
        ],
    );
    assert_eq!(after_delete.get("exists"), Some(&Value::Bool(false)));
}

#[test]
fn local_store_requires_auth_and_runs_all_ten_operations_safely() {
    let dir = TempDir::new("local");
    let conf = format!(
        r#"<moqui-conf><resource-facade>
            <object-store name="local" url="file://{}" max-read-bytes="64" max-part-bytes="128"/>
        </resource-facade></moqui-conf>"#,
        dir.path.display()
    );
    let ctx = setup_context(&conf);
    let _entered = ctx.enter();

    // Unauthenticated call is rejected (authenticate="true")
    let unauth = crate::service::sync(
        &format!("{SERVICE_PREFIX}.head#Object"),
        &BTreeMap::from([
            ("storeName".to_string(), Value::string("local")),
            ("objectKey".to_string(), Value::string("a.txt")),
        ]),
    )
    .unwrap_err();
    assert_eq!(unauth.kind(), crate::context::ErrorKind::AuthenticationRequired);

    crate::user::internal_login_user("objuser").unwrap();
    exercise_ten_operations("local", &[]);

    // Path traversal & reserved segment rejections
    for bad_key in [
        "../etc/passwd",
        "a/../b",
        "/etc/passwd",
        "a\\b",
        "a//b",
        "a/",
        ".",
        "..",
        ".moqui-object-store/meta.json",
    ] {
        let err = call_expect_error(
            "put#Object",
            [
                ("storeName", Value::string("local")),
                ("objectKey", Value::string(bad_key)),
                ("bytes", Value::Bytes(b"x".to_vec())),
            ],
        );
        assert!(
            err.contains("invalid objectKey"),
            "key {bad_key:?} should be rejected, got: {err}"
        );
    }

    for bad_prefix in ["../etc", "a/../b", "/abs", "a\\b", ".moqui-object-store"] {
        let err = call_expect_error(
            "list#Objects",
            [
                ("storeName", Value::string("local")),
                ("prefix", Value::string(bad_prefix)),
            ],
        );
        assert!(
            err.contains("invalid prefix"),
            "prefix {bad_prefix:?} should be rejected, got: {err}"
        );
    }

    let bad_store = call_expect_error(
        "head#Object",
        [
            ("storeName", Value::string("local]@url")),
            ("objectKey", Value::string("a.txt")),
        ],
    );
    assert!(bad_store.contains("invalid storeName"), "{bad_store}");

    let bad_upload_id = call_expect_error(
        "list#MultipartParts",
        [
            ("storeName", Value::string("local")),
            ("objectKey", Value::string("a.txt")),
            ("uploadId", Value::string("../escape")),
        ],
    );
    assert!(bad_upload_id.contains("invalid uploadId"), "{bad_upload_id}");

    // Bad parts list on complete#MultipartUpload
    let mut bad_part = ValueMap::default();
    bad_part.insert("partNumber".to_string(), Value::I64(1));
    let missing_etag_err = call_expect_error(
        "complete#MultipartUpload",
        [
            ("storeName", Value::string("local")),
            ("objectKey", Value::string("a.txt")),
            ("uploadId", Value::string("abcd1234")),
            ("parts", Value::List(vec![Value::Map(bad_part)])),
        ],
    );
    assert!(missing_etag_err.contains("etag"), "{missing_etag_err}");
}

#[test]
fn what_is_kept_of_a_local_object_is_of_the_content_that_is_there() {
    let dir = TempDir::new("kept");
    let store = LocalStore { root: dir.path.clone() };
    let put = store.put("a.txt", b"first".to_vec(), Some("text/plain"), None).unwrap();
    let head = store.head("a.txt").unwrap().unwrap();
    assert_eq!(
        (head.etag, head.content_type.as_deref()),
        (put.etag, Some("text/plain"))
    );
    // replaced by another program
    std::fs::write(dir.path.join("a.txt"), b"second one").unwrap();
    let head = store.head("a.txt").unwrap().unwrap();
    let digest = hex_encode(&Sha256::digest(b"second one"));
    assert_eq!((head.etag, head.content_type), (Some(format!("\"{digest}\"")), None));
}

#[test]
fn an_upload_left_unfinished_for_days_goes_when_another_starts() {
    let dir = TempDir::new("uploads");
    let store = LocalStore { root: dir.path.clone() };
    let left = store.start_multipart("old.bin", None).unwrap();
    let recent = store.start_multipart("recent.bin", None).unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs((UPLOAD_DAYS + 1) * 86_400);
    std::fs::File::open(store.upload_dir(&left).unwrap())
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    store.start_multipart("new.bin", None).unwrap();
    assert!(!store.upload_dir(&left).unwrap().exists());
    assert!(store.upload_dir(&recent).unwrap().exists());
}

#[test]
fn a_part_is_named_once_when_an_upload_is_completed() {
    let part = |number: i64| {
        let mut map = ValueMap::default();
        map.insert("partNumber".to_string(), Value::I64(number));
        map.insert("etag".to_string(), Value::string("e"));
        Value::Map(map)
    };
    let parts = |numbers: &[i64]| {
        extract_parts(&BTreeMap::from([(
            "parts".to_string(),
            Value::List(numbers.iter().map(|number| part(*number)).collect()),
        )]))
    };
    assert_eq!(parts(&[1, 2]).unwrap().len(), 2);
    assert!(parts(&[1, 2, 1]).unwrap_err().to_string().contains("named twice"));
}

#[test]
fn a_segment_of_a_key_is_a_plain_name_on_every_system() {
    for name in ["report.pdf", "2026-12-28T10:00", ".hidden", "a b"] {
        assert!(plain_segment(name, false), "{name}");
    }
    for name in [".", "..", INTERNAL_DIR, ".MOQUI-object-store"] {
        assert!(!plain_segment(name, false), "{name}");
    }
    assert!(plain_segment("report.pdf", true));
    for name in ["C:", "a:b", "a.", "a "] {
        assert!(!plain_segment(name, true), "{name}");
    }
}

#[test]
fn conf_schema_marks_object_store_credentials_as_server_only_secrets() {
    let unit = conf_schema::unit(&["resource-facade", "object-store"]).expect("object-store conf unit");
    assert_eq!(unit.class, conf_schema::Class::Live);
    assert_eq!(unit.key, conf_schema::Key::By(&["name"]));
    assert!(conf_env::selector_secret(
        "resource-facade/object-store[archive]@access-key"
    ));
    assert!(conf_env::selector_secret(
        "resource-facade/object-store[archive]@secret-key"
    ));
    assert!(!conf_env::selector_secret("resource-facade/object-store[archive]@url"));
}

#[cfg(feature = "backup-s3")]
mod s3_integration {
    use std::collections::BTreeMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    use moqui_lib::codec::hex_encode;
    use sha2::Sha256;

    use super::*;

    #[derive(Clone)]
    struct StoredObj {
        data: Vec<u8>,
        content_type: Option<String>,
        etag: String,
    }

    #[derive(Default)]
    struct PendingMp {
        content_type: Option<String>,
        parts: BTreeMap<usize, (Vec<u8>, String)>,
    }

    #[derive(Default)]
    struct FakeState {
        objects: BTreeMap<String, StoredObj>,
        uploads: BTreeMap<String, PendingMp>,
    }

    fn spawn_fake_s3() -> (String, Arc<Mutex<FakeState>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(FakeState::default()));
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = shared.clone();
                std::thread::spawn(move || serve(stream, &state));
            }
        });
        (format!("http://127.0.0.1:{port}"), state)
    }

    fn percent_decode(text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                if let Some(val) = text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn serve(stream: TcpStream, state: &Mutex<FakeState>) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut out = stream;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let mut parts = line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let target = parts.next().unwrap_or("").to_string();
            let mut headers = BTreeMap::new();
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).unwrap();
                let h = h.trim_end();
                if h.is_empty() {
                    break;
                }
                let (k, v) = h.split_once(':').unwrap();
                headers.insert(k.to_ascii_lowercase(), v.trim().to_string());
            }
            let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            assert!(headers
                .get("authorization")
                .is_some_and(|v| v.starts_with("AWS4-HMAC-SHA256 ")));

            let (status, extra, reply, declared_len) = handle(&method, &target, &headers, body, state);
            let content_len = declared_len.unwrap_or(reply.len());
            let head = format!("HTTP/1.1 {status} OK\r\ncontent-length: {content_len}\r\n{extra}\r\n");
            if out.write_all(head.as_bytes()).is_err() {
                return;
            }
            if method != "HEAD" && !reply.is_empty() && out.write_all(&reply).is_err() {
                return;
            }
        }
    }

    fn handle(
        method: &str,
        target: &str,
        headers: &BTreeMap<String, String>,
        body: Vec<u8>,
        state: &Mutex<FakeState>,
    ) -> (u16, String, Vec<u8>, Option<usize>) {
        let mut state = state.lock().unwrap();
        let (path, raw_query) = target.split_once('?').unwrap_or((target, ""));
        let query: BTreeMap<String, String> = raw_query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                (k.to_string(), percent_decode(v))
            })
            .collect();
        let key = percent_decode(path.strip_prefix("/testbucket").unwrap().trim_start_matches('/'));
        match method {
            "HEAD" => match state.objects.get(&key) {
                Some(obj) => {
                    let mut extra = format!("etag: {}\r\nlast-modified: Wed, 23 Dec 2026 00:00:00 GMT\r\n", obj.etag);
                    if let Some(ct) = &obj.content_type {
                        extra.push_str(&format!("content-type: {ct}\r\n"));
                    }
                    (200, extra, Vec::new(), Some(obj.data.len()))
                }
                None => (404, String::new(), Vec::new(), Some(0)),
            },
            "GET" if query.get("list-type").map(String::as_str) == Some("2") => {
                let prefix = query.get("prefix").cloned().unwrap_or_default();
                let mut xml = String::from("<?xml version=\"1.0\"?><ListBucketResult><IsTruncated>false</IsTruncated>");
                let after = query.get("start-after").cloned().unwrap_or_default();
                let max = query.get("max-keys").map_or(1000, |max| max.parse::<usize>().unwrap());
                let found = state
                    .objects
                    .iter()
                    .filter(|(k, _)| k.starts_with(&prefix) && **k > after);
                for (name, obj) in found.take(max) {
                    xml.push_str(&format!(
                        "<Contents><Key>{name}</Key><Size>{}</Size></Contents>",
                        obj.data.len()
                    ));
                }
                xml.push_str("</ListBucketResult>");
                (200, String::new(), xml.into_bytes(), None)
            }
            "GET" if query.contains_key("uploadId") => {
                let Some(upload) = state.uploads.get(&query["uploadId"]) else {
                    return (
                        404,
                        String::new(),
                        b"<?xml version=\"1.0\"?><Error><Code>NoSuchUpload</Code><Message>missing</Message></Error>"
                            .to_vec(),
                        None,
                    );
                };
                let mut xml = String::from("<?xml version=\"1.0\"?><ListPartsResult><IsTruncated>false</IsTruncated>");
                for (num, (data, etag)) in &upload.parts {
                    let esc = etag.replace('"', "&quot;");
                    xml.push_str(&format!(
                        "<Part><PartNumber>{num}</PartNumber><ETag>{esc}</ETag><Size>{}</Size></Part>",
                        data.len()
                    ));
                }
                xml.push_str("</ListPartsResult>");
                (200, String::new(), xml.into_bytes(), None)
            }
            "GET" => match state.objects.get(&key) {
                Some(obj) => {
                    let mut extra = format!("etag: {}\r\n", obj.etag);
                    if let Some(ct) = &obj.content_type {
                        extra.push_str(&format!("content-type: {ct}\r\n"));
                    }
                    if let Some(range) = headers.get("range") {
                        let spec = range.strip_prefix("bytes=").unwrap_or("");
                        let (s, e) = spec.split_once('-').unwrap_or(("", ""));
                        let start: usize = s.parse().unwrap_or(usize::MAX);
                        let end: usize = e.parse().unwrap_or(usize::MAX);
                        let total = obj.data.len();
                        if total == 0 || start >= total || end < start {
                            return (
                                416,
                                format!("content-range: bytes */{total}\r\n"),
                                b"<?xml version=\"1.0\"?><Error><Code>InvalidRange</Code><Message>bad range</Message></Error>".to_vec(),
                                None,
                            );
                        }
                        let clamped = end.min(total - 1);
                        extra.push_str(&format!("content-range: bytes {start}-{clamped}/{total}\r\n"));
                        (206, extra, obj.data[start..=clamped].to_vec(), None)
                    } else {
                        (200, extra, obj.data.clone(), None)
                    }
                }
                None => (
                    404,
                    String::new(),
                    b"<?xml version=\"1.0\"?><Error><Code>NoSuchKey</Code><Message>missing</Message></Error>".to_vec(),
                    None,
                ),
            },
            "POST" if query.contains_key("uploads") => {
                let id = format!("s3up{}", state.uploads.len());
                state.uploads.insert(
                    id.clone(),
                    PendingMp {
                        content_type: headers.get("content-type").cloned(),
                        parts: BTreeMap::new(),
                    },
                );
                (
                    200,
                    String::new(),
                    format!("<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>")
                        .into_bytes(),
                    None,
                )
            }
            "POST" => {
                let Some(upload) = state.uploads.remove(&query["uploadId"]) else {
                    return (
                        404,
                        String::new(),
                        b"<?xml version=\"1.0\"?><Error><Code>NoSuchUpload</Code><Message>missing</Message></Error>"
                            .to_vec(),
                        None,
                    );
                };
                let data: Vec<u8> = upload.parts.into_values().flat_map(|(b, _)| b).collect();
                let etag = format!("\"{}\"", &hex_encode(&Sha256::digest(&data))[..16]);
                state.objects.insert(
                    key,
                    StoredObj {
                        data,
                        content_type: upload.content_type,
                        etag: etag.clone(),
                    },
                );
                let esc = etag.replace('"', "&quot;");
                (
                    200,
                    format!("etag: {etag}\r\n"),
                    format!("<CompleteMultipartUploadResult><ETag>{esc}</ETag></CompleteMultipartUploadResult>")
                        .into_bytes(),
                    None,
                )
            }
            "PUT" if query.contains_key("partNumber") => {
                let num: usize = query["partNumber"].parse().unwrap();
                let Some(upload) = state.uploads.get_mut(&query["uploadId"]) else {
                    return (
                        404,
                        String::new(),
                        b"<?xml version=\"1.0\"?><Error><Code>NoSuchUpload</Code><Message>missing</Message></Error>"
                            .to_vec(),
                        None,
                    );
                };
                let etag = format!("\"p{num}\"");
                upload.parts.insert(num, (body, etag.clone()));
                (200, format!("etag: {etag}\r\n"), Vec::new(), None)
            }
            "PUT" => {
                let etag = format!("\"{}\"", &hex_encode(&Sha256::digest(&body))[..16]);
                state.objects.insert(
                    key,
                    StoredObj {
                        data: body,
                        content_type: headers.get("content-type").cloned(),
                        etag: etag.clone(),
                    },
                );
                (200, format!("etag: {etag}\r\n"), Vec::new(), None)
            }
            "DELETE" if query.contains_key("uploadId") => {
                state.uploads.remove(&query["uploadId"]);
                (204, String::new(), Vec::new(), None)
            }
            "DELETE" => {
                state.objects.remove(&key);
                (204, String::new(), Vec::new(), None)
            }
            _ => (400, String::new(), b"<Error><Code>Bad</Code></Error>".to_vec(), None),
        }
    }

    #[test]
    fn s3_profile_supports_all_ten_operations_and_hides_credentials() {
        let (endpoint, state) = spawn_fake_s3();
        let access_key = "AKIA_OBJSTORE_TEST_KEY";
        let secret_key = "SECRET_OBJSTORE_TEST_VALUE_NEVER_EXPOSE";
        let conf = format!(
            r#"<moqui-conf>
                <instance purpose="test"/>
                <resource-facade>
                    <object-store name="remote"
                        url="s3://testbucket"
                        region="us-east-1"
                        endpoint="{endpoint}"
                        prefix="tenant/a"
                        access-key="{access_key}"
                        secret-key="{secret_key}"
                        allow-private-network="true"
                        max-read-bytes="64"
                        max-part-bytes="128"/>
                </resource-facade>
            </moqui-conf>"#
        );
        let ctx = setup_context(&conf);
        let _entered = ctx.enter();
        // Credentials stay secret in conf_value so scripts receive null
        assert!(
            ctx.factory()
                .conf_value("resource-facade/object-store[remote]@secret-key")
                .expect("secret-key conf value")
                .secret
        );
        assert!(
            ctx.factory()
                .conf_value("resource-facade/object-store[remote]@access-key")
                .expect("access-key conf value")
                .secret
        );

        crate::user::internal_login_user("objuser").unwrap();
        exercise_ten_operations("remote", &[access_key, secret_key]);

        // Verify store prefix was applied server-side in the bucket
        let stored_keys: Vec<String> = state.lock().unwrap().objects.keys().cloned().collect();
        assert_eq!(stored_keys, vec!["tenant/a/mp/assembled.bin"]);
    }
}
