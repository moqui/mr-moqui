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

//! The second factor through the `rest.xml` transitions (`login`, `sendOtp`, `verifyOtp`) and the
//! password reset of `UserServices.xml`. The tests that read the mail sent (the email code, the reset password) are in
//! moqui-mail.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_lib::object::Value;

use super::{header_value, request, stamp, webroot, Env};
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;
use crate::screen::serve_at;
use crate::service::ServicePools;
use crate::web::WebResponse;

/// A factory with the framework services, two service workers for the async mail, an SMTP server
/// row, and the seed email templates.
pub(super) struct Flow {
    _env: Env,
    pub(super) factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
}

impl Flow {
    pub(super) fn open() -> Self {
        Self::open_with("")
    }

    /// One whose conf is `conf`.
    pub(super) fn open_with(conf: &str) -> Self {
        let env = Env::new();
        let context = ExecutionContextFactory::test_context_in(
            conf,
            ServicePools::bounded(2, 16),
            crate::context::framework_dir(),
        );
        let facade = crate::testing::open();
        context.factory().set_entity(facade.clone());
        let _entered = context.enter();
        let _authz = context.disable_authz();
        crate::service::load_definitions().unwrap();
        let flow = Self {
            _env: env,
            factory: Arc::clone(context.factory()),
            facade,
        };
        flow.row(
            "moqui.basic.email.EmailServer",
            &[
                ("emailServerId", "SYSTEM"),
                ("smtpHost", "smtp.example.com"),
                ("smtpPort", "25"),
            ],
        );
        for (id, screen, subject) in [
            ("PASSWORD_RESET", "PasswordReset.xml", "Password Reset"),
            ("SINGLE_USE_CODE", "SingleUseCode.xml", "Single Use Code"),
        ] {
            let location = format!("component://framework/screen/{screen}");
            flow.row(
                "moqui.basic.email.EmailTemplate",
                &[
                    ("emailTemplateId", id),
                    ("emailServerId", "SYSTEM"),
                    ("bodyScreenLocation", &location),
                    ("webappName", "webroot"),
                    ("fromAddress", "system@example.com"),
                    ("subject", subject),
                ],
            );
        }
        flow
    }

    fn row(&self, entity: &str, fields: &[(&str, &str)]) {
        let mut value = self.facade.make_value(entity).unwrap();
        for (name, field) in fields {
            value.set(*name, Value::string(*field));
        }
        value.create(&self.facade).unwrap();
    }

    pub(super) fn user(&self, username: &str, email: &str) {
        let stored = crate::user::hash_password("Secret1!").unwrap();
        let mut account = self.facade.make_value("moqui.security.UserAccount").unwrap();
        account.set("userId", Value::string(username));
        account.set("username", Value::string(username));
        account.set("emailAddress", Value::string(email));
        account.set("currentPassword", Value::string(stored));
        account.set("passwordHashType", Value::string("argon2"));
        account.create(&self.facade).unwrap();
    }

    /// Run `body` in a context of this factory, with a user logged in when one is named.
    fn as_user<T>(&self, username: Option<&str>, body: impl FnOnce() -> T) -> T {
        let context = self.factory.new_context();
        let _entered = context.enter();
        if let Some(username) = username {
            crate::user::internal_login_user(username).unwrap();
            // as on the account page after signing in: a factor is added only after a recent sign-in
            if let Some(user_id) = crate::user::current_user_id().unwrap() {
                crate::user::note_recent_auth(&user_id);
            }
        }
        let out = body();
        crate::user::session::reset_session();
        out
    }

    pub(super) fn post(&self, path: &str, body: &str, session: &mut Session) -> WebResponse {
        let mut post = request("POST", path);
        post.set_header("content-type", "application/x-www-form-urlencoded");
        post.body = body.as_bytes().to_vec();
        post.session_cookie = session.cookie.clone();
        if let Some(token) = &session.token {
            post.set_header("x-csrf-token", token);
        }
        let response = serve_at(&self.factory, post, &webroot().to_string_lossy());
        session.follow(&response);
        response
    }

    /// The user the server holds for `session`: empty when nobody is signed in.
    pub(super) fn signed_in(&self, session: &Session) -> String {
        crate::user::session::flush_dirty(&self.factory).unwrap();
        let cookie = session.cookie.as_deref().expect("a session cookie");
        let session_id = crate::user::verify_session_cookie(cookie)
            .unwrap()
            .expect("a session id");
        self.row_text("moqui.server.HttpSession", "sessionId", &session_id, "userId")
    }

    /// Whether `username` signs in with `password`, in a session of its own.
    fn takes_password(&self, username: &str, password: &str) -> bool {
        let body = format!("username={username}&password={password}");
        self.post("/rest/login", &body, &mut Session::default()).status == 200
    }

    fn row_text(&self, entity: &str, key: &str, id: &str, field: &str) -> String {
        let context = self.factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        self.facade
            .find(entity)
            .unwrap()
            .eq(key, Value::string(id))
            .one()
            .unwrap()
            .and_then(|row| row.get(field).map(moqui_lib::object::to_plain_string))
            .unwrap_or_default()
    }
}

