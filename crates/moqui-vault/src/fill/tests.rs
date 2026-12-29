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

use super::site::{ascii_host, parse, parse_item, punycode, unicode_host};
use super::suffix::{public_suffix, registrable_domain};
use super::*;

fn uri(text: &str, mode: Match) -> ItemUri {
    ItemUri::new(text, mode)
}

/// The list's own examples (tests/test_psl.txt of publicsuffix.org) and the edges the rules lean on.
#[test]
fn the_registrable_domain_follows_the_suffix_list() {
    for (host, registrable) in [
        ("com", None),
        ("example.com", Some("example.com")),
        ("b.example.com", Some("example.com")),
        ("a.b.example.com", Some("example.com")),
        ("uk", None),
        ("co.uk", None),
        ("bank.co.uk", Some("bank.co.uk")),
        ("login.bank.co.uk", Some("bank.co.uk")),
        // a private section's suffix: each user's site is its own
        ("github.io", None),
        ("alice.github.io", Some("alice.github.io")),
        ("www.alice.github.io", Some("alice.github.io")),
        // a wildcard and its exception
        ("ck", None),
        ("test.ck", None),
        ("b.test.ck", Some("b.test.ck")),
        ("www.ck", Some("www.ck")),
        ("www.www.ck", Some("www.ck")),
        ("kawasaki.jp", Some("kawasaki.jp")),
        ("foo.kawasaki.jp", None),
        ("bar.foo.kawasaki.jp", Some("bar.foo.kawasaki.jp")),
        ("city.kawasaki.jp", Some("city.kawasaki.jp")),
        ("www.city.kawasaki.jp", Some("city.kawasaki.jp")),
        // not on the list: the default rule, the last label
        ("example.unlisted", Some("example.unlisted")),
        ("a.example.unlisted", Some("example.unlisted")),
        // a rule outside ASCII, as Chromium reports its host
        ("xn--55qx5d.cn", None),
        ("shishi.xn--55qx5d.cn", Some("shishi.xn--55qx5d.cn")),
    ] {
        assert_eq!(
            registrable_domain(host),
            registrable,
            "{host} (suffix {})",
            public_suffix(host)
        );
    }
}

#[test]
fn a_name_outside_ascii_is_punycode() {
    for (label, encoded) in [
        ("bücher", "xn--bcher-kva"),
        ("münchen", "xn--mnchen-3ya"),
        ("公司", "xn--55qx5d"),
        ("пример", "xn--e1afmkfd"),
    ] {
        assert_eq!(punycode(label).as_deref(), Some(encoded), "{label}");
    }
    assert_eq!(ascii_host("Bücher.Example.").as_deref(), Some("xn--bcher-kva.example"));
    // and back, for the chrome to show beside the ASCII form; a label that does not decode stays
    assert_eq!(unicode_host("xn--bcher-kva.example"), "bücher.example");
    assert_eq!(unicode_host("login.xn--e1afmkfd.xn--55qx5d"), "login.пример.公司");
    assert_eq!(unicode_host("xn--mnchen-3ya.de"), "münchen.de");
    assert_eq!(unicode_host("xn--!!.example"), "xn--!!.example");
    assert_eq!(unicode_host("example.com"), "example.com");
    assert_eq!(ascii_host("EXAMPLE.com").as_deref(), Some("example.com"));
    for bad in ["", ".", "a b.com", "a..com", "exa<mple.com"] {
        assert_eq!(ascii_host(bad), None, "{bad:?}");
    }
}

#[test]
fn a_url_is_read_to_its_origin_and_path() {
    let (site, path) = parse("HTTPS://User:pw@Login.Example.com:443/a/b?x=1#frag").unwrap();
    assert_eq!(site.origin(), "https://login.example.com");
    assert_eq!(site.port, 443);
    assert_eq!(path, "/a/b?x=1");
    let (site, path) = parse("http://192.168.1.1:8080").unwrap();
    assert_eq!(
        (site.origin().as_str(), path.as_str()),
        ("http://192.168.1.1:8080", "/")
    );
    assert!(site.is_literal());
    let (site, _) = parse("https://[::1]:8443/x").unwrap();
    assert_eq!(site.host, "[::1]");
    assert!(site.is_literal());
    assert!(parse_item("example.com").unwrap().0 == parse("https://example.com").unwrap().0);
    for bad in ["example.com", "https://", "https://a b/", "https://example.com:99999/"] {
        assert!(parse(bad).is_none(), "{bad}");
    }
}

