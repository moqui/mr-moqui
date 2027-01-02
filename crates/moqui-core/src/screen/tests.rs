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

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use moqui_lib::object::Value;

use super::{locate, serve_at};
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;
use crate::web::WebRequest;

fn webroot() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/webroot/screen/webroot.xml")
}

fn tools_rest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/tools/service/moqui.rest.xml")
}

fn test_cookie_key() -> String {
    STANDARD.encode([0x09_u8; 32])
}

struct Env {
    _lock: moqui_lib::sync::MutexGuard<'static, ()>,
    names: Vec<String>,
}

impl Env {
    fn new() -> Self {
        let lock = crate::user::session::cookie_property_lock();
        moqui_lib::env::set_property(
            "moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key",
            test_cookie_key(),
        );
        Self {
            _lock: lock,
            names: vec!["moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key".to_string()],
        }
    }

    fn set(&mut self, name: &str, value: &str) {
        moqui_lib::env::set_property(name, value);
        if !self.names.iter().any(|existing| existing == name) {
            self.names.push(name.to_string());
        }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        for name in &self.names {
            moqui_lib::env::clear_property(name);
        }
    }
}

struct World {
    _env: Env,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
}

impl World {
    fn open(conf: &str) -> Self {
        Self::open_with(ExecutionContextFactory::test_context_with_conf(conf))
    }

    /// [`World::open`] with the framework directory, so `component://` locations of the base components resolve.
    fn open_in_framework(conf: &str) -> Self {
        Self::open_with(ExecutionContextFactory::test_context_in(
            conf,
            crate::service::ServicePools::idle(),
            crate::context::framework_dir(),
        ))
    }

    fn open_with(context: crate::context::ExecutionContext) -> Self {
        Self::open_on(context, crate::testing::open())
    }

    fn open_on(context: crate::context::ExecutionContext, facade: EntityFacade) -> Self {
        let env = Env::new();
        context.factory().set_entity(facade.clone());
        let entered = context.enter();
        let _authz = context.disable_authz();
        let _ = (&entered, &_authz);
        Self {
            _env: env,
            factory: Arc::clone(context.factory()),
            facade,
        }
    }

    fn load_service_rest(&self) {
        crate::service::install(&self.factory, &[tools_rest()]);
    }

    fn user(&self, username: &str, group: Option<&str>) {
        let stored = crate::user::hash_password("secret").unwrap();
        let mut account = self.facade.make_value("moqui.security.UserAccount").unwrap();
        account.set("userId", Value::string(username));
        account.set("username", Value::string(username));
        account.set("currentPassword", Value::string(stored));
        account.set("passwordHashType", Value::string("argon2"));
        account.create(&self.facade).unwrap();
        if let Some(group) = group {
            let mut member = self.facade.make_value("moqui.security.UserGroupMember").unwrap();
            member.set("userId", Value::string(username));
            member.set("userGroupId", Value::string(group));
            member.set("fromDate", stamp());
            member.create(&self.facade).unwrap();
        }
    }

    /// The two `REST_SCHEMA` rows in `MoquiSetupData.xml`: the permission, and the `ADMIN` grant.
    fn grant_rest_schema(&self) {
        let mut permission = self.facade.make_value("moqui.security.UserPermission").unwrap();
        permission.set("userPermissionId", Value::string("REST_SCHEMA"));
        permission.set("description", Value::string("REST schema dumps"));
        permission.create(&self.facade).unwrap();
        let mut grant = self.facade.make_value("moqui.security.UserGroupPermission").unwrap();
        grant.set("userGroupId", Value::string("ADMIN"));
        grant.set("userPermissionId", Value::string("REST_SCHEMA"));
        grant.set("fromDate", stamp());
        grant.create(&self.facade).unwrap();
    }

    fn allow_entity(&self, group: &str) {
        let mut member = self.facade.make_value("moqui.security.ArtifactGroupMember").unwrap();
        member.set("artifactGroupId", Value::string("ENUM_TYPE"));
        member.set("artifactName", Value::string("moqui.basic.EnumerationType"));
        member.set("artifactTypeEnumId", Value::string("AT_ENTITY"));
        member.set("nameIsPattern", Value::string("N"));
        member.set("inheritAuthz", Value::string("Y"));
        member.create(&self.facade).unwrap();
        let mut authz = self.facade.make_value("moqui.security.ArtifactAuthz").unwrap();
        authz.set("artifactAuthzId", Value::string("ENUM_TYPE"));
        authz.set("userGroupId", Value::string(group));
        authz.set("artifactGroupId", Value::string("ENUM_TYPE"));
        authz.set("authzTypeEnumId", Value::string("AUTHZT_ALWAYS"));
        authz.set("authzActionEnumId", Value::string("AUTHZA_ALL"));
        authz.create(&self.facade).unwrap();
    }

    /// Allow `group` to view the screen at `location`.
    fn allow_screen(&self, group: &str, location: &str) {
        self.grant_screen("SCREEN_VIEW", group, location, "AUTHZT_ALWAYS");
    }

    /// An inheritable view record of `authz_type` for `group` on the screen at `location`, with `id` as both the
    /// artifact group and the authorization id.
    fn grant_screen(&self, id: &str, group: &str, location: &str, authz_type: &str) {
        let mut member = self.facade.make_value("moqui.security.ArtifactGroupMember").unwrap();
        member.set("artifactGroupId", Value::string(id));
        member.set("artifactName", Value::string(location));
        member.set("artifactTypeEnumId", Value::string("AT_XML_SCREEN"));
        member.set("nameIsPattern", Value::string("N"));
        member.set("inheritAuthz", Value::string("Y"));
        member.create(&self.facade).unwrap();
        let mut authz = self.facade.make_value("moqui.security.ArtifactAuthz").unwrap();
        authz.set("artifactAuthzId", Value::string(id));
        authz.set("userGroupId", Value::string(group));
        authz.set("artifactGroupId", Value::string(id));
        authz.set("authzTypeEnumId", Value::string(authz_type));
        authz.set("authzActionEnumId", Value::string("AUTHZA_VIEW"));
        authz.create(&self.facade).unwrap();
    }

    fn enumeration_type(&self) {
        let mut row = self.facade.make_value("moqui.basic.EnumerationType").unwrap();
        row.set("enumTypeId", Value::string("TestType"));
        row.set("description", Value::string("Test"));
        row.create(&self.facade).unwrap();
    }
}

fn stamp() -> Value {
    moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value
}

fn authz_conf() -> &'static str {
    "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_ENTITY\" authz-enabled=\"true\"/></artifact-execution-facade></moqui-conf>"
}

fn basic(username: &str) -> String {
    format!("Basic {}", STANDARD.encode(format!("{username}:secret")))
}

fn request(method: &str, path: &str) -> WebRequest {
    let mut request = WebRequest::new(method, path);
    request.peer_ip = "127.0.0.1".to_string();
    request
}

fn header_value(response: &crate::web::WebResponse, name: &str) -> Option<String> {
    response.header(name).map(str::to_string)
}

#[test]
fn rest_service_path_lands_on_s1() {
    let context = ExecutionContextFactory::test_context();
    let hit = locate(
        context.factory(),
        &webroot().to_string_lossy(),
        "/rest/s1/moqui/basic/enumTypes",
    )
    .unwrap();
    assert_eq!(hit.transition.as_deref(), Some("s1"));
    assert_eq!(hit.extra, vec!["moqui", "basic", "enumTypes"]);
    assert_eq!(hit.screen, "webroot/rest");
}

#[test]
fn login_method_parameter_and_csrf_misses() {
    let world = World::open("");
    let root = webroot().to_string_lossy().into_owned();
    let response = serve_at(&world.factory, request("GET", "/rest/login"), &root);
    assert_eq!(response.status, 405, "{}", response.body_text());
    assert_eq!(header_value(&response, "Allow").as_deref(), Some("POST"));

    let mut missing = request("POST", "/rest/login");
    missing.set_header("content-type", "application/x-www-form-urlencoded");
    missing.body = b"password=secret".to_vec();
    let response = serve_at(&world.factory, missing, &root);
    assert_eq!(response.status, 400, "{}", response.body_text());
    assert!(response.body_text().contains("username"), "{}", response.body_text());

    // A session that came with the request has a token, and a post without it is refused. (A session made by the
    // request itself has not sent its token yet, so Java does not check one then.)
    let first = serve_at(&world.factory, request("GET", "/rest/login"), &root);
    let cookie = header_value(&first, "Set-Cookie").expect("session cookie");
    let session = cookie.split(';').next().unwrap().split_once('=').unwrap().1.to_string();
    let mut otp = request("POST", "/rest/sendOtp");
    otp.set_header("content-type", "application/x-www-form-urlencoded");
    otp.body = b"factorId=EMAIL".to_vec();
    otp.session_cookie = Some(session);
    otp.peer_ip = "192.0.2.78".to_string();
    // v5.0.0-16.3.3: the refusal is a log line with who sent it and what it asked for
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let response = tracing::subscriber::with_default(crate::testing::LogSubscriber(lines.clone()), || {
        serve_at(&world.factory, otp, &root)
    });
    assert_eq!(response.status, 401, "{}", response.body_text());
    let lines = lines.lock().unwrap();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("Request refused (csrf) from 192.0.2.78: POST /rest/sendOtp")),
        "{lines:?}"
    );
}

