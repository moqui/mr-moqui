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
    let upload = post("/ReAuth/check", &format!("text={}", "x".repeat(4000)));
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
