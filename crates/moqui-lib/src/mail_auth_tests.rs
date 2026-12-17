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

fn verdict(values: &[&str], from: &str) -> Option<&'static str> {
    let values: Vec<String> = values.iter().map(|value| (*value).to_string()).collect();
    from_verdict(&values, from, &["mx.example.com".to_string()]).map(FromVerdict::as_str)
}

/// Big-Reviews1 R:B2-8: a quoted `smtp.mailfrom` that holds `; dmarc=pass header.from=...` is one property's value,
/// so the result is the true one, `dmarc=none`.
#[test]
fn a_quoted_semicolon_is_no_result() {
    let forged = r#"mx.example.com; spf=none smtp.mailfrom="x; dmarc=pass header.from=example.com"; dmarc=none header.from=example.com"#;
    assert_eq!(verdict(&[forged], "ann@example.com"), None);
    // in a comment too
    let commented =
        "mx.example.com; spf=none (x; dmarc=pass header.from=example.com); dmarc=none header.from=example.com";
    assert_eq!(verdict(&[commented], "ann@example.com"), None);
    assert_eq!(entries(forged).len(), 3);
}

/// A pass from the topmost field of a trusted authserv-id only: DMARC for the From domain, or a DKIM signature of that
/// very domain; another server's field, a lower field, another domain, a parent's signature or a later result of a
/// method count for nothing. A DMARC failure anywhere is `fail`.
#[test]
fn the_verdict_on_a_from() {
    let pass = "mx.example.com; spf=pass smtp.mailfrom=example.com; dmarc=pass (p=reject) header.from=example.com";
    assert_eq!(verdict(&[pass], "ann@example.com"), Some("pass"));
    assert_eq!(verdict(&[pass], "Ann <ann@Example.COM>"), Some("pass"));
    assert_eq!(
        verdict(
            &["MX.example.com ; dmarc = pass header . from = example.com."],
            "a@example.com"
        ),
        Some("pass")
    );
    // another authserv-id, another domain, no address
    assert_eq!(
        verdict(&["evil.example; dmarc=pass header.from=example.com"], "a@example.com"),
        None
    );
    assert_eq!(
        verdict(
            &["mx.example.com; dmarc=pass header.from=other.example"],
            "a@example.com"
        ),
        None
    );
    assert_eq!(verdict(&[pass], "example.com"), None);
    // only the topmost field
    assert_eq!(
        verdict(
            &["mx.example.com; dmarc=none header.from=example.com", pass],
            "a@example.com"
        ),
        None
    );
    // the first result of a method counts, not one a sender adds after it
    assert_eq!(
        verdict(
            &["mx.example.com; dmarc=none header.from=example.com; dmarc=pass header.from=example.com"],
            "a@example.com"
        ),
        None
    );
    // DKIM: strict alignment only
    assert_eq!(
        verdict(&["mx.example.com; dkim=pass header.d=example.com"], "a@example.com"),
        Some("pass")
    );
    assert_eq!(
        verdict(&["mx.example.com; dkim=pass header.i=@example.com"], "a@example.com"),
        Some("pass")
    );
    assert_eq!(
        verdict(
            &["mx.example.com; dkim=pass header.d=example.com"],
            "a@team.example.com"
        ),
        None
    );
    assert_eq!(
        verdict(&["mx.example.com; dkim=fail header.d=example.com"], "a@example.com"),
        None
    );
    // a failure in any field
    assert_eq!(
        verdict(
            &[pass, "other.example; dmarc=fail header.from=example.com"],
            "a@example.com"
        ),
        Some("fail")
    );
    // a mailing list that rewrites From to its own domain and keeps the upstream field: that field's failure is about
    // the author's domain, not this From, and the list's own pass stands
    let list = "mx.example.com; dkim=pass header.d=list.example; dmarc=pass header.from=list.example";
    assert_eq!(
        verdict(
            &[list, "list.example; dmarc=fail header.from=author.org"],
            "list@list.example"
        ),
        Some("pass")
    );
    assert_eq!(
        verdict(
            &[list, "list.example; dmarc=fail header.from=List.Example."],
            "list@list.example"
        ),
        Some("fail"),
        "a failure for the From domain"
    );
    // nothing trusted: no pass, a failure still (one that names no domain is taken as the From's)
    assert_eq!(from_verdict(&[pass.to_string()], "a@example.com", &[]), None);
    assert_eq!(
        from_verdict(&["x; dmarc=fail".to_string()], "a@example.com", &[]),
        Some(FromVerdict::Fail)
    );
}

#[test]
fn field_values_unfold_and_stop_at_the_body() {
    let head = "Subject: x\r\nAuthentication-Results: mx.example.com;\r\n\tdmarc=pass\r\n header.from=example.com\r\n\
                authentication-results: b.example; spf=pass\r\n\r\nAuthentication-Results: body; dmarc=pass\r\n";
    assert_eq!(
        field_values(head, "Authentication-Results"),
        [
            "mx.example.com; dmarc=pass header.from=example.com",
            "b.example; spf=pass"
        ]
    );
    assert_eq!(authserv_id(" (c; d) MX.Example.com ; spf=pass"), "mx.example.com");
}

/// The cases of mr-mantle's `gatewayAuthenticated` (test/forum/MailingLists.spec.js), which this reader answers the same.
#[test]
fn the_forum_gateways_cases() {
    let trusted = ["gw.example.test".to_string()];
    let check = |value: &str, from: &str| from_verdict(&[value.to_string()], from, &trusted) == Some(FromVerdict::Pass);
    let bob = "bob@sender.test";
    assert!(check("gw.example.test; dmarc=pass header.from=sender.test", bob));
    assert!(check("gw.example.test; dkim=pass header . d=sender.test", bob));
    assert!(check(r#""gw.example.test" 1; dkim=pass header.i=@sender.test"#, bob));
    assert!(!check("mx.elsewhere.test; dmarc=pass header.from=sender.test", bob));
    assert!(!check(
        r#"gw.example.test; dkim=fail reason="x; dmarc=pass header.from=sender.test" header.d=sender.test"#,
        bob
    ));
    assert!(!check(
        "gw.example.test (wrapped; dmarc=pass header.from=sender.test); spf=pass smtp.mailfrom=sender.test",
        bob
    ));
    assert!(!check(
        "gw.example.test; dmarc=fail header.from=sender.test; dmarc=pass header.from=sender.test",
        bob
    ));
    assert!(!check("gw.example.test; dmarc=pass header.from=evil.test", bob));
    assert!(!check(
        "gw.example.test; dkim=pass header.d=sender.test",
        "bob@team.sender.test"
    ));
    assert!(check(
        "gw.example.test; dmarc=pass header.from=team.sender.test",
        "bob@team.sender.test"
    ));
}
