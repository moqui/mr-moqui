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
use std::sync::{mpsc, Arc};
use std::time::Duration;

use base64::Engine;

use moqui_lib::object::Value;

use super::super::login;
use super::super::password::{hash_login_key, simple_hash};
use super::*;
use crate::context::ExecutionContextFactory;
use crate::entity::{EntityFacade, EntityValue};

#[test]
fn visit_urls_keep_their_parameters_but_credentials() {
    assert_eq!(
        without_secret_parameters("https://h/apps/Order?orderId=O1&password=pw&loginKey=K&api_key=A&pageIndex=2#top"),
        "https://h/apps/Order?orderId=O1&pageIndex=2#top"
    );
    // names compared decoded and without case
    assert_eq!(
        without_secret_parameters("/p?Pass%77ord=x&moquiSessionToken=T&a=1"),
        "/p?a=1"
    );
    assert_eq!(without_secret_parameters("/p?resetToken=x"), "/p");
    assert_eq!(without_secret_parameters("/p?primaryKeyId=1&&b"), "/p?primaryKeyId=1&b");
    assert_eq!(without_secret_parameters("/p#a?password=x"), "/p#a?password=x");
    assert_eq!(without_secret_parameters(""), "");
}

#[test]
fn a_session_belongs_to_its_context_and_never_leaks_to_the_next() {
    let first = ExecutionContextFactory::test_context();
    {
        let _entered = first.enter();
        set_user("U1", "ada");
        assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    }
    assert!(current_username().unwrap().is_none());
    let second = ExecutionContextFactory::test_context();
    let _entered = second.enter();
    assert!(
        current_username().unwrap().is_none(),
        "a new context starts with no user"
    );
}

#[test]
fn session_attribute_round_trip_stays_on_this_context() {
    let ctx = ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    set_session_attribute("saved", Some("yes"));
    assert_eq!(session_attribute("saved").as_deref(), Some("yes"));
    set_session_attribute("saved", None);
    assert_eq!(session_attribute("saved"), None);
}

#[test]
fn login_and_logout_rotate_the_csrf_token() {
    let ctx = ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    let anonymous = csrf_token().unwrap();
    set_user("U1", "ada");
    let after_login = csrf_token().unwrap();
    assert_ne!(anonymous, after_login);
    clear_login();
    assert_ne!(after_login, csrf_token().unwrap());
}

#[test]
fn current_username_is_none_until_a_user_is_set() {
    let ctx = ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    reset_session();
    assert!(current_username().unwrap().is_none());
    assert!(current_user_id().unwrap().is_none());
    assert!(!is_anonymous().unwrap());
    set_user("U1", "ada");
    set_locale(Some("en"));
    set_time_zone(Some("UTC"));
    set_visit("100000", "visitor-1");
    add_flash_message("saved-flash");
    save_parameter("q", "1");
    set_error_parameter("orderId", "required");
    push_screen_history("Login");
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    assert_eq!(current_user_id().unwrap().as_deref(), Some("U1"));
    assert_eq!(locale().unwrap().as_deref(), Some("en"));
    assert_eq!(time_zone().unwrap().as_deref(), Some("UTC"));
    assert_eq!(visit_id().unwrap().as_deref(), Some("100000"));
    assert_eq!(visitor_id().unwrap().as_deref(), Some("visitor-1"));
    assert_eq!(flash_messages().unwrap(), vec!["saved-flash".to_string()]);
    assert_eq!(saved_parameters().unwrap().get("q").map(String::as_str), Some("1"));
    assert_eq!(
        error_parameters().unwrap().get("orderId").map(String::as_str),
        Some("required")
    );
    assert_eq!(screen_history().unwrap(), vec!["Login".to_string()]);
    let token = csrf_token().unwrap();
    assert_eq!(token.len(), SESSION_TOKEN_BYTES * 2);
    assert_eq!(csrf_token().unwrap(), token);
    assert!(!is_anonymous().unwrap());
    clear_login();
    assert!(current_username().unwrap().is_none());
    assert!(!is_anonymous().unwrap());
    assert_eq!(visit_id().unwrap().as_deref(), Some("100000"));
    reset_session();
}

/// Set and get locale `en_GB` then `en_US`, and time zone `America/Los_Angeles` then `America/Chicago`, on a user
/// the test inserts. `US/Pacific` and `US/Central` are those zones. The zone id is what is kept.
#[test]
fn set_and_get_locale_and_time_zone_on_the_inserted_user() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    create_user(&facade, "ada", "Secret1!");
    login::internal_login_user("ada").unwrap();

    set_locale(Some("en_GB"));
    assert_eq!(locale().unwrap().as_deref(), Some("en_GB"));
    assert_eq!(crate::l10n::locale(), "en_GB");
    set_locale(Some("en_US"));
    assert_eq!(locale().unwrap().as_deref(), Some("en_US"));
    assert_eq!(crate::l10n::locale(), "en_US");

    set_time_zone(Some("America/Los_Angeles"));
    assert_eq!(time_zone().unwrap().as_deref(), Some("America/Los_Angeles"));
    assert_eq!(crate::l10n::time_zone().iana_name(), Some("America/Los_Angeles"));
    set_time_zone(Some("America/Chicago"));
    assert_eq!(time_zone().unwrap().as_deref(), Some("America/Chicago"));
    assert_eq!(crate::l10n::time_zone().iana_name(), Some("America/Chicago"));
    reset_session();
}

#[test]
fn an_account_locale_change_shows_on_the_next_request() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    set_account(&facade, "ada", Some("en_US"), None);
    let guard = bind(&factory, None, None, false).unwrap();
    login::login_user("ada", "Secret1!").unwrap();
    assert_eq!(crate::l10n::locale(), "en_US");
    let cookie = guard.session_cookie_header().unwrap();
    flush_dirty(&factory).unwrap();
    drop(guard);

    // As the Account screen saves it: the UserAccount row only, not ec.user.setLocale.
    set_account(&facade, "ada", Some("es"), Some("America/Mexico_City"));
    let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_eq!(crate::l10n::locale(), "es");
    assert_eq!(crate::l10n::time_zone().iana_name(), Some("America/Mexico_City"));
    flush_dirty(&factory).unwrap();
    drop(guard);

    // Unchanged, the columns stay clean, so the session row is not written again.
    let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_eq!(crate::l10n::locale(), "es");
    let dirty = with_session(|session| {
        session.dirty_columns.contains(&Column::Locale) || session.dirty_columns.contains(&Column::TimeZone)
    });
    assert!(!dirty);
    drop(guard);

    // Cleared on the account, the session's goes too and the request's language applies.
    set_account(&facade, "ada", None, None);
    let _guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert!(locale().unwrap().is_none());
    assert!(time_zone().unwrap().is_none());
    login::logout().unwrap();
}

fn set_account(facade: &EntityFacade, user_id: &str, locale: Option<&str>, zone: Option<&str>) {
    let mut account = facade
        .find(USER_ACCOUNT)
        .unwrap()
        .eq("userId", Value::string(user_id))
        .one()
        .unwrap()
        .unwrap();
    account.set("locale", locale.map_or(Value::Null, Value::string));
    account.set("timeZone", zone.map_or(Value::Null, Value::string));
    account.update(facade).unwrap();
}

/// A dev instance's cookie names its port, so two servers on localhost keep their own sessions in one browser; a port of
/// the kernel's choosing, a node behind an edge node and any other purpose keep the plain name.
#[test]
fn a_dev_instances_session_cookie_names_its_port() {
    let names = |purpose: &str, web: &str, more: &str| {
        let ctx = ExecutionContextFactory::test_context_with_conf(&format!(
            r#"<moqui-conf><instance purpose="{purpose}"/><webapp-list><webapp name="webroot" {web}/></webapp-list>{more}</moqui-conf>"#
        ));
        let _entered = ctx.enter();
        [true, false].map(|https| session_cookie_name(https).into_owned())
    };
    let both =
        r#"http-listen-enabled="true" http-listen-port="8080" https-listen-enabled="true" https-listen-port="8443""#;
    let plain = ["__Host-moqui.session", "moqui.session"];
    assert_eq!(
        names("dev", both, ""),
        ["__Host-moqui.session.8443", "moqui.session.8080"]
    );
    // TLS ended by a proxy in front of the one listener
    let http =
        r#"http-listen-enabled="true" http-listen-port="8081" https-listen-enabled="false" https-listen-port="8443""#;
    assert_eq!(
        names("dev", http, ""),
        ["__Host-moqui.session.8081", "moqui.session.8081"]
    );
    let free = r#"https-listen-enabled="true" https-listen-port="0""#;
    assert_eq!(names("dev", free, ""), plain);
    assert_eq!(
        names("dev", both, r#"<edge><node url="https://edge.example"/></edge>"#),
        plain
    );
    assert_eq!(names("production", both, ""), plain);
}

#[test]
fn a_bad_mac_is_an_unknown_session() {
    let (_lock, ctx, _facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let id = "ab".repeat(SESSION_ID_BYTES);
    let header = format_session_cookie(&id, false).unwrap();
    assert!(header.starts_with("moqui.session="));
    assert!(header.contains("HttpOnly"));
    assert!(header.contains("SameSite=Lax"));
    assert!(header.contains("Path=/"));
    assert!(!header.contains("Secure"));
    let secure = format_session_cookie(&id, true).unwrap();
    // over https the cookie a browser keeps only as Secure, Path=/ and with no Domain (SEC-WEB-05)
    assert!(secure.starts_with("__Host-moqui.session="), "{secure}");
    assert!(secure.contains("; Secure") && secure.contains("; Path=/"), "{secure}");
    assert!(!secure.to_ascii_lowercase().contains("domain="), "{secure}");
    let visitor = format_visitor_cookie("visitor-1", false);
    assert!(visitor.starts_with("moqui.visitor=visitor-1;"));
    assert!(visitor.contains("Max-Age=31536000"));
    assert!(visitor.contains("HttpOnly"));
    assert!(!visitor.contains("Secure"));
    assert!(format_visitor_cookie("visitor-1", true).contains("Secure"));

    let value = cookie_value(&header);
    assert_eq!(verify_session_cookie(value).unwrap().as_deref(), Some(id.as_str()));
    let bad = tamper_mac(value);
    assert!(verify_session_cookie(&bad).unwrap().is_none());
    assert!(verify_session_cookie("nope").unwrap().is_none());
    assert!(verify_session_cookie("abc.def.ghi").unwrap().is_none());

    let guard = bind(&factory, Some(&bad), None, false).unwrap();
    assert_ne!(guard.session_id(), id);
    drop(guard);
    let ghost = format_session_cookie(&id, false).unwrap();
    let guard = bind(&factory, Some(cookie_value(&ghost)), None, false).unwrap();
    assert_ne!(guard.session_id(), id);
}

/// `webapp-list/webapp[webroot]/session-config@cookie-key` has no old key to fall back on: a new key ends every session cookie and every value signed
/// with a key derived from it (`derived_cookie_key`). A derived key differs by label and is never the session MAC.
///
/// When this is fixed, this test fails: update the threat model in Attack-Surface-Data.md.
/// With no keyring (no seal), the conf's cookie key signs: a cookie is `{id}.{mac}` and a derived key is HMAC of its
/// label under the cookie key, so it is no session tag.
#[test]
fn with_no_keyring_the_conf_cookie_key_signs_and_derives() {
    let _lock = cookie_tests_lock();
    let _key = KeyGuard::install();
    let id = "cd".repeat(SESSION_ID_BYTES);
    let header = format_session_cookie(&id, false).unwrap();
    let value = cookie_value(&header).to_string();
    assert_eq!(value.matches('.').count(), 1, "no key id with no keyring: {value}");
    assert_eq!(verify_session_cookie(&value).unwrap().as_deref(), Some(id.as_str()));
    let handle = derived_cookie_key("handle").unwrap();
    assert_ne!(handle, derived_cookie_key("mcp").unwrap());
    let (_, tag) = value.split_once('.').unwrap();
    assert_ne!(URL_SAFE_NO_PAD.decode(tag).unwrap(), handle);
}

/// A scratch runtime's keeper, unsealed under the dev seal, and an in-memory database: a keyring for a test.
fn test_ring(label: &str) -> (Arc<crate::seal::Keeper>, EntityFacade, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("moqui-session-ring-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let keeper = crate::seal::Keeper::open(
        &crate::seal::file::path_in(&dir),
        crate::seal::SealConf::with_purpose("dev"),
    )
    .unwrap();
    keeper.start(crate::seal::Mode::Unattended).unwrap();
    (Arc::new(keeper), crate::testing::open(), dir)
}

/// A rotation of the session key (plans/archive/Sealed-Secrets.md S2) keeps every session: a cookie names the generation of
/// the key that signed it, one signed by the previous version is accepted until that version's lifetime ends, also
/// after two rotations in a row, and an emergency rotation refuses it at once. Before S2 a new cookie key ended every
/// session (the gap this test pinned).
#[test]
fn a_rotated_session_key_keeps_every_session_cookie_until_an_emergency() {
    let _lock = cookie_tests_lock();
    let _key = KeyGuard::install();
    let (keeper, facade, dir) = test_ring("rotate");
    let id = "ce".repeat(SESSION_ID_BYTES);
    crate::seal::keyring::with_test_ring(Arc::clone(&keeper), facade.clone(), || {
        let first = cookie_value(&format_session_cookie(&id, false).unwrap()).to_string();
        assert!(first.contains(".1."), "{first}");
        assert_eq!(verify_session_cookie(&first).unwrap().as_deref(), Some(id.as_str()));

        crate::seal::keyring::rotate(&keeper, &facade, crate::seal::keyring::SESSION, false).unwrap();
        crate::seal::keyring::rotate(&keeper, &facade, crate::seal::keyring::SESSION, false).unwrap();
        let third = cookie_value(&format_session_cookie(&id, false).unwrap()).to_string();
        assert!(third.contains(".3."), "{third}");
        assert_eq!(verify_session_cookie(&first).unwrap().as_deref(), Some(id.as_str()));
        assert_eq!(verify_session_cookie(&third).unwrap().as_deref(), Some(id.as_str()));
        // a cookie that names another generation than the one that signed it is no session
        assert!(verify_session_cookie(&first.replace(".1.", ".3.")).unwrap().is_none());

        crate::seal::keyring::rotate(&keeper, &facade, crate::seal::keyring::SESSION, true).unwrap();
        assert!(verify_session_cookie(&first).unwrap().is_none());
        assert!(verify_session_cookie(&third).unwrap().is_none());
        let fourth = cookie_value(&format_session_cookie(&id, false).unwrap()).to_string();
        assert_eq!(verify_session_cookie(&fourth).unwrap().as_deref(), Some(id.as_str()));
    });
    let _ = std::fs::remove_dir_all(dir);
}

/// A cookie from before the keyring has no key id: it is checked under the conf's cookie key while the keyring's first
/// `session` version verifies, and not after an emergency rotation.
#[test]
fn a_session_cookie_with_no_key_id_is_read_under_the_conf_key() {
    let _lock = cookie_tests_lock();
    let _key = KeyGuard::install();
    let id = "cf".repeat(SESSION_ID_BYTES);
    let before = cookie_value(&format_session_cookie(&id, false).unwrap()).to_string();
    let (keeper, facade, dir) = test_ring("legacy");
    crate::seal::keyring::with_test_ring(Arc::clone(&keeper), facade.clone(), || {
        assert_eq!(verify_session_cookie(&before).unwrap().as_deref(), Some(id.as_str()));
        crate::seal::keyring::rotate(&keeper, &facade, crate::seal::keyring::SESSION, false).unwrap();
        assert_eq!(verify_session_cookie(&before).unwrap().as_deref(), Some(id.as_str()));
        crate::seal::keyring::rotate(&keeper, &facade, crate::seal::keyring::SESSION, true).unwrap();
        assert!(verify_session_cookie(&before).unwrap().is_none());
    });
    let _ = std::fs::remove_dir_all(dir);
}

/// The links of a lost factor's recovery (`FactorRecovery.js` `pageLink`, whose spec reads these names in the mails) have
/// their token in a parameter that the stored visit leaves out, of its request and of its referrer.
#[test]
fn a_visit_keeps_no_token_of_a_recovery_link() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let _request = VisitRequestGuard::set(VisitRequest {
        url: "https://erp.example.com/FactorRecovery?startToken=followed-secret&page=1".to_string(),
        referrer: "https://erp.example.com/FactorRecovery?cancelToken=cancel-secret".to_string(),
        user_agent: "Firefox/140.0".to_string(),
        locale: "de_DE".to_string(),
        client_ip: "203.0.113.9".to_string(),
    });
    let _guard = bind(ctx.factory(), None, None, false).unwrap();
    set_user("ada", "ada");
    start_deferred_visit().unwrap();
    let visit = facade
        .find(VISIT)
        .unwrap()
        .eq("visitId", Value::string(visit_id().unwrap().unwrap()))
        .one()
        .unwrap()
        .unwrap();
    let (request, referrer) = (text(&visit, "initialRequest"), text(&visit, "initialReferrer"));
    assert!(
        request.starts_with("https://erp.example.com/FactorRecovery") && request.contains("page=1"),
        "{request}"
    );
    assert!(!request.contains("secret"), "{request}");
    assert!(
        referrer.contains("/FactorRecovery") && !referrer.contains("secret"),
        "{referrer}"
    );
}

/// A visit records the request that starts it, as Java's; a user ends another session of theirs by its visit (its
/// row goes, its live copy is retired, so its cookie starts over signed out, and the Visit gets its thruDate), but
/// not the current one and not another user's.
#[test]
fn a_user_ends_another_session_of_theirs_by_its_visit() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let other_browser = |user: &'static str| {
        let factory = Arc::clone(&factory);
        std::thread::spawn(move || {
            let ctx = factory.new_context();
            let _entered = ctx.enter();
            let _request = VisitRequestGuard::set(VisitRequest {
                url: format!("https://erp.example.com/qapps?{}", "x".repeat(300)),
                referrer: "https://example.com/start".to_string(),
                user_agent: "Firefox/140.0".to_string(),
                locale: "de_DE".to_string(),
                client_ip: "203.0.113.9".to_string(),
            });
            let guard = bind(&factory, None, None, false).unwrap();
            set_user(user, user);
            start_deferred_visit().unwrap();
            flush_dirty(&factory).unwrap();
            (
                guard.session_cookie_header().unwrap(),
                guard.session_id(),
                visit_id().unwrap().unwrap(),
            )
        })
        .join()
        .unwrap()
    };
    let (b_cookie, b_id, b_visit) = other_browser("ada");
    let (_, _, bob_visit) = other_browser("bob");
    let visit = facade
        .find(VISIT)
        .unwrap()
        .eq("visitId", Value::string(&b_visit))
        .one()
        .unwrap()
        .unwrap();
    for (field, expected) in [
        ("userId", "ada"),
        ("sessionId", b_id.as_str()),
        ("webappName", "webroot"),
        ("initialLocale", "de_DE"),
        ("initialReferrer", "https://example.com/start"),
        ("initialUserAgent", "Firefox/140.0"),
        ("clientIpAddress", "203.0.113.9"),
        ("clientHostName", "203.0.113.9"),
    ] {
        assert_eq!(text(&visit, field), expected, "{field}");
    }
    assert_eq!(
        text(&visit, "initialRequest").chars().count(),
        255,
        "cut to 255 as Java"
    );
    assert!(!text(&visit, "serverHostName").is_empty() && !text(&visit, "serverIpAddress").is_empty());

    // this browser: Ada again
    let guard = bind(&factory, None, None, false).unwrap();
    set_user("ada", "ada");
    start_deferred_visit().unwrap();
    let a_visit = visit_id().unwrap().unwrap();
    assert!(end_user_visit(&a_visit)
        .unwrap_err()
        .to_string()
        .contains("current session"));
    assert!(end_user_visit(&bob_visit)
        .unwrap_err()
        .to_string()
        .contains("not one of yours"));
    assert!(end_user_visit("NoSuchVisit").is_err());
    assert_eq!(end_user_visit(&b_visit).unwrap(), 1);
    let ended = facade
        .find(VISIT)
        .unwrap()
        .eq("visitId", Value::string(&b_visit))
        .one()
        .unwrap()
        .unwrap();
    assert!(ended.get("thruDate").is_some_and(|value| !value.is_null()));
    assert!(
        load_session_optional(&facade, &b_id).is_none(),
        "the session row is gone"
    );
    assert!(lock_sessions(&factory)
        .sessions
        .get(&b_id)
        .is_some_and(|live| live.retired));
    assert_eq!(end_user_visit(&b_visit).unwrap(), 0, "nothing left to end");
    drop(guard);
    // the other browser's next request starts over, signed out
    let factory_b = Arc::clone(&factory);
    let (id_after, user_after) = std::thread::spawn(move || {
        let ctx = factory_b.new_context();
        let _entered = ctx.enter();
        let guard = bind(&factory_b, Some(cookie_value(&b_cookie)), None, false).unwrap();
        (guard.session_id(), current_user_id().unwrap())
    })
    .join()
    .unwrap();
    assert_ne!(id_after, b_id);
    assert_eq!(user_after, None);
}