/// The session cookie and CSRF token a browser would carry from one response to the next.
#[derive(Clone, Default)]
pub(super) struct Session {
    pub(super) cookie: Option<String>,
    pub(super) token: Option<String>,
}

impl Session {
    pub(super) fn follow(&mut self, response: &WebResponse) {
        if let Some(set_cookie) = header_value(response, "Set-Cookie") {
            if let Some(value) = set_cookie
                .split(';')
                .next()
                .and_then(|pair| pair.strip_prefix("moqui.session="))
            {
                self.cookie = Some(value.to_string());
            }
        }
        if let Some(token) = header_value(response, "X-CSRF-Token") {
            self.token = Some(token);
        }
    }
}

fn json(response: &WebResponse) -> serde_json::Value {
    serde_json::from_str(&response.body_text()).unwrap_or_else(|err| panic!("{err}: {}", response.body_text()))
}

fn current_totp(secret: &str) -> String {
    crate::user::totp_code_now(secret)
}

#[test]
fn rest_login_with_totp_needs_the_code_and_verify_otp_finishes_it() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let (secret, qr_uri) = flow.as_user(Some("ada"), || {
        let mut parameters = BTreeMap::new();
        parameters.insert("userId".to_string(), Value::string("ada"));
        let setup = crate::service::sync("org.moqui.impl.UserServices.setup#UserAuthcFactorTotp", &parameters).unwrap();
        let errors = crate::context::ExecutionContext::with_current(|ec| ec.message().errors().to_vec()).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        let secret = moqui_lib::object::to_plain_string(setup.get("qrSecret").expect("qrSecret"));
        let qr_uri = moqui_lib::object::to_plain_string(setup.get("qrUri").expect("qrUri"));
        let factor = crate::service::sync(
            "org.moqui.impl.UserServices.get#UserAuthcFactorInfo",
            &BTreeMap::from([("userId".to_string(), Value::string("ada"))]),
        )
        .unwrap();
        assert_eq!(factor.get("secondFactorRequired"), Some(&Value::Bool(true)));
        (secret, qr_uri)
    });
    assert_eq!(secret.len(), 32, "{secret}");
    assert!(qr_uri.starts_with("otpauth://totp/ada?secret="), "{qr_uri}");
    assert_eq!(
        flow.row_text("moqui.security.UserAuthcFactor", "userId", "ada", "factorTypeEnumId"),
        "UafTotp"
    );

    let mut session = Session::default();
    let response = flow.post("/rest/login", "username=ada&password=Secret1!", &mut session);
    assert_eq!(response.status, 200, "{}", response.body_text());
    let info = json(&response);
    assert_eq!(info["secondFactorRequired"], true, "{info}");
    assert_eq!(info["factorTypeEnumIds"], serde_json::json!(["UafTotp"]), "{info}");
    assert_eq!(info["sendableFactors"], serde_json::json!([]), "{info}");
    assert!(info.get("loggedIn").is_none(), "{info}");

    let response = flow.post("/rest/verifyOtp", "code=000000", &mut session);
    assert_eq!(response.status, 403, "{}", response.body_text());
    assert!(
        response.body_text().contains("Authentication code is not valid"),
        "{}",
        response.body_text()
    );

    let code = current_totp(&secret);
    let response = flow.post("/rest/verifyOtp", &format!("code={code}"), &mut session);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert_eq!(json(&response)["loggedIn"], true);
    assert_eq!(
        flow.row_text("moqui.security.UserAuthcFactor", "userId", "ada", "needsValidation"),
        "N"
    );
    let response = flow.post("/rest/logout", "", &mut session);
    assert_eq!(response.body_text(), "successful");

    // The code can also come with the password, in one request: a later code, as the step's own was taken
    forget_totp_step(&flow, "ada");
    let mut session = Session::default();
    let code = current_totp(&secret);
    let response = flow.post(
        "/rest/login",
        &format!("username=ada&password=Secret1!&code={code}"),
        &mut session,
    );
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert_eq!(json(&response)["loggedIn"], true);
    // Without a pre-authenticated user there is nothing to verify.
    let response = flow.post("/rest/verifyOtp", "code=123456", &mut Session::default());
    assert_eq!(response.status, 401, "{}", response.body_text());
}

/// A right code of an account that owes a new password by then does not sign in, and the answer says why, as the password's
/// own refusal does.
#[test]
fn a_sign_in_refused_after_its_code_is_a_401_with_the_reason() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let secret = flow.as_user(Some("ada"), || {
        let parameters = BTreeMap::from([("userId".to_string(), Value::string("ada"))]);
        let setup = crate::service::sync("org.moqui.impl.UserServices.setup#UserAuthcFactorTotp", &parameters).unwrap();
        moqui_lib::object::to_plain_string(setup.get("qrSecret").expect("qrSecret"))
    });
    let mut session = Session::default();
    let response = flow.post("/rest/login", "username=ada&password=Secret1!", &mut session);
    assert_eq!(
        json(&response)["secondFactorRequired"],
        true,
        "{}",
        response.body_text()
    );
    flow.as_user(None, || {
        let _authz = crate::context::ExecutionContext::with_current(|ec| ec.disable_authz()).unwrap();
        let mut account = flow.facade.make_value("moqui.security.UserAccount").unwrap();
        account.set("userId", Value::string("ada"));
        account.set("requirePasswordChange", Value::string("Y"));
        account.update(&flow.facade).unwrap();
    });

    let code = current_totp(&secret);
    let response = flow.post("/rest/verifyOtp", &format!("code={code}"), &mut session);
    assert_eq!(response.status, 401, "{}", response.body_text());
    let errors = json(&response)["errors"].to_string();
    assert!(errors.contains("requires a password change"), "{errors}");
    assert_eq!(flow.signed_in(&session), "");
}

