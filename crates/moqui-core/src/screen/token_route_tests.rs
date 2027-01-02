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

fn route(name: &str) -> TokenRoute {
    TokenRoute {
        name: name.to_string(),
        screen_location: format!("component://test/{name}.xml"),
        token_service: "test.check#Token".to_string(),
        title: None,
        post_transition: None,
    }
}

fn redaction_of<const N: usize>(routes: [TokenRoute; N]) -> Redaction {
    Redaction {
        routes: routes.to_vec(),
        paths: Vec::new(),
    }
}

/// SEC-PSF-03: a component's token path (PASS's held mail, held report and preview links) loses its token wherever the
/// server records a path or URL, at the root or under a mount as the pattern says; a shorter segment (an operation's
/// name, `held-mail/claim`) and a path the pattern does not name are kept.
#[test]
fn a_token_paths_token_is_redacted_from_a_recorded_path_or_url() {
    let patterns = ["/preview/{token}", "/**/held-mail/{token}", "/**/-/held-report/{token}"];
    let redaction = Redaction {
        routes: vec![route("i")],
        paths: patterns
            .iter()
            .map(|pattern| TokenPath::parse(pattern).unwrap())
            .collect(),
    };
    let url = |text: &str| redact_url(&redaction, text).into_owned();
    assert_eq!(url("/preview/Prev.iew~Token_01-x"), "/preview/:token");
    assert_eq!(
        url("/preview/PreviewToken01/asset/a.css?v=1"),
        "/preview/:token/asset/a.css?v=1"
    );
    assert_eq!(
        url("/shop/preview/PreviewToken01"),
        "/shop/preview/PreviewToken01",
        "/preview is at the root only"
    );
    assert_eq!(url("/held-mail/HeldMailToken01"), "/held-mail/:token");
    assert_eq!(
        url("/forum/held-mail/HeldMailToken01/claim"),
        "/forum/held-mail/:token/claim"
    );
    assert_eq!(
        url("https://pass.example.com/acme/-/forum/held-mail/HeldMailToken01#x"),
        "https://pass.example.com/acme/-/forum/held-mail/:token#x"
    );
    assert_eq!(
        url("/acme/tools/-/held-report/HeldReportToken01"),
        "/acme/tools/-/held-report/:token"
    );
    assert_eq!(
        url("/acme/held-report/HeldReportToken01"),
        "/acme/held-report/HeldReportToken01"
    );
    assert_eq!(url("/rest/s1/pass/held-mail/claim"), "/rest/s1/pass/held-mail/claim");
    assert_eq!(
        url("/i/abcDEF12345/held-mail/HeldMailToken01"),
        "/i/:token/held-mail/:token"
    );
    assert_eq!(url("/forum/held-mail"), "/forum/held-mail");
    let text = redact_text(
        &redaction,
        "GET /forum/held-mail/HeldMailToken01 from /preview/PreviewToken01",
    );
    assert_eq!(text, "GET /forum/held-mail/:token from /preview/:token");
    for bad in [
        "/preview/*",
        "preview/{token}",
        "/{token}",
        "/**/{token}",
        "/a/**/b/{token}",
        "/a//{token}",
    ] {
        assert_eq!(TokenPath::parse(bad), None, "{bad}");
    }
}

/// A token path with a `min-length` takes a short id out too, such as the six digits of a chat room (a meeting of mr-three), and
/// then each name in its place.
#[test]
fn a_token_paths_min_length_takes_a_short_id_out() {
    let mut path = TokenPath::parse("/**/qapps/venue/{token}").unwrap();
    let url = |path: &TokenPath, text: &str| {
        let redaction = Redaction {
            routes: Vec::new(),
            paths: vec![path.clone()],
        };
        redact_url(&redaction, text).into_owned()
    };
    assert_eq!(url(&path, "/qapps/venue/100234"), "/qapps/venue/100234");
    path.min_length = 1;
    assert_eq!(url(&path, "/qapps/venue/100234?x=1"), "/qapps/venue/:token?x=1");
    assert_eq!(
        url(&path, "/menuData/qapps/venue/100234"),
        "/menuData/qapps/venue/:token"
    );
    assert_eq!(
        url(&path, "https://town.example/qapps/venue/7"),
        "https://town.example/qapps/venue/:token"
    );
    for kept in [
        "/qapps/venue",
        "/qapps/venue/",
        "/qapps/venue?chatRoomId=100234",
        "/qapps/village/Town",
    ] {
        assert_eq!(url(&path, kept), kept);
    }
}