/// ASVS 8.2.4: `ipAllowed`, asked at each credential's sign-in, holds for the session the sign-in began. The session
/// goes on from any address the account's or a group's list allows; used from another, its login ends, so it is signed out
/// where it was too. A list set or narrowed since, on the account or on a group, holds from the next request. Work with no
/// address (the server's own, a PASS site's) is not checked, and a user held to no list goes on from anywhere.
#[test]
fn an_open_session_is_held_to_the_addresses_its_account_is_allowed() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    create_user(&facade, "free", "Secret1!");
    let _authz = login::without_authz();
    let set = |entity: &str, key: &str, id: &str, list: Option<&str>| {
        let mut value = facade
            .find(entity)
            .unwrap()
            .eq(key, Value::string(id))
            .one()
            .unwrap()
            .unwrap();
        value.set("ipAllowed", list.map_or(Value::Null, Value::string));
        value.update(&facade).unwrap();
    };
    let on_account = |list: Option<&str>| set("moqui.security.UserAccount", "userId", "ada", list);
    let on_group = |list: Option<&str>| set("moqui.security.UserGroup", "userGroupId", "OFFICE", list);
    let mut group = facade.make_value("moqui.security.UserGroup").unwrap();
    group.set("userGroupId", Value::string("OFFICE"));
    group.create(&facade).unwrap();
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string("OFFICE"));
    member.set("userId", Value::string("ada"));
    member.set("fromDate", login::stamp_value(1));
    member.create(&facade).unwrap();
    // one request with `cookie` (a sign-in as `user` when none) from `address`: the cookie, and who it is signed in as
    let request = |address: &str, cookie: Option<&str>, user: &str| {
        let context = factory.new_context();
        let _entered = context.enter();
        let _request = VisitRequestGuard::set(VisitRequest {
            client_ip: address.to_string(),
            ..VisitRequest::default()
        });
        let guard = bind(&factory, cookie, None, false).unwrap();
        if cookie.is_none() {
            set_user(user, user);
        }
        let header = guard.session_cookie_header().unwrap();
        (cookie_value(&header).to_string(), current_username().unwrap())
    };
    let signs_in = |user: &str| request("10.1.2.3", None, user).0;
    let who = |address: &str, cookie: &str| request(address, Some(cookie), "").1;
    let ada = Some("ada".to_string());

    on_account(Some("10.1.*.*,192.168.0.9"));
    let cookie = signs_in("ada");
    assert_eq!(who("10.1.2.3", &cookie), ada);
    assert_eq!(who("192.168.0.9", &cookie), ada, "another address the list allows");
    assert_eq!(who("", &cookie), ada, "the server's own work has no address");
    assert_eq!(who("203.0.113.9", &cookie), None, "an address the list leaves out");
    assert_eq!(who("10.1.2.3", &cookie), None, "and the login ended");

    let cookie = signs_in("ada");
    on_account(Some("192.168.0.9"));
    assert_eq!(who("10.1.2.3", &cookie), None, "the list was narrowed under it");

    on_account(None);
    let (cookie, free) = (signs_in("ada"), signs_in("free"));
    assert_eq!(who("203.0.113.9", &cookie), ada, "held to no list");
    on_group(Some("10.1.*.*"));
    assert_eq!(who("10.1.2.3", &cookie), ada);
    assert_eq!(who("203.0.113.9", &cookie), None, "a group of the user's has a list");
    assert_eq!(who("203.0.113.9", &free).as_deref(), Some("free"), "a user not in it");
}

/// An administrator's revocation (impl-admin P4, F4, F42): every session and open visit of another user ends at once, on
/// this server and by the cluster notice, while the caller's own session stays; and a live session of an account
/// disabled for good signs out on its next request, where a tarpit lock (disabled with a time) leaves it signed in.
#[test]
fn every_session_of_a_user_ends_and_a_disabled_account_signs_out() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    let browser = |factory: &Arc<ExecutionContextFactory>| {
        let factory = Arc::clone(factory);
        std::thread::spawn(move || {
            let ctx = factory.new_context();
            let _entered = ctx.enter();
            let guard = bind(&factory, None, None, false).unwrap();
            login::login_user("ada", "Secret1!").unwrap();
            start_deferred_visit().unwrap();
            flush_dirty(&factory).unwrap();
            (
                guard.session_cookie_header().unwrap(),
                guard.session_id(),
                visit_id().unwrap().unwrap(),
            )
        })
        .join()
        .unwrap()
    };
    let signed_in = |factory: &Arc<ExecutionContextFactory>, cookie: String| {
        let factory = Arc::clone(factory);
        std::thread::spawn(move || {
            let ctx = factory.new_context();
            let _entered = ctx.enter();
            let _guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
            current_user_id().unwrap()
        })
        .join()
        .unwrap()
    };
    let (first_cookie, first_id, first_visit) = browser(&factory);
    let (second_cookie, _, _) = browser(&factory);
    // the administrator's own request: another user, whose session is kept
    let guard = bind(&factory, None, None, false).unwrap();
    set_user("root", "root");
    assert!(end_user_sessions("", None).is_err());
    assert_eq!(end_user_sessions("ada", Some(&[])).unwrap(), 0);
    assert_eq!(end_user_sessions("ada", None).unwrap(), 2);
    assert_eq!(
        current_user_id().unwrap().as_deref(),
        Some("root"),
        "the caller's own session stays"
    );
    drop(guard);
    let ended = facade
        .find(VISIT)
        .unwrap()
        .eq("visitId", Value::string(&first_visit))
        .one()
        .unwrap()
        .unwrap();
    assert!(ended.get("thruDate").is_some_and(|value| !value.is_null()));
    assert!(load_session_optional(&facade, &first_id).is_none());
    assert_eq!(signed_in(&factory, first_cookie), None);
    assert_eq!(signed_in(&factory, second_cookie), None);

    // a tarpit lock leaves a live session signed in; a permanent disable ends it at the next request
    let (cookie, _, _) = browser(&factory);
    let mut account = facade
        .find(USER_ACCOUNT)
        .unwrap()
        .eq("userId", Value::string("ada"))
        .one()
        .unwrap()
        .unwrap();
    account.set("disabled", Value::string("Y"));
    account.set("disabledDateTime", login::now_value());
    account.update(&facade).unwrap();
    assert_eq!(signed_in(&factory, cookie.clone()).as_deref(), Some("ada"));
    account.set("disabledDateTime", Value::Null);
    account.update(&facade).unwrap();
    assert_eq!(signed_in(&factory, cookie), None);
}

/// An emergency rotation ends every account's sessions, and with them what a sign-in by a password stands on (an SSH
/// connection's); a sign-in after it stands.
#[test]
fn every_session_ends_with_every_sign_in_by_a_password() {
    use crate::user::standing::PasswordStanding;
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    for user in ["ada", "bob"] {
        create_user(&facade, user, "Secret1!");
    }
    let ada_factory = Arc::clone(&factory);
    let session_id = std::thread::spawn(move || {
        let ctx = ada_factory.new_context();
        let _entered = ctx.enter();
        let guard = bind(&ada_factory, None, None, false).unwrap();
        login::login_user("ada", "Secret1!").unwrap();
        start_deferred_visit().unwrap();
        flush_dirty(&ada_factory).unwrap();
        guard.session_id()
    })
    .join()
    .unwrap();
    let standing = |user: &str| PasswordStanding::of(user).unwrap().unwrap();
    let before = ["ada", "bob"].map(|user| (user, standing(user)));

    let ended = end_every_session(&factory, &facade).unwrap();
    assert_eq!((ended.accounts, ended.sessions, ended.accounts_not_ended), (1, 1, 0));
    assert!(load_session_optional(&facade, &session_id).is_none());
    for (user, standing) in &before {
        assert!(!standing.holds(user).unwrap(), "{user}, who has no session row, too");
    }
    assert!(standing("bob").holds("bob").unwrap());
}

/// A browser's pushes end with its session: with one session of the user its own subscription goes, with every session
/// all but the asking browser's, one that names no visit too; a native app's registration is its device key's.
#[test]
fn a_browsers_pushes_end_with_its_session_and_an_apps_do_not() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    const DEVICE: &str = "moqui.security.user.WebPushSubscription";
    let guard = bind(&factory, None, None, false).unwrap();
    set_user("ada", "ada");
    start_deferred_visit().unwrap();
    let here = visit_id().unwrap().unwrap();
    for visit in ["V_ONE", "V_TWO"] {
        let mut row = facade.make_value(VISIT).unwrap();
        row.set("visitId", Value::string(visit));
        row.set("userId", Value::string("ada"));
        row.create(&facade).unwrap();
    }
    for (id, provider, visit) in [
        ("HERE", "PushWeb", Some(here.as_str())),
        ("ONE", "PushWeb", Some("V_ONE")),
        ("TWO", "PushWeb", Some("V_TWO")),
        ("NO_VISIT", "PushWeb", None),
        ("APP", "PushFcm", Some("V_TWO")),
    ] {
        let mut row = facade.make_value(DEVICE).unwrap();
        row.set("webPushSubscriptionId", Value::string(id));
        row.set("userId", Value::string("ada"));
        row.set("pushProviderEnumId", Value::string(provider));
        row.set("endpointHash", Value::string(id));
        row.set("visitId", visit.map_or(Value::Null, Value::string));
        row.create(&facade).unwrap();
    }
    let left = || {
        let rows = facade
            .find(DEVICE)
            .unwrap()
            .order_by("webPushSubscriptionId", false)
            .list()
            .unwrap();
        rows.iter()
            .map(|row| text(row, "webPushSubscriptionId"))
            .collect::<Vec<_>>()
    };
    end_user_sessions("ada", Some(&["V_ONE".to_string()])).unwrap();
    assert_eq!(left(), ["APP", "HERE", "NO_VISIT", "TWO"]);
    end_user_sessions("ada", None).unwrap();
    assert_eq!(left(), ["APP", "HERE"]);
    drop(guard);
}

/// A browser's pushes and the session it has now: a new id after a re-authentication is the same session, whose pushes go
/// on; one that sat idle keeps them; one that a limit ended (`absolute-hours`, `max-per-user`) does not, and the browser
/// that signed in goes on with its own.
#[test]
fn a_browsers_pushes_go_on_under_a_new_id_and_end_with_a_session_a_limit_ended() {
    let (_lock, ctx, facade, _key) = setup_with(r#"timeout="60" absolute-hours="8" max-per-user="2""#);
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    const DEVICE: &str = "moqui.security.user.WebPushSubscription";
    // a sign-in in a browser that gets pushes: its session's id and cookie
    let sign_in = |browser: &str, minutes_ago: i64| {
        let _request = RequestSessionScope::begin();
        note_page(true);
        let guard = bind(&factory, None, None, false).unwrap();
        login::login_user("ada", "Secret1!").unwrap();
        start_deferred_visit().unwrap();
        let mut row = facade.make_value(DEVICE).unwrap();
        row.set("webPushSubscriptionId", Value::string(browser));
        row.set("userId", Value::string("ada"));
        row.set("pushProviderEnumId", Value::string("PushWeb"));
        row.set("endpointHash", Value::string(browser));
        row.set("visitId", Value::string(visit_id().unwrap().unwrap()));
        row.create(&facade).unwrap();
        end_over_max_per_user();
        let (id, cookie) = (guard.session_id(), guard.session_cookie_header().unwrap());
        drop(guard);
        flush_dirty(&factory).unwrap();
        lock_sessions(&factory).sessions.get_mut(&id).unwrap().last_access = now_millis() - minutes_ago * 60_000;
        (id, cookie)
    };
    let gets = |browser: &str| {
        facade
            .find(DEVICE)
            .unwrap()
            .eq("webPushSubscriptionId", Value::string(browser))
            .one()
            .unwrap()
            .is_some()
    };
    // over the limit for an account, the one used longest ago ends
    sign_in("LAPTOP", 30);
    let (_, cookie) = sign_in("PHONE", 20);
    assert!(gets("LAPTOP") && gets("PHONE"));
    sign_in("DESK", 10);
    assert!(!gets("LAPTOP") && gets("PHONE") && gets("DESK"));

    // a re-authentication, and the first request with the new id, which ends the old one
    let (id, cookie) = {
        let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        crate::user::factor::reauthenticate("Secret1!", "").unwrap();
        (guard.session_id(), guard.session_cookie_header().unwrap())
    };
    let visit = {
        let _guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        visit_id().unwrap().unwrap()
    };
    assert!(gets("PHONE"));
    let row = facade.find(DEVICE).unwrap();
    let row = row
        .eq("webPushSubscriptionId", Value::string("PHONE"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text(&row, "visitId"), visit);

    // past the absolute limit
    flush_dirty(&factory).unwrap();
    age(&factory, &id, 8 * HOUR + 1_000);
    expire_idle(&factory).unwrap();
    assert!(!gets("PHONE") && gets("DESK"));
    // only idle
    for live in lock_sessions(&factory).sessions.values_mut() {
        live.last_access = now_millis() - 2 * HOUR;
    }
    expire_idle(&factory).unwrap();
    assert!(gets("DESK"));
}

/// Another server ended a session this one holds live (its `end#UserVisit` deleted the row and published
/// `session-end`): the live copy is dropped, so its cookie starts over signed out and no flush writes the row back.
#[test]
fn a_session_ended_on_another_server_is_dropped_here() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let browser = Arc::clone(&factory);
    let (cookie, id) = std::thread::spawn(move || {
        let ctx = browser.new_context();
        let _entered = ctx.enter();
        let guard = bind(&browser, None, None, false).unwrap();
        set_user("ada", "ada");
        flush_dirty(&browser).unwrap();
        (guard.session_cookie_header().unwrap(), guard.session_id())
    })
    .join()
    .unwrap();
    assert!(load_session_optional(&facade, &id).is_some());
    // the other server's end#UserVisit: its row goes, then the message arrives here
    delete_session_row(&facade, &id).unwrap();
    let message = crate::notify::TopicMessage {
        origin_id: "another-server".to_string(),
        message_id: crate::entity::uuid_v4().unwrap(),
        body: serde_json::json!({ "sessionIds": [id] }),
    };
    crate::cluster::apply_remote(&facade, crate::notify::SESSION_END, &message).unwrap();
    assert!(lock_sessions(&factory)
        .sessions
        .get(&id)
        .is_some_and(|live| live.retired));
    assert!(!adopt_presented(&factory, &id, false).unwrap());
    let browser = Arc::clone(&factory);
    let (id_after, user_after) = std::thread::spawn(move || {
        let ctx = browser.new_context();
        let _entered = ctx.enter();
        let guard = bind(&browser, Some(cookie_value(&cookie)), None, false).unwrap();
        (guard.session_id(), current_user_id().unwrap())
    })
    .join()
    .unwrap();
    assert_ne!(id_after, id);
    assert_eq!(user_after, None);
    flush_dirty(&factory).unwrap();
    assert!(load_session_optional(&facade, &id).is_none(), "not written back");
}

/// A tab of the session `id` that shows a record.
fn open_tab(facade: &EntityFacade, id: &str) {
    use crate::watch::{Credential, Part, TabKey};
    let watches = facade.watches();
    let part = Part {
        key: TabKey {
            user: Arc::from("ada"),
            tab: Arc::from(format!("tab-{id}")),
        },
        credential: Credential::Session(Arc::from(id)),
        scope: Arc::from("page"),
        load: 1,
    };
    assert!(watches.register(part, watches.seen_now(vec![(1, 1)], Vec::new())));
}

/// What the tabs of a session watch ends when somebody else goes on in its place (Login as), and goes along when it is the same
/// user's under another id.
#[test]
fn the_watches_of_a_session_go_on_with_the_same_user_alone() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let watches = facade.watches();
    let ends = |id: &str, to: &str, follows: bool| {
        let message = crate::notify::TopicMessage {
            origin_id: "another-server".to_string(),
            message_id: crate::entity::uuid_v4().unwrap(),
            body: serde_json::json!({ "sessionIds": [id], "movedTo": to, "follows": follows }),
        };
        crate::cluster::apply_remote(&facade, crate::notify::SESSION_END, &message).unwrap();
    };
    open_tab(&facade, "watch-login-as");
    ends("watch-login-as", "watch-other-user", false);
    assert_eq!(watches.stats().tabs, 0);
    open_tab(&facade, "watch-renewed");
    ends("watch-renewed", "watch-renewed-2", true);
    assert_eq!(watches.clear_session("watch-renewed"), 0);
    assert_eq!(watches.clear_session("watch-renewed-2"), 1);
}

