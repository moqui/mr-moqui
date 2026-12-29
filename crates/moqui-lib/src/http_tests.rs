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

use super::*;
use crate::net::{url_parts, UrlParts};

#[test]
fn sim_true_and_allow_false_denies_and_does_not_produce_a_send() {
    assert!(!sim_allows_http(true, false));
    let client = RestClient::new();
    let error = client
        .post("http://example.test/denied")
        .json(&serde_json::json!({"name": "nope"}))
        .prepare(true)
        .expect_err("sim denies");
    assert!(error.message().contains("denied because sim mode is active"), "{error}");
    assert!(error.message().contains("http://example.test/denied"));
    assert!(client.transport.get().is_none());
}

#[test]
fn redaction_drops_user_password_and_query() {
    assert_eq!(
        redacted("https://user:secret@example.test:8443/a/b?token=1#x"),
        "https://example.test:8443/a/b"
    );
    assert_eq!(redacted("not a url"), "(invalid URL)");
}

#[test]
fn only_http_and_https_are_sent_and_methods_parse() {
    let client = RestClient::new();
    let err = client.get("file:///etc/passwd").prepare(false).expect_err("scheme");
    assert!(err.message().contains("http or https"), "{err}");
    assert_eq!(Method::parse("put"), Some(Method::Put));
    assert_eq!(Method::parse("TRACE"), None);
    let delete = client.delete("http://example.test/x").prepare(false).unwrap();
    assert_eq!(delete.method(), Method::Delete);
}

/// An https-only client sends no http URL, whichever way it is asked.
#[test]
fn an_https_only_client_refuses_http_in_every_way_to_send() {
    let url = "http://127.0.0.1:9/";
    let client = RestClient::new().https_only(true);
    let abort = Abort::flag(std::sync::Arc::default());
    let upload = OpenRequest {
        body: None,
        ..open_request(url)
    };
    let refusals = [
        client.get(url).send(false).err(),
        client.open(open_request(url)).err(),
        client.open_abortable(open_request(url), &abort).err(),
        client.upload(upload, Box::new(std::io::empty()), Some(0)).err(),
    ];
    for refused in refusals {
        let refused = refused.expect("refused");
        assert!(refused.message().contains("over https only"), "{refused}");
    }
}

#[test]
fn internal_addresses_are_recognized() {
    for text in [
        "127.0.0.1",
        "10.1.2.3",
        "192.168.0.9",
        "169.254.169.254",
        "0.0.0.0",
        "::1",
        "fd00::1",
        "fe80::1",
        "0.1.2.3",
        "100.64.0.1",
        "100.127.255.254",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
        "::10.0.0.1",
        "64:ff9b::7f00:1",
        "64:ff9b::a9fe:a9fe",
        "64:ff9b:1::808:808",
        "224.0.0.1",
        "239.255.255.250",
        "240.0.0.1",
        "255.255.255.255",
        "ff02::1",
        "::ffff:224.0.0.251",
    ] {
        assert!(internal_address(text.parse().unwrap()), "{text}");
    }
    for text in [
        "93.184.216.34",
        "100.128.0.1",
        "100.63.255.255",
        "::ffff:93.184.216.34",
        "64:ff9b::808:808",
        "2606:4700::1111",
    ] {
        assert!(!internal_address(text.parse().unwrap()), "{text}");
    }
    let client = RestClient::new().deny_internal_addresses(true);
    for url in [
        "http://127.0.0.1:9/x",
        "http://0x7f.1:9/x",
        "http://[::ffff:7f00:1]:9/x",
        "http://[64:ff9b::a9fe:a9fe]/latest",
    ] {
        let request = client.get(url).prepare(false).unwrap();
        let err = client
            .execute(request)
            .expect_err("an internal literal is denied before a socket");
        assert!(err.message().contains("internal address"), "{url}: {err}");
    }
}

