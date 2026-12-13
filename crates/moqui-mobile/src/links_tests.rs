// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

use super::*;

fn url(link: &str) -> tauri::Url {
    tauri::Url::parse(link).unwrap()
}

#[test]
fn the_hosts_are_host_names_apart_by_commas() {
    assert_eq!(
        hosts_of(" Example.com, www.example.com,,ex.am , example.com"),
        vec!["example.com", "www.example.com", "ex.am"]
    );
    assert!(hosts_of("").is_empty());
    // not host names: left out
    assert!(hosts_of("localhost, -a.com, a..com, *.example.com, a_b.com, 1.2.3.4:80").is_empty());
}

#[test]
fn only_a_link_to_a_host_or_scheme_of_the_build_is_the_pages() {
    let hosts = hosts_of("example.com,www.example.com");
    let schemes = schemes_of("myapp, http, org.moqui.mobile, BAD!");
    assert_eq!(schemes, vec!["myapp"]);
    assert!(is_page_link(&url("https://www.example.com/watch?v=abc&t=42"), &hosts, &schemes));
    assert!(is_page_link(&url("http://EXAMPLE.com/a"), &hosts, &schemes));
    assert!(is_page_link(&url("https://example.com:443/a"), &hosts, &schemes));
    assert!(is_page_link(&url("myapp:item:123"), &hosts, &schemes));
    assert!(is_page_link(&url("myapp://item/123"), &hosts, &schemes));
    assert!(!is_page_link(&url("otherapp:item:123"), &hosts, &schemes));
    assert!(!is_page_link(&url("https://sub.example.com/a"), &hosts, &schemes));
    assert!(!is_page_link(&url("https://example.com.other.org/a"), &hosts, &schemes));
    assert!(!is_page_link(&url("https://user:pw@example.com/a"), &hosts, &schemes));
    assert!(!is_page_link(&url("https://example.com:8443/a"), &hosts, &schemes));
    assert!(!is_page_link(&url("javascript:alert(1)"), &hosts, &schemes));
    assert!(!is_page_link(&url("org.moqui.mobile:/sso?code=1"), &hosts, &schemes));
    assert!(!is_page_link(
        &url(&format!("https://example.com/{}", "a".repeat(LINK_MAX))),
        &hosts,
        &schemes
    ));
    // a build with no hosts or schemes takes none
    assert!(!is_page_link(&url("https://example.com/a"), &[], &[]));
    assert!(!is_page_link(&url("myapp:item:123"), &[], &[]));
}

#[test]
fn the_links_are_kept_for_the_page_until_it_is_done_with_them() {
    let hosts = hosts_of("example.com");
    let all = kept(&[]);
    kept(&all);
    assert!(!keep(&url("https://other.org/a"), &hosts, &[]));
    assert!(keep(&url("https://example.com/1"), &hosts, &[]));
    // the same link again is kept once, as the newest
    assert!(keep(&url("https://example.com/2"), &hosts, &[]));
    assert!(keep(&url("https://example.com/1"), &hosts, &[]));
    let both = kept(&[]);
    assert_eq!(both, vec!["https://example.com/2", "https://example.com/1"]);
    // a page that loaded again before it was done takes them again
    assert_eq!(kept(&[]), both);
    // done with one: the other stays
    assert_eq!(kept(&both[..1]), vec!["https://example.com/1"]);
    assert!(kept(&both).is_empty());
    // at most KEPT_MAX: the oldest goes
    for n in 0..KEPT_MAX + 2 {
        keep(&url(&format!("https://example.com/{n}")), &hosts, &[]);
    }
    let last = kept(&[]);
    assert_eq!(last.len(), KEPT_MAX);
    assert_eq!(last[0], "https://example.com/2");
}

#[test]
fn a_build_without_link_hosts_takes_no_link() {
    // the tests are built without MOQUI_ANDROID_LINK_HOSTS
    if LINK_HOSTS.is_none() {
        assert!(build_hosts().is_empty());
        assert!(!opened(&url("https://example.com/a")));
    }
}