/// Another server ended every session of a user, or a visit of theirs: one that this server began and has not written yet,
/// which that one could not name, ends here too, and the one it says is kept goes on.
#[test]
fn sessions_ended_on_another_server_by_their_user_end_here() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let begun = |user: &str, visit: Option<&str>| {
        let guard = bind(&factory, None, None, false).unwrap();
        set_user(user, user);
        if let Some(visit) = visit {
            set_visit(visit, "visitor");
        }
        guard.session_id()
    };
    let (first, kept, other) = (begun("ada-4", None), begun("ada-4", None), begun("bob-4", Some("V-4")));
    let ends = |body: Json| {
        let message = crate::notify::TopicMessage {
            origin_id: "another-server".to_string(),
            message_id: crate::entity::uuid_v4().unwrap(),
            body,
        };
        crate::cluster::apply_remote(&facade, crate::notify::SESSION_END, &message).unwrap();
    };
    let live = |id: &String| lock_sessions(&factory).is_live(id);
    ends(serde_json::json!({ "ofUser": "ada-4", "except": [kept] }));
    assert_eq!([live(&first), live(&kept), live(&other)], [false, true, true]);
    ends(serde_json::json!({ "ofVisits": ["V-4"] }));
    assert_eq!([live(&kept), live(&other)], [true, false]);
    ends(serde_json::json!({ "ofEverybody": true, "except": [] }));
    assert!(!live(&kept));
    flush_dirty(&factory).unwrap();
    assert!([first, kept, other]
        .iter()
        .all(|id| load_session_optional(&facade, id).is_none()));
}

/// A session that ended while a request of it ran stays ended, also when the server no longer has it in memory; one that
/// only left the memory comes back with what the request changed.
#[test]
fn a_session_out_of_memory_comes_back_only_with_its_row() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    for ended in [false, true] {
        let guard = bind(&factory, None, None, false).unwrap();
        save_parameter("color", "blue");
        let cookie = guard.session_cookie_header().unwrap();
        drop(guard);
        flush_dirty(&factory).unwrap();
        let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        let id = guard.session_id();
        lock_sessions(&factory).sessions.remove(&id);
        if ended {
            delete_session_row(&facade, &id).unwrap();
        }
        save_parameter("size", "large");
        drop(guard);
        flush_dirty(&factory).unwrap();
        assert_eq!(load_session_optional(&facade, &id).is_some(), !ended);
        let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        assert_eq!(guard.session_id() == id, !ended);
        assert_eq!(saved_parameters().unwrap().contains_key("size"), !ended);
    }
}

/// HL-018: another server ended a session this one holds live, and its `session-end` was lost in a cluster gap. The
/// clear of every entity cache that peer sends after the gap retires it, in one query over the live sessions; one
/// whose row is still there stays live.
#[test]
fn a_lost_session_end_is_recovered_at_a_peers_clear_of_every_cache() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let signed_in = |user: &'static str| {
        let browser = Arc::clone(&factory);
        std::thread::spawn(move || {
            let ctx = browser.new_context();
            let _entered = ctx.enter();
            let guard = bind(&browser, None, None, false).unwrap();
            set_user(user, user);
            flush_dirty(&browser).unwrap();
            guard.session_id()
        })
        .join()
        .unwrap()
    };
    let ended = signed_in("ada");
    open_tab(&facade, &ended);
    let kept = signed_in("bob");
    open_tab(&facade, &kept);
    // the other server's end#UserVisit deleted the row; its session-end never came
    delete_session_row(&facade, &ended).unwrap();
    let message = crate::notify::TopicMessage {
        origin_id: "another-server".to_string(),
        message_id: crate::entity::uuid_v4().unwrap(),
        body: serde_json::json!({ "clearAll": true }),
    };
    crate::cluster::apply_remote(&facade, crate::notify::ENTITY_CACHE_INVALIDATE, &message).unwrap();
    let retired = |id: &str| lock_sessions(&factory).sessions.get(id).map(|live| live.retired);
    assert_eq!(retired(&ended), Some(true));
    assert_eq!(retired(&kept), Some(false));
    assert_eq!(
        facade.watches().clear_session(&ended),
        0,
        "what its tabs watched ended with it"
    );
    assert_eq!(facade.watches().clear_session(&kept), 1);
    assert!(!adopt_presented(&factory, &ended, false).unwrap());
}

/// A flush of a session whose row was deleted elsewhere (before this server heard of it) does not insert the row
/// again: the session is retired. A session never written still gets its row.
#[test]
fn a_flush_after_the_row_was_deleted_elsewhere_does_not_recreate_it() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let browser = Arc::clone(&factory);
    let reader = facade.clone();
    let id = std::thread::spawn(move || {
        let ctx = browser.new_context();
        let _entered = ctx.enter();
        let guard = bind(&browser, None, None, false).unwrap();
        set_user("ada", "ada");
        flush_dirty(&browser).unwrap();
        let id = guard.session_id();
        assert!(
            load_session_optional(&reader, &id).is_some(),
            "a new session gets its row"
        );
        delete_session_row(&reader, &id).unwrap();
        set_session_attribute("after.delete", Some("1"));
        flush_dirty(&browser).unwrap();
        id
    })
    .join()
    .unwrap();
    assert!(
        load_session_optional(&facade, &id).is_none(),
        "the deleted row stays deleted"
    );
    assert!(lock_sessions(&factory)
        .sessions
        .get(&id)
        .is_some_and(|live| live.retired));
}

#[test]
fn flush_then_drop_the_map_reloads_the_signed_cookie() {
    let (_lock, ctx, _facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    save_parameter("color", "blue");
    flush_dirty(&factory).unwrap();
    let id = guard.session_id();
    let cookie = guard.session_cookie_header().unwrap();
    drop(guard);
    clear_sessions(&factory);
    let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_eq!(guard.session_id(), id);
    assert_eq!(
        saved_parameters().unwrap().get("color").map(String::as_str),
        Some("blue")
    );
}

#[test]
fn concurrent_requests_build_on_each_others_attribute_updates() {
    let (_lock, ctx, _facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let append = |item: &'static str| {
        move |current: Option<String>| Some(current.map_or_else(|| item.to_string(), |text| format!("{text},{item}")))
    };
    let guard = bind(&factory, None, None, false).unwrap();
    let id = guard.session_id();
    let cookie = guard.session_cookie_header().unwrap();
    update_session_attribute("ids", append("a"));
    // A second request of the session, while this one is still bound.
    std::thread::spawn({
        let factory = Arc::clone(&factory);
        move || {
            let ctx = factory.new_context();
            let _entered = ctx.enter();
            let _guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
            update_session_attribute("ids", append("b"));
        }
    })
    .join()
    .unwrap();
    update_session_attribute("ids", append("c"));
    assert_eq!(session_attribute("ids").as_deref(), Some("a,b,c"));
    drop(guard);
    let live = lock_sessions(&factory)
        .sessions
        .get(&id)
        .unwrap()
        .attributes
        .get("ids")
        .cloned();
    assert_eq!(live, Some(Json::String("a,b,c".into())));
}

#[test]
fn an_idle_session_expires_and_its_row_is_deleted() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    save_parameter("color", "blue");
    flush_dirty(&factory).unwrap();
    let id = guard.session_id();
    let cookie = guard.session_cookie_header().unwrap();
    drop(guard);
    assert!(read_row(&facade, &id).unwrap().is_some());

    // Two hours idle against the 60 minute default.
    lock_sessions(&factory).sessions.get_mut(&id).unwrap().last_access = now_millis() - 2 * 60 * 60_000;
    let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_ne!(guard.session_id(), id);
    assert!(saved_parameters().unwrap().is_empty());
    assert!(read_row(&facade, &id).unwrap().is_none());
}

#[test]
fn the_sweep_drops_idle_sessions_and_keeps_active_ones() {
    let (_lock, ctx, _facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    let active = guard.session_id();
    drop(guard);
    let stale = random_hex(SESSION_ID_BYTES).unwrap();
    {
        let mut table = lock_sessions(&factory);
        let mut live = table.sessions.get(&active).unwrap().clone();
        live.last_access = now_millis() - 3 * 60 * 60_000;
        table.sessions.insert(stale.clone(), live);
    }
    expire_idle(&factory).unwrap();
    let table = lock_sessions(&factory);
    assert!(table.sessions.contains_key(&active));
    assert!(!table.sessions.contains_key(&stale));
}

#[test]
fn dirty_merge_keeps_a_clean_json_key() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    save_parameter("a", "one");
    set_error_parameter("b", "two");
    flush_dirty(&factory).unwrap();
    let id = guard.session_id();
    invalidate(&id);
    let replacement = attributes_json("from-db", "two");
    exec_update(
        &facade,
        &["attributes"],
        &[Value::string(&replacement), Value::string(&id)],
    );
    set_error_parameter("b", "new");
    flush_dirty(&factory).unwrap();
    let row = load_session(&facade, &id);
    let map = parse_attributes(&text(&row, "attributes")).unwrap();
    assert_eq!(map.get(SAVED), Some(&serde_json::json!({"a": "from-db"})));
    assert_eq!(map.get(ERROR_PARAMETERS), Some(&serde_json::json!({"b": "new"})));
    assert_eq!(map.get("moqui.second.factor"), Some(&Json::String("kept".to_string())));
}

#[test]
fn revision_conflict_retries_and_keeps_the_clean_column() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    set_locale(Some("en"));
    save_parameter("q", "1");
    flush_dirty(&factory).unwrap();
    let id = guard.session_id();
    exec_update(
        &facade,
        &["locale", "sessionRevision"],
        &[Value::string("fr"), Value::I64(7), Value::string(&id)],
    );
    save_parameter("q", "2");
    flush_dirty(&factory).unwrap();
    let row = load_session(&facade, &id);
    assert_eq!(text(&row, "locale"), "fr");
    assert_eq!(i64_field(&row, "sessionRevision"), 8);
    let map = parse_attributes(&text(&row, "attributes")).unwrap();
    assert_eq!(map.get(SAVED), Some(&serde_json::json!({"q": "2"})));
}

#[test]
fn password_login_rotates_and_a_failed_password_keeps_the_id() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    let guard = bind(&factory, None, None, false).unwrap();
    flush_dirty(&factory).unwrap();
    let old_id = guard.session_id();
    let old_csrf = csrf_token().unwrap();
    assert!(login::login_user("ada", "wrong").is_err());
    assert_eq!(guard.session_id(), old_id);
    assert!(current_username().unwrap().is_none());
    assert!(load_session_optional(&facade, &old_id).is_some());

    assert!(visit_id().unwrap().is_none());
    login::login_user("ada", "Secret1!").unwrap();
    let new_id = guard.session_id();
    assert_ne!(new_id, old_id);
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    let visit = visit_id()
        .unwrap()
        .expect("a login starts the visit the session put off");
    let visit = facade
        .find(VISIT)
        .unwrap()
        .eq("visitId", Value::string(&visit))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text(&visit, "userId"), "ada");
    let new_csrf = csrf_token().unwrap();
    assert_ne!(new_csrf, old_csrf);
    assert_eq!(new_csrf.len(), SESSION_TOKEN_BYTES * 2);
    assert!(load_session_optional(&facade, &old_id).is_none());
    flush_dirty(&factory).unwrap();
    let row = load_session(&facade, &new_id);
    assert_eq!(text(&row, "userId"), "ada");

    login::logout().unwrap();
    let signed_out = guard.session_id();
    assert_ne!(signed_out, new_id, "a logout ends the session");
    login::internal_login_user("ada").unwrap();
    let signed_in = guard.session_id();
    assert_ne!(signed_in, signed_out, "a sign-in of no password moves the session too");
    login::internal_login_user("ada").unwrap();
    assert_eq!(guard.session_id(), signed_in, "the same user again keeps the id");
    login::logout().unwrap();
}

/// SEC-WEB-05: a sign-in that checks no password here (a forced password change's, a second factor's, a key's) moves a
/// session the client brought to a new id, so an id planted before it does not become a signed-in session; a session
/// the server made for this request keeps its id.
#[test]
fn every_sign_in_moves_a_brought_session_to_a_new_id() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    let mut account = facade
        .find(USER_ACCOUNT)
        .unwrap()
        .eq("userId", Value::string("ada"))
        .one()
        .unwrap()
        .unwrap();
    account.set("requirePasswordChange", Value::string("Y"));
    account.update(&facade).unwrap();
    create_login_key(&facade, "ada-key", "ada", None);

    let guard = bind(&factory, None, None, false).unwrap();
    flush_dirty(&factory).unwrap();
    let planted = guard.session_id();
    // the right password of an account that must change it: refused, with the user remembered for the change form
    assert!(login::login_user("ada", "Secret1!").is_err());
    assert_eq!(guard.session_id(), planted);
    // the change form saves the new password, then signs the user in
    account.set("requirePasswordChange", Value::string("N"));
    account.update(&facade).unwrap();
    login::internal_login_user("ada").unwrap();
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    assert_ne!(guard.session_id(), planted, "the planted id does not carry the sign-in");
    assert!(load_session_optional(&facade, &planted).is_none());
    drop(guard);

    // a key on a session the client brought, and on one made for the request
    clear_sessions(&factory);
    let brought = bind(&factory, None, None, false).unwrap();
    let id = brought.session_id();
    login::apply_header_keys(Some("ada-key"), None, None).unwrap();
    assert_ne!(brought.session_id(), id);
    drop(brought);
    let _request = RequestSessionScope::begin();
    let made = bind(&factory, None, None, false).unwrap();
    let id = made.session_id();
    login::apply_header_keys(Some("ada-key"), None, None).unwrap();
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    assert_eq!(made.session_id(), id);
}

/// Two sign-ins sent on one session (a second click of the button): the first moves it to a new id, and the second,
/// bound to it before that, starts a session of its own with what it signed in, nothing of the replaced one's.
#[test]
fn a_second_sign_in_of_a_replaced_session_starts_its_own() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    let first = bind(&factory, None, None, false).unwrap();
    let brought = first.session_id();
    set_session_attribute("basket", Some("three apples"));
    drop(first);
    let cookie = format_session_cookie(&brought, false).unwrap();

    let second_click = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    let moved = {
        let other = factory.new_context();
        let _other = other.enter();
        let first_click = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        login::login_user("ada", "Secret1!").unwrap();
        assert_eq!(session_attribute("basket").as_deref(), Some("three apples"));
        first_click.session_id()
    };
    login::login_user("ada", "Secret1!").unwrap();
    let own = second_click.session_id();
    assert!(own != moved && own != brought, "a session of its own");
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    assert_eq!(session_attribute("basket"), None);
    assert!(login::recent_auth(60_000));
    drop(second_click);

    flush_dirty(&factory).unwrap();
    for id in [&moved, &own] {
        assert_eq!(text(&load_session(&facade, id), "userId"), "ada");
    }
    let again = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert!(![&brought, &moved, &own].contains(&&again.session_id()));
    assert!(current_username().unwrap().is_none(), "the replaced id signs nobody in");
}

/// Two clicks of Login as on one session: the second starts a session of its own, with the time of the sign-in both are
/// of, from which the absolute limit counts ([`absolute_millis`]).
#[test]
fn a_second_login_as_keeps_the_time_of_the_sign_in() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "cleo", "Secret1!");
    create_user(&facade, "ada", "Secret1!");
    let first = bind(&factory, None, None, false).unwrap();
    login::login_user("cleo", "Secret1!").unwrap();
    set_signed_in_at(now_millis() - 60_000);
    let signed_in = signed_in_at();
    let cookie = format_session_cookie(&first.session_id(), false).unwrap();
    drop(first);

    let second_click = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    let moved = {
        let other = factory.new_context();
        let _other = other.enter();
        let first_click = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        login::internal_login_user("ada").unwrap();
        assert_eq!(signed_in_at(), signed_in);
        first_click.session_id()
    };
    login::internal_login_user("ada").unwrap();
    assert_ne!(second_click.session_id(), moved);
    assert!(!is_own());
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    assert_eq!(signed_in_at(), signed_in);
}