#[test]
fn each_mode_matches_what_it_says() {
    let at = |url: &str| parse(url).unwrap();
    // (item URI, mode, frame URL, rank or none)
    for (item, mode, frame, expect) in [
        (
            "https://example.com",
            Match::Domain,
            "https://login.example.com/x",
            Some(2),
        ),
        ("example.com", Match::Domain, "https://example.com", Some(2)),
        (
            "https://www.bank.co.uk",
            Match::Domain,
            "https://login.bank.co.uk",
            Some(2),
        ),
        ("https://bank.co.uk", Match::Domain, "https://evil.co.uk", None),
        (
            "https://alice.github.io",
            Match::Domain,
            "https://mallory.github.io",
            None,
        ),
        (
            "https://example.com",
            Match::Domain,
            "https://example.com.evil.net",
            None,
        ),
        ("https://example.com", Match::Domain, "https://notexample.com", None),
        // the frame's https upgrades an http URI of the domain and host modes, not of the origin mode
        ("http://example.com", Match::Domain, "https://example.com", Some(2)),
        ("https://example.com", Match::Host, "https://example.com:8443", Some(1)),
        ("https://example.com", Match::Host, "https://www.example.com", None),
        ("https://example.com", Match::Origin, "https://example.com/any", Some(0)),
        ("https://example.com", Match::Origin, "https://example.com:8443", None),
        ("http://example.com", Match::Origin, "https://example.com", None),
        (
            "https://example.com/app/",
            Match::Prefix,
            "https://example.com/app/login",
            Some(0),
        ),
        (
            "https://example.com/app/",
            Match::Prefix,
            "https://example.com/other",
            None,
        ),
        ("https://example.com", Match::Never, "https://example.com", None),
        // an IP address or one label: the exact host only
        ("https://10.0.0.1", Match::Domain, "https://10.0.0.1:8443", Some(1)),
        ("https://10.0.0.1", Match::Domain, "https://10.0.0.2", None),
        ("https://router", Match::Domain, "https://router", Some(1)),
        // not a web URI
        (
            "androidapp://com.example.app",
            Match::Domain,
            "https://example.com",
            None,
        ),
        // a name outside ASCII, as typed, meets the host Chromium reports
        (
            "https://bücher.example",
            Match::Host,
            "https://xn--bcher-kva.example",
            Some(1),
        ),
    ] {
        let (frame, path) = at(frame);
        assert_eq!(
            matches(&uri(item, mode), &frame, &path).map(|(rank, _)| rank),
            expect,
            "{item} {mode:?} on {}",
            frame.origin()
        );
    }
}

/// https only, but for an `http` URI with the origin mode on exactly its origin, which is marked insecure.
#[test]
fn http_fills_only_its_own_origin_and_says_so() {
    let (frame, path) = parse("http://192.168.1.1/login").unwrap();
    assert_eq!(
        matches(&uri("http://192.168.1.1", Match::Origin), &frame, &path),
        Some((0, true))
    );
    for mode in [Match::Domain, Match::Host, Match::Prefix] {
        assert_eq!(
            matches(&uri("http://192.168.1.1", mode), &frame, &path),
            None,
            "{mode:?}"
        );
    }
    assert_eq!(matches(&uri("https://192.168.1.1", Match::Origin), &frame, &path), None);
    let (frame, path) = parse("http://example.com/").unwrap();
    assert_eq!(matches(&uri("https://example.com", Match::Domain), &frame, &path), None);
}

#[test]
fn a_frame_of_another_site_gets_no_sign_in() {
    let items = vec![vec![uri("https://example.com", Match::Domain)]];
    assert_eq!(
        sign_in("https://example.com/", "https://login.example.com/", &items).len(),
        1
    );
    // the item's own site framed by another
    assert!(sign_in("https://evil.net/", "https://example.com/login", &items).is_empty());
    // the same site under http is another site
    assert!(sign_in("http://example.com/", "https://example.com/login", &items).is_empty());
    assert!(sign_in("not a url", "https://example.com/", &items).is_empty());
}