#[test]
fn guarantee_mode_flushes_the_session_of_a_failed_request() {
    let world = World::open("");
    world
        .factory
        .sessions
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .mode = crate::user::session::FlushMode::Guarantee;
    let root = webroot().to_string_lossy().into_owned();
    let response = serve_at(&world.factory, request("GET", "/no/such/screen"), &root);
    assert_eq!(response.status, 404, "{}", response.body_text());
    let cookie = header_value(&response, "Set-Cookie").expect("session cookie");
    let value = cookie.split(';').next().unwrap().split_once('=').unwrap().1;
    let session_id = crate::user::verify_session_cookie(value).unwrap().expect("session id");
    let row = world
        .facade
        .find("moqui.server.HttpSession")
        .unwrap()
        .eq("sessionId", Value::string(&session_id))
        .one()
        .unwrap();
    assert!(row.is_some(), "the failed request's session was not written");
}

#[test]
fn login_sets_a_cookie_and_the_next_request_is_that_user() {
    let world = World::open("");
    world.user("admin", None);
    world.enumeration_type();
    let root = webroot().to_string_lossy().into_owned();
    let mut login = request("POST", "/rest/login");
    login.set_header("content-type", "application/x-www-form-urlencoded");
    login.body = b"username=admin&password=secret".to_vec();
    let response = serve_at(&world.factory, login, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(
        response.body_text().contains("\"loggedIn\" : true"),
        "{}",
        response.body_text()
    );
    let set_cookie = header_value(&response, "Set-Cookie").expect("session cookie");
    assert!(set_cookie.starts_with("moqui.session="), "{set_cookie}");
    let value = set_cookie
        .split(';')
        .next()
        .unwrap()
        .split_once('=')
        .unwrap()
        .1
        .to_string();

    let mut again = request("GET", "/rest/e1/moqui.basic.EnumerationType");
    again.session_cookie = Some(value);
    let response = serve_at(&world.factory, again, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(response.body_text().contains("TestType"), "{}", response.body_text());
    assert!(
        header_value(&response, "X-Total-Count").is_some(),
        "{:?}",
        response.headers
    );
    assert_eq!(header_value(&response, "Authorization"), None);
}

#[test]
fn explicit_keys_revalidate_with_a_cookie_without_using_ambient_authority() {
    let world = World::open(authz_conf());
    world.user("admin", Some("ADMIN"));
    world.user("other", None);
    world.allow_entity("ADMIN");
    world.enumeration_type();
    for (key, user, expired) in [
        ("current-key", "admin", false),
        ("revoked-key", "admin", true),
        ("other-key", "other", false),
    ] {
        let mut row = world.facade.make_value("moqui.security.UserLoginKey").unwrap();
        row.set("loginKey", Value::string(crate::user::hash_login_key(key).unwrap()));
        row.set("userId", Value::string(user));
        row.set("scope", Value::string(crate::user::ACCOUNT_KEY_SCOPE));
        row.set("fromDate", stamp());
        if expired {
            row.set("thruDate", stamp());
        }
        row.create(&world.facade).unwrap();
    }
    let root = webroot().to_string_lossy().into_owned();
    let path = "/rest/e1/moqui.basic.EnumerationType";
    let mut initial = request("GET", path);
    initial.set_header("login_key", "current-key");
    let response = serve_at(&world.factory, initial, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    let cookie = header_value(&response, "Set-Cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .split_once('=')
        .unwrap()
        .1
        .to_string();
    let mut write = request("POST", path);
    write.session_cookie = Some(cookie.clone());
    write.set_header("login_key", "current-key");
    write.set_header("content-type", "application/json");
    write.body = br#"{"enumTypeId":"KeyCookieWrite"}"#.to_vec();
    let valid = serve_at(&world.factory, write, &root);
    let mut statuses = vec![valid.status];
    for key in ["revoked-key", "other-key"] {
        let mut denied = request("GET", path);
        denied.session_cookie = Some(cookie.clone());
        denied.set_header("login_key", key);
        statuses.push(serve_at(&world.factory, denied, &root).status);
    }
    // An explicit API key also takes precedence over conflicting Basic credentials.
    let mut explicit = request("GET", path);
    explicit.session_cookie = Some(cookie.clone());
    explicit.set_header("api_key", "current-key");
    explicit.set_header("authorization", basic("other"));
    statuses.push(serve_at(&world.factory, explicit, &root).status);
    // With no explicit credential the existing cookie is still the browser's normal authority, while the key that began
    // its session is in date.
    let mut ambient = request("GET", path);
    ambient.session_cookie = Some(cookie.clone());
    statuses.push(serve_at(&world.factory, ambient.clone(), &root).status);
    world
        .facade
        .find("moqui.security.UserLoginKey")
        .unwrap()
        .eq(
            "loginKey",
            Value::string(crate::user::hash_login_key("current-key").unwrap()),
        )
        .update_all([("thruDate".to_string(), stamp())])
        .unwrap();
    let mut revoked_current = request("GET", path);
    revoked_current.session_cookie = Some(cookie.clone());
    revoked_current.set_header("login_key", "current-key");
    statuses.push(serve_at(&world.factory, revoked_current, &root).status);
    // With nobody signed in, a rejected key leaves the request anonymous: a public route answers as it would
    // anonymously (GET /rest/login is a 405), not a 401.
    let mut anonymous = request("GET", "/rest/login");
    anonymous.set_header("login_key", "revoked-key");
    let response = serve_at(&world.factory, anonymous, &root);
    assert_eq!(response.status, 405, "{}", response.body_text());
    statuses.push(serve_at(&world.factory, ambient, &root).status);
    assert_eq!(
        statuses,
        [200, 401, 401, 200, 200, 401, 401],
        "valid write: {}",
        valid.body_text()
    );
    assert!(world
        .facade
        .find("moqui.basic.EnumerationType")
        .unwrap()
        .eq("enumTypeId", Value::string("KeyCookieWrite"))
        .one()
        .unwrap()
        .is_some());
}

/// A failed login of the request (an api_key that is no key, an unknown Basic user, a wrong authUsername) is recorded as
/// an error before the path's screens run, and the request goes on anonymous: entity REST still answers it 401 from the
/// login error. That error is no refusal of the path's own always-actions, which alone stop a transition before its
/// call (Big-Reviews1 NEW-1; the review of batch 2a found the early stop answering 400).
#[test]
fn a_failed_login_before_the_path_is_still_401_on_rest() {
    let world = World::open(authz_conf());
    world.load_service_rest();
    world.enumeration_type();
    let root = webroot().to_string_lossy().into_owned();
    let mut garbage = request("GET", "/rest/e1/moqui.basic.EnumerationType");
    garbage.set_header("api_key", "not-a-real-key");
    let response = serve_at(&world.factory, garbage, &root);
    assert_eq!(response.status, 401, "{}", response.body_text());
    let mut unknown = request("GET", "/rest/e1/moqui.basic.EnumerationType");
    unknown.set_header("authorization", basic("sec.no.such.user"));
    let response = serve_at(&world.factory, unknown, &root);
    assert_eq!(response.status, 401, "{}", response.body_text());
}

#[test]
fn anonymous_entity_rest_is_401_and_a_user_without_an_allow_is_403() {
    let world = World::open(authz_conf());
    world.load_service_rest();
    world.user("admin", Some("ADMIN"));
    world.user("plain", None);
    world.allow_entity("ADMIN");
    world.enumeration_type();
    let root = webroot().to_string_lossy().into_owned();

    let response = serve_at(
        &world.factory,
        request("GET", "/rest/e1/moqui.basic.EnumerationType"),
        &root,
    );
    assert_eq!(response.status, 401, "{}", response.body_text());

    let mut allowed = request("GET", "/rest/s1/moqui/basic/enumTypes");
    allowed.set_header("authorization", basic("admin"));
    let response = serve_at(&world.factory, allowed, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(response.body_text().contains("TestType"), "{}", response.body_text());

    let mut denied = request("GET", "/rest/e1/moqui.basic.EnumerationType");
    denied.set_header("authorization", basic("plain"));
    let response = serve_at(&world.factory, denied, &root);
    assert_eq!(response.status, 403, "{}", response.body_text());
}

/// ASVS 16.3.1: a refused sign-in is one line of the log, by the REST login, Basic and a script's `ec.user.loginUser` alike,
/// and the client still gets the refusal.
#[test]
fn a_refused_sign_in_is_one_line_of_the_log() {
    let world = World::open(authz_conf());
    world.user("admin", Some("ADMIN"));
    let root = webroot().to_string_lossy().into_owned();
    let form = |path: &str| {
        let mut form = request("POST", path);
        form.set_header("content-type", "application/x-www-form-urlencoded");
        form.body = b"username=admin&password=wrong".to_vec();
        form
    };
    let mut basic = request("GET", "/rest/e1/moqui.basic.Enumeration");
    basic.set_header("authorization", "Basic YWRtaW46d3Jvbmc=");
    for (asked, wanted) in [(form("/rest/login"), 401), (basic, 401), (form("/Login/login"), 302)] {
        let what = format!("{} {}", asked.method, asked.path);
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let response = tracing::subscriber::with_default(crate::testing::LogSubscriber(lines.clone()), || {
            serve_at(&world.factory, asked, &root)
        });
        assert_eq!(response.status, wanted, "{what}: {}", response.body_text());
        let lines = lines.lock().unwrap();
        let of_it: Vec<_> = lines
            .iter()
            .filter(|line| line.contains("Sign-in ") || line.contains(crate::user::signin_core::REFUSAL))
            .collect();
        assert_eq!(of_it.len(), 1, "{what}: {of_it:?}");
        assert!(
            of_it[0].contains("Sign-in refused: method password"),
            "{what}: {of_it:?}"
        );
    }
}

/// A page that asks to sign out for JSON is told that the session ended and where to go, with no redirect to follow: what
/// the shell waits for before it removes the user's drafts.
#[test]
fn a_sign_out_asked_for_json_says_where_to_go() {
    let world = World::open(authz_conf());
    let root = webroot().to_string_lossy().into_owned();
    let mut out = request("GET", "/Login/logout");
    out.set_header("accept", "application/json");
    let response = serve_at(&world.factory, out, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(
        header_value(&response, "Content-Type").is_some_and(|kind| kind.starts_with("application/json")),
        "{:?}",
        response.headers
    );
    let answer: serde_json::Value = serde_json::from_str(&response.body_text()).unwrap();
    assert_eq!(answer["screenUrl"], "/", "{answer}");
}

/// `authUsername` and `authPassword` sign in the request whose body carries them, a form's or a JSON one.
#[test]
fn a_request_signs_in_by_the_credentials_of_its_body() {
    let world = World::open(authz_conf());
    world.load_service_rest();
    world.user("admin", Some("ADMIN"));
    world.allow_entity("ADMIN");
    world.enumeration_type();
    let root = webroot().to_string_lossy().into_owned();
    for (media, body) in [
        (
            "application/json",
            r#"{"authUsername":"admin","authPassword":"secret"}"#,
        ),
        (
            "application/x-www-form-urlencoded",
            "authUsername=admin&authPassword=secret",
        ),
    ] {
        let mut read = request("POST", "/rest/s1/moqui/basic/enumTypes");
        read.set_header("x-http-method-override", "GET");
        read.set_header("content-type", media);
        read.body = body.as_bytes().to_vec();
        let response = serve_at(&world.factory, read, &root);
        assert_eq!(response.status, 200, "{media}: {}", response.body_text());
    }
}

/// As Java's `effectiveRequestMethod`, `X-HTTP-Method-Override` on a POST is the method for `/rest/s1` too, and the
/// REST path is authorized for that method: a view-only user reads with an override `GET` and is refused a `PUT`.
#[test]
fn service_rest_takes_the_method_override_and_authorizes_it() {
    let world = World::open(
        "<moqui-conf><artifact-execution-facade>\
            <artifact-execution type=\"AT_REST_PATH\" authz-enabled=\"true\"/>\
            <artifact-execution type=\"AT_ENTITY\" authz-enabled=\"true\"/>\
        </artifact-execution-facade></moqui-conf>",
    );
    world.load_service_rest();
    world.user("viewer", Some("VIEWERS"));
    world.enumeration_type();
    let mut member = world.facade.make_value("moqui.security.ArtifactGroupMember").unwrap();
    member.set("artifactGroupId", Value::string("REST_VIEW"));
    member.set("artifactName", Value::string("/moqui"));
    member.set("artifactTypeEnumId", Value::string("AT_REST_PATH"));
    member.set("nameIsPattern", Value::string("N"));
    member.set("inheritAuthz", Value::string("Y"));
    member.create(&world.facade).unwrap();
    let mut authz = world.facade.make_value("moqui.security.ArtifactAuthz").unwrap();
    authz.set("artifactAuthzId", Value::string("REST_VIEW"));
    authz.set("userGroupId", Value::string("VIEWERS"));
    authz.set("artifactGroupId", Value::string("REST_VIEW"));
    authz.set("authzTypeEnumId", Value::string("AUTHZT_ALWAYS"));
    authz.set("authzActionEnumId", Value::string("AUTHZA_VIEW"));
    authz.create(&world.facade).unwrap();
    let root = webroot().to_string_lossy().into_owned();
    let send = |method: &str, over: Option<&str>| {
        let mut call = request(method, "/rest/s1/moqui/basic/enumTypes");
        call.set_header("authorization", basic("viewer"));
        if let Some(over) = over {
            call.set_header("x-http-method-override", over);
        }
        serve_at(&world.factory, call, &root)
    };

    let response = send("GET", None);
    assert_eq!(response.status, 200, "{}", response.body_text());
    let response = send("POST", Some("GET"));
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(response.body_text().contains("TestType"), "{}", response.body_text());
    // Authorized as an update, which the user may not do, before the method is looked for.
    let response = send("POST", Some("PUT"));
    assert_eq!(response.status, 403, "{}", response.body_text());
    let response = send("POST", None);
    assert_eq!(response.status, 403, "{}", response.body_text());
}

#[test]
fn redirect_json_list_security_headers_and_cors() {
    let mut world = World::open("");
    let path = std::env::temp_dir().join(format!("moqui-screen-redirect-{}.xml", std::process::id()));
    std::fs::write(
        &path,
        r#"<screen require-authentication="false">
            <transition name="go"><default-response type="url" url="/next"/></transition>
        </screen>"#,
    )
    .unwrap();
    let root = path.to_string_lossy().into_owned();
    let response = serve_at(&world.factory, request("GET", "/go"), &root);
    assert_eq!(response.status, 302, "{}", response.body_text());
    assert_eq!(header_value(&response, "Location").as_deref(), Some("/next"));
    let _ = std::fs::remove_file(&path);

    let web = webroot().to_string_lossy().into_owned();
    // A JSON array that is not a list of objects is `_requestBodyJsonList`, as in Java, not a refused body: the
    // request goes on, here to the REST screen's own check that there is a user.
    let mut bad_json = request("POST", "/rest/e1/moqui.basic.EnumerationType");
    bad_json.set_header("content-type", "application/json");
    bad_json.body = b"[1]".to_vec();
    let response = serve_at(&world.factory, bad_json, &web);
    assert_eq!(response.status, 401, "{}", response.body_text());

    // A list runs one call for each element, a thousand at most.
    let empty = vec![Value::Map(indexmap::IndexMap::default()); 1001];
    assert!(super::dispatch::check_list_size(&empty[..1000]).is_ok());
    let over = super::dispatch::check_list_size(&empty).unwrap_err();
    assert_eq!(crate::web::status_for(&over), 400);
    assert!(over.message().contains("1001 elements"), "{over}");

    let mut https = request("GET", "/");
    https.https = true;
    let response = serve_at(&world.factory, https, &web);
    // The root's default screen redirects an anonymous user to Login, which a render sends as 302.
    assert_eq!(response.status, 302, "{}", response.body_text());
    assert_eq!(header_value(&response, "Location").as_deref(), Some("/Login"));
    assert!(header_value(&response, "Cache-Control").unwrap().contains("no-store"));
    assert!(header_value(&response, "Content-Security-Policy")
        .unwrap()
        .contains("frame-ancestors"));
    assert_eq!(
        header_value(&response, "X-Frame-Options").as_deref(),
        Some("sameorigin")
    );
    assert_eq!(
        header_value(&response, "X-Content-Type-Options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        header_value(&response, "X-XSS-Protection").as_deref(),
        Some("1; mode=block")
    );
    assert!(header_value(&response, "Strict-Transport-Security").is_some());

    world._env.set(
        "moqui_conf__webapp_list__webapp__WEBROOT__allow_origins",
        "https://app.example",
    );
    world
        .factory
        .set_conf_value(
            "webapp-list/webapp[webroot]@allow-origins",
            Some("https://app.example"),
            false,
        )
        .unwrap();
    let mut cors = request("GET", "/");
    cors.set_header("origin", "https://app.example");
    let response = serve_at(&world.factory, cors, &web);
    assert_eq!(
        header_value(&response, "Access-Control-Allow-Origin").as_deref(),
        Some("https://app.example")
    );
    assert_eq!(
        header_value(&response, "Access-Control-Allow-Credentials").as_deref(),
        Some("true")
    );
    // an origin only `*` allows may read, never with credentials (SEC-WEB-10)
    world
        ._env
        .set("moqui_conf__webapp_list__webapp__WEBROOT__allow_origins", "*");
    world
        .factory
        .set_conf_value("webapp-list/webapp[webroot]@allow-origins", Some("*"), false)
        .unwrap();
    let mut any = request("GET", "/");
    any.set_header("origin", "https://any.example");
    let response = serve_at(&world.factory, any, &web);
    assert_eq!(
        header_value(&response, "Access-Control-Allow-Origin").as_deref(),
        Some("https://any.example")
    );
    assert_eq!(
        header_value(&response, "Access-Control-Allow-Credentials"),
        None,
        "* with credentials"
    );
    world._env.set(
        "moqui_conf__webapp_list__webapp__WEBROOT__allow_origins",
        "https://app.example",
    );
    world
        .factory
        .set_conf_value(
            "webapp-list/webapp[webroot]@allow-origins",
            Some("https://app.example"),
            false,
        )
        .unwrap();

    let mut options = request("OPTIONS", "/rest/s1/moqui/basic/enumTypes");
    options.set_header("origin", "https://app.example");
    let response = serve_at(&world.factory, options, &web);
    assert_eq!(response.status, 204, "{}", response.body_text());
    assert!(header_value(&response, "Access-Control-Allow-Headers")
        .unwrap()
        .contains("api_key"));
}

/// A response with its own `frame-ancestors` policy gets no conf `X-Frame-Options`; one without gets the conf's.
#[test]
fn an_own_frame_ancestors_policy_leaves_out_x_frame_options() {
    let header = |headers: &[(String, String)], name: &str| {
        headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.clone())
    };
    let mut plain = Vec::new();
    crate::web::apply_conf_headers(None, "screen-render", &mut plain, true);
    assert_eq!(header(&plain, "X-Frame-Options").as_deref(), Some("sameorigin"));
    assert!(header(&plain, "Content-Security-Policy")
        .unwrap()
        .contains("frame-ancestors 'none'"));
    let policy = "frame-ancestors https://boss.example; default-src 'self'";
    let mut preview = vec![("Content-Security-Policy".to_string(), policy.to_string())];
    crate::web::apply_conf_headers(None, "screen-render", &mut preview, true);
    assert_eq!(header(&preview, "X-Frame-Options"), None);
    assert_eq!(header(&preview, "Content-Security-Policy").as_deref(), Some(policy));
    assert_eq!(header(&preview, "X-Content-Type-Options").as_deref(), Some("nosniff"));
    // A policy without frame-ancestors keeps the conf's X-Frame-Options.
    let mut other = vec![("Content-Security-Policy".to_string(), "default-src 'self'".to_string())];
    crate::web::apply_conf_headers(None, "screen-render", &mut other, true);
    assert_eq!(header(&other, "X-Frame-Options").as_deref(), Some("sameorigin"));
}

/// The webapp's `response-header` entries and its `handle-cors` and `allow-origins` attributes come from the conf, as
/// Java's `WebappInfo` reads them; the properties are only the fallback.
#[test]
fn the_webapp_conf_sets_the_response_headers_and_cors() {
    let web = webroot().to_string_lossy().into_owned();
    let world = World::open(
        r#"<moqui-conf><webapp-list><webapp name="webroot" allow-origins="https://conf.example">
            <response-header type="screen-render" name="Content-Security-Policy" value="default-src 'self'"/>
            <response-header type="screen-render" name="X-Extra" value="yes"/>
        </webapp></webapp-list></moqui-conf>"#,
    );
    let mut get = request("GET", "/");
    get.set_header("origin", "https://conf.example");
    let response = serve_at(&world.factory, get, &web);
    assert_eq!(
        header_value(&response, "Content-Security-Policy").as_deref(),
        Some("default-src 'self'")
    );
    assert_eq!(header_value(&response, "X-Extra").as_deref(), Some("yes"));
    assert_eq!(
        header_value(&response, "Access-Control-Allow-Origin").as_deref(),
        Some("https://conf.example"),
        "allow-origins from the webapp element"
    );
    drop(world);

    let mut world = World::open(
        r#"<moqui-conf><webapp-list><webapp name="webroot" handle-cors="false"/></webapp-list></moqui-conf>"#,
    );
    world._env.set(
        "moqui_conf__webapp_list__webapp__WEBROOT__allow_origins",
        "https://app.example",
    );
    world
        .factory
        .set_conf_value(
            "webapp-list/webapp[webroot]@allow-origins",
            Some("https://app.example"),
            false,
        )
        .unwrap();
    let mut get = request("GET", "/");
    get.set_header("origin", "https://app.example");
    let response = serve_at(&world.factory, get, &web);
    assert_eq!(
        header_value(&response, "Access-Control-Allow-Origin"),
        None,
        "handle-cors=false"
    );
    // A webapp that declares no response-header gets the shipped ones.
    assert_eq!(
        header_value(&response, "X-Frame-Options").as_deref(),
        Some("sameorigin")
    );
}

/// A login form posted with no username or password fails as a wrong password does, back to the Login screen with the
/// message, not a 500 from `loginUser(null, null)`; and it tried no password, so web protection does not count it.
#[test]
fn a_blank_login_is_a_failed_login_not_an_error() {
    let world = World::open_in_framework("");
    let root = webroot().to_string_lossy().into_owned();
    let _ = crate::web::take_auth_failure();
    let response = serve_at(&world.factory, request("POST", "/Login/login"), &root);
    assert_ne!(response.status, 500, "{}", response.body_text());
    assert!(!crate::web::take_auth_failure(), "a blank form is not a failed guess");
    // over JSON the answer is the failed transition's, the same as for a wrong password
    let json = |body: &[u8]| {
        let mut call = request("POST", "/Login/login");
        call.set_header("accept", "application/json");
        call.set_header("content-type", "application/json");
        call.body = body.to_vec();
        serve_at(&world.factory, call, &root)
    };
    let blank = json(br#"{"username": null}"#);
    let wrong = json(br#"{"username": "nobody", "password": "wrong"}"#);
    assert_eq!(blank.status, wrong.status, "{}", blank.body_text());
    assert!(
        blank
            .body_text()
            .contains("\"errors\" : \"The username or password is not valid\""),
        "{}",
        blank.body_text()
    );
}

/// As `MoquiServlet.handleCors`: a request from an origin CORS does not allow is answered 401 before it runs; an
/// allowed origin, the request's own host and no origin at all go on.
#[test]
fn a_disallowed_origin_is_refused_before_the_request_runs() {
    let mut world = World::open("");
    let path = std::env::temp_dir().join(format!("moqui-screen-origin-{}.xml", std::process::id()));
    std::fs::write(
        &path,
        r#"<screen require-authentication="false">
            <transition name="go"><default-response type="url" url="/next"/></transition>
        </screen>"#,
    )
    .unwrap();
    let root = path.to_string_lossy().into_owned();
    world._env.set(
        "moqui_conf__webapp_list__webapp__WEBROOT__allow_origins",
        "https://app.example",
    );
    world
        .factory
        .set_conf_value(
            "webapp-list/webapp[webroot]@allow-origins",
            Some("https://app.example"),
            false,
        )
        .unwrap();
    let send = |method: &str, origin: Option<&str>| {
        let mut call = request(method, "/go");
        call.set_header("host", "erp.example:8080");
        if let Some(origin) = origin {
            call.set_header("origin", origin);
        }
        serve_at(&world.factory, call, &root)
    };
    for method in ["GET", "POST", "OPTIONS"] {
        let response = send(method, Some("https://evil.example"));
        assert_eq!(response.status, 401, "{method} {}", response.body_text());
        assert!(
            response.body_text().contains("Origin not allowed"),
            "{}",
            response.body_text()
        );
        assert_eq!(header_value(&response, "Access-Control-Allow-Origin"), None);
    }
    assert_eq!(send("GET", Some("https://app.example")).status, 302);
    assert_eq!(send("GET", Some("http://erp.example:8080")).status, 302);
    assert_eq!(send("GET", Some("HTTP://ERP.example:8080")).status, 302);
    // the same host on another port or scheme is another site (Java compares the host only)
    for other in [
        "http://erp.example",
        "http://erp.example:9090",
        "https://erp.example:8080",
    ] {
        let response = send("GET", Some(other));
        assert_eq!(response.status, 401, "{other}");
        assert_eq!(header_value(&response, "Access-Control-Allow-Origin"), None, "{other}");
    }
    assert_eq!(
        header_value(
            &send("GET", Some("http://erp.example:8080")),
            "Access-Control-Allow-Origin"
        )
        .as_deref(),
        Some("http://erp.example:8080")
    );
    assert_eq!(send("GET", None).status, 302);
    assert_eq!(send("OPTIONS", Some("https://app.example")).status, 204);
    // an opaque origin's no-cors load (Chromium 156's script loads in a sandboxed frame send Origin: null) goes on,
    // with no CORS headers; null's cors fetch, its POST and a null Origin without the fetch mode stay refused
    let null_from = |method: &str, mode: Option<&str>| {
        let mut call = request(method, "/go");
        call.set_header("host", "erp.example:8080");
        call.set_header("origin", "null");
        if let Some(mode) = mode {
            call.set_header("sec-fetch-mode", mode);
        }
        serve_at(&world.factory, call, &root)
    };
    for method in ["GET", "HEAD"] {
        let response = null_from(method, Some("no-cors"));
        assert_eq!(response.status, 302, "{method} {}", response.body_text());
        assert_eq!(header_value(&response, "Access-Control-Allow-Origin"), None, "{method}");
    }
    for (method, mode) in [("GET", Some("cors")), ("POST", Some("no-cors")), ("GET", None)] {
        let response = null_from(method, mode);
        assert_eq!(response.status, 401, "{method} {mode:?}");
        assert_eq!(
            header_value(&response, "Access-Control-Allow-Origin"),
            None,
            "{method} {mode:?}"
        );
    }

    drop(world);

    // behind a proxy that rewrites Host: the forwarded origin of a believed proxy (the host sets https from its
    // X-Forwarded-Proto), or the conf webapp's URL
    let world = World::open(
        r#"<moqui-conf><webapp-list><webapp name="webroot" client-ip-header="x-forwarded-for"
            trusted-proxies="127.0.0.1" http-host="erp.example"/></webapp-list></moqui-conf>"#,
    );
    let mut proxied = request("POST", "/go");
    proxied.https = true;
    proxied.set_header("host", "127.0.0.1:8080");
    proxied.set_header("x-forwarded-host", "shop.example");
    proxied.set_header("origin", "https://shop.example");
    let proxied_response = serve_at(&world.factory, proxied.clone(), &root);
    assert_eq!(proxied_response.status, 302);
    assert_eq!(
        header_value(&proxied_response, "Access-Control-Allow-Origin").as_deref(),
        Some("https://shop.example"),
        "CORS headers follow the same decision"
    );
    let mut plain = proxied.clone();
    plain.https = false;
    assert_eq!(
        serve_at(&world.factory, plain, &root).status,
        401,
        "the proxy said http"
    );
    let mut ported = proxied.clone();
    ported.set_header("x-forwarded-port", "8443");
    assert_eq!(
        serve_at(&world.factory, ported.clone(), &root).status,
        401,
        "another port"
    );
    ported.set_header("origin", "https://shop.example:8443");
    assert_eq!(serve_at(&world.factory, ported.clone(), &root).status, 302);
    ported.peer_ip = "10.1.1.1".to_string();
    assert_eq!(
        serve_at(&world.factory, ported, &root).status,
        401,
        "a port not believed"
    );
    proxied.peer_ip = "10.1.1.1".to_string();
    assert_eq!(
        serve_at(&world.factory, proxied, &root).status,
        401,
        "not from a trusted proxy"
    );
    let mut configured = request("POST", "/go");
    configured.set_header("host", "127.0.0.1:8080");
    configured.set_header("origin", "http://erp.example:8080");
    assert_eq!(serve_at(&world.factory, configured.clone(), &root).status, 302);
    configured.set_header("origin", "http://erp.example");
    assert_eq!(serve_at(&world.factory, configured.clone(), &root).status, 401);
    configured.set_header("origin", "https://erp.example");
    assert_eq!(
        serve_at(&world.factory, configured, &root).status,
        401,
        "https is not enabled"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn script_send_json_response_writes_the_web_slot() {
    let context = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    {
        let _authz = context.disable_authz();
        crate::testing::json_fields::limited_record(&facade);
    }
    // whoever asks: an administrator of the custom fields sees every one on a screen
    crate::user::session::set_user("admin", "admin");
    let _web = crate::web::install(BTreeMap::new());
    // a record's custom fields may be limited to groups and are left out; a list of that name is no record's
    let answer = format!(
        "ec.web.sendJsonResponse({{loggedIn: true, tasks: [{{id: 1, customFields: {{shut: '{}'}}}}], customFields: ['other']}})",
        crate::testing::json_fields::SHUT_VALUE
    );
    crate::script::run_script(&answer).unwrap();
    let (status, _headers, body, sent) = crate::web::take_output();
    assert!(sent);
    assert_eq!(status, 200);
    let sent: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"loggedIn": true, "tasks": [{"id": 1}], "customFields": ["other"]})
    );

    // of a record's encrypted field, whether it is set
    let _web = crate::web::install(BTreeMap::new());
    crate::script::run_script(
        "const made = ec.entity.makeValue('moqui.test.TestSecret'); made.fooId = 'S1'; made.secretText = 'value-made'; \
         ec.web.sendJsonResponse({rows: [made]})",
    )
    .unwrap();
    let (_status, _headers, body, _sent) = crate::web::take_output();
    let sent: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"rows": [{"fooId": "S1", "secretTextIsSet": true}]})
    );
}

/// SEC-RTE-90 and MD5-5: a JSON response whose request was refused (errors a script or service added, validation errors
/// among them) is a 400 with the errors in it; one with a fault (a failure, not a refusal) is a 500, which a client's
/// outbox tries again. A text response's errors take the same status.
#[test]
fn a_json_response_is_a_400_for_a_refusal_and_a_500_for_a_fault() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let send = |fault: bool, script: &str| {
        let _web = crate::web::install(BTreeMap::new());
        if fault {
            context.message().add_fault("The database is down");
        }
        crate::script::run_script(script).unwrap();
        let (status, _headers, body, _sent) = crate::web::take_output();
        crate::context::ExecutionContext::with_current(|ec| ec.message().clear_errors());
        (status, String::from_utf8(body).unwrap())
    };
    let (status, body) = send(
        false,
        "ec.message.addValidationError(null, 'newPasswordVerify', 'update#Password', 'Field is required'); \
         ec.web.sendJsonResponse({done:false})",
    );
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("Field is required"), "{body}");
    let (status, body) = send(
        false,
        "ec.message.addError('No such order'); ec.web.sendJsonResponse({done:false})",
    );
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("No such order"), "{body}");
    let (status, body) = send(
        false,
        "ec.message.addValidationError(null, 'f', 's', 'Field is required'); ec.message.addError('No such order'); \
         ec.web.sendJsonResponse({done:false})",
    );
    assert_eq!(status, 400, "{body}");
    let (status, body) = send(
        true,
        "ec.message.addError('No such order'); ec.web.sendJsonResponse({done:false})",
    );
    assert_eq!(status, 500, "a fault with a refusal: {body}");
    assert!(body.contains("The database is down"), "{body}");
    let (status, body) = send(
        false,
        "ec.message.addError('No such order'); ec.web.sendTextResponse('all good')",
    );
    assert_eq!((status, body.as_str()), (400, "No such order\n"));
    let (status, _) = send(true, "ec.web.sendTextResponse('all good')");
    assert_eq!(status, 500);
    // a script records a caught failure as a fault with addFault, and reads it with hasFault
    let (status, body) = send(
        false,
        "ec.message.addFault('The mail server did not answer'); \
         ec.web.sendJsonResponse({fault: ec.message.hasFault()})",
    );
    assert_eq!(status, 500, "{body}");
    assert!(body.contains("\"fault\" : true"), "{body}"); // a caught sign-in or authorization refusal keeps its status, never a retried 500
    for (kind, expected) in [
        (crate::context::ErrorKind::AuthenticationRequired, 401),
        (crate::context::ErrorKind::Unauthorized, 403),
    ] {
        let _web = crate::web::install(BTreeMap::new());
        context.message().add_failure("Not for you", kind);
        crate::script::run_script("ec.web.sendJsonResponse({done: false})").unwrap();
        let (status, _headers, _body, _sent) = crate::web::take_output();
        context.message().clear_errors();
        assert_eq!(status, expected, "{kind:?}");
    }
    // which class decides: a fault over a sign-in refusal, a sign-in refusal over an authorization refusal
    use crate::context::ErrorKind;
    for (kinds, expected) in [
        ([ErrorKind::AuthenticationRequired, ErrorKind::General], 500),
        ([ErrorKind::Unauthorized, ErrorKind::AuthenticationRequired], 401),
        ([ErrorKind::Conflict, ErrorKind::Unauthorized], 403),
    ] {
        let _web = crate::web::install(BTreeMap::new());
        for kind in kinds {
            context.message().add_failure("Not now", kind);
        }
        crate::script::run_script("ec.web.sendJsonResponse({done: false})").unwrap();
        let (status, _headers, _body, _sent) = crate::web::take_output();
        context.message().clear_errors();
        assert_eq!(status, expected, "{kinds:?}");
    }
}

/// P8-08: in a request a path-only link is empty, and a full URL is the conf webapp's, never the request's `Host`.
#[test]
fn webapp_root_url_is_the_conf_webapp_and_never_the_host_header() {
    let context = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><webapp-list><webapp name="webroot" http-host="erp.example" http-port="8080"
            https-host="erp.example" https-port="8443"/></webapp-list></moqui-conf>"#,
    );
    let _entered = context.enter();
    let _web = crate::web::install(BTreeMap::new());
    let mut request = WebRequest::new("GET", "/apps/ship");
    request.set_header("host", "attacker.example");
    crate::web::set_request_info(&request);
    let conf = context.factory().webapp_root_url("webroot");
    assert_eq!(conf, "http://erp.example:8080");
    let value = |script: &str| {
        crate::script::eval_value(script)
            .map(|value| moqui_lib::object::to_plain_string(&value))
            .unwrap()
    };
    assert_eq!(value("ec.web.getWebappRootUrl(false, null)"), "");
    assert_eq!(value("ec.web.getWebappRootUrl()"), "");
    assert_eq!(value("ec.web.getWebappRootUrl(true, null)"), conf);
    assert_eq!(value("ec.web.getWebappRootUrl('webroot', null, true, false)"), conf);
    // An https link asked for from an http request needs the full URL; with no https-enabled it stays http.
    assert_eq!(value("ec.web.getWebappRootUrl(false, true)"), conf);
    let mut secure = WebRequest::new("GET", "/apps/ship");
    secure.https = true;
    crate::web::set_request_info(&secure);
    assert_eq!(value("ec.web.getWebappRootUrl(false, null)"), "");
    assert_eq!(value("ec.web.getWebappRootUrl(false, false)"), conf);
}