/// The session of someone who signed in as another user is no session of that user's own, on this server and by its row,
/// until they are themselves again or that user signs in; app code cannot say otherwise.
#[test]
fn a_session_of_login_as_is_not_the_users_own() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    for name in ["cleo", "ada", "bob"] {
        create_user(&facade, name, "Secret1!");
    }
    let guard = bind(&factory, None, None, false).unwrap();
    let own = || (is_own(), session_is_own(&factory, &guard.session_id()));
    login::login_user("cleo", "Secret1!").unwrap();
    assert!(is_own());
    login::internal_login_user("ada").unwrap();
    set_session_attribute(SIGNED_IN_BY, None);
    set_session_attribute_json(SIGNED_IN_BY, None);
    update_session_attribute(SIGNED_IN_BY, |_| None);
    assert_eq!(own(), (false, false));
    // through a second one, and with a login of a moment between
    login::internal_login_user("bob").unwrap();
    let kept = identity();
    login::internal_login_user("cleo").unwrap();
    assert!(is_own(), "they are themselves again");
    restore_identity(&kept);
    assert!(!is_own());
    login::login_user("bob", "Secret1!").unwrap();
    assert!(is_own(), "his own password");
    login::internal_login_user("ada").unwrap();
    let id = guard.session_id();
    drop(guard);
    flush_dirty(&factory).unwrap();
    assert!(!session_is_own(&factory, &id));
    lock_sessions(&factory).sessions.remove(&id);
    assert!(!session_is_own(&factory, &id), "by its row");
    assert!(!session_is_own(&factory, "none"));
    // one that ended is there for a while still
    let guard = bind(&factory, None, None, false).unwrap();
    login::login_user("cleo", "Secret1!").unwrap();
    let id = guard.session_id();
    assert!(session_is_own(&factory, &id));
    renew_after_logout().unwrap();
    assert!(lock_sessions(&factory).sessions.contains_key(&id) && !session_is_own(&factory, &id));
    drop(guard);
    // the work of no web session is its user's
    let other = factory.new_context();
    let _other = other.enter();
    login::internal_login_user("cleo").unwrap();
    login::internal_login_user("ada").unwrap();
    assert!(is_own());
}

/// A second click whose sign-in waits for its second factor: its own session has that sign-in's first step, and not the
/// user the replaced session had.
#[test]
fn a_second_sign_in_waiting_for_its_factor_has_no_user_yet() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "cleo", "Secret1!");
    create_user(&facade, "ada", "Secret1!");
    let mut group = facade.make_value("moqui.security.UserGroup").unwrap();
    group.set("userGroupId", Value::string("STRICT"));
    group.set("requireAuthcFactor", Value::string("Y"));
    group.create(&facade).unwrap();
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string("STRICT"));
    member.set("userId", Value::string("ada"));
    member.set("fromDate", stamp(1));
    member.create(&facade).unwrap();
    let first = bind(&factory, None, None, false).unwrap();
    login::login_user("cleo", "Secret1!").unwrap();
    let cookie = format_session_cookie(&first.session_id(), false).unwrap();
    drop(first);

    let second_click = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_eq!(current_username().unwrap().as_deref(), Some("cleo"));
    {
        let other = factory.new_context();
        let _other = other.enter();
        let _first_click = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        login::login_user("ada", "Secret1!").unwrap();
    }
    login::login_user("ada", "Secret1!").unwrap();
    let own = second_click.session_id();
    assert!(current_username().unwrap().is_none());
    assert_eq!(
        session_attribute(super::super::pre_authc::PRE_AUTHC_USERNAME).as_deref(),
        Some("ada")
    );
    drop(second_click);
    flush_dirty(&factory).unwrap();
    assert_eq!(text(&load_session(&facade, &own), "userId"), "");
}

/// The session of ada, signed in by the login form in an earlier request, and its cookie.
fn signed_in_ada(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade) -> (String, String) {
    create_user(facade, "ada", "Secret1!");
    let guard = bind(factory, None, None, false).unwrap();
    login::login_user("ada", "Secret1!").unwrap();
    set_session_attribute("kept", Some("yes"));
    flush_dirty(factory).unwrap();
    (guard.session_id(), guard.session_cookie_header().unwrap())
}

/// ASVS 7.2.4: a re-authentication gives the session a new id and keeps its user, attributes and session token, so the
/// pages that are open go on. The old id is what it was until the new one is used, so an answer that is lost ends no
/// sign-in, and it has no part of the recent sign-in; the first request with the new id ends it, live and in its row.
#[test]
fn a_reauthentication_moves_the_session_to_a_new_id_and_the_old_one_ends_at_its_first_use() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let (old_id, old_cookie) = signed_in_ada(&factory, &facade);
    let old_auth = {
        let guard = bind(&factory, Some(cookie_value(&old_cookie)), None, false).unwrap();
        assert_eq!(guard.session_id(), old_id);
        session_attribute(login::LAST_AUTH)
    };
    let reauthenticated = |password: &str| {
        let guard = bind(&factory, Some(cookie_value(&old_cookie)), None, false).unwrap();
        let token = csrf_token().unwrap();
        let answer = crate::user::factor::reauthenticate(password, "");
        assert_eq!(csrf_token().unwrap(), token, "the open pages' token stays");
        assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
        (
            answer.is_ok(),
            guard.session_id(),
            guard.session_cookie_header().unwrap(),
        )
    };
    let (taken, id, _) = reauthenticated("wrong");
    assert!(!taken);
    assert_eq!(id, old_id, "a refused one keeps the id");
    std::thread::sleep(std::time::Duration::from_millis(2));
    let (taken, lost_id, _) = reauthenticated("Secret1!");
    assert!(taken);
    assert_ne!(lost_id, old_id);
    // on disk at once: the next request may come to another server
    let row = load_session(&facade, &lost_id);
    assert_eq!(text(&row, "userId"), "ada");
    assert!(text(&row, "attributes").contains("kept"));

    // the answer with the new cookie was lost: the browser's old one is signed in as before for a while, not recently
    {
        let guard = bind(&factory, Some(cookie_value(&old_cookie)), None, false).unwrap();
        assert_eq!(guard.session_id(), old_id);
        assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
        assert_eq!(session_attribute(login::LAST_AUTH), old_auth);
    }
    let (_, new_id, new_cookie) = reauthenticated("Secret1!");
    assert_ne!(new_id, lost_id);
    {
        let guard = bind(&factory, Some(cookie_value(&new_cookie)), None, false).unwrap();
        assert_eq!(guard.session_id(), new_id);
        assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
        assert_eq!(session_attribute("kept").as_deref(), Some("yes"));
        assert_eq!(session_attribute(MOVED_FROM), None);
        assert_ne!(session_attribute(login::LAST_AUTH), old_auth);
    }
    // the old id has ended, and a request still on its way with it is sent round again
    assert!(is_sent_again(&factory, &old_cookie));
    assert!(load_session_optional(&facade, &old_id).is_none());
    assert_eq!(session_user_id(&factory, &old_id).unwrap(), None);
    assert_eq!(session_user_id(&factory, &new_id).unwrap().as_deref(), Some("ada"));
    assert_eq!(current_id(&factory, &old_id), new_id, "an open socket goes on");
    let guard = bind(&factory, Some(cookie_value(&old_cookie)), None, false).unwrap();
    assert_ne!(guard.session_id(), old_id);
    assert!(current_username().unwrap().is_none());
    drop(guard);
    flush_dirty(&factory).unwrap();
    assert!(load_session_optional(&facade, &old_id).is_none(), "not written back");
}

/// Two re-authentications of one page (a double click, two tabs) each give the session an id; the browser keeps the one
/// that came last, and its first use ends the other, whichever was used first.
#[test]
fn of_two_new_ids_the_one_the_browser_uses_stays() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let (old_id, old_cookie) = signed_in_ada(&factory, &facade);
    let renewed = || {
        let guard = bind(&factory, Some(cookie_value(&old_cookie)), None, false).unwrap();
        renew_id().unwrap();
        // once more in the same request changes nothing
        let id = guard.session_id();
        renew_id().unwrap();
        assert_eq!(guard.session_id(), id);
        (id, guard.session_cookie_header().unwrap())
    };
    let (first, first_cookie) = renewed();
    let (second, second_cookie) = renewed();
    assert_ne!(first, second);
    let user_with = |cookie: &str| {
        let _guard = bind(&factory, Some(cookie_value(cookie)), None, false).unwrap();
        current_username().unwrap()
    };
    assert_eq!(user_with(&first_cookie).as_deref(), Some("ada"));
    // the second answer reaches the browser after a request with the first one's cookie went out
    assert_eq!(user_with(&second_cookie).as_deref(), Some("ada"));
    assert!(is_sent_again(&factory, &old_cookie) && is_sent_again(&factory, &first_cookie));
    assert_eq!(current_id(&factory, &old_id), second);
    assert_eq!(current_id(&factory, &first), second);
    assert!(load_session_optional(&facade, &first).is_none());
    assert_eq!(user_with(&first_cookie), None);
    assert_eq!(user_with(&second_cookie).as_deref(), Some("ada"));
}

/// What a request that comes now, or came `before` the renewals, with `cookie` is given: its user, or none when it is sent
/// round again.
fn user_of(factory: &Arc<ExecutionContextFactory>, cookie: &str, before: Option<i64>) -> Option<Option<String>> {
    let _request = RequestSessionScope::begin();
    let arrived_at = before.unwrap_or_else(now_millis);
    let _guard = given(factory, cookie, arrived_at)?;
    Some(current_username().unwrap())
}

/// The session of a request that came at `at` with `cookie`, none when it is sent round again. Each is of an address of its
/// own, so none is another's repeat.
fn given(factory: &Arc<ExecutionContextFactory>, cookie: &str, at: i64) -> Option<SessionGuard> {
    let what = format!("GET /{}?", next_revision());
    given_for(factory, cookie, at, &what)
}

fn given_for(factory: &Arc<ExecutionContextFactory>, cookie: &str, at: i64, what: &str) -> Option<SessionGuard> {
    bind_request(factory, Some(cookie_value(cookie)), None, false, Asked { at, what }).unwrap()
}

/// Ada's session after a re-authentication whose new cookie nobody used yet: the old cookie and id, the new ones, and a
/// time before it.
fn renewed_ada(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
) -> ((String, String), (String, String), i64) {
    let (old_id, old_cookie) = signed_in_ada(factory, facade);
    let before = now_millis();
    std::thread::sleep(std::time::Duration::from_millis(3));
    let _request = RequestSessionScope::begin();
    let guard = bind(factory, Some(cookie_value(&old_cookie)), None, false).unwrap();
    crate::user::factor::reauthenticate("Secret1!", "").unwrap();
    let new = (guard.session_id(), guard.session_cookie_header().unwrap());
    assert_ne!(new.0, old_id);
    ((old_id, old_cookie), new, before)
}

/// The old id ends half a minute after a re-authentication though nobody came with the new one, which a browser closed
/// just then never uses: here, and on a server that has only its row. What stood on it goes on in the session.
#[test]
fn an_old_id_ends_by_its_time_whether_or_not_the_new_one_is_used() {
    for elsewhere in [false, true] {
        let (_lock, ctx, facade, _key) = setup();
        let _entered = ctx.enter();
        let factory = Arc::clone(ctx.factory());
        let ((old_id, old_cookie), (new_id, new_cookie), before) = renewed_ada(&factory, &facade);
        assert_eq!(user_of(&factory, &old_cookie, None), Some(Some("ada".to_string())));
        assert_eq!(current_id(&factory, &old_id), old_id);
        pass_time_for_renewed(&factory, MOVING_MILLIS);
        if elsewhere {
            // the rows say it, to a server that was not there
            for id in [&old_id, &new_id] {
                flush_id(&factory, id).unwrap();
            }
            let mut table = lock_sessions(&factory);
            table.sessions.clear();
            table.renewed.clear();
        } else {
            assert_eq!(current_id(&factory, &old_id), new_id, "an open socket goes on");
        }
        assert_eq!(session_user_id(&factory, &old_id).unwrap(), None);
        assert_eq!(user_of(&factory, &old_cookie, None), Some(None));
        assert!(load_session_optional(&facade, &old_id).is_none());
        assert_eq!(
            user_of(&factory, &old_cookie, Some(before - MOVING_MILLIS)),
            Some(Some("ada".to_string())),
            "a request from before it"
        );
        assert_eq!(user_of(&factory, &new_cookie, None), Some(Some("ada".to_string())));
        assert_eq!(
            user_of(&factory, &old_cookie, None),
            Some(None),
            "not again by the first use"
        );
    }
    // and with no request at all
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let ((old_id, _), (new_id, _), _) = renewed_ada(&factory, &facade);
    pass_time_for_renewed(&factory, MOVING_MILLIS);
    flush_dirty(&factory).unwrap();
    assert!(load_session_optional(&facade, &old_id).is_none());
    assert!(load_session_optional(&facade, &new_id).is_some());
}

/// Signing out everywhere (as a new password does) ends the id the session had at once, and nothing that has it goes on, a
/// request from before it or an open socket either.
#[test]
fn signing_out_everywhere_ends_the_old_id_at_once() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let (old_id, old_cookie) = signed_in_ada(&factory, &facade);
    let before = now_millis();
    std::thread::sleep(std::time::Duration::from_millis(3));
    let kept = {
        let _request = RequestSessionScope::begin();
        let guard = bind(&factory, Some(cookie_value(&old_cookie)), None, false).unwrap();
        end_user_sessions("ada", None).unwrap();
        guard.session_cookie_header().unwrap()
    };
    assert_eq!(session_user_id(&factory, &old_id).unwrap(), None);
    assert!(load_session_optional(&facade, &old_id).is_none());
    assert_eq!(current_id(&factory, &old_id), old_id, "a socket on it ends");
    // nothing is sent round either: there is no session to come back to
    for arrived in [Some(before), None] {
        assert_eq!(user_of(&factory, &old_cookie, arrived), Some(None));
    }
    assert_eq!(user_of(&factory, &kept, None), Some(Some("ada".to_string())));
}

/// In a transaction the account's sessions end once more when it has committed, and the one that asked goes on over both.
#[test]
fn signing_out_everywhere_in_a_transaction_leaves_the_session_that_asked() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let (_, other) = signed_in_ada(&factory, &facade);
    let step = |cookie: Option<&str>, work: &dyn Fn()| {
        let _request = RequestSessionScope::begin();
        let guard = bind(&factory, cookie.map(cookie_value), None, false).unwrap();
        work();
        guard.session_cookie_header().unwrap()
    };
    let own = step(None, &|| login::login_user("ada", "Secret1!").unwrap());
    let kept = step(Some(&own), &|| {
        let tx = facade.transactions_for(login::USER_ACCOUNT).unwrap();
        assert!(tx.begin(None).unwrap());
        end_user_sessions("ada", None).unwrap();
        tx.commit().unwrap();
        assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    });
    assert_eq!(user_of(&factory, &other, None), Some(None));
    assert_eq!(user_of(&factory, &kept, None), Some(Some("ada".to_string())));
}

/// A request with an old id is sent round once: its repeat with the same id is of a client that did not get the new one, and
/// has a session for itself alone. The same request from another tab, which came before the first was answered, is no
/// repeat. Past [`AGAIN_KEPT`] of them none is sent.
#[test]
fn a_request_with_an_old_id_is_sent_round_once() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let ((_, old_cookie), (_, new_cookie), _) = renewed_ada(&factory, &facade);
    assert_eq!(user_of(&factory, &new_cookie, None), Some(Some("ada".to_string())));
    let sent_round_at = |at: i64, what: &str| {
        let _request = RequestSessionScope::begin();
        let guard = given_for(&factory, &old_cookie, at, what);
        assert!(guard.is_none() || (session_ends_with_request() && current_username().unwrap().is_none()));
        guard.is_none()
    };
    let sent_round = |what: &str| sent_round_at(now_millis(), what);
    let other_tab = now_millis();
    std::thread::sleep(std::time::Duration::from_millis(3));
    assert!(sent_round("GET /a?") && sent_round_at(other_tab, "GET /a?"));
    assert!(!sent_round("GET /a?") && !sent_round("GET /a?"));
    assert!(
        sent_round("POST /a?") && sent_round("GET /a?b=1"),
        "others are not its repeat"
    );
    for each in 3..AGAIN_KEPT {
        assert!(sent_round(&format!("GET /{each}?")));
    }
    assert!(!sent_round("GET /one-more?"));
}

/// A request that began in a session and ends after its sign-out and the next sign-in does not take that one's cookie, nor
/// is it sent round: the id it came with is among those the next session had, for a server that has only its row too.
#[test]
fn a_request_from_before_a_sign_out_does_not_take_the_next_sign_ins_cookie() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let (_, old_cookie) = signed_in_ada(&factory, &facade);
    let before = now_millis();
    std::thread::sleep(std::time::Duration::from_millis(3));
    let step = |cookie: &str, work: &dyn Fn()| {
        let _request = RequestSessionScope::begin();
        let guard = bind(&factory, Some(cookie_value(cookie)), None, false).unwrap();
        work();
        guard.session_cookie_header().unwrap()
    };
    let signed_out = step(&old_cookie, &|| renew_after_logout().unwrap());
    let again = step(&signed_out, &|| login::login_user("ada", "Secret1!").unwrap());
    for from_its_row in [false, true] {
        if from_its_row {
            flush_dirty(&factory).unwrap();
            let mut table = lock_sessions(&factory);
            table.sessions.clear();
            table.renewed.clear();
        }
        assert_eq!(user_of(&factory, &again, None), Some(Some("ada".to_string())));
        let _request = RequestSessionScope::begin();
        let _guard = given(&factory, &old_cookie, before).expect("not sent round");
        assert_eq!(current_username().unwrap(), None);
        assert!(!sends_session(None) && session_ends_with_request(), "{from_its_row}");
    }
}