/// Forget the step of the last authenticator code `user_id`'s factor took, as if the next code were 30 seconds on: a code
/// works once (SEC-WEB-12).
fn forget_totp_step(flow: &Flow, user_id: &str) {
    let context = flow.factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    flow.facade
        .find("moqui.security.UserAuthcFactor")
        .unwrap()
        .eq("userId", Value::string(user_id))
        .update_all([("lastTotpStep".to_string(), Value::Null)])
        .unwrap();
}

/// An authenticator code is taken once (SEC-WEB-12): the factor keeps the step of the last code taken, and the same code
/// again, from the same session or another, is not valid.
#[test]
fn an_authenticator_code_works_once() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let secret = totp_factor(&flow, "ada");
    let validate = |code: &str| {
        flow.as_user(Some("ada"), || {
            let parameters = BTreeMap::from([
                ("userId".to_string(), Value::string("ada")),
                ("code".to_string(), Value::string(code)),
            ]);
            let out =
                crate::service::sync("org.moqui.impl.UserServices.validate#UserAuthcFactorCode", &parameters).unwrap();
            out.get("verified") == Some(&Value::Bool(true))
        })
    };
    let code = current_totp(&secret);
    assert!(validate(&code));
    assert!(!flow
        .row_text("moqui.security.UserAuthcFactor", "userId", "ada", "lastTotpStep")
        .is_empty());
    assert!(!validate(&code), "the same code again");
    let mut session = Session::default();
    let response = flow.post(
        "/rest/login",
        &format!("username=ada&password=Secret1!&code={code}"),
        &mut session,
    );
    assert_ne!(json(&response)["loggedIn"], true, "{}", response.body_text());
}

/// Seed `resetPassword` and `resetPasswordSetDate` so a later service call does not send mail.
fn seed_reset_password(flow: &Flow, user_id: &str, plain: &str, set_at_ms: i64) -> String {
    let hashed = crate::user::hash_password(plain).unwrap();
    let mut account = flow
        .facade
        .find("moqui.security.UserAccount")
        .unwrap()
        .eq("userId", Value::string(user_id))
        .one()
        .unwrap()
        .expect("account");
    account.set("resetPassword", Value::string(&hashed));
    account.set("resetPasswordSetDate", crate::user::stamp_value(set_at_ms));
    account.update(&flow.facade).unwrap();
    hashed
}

#[test]
fn a_second_reset_password_inside_the_window_leaves_the_stored_reset_password() {
    let flow = Flow::open();
    flow.user("rst", "rst@example.com");
    // Inside `login/@disable-minutes` (5): `reset#Password` returns before it replaces the hash or sends mail.
    let hashed = seed_reset_password(&flow, "rst", "ResetUse1!!", crate::user::now_millis());
    let messages = flow.as_user(None, || {
        let parameters = BTreeMap::from([("username".to_string(), Value::string("rst"))]);
        crate::service::sync("org.moqui.impl.UserServices.reset#Password", &parameters).unwrap();
        crate::context::ExecutionContext::with_current(|ec| {
            assert!(ec.message().errors().is_empty(), "{:?}", ec.message().errors());
            ec.message().messages().to_vec()
        })
        .unwrap()
    });
    assert!(
        messages
            .iter()
            .any(|message| message.contains("reset password was sent")),
        "{messages:?}"
    );
    assert_eq!(
        flow.row_text("moqui.security.UserAccount", "userId", "rst", "resetPassword"),
        hashed
    );
}

#[test]
fn an_expired_reset_password_is_rejected() {
    let flow = Flow::open();
    flow.user("old", "old-reset@example.com");
    let reset = "ResetExp1!!";
    // Older than `password/@email-expire-hours` (48). The hash matches; only the set date is past.
    let hashed = seed_reset_password(&flow, "old", reset, crate::user::now_millis() - 50 * 3_600_000);
    let (out, messages) = flow.as_user(None, || {
        let parameters = BTreeMap::from([
            ("username".to_string(), Value::string("old")),
            ("oldPassword".to_string(), Value::string(reset)),
            ("newPassword".to_string(), Value::string("SecNew8!!")),
            ("newPasswordVerify".to_string(), Value::string("SecNew8!!")),
        ]);
        let out = crate::service::sync("org.moqui.impl.UserServices.update#Password", &parameters).unwrap();
        let messages = crate::context::ExecutionContext::with_current(|ec| {
            let mut all = ec.message().errors().to_vec();
            all.extend(ec.message().messages().iter().cloned());
            all
        })
        .unwrap();
        (out, messages)
    });
    assert_ne!(out.get("updateSuccessful"), Some(&Value::Bool(true)), "{out:?}");
    assert!(
        messages
            .iter()
            .any(|message| message.contains("Password could not be updated")),
        "{messages:?}"
    );
    assert_eq!(
        flow.row_text("moqui.security.UserAccount", "userId", "old", "resetPassword"),
        hashed
    );
    flow.as_user(None, || {
        crate::user::login_user("old", "SecNew8!!").unwrap_err();
        crate::user::login_user("old", "Secret1!").unwrap();
    });
}

