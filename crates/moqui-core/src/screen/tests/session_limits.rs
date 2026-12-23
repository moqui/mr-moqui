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

//! `session-config@max-per-user` over whole requests: whose sign-in ends a browser's session.

use super::authc::{Flow, Session};
use super::{request, webroot};
use crate::screen::serve_at;

const CREDENTIALS: &str = "username=ada&password=Secret1%21";

/// ASVS 7.1.2: with one browser session an account, the second browser's sign-in ends the first's. An installed app's
/// sign-in, which takes a device key, and a program's password with a request end none and are not counted.
#[test]
fn only_another_browsers_sign_in_ends_a_browsers_session() {
    let flow = Flow::open_with(
        r#"<moqui-conf><webapp-list><webapp name="webroot"><session-config timeout="60" max-per-user="1"/></webapp></webapp-list></moqui-conf>"#,
    );
    flow.user("ada", "ada@example.com");
    let sign_in = |body: &str| {
        let mut session = Session::default();
        let response = flow.post("/rest/login", body, &mut session);
        assert_eq!(response.status, 200, "{}", response.body_text());
        (session, response.body_text())
    };
    let (browser, _) = sign_in(CREDENTIALS);
    let (_, text) = sign_in(&format!("{CREDENTIALS}&createLoginKey=true&deviceName=Phone"));
    assert!(text.contains("loginKey"), "{text}");
    assert_eq!(flow.signed_in(&browser), "ada", "an app is a device");
    let mut program = request("GET", "/ReAuth/check");
    program.set_header("Authorization", "Basic YWRhOlNlY3JldDEh");
    let answer = serve_at(&flow.factory, program, &webroot().to_string_lossy());
    assert_eq!(answer.status, 200, "{}", answer.body_text());
    assert_eq!(flow.signed_in(&browser), "ada", "a program holds no session");
    let (second, _) = sign_in(CREDENTIALS);
    assert_eq!(flow.signed_in(&browser), "");
    assert_eq!(flow.signed_in(&second), "ada");
}