thread_local! {
    /// The deployer's list as this thread's test has it.
    static LISTED: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

/// What a row or a setting that allows the private network allows is an internal address: a link-local or metadata one
/// stays refused, and so does a host off the deployer's list, on a client and for a connection of its own.
#[test]
fn the_private_network_is_allowed_only_to_a_listed_host() {
    crate::net::install_outbound_hosts(|| LISTED.with(std::cell::Cell::get).to_string());
    let failure = |client: RestClient, url: &str| {
        let request = client.get(url).prepare(false).unwrap();
        client.execute(request).unwrap_err().message().to_string()
    };
    let url = "http://127.0.0.1:1/x";
    let metadata = "http://169.254.169.254/latest";
    let unlisted = "is not one of the hosts";
    assert!(failure(RestClient::new().private_network(false), url).contains("internal address"));
    assert!(failure(RestClient::new().private_network(true), metadata).contains("link-local address"));
    assert!(crate::net::listed_addresses("127.0.0.1", 1).is_ok());
    for (list, refused) in [("", false), ("127.0.0.1", false), ("api.example.com", true)] {
        LISTED.with(|listed| listed.set(list));
        let asked = failure(RestClient::new().private_network(true), url);
        assert_eq!(asked.contains(unlisted), refused, "{list}: {asked}");
        assert_eq!(crate::net::listed_addresses("127.0.0.1", 1).is_err(), refused, "{list}");
        // the conf's own addresses are not asked about
        let own = failure(RestClient::new().deny_link_local_addresses(true), url);
        assert!(!own.contains(unlisted), "{list}: {own}");
    }
    LISTED.with(|listed| listed.set(""));
}

#[test]
fn an_internal_literal_is_found_in_a_url_and_a_name_is_left_to_the_resolver() {
    for url in [
        "http://127.0.0.1/x",
        "http://0x7f.1/x",
        "https://[::1]:8443/",
        "http://169.254.169.254/latest",
        "http://224.0.0.1/",
        "http://[ff02::1]/",
    ] {
        assert!(internal_literal(&reqwest::Url::parse(url).unwrap()), "{url}");
    }
    for url in [
        "http://93.184.216.34/",
        "https://example.com/",
        "http://localhost/",
        "https://[2606:4700::1111]/",
    ] {
        assert!(!internal_literal(&reqwest::Url::parse(url).unwrap()), "{url}");
    }
}

/// A server on a loopback port answering each connection with the next of `responses`, the whole response as
/// written. Its port.
fn serve(responses: Vec<String>) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for (stream, response) in listener.incoming().zip(responses) {
            let Ok(mut stream) = stream else { return };
            let mut buffer = [0_u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut buffer);
            let _ = std::io::Write::write_all(&mut stream, response.replace("{port}", &port.to_string()).as_bytes());
        }
    });
    port
}

#[test]
fn a_large_body_is_an_error_or_its_start_when_truncated() {
    let body = "x".repeat(2000);
    let ok = |body: &str| {
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
    };
    let port = serve(vec![ok(&body), ok(&body)]);
    let url = format!("http://127.0.0.1:{port}/page");
    let strict = RestClient::new().max_response_bytes(1000);
    let err = strict.get(&url).send(false).expect_err("over the limit");
    assert!(err.message().contains("larger than the limit"), "{err}");
    let truncating = RestClient::new().max_response_bytes(1000).truncate_body(true);
    let response = truncating.get(&url).send(false).expect("its start");
    assert_eq!(response.status(), 200);
    assert_eq!(response.bytes().len(), 1000);
}

#[test]
fn a_call_can_bound_its_own_response_below_the_clients() {
    let body = "x".repeat(2000);
    let ok = |body: &str| {
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
    };
    let port = serve(vec![ok(&body), ok(&body), ok(&body)]);
    let url = format!("http://127.0.0.1:{port}/file");
    let client = RestClient::new().max_response_bytes(10_000);
    let err = client
        .get(&url)
        .max_response_bytes(1000)
        .send(false)
        .expect_err("over this call's bound");
    assert!(err.message().contains("larger than the limit"), "{err}");
    assert_eq!(
        client.get(&url).send(false).expect("the client's bound").bytes().len(),
        2000
    );
    // a call cannot raise the client's bound
    let err = RestClient::new()
        .max_response_bytes(1000)
        .get(&url)
        .max_response_bytes(5000)
        .send(false)
        .expect_err("over the client's bound");
    assert!(err.message().contains("larger than the limit"), "{err}");
}