/// A TOTP factor for `username`, as the user would set it up. Returns the secret.
fn totp_factor(flow: &Flow, username: &str) -> String {
    flow.as_user(Some(username), || {
        let parameters = BTreeMap::from([("userId".to_string(), Value::string(username))]);
        let setup = crate::service::sync("org.moqui.impl.UserServices.setup#UserAuthcFactorTotp", &parameters).unwrap();
        moqui_lib::object::to_plain_string(setup.get("qrSecret").expect("qrSecret"))
    })
}

#[test]
fn a_code_changes_only_the_password_of_the_pre_authenticated_user() {
    let flow = Flow::open();
    flow.user("mal", "mal@example.com");
    flow.user("vic", "vic@example.com");
    totp_factor(&flow, "mal");
    let vic_secret = totp_factor(&flow, "vic");
    let change = |pre_authc: &str| {
        flow.as_user(None, || {
            let _web = crate::web::install(BTreeMap::new());
            crate::user::keep_password_proof(pre_authc, crate::user::Proof::Password).unwrap();
            let parameters = BTreeMap::from([
                ("username".to_string(), Value::string("vic")),
                // Required by the service, and not vic's password: the code is meant to stand in for it.
                ("oldPassword".to_string(), Value::string("not-known")),
                ("code".to_string(), Value::string(current_totp(&vic_secret))),
                ("newPassword".to_string(), Value::string("Taken3!x")),
                ("newPasswordVerify".to_string(), Value::string("Taken3!x")),
            ]);
            let out = crate::service::sync("org.moqui.impl.UserServices.update#Password", &parameters).unwrap();
            let messages = crate::context::ExecutionContext::with_current(|ec| {
                let mut all = ec.message().errors().to_vec();
                all.extend(ec.message().messages().iter().cloned());
                ec.message().clear();
                all
            })
            .unwrap();
            (out, messages)
        })
    };
    // Pre-authenticated as mal, vic's code does not stand in for vic's old password, which is then checked.
    let (out, messages) = change("mal");
    assert_ne!(out.get("updateSuccessful"), Some(&Value::Bool(true)), "{out:?}");
    assert!(
        messages
            .iter()
            .any(|message| message.contains("Password could not be updated")),
        "{messages:?}"
    );
    flow.as_user(None, || {
        crate::user::login_user("vic", "Taken3!x").unwrap_err();
    });
    // Pre-authenticated as vic, the same code does.
    let (out, messages) = change("vic");
    assert_eq!(
        out.get("updateSuccessful"),
        Some(&Value::Bool(true)),
        "{out:?} {messages:?}"
    );
}

/// The form of the Login screen's change tab. A test's passwords need no encoding.
fn change_form(username: &str, old: &str, new: &str, verify: &str) -> String {
    format!("username={username}&oldPassword={old}&newPassword={new}&newPasswordVerify={verify}")
}

/// `Login/changePassword` signs in the user whose password the service changed.
#[test]
fn a_password_change_on_the_login_screen_signs_that_user_in() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let mut session = Session::default();
    let form = change_form("ada", "Secret1!", "Changed2!x", "Changed2!x");
    let response = flow.post("/Login/changePassword", &form, &mut session);
    assert_eq!(response.status, 302, "{}", response.body_text());
    assert_eq!(flow.signed_in(&session), "ada");
    assert!(flow.takes_password("ada", "Changed2!x"));
    assert!(!flow.takes_password("ada", "Secret1!"));
}

/// A change the service refuses signs nobody in, goes back to the change tab and leaves the password as it was.
#[test]
fn a_refused_password_change_on_the_login_screen_signs_nobody_in() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    for form in [
        change_form("ada", "Wrong9!x", "Changed2!x", "Changed2!x"),
        change_form("ada", "Secret1!", "Changed2!x", "Other3!xy"),
        "username=ada&newPassword=Changed2!x&newPasswordVerify=Changed2!x".to_string(),
    ] {
        let mut session = Session::default();
        let response = flow.post("/Login/changePassword", &form, &mut session);
        assert_eq!(flow.signed_in(&session), "", "{form}");
        let location = header_value(&response, "Location").unwrap_or_default();
        assert!(location.contains("/Login?"), "{form}: {location}");
        assert!(flow.takes_password("ada", "Secret1!"), "{form}");
    }
}

#[test]
fn a_password_change_with_a_second_factor_signs_in_only_with_the_code() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let secret = totp_factor(&flow, "ada");
    let mut session = Session::default();
    let form = change_form("ada", "Secret1!", "Changed2!x", "Changed2!x");
    flow.post("/Login/changePassword", &form, &mut session);
    assert_eq!(flow.signed_in(&session), "");
    assert!(flow.takes_password("ada", "Secret1!"));

    let form = format!("{form}&code={}", current_totp(&secret));
    flow.post("/Login/changePassword", &form, &mut session);
    assert_eq!(flow.signed_in(&session), "ada");
    assert!(flow.takes_password("ada", "Changed2!x"));
}