/// The same for the id a browser had before its sign-in, whose answer it did not get: once the account signed out
/// everywhere, from that browser or another, nothing is sent round.
#[test]
fn nothing_is_sent_round_to_a_session_that_signed_out_everywhere() {
    for (own, live) in [(true, true), (false, true), (false, false)] {
        let (_lock, ctx, facade, _key) = setup();
        let _entered = ctx.enter();
        let factory = Arc::clone(ctx.factory());
        create_user(&facade, "ada", "Secret1!");
        let step = |cookie: Option<&str>, work: &dyn Fn()| {
            let _request = RequestSessionScope::begin();
            let guard = bind(&factory, cookie.map(cookie_value), None, false).unwrap();
            work();
            guard.session_cookie_header().unwrap()
        };
        let visitor = step(None, &|| ());
        let signed_in = step(Some(&visitor), &|| login::login_user("ada", "Secret1!").unwrap());
        assert!(is_sent_again(&factory, &visitor), "there is a session to come back to");
        if own {
            step(Some(&signed_in), &|| {
                end_user_sessions("ada", None).unwrap();
            });
        } else {
            flush_dirty(&factory).unwrap();
            if !live {
                lock_sessions(&factory).sessions.clear();
            }
            end_user_sessions("ada", None).unwrap();
        }
        assert_eq!(user_of(&factory, &visitor, None), Some(None), "{own} {live}");
    }
}

/// Asked from another browser, or by an administrator, it ends both ids of a session that got a new one a moment ago,
/// live here or only in their rows.
#[test]
fn signing_out_everywhere_from_elsewhere_ends_both_ids_at_once() {
    for only_rows in [false, true] {
        let (_lock, ctx, facade, _key) = setup();
        let _entered = ctx.enter();
        let factory = Arc::clone(ctx.factory());
        let ((_, old_cookie), (_, new_cookie), before) = renewed_ada(&factory, &facade);
        if only_rows {
            let mut table = lock_sessions(&factory);
            table.sessions.clear();
        }
        end_user_sessions("ada", None).unwrap();
        for cookie in [&old_cookie, &new_cookie] {
            for arrived in [None, Some(before)] {
                assert_eq!(user_of(&factory, cookie, arrived), Some(None));
            }
        }
    }
}

/// An account that is closed, or is not there any more, signs neither id in.
#[test]
fn a_closed_account_ends_the_old_id_and_the_new() {
    for gone in [false, true] {
        let (_lock, ctx, facade, _key) = setup();
        let _entered = ctx.enter();
        let factory = Arc::clone(ctx.factory());
        let ((_, old_cookie), (_, new_cookie), before) = renewed_ada(&factory, &facade);
        let mut account = facade
            .find("moqui.security.UserAccount")
            .unwrap()
            .eq("userId", Value::string("ada"))
            .one()
            .unwrap()
            .unwrap();
        if gone {
            account.delete(&facade).unwrap();
        } else {
            account.set("disabled", Value::string("Y"));
            account.update(&facade).unwrap();
        }
        assert_eq!(user_of(&factory, &old_cookie, None), Some(None), "{gone}");
        assert_eq!(user_of(&factory, &new_cookie, None), Some(None), "{gone}");
        assert_eq!(user_of(&factory, &old_cookie, Some(before)), Some(None), "{gone}");
    }
}

/// The ids a session had are remembered while it lives, the last of them: by a server that has only its row too, and past
/// the hour in which the others are forgotten.
#[test]
fn the_ids_a_session_had_are_known_while_it_lives() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let (old_id, _) = signed_in_ada(&factory, &facade);
    let mut ids = vec![old_id];
    for _ in 0..RENEWED_KEPT + 2 {
        let cookie = format_session_cookie(ids.last().unwrap(), false).unwrap();
        let _request = RequestSessionScope::begin();
        let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        renew_id().unwrap();
        ids.push(guard.session_id());
    }
    let last = format_session_cookie(ids.last().unwrap(), false).unwrap();
    assert_eq!(user_of(&factory, &last, None), Some(Some("ada".to_string())));
    pass_time_for_renewed(&factory, RENEWED_MILLIS + 1);
    flush_dirty(&factory).unwrap();
    let known = |id: &str| lock_sessions(&factory).renewed.contains_key(&id_hash(id));
    assert!(!known(&ids[0]) && !known(&ids[1]), "the oldest are let go");
    assert!(ids[2..ids.len() - 1].iter().all(|id| known(id)));
    {
        let mut table = lock_sessions(&factory);
        table.sessions.clear();
        table.renewed.clear();
    }
    assert_eq!(user_of(&factory, &last, None), Some(Some("ada".to_string())));
    let _request = RequestSessionScope::begin();
    let cookie = format_session_cookie(&ids[5], false).unwrap();
    let _guard = given(&factory, &cookie, now_millis()).unwrap();
    assert!(!sends_session(Some(&ids[5])) && session_ends_with_request());
}

/// A sign-in at the login form by the user the session already holds, and that user's second factor or identity provider,
/// move it to a new id and keep its token; a password a program sends with each request keeps the id. A new password, and
/// signing out everywhere else, move the session they are asked from.
#[test]
fn a_sign_in_by_the_sessions_own_user_moves_it_and_keeps_its_token() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let (_, mut cookie) = signed_in_ada(&factory, &facade);
    create_user(&facade, "bob", "Secret1!");
    let mut moved = |what: &str, work: &dyn Fn()| {
        let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        let (id, token) = (guard.session_id(), csrf_token().unwrap());
        work();
        assert_eq!(current_username().unwrap().as_deref(), Some("ada"), "{what}");
        assert_eq!(csrf_token().unwrap(), token, "{what}");
        cookie = guard.session_cookie_header().unwrap();
        guard.session_id() != id
    };
    assert!(moved("the login form", &|| login::login_user("ada", "Secret1!").unwrap()));
    assert!(!moved("a program's password", &|| {
        login::login_request_user("ada", "Secret1!").unwrap();
    }));
    assert!(moved("an identity provider", &|| login::login_external_user(
        "ada", None
    )
    .unwrap()));
    assert!(!moved("an internal login", &|| login::internal_login_user("ada").unwrap()));
    assert!(moved("every other session ends", &|| {
        end_user_sessions("ada", None).unwrap();
    }));
    assert!(!moved("some of them end", &|| {
        end_user_sessions("ada", Some(&["OTHER".to_string()])).unwrap();
    }));
    assert!(!moved("another user's end", &|| {
        end_user_sessions("bob", None).unwrap();
    }));
    // another user's sign-in still changes both
    let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    let (id, token) = (guard.session_id(), csrf_token().unwrap());
    login::login_user("bob", "Secret1!").unwrap();
    assert_ne!(guard.session_id(), id);
    assert_ne!(csrf_token().unwrap(), token);
}

/// Whether a web request that comes now with `cookie` is sent round again ([`bind_request`]).
fn is_sent_again(factory: &Arc<ExecutionContextFactory>, cookie: &str) -> bool {
    let _request = RequestSessionScope::begin();
    given(factory, cookie, now_millis()).is_none()
}

/// A session id no test's server holds.
const NOT_HERE: &str = "00112233445566778899aabbccddeeff00112233";

/// Another server moved the session: its copy here ends, and a socket open here goes on with the new id.
#[test]
fn a_session_moved_on_another_server_ends_here_and_its_sockets_follow() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let (held, _) = signed_in_ada(&factory, &facade);
    let the_new_id = {
        let guard = bind(&factory, None, None, false).unwrap();
        login::login_user("ada", "Secret1!").unwrap();
        guard.session_id()
    };
    let message = crate::notify::TopicMessage {
        origin_id: "another-server".to_string(),
        message_id: crate::entity::uuid_v4().unwrap(),
        body: serde_json::json!({ "sessionIds": [held, NOT_HERE], "movedTo": the_new_id, "again": true,
            "follows": true }),
    };
    crate::cluster::apply_remote(&facade, crate::notify::SESSION_END, &message).unwrap();
    for old in [held.as_str(), NOT_HERE] {
        let cookie = format_session_cookie(old, false).unwrap();
        assert!(is_sent_again(&factory, &cookie));
        assert_eq!(current_id(&factory, old), the_new_id);
        assert_eq!(session_user_id(&factory, old).unwrap(), None);
    }
}

/// SEC-WEB-06: a logout ends the session with its attributes; the request goes on with a new empty one of no user and
/// no visit, and the old id names nothing.
#[test]
fn a_logout_ends_the_session_and_its_attributes() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    let guard = bind(&factory, None, None, false).unwrap();
    login::login_user("ada", "Secret1!").unwrap();
    set_session_attribute("newAccessToken", Some("one-time"));
    flush_dirty(&factory).unwrap();
    let signed_in = guard.session_id();
    let token = csrf_token().unwrap();
    assert!(load_session_optional(&facade, &signed_in).is_some());

    login::logout().unwrap();
    let signed_out = guard.session_id();
    assert_ne!(signed_out, signed_in);
    assert!(current_username().unwrap().is_none());
    assert_eq!(session_attribute("newAccessToken"), None);
    assert!(visit_id().unwrap().is_none());
    assert_ne!(csrf_token().unwrap(), token);
    assert!(load_session_optional(&facade, &signed_in).is_none());
    flush_dirty(&factory).unwrap();
    let row = load_session(&facade, &signed_out);
    assert_eq!(text(&row, "userId"), "");
    assert!(!text(&row, "attributes").contains("one-time"));
    drop(guard);

    // the old cookie starts over: no live session and no row answer to it
    let cookie = format_session_cookie(&signed_in, false).unwrap();
    let again = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_ne!(again.session_id(), signed_in);
    assert!(current_username().unwrap().is_none());
    assert_eq!(session_attribute("newAccessToken"), None);
}

#[test]
fn guarantee_flush_survives_clearing_the_factory_map() {
    let (_lock, ctx, _facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());

    let guard = bind(&factory, None, None, false).unwrap();
    save_parameter("k", "v");
    end_request().unwrap();
    let cookie = guard.session_cookie_header().unwrap();
    drop(guard);
    clear_sessions(&factory);
    let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert!(!saved_parameters().unwrap().contains_key("k"));
    drop(guard);

    lock_sessions(&factory).mode = FlushMode::Guarantee;
    let guard = bind(&factory, None, None, false).unwrap();
    save_parameter("k", "v");
    end_request().unwrap();
    let id = guard.session_id();
    let cookie = guard.session_cookie_header().unwrap();
    drop(guard);
    clear_sessions(&factory);
    let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_eq!(guard.session_id(), id);
    assert_eq!(saved_parameters().unwrap().get("k").map(String::as_str), Some("v"));
}

/// On a node behind an edge node, eventual mode writes a session new in a request before its response, and a new id
/// after sign-in, so another member of the pool that the new cookie hashes to finds it (plans/archive/Edge-Node2.md §4.4); a
/// later change of a written session waits for the flush as before. Elsewhere a new session waits too.
#[test]
fn a_new_session_is_written_before_its_response_behind_an_edge_node() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");

    let guard = bind(&factory, None, None, false).unwrap();
    save_parameter("k", "v");
    flush_bound(|_| false).unwrap();
    assert!(
        load_session_optional(&facade, &guard.session_id()).is_none(),
        "not behind an edge node: later"
    );
    drop(guard);

    let guard = bind(&factory, None, None, false).unwrap();
    let first = guard.session_id();
    flush_bound(|_| true).unwrap();
    assert!(
        load_session_optional(&facade, &first).is_some(),
        "a new session's row before the response"
    );
    save_parameter("k", "v2");
    let mut asked = false;
    flush_bound(|_| {
        asked = true;
        true
    })
    .unwrap();
    assert!(!asked, "a written session's change waits for the flush");
    login::login_user("ada", "Secret1!").unwrap();
    let rotated = guard.session_id();
    assert_ne!(rotated, first, "sign-in gives a new id");
    flush_bound(|_| true).unwrap();
    assert_eq!(
        text(&load_session(&facade, &rotated), "userId"),
        "ada",
        "the new id's row before the response"
    );
    drop(guard);
    login::logout().ok();
}

/// On a member of a pool, a live copy that sat unused more than a few seconds is read again from its row when a request
/// brings it back (another member may have served it, plans/archive/Edge-Node2.md §4.4); one used just now, or on a node that
/// is not pooled, is taken as it is.
#[test]
fn a_session_coming_back_to_a_pool_member_is_read_again() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    set_locale(Some("en"));
    flush_dirty(&factory).unwrap();
    let id = guard.session_id();
    drop(guard);
    // another member serves it and changes it
    exec_update(
        &facade,
        &["locale", "sessionRevision"],
        &[Value::string("fr"), Value::I64(9), Value::string(&id)],
    );
    let locale = |factory: &ExecutionContextFactory| {
        lock_sessions(factory)
            .sessions
            .get(&id)
            .and_then(|live| live.columns.locale.clone())
    };
    assert!(adopt_presented(&factory, &id, true).unwrap());
    assert_eq!(locale(&factory).as_deref(), Some("en"), "used just now: as it is");
    let idle = |factory: &ExecutionContextFactory| {
        if let Some(live) = lock_sessions(factory).sessions.get_mut(&id) {
            live.last_access -= REREAD_IDLE_MS + 1_000;
        }
    };
    idle(&factory);
    assert!(adopt_presented(&factory, &id, false).unwrap());
    assert_eq!(locale(&factory).as_deref(), Some("en"), "not pooled: as it is");
    assert!(adopt_presented(&factory, &id, true).unwrap());
    assert_eq!(locale(&factory).as_deref(), Some("fr"), "pooled and idle: read again");
    // a copy whose row is gone (ended on another member) starts over
    idle(&factory);
    delete_session_row(&facade, &id).unwrap();
    assert!(!adopt_presented(&factory, &id, true).unwrap());
}

#[test]
fn login_key_header_logs_in_and_an_expired_key_does_not() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    create_login_key(&facade, "temp-key", "ada", None);
    create_login_key(&facade, "old-key", "ada", Some(1));
    // a request that brought no session: the one made for it keeps its id (every_sign_in_moves_a_brought_session_to_a_new_id)
    let _request = RequestSessionScope::begin();
    let guard = bind(&factory, None, None, false).unwrap();
    let id = guard.session_id();
    login::apply_header_keys(Some("temp-key"), None, None).unwrap();
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    assert_eq!(guard.session_id(), id);
    login::logout().unwrap();
    let id = guard.session_id();
    assert!(login::apply_header_keys(None, Some("old-key"), None).is_err());
    assert!(current_username().unwrap().is_none());
    assert_eq!(guard.session_id(), id);
    login::login_user("ada", "Secret1!").unwrap();
    let rotated = guard.session_id();
    // A key is checked even when the session is signed in; neither an unknown key nor another user's takes it over.
    create_user(&facade, "bob", "Secret1!");
    create_login_key(&facade, "bob-key", "bob", None);
    assert!(login::apply_header_keys(Some("not-a-key"), None, None).is_err());
    assert!(login::apply_header_keys(None, Some("bob-key"), None).is_err());
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    assert!(login::apply_header_keys(Some("temp-key"), None, None).unwrap());
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    assert_eq!(guard.session_id(), rotated);
}

/// `ec.web.renewSession()` starts the browser's session over: a new id and token, and nothing of the old one.
#[test]
fn a_script_starts_the_session_over() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    let guard = bind(&factory, None, None, false).unwrap();
    login::login_user("ada", "Secret1!").unwrap();
    set_session_attribute("passReturnTo", Some("/order"));
    let (id, token) = (guard.session_id(), csrf_token().unwrap());
    let cookie = cookie_value(&guard.session_cookie_header().unwrap()).to_string();
    crate::script::run_actions("<actions><script>ec.web.renewSession()</script></actions>").unwrap();
    assert_ne!(guard.session_id(), id);
    assert_ne!(csrf_token().unwrap(), token);
    assert_eq!(current_username().unwrap(), None);
    assert_eq!(session_attribute("passReturnTo"), None);
    let renewed = cookie_value(&guard.session_cookie_header().unwrap()).to_string();
    set_session_attribute("passReturnTo", Some("/next"));
    drop(guard);
    let guard = bind(&factory, Some(&renewed), None, false).unwrap();
    assert_eq!(session_attribute("passReturnTo").as_deref(), Some("/next"));
    drop(guard);
    let guard = bind(&factory, Some(&cookie), None, false).unwrap();
    assert_ne!(guard.session_id(), id, "the old id is gone");
}

/// A session a login key began goes on by its cookie while the key is in date, and ends with it; one a person signed in
/// is not the key's, whatever key a later request brings.
#[test]
fn a_session_a_key_began_lasts_as_long_as_the_key() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    create_login_key(&facade, "began", "ada", None);
    let signed_in = |password: bool| {
        let _request = RequestSessionScope::begin();
        let guard = bind(&factory, None, None, false).unwrap();
        if password {
            login::login_user("ada", "Secret1!").unwrap();
        }
        assert!(login::apply_header_keys(Some("began"), None, None).unwrap());
        cookie_value(&guard.session_cookie_header().unwrap()).to_string()
    };
    let began = signed_in(false);
    let by_person = signed_in(true);
    let user_by = |cookie: &str| {
        let _bound = bind(&factory, Some(cookie), None, false).unwrap();
        current_username().unwrap()
    };
    assert_eq!(user_by(&began).as_deref(), Some("ada"));
    assert_eq!(user_by(&by_person).as_deref(), Some("ada"));
    {
        let _bound = bind(&factory, Some(&by_person), None, false).unwrap();
        assert!(login::revoke_login_key("began").unwrap());
    }
    assert_eq!(user_by(&began), None);
    assert_eq!(user_by(&by_person).as_deref(), Some("ada"));
}

const HOUR: i64 = 3_600_000;