#[test]
fn a_path_under_a_route_is_the_shell_the_screen_in_a_mode_or_a_path_below() {
    let routes = [route("s"), route("u")];
    let at = |path: &str| match_path(&routes, path).map(|found| (found.route.name, found.token, found.target));
    assert_eq!(
        at("/s/abcDEF12_-"),
        Some(("s".into(), "abcDEF12_-".into(), RouteTarget::Shell))
    );
    assert_eq!(
        at("/s/abcDEF12/"),
        Some(("s".into(), "abcDEF12".into(), RouteTarget::Shell))
    );
    assert_eq!(
        at("/s/abcDEF12.qvue"),
        Some(("s".into(), "abcDEF12".into(), RouteTarget::Screen("qvue".into())))
    );
    assert_eq!(
        at("/u/abcDEF12/list/rows"),
        Some(("u".into(), "abcDEF12".into(), RouteTarget::Below("/list/rows".into())))
    );
    assert_eq!(at("/s/short"), None, "a token is at least 8 characters");
    assert_eq!(at("/s/bad*token!"), None);
    assert_eq!(at("/s/abcDEF12.html"), None, "only the qvt render modes");
    assert_eq!(at("/call/abcDEF12"), None, "not a configured route");
    assert_eq!(at("/s"), None);
    assert_eq!(at("/qapps/s/abcDEF12"), None);
}

#[test]
fn a_routes_token_is_redacted_from_a_recorded_path_or_url() {
    let routes = redaction_of([route("i"), route("u"), route("call")]);
    let path = |text: &str| redact_path(&routes, text);
    assert_eq!(path("/i/abcDEF12_-xyz").as_deref(), Some("/i/:token"));
    assert_eq!(path("/i/abcDEF12_-xyz/").as_deref(), Some("/i/:token/"));
    assert_eq!(path("/u/abcDEF12345/oneClick").as_deref(), Some("/u/:token/oneClick"));
    assert_eq!(path("/call/abcDEF12345.qvt").as_deref(), Some("/call/:token.qvt"));
    assert_eq!(path("/i/short"), None, "no token under 8 characters");
    assert_eq!(path("/i/abcDEF12*x"), None);
    assert_eq!(path("/s/abcDEF12345"), None, "not a configured route");
    assert_eq!(path("/apps/i/abcDEF12345"), None, "a route is at the root only");
    assert_eq!(path("/i"), None);
    let url = |text: &str| redact_url(&routes, text).into_owned();
    assert_eq!(url("/i/abcDEF12345/accept?x=1"), "/i/:token/accept?x=1");
    assert_eq!(
        url("https://staff.example.com/i/abcDEF12345/accept"),
        "https://staff.example.com/i/:token/accept"
    );
    assert_eq!(
        url("http://localhost:8080/call/abcDEF12345"),
        "http://localhost:8080/call/:token"
    );
    assert_eq!(
        url("https://example.com/apps/System"),
        "https://example.com/apps/System"
    );
    assert_eq!(url("https://example.com"), "https://example.com");
    assert_eq!(url("//staff.example.com/i/abcDEF12345"), "//staff.example.com/i/:token");
    assert_eq!(url("plain text"), "plain text");
    // a query value that is such a path or URL, encoded or not; the other values are kept byte for byte
    assert_eq!(
        url("/Login?a=1+2%2f&returnTo=%2Fi%2FabcDEF12345%2Faccept%3Fx%3D1&b=%zz#top"),
        "/Login?a=1+2%2f&returnTo=%2Fi%2F%3Atoken%2Faccept%3Fx%3D1&b=%zz#top"
    );
    assert_eq!(
        url("https://staff.example.com/Login?returnTo=/u/abcDEF12345"),
        "https://staff.example.com/Login?returnTo=/u/:token"
    );
    let kept = "/Login?returnTo=%2Fapps%2FSystem&next=%2Fi%2Fshort";
    assert_eq!(url(kept), kept);
    assert_eq!(redact_url(&Redaction::default(), "/i/abcDEF12345"), "/i/abcDEF12345");
}