/// A password administrator's change of another account's password is no sign-in as that account, which is what Login As
/// is for (its permission, its audit row).
#[test]
fn a_password_administrator_stays_signed_in_as_themselves() {
    let flow = Flow::open();
    flow.user("boss", "boss@example.com");
    flow.user("ada", "ada@example.com");
    let mut member = flow.facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userId", Value::string("boss"));
    member.set("userGroupId", Value::string("ADMIN"));
    member.set("fromDate", stamp());
    member.create(&flow.facade).unwrap();
    let mut grant = flow.facade.make_value("moqui.security.UserGroupPermission").unwrap();
    grant.set("userGroupId", Value::string("ADMIN"));
    grant.set("userPermissionId", Value::string("ADMIN_PASSWORD"));
    grant.set("fromDate", stamp());
    grant.create(&flow.facade).unwrap();

    let mut session = Session::default();
    let response = flow.post("/rest/login", "username=boss&password=Secret1!", &mut session);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert_eq!(flow.signed_in(&session), "boss");
    let form = change_form("ada", "not-needed", "Changed2!x", "Changed2!x");
    flow.post("/Login/changePassword", &form, &mut session);
    assert!(flow.takes_password("ada", "Changed2!x"));
    assert_eq!(flow.signed_in(&session), "boss");

    // their own is changed as anyone's, with the old password, and they stay signed in
    let form = change_form("boss", "Secret1!", "Changed3!x", "Changed3!x");
    flow.post("/Login/changePassword", &form, &mut session);
    assert!(flow.takes_password("boss", "Changed3!x"));
    assert_eq!(flow.signed_in(&session), "boss");
}

/// The two screens that take a second factor's code sign in the user whose password the session checked, with the right
/// code only.
#[test]
fn a_second_factor_code_on_the_screens_signs_in_the_pre_authenticated_user() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let secret = totp_factor(&flow, "ada");
    for path in ["/Login/login", "/SecondFactor/verifyUserAuthcFactor"] {
        forget_totp_step(&flow, "ada");
        let mut session = Session::default();
        flow.post("/Login/login", "username=ada&password=Secret1!", &mut session);
        assert_eq!(flow.signed_in(&session), "", "{path}");
        flow.post(path, "code=000000", &mut session);
        assert_eq!(flow.signed_in(&session), "", "{path}");
        let code = current_totp(&secret);
        let response = flow.post(path, &format!("code={code}"), &mut session);
        assert_eq!(response.status, 302, "{path}: {}", response.body_text());
        assert_eq!(flow.signed_in(&session), "ada", "{path}");
    }
}

/// An email factor of `user_id`, verified: its id.
fn email_factor(flow: &Flow, user_id: &str) -> String {
    let factor_id = format!("{user_id}-mail");
    let mut factor = flow.facade.make_value("moqui.security.UserAuthcFactor").unwrap();
    factor.set("factorId", Value::string(&factor_id));
    factor.set("userId", Value::string(user_id));
    factor.set("factorTypeEnumId", Value::string("UafEmail"));
    factor.set("factorOption", Value::string(format!("{user_id}-codes@example.com")));
    factor.set("needsValidation", Value::string("N"));
    factor.set("fromDate", crate::user::stamp_value(1));
    factor.create(&flow.facade).unwrap();
    factor_id
}

/// Make the code just sent to `user_id` be `code`. Its row is the server's, with the attempt the server bound it to;
/// the code itself is only in the mail.
fn read_mail(flow: &Flow, user_id: &str, code: &str) {
    let context = flow.factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let changed = flow
        .facade
        .find("moqui.security.UserAuthcFactor")
        .unwrap()
        .eq("userId", Value::string(user_id))
        .eq("factorTypeEnumId", Value::string("UafSingleUse"))
        .condition(moqui_db::sql::Condition::is_not_null("fromFactorId"))
        .update_all([(
            "factorOption".to_string(),
            Value::string(crate::user::single_use_hash(code).unwrap()),
        )])
        .unwrap();
    assert_eq!(changed, 1, "one code was sent to {user_id}");
}