/// Make the sign-in of the live session `id` `ago` milliseconds old, here and in its row.
fn age(factory: &ExecutionContextFactory, id: &str, ago: i64) {
    {
        let mut table = lock_sessions(factory);
        let live = table.sessions.get_mut(id).expect("live");
        let at = Json::String((now_millis() - ago).to_string());
        live.attributes.insert(SIGNED_IN.to_string(), at);
        live.dirty_json.insert(SIGNED_IN.to_string());
        live.revision = next_revision();
    }
    flush_id(factory, id).unwrap();
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-7.3.2 (docs/security/proofs/V7-Session-Management.md) for a browser's
/// session, in-process: with `session-config@absolute-hours` a session ends that long after its sign-in however much it is
/// used, with the answer an idle one gets: a new session of nobody, the row gone. It counts from the sign-in, so a new id,
/// a re-authentication, the login form once more and Login as leave it where it is; it ends the copy a server holds live,
/// the one that is only a row (another server's), and the socket that stands on it; and the next sign-in starts again. The
/// sign-in's time is moved into the past to stand for the wait.
#[test]
fn a_session_ends_at_the_absolute_limit_from_its_sign_in() {
    let (_lock, ctx, facade, _key) = setup_with(r#"timeout="60" absolute-hours="8""#);
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "bob", "Secret1!");
    let (id, cookie) = signed_in_ada(&factory, &facade);
    // a minute before the limit: in use, and nothing done in it moves the sign-in
    age(&factory, &id, 8 * HOUR - 60_000);
    let (id, cookie) = {
        let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        assert_eq!(guard.session_id(), id);
        let at = signed_in_at().unwrap();
        crate::user::factor::reauthenticate("Secret1!", "").unwrap();
        assert_eq!(signed_in_at(), Some(at), "a re-authentication");
        login::login_user("ada", "Secret1!").unwrap();
        assert_eq!(signed_in_at(), Some(at), "the login form once more");
        let own = identity();
        login::internal_login_user("bob").unwrap();
        assert_eq!(signed_in_at(), Some(at), "Login as");
        restore_identity(&own);
        assert_eq!(signed_in_at(), Some(at));
        (guard.session_id(), guard.session_cookie_header().unwrap())
    };
    let user_with = |cookie: &str| {
        let guard = bind(&factory, Some(cookie_value(cookie)), None, false).unwrap();
        (guard.session_id(), current_username().unwrap())
    };
    assert_eq!(user_with(&cookie), (id.clone(), Some("ada".to_string())));
    assert_eq!(session_user_id(&factory, &id).unwrap().as_deref(), Some("ada"));

    // past it, held live here: a socket has no user, and a request gets a session of nobody
    age(&factory, &id, 8 * HOUR + 1_000);
    assert_eq!(session_user_id(&factory, &id).unwrap(), None);
    let (other, user) = user_with(&cookie);
    assert_ne!(other, id);
    assert_eq!(user, None);
    assert!(load_session_optional(&facade, &id).is_none());

    // past it, only a row here: another server's
    let sign_in = || {
        let guard = bind(&factory, None, None, false).unwrap();
        login::login_user("ada", "Secret1!").unwrap();
        assert!(signed_in_at().is_some_and(|at| now_millis() - at < 60_000), "from now");
        flush_dirty(&factory).unwrap();
        (guard.session_id(), guard.session_cookie_header().unwrap())
    };
    let (id, cookie) = sign_in();
    age(&factory, &id, 8 * HOUR + 1_000);
    clear_sessions(&factory);
    assert_eq!(session_user_id(&factory, &id).unwrap(), None);
    assert_eq!(user_with(&cookie).1, None);
    assert!(load_session_optional(&facade, &id).is_none());

    // the sweep ends it with nobody asking; one of nobody has no sign-in to count from
    let (id, _) = sign_in();
    age(&factory, &id, 8 * HOUR + 1_000);
    let nobody = bind(&factory, None, None, false).unwrap().session_id();
    expire_idle(&factory).unwrap();
    assert!(load_session_optional(&facade, &id).is_none());
    {
        let table = lock_sessions(&factory);
        assert!(!table.sessions.contains_key(&id));
        assert!(table.sessions.contains_key(&nobody));
    }
}

/// The control of `a_session_ends_at_the_absolute_limit_from_its_sign_in`: with no limit, the default, a session thirty days
/// from its sign-in goes on.
#[test]
fn with_no_absolute_limit_a_session_in_use_goes_on() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let (id, cookie) = signed_in_ada(&factory, &facade);
    age(&factory, &id, 30 * 24 * HOUR);
    expire_idle(&factory).unwrap();
    let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_eq!(guard.session_id(), id);
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
}

/// ASVS 7.3.2 for the installed apps, whose sign-in is a device's key that renews itself: with
/// `session-config@absolute-hours` the key, each renewal of it and a session it began end with the sign-in they came from.
/// A key made for one service alone is a credential of its own and keeps its own end.
#[test]
fn a_device_key_and_its_renewals_end_at_the_absolute_limit_of_their_sign_in() {
    let (_lock, ctx, facade, _key) = setup_with(r#"timeout="60" absolute-hours="8""#);
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let (id, cookie) = signed_in_ada(&factory, &facade);
    age(&factory, &id, 7 * HOUR);
    let key_row = |key: &str| {
        facade
            .find("moqui.security.UserLoginKey")
            .unwrap()
            .eq("loginKey", Value::string(hash_login_key(key).unwrap()))
            .use_cache(false)
            .one()
            .unwrap()
            .expect("the key")
    };
    let millis = |row: &EntityValue, name: &str| row.get(name).and_then(login::value_millis).unwrap();
    let (key, service, signed_in) = {
        let _guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        (
            login::get_device_key("Phone").unwrap(),
            login::get_scoped_key("git", "Laptop").unwrap(),
            signed_in_at().unwrap(),
        )
    };
    let limit = signed_in + 8 * HOUR;
    assert_eq!(millis(&key_row(&key), "signInDate"), signed_in);
    assert_eq!(millis(&key_row(&key), "thruDate"), limit, "an hour is left");
    assert!(key_row(&service).get("signInDate").is_none_or(Value::is_null));
    assert!(millis(&key_row(&service), "thruDate") > limit);

    // a request of the app by its key: a session as old as the sign-in; its renewal is no sign-in
    let by_key = |key: &str| {
        let _request = RequestSessionScope::begin();
        let guard = bind(&factory, None, None, false).unwrap();
        let taken = login::login_user_key(key).is_ok();
        (taken, signed_in_at(), guard.session_cookie_header().unwrap())
    };
    let (taken, at, began) = by_key(&key);
    assert!(taken);
    assert_eq!(at, Some(signed_in));
    let renewed = {
        let _guard = bind(&factory, Some(cookie_value(&began)), None, false).unwrap();
        assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
        let (renewed, thru) = login::renew_device_key(&key).unwrap().expect("renewed");
        assert_eq!(thru, limit, "the app is told the end it has");
        renewed
    };
    assert_eq!(millis(&key_row(&renewed), "signInDate"), signed_in);
    assert_eq!(millis(&key_row(&renewed), "thruDate"), limit);
    let (taken, _, began) = by_key(&renewed);
    assert!(taken);

    // the sign-in passes the limit, by the setting as it is now, whatever end the row was given
    let mut row = key_row(&renewed);
    row.set("signInDate", stamp(now_millis() - 8 * HOUR - 1_000));
    row.set("thruDate", stamp(now_millis() + 90 * 24 * HOUR));
    row.update(&facade).unwrap();
    assert!(!by_key(&renewed).0);
    let hashed = hash_login_key(&renewed).unwrap();
    assert_eq!(login::login_key_user_by_hash(&hashed).unwrap(), None);
    {
        let _guard = bind(&factory, Some(cookie_value(&began)), None, false).unwrap();
        assert_eq!(
            current_username().unwrap(),
            None,
            "the session the key began ends with it"
        );
    }
    let _guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_eq!(login::renew_device_key(&renewed).unwrap(), None);
}

/// ASVS 7.1.2, the per-account limit: with `session-config@max-per-user` a person's sign-in over it ends that account's
/// sessions used longest ago, live or only a row, and no other account's; a session that is not of a browser
/// (a program's key, a sign-in that is no page's, as a PASS site's server asks for one, an administrator's Login as) is
/// neither counted nor ended, and none of those ends one, nor does a password with no web request. Over whole requests:
/// `screen/tests/session_limits.rs`. With none, the default, every session stays.
#[test]
fn a_sign_in_over_the_per_account_limit_ends_the_sessions_used_longest_ago() {
    for limited in [true, false] {
        let (_lock, ctx, facade, _key) = setup_with(if limited {
            r#"timeout="60" max-per-user="2""#
        } else {
            r#"timeout="60""#
        });
        let _entered = ctx.enter();
        let factory = Arc::clone(ctx.factory());
        create_user(&facade, "ada", "Secret1!");
        create_user(&facade, "bob", "Secret1!");
        create_login_key(&facade, "program", "ada", None);
        let sign_in_by = |page: bool, user: &str, minutes_ago: i64| {
            let of_bob = (user == "as ada").then(|| {
                let guard = bind(&factory, None, None, false).unwrap();
                login::login_user("bob", "Secret1!").unwrap();
                guard.session_cookie_header().unwrap()
            });
            let _request = RequestSessionScope::begin();
            note_page(page);
            let guard = bind(&factory, of_bob.as_deref().map(cookie_value), None, false).unwrap();
            match user {
                "program" => login::login_user_key(user).unwrap(),
                // Login as, by an administrator
                "as ada" => login::internal_login_user("ada").unwrap(),
                // the last step of a forced password change
                "ada, new password" => login::internal_login_user("ada").unwrap(),
                user => login::login_user(user, "Secret1!").unwrap(),
            }
            end_over_max_per_user();
            let id = guard.session_id();
            drop(guard);
            flush_dirty(&factory).unwrap();
            let mut table = lock_sessions(&factory);
            table.sessions.get_mut(&id).unwrap().last_access = now_millis() - minutes_ago * 60_000;
            id
        };
        let sign_in = |user: &str, minutes_ago: i64| sign_in_by(true, user, minutes_ago);
        let program = sign_in("program", 40);
        let site = sign_in_by(false, "ada", 50);
        let bobs = sign_in("bob", 35);
        let oldest = sign_in("ada", 30);
        let newer = sign_in("ada", 10);
        let open = |id: &str| session_user_id(&factory, id).unwrap().is_some();
        assert!(open(&oldest) && open(&newer), "two are within the limit");
        // a password with no web request behind it, as an SSH, git or DAV client's
        reset_session();
        login::login_user("ada", "Secret1!").unwrap();
        end_over_max_per_user();
        reset_session();
        assert!(open(&oldest) && open(&newer), "it is no browser's");
        let other_site = sign_in_by(false, "ada", 5);
        assert!(open(&oldest) && open(&newer), "nor is a program's on no page");
        let administrator = sign_in("as ada", 45);
        assert!(open(&oldest) && open(&newer), "nor is it a sign-in of theirs");
        let newest = sign_in("ada, new password", 0);
        assert_eq!(open(&oldest), !limited);
        assert_eq!(load_session_optional(&facade, &oldest).is_none(), limited);
        assert!(open(&newer) && open(&newest) && open(&program) && open(&bobs));
        assert!(open(&site) && open(&other_site) && open(&administrator));
        // the login form once more in a session is not another one
        let last = {
            let _request = RequestSessionScope::begin();
            note_page(true);
            let cookie = format_session_cookie(&newest, false).unwrap();
            let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
            login::login_user("ada", "Secret1!").unwrap();
            end_over_max_per_user();
            guard.session_id()
        };
        assert!(open(&last) && open(&newer) && open(&program) && open(&bobs));
    }
}

/// A presenter's sign-in key (plans/archive/Assist-Presenter.md §2.3): no key login takes it, the presenter's sign-in
/// takes it once and marks the session, and the attribute setters app code reaches leave the mark alone.
#[test]
fn a_presenter_key_signs_in_once_and_marks_the_session_for_good() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "presenter.view", "Secret1!");
    let key = login::make_presenter_key("presenter.view", "content:P1").unwrap();
    let _request = RequestSessionScope::begin();
    let _guard = bind(&factory, None, None, false).unwrap();
    assert!(
        login::apply_header_keys(Some(&key), None, None).is_err(),
        "a key login refuses its scope"
    );
    assert!(login::apply_header_keys(Some(&key), None, Some(login::PRESENTER_KEY_SCOPE)).is_err());
    assert!(current_username().unwrap().is_none());
    assert_eq!(login::sign_in_presenter_key(&key).unwrap(), "content:P1");
    assert_eq!(current_username().unwrap().as_deref(), Some("presenter.view"));
    assert_eq!(presenter_mark().as_deref(), Some("content:P1"));
    assert!(!is_own(), "it shows the user's pages to others");
    set_session_attribute(PRESENTER_MARK, None);
    set_session_attribute_json(PRESENTER_MARK, Some(serde_json::json!("call:P1")));
    update_session_attribute(PRESENTER_MARK, |_| None);
    assert_eq!(
        presenter_mark().as_deref(),
        Some("content:P1"),
        "app code cannot lift the mark"
    );
    login::logout().unwrap();
    assert!(login::sign_in_presenter_key(&key).is_err(), "taken once");
    assert!(login::sign_in_presenter_key("not-a-key").is_err());
    let late = login::make_presenter_key("presenter.view", "content:P2").unwrap();
    facade
        .find("moqui.security.UserLoginKey")
        .unwrap()
        .eq("loginKey", Value::string(hash_login_key(&late).unwrap()))
        .update_all([("thruDate".to_string(), stamp(1))])
        .unwrap();
    assert!(login::sign_in_presenter_key(&late).is_err(), "past its minute");
}

/// The sockets that check a session cookie outside the screen requests find a presenter's mark by the session's id once
/// its request ended (live on this node), and refuse a content tab (notws `user_of`).
#[test]
fn a_presenter_sessions_mark_is_found_by_its_id() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "presenter.socket", "Secret1!");
    let key = login::make_presenter_key("presenter.socket", "content:P3").unwrap();
    let id = {
        let _request = RequestSessionScope::begin();
        let guard = bind(&factory, None, None, false).unwrap();
        login::sign_in_presenter_key(&key).unwrap();
        guard.session_id()
    };
    assert_eq!(presenter_mark_of(&factory, &id).as_deref(), Some("content:P3"));
    assert_eq!(presenter_mark_of(&factory, "no-such-session"), None);
}

#[test]
fn a_key_login_names_its_kind_for_the_request_and_a_cookie_session_has_none() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    create_user(&facade, "ada", "Secret1!");
    for (key, fields) in [
        ("device-key", vec![("deviceName", "Ada's phone")]),
        (
            "token-key",
            vec![("description", "CI token"), ("scope", login::ACCESS_TOKEN_SCOPE)],
        ),
        ("session-key", vec![]),
        ("scoped-key", vec![("scope", "gateway")]),
        ("no-scope-key", vec![("scope", "")]),
    ] {
        create_login_key(&facade, key, "ada", None);
        if !fields.is_empty() {
            facade
                .find("moqui.security.UserLoginKey")
                .unwrap()
                .eq("loginKey", Value::string(hash_login_key(key).unwrap()))
                .update_all(fields.iter().map(|(field, value)| {
                    let value = if value.is_empty() {
                        Value::Null
                    } else {
                        Value::string(*value)
                    };
                    ((*field).to_string(), value)
                }))
                .unwrap();
        }
    }
    let script_kind = || crate::script::eval_value("ec.user.loginKeyKind").unwrap();
    let guard = bind(&factory, None, None, false).unwrap();
    // an access token logs in only on git's paths (its scope, SEC-PFS-61)
    assert!(login::apply_header_keys(Some("token-key"), None, None).is_err());
    // a key whose row says no scope is no login's, nor a socket's
    for scope in [None, Some(login::ACCESS_TOKEN_SCOPE), Some("gateway"), Some("")] {
        assert!(
            login::apply_header_keys(Some("no-scope-key"), None, scope).is_err(),
            "{scope:?}"
        );
    }
    let hashed = |key: &str| hash_login_key(key).unwrap();
    assert_eq!(login::login_key_user_by_hash(&hashed("no-scope-key")).unwrap(), None);
    assert_eq!(
        login::login_key_user_by_hash(&hashed("session-key"))
            .unwrap()
            .as_deref(),
        Some("ada")
    );
    for (key, kind, scope) in [
        ("device-key", "device", None),
        ("token-key", "token", Some(login::ACCESS_TOKEN_SCOPE)),
        ("session-key", "session", None),
    ] {
        assert!(login::apply_header_keys(Some(key), None, scope).unwrap());
        assert_eq!(login_key_kind().map(login::LoginKeyKind::as_str), Some(kind), "{key}");
        assert_eq!(script_kind(), Value::string(kind), "{key}");
        // the row's id, its stored hash, never the key (plans/archive/Location-Sharing.md §3.1, a share's device)
        let hashed = hash_login_key(key).unwrap();
        assert_eq!(login_key_id().as_deref(), Some(hashed.as_str()), "{key}");
        assert_eq!(
            crate::script::eval_value("ec.user.loginKeyId").unwrap(),
            Value::string(&hashed),
            "{key}"
        );
        login::logout().unwrap();
        assert_eq!(login_key_kind(), None, "a logout ends it");
        assert_eq!(login_key_id(), None, "a logout ends it");
    }
    // a scoped key logs in only where its scope is named, and says so there
    assert!(login::apply_header_keys(None, Some("scoped-key"), None).is_err());
    assert_eq!(login_key_kind(), None);
    login::login_user_key_for("scoped-key", "gateway").unwrap();
    assert_eq!(login_key_kind(), Some(login::LoginKeyKind::Scoped));
    login::logout().unwrap();
    // a password login has none, and the session it leaves carries none to its next request
    login::apply_header_keys(Some("device-key"), None, None).unwrap();
    login::login_user("ada", "Secret1!").unwrap();
    assert_eq!(login_key_kind(), None);
    assert_eq!(login_key_id(), None);
    login::apply_header_keys(Some("device-key"), None, None).unwrap();
    let id = guard.session_id();
    drop(guard);
    let cookie = format_session_cookie(&id, false).unwrap();
    let again = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_eq!(again.session_id(), id);
    assert_eq!(current_username().unwrap().as_deref(), Some("ada"));
    assert_eq!(login_key_kind(), None, "the next request by cookie alone");
    assert_eq!(script_kind(), Value::Null);
    assert_eq!(login_key_id(), None, "the next request by cookie alone");
}