#[test]
fn a_redirect_to_another_host_is_followed_only_when_asked() {
    // 127.0.0.1 and localhost are two hosts to the redirect policy
    let moved = "HTTP/1.1 302 Found\r\nlocation: http://localhost:{port}/next\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
    let ok = "HTTP/1.1 200 OK\r\ncontent-length: 4\r\nconnection: close\r\n\r\nhere";
    let port = serve(vec![moved.to_string(), moved.to_string(), ok.to_string()]);
    let url = format!("http://127.0.0.1:{port}/first");
    let same_host = RestClient::new().get(&url).send(false).expect("the 3xx comes back");
    assert_eq!(same_host.status(), 302);
    let any_host = RestClient::new()
        .redirects(3, true)
        .get(&url)
        .send(false)
        .expect("followed");
    assert_eq!(any_host.status(), 200);
    assert_eq!(any_host.body(), "here");
}

/// ASVS v5.0.0-1.5.3: the host a check reads in a URL is the host the call goes to, for the ways of writing one that
/// parsers read differently: a backslash for a slash, a host before an `@`, an address as one number or in hexadecimal,
/// a full-width letter. Each call here reaches this test's own server, where [`url_parts`] says it goes.
#[test]
fn the_host_read_from_a_url_is_the_host_the_call_goes_to() {
    let ok = "HTTP/1.1 200 OK\r\ncontent-length: 4\r\nconnection: close\r\n\r\nhere";
    let urls = [
        "http://127.0.0.1:{port}\\@other.example/x",
        "http://other.example@127.0.0.1:{port}/x",
        "http:\\\\127.0.0.1:{port}/x",
        "HTTP://2130706433:{port}/x",
        "http://0x7f.1:{port}/x?@other.example",
        "http://\u{ff11}27.0.0.1:{port}/x#@other.example",
    ];
    let port = serve(urls.map(|_| ok.to_string()).to_vec());
    for url in urls {
        let url = url.replace("{port}", &port.to_string());
        let parts = url_parts(&url).unwrap();
        assert_eq!(
            (parts.scheme.as_str(), parts.host.as_deref(), parts.port),
            ("http", Some("127.0.0.1"), Some(port)),
            "{url}"
        );
        assert_eq!(host_and_port(&url), Some(("127.0.0.1".to_string(), port)), "{url}");
        let answer = RestClient::new().get(&url).send(false).expect(&url);
        assert_eq!(answer.body(), "here", "{url}");
    }

    let parts = url_parts("HTTPS://ann:p%40ss@[2001:DB8::1]/a/./b/../c?q=1&r#top").unwrap();
    assert_eq!(
        parts,
        UrlParts {
            scheme: "https".to_string(),
            host: Some("2001:db8::1".to_string()),
            port: Some(443),
            path: "/a/c".to_string(),
            query: Some("q=1&r".to_string()),
            user_info: Some("ann:p%40ss".to_string()),
        }
    );
    assert_eq!(url_parts("mailto:ann@example.com").unwrap().host, None);
    for text in ["", "/a/b", "example.com/x", "//example.com/x", "http://", "http://a b/"] {
        assert_eq!(url_parts(text), None, "{text}");
    }
}

/// The whole chain of `err`, for an error that comes from inside reqwest.
fn chain(err: &Error) -> String {
    let mut text = err.to_string();
    let mut source = std::error::Error::source(err);
    while let Some(next) = source {
        text.push_str(": ");
        text.push_str(&next.to_string());
        source = next.source();
    }
    text
}

#[test]
fn a_name_that_resolves_internal_is_refused_by_the_resolver() {
    // `localhost` is a name, so only the resolver sees that it is loopback; nothing listens on port 9.
    let client = RestClient::new().deny_internal_addresses(true);
    let err = client.get("http://localhost:9/x").send(false).expect_err("denied");
    assert!(
        chain(&err).contains("localhost is an internal address"),
        "{}",
        chain(&err)
    );
    assert!(crate::net::public_addresses("localhost", 0).is_err());
    // Off, the same name is resolved and connected to, and only the connect fails.
    let open = RestClient::new()
        .get("http://localhost:9/x")
        .send(false)
        .expect_err("nothing listens");
    assert!(!chain(&open).contains("internal address"), "{}", chain(&open));
}

#[test]
fn an_inside_guard_connects_only_inside_the_network() {
    let client = RestClient::new().only_inside_addresses();
    for url in [
        "http://93.184.216.34/",
        "http://[2606:4700::1]/",
        "http://[64:ff9b:1::1]/",
        "http://169.254.169.254/latest",
    ] {
        let err = client.get(url).send(false).expect_err("not inside");
        assert!(chain(&err).contains("no address inside"), "{url}: {}", chain(&err));
    }
    // a name goes through the resolver, which finds loopback: the connect is tried, and nothing listens
    let open = client
        .get("http://localhost:9/x")
        .send(false)
        .expect_err("nothing listens");
    assert!(!chain(&open).contains("no address inside"), "{}", chain(&open));
}