/// The Desktop, Mobile and remote terminal clients (`moqui-lib` `remote_login`) sign in by the password, `sendOtp`, then
/// the password and the code in one `/rest/login` of the same session. The code is good there, also after a wrong one,
/// and in no other session, for no other account and beside no wrong password.
#[test]
fn a_sent_code_beside_the_password_signs_in_only_in_the_session_that_asked_for_it() {
    let flow = Flow::open();
    for name in ["ada", "bob"] {
        flow.user(name, &format!("{name}@example.com"));
        email_factor(&flow, name);
    }
    let form = |name: &str, password: &str, code: &str| {
        format!("username={name}&password={password}&code={code}&createLoginKey=true&deviceName=Laptop")
    };
    let asked = |name: &str, code: &str| {
        let mut session = Session::default();
        let response = flow.post("/rest/login", &form(name, "Secret1!", ""), &mut session);
        assert_eq!(
            json(&response)["secondFactorRequired"],
            true,
            "{}",
            response.body_text()
        );
        let response = flow.post("/rest/sendOtp", &format!("factorId={name}-mail"), &mut session);
        assert!(
            json(&response)["singleUseFactorId"].is_string(),
            "{}",
            response.body_text()
        );
        read_mail(&flow, name, code);
        session
    };
    let signs_in = |session: &mut Session, form: &str| {
        let response = flow.post("/rest/login", form, session);
        response.status == 200 && json(&response)["loginKey"].is_string()
    };
    let mut own = asked("ada", "246810");
    let mut bobs = asked("bob", "135791");

    assert!(
        !signs_in(&mut Session::default(), &form("ada", "Secret1!", "246810")),
        "another session of the same account"
    );
    let mut waiting = Session::default();
    flow.post("/rest/login", &form("ada", "Secret1!", ""), &mut waiting);
    assert!(
        !signs_in(&mut waiting, &form("ada", "Secret1!", "246810")),
        "another session that waits for a code itself"
    );
    assert!(
        !signs_in(&mut bobs, &form("bob", "Secret1!", "246810")),
        "another account's"
    );
    assert!(
        !signs_in(&mut bobs, &form("bob", "Wrong9!x", "135791")),
        "a wrong password"
    );

    assert!(!signs_in(&mut own, &form("ada", "Secret1!", "000000")), "a wrong code");
    assert!(signs_in(&mut own, &form("ada", "Secret1!", "246810")));
    assert_eq!(flow.signed_in(&own), "ada");
    assert_eq!(
        flow.row_text("moqui.security.UserAccount", "userId", "ada", "successiveFailedLogins"),
        "0",
        "the right code is no failed login"
    );
}

/// The terminal's sign-in dialog over SSH gives each step a context of its own, so it carries the attempt itself.
#[test]
fn a_code_the_terminal_dialog_sent_signs_in_with_its_attempt_alone() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let factor_id = email_factor(&flow, "ada");
    let attempt = flow
        .as_user(None, || crate::user::send_login_code("ada", "Secret1!", &factor_id))
        .unwrap();
    read_mail(&flow, "ada", "246810");
    let login = |password: &str, attempt: Option<&str>| {
        flow.as_user(None, || {
            crate::user::login_with_code("ada", password, "246810", attempt)
        })
    };
    assert!(matches!(
        login("Secret1!", None),
        Ok(crate::user::CodeLogin::CodeNeeded { .. })
    ));
    login("Wrong9!x", Some(&attempt)).unwrap_err();
    assert_eq!(
        login("Secret1!", Some(&attempt)).unwrap(),
        crate::user::CodeLogin::LoggedIn
    );
}

/// A PASS sign-in is two calls in one session of the authority, the password then the code
/// (`org.moqui.public.AccountServices`), whichever frontend and transport they come by.
#[test]
fn a_sent_code_completes_the_pass_session_that_asked_for_it() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let factor_id = email_factor(&flow, "ada");
    let call = |name: &str, input: &[(&str, &str)]| {
        let input = input
            .iter()
            .map(|(name, value)| ((*name).to_string(), Value::string(*value)))
            .collect();
        let out = crate::service::sync(
            &format!("org.moqui.public.AccountServices.{name}"),
            &BTreeMap::from([("input".to_string(), Value::Map(input))]),
        );
        crate::context::ExecutionContext::with_current(|ec| ec.message().clear());
        match out.map(|mut out| out.remove("result")) {
            Ok(Some(Value::Map(result))) => format!("{result:?}"),
            other => format!("{other:?}"),
        }
    };
    let password = [("username", "ada"), ("password", "Secret1!")];
    let send = || {
        let parameters = BTreeMap::from([("factorId".to_string(), Value::string(&factor_id))]);
        crate::service::sync("org.moqui.impl.UserServices.send#ExternalAuthcCode", &parameters).unwrap();
        let errors = crate::context::ExecutionContext::with_current(|ec| ec.message().errors().to_vec()).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        read_mail(&flow, "ada", "246810");
    };
    flow.as_user(None, || {
        let _web = crate::web::install(BTreeMap::new());
        let started = call("start#Session", &password);
        assert!(started.contains("secondFactorRequired"), "{started}");
        send();
    });
    flow.as_user(None, || {
        let _web = crate::web::install(BTreeMap::new());
        call("start#Session", &password);
        let other = call("complete#Session", &[("code", "246810")]);
        assert!(
            !other.contains("\"authenticated\": Bool(true)"),
            "another session: {other}"
        );
    });
    // half a minute later: a factor gets one code in it
    flow.facade
        .find("moqui.security.UserAuthcFactor")
        .unwrap()
        .condition(moqui_db::sql::Condition::is_not_null("fromFactorId"))
        .delete_all()
        .unwrap();
    flow.as_user(None, || {
        let _web = crate::web::install(BTreeMap::new());
        call("start#Session", &password);
        send();
        call("complete#Session", &[("code", "000000")]);
        let done = call("complete#Session", &[("code", "246810")]);
        assert!(done.contains("\"authenticated\": Bool(true)"), "{done}");
    });
}