#[test]
fn a_query_string_api_key_is_not_consulted() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    create_user(&facade, "ada", "Secret1!");
    create_login_key(&facade, "temp-key", "ada", None);
    save_parameter("api_key", "temp-key");
    let mut other = BTreeMap::new();
    other.insert("api_key".to_string(), "temp-key".to_string());
    assert!(!login::apply_header_keys(None, None, None).unwrap());
    assert!(current_username().unwrap().is_none());
    assert_eq!(other.get("api_key").map(String::as_str), Some("temp-key"));
}

#[test]
fn one_visit_per_bound_session_reuses_a_known_visitor() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    let session_id = guard.session_id();
    assert!(
        visit_id().unwrap().is_none(),
        "a request with no cookie starts no visit"
    );
    assert!(guard.visitor_cookie_header().is_none());
    assert_eq!(count_entity(&facade, VISITOR), 0);
    let session_cookie = guard.session_cookie_header().unwrap();
    drop(guard);

    let guard = bind(&factory, Some(cookie_value(&session_cookie)), None, false).unwrap();
    assert_eq!(guard.session_id(), session_id);
    let visit = visit_id().unwrap().unwrap();
    let visitor = guard.visitor_id().unwrap();
    let visitor_cookie = guard.visitor_cookie_header().unwrap();
    drop(guard);
    let guard = bind(
        &factory,
        Some(cookie_value(&session_cookie)),
        Some(cookie_value(&visitor_cookie)),
        false,
    )
    .unwrap();
    assert_eq!(guard.session_id(), session_id);
    assert_eq!(visit_id().unwrap().as_deref(), Some(visit.as_str()));
    assert_eq!(guard.visitor_id().as_deref(), Some(visitor.as_str()));
    assert_eq!(count_entity(&facade, VISIT), 1);
    drop(guard);

    let guard = bind(&factory, None, Some(&visitor), false).unwrap();
    assert_ne!(guard.session_id(), session_id);
    assert_eq!(guard.visitor_id().as_deref(), Some(visitor.as_str()));
    assert_ne!(visit_id().unwrap().as_deref(), Some(visit.as_str()));
    assert_eq!(count_entity(&facade, VISIT), 2);
    assert_eq!(count_entity(&facade, VISITOR), 1);
    drop(guard);

    let guard = bind(&factory, None, Some("missing-visitor"), false).unwrap();
    assert_ne!(guard.visitor_id().as_deref(), Some("missing-visitor"));
    assert_eq!(count_entity(&facade, VISITOR), 2);
}

/// `server-stats@visit-enabled` false: no Visit is stored, and scripts and other records see none; the session has a key of
/// its own instead, which stays its key, and by which its user, and nobody else, ends it from another browser with what a
/// PASS frontend holds of it.
#[test]
fn with_no_visits_a_session_is_ended_by_a_key_of_its_own() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    set_off(&factory, &["visit-enabled"]);
    let browser = |user: &'static str| {
        let factory = Arc::clone(&factory);
        std::thread::spawn(move || {
            let ctx = factory.new_context();
            let _entered = ctx.enter();
            let guard = bind(&factory, None, None, false).unwrap();
            set_user(user, user);
            start_deferred_visit().unwrap();
            assert!(visit_id().unwrap().is_none(), "no visit is named");
            let key = session_key().unwrap();
            start_deferred_visit().unwrap();
            assert_eq!(session_key().as_deref(), Some(key.as_str()));
            flush_dirty(&factory).unwrap();
            (guard.session_id(), key)
        })
        .join()
        .unwrap()
    };
    let (ada_id, ada_key) = browser("ada");
    let (bob_id, bob_key) = browser("bob");
    assert!(ada_key.starts_with(SESSION_KEY) && ada_key.len() <= 40, "{ada_key}");
    assert_ne!(ada_key, bob_key);
    assert_eq!(count_entity(&facade, VISIT), 0);
    assert_eq!(count_entity(&facade, VISITOR), 2);
    assert_eq!(text(&load_session(&facade, &ada_id), "visitId"), ada_key);

    let _guard = bind(&factory, None, None, false).unwrap();
    set_user("ada", "ada");
    start_deferred_visit().unwrap();
    let own = session_key().unwrap();
    assert!(end_user_visit(&own)
        .unwrap_err()
        .to_string()
        .contains("current session"));
    assert!(end_user_visit(&bob_key)
        .unwrap_err()
        .to_string()
        .contains("not one of yours"));
    assert_eq!(
        end_user_sessions("ada", Some(std::slice::from_ref(&bob_key))).unwrap(),
        0
    );
    assert!(lock_sessions(&factory).is_live(&bob_id));
    assert_eq!(end_user_visit(&ada_key).unwrap(), 1);
    assert!(!lock_sessions(&factory).is_live(&ada_id));
    assert!(read_row(&facade, &ada_id).unwrap().is_none());
    // an administrator's end of the named session, and of every one
    assert_eq!(end_user_sessions("bob", Some(&[bob_key])).unwrap(), 1);
    assert!(!lock_sessions(&factory).is_live(&bob_id));
    let (again, _) = browser("bob");
    assert_eq!(end_user_sessions("bob", None).unwrap(), 1);
    assert!(!lock_sessions(&factory).is_live(&again));
}

/// With no visits a sign-in is written before its response: its row alone lists it, and says whose the key is where it is
/// ended by name from another browser. A session of nobody waits for the flush.
#[test]
fn with_no_visits_a_sign_in_is_written_before_its_response() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    set_off(&factory, &["visit-enabled"]);
    let guard = bind(&factory, None, None, false).unwrap();
    let id = guard.session_id();
    save_parameter("k", "v");
    start_deferred_visit().unwrap();
    end_request().unwrap();
    assert!(load_session_optional(&facade, &id).is_none(), "nobody's: later");
    // written with no user, as by a flush between two requests
    flush_dirty(&factory).unwrap();
    set_user("ada", "ada");
    end_request().unwrap();
    let row = load_session(&facade, &id);
    assert_eq!(text(&row, "userId"), "ada");
    assert_eq!(Some(text(&row, "visitId")), session_key());
    save_parameter("k", "v2");
    let before = text(&row, "sessionRevision");
    end_request().unwrap();
    assert_eq!(
        text(&load_session(&facade, &id), "sessionRevision"),
        before,
        "a later change waits for the flush"
    );
}

/// `server-stats@visitor-enabled` false: no Visitor and no cookie of one, and a cookie from before is not read; the visit
/// is stored without. Both off, a request stores nothing.
#[test]
fn with_no_visitors_there_is_no_visitor_cookie() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let known = {
        let guard = bind(&factory, None, Some("missing-visitor"), false).unwrap();
        guard.visitor_id().unwrap()
    };
    assert_eq!((count_entity(&facade, VISITOR), count_entity(&facade, VISIT)), (1, 1));
    set_off(&factory, &["visitor-enabled"]);
    let guard = bind(&factory, None, Some(&known), false).unwrap();
    assert!(guard.visitor_id().is_none() && guard.visitor_cookie_header().is_none());
    assert!(visit_id().unwrap().is_some());
    drop(guard);
    assert_eq!((count_entity(&facade, VISITOR), count_entity(&facade, VISIT)), (1, 2));
    set_off(&factory, &["visit-enabled", "visitor-enabled"]);
    let guard = bind(&factory, None, Some(&known), false).unwrap();
    assert!(guard.visitor_cookie_header().is_none() && visit_id().unwrap().is_none());
    assert!(session_key().is_some());
    assert_eq!((count_entity(&facade, VISITOR), count_entity(&facade, VISIT)), (1, 2));
}

/// A declined request takes back the Visitor it made where no visits are kept.
#[test]
fn a_declined_request_takes_back_its_visitor_with_no_visits() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    set_off(&factory, &["visit-enabled"]);
    let _scope = RequestSessionScope::begin();
    decline_session();
    let guard = bind(&factory, None, Some("missing-visitor"), false).unwrap();
    assert_eq!(count_entity(&facade, VISITOR), 1);
    take_back_request_visit();
    assert_eq!(count_entity(&facade, VISITOR), 0);
    assert!(guard.visitor_id().is_none() && session_key().is_none());
}

/// The visit gets the client address once: a later request from the same address of the session writes nothing,
/// and one from a new address writes it.
#[test]
fn the_client_address_is_written_to_the_visit_only_when_it_changes() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let session_cookie = bind(&factory, None, None, false)
        .unwrap()
        .session_cookie_header()
        .unwrap();
    let visit_row = |visit: &str| {
        facade
            .find(VISIT)
            .unwrap()
            .eq("visitId", Value::string(visit))
            .use_cache(false)
            .one()
            .unwrap()
            .unwrap()
    };
    let request = |address: &str| {
        let guard = bind(&factory, Some(cookie_value(&session_cookie)), None, false).unwrap();
        remember_client_ip(address).unwrap();
        let visit = visit_id().unwrap().unwrap();
        drop(guard);
        visit
    };
    let visit = request("10.0.0.1");
    let first = visit_row(&visit);
    assert_eq!(first.get("clientIpAddress"), Some(&Value::string("10.0.0.1")));
    std::thread::sleep(std::time::Duration::from_millis(5));
    request("10.0.0.1");
    assert_eq!(
        visit_row(&visit).get("lastUpdatedStamp"),
        first.get("lastUpdatedStamp"),
        "the same address wrote the visit again"
    );
    request("10.0.0.2");
    assert_eq!(
        visit_row(&visit).get("clientIpAddress"),
        Some(&Value::string("10.0.0.2"))
    );
}

#[test]
fn requests_bind_and_touch_while_a_flush_waits_on_sql() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    save_parameter("color", "blue");
    let id = guard.session_id();
    let cookie = guard.session_cookie_header().unwrap();
    drop(guard);

    let blocked = BlockedFlush::new(&id);
    let flusher = {
        let factory = Arc::clone(&factory);
        let id = id.clone();
        std::thread::spawn(move || flush_id(&factory, &id))
    };
    blocked.entered.recv().unwrap();
    let (done, finished) = mpsc::channel();
    let request = {
        let factory = Arc::clone(&factory);
        std::thread::spawn(move || {
            let ctx = factory.new_context();
            let _entered = ctx.enter();
            let touched = bind(&factory, Some(cookie_value(&cookie)), None, false).map(|guard| guard.session_id());
            let fresh = bind(&factory, None, None, false).map(|guard| guard.session_id());
            done.send((touched, fresh)).unwrap();
        })
    };
    // The deadline only turns a regression into a failure instead of a hang.
    let (touched, fresh) = finished
        .recv_timeout(Duration::from_secs(60))
        .expect("bind waited for the flush");
    assert_eq!(touched.unwrap(), id);
    assert_ne!(fresh.unwrap(), id);
    assert!(read_row(&facade, &id).unwrap().is_none(), "the flush is still blocked");
    blocked.release();
    flusher.join().unwrap().unwrap();
    request.join().unwrap();
    let row = load_session(&facade, &id);
    let saved = parse_attributes(&text(&row, "attributes")).unwrap();
    assert_eq!(saved.get(SAVED), Some(&serde_json::json!({"color": "blue"})));
}

#[test]
fn a_write_during_a_flush_stays_dirty_and_is_written_next() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    save_parameter("color", "blue");
    let id = guard.session_id();
    let cookie = guard.session_cookie_header().unwrap();
    drop(guard);

    let blocked = BlockedFlush::new(&id);
    let flusher = {
        let factory = Arc::clone(&factory);
        let id = id.clone();
        std::thread::spawn(move || flush_id(&factory, &id))
    };
    blocked.entered.recv().unwrap();
    let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    save_parameter("color", "red");
    drop(guard);
    blocked.release();
    flusher.join().unwrap().unwrap();

    let saved = |facade: &EntityFacade| {
        let row = load_session(facade, &id);
        parse_attributes(&text(&row, "attributes")).unwrap().remove(SAVED)
    };
    assert_eq!(saved(&facade), Some(serde_json::json!({"color": "blue"})));
    {
        let table = lock_sessions(&factory);
        let live = table.sessions.get(&id).unwrap();
        assert!(needs_flush(live));
        assert!(live.dirty_json.contains(SAVED));
    }
    flush_dirty(&factory).unwrap();
    assert_eq!(saved(&facade), Some(serde_json::json!({"color": "red"})));
    assert!(!needs_flush(lock_sessions(&factory).sessions.get(&id).unwrap()));
}

#[test]
fn cookieless_requests_keep_the_table_within_its_cap() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    lock_sessions(&factory).max_live = Some(5);
    for _ in 0..20 {
        drop(bind(&factory, None, None, false).unwrap());
        assert!(lock_sessions(&factory).sessions.len() <= 5);
    }
    assert_eq!(count_entity(&facade, VISITOR), 0);
    assert_eq!(count_entity(&facade, VISIT), 0);
}

/// A try or a preview in the sim says how many sessions it would end, and ends none: they are the server's own.
#[test]
fn sessions_go_on_when_a_sim_ends_them() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    set_user("ada", "ada");
    flush_dirty(&factory).unwrap();
    let id = guard.session_id();
    drop(guard);
    let _other = bind(&factory, None, None, false).unwrap();
    set_user("root", "root");
    facade.set_sim_active(true);
    let ended = end_user_sessions("ada", None);
    // nor does the session that asks move to another id, with others of its own user
    let bound_id = || with_session(|session| session.bound_id.clone());
    let own_id = bound_id();
    let own = end_user_sessions("root", None);
    facade.set_sim_active(false);
    assert_eq!(ended.unwrap(), 1);
    assert_eq!(own.unwrap(), 0);
    assert!(own_id.is_some() && bound_id() == own_id);
    assert!(load_session_optional(&facade, &id).is_some());
    assert_eq!(end_user_sessions("ada", None).unwrap(), 1);
    assert!(load_session_optional(&facade, &id).is_none());
}

/// The cap counts what the sessions hold too: the ones used longest ago leave the memory, and come back from their rows.
#[test]
fn sessions_that_hold_much_keep_the_table_within_the_bytes_of_its_cap() {
    let (_lock, ctx, _facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    lock_sessions(&factory).max_live = Some(40);
    let text = "x".repeat(100_000);
    let mut cookies = Vec::new();
    for n in 0..8 {
        let guard = bind(&factory, None, None, false).unwrap();
        set_user("ada", "ada");
        save_parameters([("note".to_string(), Value::string(&text))]);
        cookies.push((guard.session_cookie_header().unwrap(), guard.session_id()));
        drop(guard);
        // Sessions made in the same millisecond tie, so each is made older than the next.
        let id = &cookies.last().unwrap().1;
        lock_sessions(&factory).sessions.get_mut(id).unwrap().last_access -= 60_000 - n;
    }
    drop(bind(&factory, None, None, false).unwrap());
    let table = lock_sessions(&factory);
    let bytes: usize = table.sessions.values().map(held).sum();
    assert!(bytes <= 40 * SESSION_BYTES, "{bytes}");
    assert!(table.sessions.contains_key(&cookies.last().unwrap().1));
    drop(table);
    let guard = bind(&factory, Some(cookie_value(&cookies[0].0)), None, false).unwrap();
    assert_eq!(guard.session_id(), cookies[0].1);
    assert_eq!(saved_parameters().unwrap()["note"], text);
}

/// What a session keeps of a request: what a form or a page needs again, within a size, and no secret.
#[test]
fn a_session_keeps_of_a_request_what_a_later_one_needs() {
    let (_lock, ctx, _facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let _guard = bind(&factory, None, None, false).unwrap();
    let parameters = |text: usize| {
        BTreeMap::from([
            ("description".to_string(), Value::string("y".repeat(text))),
            (
                "statusIds".to_string(),
                Value::List(vec![Value::string("A"), Value::string("B")]),
            ),
            ("sql".to_string(), Value::string("select 1")),
            ("newPassword".to_string(), Value::string("not kept")),
            ("code".to_string(), Value::string("123456")),
            ("_requestBodyText".to_string(), Value::string("{}")),
            (
                "person".to_string(),
                Value::Map(std::iter::once(("pin".to_string(), Value::string("1234"))).collect()),
            ),
        ])
    };
    let names = |kept: BTreeMap<String, String>| kept.into_keys().collect::<Vec<_>>();
    // nobody signed in
    set_error_parameters(parameters(100_000));
    assert_eq!(names(error_parameters().unwrap()), ["sql", "statusIds"]);
    set_error_parameters(parameters(10_000));
    assert_eq!(error_parameters().unwrap()["description"].len(), 10_000);
    // a user's long text is there again after a mistake elsewhere in the form
    set_user("ada", "ada");
    set_error_parameters(parameters(100_000));
    assert_eq!(names(error_parameters().unwrap()), ["description", "sql", "statusIds"]);
    assert_eq!(error_parameters().unwrap()["description"].len(), 100_000);

    // the page to come back to goes in a URL
    let last = || {
        with_session(|session| {
            let of = |name: &str| session.attributes.get(name).cloned().unwrap_or_default();
            (of(LAST_PATH), of(LAST_PARAMETERS))
        })
    };
    let query = |note: usize| {
        [
            ("orderId", "100".to_string()),
            ("note", "z".repeat(note)),
            ("login_key", "not kept".to_string()),
        ]
        .map(|(name, value)| (name.to_string(), Value::string(value)))
    };
    save_screen_last("/apps/Order", query(4));
    assert_eq!(
        last(),
        (
            serde_json::json!("/apps/Order"),
            serde_json::json!({ "orderId": "100", "note": "zzzz" })
        )
    );
    save_screen_last("/apps/Order", query(10_000));
    assert_eq!(last(), (serde_json::json!("/apps/Order"), serde_json::json!({})));

    // messages for the next page: long ones cut, and as many as there is room for
    let message = |n: usize| ("m".repeat(n), "info".to_string());
    add_flash(&[message(20)], &["wrong".to_string()], &[]);
    let long: Vec<_> = (0..20).map(|_| message(100_000)).collect();
    add_flash(&long, &[], &[]);
    assert_eq!(flash_messages().unwrap()[0].len(), 20);
    let all: usize = flash_messages().unwrap().iter().map(String::len).sum();
    assert!((8_000..=64 << 10).contains(&all), "{all}");
}

#[test]
fn a_discarded_session_is_never_written() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    save_parameter("color", "blue");
    let id = guard.session_id();
    discard_bound_session();
    drop(guard);
    assert!(!lock_sessions(&factory).sessions.contains_key(&id));
    flush_dirty(&factory).unwrap();
    assert!(read_row(&facade, &id).unwrap().is_none());
    assert_eq!(count_entity(&facade, HTTP_SESSION), 0);
    assert_eq!(count_entity(&facade, VISIT), 0);
}

/// A request that declines its session (impl-commerce F86) takes back the Visit and Visitor its returning cookie started
/// at the bind; the session itself stays, with no visit, so a later request starts its own. Outside a request's scope a
/// decline does nothing.
#[test]
fn a_declined_request_takes_back_the_visit_it_started() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let guard = bind(&factory, None, None, false).unwrap();
    let session_id = guard.session_id();
    let cookie = guard.session_cookie_header().unwrap();
    drop(guard);
    {
        let _scope = RequestSessionScope::begin();
        decline_session();
        assert!(session_declined());
        let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
        assert!(
            visit_id().unwrap().is_some(),
            "the returning cookie starts a visit at the bind"
        );
        take_back_request_visit();
        assert!(visit_id().unwrap().is_none());
        assert_eq!(guard.session_id(), session_id);
        drop(guard);
    }
    assert_eq!(count_entity(&facade, VISIT), 0);
    assert_eq!(count_entity(&facade, VISITOR), 0);
    flush_dirty(&factory).unwrap();
    assert_eq!(text(&load_session(&facade, &session_id), "visitId"), "");
    assert!(!session_declined());
    decline_session();
    assert!(!session_declined(), "no request, no decline");
}

