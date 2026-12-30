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

//! The webapp's script servlets, filters and listeners and its lifecycle actions, through a whole request
//! (`web/servlet.rs`, `script/runtime/web_host.rs`, docs/interfaces/Web-Scripts.md).

use std::path::{Path, PathBuf};

use super::{basic, header_value, request, webroot, World};
use crate::screen::serve_at;

/// A directory of scripts for one test, removed when it drops.
struct Scripts(PathBuf);

impl Scripts {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-servlets-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scripts {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn conf(webapp: &str) -> String {
    format!(
        r#"<moqui-conf><webapp-list><webapp name="webroot">
            <servlet name="MoquiServlet" class="org.moqui.impl.webapp.MoquiServlet"><url-pattern>/*</url-pattern></servlet>
            {webapp}</webapp></webapp-list></moqui-conf>"#
    )
}

fn cached(world: &World, name: &str) -> String {
    let context = world.factory.new_context();
    let _entered = context.enter();
    crate::script::eval_value(&format!("ec.cache.getCache('test.servlets').get('{name}') ?? ''"))
        .map(|value| moqui_lib::object::to_plain_string(&value))
        .unwrap()
}

#[test]
fn a_script_servlet_answers_its_paths_through_its_filters() {
    let scripts = Scripts::new("servlet");
    let servlet = scripts.write(
        "Hello.js",
        r#"({
            doGet(request, response, config) {
                response.setStatus(201)
                response.setHeader("X-Greeting", config.getInitParameter("greeting"))
                response.setContentType("text/plain")
                response.write([request.servletPath, request.pathInfo, request.getParameter("q"), request.getHeader("X-Test"),
                    request.getAttribute("seen"), request.getRequestURL()].join("|"))
            },
            doPut(request, response) { response.write("put " + request.bodyText()) },
        })"#,
    );
    let filter = scripts.write(
        "Mark.js",
        r#"({ doFilter(request, response, chain) {
            request.setAttribute("seen", "marked")
            response.addHeader("X-Order", "mark")
            chain.doFilter(request, response)
            response.setHeader("X-After", String(response.getStatus()))
        } })"#,
    );
    let stop = scripts.write(
        "Stop.js",
        r#"({ doFilter(request, response) { response.setStatus(403); response.write("stopped") } })"#,
    );
    let world = World::open_in_framework(&conf(&format!(
        r#"<filter name="Mark" location="{filter}"><url-pattern>/hello/*</url-pattern></filter>
        <filter name="Stop" location="{stop}" priority="1"><url-pattern>/hello/stop</url-pattern></filter>
        <servlet name="Hello" location="{servlet}"><init-param name="greeting" value="hi"/>
            <url-pattern>/hello/*</url-pattern></servlet>"#
    )));
    let root = webroot().to_string_lossy().into_owned();

    let mut get = request("GET", "/hello/there");
    get.query.push(("q".to_string(), "one".to_string()));
    get.raw_query = Some("q=one".to_string());
    get.set_header("x-test", "yes");
    get.set_header("host", "erp.example:8080");
    let response = serve_at(&world.factory, get, &root);
    assert_eq!(response.status, 201, "{}", response.body_text());
    assert_eq!(
        response.body_text(),
        "/hello|/there|one|yes|marked|http://erp.example:8080/hello/there"
    );
    assert_eq!(header_value(&response, "X-Greeting").as_deref(), Some("hi"));
    assert_eq!(header_value(&response, "X-Order").as_deref(), Some("mark"));
    assert_eq!(header_value(&response, "X-After").as_deref(), Some("201"));
    // the conf's screen-render headers still go on every response
    assert_eq!(
        header_value(&response, "X-Content-Type-Options").as_deref(),
        Some("nosniff")
    );

    let mut put = request("PUT", "/hello");
    put.set_header("content-type", "text/plain");
    put.body = b"some text".to_vec();
    let response = serve_at(&world.factory, put, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert_eq!(response.body_text(), "put some text");

    let response = serve_at(&world.factory, request("POST", "/hello/x"), &root);
    assert_eq!(response.status, 405, "{}", response.body_text());

    let response = serve_at(&world.factory, request("GET", "/hello/stop"), &root);
    assert_eq!(response.status, 403);
    assert_eq!(response.body_text(), "stopped", "the servlet never ran");
    assert_eq!(header_value(&response, "X-Order"), None, "a later filter never ran");

    // the screens are the MoquiServlet's still: an anonymous visit to the root goes to Login
    let response = serve_at(&world.factory, request("GET", "/"), &root);
    assert_eq!(response.status, 302, "{}", response.body_text());
}

#[test]
fn a_filter_wraps_the_screens_and_a_servlet_error_is_its_requests_only() {
    let scripts = Scripts::new("wrap");
    let filter = scripts.write(
        "Wrap.js",
        r#"({ doFilter(request, response, chain) { chain.doFilter(); response.setHeader("X-Wrapped", "yes") } })"#,
    );
    let broken = scripts.write("Broken.js", r#"({ doGet() { throw new Error("broken servlet") } })"#);
    let not_object = scripts.write("Plain.js", r#"const x = 1"#);
    let world = World::open_in_framework(&conf(&format!(
        r#"<filter name="Wrap" location="{filter}"><url-pattern>/*</url-pattern></filter>
        <servlet name="Broken" location="{broken}"><url-pattern>/broken</url-pattern></servlet>
        <servlet name="Plain" location="{not_object}"><url-pattern>/plain</url-pattern></servlet>
        <servlet name="Java" class="com.example.NotHere"><url-pattern>/java/*</url-pattern></servlet>"#
    )));
    let root = webroot().to_string_lossy().into_owned();
    let response = serve_at(&world.factory, request("GET", "/"), &root);
    assert_eq!(response.status, 302, "{}", response.body_text());
    assert_eq!(header_value(&response, "Location").as_deref(), Some("/Login"));
    assert_eq!(header_value(&response, "X-Wrapped").as_deref(), Some("yes"));

    let response = serve_at(&world.factory, request("GET", "/broken"), &root);
    assert_eq!(response.status, 500);
    assert!(
        response.body_text().contains("broken servlet"),
        "{}",
        response.body_text()
    );
    let response = serve_at(&world.factory, request("GET", "/plain"), &root);
    assert_eq!(response.status, 500);
    assert!(
        response.body_text().contains("handler object"),
        "{}",
        response.body_text()
    );
}

/// A chain of two script filters and a script servlet: `chain.doFilter()` lends the engine to the next filter and the
/// servlet, each a run nested in the filter's (`script/oxide/web.rs`). The filters
/// run in order around the servlet and see what it set when the chain comes back; a servlet's error is its request's
/// 500, which the filters see as the status when the chain comes back.
#[test]
fn a_filter_chain_runs_around_its_servlet() {
    let scripts = Scripts::new("chain");
    let outer = scripts.write(
        "Outer.js",
        r#"({ doFilter(request, response, chain) {
            request.setAttribute("order", "outer")
            chain.doFilter(request, response)
            response.setHeader("X-Outer-After", String(response.getStatus()))
        } })"#,
    );
    let inner = scripts.write(
        "Inner.js",
        r#"({ doFilter(request, response, chain) {
            request.setAttribute("order", request.getAttribute("order") + ",inner")
            chain.doFilter()
            response.setHeader("X-Inner-After", String(response.getStatus()))
        } })"#,
    );
    let servlet = scripts.write(
        "End.js",
        r#"({ doGet(request, response) {
            if (request.pathInfo === "/fail") throw new Error("servlet failed")
            response.setStatus(202)
            response.write(request.getAttribute("order") + ",servlet")
        } })"#,
    );
    let world = World::open_in_framework(&conf(&format!(
        r#"<filter name="Outer" location="{outer}" priority="1"><url-pattern>/chain/*</url-pattern></filter>
        <filter name="Inner" location="{inner}" priority="2"><url-pattern>/chain/*</url-pattern></filter>
        <servlet name="End" location="{servlet}"><url-pattern>/chain/*</url-pattern></servlet>"#
    )));
    let root = webroot().to_string_lossy().into_owned();
    {
        let response = serve_at(&world.factory, request("GET", "/chain/ok"), &root);
        assert_eq!(response.status, 202, "{}", response.body_text());
        assert_eq!(response.body_text(), "outer,inner,servlet");
        assert_eq!(header_value(&response, "X-Inner-After").as_deref(), Some("202"));
        assert_eq!(header_value(&response, "X-Outer-After").as_deref(), Some("202"));

        let response = serve_at(&world.factory, request("GET", "/chain/fail"), &root);
        assert_eq!(response.status, 500, "{}", response.body_text());
        assert!(
            response.body_text().contains("servlet failed"),
            "{}",
            response.body_text()
        );
        assert_eq!(header_value(&response, "X-Inner-After").as_deref(), Some("500"));
        assert_eq!(header_value(&response, "X-Outer-After").as_deref(), Some("500"));
    }
}

/// With https on, a script servlet and a filter answer over https; over plain http what a browser asks for goes to https,
/// anything else is refused before a script runs, and a request from this machine is served (SEC-RTE-207).
#[test]
fn a_script_servlet_and_a_filter_are_served_over_https_only_when_it_is_on() {
    let scripts = Scripts::new("https");
    let servlet = scripts.write(
        "Track.js",
        r#"({ service(request, response) { response.write("tracked " + request.pathInfo) } })"#,
    );
    let filter = scripts.write(
        "Api.js",
        r#"({ doFilter(request, response) { response.write("api") } })"#,
    );
    let conf = conf(&format!(
        r#"<filter name="Api" location="{filter}"><url-pattern>/api/x/*</url-pattern></filter>
        <servlet name="Track" location="{servlet}"><url-pattern>/track/*</url-pattern></servlet>"#
    ))
    .replace(
        r#"<webapp name="webroot">"#,
        r#"<webapp name="webroot" https-enabled="true" https-host="erp.example" https-port="">"#,
    );
    let world = World::open_in_framework(&conf);
    let root = webroot().to_string_lossy().into_owned();
    let from = |method: &str, path: &str, peer: &str| {
        let mut request = request(method, path);
        request.peer_ip = peer.to_string();
        request
    };

    let mut link = from("GET", "/track/site/code", "203.0.113.5");
    link.raw_query = Some("token=a%20b&to=2&empty=&to=1".to_string());
    let page = serve_at(&world.factory, link, &root);
    assert_eq!(page.status, 302, "{}", page.body_text());
    assert_eq!(
        header_value(&page, "Location").as_deref(),
        Some("https://erp.example/track/site/code?token=a%20b&to=2&empty=&to=1")
    );
    assert_eq!(header_value(&page, "Set-Cookie"), None);
    for (method, path) in [
        ("POST", "/track/site/code"),
        ("POST", "/api/x/1"),
        ("DELETE", "/api/x/1"),
    ] {
        let refused = serve_at(&world.factory, from(method, path, "203.0.113.5"), &root);
        assert_eq!(refused.status, 403, "{method} {path}: {}", refused.body_text());
        assert!(refused.body_text().contains("https only"), "{}", refused.body_text());
    }
    let mut keyed = from("GET", "/api/x/1", "203.0.113.5");
    keyed.set_header("x-pass-client-secret", "front");
    assert_eq!(serve_at(&world.factory, keyed, &root).status, 403);

    for peer in ["127.0.0.1", "::1"] {
        let here = serve_at(&world.factory, from("POST", "/api/x/1", peer), &root);
        assert_eq!((here.status, here.body_text().as_str()), (200, "api"), "{peer}");
    }
    // a request through a proxy on this machine is its client's, not this machine's
    let mut proxied = from("POST", "/api/x/1", "127.0.0.1");
    proxied.set_header("x-forwarded-for", "203.0.113.5");
    assert_eq!(serve_at(&world.factory, proxied, &root).status, 403);
    let mut secure = from("POST", "/api/x/1", "203.0.113.5");
    secure.https = true;
    let secure = serve_at(&world.factory, secure, &root);
    assert_eq!((secure.status, secure.body_text().as_str()), (200, "api"));
}

/// A webapp lifecycle element's actions hold the scope a service call holds (SEC-RTE-92): a `before-request` that
/// disables authorization and entity ECA rules and never enables them leaves the request checked.
#[test]
fn a_lifecycle_actions_toggles_end_with_them() {
    let scripts = Scripts::new("lifecycle-authz");
    let state = scripts.write(
        "State.js",
        r#"({ doGet(request, response) {
            response.write("authz " + ec.artifactExecution.authzDisabled() + " eca " + ec.artifactExecution.entityEcaDisabled())
        } })"#,
    );
    let world = World::open_in_framework(&conf(&format!(
        r#"<servlet name="State" location="{state}"><url-pattern>/state</url-pattern></servlet>
        <before-request><actions><script>
            ec.artifactExecution.disableAuthz(); ec.artifactExecution.disableEntityEca(); ec.artifactExecution.disableTarpit()
        </script></actions></before-request>"#
    )));
    let root = webroot().to_string_lossy().into_owned();
    let response = serve_at(&world.factory, request("GET", "/state"), &root);
    assert_eq!(
        response.body_text(),
        "authz false eca false",
        "{}",
        response.body_text()
    );
}

#[test]
fn the_lifecycle_actions_and_listeners_run_at_their_points() {
    let scripts = Scripts::new("lifecycle");
    let listener = scripts.write(
        "Listen.js",
        r#"const cache = () => ec.cache.getCache('test.servlets')
        ;({
            requestInitialized(event) { cache().put('initialized', (cache().get('initialized') ?? 0) + 1) },
            requestDestroyed(event) { cache().put('destroyed', event.type) },
            sessionCreated(event) { cache().put('session', event.sessionId ? 'created' : 'no id') },
        })"#,
    );
    let ping = scripts.write(
        "Ping.js",
        r#"({ doGet(request, response) {
            if (request.getParameter("out")) ec.user.logoutUser()
            response.write("pong")
        } })"#,
    );
    let world = World::open_in_framework(&conf(&format!(
        r#"<listener location="{listener}"/>
        <servlet name="Ping" location="{ping}"><url-pattern>/ping</url-pattern></servlet>
        <before-request><actions><script>
            if (ec.web.requestParameters.fail === 'before') throw new Error('refused before the request')
            ec.web.response.setHeader('X-Before', ec.web.request.getRequestURI())
        </script></actions></before-request>
        <after-request><actions><script>
            ec.cache.getCache('test.servlets').put('after', ec.web.request.getRequestURI())
            if (ec.web.requestParameters.fail === 'after') throw new Error('after the request')
        </script></actions></after-request>
        <after-login><actions><script>ec.cache.getCache('test.servlets').put('login', ec.user.username)</script></actions></after-login>
        <before-logout><actions><script>ec.cache.getCache('test.servlets').put('logout', ec.user.username)</script></actions></before-logout>
        <first-hit-in-visit><actions><script>ec.cache.getCache('test.servlets').put('visit', ec.user.visitId ?? 'none')</script></actions></first-hit-in-visit>"#
    )));
    world.user("ann", None);
    let root = webroot().to_string_lossy().into_owned();

    let response = serve_at(&world.factory, request("GET", "/"), &root);
    assert_eq!(response.status, 302, "{}", response.body_text());
    assert_eq!(header_value(&response, "X-Before").as_deref(), Some("/"));
    assert_eq!(cached(&world, "after"), "/");
    assert_eq!(cached(&world, "initialized"), "1");
    assert_eq!(cached(&world, "destroyed"), "requestDestroyed");
    assert_eq!(cached(&world, "session"), "created");

    let mut failing = request("GET", "/Login");
    failing.query.push(("fail".to_string(), "before".to_string()));
    let response = serve_at(&world.factory, failing, &root);
    assert_eq!(response.status, 500, "a before-request failure fails the request");
    assert_eq!(
        cached(&world, "after"),
        "/Login",
        "after-request runs however the request ended"
    );

    let mut after = request("GET", "/");
    after.query.push(("fail".to_string(), "after".to_string()));
    let response = serve_at(&world.factory, after, &root);
    assert_eq!(response.status, 302, "an after-request failure is only logged");

    let mut login = request("GET", "/ping");
    login.set_header("authorization", basic("ann"));
    let response = serve_at(&world.factory, login, &root);
    assert_eq!(response.body_text(), "pong");
    assert_eq!(cached(&world, "login"), "ann");
    // the sign in starts the visit a request with no cookie put off
    assert!(!cached(&world, "visit").is_empty(), "first-hit-in-visit ran");

    let mut logout = request("GET", "/ping");
    logout.query.push(("out".to_string(), "Y".to_string()));
    logout.set_header("authorization", basic("ann"));
    let response = serve_at(&world.factory, logout, &root);
    assert_eq!(response.body_text(), "pong");
    assert_eq!(
        cached(&world, "logout"),
        "ann",
        "before-logout runs while the user is there"
    );
    drop(scripts);
}

#[test]
fn the_shipped_auth_filter_wants_a_user_with_the_permission() {
    let scripts = Scripts::new("auth");
    let servlet = scripts.write("Ok.js", r#"({ service(request, response) { response.write("in") } })"#);
    let world = World::open_in_framework(&conf(&format!(
        r#"<filter name="Auth" class="org.moqui.impl.webapp.MoquiAuthFilter">
            <init-param name="permission" value="SearchRemote"/><url-pattern>/search/*</url-pattern></filter>
        <servlet name="Ok" location="{servlet}"><url-pattern>/search/*</url-pattern></servlet>"#
    )));
    world.user("ann", None);
    world.user("root", Some("ADMIN"));
    let mut permission = world.facade.make_value("moqui.security.UserPermission").unwrap();
    permission.set("userPermissionId", moqui_lib::object::Value::string("SearchRemote"));
    permission.create(&world.facade).unwrap();
    let mut grant = world.facade.make_value("moqui.security.UserGroupPermission").unwrap();
    grant.set("userGroupId", moqui_lib::object::Value::string("ADMIN"));
    grant.set("userPermissionId", moqui_lib::object::Value::string("SearchRemote"));
    grant.set("fromDate", super::stamp());
    grant.create(&world.facade).unwrap();
    let root = webroot().to_string_lossy().into_owned();

    let response = serve_at(&world.factory, request("GET", "/search/x"), &root);
    assert_eq!(response.status, 401, "{}", response.body_text());
    assert!(header_value(&response, "WWW-Authenticate").is_some_and(|value| value.starts_with("Basic")));
    let mut ann = request("GET", "/search/x");
    ann.set_header("authorization", basic("ann"));
    assert_eq!(serve_at(&world.factory, ann, &root).status, 403);
    let mut admin = request("GET", "/search/x");
    admin.set_header("authorization", basic("root"));
    let response = serve_at(&world.factory, admin, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert_eq!(response.body_text(), "in");
    assert!(scripts.path().exists());
}

/// A page marked `Cache-Control: public` for a visitor with no session gets no cookie and no session token, and keeps
/// no session (impl-shop F42); the same page for a visitor with a session still gets them.
#[test]
fn a_public_page_for_a_cookieless_visitor_sends_no_session() {
    let scripts = Scripts::new("public");
    let servlet = scripts.write(
        "Public.js",
        r#"({ doGet(request, response) {
            response.setHeader("Cache-Control", request.getParameter("cache") || "public, max-age=60")
            response.setHeader("ETag", '"v1"')
            response.setContentType("text/html")
            response.write("<p>catalog</p>")
        } })"#,
    );
    let world = World::open_in_framework(&conf(&format!(
        r#"<servlet name="Public" location="{servlet}"><url-pattern>/catalog/*</url-pattern></servlet>"#
    )));
    let root = webroot().to_string_lossy().into_owned();
    let sessions = |world: &World| {
        crate::user::session::flush_dirty(&world.factory).unwrap();
        world
            .facade
            .find("moqui.server.HttpSession")
            .unwrap()
            .list()
            .unwrap()
            .len()
    };
    let before = sessions(&world);
    for _ in 0..2 {
        let response = serve_at(&world.factory, request("GET", "/catalog/mugs"), &root);
        assert_eq!(response.status, 200, "{}", response.body_text());
        assert_eq!(response.body_text(), "<p>catalog</p>");
        assert_eq!(header_value(&response, "Set-Cookie"), None);
        assert_eq!(header_value(&response, "moquiSessionToken"), None);
        assert_eq!(
            header_value(&response, "Cache-Control").as_deref(),
            Some("public, max-age=60")
        );
    }
    assert_eq!(sessions(&world), before, "no session row for the public page");
    // The page's ETag answers a revalidation with a 304 and no body.
    let mut revalidate = request("GET", "/catalog/mugs");
    revalidate.set_header("if-none-match", "W/\"v1\"");
    let response = serve_at(&world.factory, revalidate, &root);
    assert_eq!(response.status, 304);
    assert!(response.body.is_empty());
    assert_eq!(header_value(&response, "Set-Cookie"), None);
    // A private answer still starts a session.
    let mut private = request("GET", "/catalog/cart");
    private.query.push(("cache".to_string(), "no-store".to_string()));
    let response = serve_at(&world.factory, private, &root);
    let cookie = header_value(&response, "Set-Cookie").expect("a session cookie");
    assert!(cookie.starts_with("moqui.session="), "{cookie}");
    assert!(header_value(&response, "moquiSessionToken").is_some());
    // A visitor who has a session keeps it on a public page.
    let mut again = request("GET", "/catalog/mugs");
    again.set_header("cookie", cookie.split(';').next().unwrap());
    let response = serve_at(&world.factory, again, &root);
    assert_eq!(response.status, 200);
    assert_eq!(sessions(&world), before + 1);
}

/// A page that declines a session (`ec.web.declineSession()`, impl-commerce F86), whatever its caching, sends no cookie
/// or token: a cookieless visitor's session is discarded unwritten, and a visitor's own session is kept but sent nothing
/// new. No Visit records a declined request as its `initialRequest`, even one the request's cookies started at the bind.
#[test]
fn a_page_that_declines_a_session_sends_none_and_starts_no_visit() {
    let scripts = Scripts::new("decline");
    let servlet = scripts.write(
        "Frame.js",
        r#"({ doGet(request, response) {
            if (request.getParameter("keep") !== "Y") ec.web.declineSession()
            response.setHeader("Cache-Control", "no-store")
            response.setContentType("text/html")
            response.write("<p>preview</p>")
        } })"#,
    );
    let world = World::open_in_framework(&conf(&format!(
        r#"<servlet name="Frame" location="{servlet}"><url-pattern>/f86-frame/*</url-pattern></servlet>"#
    )));
    let root = webroot().to_string_lossy().into_owned();
    let count = |world: &World, entity: &str| {
        crate::user::session::flush_dirty(&world.factory).unwrap();
        world.facade.find(entity).unwrap().list().unwrap().len()
    };
    let recorded = |world: &World, token: &str| {
        let visits = world.facade.find("moqui.server.Visit").unwrap().list().unwrap();
        let found = visits.iter().any(|visit| {
            visit
                .get("initialRequest")
                .and_then(moqui_lib::object::Value::as_str)
                .is_some_and(|url| url.contains(token))
        });
        found
    };
    let cookies = |response: &crate::web::WebResponse| -> Vec<String> {
        response
            .headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
            .map(|(_, value)| value.split(';').next().unwrap_or_default().to_string())
            .collect()
    };
    let sends_nothing = |response: &crate::web::WebResponse| {
        assert_eq!(response.status, 200, "{}", response.body_text());
        assert_eq!(response.body_text(), "<p>preview</p>");
        assert_eq!(cookies(response), Vec::<String>::new());
        assert_eq!(header_value(response, "moquiSessionToken"), None);
        assert_eq!(header_value(response, "X-CSRF-Token"), None);
    };
    let sessions_before = count(&world, "moqui.server.HttpSession");
    let visitors_before = count(&world, "moqui.server.Visitor");

    // A cookieless frame: no session is kept and no Visit starts.
    sends_nothing(&serve_at(&world.factory, request("GET", "/f86-frame/tokA"), &root));
    assert_eq!(count(&world, "moqui.server.HttpSession"), sessions_before);
    assert!(!recorded(&world, "tokA"));

    // A visitor with a session of their own (no Visit yet) keeps it on a declined page, and the Visit their cookie
    // starts at the bind is taken back, so the next page that keeps a session records itself.
    let mut start = request("GET", "/f86-frame/start");
    start.query.push(("keep".to_string(), "Y".to_string()));
    let response = serve_at(&world.factory, start, &root);
    let session = cookies(&response).into_iter().next().expect("a session cookie");
    assert!(session.starts_with("moqui.session="), "{session}");
    let mut declined = request("GET", "/f86-frame/tokB");
    declined.set_header("cookie", &session);
    sends_nothing(&serve_at(&world.factory, declined, &root));
    assert!(
        !recorded(&world, "tokB"),
        "the declined request is no Visit's initialRequest"
    );
    assert_eq!(count(&world, "moqui.server.HttpSession"), sessions_before + 1);
    let mut next = request("GET", "/f86-frame/after");
    next.query.push(("keep".to_string(), "Y".to_string()));
    next.set_header("cookie", &session);
    let response = serve_at(&world.factory, next, &root);
    let sent = cookies(&response);
    assert!(
        !sent.iter().any(|cookie| cookie.starts_with("moqui.session=")),
        "the same session: {sent:?}"
    );
    let visitor = sent
        .into_iter()
        .find(|cookie| cookie.starts_with("moqui.visitor="))
        .expect("the visit starts now");
    assert!(recorded(&world, "/f86-frame/after"));
    let visitors = count(&world, "moqui.server.Visitor");
    assert_eq!(visitors, visitors_before + 1);

    // A returning visitor with no session: the bind starts a Visit for the visitor cookie, which the decline takes back
    // with the session made for the request.
    let mut returning = request("GET", "/f86-frame/tokC");
    returning.set_header("cookie", &visitor);
    sends_nothing(&serve_at(&world.factory, returning, &root));
    assert!(!recorded(&world, "tokC"));
    assert_eq!(count(&world, "moqui.server.HttpSession"), sessions_before + 1);
    assert_eq!(
        count(&world, "moqui.server.Visitor"),
        visitors,
        "the known visitor stays"
    );
}

/// A presenter's content tab (plans/archive/Assist-Presenter.md §2.3, D22): every request of a web session its one-time
/// key signed in runs in the read fence, so a servlet's entity write is refused, while another session's same write
/// runs.
#[test]
fn a_presenter_content_session_writes_nothing() {
    let scripts = Scripts::new("presenter");
    let servlet = scripts.write(
        "Write.js",
        r#"({ doGet(request, response) {
            let outcome = "wrote"
            try {
                if (request.pathInfo === "/out") {
                    response.setContentType("text/plain")
                    response.write("signed out: " + ec.user.logoutUser())
                    return
                }
                ec.artifactExecution.disableAuthz()
                const value = ec.entity.makeValue("moqui.basic.EnumerationType")
                value.setFields({enumTypeId: "PresenterSpec" + Date.now() + Math.random(), description: "x"}, true, null, null)
                value.create()
            } catch (err) { outcome = String(err.message || err) }
            response.setContentType("text/plain")
            response.write(outcome)
        } })"#,
    );
    let world = World::open_in_framework(&conf(&format!(
        r#"<servlet name="Write" location="{servlet}"><url-pattern>/write/*</url-pattern></servlet>"#
    )));
    let root = webroot().to_string_lossy().into_owned();
    let mut account = world.facade.make_value("moqui.security.UserAccount").unwrap();
    account.set("userId", moqui_lib::object::Value::string("presenter.view"));
    account.set("username", moqui_lib::object::Value::string("presenter.view"));
    account.create(&world.facade).unwrap();
    let signed_in = |mark: Option<&str>| {
        let context = world.factory.new_context();
        let _entered = context.enter();
        let _request = crate::user::session::RequestSessionScope::begin();
        let guard = crate::user::bind(&world.factory, None, None, false).unwrap();
        match mark {
            Some(mark) => {
                let key = crate::user::make_presenter_key("presenter.view", mark).unwrap();
                crate::user::sign_in_presenter_key(&key).unwrap();
            }
            None => crate::user::session::set_session_attribute("plain", Some("Y")),
        }
        crate::user::session::flush_dirty(&world.factory).unwrap();
        let cookie = crate::user::format_session_cookie(&guard.session_id(), false).unwrap();
        drop(guard);
        cookie
    };
    let write_with = |cookie: &str| {
        let mut write = request("GET", "/write/it");
        write.set_header("cookie", cookie.split(';').next().unwrap());
        serve_at(&world.factory, write, &root).body_text()
    };
    let fenced = write_with(&signed_in(Some("content:P1")));
    assert!(fenced.starts_with(crate::entity::fence::FENCE_ERROR), "{fenced}");
    let plain = signed_in(None);
    assert_eq!(write_with(&plain), "wrote");

    // a request the page makes because of an act of Assist's in it runs so too, and its answer says what came of it, a
    // sign-out among what is refused
    let marked = |path: &str| {
        let mut asked = request("GET", path);
        asked.set_header("cookie", plain.split(';').next().unwrap());
        asked.set_header(crate::screen::ASSIST_ACT_HEADER, "1");
        let answer = serve_at(&world.factory, asked, &root);
        let found = answer
            .headers
            .iter()
            .find(|(name, _)| name == crate::screen::ASSIST_ACT_HEADER);
        (answer.body_text(), found.map(|(_, found)| found.clone()))
    };
    let (text, found) = marked("/write/it");
    assert!(text.starts_with(crate::entity::fence::FENCE_ERROR), "{text}");
    assert_eq!(found.as_deref(), Some("refused"));
    let (text, found) = marked("/write/out");
    assert_eq!(text, "signed out: false");
    assert_eq!(found.as_deref(), Some("read"), "nothing was written");
}

/// A picture of a page as its user (docs/ai/Assist.md, "Screenshots"): the web session its key signed in is that user's
/// and writes nothing, holds no more than they let agents hold, says in the login history what it was, ends with the
/// picture, and is refused past its time when nothing ended it.
#[test]
fn a_session_that_takes_a_picture_reads_as_the_agent_may_and_ends() {
    let scripts = Scripts::new("picture");
    let servlet = scripts.write(
        "Look.js",
        r#"({ doGet(request, response) {
            let outcome = [ec.user.userId, ec.user.hasPermission("PIC_A"), ec.user.hasPermission("PIC_B")].join(" ")
            try {
                ec.artifactExecution.disableAuthz()
                ec.entity.makeValue("moqui.basic.EnumerationType").setFields({enumTypeId: "PictureSpec" + Date.now(), description: "x"}, true, null, null).create()
                outcome += " wrote"
            } catch (err) { outcome += " refused" }
            response.setContentType("text/plain")
            response.write(outcome)
        } })"#,
    );
    let world = World::open_in_framework(&conf(&format!(
        r#"<servlet name="Look" location="{servlet}"><url-pattern>/look/*</url-pattern></servlet>"#
    )));
    let root = webroot().to_string_lossy().into_owned();
    let text = |text: &str| moqui_lib::object::Value::string(text);
    let make = |entity: &str, fields: &[(&str, &str)]| {
        let mut row = world.facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(*name, text(value));
        }
        row.create(&world.facade).unwrap();
    };
    make(
        "moqui.security.UserAccount",
        &[("userId", "pic.user"), ("username", "pic.user")],
    );
    make("moqui.security.UserGroup", &[("userGroupId", "PIC_GROUP")]);
    let from = crate::user::stamp_value(1000);
    let mut member = world.facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupMemberId", text("PIC_GROUP"));
    member.set("userGroupId", text("PIC_GROUP"));
    member.set("userId", text("pic.user"));
    member.set("fromDate", from.clone());
    member.create(&world.facade).unwrap();
    for id in ["PIC_A", "PIC_B"] {
        make("moqui.security.UserPermission", &[("userPermissionId", id)]);
        let mut grant = world.facade.make_value("moqui.security.UserGroupPermission").unwrap();
        grant.set("userGroupPermissionId", text(id));
        grant.set("userGroupId", text("PIC_GROUP"));
        grant.set("userPermissionId", text(id));
        grant.set("fromDate", from.clone());
        grant.create(&world.facade).unwrap();
    }
    let withheld = [
        ("userId", "pic.user"),
        ("withholdTypeEnumId", "AWT_PERMISSION"),
        ("withholdId", "PIC_B"),
    ];
    make("moqui.agent.AgentUserWithhold", &withheld);
    let in_context = |body: &dyn Fn()| {
        let context = world.factory.new_context();
        let _entered = context.enter();
        body();
    };
    let signed_in = |mark: &str| {
        let context = world.factory.new_context();
        let _entered = context.enter();
        let _request = crate::user::session::RequestSessionScope::begin();
        let guard = crate::user::bind(&world.factory, None, None, false).unwrap();
        let key = crate::user::make_presenter_key("pic.user", mark).unwrap();
        crate::user::sign_in_presenter_key(&key).unwrap();
        crate::user::session::flush_dirty(&world.factory).unwrap();
        let cookie = crate::user::format_session_cookie(&guard.session_id(), false).unwrap();
        drop(guard);
        cookie.split(';').next().unwrap().to_string()
    };
    let look = |cookie: &str| {
        let mut get = request("GET", "/look/it");
        get.set_header("cookie", cookie);
        serve_at(&world.factory, get, &root)
    };
    let mark = crate::user::picture_mark("P1");
    assert!(crate::user::mark_only_reads(&mark), "the sockets refuse it");
    let cookie = signed_in(&mark);
    assert_eq!(look(&cookie).body_text(), "pic.user true false refused");
    in_context(&|| {
        let history = world.facade.find("moqui.security.UserLoginHistory").unwrap();
        let rows = history.eq("userId", text("pic.user")).disable_authz().list().unwrap();
        let made_for = rows.iter().next().and_then(|row| row.get("madeForEnumId").cloned());
        assert_eq!(made_for, Some(text("LmfScreenshot")));
    });
    // in a transaction that starts the Visit too, as the sign-in's own request is, the row waits for the commit
    in_context(&|| {
        let rows = || {
            let find = world.facade.find("moqui.security.UserLoginHistory").unwrap();
            let list = find.eq("userId", text("pic.user")).disable_authz().list().unwrap();
            list.values().to_vec()
        };
        let before = rows().len();
        let tx = world.facade.transactions_for("moqui.server.Visit").unwrap();
        let visit = tx
            .run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
                let _request = crate::user::session::RequestSessionScope::begin();
                let _guard = crate::user::bind(&world.factory, None, None, false).unwrap();
                let key = crate::user::make_presenter_key("pic.user", &crate::user::picture_mark("P4")).unwrap();
                crate::user::sign_in_presenter_key(&key).unwrap();
                assert_eq!(rows().len(), before, "not before the Visit is there");
                Ok(crate::user::visit_id().unwrap().unwrap())
            })
            .unwrap();
        let kept = rows();
        assert_eq!(kept.len(), before + 1);
        assert!(kept.iter().any(|row| row.get("visitId") == Some(&text(&visit))));
    });
    // another picture's end leaves it, and takes the key that was not used
    in_context(&|| {
        let other = crate::user::picture_mark("P2");
        let key = crate::user::make_presenter_key("pic.user", &other).unwrap();
        assert_eq!(crate::user::end_marked_sessions("pic.user", &other).unwrap(), 0);
        assert!(crate::user::sign_in_presenter_key(&key).is_err());
    });
    assert!(look(&cookie).body_text().starts_with("pic.user"));
    in_context(&|| {
        crate::user::end_marked_sessions("pic.user", &mark).unwrap();
    });
    assert!(!look(&cookie).body_text().contains("pic.user"), "its end ends it");

    let late = signed_in("picture:1000:P3");
    let refused = look(&late);
    assert_eq!(refused.status, 401, "{}", refused.body_text());
    assert!(!look(&late).body_text().contains("pic.user"));
}
