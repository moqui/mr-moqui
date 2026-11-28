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

// The fixtures are process-wide, and other tests of this binary send HTTP, so these tests use their own HttpFixtures
// value and never turn the process's on; the Mantle spec GatewayContracts runs them through `outbound` in `moqui test`.

use super::*;
use crate::context::ExecutionContextFactory;
use crate::outbound::Method;

fn request(method: Method, url: &str, body: Option<&str>) -> Request {
    Request {
        method,
        url: url.to_string(),
        headers: vec![
            ("Authorization".to_string(), "Bearer secret".to_string()),
            ("X-Api-Key".to_string(), "key".to_string()),
            ("Idempotency-Key".to_string(), "mq1".to_string()),
        ],
        body: body.map(str::to_string),
        timeout: None,
        deny_internal: false,
    }
}

fn fixture(pairs: &[(&str, Value)]) -> Fixture {
    let map = pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.clone()))
        .collect();
    fixture_of(&Value::Map(map)).unwrap()
}

#[test]
fn fixtures_answer_in_order_record_redacted_and_refuse_the_rest() {
    let fixtures = HttpFixtures::default();
    let base = "https://gateway.test/api";
    // a lost answer once, then the answer; a prefix for any other path, only for a body that names it
    fixtures.add(fixture(&[
        ("method", Value::string("post")),
        ("url", Value::string(base)),
        ("error", Value::string("operation timed out")),
        ("times", Value::I64(1)),
    ]));
    fixtures.add(fixture(&[
        ("url", Value::string(base)),
        ("status", Value::I64(201)),
        ("body", Value::string("{\"ok\":true}")),
        ("contentType", Value::string("application/json")),
    ]));
    fixtures.add(fixture(&[
        ("url", Value::string("https://gateway.test/other/*")),
        ("bodyContains", Value::string("refund")),
        ("status", Value::I64(402)),
    ]));
    let lost = fixtures.answer(&request(Method::Post, base, Some("{}"))).unwrap_err();
    assert!(lost.message().contains("operation timed out"));
    let answered = fixtures.answer(&request(Method::Post, base, Some("{}"))).unwrap();
    assert_eq!((answered.status, answered.body.as_str()), (201, "{\"ok\":true}"));
    assert!(answered
        .headers
        .contains(&("Content-Type".to_string(), "application/json".to_string())));
    let prefixed = fixtures.answer(&request(Method::Get, "https://gateway.test/other/x", Some("a refund")));
    assert_eq!(prefixed.unwrap().status, 402);
    // no fixture matches: refused, never sent
    let refused = fixtures
        .answer(&request(Method::Get, "https://gateway.test/other/x", None))
        .unwrap_err();
    assert!(refused.message().contains("no HTTP fixture for GET"));
    let recorded = fixtures.requests();
    assert_eq!(
        recorded.iter().map(|row| row.fixture).collect::<Vec<_>>(),
        [Some(0), Some(1), Some(2), None]
    );
    let header = |name: &str| {
        recorded[0]
            .headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(header("Authorization").as_deref(), Some("[redacted]"));
    assert_eq!(header("X-Api-Key").as_deref(), Some("[redacted]"));
    assert_eq!(header("Idempotency-Key").as_deref(), Some("mq1"));
    let Value::Map(last) = recorded_value(&recorded[3]) else {
        panic!()
    };
    assert_eq!(last.get("fixture"), Some(&Value::I64(-1)));
    fixtures.clear();
    assert!(fixtures.requests().is_empty());
}

#[test]
fn only_a_test_run_enables_them_and_bad_fixtures_are_refused() {
    // no `moqui test` runner in this binary has called allow()
    assert!(!allowed());
    let ctx = ExecutionContextFactory::test_context();
    let tool = HttpFixturesTool;
    assert!(tool.call(&ctx, "enable", &[]).is_err());
    assert_eq!(tool.call(&ctx, "isEnabled", &[]).unwrap(), Value::Bool(false));
    assert!(intercept(&request(Method::Get, "https://gateway.test/", None)).is_none());
    tool.call(&ctx, "reset", &[]).unwrap();
    assert!(tool.call(&ctx, "add", &[Value::Null]).is_err());
    assert!(fixture_of(&Value::Map(IndexMap::default())).is_err());
    let bad_status = [
        ("url".to_string(), Value::string("x")),
        ("status".to_string(), Value::I64(7)),
    ];
    assert!(fixture_of(&Value::Map(bad_status.into_iter().collect())).is_err());
}

#[test]
fn a_closed_test_run_refuses_all_but_loopback_and_opened_prefixes() {
    for url in [
        "http://localhost:8080/rest/x",
        "http://app.localhost/",
        "http://127.0.0.1:1/",
        "http://127.8.9.10/",
        "http://[::1]:9000/a",
        "https://user:pw@localhost/b",
    ] {
        assert!(is_loopback(url), "{url}");
        assert!(refusal_of(url, true, false).is_none(), "{url}");
    }
    for url in [
        "https://api.sandbox.paytrace.com/v3/token",
        "https://localhost.example.com/",
        "http://10.0.0.1/",
        "http://[::2]/",
        "not a url",
    ] {
        assert!(!is_loopback(url), "{url}");
    }
    let refused = refusal_of("https://api.sandbox.paytrace.com/v3/token?client_secret=x", true, false).unwrap();
    assert!(
        refused.message().contains("https://api.sandbox.paytrace.com/v3/token"),
        "{refused}"
    );
    assert!(!refused.message().contains("client_secret"), "{refused}");
    // opened by a spec, or not a closed run (fixtures on, or not a test run)
    assert!(refusal_of("https://api.example.com/x", true, true).is_none());
    assert!(refusal_of("https://api.example.com/x", false, false).is_none());

    let fixtures = HttpFixtures::default();
    fixtures.allow_network(vec!["https://api.example.com/".to_string(), String::new()]);
    assert!(fixtures.network_open("https://api.example.com/v1/x"));
    assert!(!fixtures.network_open("https://api.example.org/"));
    // reset: no fixtures and nothing opened, so a test run is closed again
    fixtures.reset();
    assert!(!fixtures.network_open("https://api.example.com/v1/x"));
    assert!(!fixtures.is_enabled());
    // outside a test run (no allow() in this binary) nothing is refused
    assert!(network_refusal("https://api.example.com/x").is_none());
}

#[test]
fn a_bytes_body_is_answered_as_it_is() {
    let fixtures = HttpFixtures::default();
    let zip = vec![b'P', b'K', 3, 4, 0xff, 0x00, 0x80];
    fixtures.add(fixture(&[
        ("url", Value::string("https://data.test/US.zip")),
        ("body", Value::Bytes(zip.clone())),
        ("contentType", Value::string("application/zip")),
    ]));
    let answer = fixtures
        .answer(&request(Method::Get, "https://data.test/US.zip", None))
        .unwrap();
    assert_eq!(answer.bytes, zip, "not text, not lossy");
    assert_eq!(answer.body, "");
    // a text body still answers as its UTF-8
    fixtures.add(fixture(&[
        ("url", Value::string("https://data.test/a.txt")),
        ("body", Value::string("é")),
    ]));
    let answer = fixtures
        .answer(&request(Method::Get, "https://data.test/a.txt", None))
        .unwrap();
    assert_eq!(answer.bytes, "é".as_bytes());
}

#[test]
fn a_ranged_fixture_answers_the_part_a_range_asks_for() {
    let fixtures = HttpFixtures::default();
    let url = "https://files.test/data.parquet";
    fixtures.add(fixture(&[
        ("url", Value::string(url)),
        ("body", Value::Bytes(b"0123456789".to_vec())),
        ("ranges", Value::Bool(true)),
    ]));
    let ask = |range: Option<&str>| {
        let mut asked = request(Method::Get, url, None);
        if let Some(range) = range {
            asked.headers.push(("Range".to_string(), range.to_string()));
        }
        fixtures.answer(&asked).unwrap()
    };
    let content_range = |response: &Response| {
        response
            .headers
            .iter()
            .find(|(name, _)| name == "Content-Range")
            .map(|(_, value)| value.clone())
    };
    let middle = ask(Some("bytes=2-4"));
    assert_eq!((middle.status, middle.bytes.as_slice()), (206, b"234".as_slice()));
    assert_eq!(content_range(&middle).as_deref(), Some("bytes 2-4/10"));
    let suffix = ask(Some("bytes=-3"));
    assert_eq!((suffix.status, suffix.bytes.as_slice()), (206, b"789".as_slice()));
    let open = ask(Some("bytes=8-"));
    assert_eq!(open.bytes, b"89");
    assert_eq!(ask(Some("bytes=10-12")).status, 416);
    assert_eq!(ask(Some("bytes=0-1,4-5")).status, 200);
    let backwards = ask(Some("bytes=5-3"));
    assert_eq!(
        (backwards.status, backwards.bytes.as_slice()),
        (200, b"0123456789".as_slice())
    );
    assert_eq!(ask(None).bytes, b"0123456789");
}

#[test]
fn a_ranged_fixture_with_an_etag_refuses_a_range_pinned_to_another() {
    let fixtures = HttpFixtures::default();
    let url = "https://files.test/pinned.parquet";
    let mut headers = indexmap::IndexMap::default();
    headers.insert("ETag".to_string(), Value::string("\"v2\""));
    fixtures.add(fixture(&[
        ("url", Value::string(url)),
        ("body", Value::string("0123456789")),
        ("ranges", Value::Bool(true)),
        ("headers", Value::Map(headers)),
    ]));
    let ask = |condition: &str| {
        let mut asked = request(Method::Get, url, None);
        asked.headers.push(("Range".to_string(), "bytes=0-3".to_string()));
        asked.headers.push(("If-Match".to_string(), condition.to_string()));
        fixtures.answer(&asked).unwrap()
    };
    let held = ask("\"v2\"");
    assert_eq!((held.status, held.bytes.as_slice()), (206, b"0123".as_slice()));
    assert_eq!(ask("\"v1\"").status, 412);
}