#[test]
fn the_best_match_comes_first_and_names_the_item_s_uri() {
    let items = vec![
        vec![uri("https://example.com", Match::Domain)],
        vec![
            uri("https://shop.example.com", Match::Never),
            uri("https://shop.example.com", Match::Origin),
        ],
        vec![uri("https://other.net", Match::Domain)],
        vec![
            uri("example.com", Match::Domain),
            uri("https://shop.example.com", Match::Host),
        ],
    ];
    let found = sign_in("https://shop.example.com/", "https://shop.example.com/login", &items);
    let order: Vec<(usize, u8, &str)> = found.iter().map(|c| (c.item, c.rank, c.uri.as_str())).collect();
    assert_eq!(
        order,
        [
            (1, 0, "https://shop.example.com"),
            (3, 1, "https://shop.example.com"),
            (0, 2, "https://example.com")
        ]
    );
    assert!(found.iter().all(|candidate| !candidate.insecure));
}

#[test]
fn a_card_goes_to_an_https_frame_and_says_when_it_is_another_site() {
    let same = card("https://shop.example.com/pay", "https://example.com/card").unwrap();
    assert!(!same.cross_site);
    let provider = card("https://shop.example.com/pay", "https://js.payments.example.net/frame").unwrap();
    assert!(provider.cross_site);
    assert_eq!(provider.frame.origin(), "https://js.payments.example.net");
    assert!(card("http://shop.example.com/", "https://js.payments.example.net/").is_none());
    assert!(card("https://shop.example.com/", "http://shop.example.com/").is_none());
}

#[cfg(feature = "json")]
#[test]
fn an_item_s_uris_are_strings_or_objects_with_a_mode() {
    let uris = serde_json::json!([
        "https://a.example",
        {"uri": "https://b.example", "match": "host"},
        {"uri": "https://c.example"},
        {"uri": "https://d.example", "match": "regex"},
        {"match": "host"},
        7
    ]);
    assert_eq!(
        item_uris(&uris),
        [
            uri("https://a.example", Match::Domain),
            uri("https://b.example", Match::Host),
            uri("https://c.example", Match::Domain),
        ]
    );
    assert!(item_uris(&serde_json::json!("https://a.example")).is_empty());
}

const CHROME: &str = "F0:FD:6C:5B:41:0F:25:CB:25:C3:B5:33:46:C8:97:2F:AE:30:F8:EE:74:11:DF:91:04:80:AD:6B:2D:60:DB:83";
const APP_CERT: &str = "aa11bb22cc33dd44ee55ff6600112233445566778899aabbccddeeff00112233";

/// §3.12: an app is matched by its package and its signing certificate's fingerprint, never by its name alone; the
/// URI the service adds names both.
#[test]
fn an_app_is_matched_by_its_package_and_signature() {
    use super::app::{app_matches, app_uri, for_app, parse_app_uri};
    let uri = app_uri("com.bank.app", &APP_CERT.to_uppercase()).unwrap();
    assert_eq!(uri, format!("androidapp://com.bank.app#sha256={APP_CERT}"));
    assert_eq!(
        parse_app_uri(&uri),
        Some(("com.bank.app".to_string(), Some(APP_CERT.to_string())))
    );
    for bad in [
        ("bank", APP_CERT),
        ("com.bank.app", "abcd"),
        ("1com.bank", APP_CERT),
        ("com..bank", APP_CERT),
    ] {
        assert_eq!(app_uri(bad.0, bad.1), None, "{bad:?}");
    }
    let certs = vec![APP_CERT.to_string()];
    let item = |uri: &str| ItemUri::new(uri, Match::Domain);
    assert!(app_matches(&item(&uri), "com.bank.app", &certs));
    // another signer of the same package, another package, a URI with no fingerprint, never: nothing
    assert!(!app_matches(&item(&uri), "com.bank.app", &[CHROME.to_string()]));
    assert!(!app_matches(&item(&uri), "com.bank.app2", &certs));
    assert!(!app_matches(&item("androidapp://com.bank.app"), "com.bank.app", &certs));
    assert!(!app_matches(&ItemUri::new(&uri, Match::Never), "com.bank.app", &certs));
    assert!(!app_matches(&item("https://bank.example"), "com.bank.app", &certs));
    let items = vec![
        vec![item("https://bank.example")],
        vec![item("https://bank.example"), item(&uri)],
    ];
    let found = for_app("com.bank.app", &certs, &items);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].item, found[0].uri.as_str()), (1, uri.as_str()));
}

