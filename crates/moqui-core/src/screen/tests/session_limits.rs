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

//! The limits of `session-config` over whole requests: whose sign-in ends a browser's session, and what its user is told.

use super::authc::{Flow, Session};
use super::{request, webroot};
use crate::context::ComponentInfo;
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
    assert_told_once(&flow, browser, "more browsers than an account may use at once");
}

/// A sign-in that is no page's makes no browser session, whoever sends it: neither a script servlet's, as the PASS
/// authority's (mr-mantle `script/PassApi.js`), by which a site on another server signs its visitor in and keeps the cookie,
/// nor a REST resource's. They end no browser's session, and a browser's sign-in ends none of theirs.
#[test]
fn a_sign_in_that_is_no_pages_is_no_browsers() {
    let dir = std::env::temp_dir().join(format!("moqui-session-limits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let servlet = dir.join("Site.js");
    std::fs::write(
        &servlet,
        "({ service(request, response) { response.write(String(ec.user.loginUser('ada', 'Secret1!'))) } })",
    )
    .unwrap();
    let rest = dir.join("site.rest.xml");
    std::fs::write(
        &rest,
        r#"<resource name="site" require-authentication="anonymous-all"><method type="post">
            <service name="org.moqui.impl.UserServices.login#UserAccount"/></method></resource>"#,
    )
    .unwrap();
    let flow = Flow::open_with(&format!(
        r#"<moqui-conf><webapp-list><webapp name="webroot"><session-config timeout="60" max-per-user="1"/>
            <servlet name="MoquiServlet" class="org.moqui.impl.webapp.MoquiServlet"><url-pattern>/*</url-pattern></servlet>
            <servlet name="Site" location="{}"><url-pattern>/site/*</url-pattern></servlet>
        </webapp></webapp-list></moqui-conf>"#,
        servlet.display()
    ));
    crate::service::install_rest(&flow.factory, &[rest]);
    flow.user("ada", "ada@example.com");
    let sign_in = |path: &str| {
        let mut session = Session::default();
        let response = flow.post(path, CREDENTIALS, &mut session);
        assert_eq!(response.status, 200, "{path}: {}", response.body_text());
        session
    };
    let browser = sign_in("/rest/login");
    let sites = ["/site/session", "/rest/s1/site"].map(|path| {
        let site = sign_in(path);
        assert_eq!(flow.signed_in(&site), "ada", "{path}");
        assert_eq!(flow.signed_in(&browser), "ada", "{path} ended a browser's");
        site
    });
    let second = sign_in("/rest/login");
    assert_eq!(flow.signed_in(&browser), "");
    for signed_in in sites.iter().chain([&second]) {
        assert_eq!(flow.signed_in(signed_in), "ada");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The browser of `ended` goes on with its cookie: the first answer, to a page's own fetch, gives it another session, whose
/// sign-in page says why the last one ended, and says it once.
fn assert_told_once(flow: &Flow, mut ended: Session, why: &str) {
    // the sign-in page's own header, footer and messages
    let mut components = flow.factory.components().as_ref().clone();
    components.push(ComponentInfo {
        name: "webroot".to_string(),
        version: String::new(),
        location: webroot().ancestors().nth(2).unwrap().to_path_buf(),
        depends_on: Vec::new(),
        purposes: Vec::new(),
    });
    flow.factory.replace_components(components);
    let send = |path: &str, session: &mut Session| {
        let mut sent = request("GET", path);
        sent.session_cookie = session.cookie.clone();
        let answer = serve_at(&flow.factory, sent, &webroot().to_string_lossy());
        session.follow(&answer);
        (answer.status, answer.body_text())
    };
    assert_eq!(send("/ReAuth/check", &mut ended).0, 401);
    let (status, page) = send("/Login", &mut ended);
    assert_eq!(status, 200, "{page}");
    assert!(page.contains(why), "{page}");
    let (_, page) = send("/Login", &mut ended);
    assert!(!page.contains("You were signed out"), "{page}");
    let (_, page) = send("/Login", &mut Session::default());
    assert!(!page.contains("You were signed out"), "{page}");
}

/// ASVS 7.3.2: at `session-config@absolute-hours` after its sign-in the browser's session is over, and its user is told.
#[test]
fn a_user_whose_sign_in_ran_out_is_told_on_the_sign_in_page() {
    let flow = Flow::open_with(
        r#"<moqui-conf><webapp-list><webapp name="webroot"><session-config timeout="60" absolute-hours="0.0001"/></webapp></webapp-list></moqui-conf>"#,
    );
    flow.user("ada", "ada@example.com");
    let mut tab = Session::default();
    assert_eq!(flow.post("/rest/login", CREDENTIALS, &mut tab).status, 200);
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert_told_once(&flow, tab, "a sign-in lasts a limited time here");
}
