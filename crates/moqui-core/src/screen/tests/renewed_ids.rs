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

//! What becomes of a request with the id its session had before a re-authentication or a sign-in: one that began before is
//! served in the session, one that comes late is refused alone, and neither takes the browser's new cookie from it.

use super::authc::{Flow, Session};
use super::{header_value, request, webroot};
use crate::screen::serve_at;
use crate::user::session::pass_time_for_renewed;
use crate::web::{WebRequest, WebResponse};

const CREDENTIALS: &str = "username=ada&password=Secret1%21";
const PASSWORD: &str = "password=Secret1%21";
/// Past the half minute in which a request is sent round again.
const LATER: i64 = 33_000;

fn signed_in(flow: &Flow) -> Session {
    let mut tab = Session::default();
    assert_eq!(flow.post("/rest/login", CREDENTIALS, &mut tab).status, 200);
    tab
}

/// A request of `path` as `tab` sends it now, which [`serve`] answers when its body is there.
fn sent(path: &str, tab: &Session) -> WebRequest {
    let mut sent = request("GET", path);
    sent.session_cookie = tab.cookie.clone();
    // the clock counts milliseconds, and what follows is after this
    std::thread::sleep(std::time::Duration::from_millis(3));
    sent
}

fn serve(flow: &Flow, request: WebRequest) -> WebResponse {
    serve_at(&flow.factory, request, &webroot().to_string_lossy())
}

/// The status, whether the answer sets a session cookie, and its body.
fn answer(flow: &Flow, request: WebRequest) -> (u16, bool, String) {
    let response = serve(flow, request);
    let cookies = response
        .headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("set-cookie") && value.starts_with("moqui.session="));
    (response.status, cookies, response.body_text())
}

/// The re-authentication of `tab`, whose new cookie it takes.
fn reauthenticate(flow: &Flow, tab: &mut Session) {
    let response = flow.post("/ReAuth/password", PASSWORD, tab);
    assert!(
        response.body_text().contains("\"reauthenticated\" : true"),
        "{}",
        response.body_text()
    );
}

/// ASVS 7.2.4, what the new id costs: a request whose head came before the re-authentication is the session's however long
/// its body took, with none of the recent sign-in, which a copied cookie would have too; one with the old id that comes
/// after is sent round again, and past the half minute refused; none of them sets a cookie, so the browser stays signed in.
#[test]
fn a_request_from_before_a_reauthentication_is_served_and_a_late_one_costs_only_itself() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let mut tab = signed_in(&flow);
    let before = tab.clone();
    let slow = sent("/ReAuth/check", &before);
    let slower = slow.clone();
    reauthenticate(&flow, &mut tab);
    assert_ne!(tab.cookie, before.cookie);
    let (status, cookie, text) = answer(&flow, sent("/ReAuth/check", &tab));
    assert_eq!((status, cookie), (200, false), "{text}");
    assert!(text.contains("\"recent\" : true"), "{text}");

    let (status, cookie, text) = answer(&flow, slow);
    assert_eq!((status, cookie), (200, false), "{text}");
    assert!(text.contains("\"recent\" : false"), "{text}");
    let again = serve(&flow, sent("/ReAuth/check", &before));
    assert_eq!(again.status, 307);
    assert_eq!(header_value(&again, "Location").as_deref(), Some("/ReAuth/check"));
    assert_eq!(header_value(&again, "Set-Cookie"), None);

    pass_time_for_renewed(&flow.factory, LATER);
    let slower = WebRequest {
        arrived_at: slower.arrived_at - LATER,
        ..slower
    };
    let (status, cookie, text) = answer(&flow, slower);
    assert_eq!((status, cookie), (200, false), "{text}");
    for path in ["/ReAuth/check", "/Login", "/no/such/page"] {
        let response = serve(&flow, sent(path, &before));
        assert_eq!(header_value(&response, "Set-Cookie"), None, "{path}");
        assert_eq!(header_value(&response, "X-CSRF-Token"), None, "{path}");
    }
    assert_eq!(answer(&flow, sent("/ReAuth/check", &before)).0, 401);
    assert_eq!(answer(&flow, sent("/ReAuth/check", &tab)).0, 200, "still signed in");
}

/// The same at a password sign-in, whose session had another id before it: nothing that has that one is ever served in the
/// new session (it may have been planted), and no answer to it takes the sign-in's cookie from the browser.
#[test]
fn a_request_from_before_a_sign_in_never_takes_its_cookie_nor_its_session() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let mut tab = Session::default();
    tab.follow(&serve(&flow, request("GET", "/rest/login")));
    let before = tab.clone();
    assert!(before.cookie.is_some());
    let slow = sent("/ReAuth/check", &before);
    assert_eq!(flow.post("/rest/login", CREDENTIALS, &mut tab).status, 200);
    assert_ne!(tab.cookie, before.cookie);
    let slower = WebRequest {
        path: "/ReAuth/sendCode".to_string(),
        ..slow.clone()
    };
    for late in [slow.clone(), sent("/ReAuth/check?n=1", &before)] {
        let (status, cookie, text) = answer(&flow, late.clone());
        assert_eq!((status, cookie), (307, false), "{text}");
        // the repeat of a client that has no other cookie: a visitor's, not sent round for ever
        let repeat = WebRequest {
            arrived_at: sent("/", &before).arrived_at,
            ..late
        };
        let (status, cookie, text) = answer(&flow, repeat);
        assert_eq!((status, cookie), (401, false), "{text}");
    }
    pass_time_for_renewed(&flow.factory, LATER);
    let (status, cookie, text) = answer(&flow, sent("/ReAuth/check", &before));
    assert_eq!((status, cookie), (401, false), "{text}");
    let slower = WebRequest {
        arrived_at: slower.arrived_at - LATER,
        ..slower
    };
    assert_eq!(
        answer(&flow, slower).0,
        307,
        "sent again, with the cookie the browser has now"
    );
    assert_eq!(answer(&flow, sent("/ReAuth/check", &tab)).0, 200, "still signed in");
}

/// A browser that never got the new cookie goes on with the old one for half a minute; then it is signed out, and signs in
/// again with the old cookie still there, whose answers else set none.
#[test]
fn a_browser_that_never_got_its_new_cookie_signs_in_again() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let mut tab = signed_in(&flow);
    reauthenticate(&flow, &mut tab.clone());
    assert_eq!(answer(&flow, sent("/ReAuth/check", &tab)).0, 200);
    pass_time_for_renewed(&flow.factory, LATER);
    let (status, cookie, text) = answer(&flow, sent("/ReAuth/check", &tab));
    assert_eq!((status, cookie), (401, false), "{text}");
    let old = tab.cookie.clone();
    assert_eq!(flow.post("/rest/login", CREDENTIALS, &mut tab).status, 200);
    assert_ne!(tab.cookie, old);
    assert_eq!(answer(&flow, sent("/ReAuth/check", &tab)).0, 200);
    assert_eq!(flow.signed_in(&tab), "ada");
}
