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

const ORIGIN: &str = "http://moqui-app.localhost";

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

#[test]
fn a_page_reaches_only_paths_on_its_server() {
    assert_eq!(
        upstream_url("https://erp.example.com", "/apps/x?y=1").unwrap(),
        "https://erp.example.com/apps/x?y=1"
    );
    assert_eq!(
        upstream_url("https://erp.example.com/moqui", "/qapps").unwrap(),
        "https://erp.example.com/moqui/qapps"
    );
    for path in [
        "//evil.example.com/x",
        "https://evil.example.com/",
        "apps",
        "/a\\b",
        "/a\nb",
        "/x#y",
    ] {
        assert!(upstream_url("https://erp.example.com", path).is_err(), "{path:?}");
    }
}

#[test]
fn the_page_cannot_send_credentials_cookies_or_an_origin() {
    let sent = request_headers(&pairs(&[
        ("Accept", "application/json"),
        ("Content-Type", "application/x-www-form-urlencoded"),
        ("Range", "bytes=0-99"),
        ("X-Moqui-Page-Trace", "t1"),
        ("X-Moqui-Page-Path", "/apps/People/Time"),
        ("X-Moqui-Page-Parameters", "organizationPartyId=ORG_A"),
        ("X-Moqui-Suite", "home"),
        ("X-Moqui-Tab", "t1;;page;1"),
        ("X-Moqui-Watch-Check", "1"),
        ("X-Moqui-Assist-Act", "1"),
        ("X-Moqui-Edge-Client", "1.2.3.4"),
        ("X-Moqui-Tunnel", "1"),
        ("Cookie", "JSESSIONID=1"),
        ("login_key", "stolen"),
        ("api_key", "stolen"),
        ("Authorization", "Basic x"),
        ("Origin", ORIGIN),
        ("Referer", ORIGIN),
    ]));
    let names: Vec<&str> = sent.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Accept",
            "Content-Type",
            "Range",
            "X-Moqui-Page-Trace",
            "X-Moqui-Page-Path",
            "X-Moqui-Page-Parameters",
            "X-Moqui-Suite",
            "X-Moqui-Tab",
            "X-Moqui-Watch-Check",
            "X-Moqui-Assist-Act"
        ]
    );
}

#[test]
fn the_answer_has_no_cookies_and_redirects_come_back_to_the_app() {
    let kept = response_headers(
        &pairs(&[
            ("Content-Type", "text/html"),
            ("Set-Cookie", "JSESSIONID=1"),
            ("Content-Length", "10"),
            ("Content-Encoding", "gzip"),
            ("Location", "https://erp.example.com/qapps/Home"),
            ("Content-Range", "bytes 0-99/200"),
            ("WWW-Authenticate", "Basic realm=x"),
            ("Access-Control-Allow-Origin", "*"),
        ]),
        "https://erp.example.com",
        ORIGIN,
    );
    assert_eq!(
        kept,
        pairs(&[
            ("Content-Type", "text/html"),
            ("Location", "http://moqui-app.localhost/qapps/Home"),
            ("Content-Range", "bytes 0-99/200"),
        ])
    );
}

#[test]
fn a_location_elsewhere_stays_and_a_server_path_loses_its_prefix() {
    let base = "https://erp.example.com/moqui";
    let to = |location: &str| rewrite_location(location, base, ORIGIN);
    assert_eq!(to("/moqui/qapps"), "http://moqui-app.localhost/qapps");
    assert_eq!(to("https://erp.example.com/moqui"), "http://moqui-app.localhost/");
    assert_eq!(
        to("https://erp.example.com/moqui?x=1"),
        "http://moqui-app.localhost/?x=1"
    );
    assert_eq!(
        to("https://erp.example.com/moqui/a#b"),
        "http://moqui-app.localhost/a#b"
    );
    // the same server named another way: upper case, the default port, http behind a TLS proxy
    assert_eq!(
        to("https://ERP.example.com:443/moqui/a"),
        "http://moqui-app.localhost/a"
    );
    assert_eq!(to("http://erp.example.com/moqui/a"), "http://moqui-app.localhost/a");
    // relative to the request
    assert_eq!(to("qapps"), "qapps");
    // a path of the server outside its base is the server's own url
    assert_eq!(to("/other"), "https://erp.example.com/other");
    assert_eq!(to("/moquix"), "https://erp.example.com/moquix");
    assert_eq!(
        rewrite_location("/Login", "https://erp.example.com", ORIGIN),
        "http://moqui-app.localhost/Login"
    );
    // a host that only starts with the server's is another host, as is another port
    assert_eq!(
        rewrite_location("https://erp.example.com.evil.net/x", "https://erp.example.com", ORIGIN),
        "https://erp.example.com.evil.net/x"
    );
    assert_eq!(
        to("https://erp.example.com:8443/moqui/a"),
        "https://erp.example.com:8443/moqui/a"
    );
    assert_eq!(
        to("https://accounts.example.org/auth"),
        "https://accounts.example.org/auth"
    );
    assert_eq!(to("//other.example.org/x"), "//other.example.org/x");
    assert_eq!(to("mailto:a@example.com"), "mailto:a@example.com");
}

