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

//! A request whose body takes longer than the page's re-authentication: it began in the session, is served in it, and its
//! answer leaves the browser the cookie it got meanwhile. So does the answer to one that comes with the old cookie late.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum"))]

use std::time::Duration;

use crate::common::{begin_exchange, end_exchange, exchange, header, http_request, merge_cookies, start};

/// How long a server sends a request with an old id round again (moqui-core `user/session.rs`), and some more.
const PAST_THE_WINDOW: Duration = Duration::from_secs(33);

#[test]
fn a_slow_body_is_served_in_the_session_its_request_began_in() {
    slow_and_late(Duration::ZERO);
}

#[test]
#[ignore = "waits half a minute: past the time a request with an old session id is sent round again"]
fn a_slow_body_and_a_late_request_half_a_minute_after_the_new_id_sign_nobody_out() {
    slow_and_late(PAST_THE_WINDOW);
}

fn slow_and_late(wait: Duration) {
    if !crate::common::own_process() {
        return;
    }
    let gate = start("slow-request");
    let server = gate.server.address();
    let form = ("Content-Type", "application/x-www-form-urlencoded");
    let sets_session =
        |headers: &[(String, String)]| header(headers, "set-cookie").is_some_and(|set| set.contains("moqui.session="));
    let check = |cookie: &str| {
        let (status, headers, text) =
            exchange(server, &http_request("GET", "/ReAuth/check", &[("Cookie", cookie)], ""));
        (status, sets_session(&headers), text)
    };
    let (status, headers, text) = exchange(
        server,
        &http_request("POST", "/rest/login", &[form], "username=john.doe&password=moqui"),
    );
    assert_eq!(status, 200, "{text}");
    let old = merge_cookies("", &headers);
    let token = header(&headers, "x-csrf-token").expect("the session's token");
    let post =
        |path: &str, body: &str| http_request("POST", path, &[form, ("Cookie", &old), ("X-CSRF-Token", &token)], body);

    // the upload's head and half of its body, then the re-authentication, whose cookie the browser uses at once
    // (a GET, the one method /ReAuth/check takes: its body is read as any other's)
    let body = format!("text={}", "x".repeat(4000));
    let upload = http_request("GET", "/ReAuth/check", &[form, ("Cookie", &old)], &body);
    let (first, rest) = upload.split_at(upload.len() - 2000);
    let mut slow = begin_exchange(server, first);
    std::thread::sleep(Duration::from_millis(200));
    let (status, headers, text) = exchange(server, &post("/ReAuth/password", "password=moqui"));
    assert!(status == 200 && text.contains("reauthenticated"), "{status} {text}");
    let new = merge_cookies(&old, &headers);
    assert_ne!(new, old);
    let (status, _, text) = check(&new);
    assert!(status == 200 && text.contains("\"recent\" : true"), "{status} {text}");

    std::thread::sleep(wait);
    let (status, headers, text) = end_exchange(&mut slow, rest);
    let text = String::from_utf8_lossy(&text);
    assert_eq!((status, sets_session(&headers)), (200, false), "{text}");
    assert!(text.contains("\"recent\" : false"), "{text}");
    // one that comes now with the old cookie is the one refused request
    let (status, sets, text) = check(&old);
    let refused = if wait.is_zero() { 307 } else { 401 };
    assert_eq!((status, sets), (refused, false), "{text}");
    let (status, sets, text) = check(&new);
    assert_eq!((status, sets), (200, false), "the browser is still signed in: {text}");
}

/// The answer to a sign-in, or to signing out everywhere, is lost, so the browser goes on with the cookie it had: a page
/// opens, a form is answered and a new sign-in is taken, all within the half minute in which a request with that cookie is
/// sent round, and each once at the most. The test's browser follows a redirect with the cookies it has, as every one does.
#[test]
fn a_browser_that_never_got_its_new_cookie_goes_on_at_once() {
    if !crate::common::own_process() {
        return;
    }
    let gate = start("lost-answer");
    let server = gate.server.address();
    let form = ("Content-Type", "application/x-www-form-urlencoded");
    // the answer after the repeats that a 307 asks for, and how many there were
    let send = |method: &str, path: &str, cookie: &str, token: &str, body: &str| {
        for repeats in 0..20 {
            let request = http_request(
                method,
                path,
                &[
                    form,
                    ("Cookie", cookie),
                    ("X-CSRF-Token", token),
                    ("Accept", "text/html"),
                ],
                body,
            );
            let (status, headers, text) = exchange(server, &request);
            if status != 307 {
                return (status, headers, text, repeats);
            }
            assert_eq!(header(&headers, "location").as_deref(), Some(path));
            assert_eq!(header(&headers, "cache-control").as_deref(), Some("no-store"));
            assert_eq!(header(&headers, "set-cookie"), None);
        }
        panic!("{method} {path}: too many redirects");
    };
    let who = |cookie: &str| exchange(server, &http_request("GET", "/ReAuth/check", &[("Cookie", cookie)], "")).0;
    // what the browser does with the `old` cookie: its cookie after the new sign-in, and the session's token
    let goes_on = |after: &str, old: &str, password: &str, repeats: i32| {
        let (status, _, page, sent) = send("GET", "/Login", old, "", "");
        assert_eq!((status, sent), (200, repeats), "a page after {after}: {page}");
        let token = token_of(&page);
        let (status, headers, _, sent) = send(
            "POST",
            "/Login/login",
            old,
            &token,
            "username=john.doe&password=not-this",
        );
        assert_eq!((status, sent), (302, repeats), "a form after {after}");
        assert_eq!(header(&headers, "set-cookie"), None, "a form after {after}");
        let body = format!("username=john.doe&password={password}");
        let (status, headers, text, sent) = send("POST", "/rest/login", old, &token, &body);
        assert_eq!((status, sent), (200, repeats), "a sign-in after {after}: {text}");
        let cookie = merge_cookies(old, &headers);
        assert_ne!(cookie, old, "a sign-in after {after}: {headers:?}");
        assert_eq!(who(&cookie), 200, "a sign-in after {after}");
        (cookie, header(&headers, "x-csrf-token").expect("the session's token"))
    };

    let (_, headers, page, _) = send("GET", "/Login", "", "", "");
    let visitor = merge_cookies("", &headers);
    let sign_in = "username=john.doe&password=moqui";
    let (status, headers, text, _) = send("POST", "/Login/login", &visitor, &token_of(&page), sign_in);
    assert_eq!(status, 302, "{text}");
    assert_eq!(
        who(&merge_cookies(&visitor, &headers)),
        200,
        "with the cookie that was lost"
    );
    let (cookie, token) = goes_on("the sign-in", &visitor, "moqui", 1);

    // a new password signs the account out everywhere else, and this browser's session gets another id
    let password = "Harbour-quartz-62";
    let change = format!("oldPassword=moqui&newPassword={password}&newPasswordVerify={password}&username=john.doe");
    let (_, headers, text, _) = send("POST", "/Login/changePassword", &cookie, &token, &change);
    let lost = merge_cookies(&cookie, &headers);
    assert_ne!(lost, cookie, "{text}");
    assert_eq!(who(&lost), 200, "with the cookie that was lost");
    goes_on("signing out everywhere", &cookie, password, 0);
}

/// The session token in a page's form.
fn token_of(page: &str) -> String {
    page.split("name=\"moquiSessionToken\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the session token in the form")
        .to_string()
}