#[test]
fn wrong_codes_count_as_failed_logins_and_disable_the_account() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let secret = totp_factor(&flow, "ada");
    let failures = || {
        flow.row_text("moqui.security.UserAccount", "userId", "ada", "successiveFailedLogins")
            .parse::<i64>()
            .unwrap_or(0)
    };

    let mut session = Session::default();
    // A wrong code with the password, then wrong codes at verifyOtp: each counts.
    let response = flow.post(
        "/rest/login",
        "username=ada&password=Secret1!&code=000000",
        &mut session,
    );
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert_eq!(failures(), 1);
    for count in 2..=3 {
        let response = flow.post("/rest/verifyOtp", "code=000000", &mut session);
        assert_eq!(response.status, 403, "{}", response.body_text());
        assert_eq!(failures(), count);
    }
    assert_ne!(
        flow.row_text("moqui.security.UserAccount", "userId", "ada", "disabled"),
        "Y"
    );
    // The fourth failure disables the account, as the fourth wrong password does.
    let response = flow.post("/rest/verifyOtp", "code=000000", &mut session);
    assert_eq!(response.status, 403, "{}", response.body_text());
    assert_eq!(
        flow.row_text("moqui.security.UserAccount", "userId", "ada", "disabled"),
        "Y"
    );
    // While disabled, the right code is refused and still counted, and the password does not log in.
    let code = current_totp(&secret);
    let response = flow.post("/rest/verifyOtp", &format!("code={code}"), &mut session);
    assert_eq!(response.status, 403, "{}", response.body_text());
    assert_eq!(failures(), 5);
    let response = flow.post("/rest/login", "username=ada&password=Secret1!", &mut Session::default());
    assert_eq!(response.status, 401, "{}", response.body_text());
}

/// A desktop or mobile client (plans/archive/Mobile-Desktop.md, MD3): the REST login with `createLoginKey` and `deviceName`
/// makes that device's key, the user's device list shows it, `logout` with `revokeLoginKey` ends the key it signed in
/// with, and `revoke#UserDeviceKey` signs another device out.
#[test]
fn a_device_signs_in_by_key_is_listed_and_signs_out_by_revoking_its_key() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let device_key = |name: &str| {
        let body = format!("username=ada&password=Secret1%21&createLoginKey=true&deviceName={name}");
        let response = flow.post("/rest/login", &body, &mut Session::default());
        assert_eq!(response.status, 200, "{}", response.body_text());
        json(&response)["loginKey"].as_str().expect("a device key").to_string()
    };
    let laptop = device_key("Ada%27s%20laptop");
    let phone = device_key("Phone");
    let devices = || {
        flow.as_user(Some("ada"), || {
            let out = crate::service::sync("org.moqui.impl.UserServices.get#UserDeviceKeys", &BTreeMap::new()).unwrap();
            let Some(Value::List(list)) = out.get("deviceList") else {
                panic!("{out:?}")
            };
            list.iter()
                .map(|row| {
                    let Value::Map(row) = row else { panic!("{row:?}") };
                    let name = row.get("deviceName").map(moqui_lib::object::to_plain_string);
                    let key = row.get("loginKey").map(moqui_lib::object::to_plain_string);
                    (name.unwrap_or_default(), key.unwrap_or_default())
                })
                .collect::<Vec<_>>()
        })
    };
    let listed = devices();
    let names: Vec<&str> = listed.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(names.contains(&"Ada's laptop") && names.contains(&"Phone"), "{names:?}");

    // the laptop signs out: its key ends with the session, by the header alone (no cookie, no CSRF token)
    let mut logout = request("POST", "/rest/logout");
    logout.set_header("content-type", "application/x-www-form-urlencoded");
    logout.set_header("login_key", &laptop);
    logout.body = b"revokeLoginKey=true".to_vec();
    let response = serve_at(&flow.factory, logout, &webroot().to_string_lossy());
    assert_eq!(response.body_text(), "successful");
    // a key ends at its thruDate, now: it is refused from the next millisecond
    std::thread::sleep(std::time::Duration::from_millis(5));
    flow.as_user(None, || {
        assert!(
            crate::user::login_user_key(&laptop).is_err(),
            "the laptop's key is ended"
        );
        crate::user::login_user_key(&phone).expect("the phone's key still signs in");
    });
    let listed = devices();
    assert_eq!(listed.len(), 1, "{listed:?}");

    // the phone is signed out from another device; another user's key is not theirs to revoke
    flow.user("bob", "bob@example.com");
    let phone_hash = listed[0].1.clone();
    let refused = flow.as_user(Some("bob"), || {
        let parameters = BTreeMap::from([("loginKey".to_string(), Value::string(&phone_hash))]);
        let _ = crate::service::sync("org.moqui.impl.UserServices.revoke#UserDeviceKey", &parameters);
        crate::context::ExecutionContext::with_current(|ec| ec.message().errors().to_vec()).unwrap()
    });
    assert!(!refused.is_empty(), "bob may not revoke ada's device");
    flow.as_user(Some("ada"), || {
        let parameters = BTreeMap::from([("loginKey".to_string(), Value::string(&phone_hash))]);
        crate::service::sync("org.moqui.impl.UserServices.revoke#UserDeviceKey", &parameters).unwrap();
    });
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert!(devices().is_empty());
    flow.as_user(None, || assert!(crate::user::login_user_key(&phone).is_err()));
}