#[test]
fn a_link_local_guard_refuses_the_metadata_address_and_lets_loopback_through() {
    let client = RestClient::new().deny_link_local_addresses(true);
    for url in [
        "http://169.254.169.254/latest",
        "http://[fe80::1]/",
        "http://[fd00:ec2::254]/",
        "http://[::ffff:a9fe:a9fe]/",
    ] {
        let err = client.get(url).send(false).expect_err("link-local");
        assert!(chain(&err).contains("link-local address"), "{url}: {}", chain(&err));
    }
    // loopback is allowed: the connect is tried, and fails only because nothing listens on port 9
    let open = client
        .get("http://localhost:9/x")
        .send(false)
        .expect_err("nothing listens");
    assert!(!chain(&open).contains("address and is"), "{}", chain(&open));
}

#[test]
fn sim_true_and_allow_true_prepares_a_request() {
    assert!(sim_allows_http(true, true));
    let client = RestClient::new();
    let request = client
        .get("http://example.test/allowed")
        .allow_in_sim(true)
        .prepare(true)
        .expect("allow in sim");
    assert_eq!(request.method(), Method::Get);
    assert_eq!(request.url(), "http://example.test/allowed");
    assert!(client.transport.get().is_none());
}

#[test]
fn sim_false_allows() {
    assert!(sim_allows_http(false, false));
    let client = RestClient::new();
    let request = client.get("http://example.test/live").prepare(false).expect("not sim");
    assert_eq!(request.method(), Method::Get);
    assert_eq!(request.url(), "http://example.test/live");
    assert!(request.body().is_none());
    assert!(client.transport.get().is_none());
}