/// The links follow the listeners when the conf leaves `https-enabled` false (plans/archive/Runtime-Config.md §3.9): with plain
/// HTTP off and HTTPS on, an http:// link would reach nothing, so a link made with no request, a full URL asked for
/// outside a request and an https one asked for are https on `https-port`, else the HTTPS listener's port, at
/// `https-host`, else `http-host`; an http one asked for stays http. With plain HTTP on, links stay http; with
/// `https-enabled` they are https on `https-port` (443 when empty).
#[test]
fn links_follow_the_listeners_while_https_enabled_is_not_set() {
    let only_https = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><webapp-list><webapp name="webroot" http-host="erp.example" http-port="" https-enabled="false"
            https-port="" http-listen-enabled="false" https-listen-enabled="true" https-listen-port="8443"/></webapp-list></moqui-conf>"#,
    );
    let factory = only_https.factory();
    assert_eq!(factory.webapp_root_url("webroot"), "https://erp.example:8443");
    assert_eq!(
        factory.webapp_root_url_for("webroot", Some(true)),
        "https://erp.example:8443"
    );
    assert_eq!(
        factory.webapp_root_url_for("webroot", Some(false)),
        "http://erp.example:8080"
    );
    assert!(
        factory.webapp_https("webroot").is_none(),
        "no redirect to https and no refusal over http"
    );
    {
        let _entered = only_https.enter();
        assert_eq!(
            crate::web::webapp_root_url("webroot", true, None),
            "https://erp.example:8443"
        );
    }
    drop(only_https);
    let plain = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><webapp-list><webapp name="webroot" http-host="erp.example" http-port="" https-enabled="false"
            http-listen-enabled="true" https-listen-enabled="true"/></webapp-list></moqui-conf>"#,
    );
    assert_eq!(plain.factory().webapp_root_url("webroot"), "http://erp.example:8080");
    drop(plain);
    let enabled = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><webapp-list><webapp name="webroot" http-host="erp.example" https-enabled="true" https-port=""
            http-listen-enabled="true" https-listen-enabled="true" https-listen-port="8443"/></webapp-list></moqui-conf>"#,
    );
    assert_eq!(enabled.factory().webapp_root_url("webroot"), "https://erp.example");
}