#[test]
fn eviction_writes_a_dirty_session_before_dropping_it() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    lock_sessions(&factory).max_live = Some(3);
    let guard = bind(&factory, None, None, false).unwrap();
    save_parameter("color", "blue");
    let id = guard.session_id();
    let cookie = guard.session_cookie_header().unwrap();
    drop(guard);
    assert!(read_row(&facade, &id).unwrap().is_none());
    // Sessions made in the same millisecond tie, so this one is made the oldest.
    lock_sessions(&factory).sessions.get_mut(&id).unwrap().last_access -= 60_000;
    for _ in 0..5 {
        drop(bind(&factory, None, None, false).unwrap());
    }
    assert!(!lock_sessions(&factory).sessions.contains_key(&id));
    let guard = bind(&factory, Some(cookie_value(&cookie)), None, false).unwrap();
    assert_eq!(guard.session_id(), id);
    assert_eq!(
        saved_parameters().unwrap().get("color").map(String::as_str),
        Some("blue")
    );
}

#[test]
fn stored_attributes_keep_their_text_and_bad_ones_are_errors() {
    let stored = r#"{"a":{"b":[1.50,true,null],"z":"x\"y"},"emoji":"😀","n":12345678901234567890123}"#;
    let parsed = parse_attributes(stored).unwrap();
    assert_eq!(parsed.get("emoji"), Some(&Json::String("\u{1F600}".to_string())));
    assert_eq!(
        attribute_text(parsed.get("n")).as_deref(),
        Some("12345678901234567890123")
    );
    assert_eq!(
        encode_attributes(&parsed),
        "{\"a\":{\"b\":[1.50,true,null],\"z\":\"x\\\"y\"},\"emoji\":\"\u{1F600}\",\"n\":12345678901234567890123}"
    );
    assert!(parse_attributes("[1]").is_err());
    let deep = format!("{{\"a\":{}{}}}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(parse_attributes(&deep).is_err());
}

type FlushHook = Arc<dyn Fn() + Send + Sync>;

static FLUSH_HOOK: std::sync::Mutex<Option<(String, FlushHook)>> = std::sync::Mutex::new(None);

/// Session ids whose flush fails at [`flush_hook`].
static FAILING_FLUSH: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Called by [`flush_id`] after it copied what it writes and before its SQL. An id in [`FAILING_FLUSH`] fails.
pub(super) fn flush_hook(id: &str) -> Result<(), Error> {
    if lock(&FAILING_FLUSH).iter().any(|failing| failing == id) {
        return Err(Error::new("stand-in flush failure"));
    }
    let hook = lock(&FLUSH_HOOK)
        .as_ref()
        .filter(|(hook_id, _)| hook_id == id)
        .map(|(_, hook)| Arc::clone(hook));
    if let Some(hook) = hook {
        hook();
    }
    Ok(())
}

/// Sessions are flushed in id order; the failing ones come first, so a flush that stopped at the first failure would
/// leave the last session unwritten.
#[test]
fn a_session_that_fails_to_flush_does_not_stop_the_others() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let mut ids: Vec<String> = (0..4)
        .map(|n| {
            let guard = bind(&factory, None, None, false).unwrap();
            save_parameter("n", &n.to_string());
            guard.session_id()
        })
        .collect();
    ids.sort();
    let (failing, written) = ids.split_at(3);
    *lock(&FAILING_FLUSH) = failing.to_vec();
    let result = flush_dirty(&factory);
    lock(&FAILING_FLUSH).clear();
    assert!(result.is_err(), "the failures are reported");
    for id in failing {
        assert!(
            read_row(&facade, id).unwrap().is_none(),
            "{id} failed and was not written"
        );
        assert!(needs_flush(lock_sessions(&factory).sessions.get(id).unwrap()));
    }
    for id in written {
        assert!(
            read_row(&facade, id).unwrap().is_some(),
            "{id} is written after the failures"
        );
    }
    flush_dirty(&factory).unwrap();
    for id in failing {
        assert!(
            read_row(&facade, id).unwrap().is_some(),
            "{id} is written by the next flush"
        );
    }
}

/// plans/archive/High-Level-Review.md HL-020: the scheduler's flush writes at most its bound of sessions, and the next one goes
/// on after the last id it reached, round to the first ids, before writing any session again; a session that fails
/// moves the cursor on too.
#[test]
fn a_bounded_session_flush_resumes_where_the_last_pass_stopped() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    let factory = Arc::clone(ctx.factory());
    let dirty = |n: usize| -> String {
        let guard = bind(&factory, None, None, false).unwrap();
        save_parameter("n", &n.to_string());
        guard.session_id()
    };
    let mut ids: Vec<String> = (0..5).map(dirty).collect();
    ids.sort();
    let written = |id: &String| read_row(&facade, id).unwrap().is_some();
    let bound = FlushBound {
        sessions: 2,
        time: Duration::from_secs(60),
    };
    // The second session fails: the pass still stops at its bound, past it.
    *lock(&FAILING_FLUSH) = vec![ids[1].clone()];
    let first = flush_dirty_bounded(&factory, bound);
    lock(&FAILING_FLUSH).clear();
    assert!(first.is_err(), "the failure is reported");
    let after_first: Vec<bool> = ids.iter().map(written).collect();
    assert_eq!(after_first, [true, false, false, false, false]);
    flush_dirty_bounded(&factory, bound).unwrap();
    let after_second: Vec<bool> = ids.iter().map(written).collect();
    assert_eq!(
        after_second,
        [true, false, true, true, false],
        "it went on after the last id reached"
    );
    flush_dirty_bounded(&factory, bound).unwrap();
    assert!(
        ids.iter().all(written),
        "round to the first ids: the one that failed is written now"
    );
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-7.2.3 (docs/security/proofs/V7-Session-Management.md), the generator
/// half, in-process: a new session's id and its session token ([`resolve_id`]) are each [`SESSION_ID_BYTES`] and
/// [`SESSION_TOKEN_BYTES`] (20, so 160 bits, at least the 128 asked) read from the operating system's random source
/// (`getrandom`, in [`random_hex`]), written as lowercase hex. A thousand sessions made in a row have a thousand
/// different ids and tokens, and their bytes take every one of the 256 values. It does not judge the operating system's
/// generator; what a client sees of the id (the signed cookie) is the black-box proof's.
#[test]
fn session_ids_and_tokens_are_160_bits_from_the_operating_systems_random_source() {
    const { assert!(SESSION_ID_BYTES >= 16 && SESSION_TOKEN_BYTES >= 16) };
    let ctx = ExecutionContextFactory::test_context();
    let factory = Arc::clone(ctx.factory());
    let mut ids = std::collections::HashSet::new();
    let mut tokens = std::collections::HashSet::new();
    let mut values = [false; 256];
    for _ in 0..1000 {
        let Resolved::Made { id, replaced: None } = resolve_id(&factory, None, None).unwrap() else {
            panic!("with no id presented a new session is made");
        };
        let token = lock_sessions(&factory)
            .sessions
            .get(&id)
            .and_then(|live| live.columns.session_token.clone())
            .expect("a new session has its token");
        for (text, size) in [(&id, SESSION_ID_BYTES), (&token, SESSION_TOKEN_BYTES)] {
            assert_eq!(text.len(), size * 2, "{text}");
            let bytes: Vec<u8> = (0..size)
                .map(|at| u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).unwrap())
                .collect();
            assert_eq!(
                moqui_lib::codec::hex_encode(&bytes),
                *text,
                "lowercase hex of {size} bytes"
            );
            for byte in bytes {
                values[usize::from(byte)] = true;
            }
        }
        ids.insert(id);
        tokens.insert(token);
    }
    assert_eq!(ids.len(), 1000, "every id is new");
    assert_eq!(tokens.len(), 1000, "every token is new");
    assert!(values.iter().all(|seen| *seen), "the bytes take every value");
    clear_sessions(&factory);
}

/// Holds the flushes of one session id at [`flush_hook`] until released.
struct BlockedFlush {
    entered: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
}

impl BlockedFlush {
    fn new(id: &str) -> Self {
        let (entered_tx, entered) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let release_rx = std::sync::Mutex::new(release_rx);
        let hook: FlushHook = Arc::new(move || {
            let _ = entered_tx.send(());
            let _ = lock(&release_rx).recv();
        });
        *lock(&FLUSH_HOOK) = Some((id.to_string(), hook));
        Self { entered, release }
    }

    fn release(self) {
        *lock(&FLUSH_HOOK) = None;
        let _ = self.release.send(());
    }
}

struct KeyGuard;

impl KeyGuard {
    fn install() -> Self {
        moqui_lib::env::set_property(
            "moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key",
            test_cookie_key(),
        );
        Self
    }
}

impl Drop for KeyGuard {
    fn drop(&mut self) {
        moqui_lib::env::clear_property("moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key");
        reset_session();
    }
}

fn setup() -> (
    moqui_lib::sync::MutexGuard<'static, ()>,
    crate::context::ExecutionContext,
    EntityFacade,
    KeyGuard,
) {
    setup_with("")
}

/// [`setup`] with the attributes `session_config` on the webroot webapp's `session-config`.
fn setup_with(
    session_config: &str,
) -> (
    moqui_lib::sync::MutexGuard<'static, ()>,
    crate::context::ExecutionContext,
    EntityFacade,
    KeyGuard,
) {
    let lock = cookie_tests_lock();
    reset_session();
    let key = KeyGuard::install();
    let ctx = ExecutionContextFactory::test_context_with_conf(&if session_config.is_empty() {
        String::new()
    } else {
        format!(
            r#"<moqui-conf><webapp-list><webapp name="webroot"><session-config {session_config}/></webapp></webapp-list></moqui-conf>"#
        )
    });
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    (lock, ctx, facade, key)
}

/// Set these attributes of `server-stats` to `false`.
fn set_off(factory: &ExecutionContextFactory, names: &[&str]) {
    let settings = names
        .iter()
        .map(|name| (format!("server-stats@{name}"), "false".to_string()));
    factory.set_conf_overlay(settings.collect());
}

fn cookie_tests_lock() -> moqui_lib::sync::MutexGuard<'static, ()> {
    super::cookie_property_lock()
}

fn test_cookie_key() -> String {
    STANDARD.encode([9_u8; 32])
}

fn clear_sessions(factory: &ExecutionContextFactory) {
    lock_sessions(factory).sessions.clear();
}

fn cookie_value(header: &str) -> &str {
    header.split(';').next().unwrap().split_once('=').unwrap().1
}

fn tamper_mac(value: &str) -> String {
    let (id, mac) = value.split_once('.').unwrap();
    let mut raw = URL_SAFE_NO_PAD.decode(mac).unwrap();
    raw[0] ^= 0x01;
    format!("{id}.{}", URL_SAFE_NO_PAD.encode(raw))
}

fn attributes_json(saved: &str, error: &str) -> String {
    let mut saved_map = BTreeMap::new();
    saved_map.insert("a".to_string(), saved.to_string());
    let mut error_map = BTreeMap::new();
    error_map.insert("b".to_string(), error.to_string());
    let mut root = BTreeMap::new();
    root.insert(SAVED.to_string(), json_string_map(&saved_map));
    root.insert(ERROR_PARAMETERS.to_string(), json_string_map(&error_map));
    root.insert("moqui.second.factor".to_string(), Json::String("kept".to_string()));
    encode_attributes(&root)
}

fn exec_update(facade: &EntityFacade, columns: &[&str], params: &[Value]) {
    let sql = facade
        .with_entity(HTTP_SESSION, |entity, dialect, _| {
            let condition = moqui_db::sql::Condition::bound("sessionId", moqui_db::sql::CompareOp::Equals);
            moqui_db::sql::update(entity, dialect, columns, Some(&condition)).map(|statement| statement.sql)
        })
        .unwrap();
    let tx = facade.transactions_for(HTTP_SESSION).unwrap();
    crate::entity::exec::with_reserve_tx(&tx, |conn| {
        conn.execute(&sql, params)?;
        Ok(())
    })
    .unwrap();
}

fn create_user(facade: &EntityFacade, username: &str, password: &str) {
    let stored = simple_hash(password, "s4lt", "SHA-256", false).unwrap();
    let mut value = facade.make_value(USER_ACCOUNT).unwrap();
    value.set("userId", Value::string(username));
    value.set("username", Value::string(username));
    value.set("currentPassword", Value::string(stored));
    value.set("passwordSalt", Value::string("s4lt"));
    value.set("passwordHashType", Value::string("SHA-256"));
    value.set("passwordBase64", Value::string("N"));
    value.create(facade).unwrap();
}

fn create_login_key(facade: &EntityFacade, key: &str, user_id: &str, thru_millis: Option<i64>) {
    let mut row = facade.make_value("moqui.security.UserLoginKey").unwrap();
    row.set("loginKey", Value::string(hash_login_key(key).unwrap()));
    row.set("userId", Value::string(user_id));
    row.set("scope", Value::string(login::ACCOUNT_KEY_SCOPE));
    row.set("fromDate", stamp(1));
    if let Some(millis) = thru_millis {
        row.set("thruDate", stamp(millis));
    }
    row.create(facade).unwrap();
}

fn load_session(facade: &EntityFacade, id: &str) -> EntityValue {
    load_session_optional(facade, id).unwrap_or_else(|| panic!("missing session {id}"))
}

fn load_session_optional(facade: &EntityFacade, id: &str) -> Option<EntityValue> {
    facade
        .find(HTTP_SESSION)
        .unwrap()
        .eq("sessionId", Value::string(id))
        .one()
        .unwrap()
}

fn count_entity(facade: &EntityFacade, name: &str) -> usize {
    facade.find(name).unwrap().list().unwrap().len()
}

fn text(value: &EntityValue, field: &str) -> String {
    value.get(field).and_then(Value::as_str).unwrap_or("").to_string()
}

fn i64_field(value: &EntityValue, field: &str) -> i64 {
    match value.get(field) {
        Some(Value::I64(number)) => *number,
        Some(Value::I32(number)) => i64::from(*number),
        _ => 0,
    }
}

fn stamp(millis: i64) -> Value {
    moqui_lib::object::basic_convert(&Value::I64(millis), "Timestamp").value
}

#[test]
fn ending_a_visit_continues_after_one_session_delete_fails() {
    let (_lock, ctx, facade, _key) = setup();
    let _entered = ctx.enter();
    set_user("ada", "ada");
    let mut visit = facade.make_value(VISIT).unwrap();
    visit.set("visitId", Value::string("independent"));
    visit.set("userId", Value::string("ada"));
    visit.create(&facade).unwrap();
    for id in ["a", "b", "c"] {
        let mut row = facade.make_value(HTTP_SESSION).unwrap();
        row.set("sessionId", Value::string(id));
        row.set("visitId", Value::string("independent"));
        row.create(&facade).unwrap();
    }
    let published = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = Arc::clone(&published);
    let _subscription = crate::notify::subscribe(
        crate::notify::SESSION_END,
        Arc::new(move |message| {
            if message.body["sessionIds"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id == "a"))
            {
                captured.lock().unwrap().push(message.body.clone());
            }
        }),
    )
    .unwrap();
    let attempted = std::cell::RefCell::new(Vec::new());
    let tx = facade.transactions_for(VISIT).unwrap();
    tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
        let ended = end_user_visit_using("independent", |facade, id| {
            attempted.borrow_mut().push(id.to_string());
            if id == "b" {
                Err(Error::new("injected delete failure"))
            } else {
                delete_session_row(facade, id)
            }
        })
        .unwrap();
        assert_eq!(ended, 2);
        Ok(())
    })
    .unwrap();
    assert_eq!(*attempted.borrow(), ["a", "b", "c"]);
    assert_eq!(
        published.lock().unwrap().as_slice(),
        &[serde_json::json!({"sessionIds":["a","c"],"ofVisits":["independent"]})]
    );
    assert!(load_session_optional(&facade, "a").is_none());
    assert!(load_session_optional(&facade, "b").is_some());
    assert!(load_session_optional(&facade, "c").is_none());
    let visit = facade
        .find(VISIT)
        .unwrap()
        .eq("visitId", Value::string("independent"))
        .one()
        .unwrap()
        .unwrap();
    assert!(visit.get("thruDate").is_some_and(|value| !value.is_null()));
}
