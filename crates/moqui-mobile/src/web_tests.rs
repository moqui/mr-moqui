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

use std::time::{Duration, Instant};

use super::{
    allowed_url, answer_body, client, header_allowed, header_on_hop, host_allowed, host_entry, host_list, method,
    read_error, read_error_text, request, send_error, send_error_text, text_type, time_left, Slots, HOSTS_MAX,
};

fn list(hosts: &[&str]) -> Vec<String> {
    host_list(&hosts.iter().map(|host| host.to_string()).collect::<Vec<_>>()).unwrap()
}

#[test]
fn a_host_entry_is_a_dns_name_or_a_wildcard_of_one() {
    assert_eq!(host_entry("API.Example.com").unwrap(), "api.example.com");
    assert_eq!(host_entry("*.example.com").unwrap(), "*.example.com");
    for bad in [
        "",
        "*",
        "*.",
        "com",
        "localhost",
        "app.localhost",
        "10.0.0.1",
        "127.0.0.1",
        "exa mple.com",
        "-a.example.com",
        "a..example.com",
        "*.*.example.com",
        "example.com/path",
        "user@example.com",
    ] {
        assert!(host_entry(bad).is_err(), "{bad} was taken");
    }
}

#[test]
fn the_accounts_list_keeps_its_hosts_and_leaves_out_what_is_not_one() {
    assert!(host_list(&[]).is_err());
    assert!(host_list(&["localhost".to_string(), "10.0.0.1".to_string()]).is_err());
    let mixed = ["API.example.com", "localhost", "*.cdn.example.org"].map(str::to_string);
    assert_eq!(host_list(&mixed).unwrap(), ["api.example.com", "*.cdn.example.org"]);
    let many: Vec<String> = (0..=HOSTS_MAX).map(|n| format!("h{n}.example.com")).collect();
    assert_eq!(host_list(&many).unwrap().len(), HOSTS_MAX);
}

#[test]
fn a_wildcard_takes_the_subdomains_only() {
    let allowed = list(&["api.example.com", "*.cdn.example.org"]);
    assert!(host_allowed("api.example.com", &allowed));
    assert!(!host_allowed("www.example.com", &allowed));
    assert!(!host_allowed("evilapi.example.com", &allowed));
    assert!(host_allowed("a.cdn.example.org", &allowed));
    assert!(host_allowed("a.b.cdn.example.org", &allowed));
    assert!(!host_allowed("cdn.example.org", &allowed));
    assert!(!host_allowed("evilcdn.example.org", &allowed));
    assert!(!host_allowed("cdn.example.org.evil.com", &allowed));
}

#[test]
fn only_https_urls_on_the_list_go_out() {
    let allowed = list(&["api.example.com"]);
    assert!(allowed_url("https://api.example.com/v1?q=1", &allowed).is_ok());
    assert!(allowed_url("https://API.example.com/", &allowed).is_ok());
    assert!(allowed_url("https://api.example.com:443/", &allowed).is_ok());
    for bad in [
        "http://api.example.com/",
        "https://api.example.com:8443/",
        "https://user:pw@api.example.com/",
        "https://other.example.com/",
        "https://93.184.216.34/",
        "https://[::1]/",
        "file:///etc/passwd",
        "https://api.example.com.evil.com/",
        "not a url",
    ] {
        assert!(allowed_url(bad, &allowed).is_err(), "{bad} was taken");
    }
}

#[test]
fn the_page_sets_no_cookie_or_framing_header() {
    for name in [
        "user-agent",
        "content-type",
        "x-api-client",
        "origin",
        "referer",
        "authorization",
    ] {
        assert!(header_allowed(name), "{name}");
    }
    for name in [
        "cookie",
        "host",
        "accept-encoding",
        "content-length",
        "transfer-encoding",
        "connection",
        "proxy-authorization",
        "sec-fetch-site",
    ] {
        assert!(!header_allowed(name), "{name}");
    }
}

#[test]
fn a_redirect_to_another_host_drops_what_says_who_asks() {
    for name in ["authorization", "x-api-key", "origin", "referer"] {
        assert!(header_on_hop(name, true), "{name}");
        assert!(!header_on_hop(name, false), "{name}");
    }
    for name in ["accept", "accept-language", "content-type", "user-agent"] {
        assert!(header_on_hop(name, false), "{name}");
    }
}

#[test]
fn a_body_comes_back_as_text_only_when_it_is_text() {
    assert!(text_type(Some("text/html; charset=utf-8")));
    assert!(text_type(Some("application/json")));
    assert!(text_type(Some("application/ld+json")));
    assert!(text_type(Some("Application/XML")));
    assert!(!text_type(Some("image/png")));
    assert!(!text_type(Some("application/octet-stream")));
    assert!(!text_type(None));
    assert_eq!(
        answer_body(Some("application/json"), b"{}".to_vec()),
        ("{}".to_string(), None)
    );
    // text by its type that is not UTF-8, and binary: base64, never a lossy text
    assert_eq!(
        answer_body(Some("text/plain"), vec![0xff, 0xfe]),
        (String::new(), Some("//4=".to_string()))
    );
    assert_eq!(
        answer_body(Some("image/png"), vec![0x89, b'P']),
        (String::new(), Some("iVA=".to_string()))
    );
    assert_eq!(answer_body(None, Vec::new()), (String::new(), None));
}

#[test]
fn one_deadline_for_the_whole_request() {
    let start = Instant::now();
    let deadline = start + Duration::from_secs(30);
    assert_eq!(time_left(deadline, start).unwrap(), Duration::from_secs(30));
    assert_eq!(
        time_left(deadline, start + Duration::from_secs(25)).unwrap(),
        Duration::from_secs(5)
    );
    assert!(time_left(deadline, start + Duration::from_secs(30)).is_err());
    assert!(time_left(deadline, start + Duration::from_secs(31)).is_err());
}