#[test]
fn get_and_post_json_show_method_url_and_body() {
    let client = RestClient::new();
    let get = client
        .get("http://example.test/items")
        .header("accept", "application/json")
        .prepare(false)
        .expect("get");
    assert_eq!(get.method(), Method::Get);
    assert_eq!(get.url(), "http://example.test/items");
    assert_eq!(get.body(), None);
    assert_eq!(get.headers(), [("accept".to_string(), "application/json".to_string())]);

    let post = client
        .post("http://example.test/items")
        .header("x-request-id", "one")
        .json(&serde_json::json!({"name": "widget"}))
        .prepare(false)
        .expect("post");
    assert_eq!(post.method(), Method::Post);
    assert_eq!(post.url(), "http://example.test/items");
    assert_eq!(post.body(), Some(r#"{"name":"widget"}"#));
    assert_eq!(
        post.headers(),
        [
            ("x-request-id".to_string(), "one".to_string()),
            ("content-type".to_string(), "application/json".to_string()),
        ]
    );
    assert!(client.transport.get().is_none());
}

/// A header a script names by property goes only to a URL under its base (`url_under_base`): the same scheme, host and
/// port, and a path at or below the base's; never a host that only starts with the base's, a user part that names
/// another host, or a path that only shares a prefix.
#[test]
fn a_url_is_under_a_base_only_on_its_origin_and_below_its_path() {
    let base = "https://pass.example.com";
    for url in [
        "https://pass.example.com/rest/s1/pass/v1/sites/a/x",
        "https://PASS.example.com:443/rest",
        "https://pass.example.com",
    ] {
        assert!(url_under_base(url, base), "{url}");
    }
    for url in [
        "https://pass.example.com.evil/rest",
        "https://pass.example.com@evil.example/rest",
        "https://user@pass.example.com/rest",
        "https://evil.example/https://pass.example.com/",
        "http://pass.example.com/rest",
        "https://pass.example.com:8443/rest",
        "https://other.example.com/rest",
        "not a url",
    ] {
        assert!(!url_under_base(url, base), "{url}");
    }
    let pathed = "https://pass.example.com/api/";
    assert!(url_under_base("https://pass.example.com/api/v1", pathed));
    assert!(url_under_base("https://pass.example.com/api", pathed));
    assert!(!url_under_base("https://pass.example.com/apiv2/x", pathed));
    assert!(!url_under_base("https://pass.example.com/api/../admin", pathed));
    assert!(!url_under_base("https://pass.example.com/api/%2e%2e/admin", pathed));
    assert!(!url_under_base("https://pass.example.com/other", pathed));
    assert!(!url_under_base("https://pass.example.com/x", "edge:"));
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-16.5.2 (docs/security/proofs/V16-Security-Logging-and-Error-Handling.md),
/// in-process: the framework's outbound HTTP client (`RestClient`, under the remote service calls, `http(s)://`
/// locations, webhooks and the OTLP export) does not wait on a service that stops answering. A call to a server that
/// takes the connection and never answers fails with an error once its timeout passes, and so does one to a server
/// that sends its headers and then stalls in the body; a server that answers is read as before. A call whose caller
/// sets no bound has 30 seconds for the whole exchange and 10 to connect. What a caller does with the error (a service's
/// error in the message facade, a retry, a dropped batch) is the caller's; the OTLP export's bounded queue, which drops
/// rather than holds up the node, is `a_stalled_collector_never_blocks_local_export` (moqui-core `telemetry/otlp.rs`).
#[test]
fn a_call_to_a_service_that_stops_answering_fails_at_its_timeout() {
    let client = RestClient::new();
    assert_eq!(client.timeout, Duration::from_secs(30));
    assert_eq!(client.connect_timeout, Duration::from_secs(10));
    let prepared = client.get("https://example.com/").prepare(false).unwrap();
    assert_eq!(
        prepared.timeout(),
        Duration::from_secs(30),
        "a call's bound when its caller sets none"
    );

    // takes each connection and never answers
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_url = format!("http://{}/never", silent.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in silent.incoming() {
            held.push(stream);
        }
    });
    // answers its headers, then one byte of a ten-byte body, and stalls
    let stalling = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let stalling_url = format!("http://{}/half", stalling.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in stalling.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buffer = [0_u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut buffer);
            let _ = std::io::Write::write_all(&mut stream, b"HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\nx");
            held.push(stream);
        }
    });
    let bounded = RestClient::new().timeout(Duration::from_millis(400));
    for url in [&silent_url, &stalling_url] {
        let started = std::time::Instant::now();
        let err = bounded.get(url).send(false).expect_err("no whole answer");
        let waited = started.elapsed();
        assert!(err.message().contains("failed"), "{url}: {err}");
        assert!(
            waited >= Duration::from_millis(300) && waited < Duration::from_secs(5),
            "{url}: waited {waited:?}"
        );
    }
    // a call's own bound
    let started = std::time::Instant::now();
    assert!(RestClient::new()
        .get(&silent_url)
        .timeout(Duration::from_millis(300))
        .send(false)
        .is_err());
    assert!(started.elapsed() < Duration::from_secs(5));

    let answering = serve(vec![
        "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok".to_string(),
    ]);
    let response = bounded
        .get(format!("http://127.0.0.1:{answering}/"))
        .send(false)
        .expect("a server that answers");
    assert_eq!((response.status(), response.body()), (200, "ok"));
}

/// A server that takes one request and then answers with `answer` (nothing, or headers and part of a body) and holds the
/// connection: its URL and a receiver that gets a message once the client closes the connection.
fn holding(answer: &'static [u8]) -> (String, std::sync::mpsc::Receiver<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/slow", listener.local_addr().unwrap());
    let (closed, closes) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else { return };
        let mut buffer = [0_u8; 4096];
        let _ = std::io::Read::read(&mut stream, &mut buffer);
        let _ = std::io::Write::write_all(&mut stream, answer);
        // a read returns once the client closes its end
        while std::io::Read::read(&mut stream, &mut buffer).is_ok_and(|count| count > 0) {}
        let _ = closed.send(());
    });
    (url, closes)
}

fn open_request(url: &str) -> OpenRequest {
    OpenRequest {
        method: Method::Post,
        url: url.to_string(),
        headers: vec![("Content-Type".to_string(), "application/json".to_string())],
        body: Some(bytes::Bytes::from_static(b"{}")),
        timeout: Some(Duration::from_secs(30)),
    }
}