/// The listeners of a server started on ports of the kernel's choosing.
struct BoundTo(&'static [(&'static str, &'static str)]);

impl crate::listeners::ListenerControl for BoundTo {
    fn listeners(&self) -> Vec<crate::listeners::ListenerInfo> {
        let row = |(name, address): &(&str, &str)| crate::listeners::ListenerInfo {
            name: (*name).to_string(),
            state: crate::startup::State::On((*address).to_string()),
            since: None,
            cause: None,
            address: Some((*address).to_string()),
            live: true,
            pending: None,
            last_error: None,
            connections: None,
            dependents: Vec::new(),
            selectors: Vec::new(),
        };
        self.0.iter().map(row).collect()
    }

    fn reconcile(
        &self,
        _request: crate::listeners::ReconcileRequest,
        _wait: std::time::Duration,
    ) -> Result<Vec<crate::listeners::Outcome>, String> {
        Ok(Vec::new())
    }

    fn reconcile_later(&self, _request: crate::listeners::ReconcileRequest, _delay: std::time::Duration) {}

    fn check_port(&self, _name: &str, _host: Option<&str>, _port: u16) -> Result<(), String> {
        Ok(())
    }
}

/// A server on port 0 is on a port of the kernel's choosing: the redirect to https and the links name that port.
#[test]
fn a_port_of_0_in_a_link_is_the_one_the_listener_is_bound_to() {
    let context = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><webapp-list><webapp name="webroot" http-host="erp.example" http-port="0" https-enabled="true"
            https-port="0" http-listen-enabled="true" https-listen-enabled="true" https-listen-port="0"/></webapp-list></moqui-conf>"#,
    );
    let factory = context.factory();
    let bound = BoundTo(&[("HTTP", "0.0.0.0:41080"), ("HTTPS", "[::]:41443")]);
    crate::listeners::install(factory, std::sync::Arc::new(bound));
    assert_eq!(
        factory.webapp_https("webroot"),
        Some((String::new(), "41443".to_string())),
        "the redirect's"
    );
    assert_eq!(factory.webapp_root_url("webroot"), "https://erp.example:41443");
    assert_eq!(
        factory.webapp_root_url_for("webroot", Some(false)),
        "http://erp.example:41080"
    );
}