#[test]
fn slots_cap_the_requests_at_once() {
    let slots = Slots::new(2);
    let first = slots.take().unwrap();
    let _second = slots.take().unwrap();
    assert!(slots.take().is_none());
    assert!(slots.take_within(Duration::from_millis(30)).is_none());
    drop(first);
    assert!(slots.take().is_some());
}

#[test]
fn the_client_builds_with_its_public_only_resolver() {
    assert!(client().is_ok());
}

#[test]
fn get_head_and_post_only() {
    assert!(method("get").is_ok());
    assert!(method("").is_ok());
    assert!(method("POST").is_ok());
    assert!(method("HEAD").is_ok());
    assert!(method("PUT").is_err());
    assert!(method("DELETE").is_err());
}

#[test]
fn a_request_off_the_list_is_refused_before_it_goes() {
    let hosts = vec!["api.example.com".to_string()];
    let err = request("GET", "https://other.example.com/", &[], None, &hosts).unwrap_err();
    assert!(err.contains("not on the list"), "{err}");
    let err = request("GET", "https://api.example.com/", &[], None, &[]).unwrap_err();
    assert!(err.contains("allows no hosts"), "{err}");
}

#[test]
fn a_failed_send_names_its_cause_and_the_host() {
    use std::io::ErrorKind;
    let say = |timeout, connect, causes: &[&str], kind| {
        let causes: Vec<String> = causes.iter().map(|c| c.to_string()).collect();
        send_error_text(timeout, connect, &causes, kind, "www.youtube.com")
    };
    assert_eq!(say(true, false, &[], None), "No answer from www.youtube.com in time");
    let dns = say(
        false,
        true,
        &[
            "client error (Connect)",
            "dns error",
            "failed to lookup address information: No address associated with hostname",
        ],
        None,
    );
    assert!(dns.starts_with("No DNS answer for www.youtube.com"), "{dns}");
    assert!(
        dns.ends_with("(failed to lookup address information: No address associated with hostname)"),
        "{dns}"
    );
    let local = say(
        false,
        true,
        &[
            "dns error",
            "www.youtube.com is an internal address and is not allowed here",
        ],
        None,
    );
    assert!(
        local.starts_with("The DNS answer for www.youtube.com is a local address"),
        "{local}"
    );
    let refused = say(
        false,
        true,
        &["tcp connect error", "Connection refused (os error 111)"],
        Some(ErrorKind::ConnectionRefused),
    );
    assert!(
        refused.starts_with("www.youtube.com refused the connection"),
        "{refused}"
    );
    let cut = say(false, false, &["connection reset"], Some(ErrorKind::ConnectionReset));
    assert!(cut.starts_with("The connection to www.youtube.com was cut"), "{cut}");
    let route = say(
        false,
        true,
        &["tcp connect error", "Network is unreachable (os error 101)"],
        Some(ErrorKind::NetworkUnreachable),
    );
    assert!(route.starts_with("No route to www.youtube.com"), "{route}");
    let tls = say(false, true, &["invalid peer certificate: UnknownIssuer"], None);
    assert!(
        tls.starts_with("The secure connection to www.youtube.com failed"),
        "{tls}"
    );
    assert_eq!(say(false, false, &[], None), "The request to www.youtube.com failed");
    // none of them reads as a video the page may not play (the plugin's words for one)
    for text in [dns, local, refused, cut, route, tls] {
        let lower = text.to_ascii_lowercase();
        for word in [
            "private",
            "members",
            "purchase",
            "rent",
            "paid",
            "removed",
            "terminated",
            "copyright",
        ] {
            assert!(!lower.contains(word), "{text}");
        }
    }
}

#[test]
fn a_real_refused_connection_says_so() {
    // a port nothing listens on, on this machine; a plain client (the shared one refuses a local address)
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let err = reqwest::blocking::Client::new()
        .get(format!("http://127.0.0.1:{port}/"))
        .send()
        .unwrap_err();
    let text = send_error(&err, "127.0.0.1");
    assert!(text.starts_with("127.0.0.1 refused the connection ("), "{text}");
}

#[test]
fn a_body_that_stops_part_way_says_so() {
    use std::io::ErrorKind;
    let cut = read_error_text(
        false,
        &["connection reset".to_string()],
        Some(ErrorKind::ConnectionReset),
        "cdn.example.com",
    );
    assert!(cut.starts_with("The connection to cdn.example.com was cut"), "{cut}");
    assert_eq!(
        read_error_text(false, &[], None, "cdn.example.com"),
        "The answer from cdn.example.com stopped part way"
    );
    assert!(read_error_text(true, &[], None, "cdn.example.com").starts_with("No answer from cdn.example.com in time"));
}

#[test]
fn a_real_answer_cut_after_its_headers_says_so() {
    use std::io::{Read as _, Write as _};
    // a server on this machine that promises 100 bytes, sends 5 and closes; a plain client, as above
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 1024];
        let _ = stream.read(&mut request);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nContent-Type: text/plain\r\n\r\nhello")
            .unwrap();
    });
    let mut response = reqwest::blocking::Client::new()
        .get(format!("http://127.0.0.1:{port}/"))
        .send()
        .unwrap();
    server.join().unwrap();
    let mut bytes = Vec::new();
    let err = response.read_to_end(&mut bytes).unwrap_err();
    let text = read_error(&err, "127.0.0.1");
    assert!(!text.contains("error decoding response body"), "{text}");
    assert!(text.starts_with("The connection to 127.0.0.1 was cut ("), "{text}");
}