/// An abortable open stops waiting once its abort is set, before the response headers or in the body, and closes the
/// connection, so a server that works on a request until it closes (a model server with one slot) stops; one that is not
/// aborted reads as `open` does.
#[test]
fn an_abortable_open_closes_its_connection_once_aborted() {
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let abort = Abort::flag(std::sync::Arc::clone(&flag));
    let set_later = |flag: std::sync::Arc<std::sync::atomic::AtomicBool>| {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        });
    };

    // before the headers
    let (url, closes) = holding(b"");
    set_later(std::sync::Arc::clone(&flag));
    let started = std::time::Instant::now();
    let err = RestClient::new()
        .open_abortable(open_request(&url), &abort)
        .expect_err("aborted");
    assert!(err.message().contains("was aborted"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    closes
        .recv_timeout(Duration::from_secs(2))
        .expect("the server saw the connection close");

    // in the body
    flag.store(false, std::sync::atomic::Ordering::SeqCst);
    let (url, closes) = holding(b"HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\nx");
    let mut opened = RestClient::new().open_abortable(open_request(&url), &abort).unwrap();
    assert_eq!((opened.status, opened.length), (200, Some(10)));
    let mut buffer = [0_u8; 16];
    assert_eq!(std::io::Read::read(&mut opened.reader, &mut buffer).unwrap(), 1);
    set_later(std::sync::Arc::clone(&flag));
    let started = std::time::Instant::now();
    let err = std::io::Read::read(&mut opened.reader, &mut buffer).expect_err("aborted");
    assert!(err.to_string().contains("aborted"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    closes
        .recv_timeout(Duration::from_secs(2))
        .expect("the server saw the connection close");

    // not aborted
    flag.store(false, std::sync::atomic::Ordering::SeqCst);
    let port = serve(vec![
        "HTTP/1.1 201 Created\r\ncontent-length: 5\r\nconnection: close\r\nx-one: 1\r\n\r\nhello".to_string(),
    ]);
    let opened = RestClient::new()
        .open_abortable(open_request(&format!("http://127.0.0.1:{port}/")), &abort)
        .unwrap();
    assert_eq!(opened.status, 201);
    assert!(opened
        .headers
        .iter()
        .any(|(name, value)| name == "x-one" && value == "1"));
    let mut body = String::new();
    std::io::Read::read_to_string(&mut { opened.reader }, &mut body).unwrap();
    assert_eq!(body, "hello");
    // an abort already set sends nothing
    flag.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(RestClient::new()
        .open_abortable(open_request("http://127.0.0.1:9/"), &abort)
        .is_err_and(|err| err.message().contains("was aborted")));
}

/// A server on loopback that answers one request with `hello` and gives what it was sent, head and body.
fn recording() -> (String, std::sync::mpsc::Receiver<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let (send, sent) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let mut got = Vec::new();
        let mut buffer = [0_u8; 4096];
        while let Ok(read) = std::io::Read::read(&mut stream, &mut buffer) {
            if read == 0 {
                break;
            }
            got.extend_from_slice(&buffer[..read]);
        }
        let _ = std::io::Write::write_all(
            &mut stream,
            b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello",
        );
        let _ = send.send(String::from_utf8_lossy(&got).into_owned());
    });
    (url, sent)
}

/// OWASP ASVS 4.2.2: the length a request says is its body's, whatever length or framing a caller's headers give; its other
/// headers are sent.
#[test]
fn a_callers_framing_headers_are_not_sent() {
    let framing = |url: &str| OpenRequest {
        headers: vec![
            ("Content-Length".to_string(), "1".to_string()),
            ("transfer-encoding".to_string(), "chunked".to_string()),
            ("X-Kept".to_string(), "yes".to_string()),
        ],
        body: Some(bytes::Bytes::from_static(b"12345")),
        ..open_request(url)
    };
    type Send = fn(&RestClient, OpenRequest);
    let ways: [(&str, Send); 3] = [
        ("open", |client, request| drop(client.open(request).unwrap())),
        ("open_abortable", |client, request| {
            let abort = Abort::new(|| false);
            drop(client.open_abortable(request, &abort).unwrap());
        }),
        ("call", |client, request| {
            let mut call = client.post(request.url).text("text/plain", "12345");
            for (name, value) in request.headers {
                call = call.header(name, value);
            }
            assert_eq!(call.send(false).unwrap().status(), 200);
        }),
    ];
    for (way, send) in ways {
        let (url, sent) = recording();
        send(&RestClient::new(), framing(&url));
        let sent = sent.recv_timeout(Duration::from_secs(5)).unwrap().to_ascii_lowercase();
        assert_eq!(sent.matches("content-length:").count(), 1, "{way}: {sent}");
        assert!(sent.contains("content-length: 5\r\n"), "{way}: {sent}");
        assert!(!sent.contains("transfer-encoding"), "{way}: {sent}");
        assert!(
            sent.contains("x-kept: yes\r\n") && sent.ends_with("12345"),
            "{way}: {sent}"
        );
    }
}

/// OWASP ASVS 4.2.5: a URL or headers over the limits fail with no connection made, and at the limit they are sent.
#[test]
fn a_url_or_headers_over_the_limits_are_not_sent() {
    let mut client = RestClient::new();
    client.limits = || Limits {
        max_uri_length: 60,
        max_header_bytes: 40,
        max_connections: 0,
    };
    let request = |url: String, value: usize| OpenRequest {
        headers: vec![("x".to_string(), "v".repeat(value))],
        ..open_request(&url)
    };
    let padded = |url: &str, length: usize| format!("{url}{}", "a".repeat(length - url.len()));
    // nothing listens there: a request that were sent would say it was refused
    let refused = |url: String, value: usize| {
        let err = client.open(request(url, value)).expect_err("too long");
        err.message().to_string()
    };
    let text = refused(padded("http://127.0.0.1:9/?key=", 61), 39);
    assert!(
        text.contains("61 characters") && text.contains("outbound-max-uri-length"),
        "{text}"
    );
    assert!(!text.contains("key="), "no query in the message: {text}");
    let text = refused("http://127.0.0.1:9/".to_string(), 40);
    assert!(
        text.contains("41 bytes") && text.contains("outbound-max-header-bytes"),
        "{text}"
    );
    let (url, sent) = recording();
    assert_eq!(client.open(request(padded(&url, 60), 39)).unwrap().status, 200);
    assert!(sent.recv_timeout(Duration::from_secs(5)).is_ok());
    // with no limits, as in a program that installs none
    let (url, _sent) = recording();
    assert_eq!(
        RestClient::new().open(request(padded(&url, 9000), 200)).unwrap().status,
        200
    );
}

/// OWASP ASVS 4.2.5, 13.2.6: a client that is not a `RestClient` (single sign-on's, a printer's, the spam filter's) sends
/// under the same limits: nothing over them, one more than may be open waits and fails, and no framing header of its own.
#[test]
fn a_client_of_its_own_sends_under_the_same_limits() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let slots: &'static Slots = Box::leak(Box::new(Slots::new()));
    let limits = Limits {
        max_uri_length: 60,
        max_header_bytes: 60,
        max_connections: 1,
    };
    let send = |request| runtime.block_on(super::send_under(request, limits, slots, Duration::from_millis(1)));
    // nothing listens there: a request that were sent would say it was refused
    let nowhere = "http://127.0.0.1:9/";
    // a limit of ours says it is one, for a caller that tries again then
    let limit = |sent: Result<super::LimitedResponse, super::SendFailure>| match sent {
        Err(super::SendFailure::Limit(why)) => why,
        other => panic!("not a limit's refusal: {other:?}"),
    };
    let long = limit(send(client.get(format!("{nowhere}?code={}", "a".repeat(60)))));
    assert!(
        long.contains("outbound-max-uri-length") && !long.contains("code="),
        "{long}"
    );
    let token = limit(send(client.get(nowhere).header("Authorization", "t".repeat(60))));
    assert!(token.contains("outbound-max-header-bytes"), "{token}");
    assert!(matches!(
        send(client.get(nowhere)),
        Err(super::SendFailure::Failed(why)) if !why.contains("outbound-max")
    ));
    let (url, sent) = recording();
    let request = client.post(&url).header("Content-Length", "1").body("whole");
    let first = send(request).expect("within the limits");
    let text = sent.recv_timeout(Duration::from_secs(5)).unwrap().to_ascii_lowercase();
    assert!(
        text.contains("content-length: 5") && !text.contains("content-length: 1\r"),
        "{text}"
    );
    let second = limit(send(client.get(&url)));
    assert!(second.contains("outbound-max-connections"), "{second}");
    drop(first);
    assert!(slots.try_take(1).is_some(), "the place is given back");
}