#[test]
fn a_request_another_site_started_is_refused() {
    assert!(!cross_site(&pairs(&[]), ORIGIN));
    assert!(!cross_site(
        &pairs(&[("Origin", ORIGIN), ("Sec-Fetch-Site", "same-origin")]),
        ORIGIN
    ));
    assert!(!cross_site(&pairs(&[("Sec-Fetch-Site", "none")]), ORIGIN));
    assert!(cross_site(&pairs(&[("Origin", "https://evil.example.com")]), ORIGIN));
    assert!(cross_site(&pairs(&[("Origin", "null")]), ORIGIN));
    assert!(cross_site(&pairs(&[("Sec-Fetch-Site", "cross-site")]), ORIGIN));
    assert!(cross_site(&pairs(&[("Sec-Fetch-Site", "same-site")]), ORIGIN));
}

#[test]
fn a_cross_site_request_or_odd_method_never_leaves_the_host() {
    let proxy = Proxy::new().unwrap();
    // an unroutable server: an error here comes from the checks, before any connection
    let base = "https://192.0.2.1";
    let request = |method: &str, headers: &[(&str, &str)]| Request {
        method: method.to_string(),
        path: "/apps/x".to_string(),
        headers: pairs(headers),
        body: Vec::new(),
    };
    let refused = |request| match proxy.send(base, Some("k"), ORIGIN, request) {
        Err(err) => err.to_string(),
        Ok(_) => panic!("forwarded"),
    };
    assert!(refused(request("POST", &[("Origin", "https://evil.example.com")])).contains("another site"));
    assert!(refused(request("TRACE", &[])).contains("not a method"));
    assert!(refused(request("CONNECT", &[])).contains("not a method"));
}

/// SEC-CLI-112: a request the server does not answer fails with the server and the transport's reason, never the path
/// or the query, which can hold a token (a share link) and which the hosts log (logcat on the phone).
#[test]
fn a_failed_request_names_its_server_not_its_path_or_query() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let request = Request {
        method: "GET".to_string(),
        path: "/s/abc123share?token=SECRET".to_string(),
        headers: Vec::new(),
        body: Vec::new(),
    };
    let err = match Proxy::new().unwrap().send(&base, None, ORIGIN, request) {
        Err(err) => err.to_string(),
        Ok(_) => panic!("a closed port answered"),
    };
    assert!(err.starts_with(&base), "{err}");
    for hidden in ["SECRET", "token=", "abc123share"] {
        assert!(!err.contains(hidden), "{hidden} in {err}");
    }
}

/// SEC-CLI-102: on CEF the main frame's requests carry its origin (the runtime adds it), so the app's origin is the
/// page's own request and anything else, none included, a frame inside it.
#[test]
fn a_request_with_the_apps_origin_is_the_pages_own_and_any_other_is_cross_site() {
    assert_eq!(site_by_origin(Some(ORIGIN), ORIGIN), "same-origin");
    assert_eq!(
        site_by_origin(Some(&ORIGIN.to_ascii_uppercase()), ORIGIN),
        "same-origin"
    );
    assert_eq!(site_by_origin(None, ORIGIN), "cross-site");
    assert_eq!(site_by_origin(Some("null"), ORIGIN), "cross-site");
    assert_eq!(site_by_origin(Some("https://widget.example.com"), ORIGIN), "cross-site");
}

/// The headers one request through the proxy brought to a server.
fn seen_by_server(path: &str, origin: &str, headers: &[(&str, &str)]) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut seen = Vec::new();
        let mut buffer = [0_u8; 4096];
        while !seen.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            seen.extend_from_slice(&buffer[..read]);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
        String::from_utf8_lossy(&seen).to_ascii_lowercase()
    });
    let request = Request {
        method: "POST".to_string(),
        path: path.to_string(),
        headers: pairs(headers),
        body: Vec::new(),
    };
    let upstream = Proxy::new()
        .unwrap()
        .send_from(&base, Some("devicekey"), origin, request, None)
        .unwrap();
    assert_eq!(upstream.status, 200);
    server.join().unwrap()
}

/// plans/archive/Machine-Learning.md §2.10: the shell's speech reaches the server's gateway with the account's key as
/// its bearer token; no other path, and no server page, gets the key that way.
#[test]
fn the_shells_speech_reaches_the_gateway_with_the_key_as_its_bearer() {
    let shell = crate::SHELL_ORIGIN;
    let seen = seen_by_server("/llm/v1/audio/speech", shell, &[]);
    assert!(seen.contains("authorization: bearer devicekey"), "{seen}");
    let seen = seen_by_server(
        "/llm/v1/audio/transcriptions?x=1",
        shell,
        &[("Authorization", "Bearer page")],
    );
    assert!(
        seen.contains("authorization: bearer devicekey") && !seen.contains("bearer page"),
        "{seen}"
    );
    for (path, origin) in [
        ("/llm/v1/audio/speech", ORIGIN),
        ("/llm/v1/chat/completions", shell),
        ("/apps/x", shell),
    ] {
        let seen = seen_by_server(path, origin, &[]);
        assert!(!seen.contains("authorization"), "{path} from {origin}: {seen}");
        assert!(seen.contains("login_key: devicekey"), "{seen}");
    }
}

