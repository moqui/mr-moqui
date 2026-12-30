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

use super::page_request;

fn on_site(method: &str, path: &str, query: Option<&str>) -> Option<String> {
    page_request(method, path, query, "code.test", &|host| host == "code.test")
}

#[test]
fn git_requests_at_a_page_url_are_served_under_git() {
    let upload = Some("service=git-upload-pack");
    assert_eq!(
        on_site("GET", "/moqui/mr-moqui/info/refs", upload).as_deref(),
        Some("/git/moqui/mr-moqui/info/refs")
    );
    assert_eq!(
        on_site(
            "GET",
            "/moqui/mr-moqui.git/info/refs",
            Some("a=b&service=git-receive-pack")
        )
        .as_deref(),
        Some("/git/moqui/mr-moqui.git/info/refs")
    );
    for service in ["git-upload-pack", "git-receive-pack"] {
        assert_eq!(
            on_site("POST", &format!("/moqui/mr-moqui/{service}"), None),
            Some(format!("/git/moqui/mr-moqui/{service}"))
        );
    }
    for (method, tail) in [
        ("POST", "objects/batch"),
        ("GET", "objects/abc"),
        ("PUT", "objects/abc"),
        ("POST", "locks/7/unlock"),
    ] {
        let path = format!("/moqui/mr-moqui.git/info/lfs/{tail}");
        assert_eq!(
            on_site(method, &path, None),
            Some(format!("/git{path}")),
            "{method} {tail}"
        );
    }
}

#[test]
fn every_other_request_is_the_sites_page() {
    let upload = Some("service=git-upload-pack");
    // not the smart protocol's: no service, another one, the wrong method, no suffix
    assert_eq!(on_site("GET", "/moqui/mr-moqui/info/refs", None), None);
    assert_eq!(
        on_site("GET", "/moqui/mr-moqui/info/refs", Some("service=git-upload-archive")),
        None
    );
    assert_eq!(on_site("POST", "/moqui/mr-moqui/info/refs", upload), None);
    assert_eq!(on_site("GET", "/moqui/mr-moqui/git-upload-pack", None), None);
    assert_eq!(on_site("GET", "/moqui/mr-moqui", upload), None);
    assert_eq!(
        on_site("GET", "/moqui/mr-moqui/info/lfs/objects/abc", None),
        None,
        "LFS has .git"
    );
    // the first segment is the framework's (moqui_core::web::reserved), a host route's among them
    for first in ["git", "ci", "dav", "mcp", "rest", "apps", "qapps", "Login", "static"] {
        assert_eq!(
            on_site("GET", &format!("/{first}/mr-moqui/info/refs"), upload),
            None,
            "{first}"
        );
        assert_eq!(
            on_site("POST", &format!("/{first}/x/git-upload-pack"), None),
            None,
            "{first}"
        );
        assert_eq!(
            on_site("POST", &format!("/{first}/x.git/info/lfs/objects/batch"), None),
            None,
            "{first}"
        );
    }
    // a section of a page, and what is not a repository path
    assert_eq!(on_site("GET", "/moqui/mr-moqui/-/tree/main/info/refs", upload), None);
    assert_eq!(on_site("POST", "/moqui/-/issues/git-upload-pack", None), None);
    assert_eq!(on_site("GET", "/moqui/.hidden/info/refs", upload), None);
    assert_eq!(on_site("GET", "/info/refs", upload), None);
    assert_eq!(on_site("GET", "/a/b/c/d/e/f/g/h/i/info/refs", upload), None);
    // a host that is no site's
    let other = page_request("GET", "/moqui/mr-moqui/info/refs", upload, "apps.test", &|host| {
        host == "code.test"
    });
    assert_eq!(other, None);
}

#[test]
fn a_request_is_answered_at_the_address_it_was_made_to() {
    use moqui_core::web::address::{parse_cidrs, ClientAddressing};
    let parts = |headers: &[(&str, &str)]| {
        let mut request = axum::http::Request::builder().uri("/git/art.git/info/lfs/objects/batch");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.body(()).unwrap().into_parts().0
    };
    let peer = "10.1.2.3".parse().unwrap();
    let direct = ClientAddressing::new("", Vec::new());
    let behind = ClientAddressing::new("x-forwarded-for", parse_cidrs("10.0.0.0/8", "test"));
    let asked = |headers: &[(&str, &str)], over_tls: bool, addressing: &ClientAddressing| {
        super::asked_at(&parts(headers), over_tls, peer, addressing).unwrap_or_default()
    };
    assert_eq!(
        asked(&[("host", "git.test:8443")], true, &direct),
        "https://git.test:8443"
    );
    assert_eq!(asked(&[("host", "git.test:443")], true, &direct), "https://git.test");
    assert_eq!(asked(&[("host", "[::1]:8080")], false, &direct), "http://[::1]:8080");
    let proxied = [
        ("host", "app:8080"),
        ("x-forwarded-for", "198.51.100.4"),
        ("x-forwarded-proto", "https"),
        ("x-forwarded-host", "git.test"),
    ];
    assert_eq!(asked(&proxied, false, &behind), "https://git.test");
    // a peer that is no proxy of this server's is not believed
    assert_eq!(asked(&proxied, false, &direct), "http://app:8080");
    assert_eq!(asked(&[], true, &direct), "");
}