/// OWASP ASVS 4.2.5, 13.2.6: no HTTP client of the server is outside the limits. A file that builds a `reqwest` client is
/// named here with why; a new one uses `RestClient`, or `send_limited` for a library that needs the async client.
#[test]
fn every_http_client_is_the_rest_client_or_one_named_here() {
    const NAMED: &[(&str, &str)] = &[
        ("moqui-lib/src/http.rs", "the RestClient itself"),
        (
            "moqui-lib/src/dev_ca.rs",
            "the commands that call a server (moqui term, tui, vault)",
        ),
        ("moqui-host/src/sso.rs", "send_limited"),
        ("moqui-host/src/ipp.rs", "send_limited"),
        ("moqui-host/src/smtp.rs", "send_limited"),
        ("moqui-host/src/vault_cmd/remote.rs", "a command"),
        ("moqui-client/", "the apps"),
        ("moqui-desktop/", "the apps"),
        ("moqui-mobile/", "the apps"),
        ("moqui-ml-helper/", "a program of its own, which fetches its models"),
    ];
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut folders: Vec<_> = std::fs::read_dir(crates)
        .unwrap()
        .flatten()
        .map(|entry| entry.path().join("src"))
        .collect();
    let builds = |text: &str| {
        let text = text.replace("reqwest::blocking::", "reqwest::");
        [
            "Client::new(",
            "Client::builder(",
            "Client::default(",
            "ClientBuilder::",
            // a client of its own for one request
            "get(",
        ]
        .iter()
        .any(|made| text.contains(&format!("reqwest::{made}")))
            || text.split("use reqwest::").skip(1).any(|used| {
                let names = used.split(';').next().unwrap_or_default();
                names.contains("Client")
                    || names
                        .split(|c: char| !c.is_alphanumeric() && c != '_')
                        .any(|name| name == "get")
            })
    };
    for client in [
        "reqwest::Client::new()",
        "reqwest::blocking::Client::builder()",
        "reqwest::get(url).await",
        "reqwest::blocking::get(url)",
        "use reqwest::{header, Client};",
        "use reqwest::blocking::get;",
    ] {
        assert!(builds(client), "{client}");
    }
    assert!(!builds(
        "use reqwest::header; reqwest::Url::parse(url); client.get(url)"
    ));
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = path.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                folders.push(path);
            } else if name.ends_with(".rs")
                && !name.ends_with("tests.rs")
                && !name.contains("/tests/")
                && builds(&std::fs::read_to_string(&path).unwrap())
            {
                found.push(name);
            }
        }
    }
    for (name, _) in NAMED
        .iter()
        .filter(|(name, _)| name.starts_with("moqui-lib/") || name.starts_with("moqui-host/"))
    {
        assert!(
            found.iter().any(|file| file == name),
            "{name} builds no client: take it off the list"
        );
    }
    found.retain(|file| !NAMED.iter().any(|(name, _)| file.starts_with(name)));
    assert!(
        found.is_empty(),
        "a client with no limits (use RestClient, or send_limited): {found:?}"
    );
    for file in ["sso.rs", "ipp.rs", "smtp.rs"] {
        let text = std::fs::read_to_string(crates.join("moqui-host/src").join(file)).unwrap();
        assert!(
            text.contains("http::send_limited(") && !text.contains(".send()"),
            "{file}"
        );
    }
}

/// OWASP ASVS 13.2.6: with as many requests open as may be, one more waits and then fails; a request counts until its body
/// is dropped, and one that failed counts no more.
#[test]
fn a_request_past_the_most_open_at_once_waits_for_one_to_end() {
    let mut client = RestClient::new().connect_timeout(Duration::from_millis(300));
    client.limits = || Limits {
        max_connections: 1,
        ..Limits::default()
    };
    client.slots = Box::leak(Box::new(Slots::new()));
    let answer = "HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello";
    let port = serve(vec![answer.to_string(), answer.to_string(), answer.to_string()]);
    let url = format!("http://127.0.0.1:{port}/");
    assert!(client.get("http://127.0.0.1:9/").send(false).is_err());
    let first = client.open(open_request(&url)).unwrap();
    let err = client.get(&url).send(false).expect_err("one is open");
    assert!(chain(&err).contains("outbound-max-connections"), "{}", chain(&err));
    // it ends while the next waits
    let ends = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        drop(first);
    });
    assert_eq!(client.get(&url).send(false).unwrap().status(), 200);
    ends.join().unwrap();
    assert_eq!(client.get(&url).send(false).unwrap().status(), 200);
}