#[test]
fn a_routes_token_is_redacted_within_text_and_json() {
    let routes = redaction_of([route("i"), route("tk")]);
    let text = |text: &str| redact_text(&routes, text).into_owned();
    assert_eq!(text("GET /i/abcDEF12345/accept"), "GET /i/:token/accept");
    assert_eq!(
        text("from (https://h.example.com/tk/abcDEF12345?x=1) and [/i/abcDEF12345]"),
        "from (https://h.example.com/tk/:token?x=1) and [/i/:token]"
    );
    assert_eq!(
        text("GET /apps/i/abcDEF12345"),
        "GET /apps/i/abcDEF12345",
        "not under a route"
    );
    assert_eq!(text("caf\u{e9} /i/abcDEF12345\n"), "caf\u{e9} /i/:token\n");
    assert!(matches!(
        redact_text(&routes, "no path here"),
        std::borrow::Cow::Borrowed(_)
    ));
    let mut json = serde_json::json!({
        "name": "GET /tk/abcDEF12345.qvt",
        "attributes": [{"key": "url.full", "value": {"stringValue": "https://h/i/abcDEF12345/factor"}}],
        "events": [{"type": 2, "data": {"attributes": {"href": "/tk/abcDEF12345/files"}}}, 4, null]
    });
    redact_json(&routes, &mut json);
    let shown = json.to_string();
    assert!(!shown.contains("abcDEF12345"), "{shown}");
    assert_eq!(
        json["attributes"][0]["value"]["stringValue"],
        "https://h/i/:token/factor"
    );
    assert_eq!(json["events"][0]["data"]["attributes"]["href"], "/tk/:token/files");
}

/// SEC-RTE-16: a token the route's service refuses is a failed credential, which the web protection counts against the
/// client; an accepted token and a failing service are not.
#[test]
fn a_refused_token_is_noted_as_a_failed_credential() {
    let path = std::env::temp_dir().join(format!("moqui-token-route-check-{}.xml", std::process::id()));
    std::fs::write(
        &path,
        r#"<services><service verb="check" noun="RouteToken">
                <in-parameters><parameter name="token"/><parameter name="routeName"/></in-parameters>
                <out-parameters><parameter name="valid" type="Boolean"/><parameter name="routeContext" type="Map"/></out-parameters>
                <actions><script>valid = token == 'GoodToken0000'; routeContext = {}</script></actions>
            </service></services>"#,
    )
    .unwrap();
    let ctx = crate::context::ExecutionContextFactory::test_context();
    ctx.factory().set_entity(crate::testing::open());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let found = |token: &str, service: &str| RouteMatch {
        route: TokenRoute {
            token_service: service.to_string(),
            ..route("tk")
        },
        token: token.to_string(),
        target: RouteTarget::Shell,
    };
    crate::web::take_auth_failure();

    assert!(check_token(&found("GoodToken0000", "check#RouteToken")).is_some());
    assert!(!crate::web::take_auth_failure(), "an accepted token is no failure");
    assert!(check_token(&found("WrongToken000", "check#RouteToken")).is_none());
    assert!(crate::web::take_auth_failure(), "a refused token counts");
    assert!(check_token(&found("WrongToken000", "no.such#Service")).is_none());
    assert!(
        !crate::web::take_auth_failure(),
        "a failing service is not the client's guess"
    );
    let _ = std::fs::remove_file(&path);
}