/// A full URL made in a request to a host a `root-screen` names keeps the request's host, with the conf's scheme and
/// port (plans/archive/Edge-Node2.md §4.2); any other host, an odd host, a host whose root refuses the framework's routes and a
/// link made outside a request keep the conf's.
#[test]
fn webapp_root_url_keeps_a_root_screen_host_of_the_request() {
    let context = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><webapp-list><webapp name="webroot" http-host="erp.example" http-port="8080"
            https-host="erp.example" https-port="8443">
            <root-screen host=".*" location="component://webroot/screen/webroot.xml"/>
            <root-screen host="public\.sites\.example" location="component://webroot/screen/webroot.xml" framework-routes="refuse"/>
            <root-screen host="shop\.example|.*\.sites\.example" location="component://webroot/screen/webroot.xml"/>
        </webapp></webapp-list></moqui-conf>"#,
    );
    let _entered = context.enter();
    let conf = context.factory().webapp_root_url("webroot");
    assert_eq!(conf, "http://erp.example:8080");
    let full = || {
        crate::script::eval_value("ec.web.getWebappRootUrl(true, null)")
            .map(|value| moqui_lib::object::to_plain_string(&value))
            .unwrap()
    };
    let _web = crate::web::install(BTreeMap::new());
    // outside a request (a job, a mail): the conf's
    assert_eq!(crate::web::webapp_root_url("webroot", true, None), conf);
    for (host, expected) in [
        ("Shop.Example:9999", "http://shop.example:8080"),
        ("forum.sites.example", "http://forum.sites.example:8080"),
        ("attacker.example", "http://erp.example:8080"),
        ("evil.example/x.sites.example", "http://erp.example:8080"),
        // the port part must be digits: the whole header is the value checked and written, never a part of it
        ("shop.example:@evil.com", "http://erp.example:8080"),
        ("shop.example:x", "http://erp.example:8080"),
        // a host whose root refuses the framework's routes: the conf's, where the apps are
        ("public.sites.example", "http://erp.example:8080"),
    ] {
        let mut request = WebRequest::new("GET", "/");
        request.set_header("host", host);
        crate::web::set_request_info(&request);
        crate::web::set_host(host);
        assert_eq!(full(), expected, "{host}");
    }
}