/// §3.12: a web domain is taken only from a known browser signed by its own release key; any other app's, or a
/// browser's package with another signer, is ignored and the app itself is matched.
#[test]
fn a_site_is_taken_only_from_a_known_browser() {
    use super::app::{app_uri, for_request, trusted_web_domain};
    let chrome = vec![CHROME.to_lowercase().replace(':', "")];
    assert_eq!(
        trusted_web_domain("com.android.chrome", &chrome, Some("Login.Bank.Example")).as_deref(),
        Some("login.bank.example")
    );
    assert_eq!(
        trusted_web_domain("com.android.chrome", &[APP_CERT.to_string()], Some("bank.example")),
        None
    );
    assert_eq!(trusted_web_domain("com.evil.app", &chrome, Some("bank.example")), None);
    assert_eq!(trusted_web_domain("com.android.chrome", &chrome, None), None);
    // the same check alone, as the Credential Manager provider asks it of a browser's origin
    assert!(super::app::known_browser("com.android.chrome", &chrome));
    assert!(!super::app::known_browser(
        "com.android.chrome",
        &[APP_CERT.to_string()]
    ));
    assert!(!super::app::known_browser("com.evil.app", &chrome));
    let bank = vec![ItemUri::new("https://bank.example", Match::Domain)];
    let evil_app = vec![ItemUri::new(app_uri("com.evil.app", APP_CERT).unwrap(), Match::Domain)];
    let items = vec![bank, evil_app];
    // with no scheme said the https site's item is offered (the picker says so of the connection), and on http not at all
    let in_chrome = |scheme: Option<&str>| {
        for_request(
            "com.android.chrome",
            &chrome,
            Some("login.bank.example"),
            scheme,
            &items,
        )
        .iter()
        .map(|c| (c.item, c.insecure))
        .collect::<Vec<_>>()
    };
    assert_eq!(in_chrome(Some("https")), [(0, false)]);
    assert_eq!(in_chrome(None), [(0, false)]);
    assert_eq!(in_chrome(Some("http")), []);
    // the evil app says it shows the bank: it gets its own item, never the bank's
    let certs = vec![APP_CERT.to_string()];
    let evil = for_request("com.evil.app", &certs, Some("bank.example"), None, &items);
    assert_eq!(evil.iter().map(|c| c.item).collect::<Vec<_>>(), [1]);
    for browser in super::app::KNOWN_BROWSERS {
        assert!(super::app::valid_package(browser.package), "{}", browser.package);
        assert!(
            browser.signatures.iter().all(|s| super::app::fingerprint(s).is_some()),
            "{}",
            browser.package
        );
    }
}

/// §3.13: a relying party id is the page's host or a parent domain that is not a public suffix, on https or on
/// localhost; never another site, a public suffix or an IP address.
#[test]
fn a_relying_party_id_is_the_page_s_host_or_a_parent_domain_of_it() {
    use super::rp_id_valid;
    for (origin, rp, ok) in [
        ("https://login.example.com", "example.com", true),
        ("https://login.example.com", "login.example.com", true),
        ("https://example.com:8443", "example.com", true),
        ("https://login.bank.co.uk", "bank.co.uk", true),
        ("http://localhost:8622", "localhost", true),
        ("https://login.example.com", "evil.com", false),
        ("https://example.com", "login.example.com", false),
        ("https://notexample.com", "example.com", false),
        ("https://login.bank.co.uk", "co.uk", false),
        ("https://me.github.io", "github.io", false),
        ("http://example.com", "example.com", false),
        ("http://127.0.0.1:8621", "127.0.0.1", false),
        ("https://10.0.0.1", "10.0.0.1", false),
        ("https://xn--bcher-kva.example", "bücher.example", true),
    ] {
        assert_eq!(rp_id_valid(origin, rp), ok, "{origin} {rp}");
    }
}