/// The derived `Sec-Fetch-Site` reaches the server, and a page's own does not.
#[test]
fn the_hosts_fetch_site_goes_on_and_the_pages_does_not() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut seen = Vec::new();
        let mut buffer = [0_u8; 4096];
        while !seen.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            seen.extend_from_slice(&buffer[..read]);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
        String::from_utf8_lossy(&seen).to_ascii_lowercase()
    });
    let request = Request {
        method: "GET".to_string(),
        path: "/apps/x".to_string(),
        headers: pairs(&[("Sec-Fetch-Dest", "image")]),
        body: Vec::new(),
    };
    let upstream = Proxy::new()
        .unwrap()
        .send_from(&base, Some("k"), ORIGIN, request, Some("cross-site"))
        .unwrap();
    assert_eq!(upstream.status, 200);
    let seen = server.join().unwrap();
    assert!(seen.contains("sec-fetch-site: cross-site"), "{seen}");
    assert!(!seen.contains("sec-fetch-dest"), "{seen}");
}

#[test]
fn an_attachment_is_named_without_a_directory() {
    assert_eq!(
        attachment_name("attachment; filename=\"report.pdf\"").as_deref(),
        Some("report.pdf")
    );
    assert_eq!(
        attachment_name("attachment; filename=x.txt; filename*=UTF-8''r%C3%A9sum%C3%A9.txt").as_deref(),
        Some("résumé.txt")
    );
    assert_eq!(
        attachment_name("attachment; filename=\"../../etc/passwd\"").as_deref(),
        Some("passwd")
    );
    assert_eq!(
        attachment_name("attachment; filename=\".hidden\"").as_deref(),
        Some("hidden")
    );
    assert_eq!(attachment_name("attachment").as_deref(), Some("download"));
    assert_eq!(
        attachment_name("attachment; filename=\"a:b*?.txt. \"").as_deref(),
        Some("a_b__.txt")
    );
    assert_eq!(
        attachment_name("attachment; filename=CON.txt").as_deref(),
        Some("_CON.txt")
    );
    assert_eq!(attachment_name("attachment; filename=com1").as_deref(), Some("_com1"));
    assert_eq!(attachment_name("inline; filename=a.pdf"), None);
    // a name longer than a file system takes keeps its extension
    let long = attachment_name(&format!("attachment; filename=\"{}.pdf\"", "\u{e9}".repeat(200))).unwrap();
    assert!(
        long.len() <= 200 && long.starts_with('\u{e9}') && long.ends_with("\u{e9}.pdf"),
        "{long}"
    );
    assert_eq!(file_name(&"x".repeat(300)).len(), 200);
    // a page's name for a file it made, by the same rules
    assert_eq!(file_name("../../.profile"), "profile");
    assert_eq!(file_name(""), "download");
    // white space that would put the extension out of sight
    assert_eq!(
        file_name(&format!("invoice.pdf{}.apk", " \u{a0}\u{3000}".repeat(30))),
        "invoice.pdf .apk"
    );
    assert_eq!(file_name("a b\u{3000}c.txt"), "a b\u{3000}c.txt");
}

/// SEC-CLI-87: a character that reorders or hides the name's text (a right-to-left override, a zero-width space) is
/// no part of a saved name, so `invoice\u{202E}fdp.exe` is not shown as a PDF.
#[test]
fn an_attachment_name_has_no_character_that_reorders_or_hides_it() {
    assert_eq!(
        attachment_name("attachment; filename*=UTF-8''invoice%E2%80%AEfdp.exe").as_deref(),
        Some("invoice_fdp.exe")
    );
    assert_eq!(
        attachment_name("attachment; filename=\"a\u{200B}b\u{2066}c.pdf\"").as_deref(),
        Some("a_b_c.pdf")
    );
    assert_eq!(
        attachment_name("attachment; filename=\"r\u{e9}sum\u{e9}.pdf\"").as_deref(),
        Some("r\u{e9}sum\u{e9}.pdf")
    );
}

/// SEC-CLI-85: an answer's headers that could wipe or take over what every account's pages and the shell keep do not
/// reach the page.
#[test]
fn an_answer_cannot_clear_the_apps_storage_or_reach_past_its_page() {
    let shown = response_headers(
        &pairs(&[
            ("Clear-Site-Data", "\"*\""),
            ("Service-Worker-Allowed", "/"),
            ("Refresh", "0; url=https://evil.example.com"),
            ("Link", "<https://evil.example.com/x.js>; rel=preload"),
            ("Content-Type", "text/html"),
        ]),
        "https://erp.example.com",
        ORIGIN,
    );
    let names: Vec<String> = shown.iter().map(|(name, _)| name.to_ascii_lowercase()).collect();
    assert_eq!(names, ["content-type"]);
}