/// ASVS 4.2.2: what a script says of the body's length and framing is left out of the response, which the server frames by
/// the body it sends; a header of any other name is the script's.
#[test]
fn a_scripts_framing_headers_are_not_the_responses() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let _web = crate::web::install(BTreeMap::new());
    crate::web::set_request(Arc::new(WebRequest::new("GET", "/apps/file")), bytes::Bytes::new());
    crate::script::run_script(
        "const response = ec.web.response;
        for (const [name, value] of [['Content-Length', '3'], ['transfer-encoding', 'chunked'], ['Connection', 'close'], ['Upgrade', 'x'], ['X-Kept', '1']]) {
            response.setHeader(name, value);
            response.addHeader(name, value);
        }
        response.write('the whole body')",
    )
    .unwrap();
    let (_, headers, body, _) = crate::web::take_output();
    assert_eq!(body, b"the whole body");
    let named = |name: &str| headers.iter().filter(|(key, _)| key.eq_ignore_ascii_case(name)).count();
    for framing in ["Content-Length", "Transfer-Encoding", "Connection", "Upgrade"] {
        assert_eq!(named(framing), 0, "{framing}: {headers:?}");
    }
    assert_eq!(named("X-Kept"), 2, "{headers:?}");
}

#[test]
fn script_send_error_follows_accept() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let _web = crate::web::install(BTreeMap::new());
    let mut request = WebRequest::new("GET", "/apps/ship");
    request.set_header("accept", "application/json");
    crate::web::set_request_info(&request);
    crate::script::run_script("ec.web.sendError(404, 'No labelUrl', null)").unwrap();
    let (status, headers, body, sent) = crate::web::take_output();
    assert!(sent);
    assert_eq!(status, 404);
    assert_eq!(
        headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.as_str()),
        Some("application/json;charset=UTF-8")
    );
    assert_eq!(
        String::from_utf8(body).unwrap(),
        "{'message':'No labelUrl','errorName':'Not Found','error':404,'path':'/apps/ship'}"
    );
}

