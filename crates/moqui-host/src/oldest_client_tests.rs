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

use axum::routing::any;
use axum::Router;
use tower::ServiceExt;

use super::*;

/// The status, the oldest version and the text of a request of `agent` to a server whose setting is `setting`.
async fn asked(setting: &'static str, agent: Option<&str>, path: &str) -> (u16, Option<String>, String) {
    let setting: Setting = Arc::new(move || setting.to_string());
    let app = Router::new()
        .route("/{*rest}", any(|| async { "served" }))
        .layer(axum::middleware::from_fn_with_state(setting, refuse_older));
    let mut request = Request::builder().uri(path);
    if let Some(agent) = agent {
        request = request.header("User-Agent", agent);
    }
    let answer = app.oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
    let status = answer.status().as_u16();
    let oldest = answer
        .headers()
        .get(OLDEST_CLIENT_HEADER)
        .map(|value| value.to_str().unwrap().to_string());
    let body = axum::body::to_bytes(answer.into_body(), 10_000).await.unwrap();
    (status, oldest, String::from_utf8_lossy(&body).into_owned())
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-CODE-2 (docs/security/proofs/clients/README.md), the server's half: an app
/// older than `client-pages@oldest-client` is refused on every path, its sign-in's among them, and told to update; it may
/// still sign out. As shipped, with no version set, no app is refused.
#[tokio::test]
async fn an_app_older_than_the_setting_is_refused_and_told_to_update() {
    let old = Some("moqui-client/0.1.0");
    for path in [
        "/rest/login",
        "/sso/appToken",
        "/qapps/clientConfig",
        "/notws",
        "/apps/x",
    ] {
        let (status, oldest, text) = asked("0.2.0", old, path).await;
        assert_eq!((status, oldest.as_deref()), (426, Some("0.2.0")), "{path}");
        assert!(text.contains("update the app"), "{path}: {text}");
        assert_eq!(
            asked("", old, path).await.0,
            200,
            "{path}: as shipped no app is refused"
        );
    }
    assert_eq!(
        asked("0.2.0", old, "/rest/logout").await.0,
        200,
        "an old app may sign out"
    );
    // versions are compared as versions, not as text
    assert_eq!(asked("0.9.0", Some("moqui-client/0.10.0"), "/apps/x").await.0, 200);
    assert_eq!(asked("0.2.0", Some("moqui-client/0.2.0"), "/apps/x").await.0, 200);
    assert_eq!(
        asked("0.2.0", Some("moqui-client/0.2.0-beta.1"), "/apps/x").await.0,
        426
    );
}

/// The browser and what is no app of ours are never refused by it, nor is anyone by a setting that is no version.
#[tokio::test]
async fn only_an_app_that_says_its_version_is_compared() {
    for agent in [
        None,
        Some("Mozilla/5.0"),
        Some("moqui-client/x"),
        Some("curl/8.0 moqui-client/0.1.0"),
    ] {
        assert_eq!(asked("0.2.0", agent, "/apps/x").await.0, 200, "{agent:?}");
    }
    assert_eq!(asked("newest", Some("moqui-client/0.1.0"), "/apps/x").await.0, 200);
}