/// A device renews its key before it runs out (plans/archive/Mobile-Desktop.md §4): the new key has the device's name and a
/// full lifetime, the old one still signs in for the grace minutes, and a key that is not a device's is not renewed.
#[test]
fn a_device_renews_its_key_with_the_same_name_and_the_old_key_ends_soon() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let response = flow.post(
        "/rest/login",
        "username=ada&password=Secret1%21&createLoginKey=true&deviceName=Laptop",
        &mut Session::default(),
    );
    assert_eq!(response.status, 200, "{}", response.body_text());
    let old = json(&response)["loginKey"].as_str().expect("a device key").to_string();
    let now = crate::user::now_millis();
    let (renewed, thru) = flow
        .as_user(Some("ada"), || crate::user::renew_device_key(&old))
        .unwrap()
        .expect("the device's key is renewed");
    assert_ne!(renewed, old);
    assert!(thru - now > 89 * 24 * 3_600_000, "a full lifetime: {}", thru - now);
    flow.as_user(None, || {
        crate::user::login_user_key(&renewed).expect("the new key signs in");
        crate::user::login_user_key(&old).expect("the old key still signs in, for a few minutes");
    });
    let rows = flow
        .facade
        .find("moqui.security.UserLoginKey")
        .unwrap()
        .condition(moqui_db::sql::Condition::is_not_null("deviceName"))
        .list()
        .unwrap();
    let rows: Vec<(String, i64)> = rows
        .iter()
        .map(|row| {
            let name = row
                .get("deviceName")
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default();
            let thru = row.get("thruDate").and_then(crate::user::value_millis).unwrap_or(0);
            (name, thru)
        })
        .collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.iter().all(|(name, _)| name == "Laptop"), "{rows:?}");
    let ends = rows.iter().map(|(_, thru)| *thru).min().unwrap();
    assert!(ends - now <= 11 * 60_000, "the old key ends in minutes: {}", ends - now);

    // a session's own key, with no device, is not a device's to renew; nor is another user's
    let plain = flow.as_user(Some("ada"), || crate::user::get_login_key(None)).unwrap();
    assert!(flow
        .as_user(Some("ada"), || crate::user::renew_device_key(&plain))
        .unwrap()
        .is_none());
    flow.user("bob", "bob@example.com");
    assert!(flow
        .as_user(Some("bob"), || crate::user::renew_device_key(&renewed))
        .unwrap()
        .is_none());
}

/// An installed app's SSO sign-in ends at `/sso/appToken` (crates/moqui-core/src/service/sso_app.rs): the single-use
/// code `issue#AppCode` made, with the verifier of its challenge, is a device key once; a wrong verifier, a used code
/// and an expired one are refused.
#[test]
fn an_app_code_with_its_verifier_is_a_device_key_once() {
    let flow = Flow::open();
    flow.user("ada", "ada@example.com");
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let code_row = |code: &str, expire_offset: i64| {
        let context = flow.factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let mut row = flow.facade.make_value("moqui.security.UserAppCode").unwrap();
        row.set("codeHash", Value::string(crate::user::single_use_hash(code).unwrap()));
        row.set("userId", Value::string("ada"));
        row.set(
            "codeChallenge",
            Value::string("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"),
        );
        row.set("redirectUri", Value::string("org.moqui.desktop:/sso"));
        row.set(
            "expireDate",
            crate::user::stamp_value(crate::user::now_millis() + expire_offset),
        );
        row.create(&flow.facade).unwrap();
    };
    let exchange = |code: &str, verifier: &str| {
        let body = format!(
            "code={code}&codeVerifier={verifier}&redirectUri=org.moqui.desktop%3A%2Fsso&deviceName=Ada%27s%20laptop"
        );
        flow.post("/sso/appToken", &body, &mut Session::default())
    };
    code_row("good-code", 60_000);
    let wrong = exchange("good-code", &"x".repeat(43));
    assert_eq!(wrong.status, 400, "{}", wrong.body_text());
    // the wrong verifier used the code: the right one is too late
    assert_eq!(exchange("good-code", verifier).status, 400);

    code_row("second-code", 60_000);
    let answer = exchange("second-code", verifier);
    assert_eq!(answer.status, 200, "{}", answer.body_text());
    let key = json(&answer)["loginKey"].as_str().expect("a device key").to_string();
    flow.as_user(None, || crate::user::login_user_key(&key).expect("the key signs in"));
    let device = flow.row_text(
        "moqui.security.UserLoginKey",
        "loginKey",
        &crate::user::hash_login_key(&key).unwrap(),
        "deviceName",
    );
    assert_eq!(device, "Ada's laptop");
    assert_eq!(exchange("second-code", verifier).status, 400, "once");

    code_row("other-redirect", 60_000);
    let body = format!("code=other-redirect&codeVerifier={verifier}&redirectUri=org.evil%3A%2Fsso");
    assert_eq!(
        flow.post("/sso/appToken", &body, &mut Session::default()).status,
        400,
        "another redirect URI"
    );

    code_row("old-code", -1_000);
    assert_eq!(exchange("old-code", verifier).status, 400, "expired");
    assert_eq!(exchange("no-such-code", verifier).status, 400);
}