#[test]
fn entity_json_has_the_primary_key_and_the_service_document_lists_enum_types() {
    let world = World::open("");
    world.load_service_rest();
    world.user("admin", Some("ADMIN"));
    world.grant_rest_schema();
    let root = webroot().to_string_lossy().into_owned();

    let anonymous = serve_at(
        &world.factory,
        request("GET", "/rest/entity.json/moqui.basic.EnumerationType"),
        &root,
    );
    assert_eq!(anonymous.status, 401, "{}", anonymous.body_text());

    let mut entity = request("GET", "/rest/entity.json/moqui.basic.EnumerationType");
    entity.set_header("authorization", basic("admin"));
    let response = serve_at(&world.factory, entity, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(response.body_text().contains("enumTypeId"), "{}", response.body_text());
    // As Java's RestSchemaUtil sends it: the schema type, and the document alone with no messages merged in.
    assert_eq!(
        header_value(&response, "Content-Type").as_deref(),
        Some("application/schema+json;charset=UTF-8")
    );
    let document: serde_json::Value = serde_json::from_str(&response.body_text()).unwrap();
    assert!(document.get("messages").is_none(), "{document}");

    let mut all = request("GET", "/rest/entity.json");
    all.set_header("authorization", basic("admin"));
    let response = serve_at(&world.factory, all, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(
        response.body_text().contains("moqui.basic.EnumerationType"),
        "catalog missing EnumerationType"
    );
    assert!(
        response.body_text().contains("moqui.security.UserAccount"),
        "catalog missing UserAccount"
    );

    let mut master = request("GET", "/rest/master.json/moqui.basic.Enumeration");
    master.set_header("authorization", basic("admin"));
    let response = serve_at(&world.factory, master, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(response.body_text().contains("enumId"), "{}", response.body_text());

    let mut service = request("GET", "/rest/service.swagger/moqui.json");
    service.set_header("authorization", basic("admin"));
    let response = serve_at(&world.factory, service, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert_eq!(
        header_value(&response, "Content-Type").as_deref(),
        Some("application/json;charset=UTF-8")
    );
    assert!(
        response.body_text().contains("\"openapi\" : \"3.1.0\""),
        "{}",
        response.body_text()
    );
    assert!(
        response.body_text().contains("\"/moqui/basic/enumTypes\""),
        "{}",
        response.body_text()
    );

    let mut yaml = request("GET", "/rest/service.swagger/moqui.yaml");
    yaml.set_header("authorization", basic("admin"));
    let response = serve_at(&world.factory, yaml, &root);
    assert_eq!(response.status, 404, "{}", response.body_text());
}

/// The schema documents need the `REST_SCHEMA` permission, as Java's `RestSchemaUtil.requireSchemaAccess`
/// does: a user without it is refused with 403, and nobody with 401.
#[test]
fn the_rest_schema_documents_need_the_rest_schema_permission() {
    let world = World::open("");
    world.load_service_rest();
    world.user("admin", None);
    let root = webroot().to_string_lossy().into_owned();

    let anonymous = serve_at(
        &world.factory,
        request("GET", "/rest/entity.json/moqui.basic.EnumerationType"),
        &root,
    );
    assert_eq!(anonymous.status, 401, "{}", anonymous.body_text());

    let mut entity = request("GET", "/rest/entity.json/moqui.basic.EnumerationType");
    entity.set_header("authorization", basic("admin"));
    let response = serve_at(&world.factory, entity, &root);
    assert_eq!(response.status, 403, "{}", response.body_text());
    assert!(
        response.body_text().contains("Not authorized for REST schema"),
        "{}",
        response.body_text()
    );

    for path in [
        "/rest/master.json/moqui.basic.Enumeration",
        "/rest/service.swagger/moqui.json",
    ] {
        let mut document = request("GET", path);
        document.set_header("authorization", basic("admin"));
        let response = serve_at(&world.factory, document, &root);
        assert_eq!(response.status, 403, "{path}: {}", response.body_text());
    }

    // admin in ADMIN, and the REST_SCHEMA grant: the document is served.
    let mut member = world.facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userId", Value::string("admin"));
    member.set("userGroupId", Value::string("ADMIN"));
    member.set("fromDate", stamp());
    member.create(&world.facade).unwrap();
    world.grant_rest_schema();
    let mut allowed = request("GET", "/rest/entity.json/moqui.basic.EnumerationType");
    allowed.set_header("authorization", basic("admin"));
    let response = serve_at(&world.factory, allowed, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(response.body_text().contains("enumTypeId"), "{}", response.body_text());
}

#[test]
fn basic_auth_writes_skip_the_session_token_but_a_cookie_session_does_not() {
    let world = World::open("");
    world.user("admin", None);
    world.enumeration_type();
    let root = webroot().to_string_lossy().into_owned();

    let mut stateless = request("POST", "/rest/e1/moqui.basic.EnumerationType");
    stateless.set_header("authorization", basic("admin"));
    stateless.set_header("content-type", "application/json");
    stateless.body = br#"{"enumTypeId":"BasicPost","description":"Basic POST"}"#.to_vec();
    let response = serve_at(&world.factory, stateless, &root);
    assert_ne!(response.status, 401, "{}", response.body_text());

    let mut login = request("POST", "/rest/login");
    login.set_header("content-type", "application/x-www-form-urlencoded");
    login.body = b"username=admin&password=secret".to_vec();
    let response = serve_at(&world.factory, login, &root);
    let cookie = header_value(&response, "Set-Cookie").expect("cookie");
    let value = cookie.split(';').next().unwrap().split_once('=').unwrap().1.to_string();
    let mut ambient = request("POST", "/rest/e1/moqui.basic.EnumerationType");
    ambient.session_cookie = Some(value);
    ambient.set_header("content-type", "application/json");
    ambient.body = br#"{"enumTypeId":"CookiePost","description":"Cookie POST"}"#.to_vec();
    let response = serve_at(&world.factory, ambient, &root);
    assert_eq!(response.status, 401, "{}", response.body_text());
}

/// `/fop/<path>` sends the screen at `<path>` as `html-print` made into a PDF, as Java's `MoquiFopServlet`.
#[test]
fn fop_sends_the_print_document_of_the_screen_as_pdf() {
    struct MarkPdf;
    impl crate::screen::PdfEngine for MarkPdf {
        fn render(&self, html: &str) -> Result<Vec<u8>, crate::context::Error> {
            let printed = html.starts_with("<!DOCTYPE html>") && html.contains("Statement body");
            Ok(format!("%PDF {printed}").into_bytes())
        }
    }
    let _pdf = crate::screen::pdf_test_lock();
    let dir = std::env::temp_dir().join(format!("moqui-screen-fop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        r#"<screen require-authentication="false"><widgets><subscreens-active/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Root/Doc.xml"),
        r#"<screen require-authentication="false"><widgets><label text="Statement body"/></widgets></screen>"#,
    )
    .unwrap();
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    crate::screen::install_pdf_engine(Arc::new(MarkPdf));

    let mut named = request("GET", "/fop/Doc");
    named.query.push(("filename".into(), "Statement 1.pdf".into()));
    let response = serve_at(&world.factory, named, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert_eq!(response.header("content-type"), Some("application/pdf"));
    assert_eq!(response.body, b"%PDF true");
    assert_eq!(
        response.header("content-disposition"),
        Some("attachment; filename=\"Statement_1.pdf\"; filename*=utf-8''Statement%201.pdf")
    );
    // with no file name the browser shows it
    let response = serve_at(&world.factory, request("GET", "/fop/Doc"), &root);
    assert_eq!(response.header("content-disposition"), Some("inline"));
    // the rest of the path is a screen path, and the plain path is still the html screen
    let response = serve_at(&world.factory, request("GET", "/fop/Missing"), &root);
    assert_eq!(response.status, 404, "{}", response.body_text());
    let response = serve_at(&world.factory, request("GET", "/Doc"), &root);
    assert!(response.body_text().contains("Statement body"));
    assert_ne!(response.header("content-type"), Some("application/pdf"));
    // no engine: the reason is the error
    crate::screen::clear_pdf_engine();
    let response = serve_at(&world.factory, request("GET", "/fop/Doc"), &root);
    assert_eq!(response.status, 500, "{}", response.body_text());
    assert!(
        response.body_text().contains("PDF is not available"),
        "{}",
        response.body_text()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// SEC-WEB-81: a request's render asks the host's check with the transition it reached, whatever render-mode extension
/// it came by, and with its extra path too after a transition that takes one, and answers the check's refusal before the
/// transition runs; a transition through the FOP servlet, and one with names after it, writing or reading, that it neither
/// declares a path-parameter for nor says it reads (allow-extra-path), is not found.
#[test]
fn the_host_is_asked_for_the_path_a_request_reached_and_its_refusal_is_answered() {
    let dir = std::env::temp_dir().join(format!("moqui-screen-reached-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        r#"<screen require-authentication="false"><widgets><subscreens-active/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Root/Form.xml"),
        r#"<screen require-authentication="false">
            <transition name="go" read-only="true" allow-extra-path="true">
                <actions><script>ec.web.sendTextResponse('ran')</script></actions>
                <default-response type="none"/>
            </transition>
            <transition name="peek" method="get">
                <actions><script>ec.web.sendTextResponse('peeked')</script></actions>
                <default-response type="none"/>
            </transition>
            <transition name="save" require-session-token="false">
                <actions><script>ec.web.sendTextResponse('saved')</script></actions>
                <default-response type="none"/>
            </transition>
            <transition name="item" require-session-token="false"><path-parameter name="itemId"/>
                <actions><script>ec.web.sendTextResponse('item ' + itemId)</script></actions>
                <default-response type="none"/>
            </transition>
            <widgets><label text="Form body"/></widgets></screen>"#,
    )
    .unwrap();
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let serve = |method: &str, path: &str, refuse: bool| {
        let seen = Arc::clone(&seen);
        let check = Box::new(move |reached: &[String]| {
            seen.lock().unwrap().push(reached.to_vec());
            refuse.then_some(crate::web::reached::PathRefusal {
                status: 429,
                retry_after: Some(7),
            })
        }) as crate::web::reached::ReachedCheck;
        crate::web::reached::with_reached_check(check, || serve_at(&world.factory, request(method, path), &root))
    };
    for (path, reached) in [
        ("/Form/go", vec!["/Form/go"]),
        ("/Form/go/x/y.text", vec!["/Form/go", "/Form/go/x/y"]),
        ("/Form/go.text", vec!["/Form/go"]),
    ] {
        seen.lock().unwrap().clear();
        assert_eq!(serve("GET", path, false).body_text(), "ran", "{path}");
        let response = serve("GET", path, true);
        assert_eq!(response.status, 429, "{path}: {}", response.body_text());
        assert_eq!(response.header("retry-after"), Some("7"), "{path}");
        let reached: Vec<String> = reached.into_iter().map(str::to_string).collect();
        assert_eq!(seen.lock().unwrap().clone(), vec![reached; 2], "{path}");
    }
    seen.lock().unwrap().clear();
    for (method, path) in [
        ("GET", "/fop/Form/go"),
        ("POST", "/Form/save/x"),
        ("GET", "/Form/peek/none.css"),
        ("POST", "/Form/item/7/none.css"),
        ("POST", "/fop/Form/save"),
    ] {
        let response = serve(method, path, false);
        assert_eq!(response.status, 404, "{path}: {}", response.body_text());
    }
    assert!(seen.lock().unwrap().is_empty(), "refused before the check");
    assert_eq!(serve("GET", "/Form/peek", false).body_text(), "peeked");
    assert_eq!(serve("POST", "/Form/save", false).body_text(), "saved");
    assert_eq!(serve("POST", "/Form/item/7", false).body_text(), "item 7");
    let _ = std::fs::remove_dir_all(&dir);
}

/// SEC-WEB-89 and v5.0.0-4.1.4: a screen renders for GET, HEAD and POST only, a transition with no method runs for those,
/// one of method `any` for PUT, PATCH and DELETE too, one of method `get` for a HEAD as well, and the sign-in transitions
/// take POST only, whatever web protection says. An OPTIONS names each one's methods and runs nothing.
#[test]
fn a_screen_and_an_any_transition_refuse_other_methods_and_sign_in_takes_post_only() {
    let dir = std::env::temp_dir().join(format!("moqui-screen-methods-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        r#"<screen require-authentication="false"><widgets><subscreens-active/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Root/Form.xml"),
        r#"<screen require-authentication="false">
            <transition name="go" method="any" read-only="true">
                <actions><script>ec.web.sendTextResponse('ran')</script></actions>
                <default-response type="none"/>
            </transition>
            <transition name="plain" read-only="true">
                <actions><script>ec.web.sendTextResponse('ran')</script></actions>
                <default-response type="none"/>
            </transition>
            <transition name="read" method="get">
                <actions><script>ec.web.sendTextResponse('ran')</script></actions>
                <default-response type="none"/>
            </transition>
            <transition name="save" method="post">
                <actions><script>ec.web.sendTextResponse('ran')</script></actions>
                <default-response type="none"/>
            </transition>
            <widgets><label text="Form body"/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(dir.join("Root/Form.css"), "a{}").unwrap();
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    let serve = |method: &str, path: &str| serve_at(&world.factory, request(method, path), &root);
    assert!(serve("GET", "/Form").body_text().contains("Form body"));
    for method in ["GET", "HEAD", "POST"] {
        assert_eq!(serve(method, "/Form/plain").body_text(), "ran", "{method}");
    }
    for method in ["PUT", "PATCH", "DELETE", "TRACE"] {
        let response = serve(method, "/Form/plain");
        assert_eq!(response.status, 405, "{method}: {}", response.body_text());
        assert_eq!(response.header("allow"), Some("GET, HEAD, POST"));
    }
    assert_eq!(serve("HEAD", "/Form/read").status, 200);
    assert_eq!(serve("POST", "/Form/read").status, 405);
    assert_eq!(serve("HEAD", "/Form/save").status, 405);
    for (path, allowed) in [
        ("/Form", Some("GET, HEAD, POST, OPTIONS")),
        ("/Form/go", Some("GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS")),
        ("/Form/plain", Some("GET, HEAD, POST, OPTIONS")),
        ("/Form/read", Some("GET, HEAD, OPTIONS")),
        ("/Form/save", Some("POST, OPTIONS")),
        ("/Form.css", Some("GET, HEAD, OPTIONS")),
        ("/Nothing", None),
    ] {
        let response = serve("OPTIONS", path);
        assert_eq!((response.status, response.header("allow")), (204, allowed), "{path}");
        assert!(response.body.is_empty(), "{path}");
    }
    for method in ["TRACE", "PUT", "PROPFIND"] {
        let response = serve(method, "/Form");
        assert_eq!(response.status, 405, "{method}: {}", response.body_text());
        assert_eq!(response.header("allow"), Some("GET, HEAD, POST, OPTIONS"));
    }
    assert_eq!(serve("PUT", "/Form/go").body_text(), "ran");
    assert_eq!(serve("TRACK", "/Form/go").status, 405);
    let webroot = webroot().to_string_lossy().into_owned();
    for path in [
        "/Login/login",
        "/SecondFactor/verifyUserAuthcFactor",
        "/ChangePassword/changePassword",
    ] {
        let response = serve_at(&world.factory, request("PUT", path), &webroot);
        assert_eq!(response.status, 405, "{path}: {}", response.body_text());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

mod agent_tools;
mod always_errors;
mod anonymous;
mod authc;
mod boxes;
mod comms_roots;
mod custom_fields;
mod db_forms;
mod decimal;
mod files;
mod form_defaults;
mod forms;
mod frame;
mod gate;
mod golden;
mod hosts;
mod html;
mod list_rows;
mod markdown;
mod menu;
mod modules;
mod notice_links;
mod number_inputs;
mod page_values;
mod print;
mod qvt;
mod refusals;
mod refused;
mod render;
mod renewed_ids;
mod root_parameters;
mod saved_finds;
mod scan;
mod servlets;
mod session_limits;
mod shell;
mod statics;
mod stream;
mod suites;
mod tarpit;
mod tui;
mod vault_pages;
mod walk;
mod watch;
mod widgets;

/// The fixture screen tree under `testdata`, as a root screen location.
fn fixture_root() -> String {
    format!("{}/src/screen/testdata/Root.xml", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn a_render_mode_parameter_of_tui_renders_standalone_json() {
    let world = World::open("");
    let root = webroot().to_string_lossy().into_owned();
    let mut asked = request("GET", "/Login");
    asked.query.push(("renderMode".to_string(), "tui".to_string()));
    let response = serve_at(&world.factory, asked, &root);
    let text = response.body_text();
    assert_eq!(response.status, 200, "{text}");
    // Without standalone the webroot shell renders, and its html is not JSON.
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}: {text}"));
    assert!(!text.contains("did not render as JSON"), "{doc}");
}

/// A request parameter named `context` (GitHub's commit status field) does not fail the request: it is not put in the
/// context, whose name it is, and the REST service still gets it among its parameters.
#[test]
fn a_parameter_named_context_reaches_a_rest_service() {
    let world = World::open(authz_conf());
    world.load_service_rest();
    world.user("admin", Some("ADMIN"));
    world.allow_entity("ADMIN");
    world.enumeration_type();
    let root = webroot().to_string_lossy().into_owned();
    let mut get = request("GET", "/rest/s1/moqui/basic/enumTypes?context=x");
    get.set_header("authorization", basic("admin"));
    let response = serve_at(&world.factory, get, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
}

/// ASVS 7.2.4: once a re-authentication's new session cookie is used, a request that was on its way with the old one is
/// sent round again to the same address of this server, with no cookie that would take the new one's place and nothing
/// of the page. The browser sends it with the cookie it has by then.
#[test]
fn a_request_with_the_id_before_a_reauthentication_is_sent_round_again() {
    let world = World::open("");
    world.user("admin", None);
    let root = webroot().to_string_lossy().into_owned();
    let cookie_of = |response: &crate::web::WebResponse| {
        header_value(response, "Set-Cookie").map(|cookie| {
            let pair = cookie.split(';').next().unwrap();
            pair.split_once('=').unwrap().1.to_string()
        })
    };
    let mut login = request("POST", "/rest/login");
    login.set_header("content-type", "application/x-www-form-urlencoded");
    login.body = b"username=admin&password=secret".to_vec();
    let response = serve_at(&world.factory, login.clone(), &root);
    let old = cookie_of(&response).expect("session cookie");
    let token = header_value(&response, "moquiSessionToken").unwrap();
    let ask = |session: &str, method: &str, path: &str| {
        let mut asked = request(method, path);
        asked.session_cookie = Some(session.to_string());
        asked.set_header("moquiSessionToken", &token);
        asked
    };
    login.session_cookie = Some(old.clone());
    let response = serve_at(&world.factory, login, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    let new = cookie_of(&response).expect("a new session cookie for the same user's sign-in");
    assert_ne!(new, old);
    // not used yet: the old cookie is taken
    assert_eq!(
        serve_at(&world.factory, ask(&old, "GET", "/ReAuth/check"), &root).status,
        200
    );
    let response = serve_at(&world.factory, ask(&new, "GET", "/ReAuth/check"), &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    for (method, path, query, to) in [
        ("GET", "/ReAuth/check", None, "/ReAuth/check"),
        (
            "POST",
            "/ReAuth/password",
            Some("a=1&b=%2F"),
            "/ReAuth/password?a=1&b=%2F",
        ),
        ("GET", "//other.example/x", None, "/other.example/x"),
        ("GET", "/\\other.example/x", None, "/other.example/x"),
    ] {
        let mut asked = ask(&old, method, path);
        asked.raw_query = query.map(str::to_string);
        let response = serve_at(&world.factory, asked, &root);
        assert_eq!(response.status, 307, "{path}");
        assert_eq!(header_value(&response, "Location").as_deref(), Some(to));
        assert_eq!(cookie_of(&response), None, "{path}");
        assert_eq!(response.body_text(), "", "{path}");
    }
}

/// SEC-WEB-84: a re-authentication at an identity provider starts only by a POST with the session token: a signed-in
/// session's POST of `/sso/reauth` without it, and a GET, are refused before anything runs.
#[test]
fn a_signed_in_sessions_sso_reauth_needs_a_post_with_its_token() {
    let world = World::open("");
    world.user("admin", None);
    let root = webroot().to_string_lossy().into_owned();
    let mut login = request("POST", "/rest/login");
    login.set_header("content-type", "application/x-www-form-urlencoded");
    login.body = b"username=admin&password=secret".to_vec();
    let response = serve_at(&world.factory, login, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    let cookie = header_value(&response, "Set-Cookie").expect("session cookie");
    let session = cookie.split(';').next().unwrap().split_once('=').unwrap().1.to_string();
    let reauth = |method: &str| {
        let mut asked = request(method, "/sso/reauth");
        asked.set_header("content-type", "application/x-www-form-urlencoded");
        asked.body = b"authFlowId=ANY&returnTo=/qapps".to_vec();
        asked.session_cookie = Some(session.clone());
        serve_at(&world.factory, asked, &root)
    };
    let response = reauth("POST");
    assert_eq!(response.status, 401, "{}", response.body_text());
    let response = reauth("GET");
    assert_eq!(response.status, 405, "{}", response.body_text());
}
