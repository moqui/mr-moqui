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

/// No more of a user's password checks run at once than the account has failures left, and a check that ends
/// frees its place; other users are not held by it.
#[test]
fn concurrent_checks_of_one_user_are_bounded_by_the_failures_left() {
    let ctx = ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    let first = LoginCheck::enter("ada", 2).expect("first");
    let second = LoginCheck::enter("ada", 2).expect("second");
    assert!(LoginCheck::enter("ada", 2).is_none());
    assert!(LoginCheck::enter("bob", 2).is_some());
    drop(first);
    let third = LoginCheck::enter("ada", 2).expect("a place came free");
    drop((second, third));
    // An account past its failures still gets one check, and an empty user id is not held.
    let one = LoginCheck::enter("ada", -3).expect("one");
    assert!(LoginCheck::enter("ada", -3).is_none());
    drop(one);
    assert!(LoginCheck::enter("", 0).is_some() && LoginCheck::enter("", 0).is_some());

    // A check past the bound waits for one to end, here on another thread.
    let held = LoginCheck::enter("ada", 1).expect("held");
    let factory = Arc::clone(ctx.factory());
    let started = std::time::Instant::now();
    let ender = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        drop(held);
        drop(factory);
    });
    LoginCheck::wait("ada");
    assert!(
        started.elapsed() < Duration::from_millis(900),
        "{:?}",
        started.elapsed()
    );
    assert!(LoginCheck::enter("ada", 1).is_some());
    ender.join().unwrap();
}

/// ASVS 6.3.8: guesses sent at once for a name with no account wait for one another as an account's do, so the times of
/// the answers do not tell which names have accounts. Every place of the name is held here, as by guesses under way: one
/// more waits until a place comes free, by the login form and by a password change. Past the failures an account has the
/// name is locked and its guess waits for nothing, as an account's in its lock window. An account that is not allowed
/// from here or is closed is refused in the same way. The control is an account that is checked, which waits so too.
/// Does not prove the times equal: see the row.
#[test]
fn guesses_for_an_unknown_name_wait_as_those_of_an_account_do() {
    let (ctx, facade) = open_ctx();
    create_user(&facade, "real", "Secret1!", |value| {
        value.set("successiveFailedLogins", Value::I64(policy::max_failures()));
    });
    create_user(&facade, "elsewhere", "Secret1!", |value| {
        value.set("ipAllowed", Value::string("10.9.8.7"));
    });
    create_user(&facade, "closed", "Secret1!", |value| {
        value.set("disabled", Value::string("Y"));
    });
    let _guard = ctx.enter();
    let logins = LoginCheck::checking();
    let factory = Arc::clone(ctx.factory());
    // whether a guess for `name` waits while `place` is taken, and is refused once it is free
    let waits = |name: &str, place: &str, by_change: bool| {
        let held: Vec<LoginCheck> =
            std::iter::from_fn(|| LoginCheck::enter(place, policy::max_failures() + 1)).collect();
        let (done, answered) = std::sync::mpsc::channel();
        let factory = Arc::clone(&factory);
        let given = name.to_string();
        let guess = std::thread::spawn(move || {
            let context = factory.new_context();
            let _entered = context.enter();
            let refused = if by_change {
                check_old_password("", "wrong", &given).unwrap().is_none()
            } else {
                login_user(&given, "wrong").is_err()
            };
            done.send(()).unwrap();
            refused
        });
        // longer than the hash takes; one that waits for a place looks again each second
        let waited = answered.recv_timeout(Duration::from_millis(700)).is_err();
        drop(held);
        assert!(guess.join().unwrap(), "{name} is refused");
        waited
    };
    let unknown = |name: &str| format!("?{:016x}", logins.unknown.key(name));
    // one of the names that start with no failures
    let nobody = (0..200)
        .map(|index| format!("nobody{index}"))
        .find(|name| logins.unknown.left(logins.unknown.key(name), 0) == Some(policy::max_failures() + 1))
        .expect("a name with no failures");

    assert!(waits("real", "real", false), "the control: an account's guess waits");
    for name in [nobody.as_str(), "elsewhere", "closed"] {
        assert!(waits(name, &unknown(name), false), "{name}: a sign-in waits");
    }
    assert!(waits(&nobody, &unknown(&nobody), true), "a password change waits");
    for _ in 0..=policy::max_failures() {
        logins.unknown.count(logins.unknown.key(&nobody), now_millis());
    }
    assert!(
        !waits(&nobody, &unknown(&nobody), false),
        "a locked name's guess does not"
    );
}

/// Concurrent logins of one user with the right password all succeed: those past the bound wait their turn.
/// Logins of one user at once write one history row: the minute is claimed before the worker counts the rows.
#[test]
fn concurrent_logins_of_one_user_leave_one_history_row() {
    let (ctx, facade) = open_ctx();
    create_user(&facade, "many", "Secret1!", |_| {});
    let factory = Arc::clone(ctx.factory());
    let start = Arc::new(std::sync::Barrier::new(8));
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let factory = Arc::clone(&factory);
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                let context = factory.new_context();
                let _entered = context.enter();
                start.wait();
                login_user("many", "Secret1!").is_ok()
            })
        })
        .collect();
    for thread in threads {
        assert!(thread.join().unwrap());
    }
    let _guard = ctx.enter();
    let user_id = text(&load_user(&facade, "many"), "userId");
    let rows = facade
        .find(USER_LOGIN_HISTORY)
        .unwrap()
        .eq("userId", Value::string(&user_id))
        .list()
        .unwrap();
    assert_eq!(rows.len(), 1);
}

/// SEC-WEB-87: a second factor's code that counts as a login is compared behind the password's gate. With one failure
/// left and that place held, even the right code is counted and not compared, and locks the account. Codes sent at
/// once lock the account.
#[test]
fn codes_sent_at_once_are_gated_and_each_counted() {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::bounded(2, 16),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    {
        let _authz = ctx.disable_authz();
        crate::service::load_definitions().unwrap();
    }
    create_user(&facade, "codes", "Secret1!", |value| {
        value.set("successiveFailedLogins", Value::I64(policy::max_failures()));
    });
    let mut factor = facade.make_value("moqui.security.UserAuthcFactor").unwrap();
    factor.set("factorId", Value::string("CODES_1"));
    factor.set("userId", Value::string("codes"));
    factor.set("factorTypeEnumId", Value::string("UafSingleUse"));
    factor.set(
        "factorOption",
        Value::string(super::super::factor::single_use_hash("70316001").unwrap()),
    );
    factor.set("fromDate", stamp(now_millis() - 60_000));
    factor.create(&facade).unwrap();
    let factory = Arc::clone(ctx.factory());
    // a code of the pre-authenticated user, as `/rest/verifyOtp` and `Login/login` send it
    let send = move |code: &'static str| {
        let factory = Arc::clone(&factory);
        std::thread::spawn(move || {
            let context = factory.new_context();
            let _entered = context.enter();
            let _web = crate::web::install(BTreeMap::new());
            awaits_code(&entity_facade().unwrap(), "codes");
            let parameters = BTreeMap::from([("code".to_string(), Value::string(code))]);
            let out = crate::service::sync(super::super::factor::VALIDATE_CODE, &parameters).unwrap();
            let errors = context.message().errors().join("; ");
            assert!(errors.is_empty(), "{errors}");
            out.get("verified") == Some(&Value::Bool(true))
        })
    };

    // the one place held by a code being checked: the right code past it is counted and not compared, which locks
    let held = LoginCheck::enter("codes", 1).expect("the one place");
    assert!(
        !send("70316001").join().unwrap(),
        "a code past the failures left is not compared"
    );
    drop(held);
    let account = load_user(&facade, "codes");
    assert_eq!(
        i64_field(&account, "successiveFailedLogins"),
        policy::max_failures() + 1
    );
    assert_eq!(
        text(&account, "disabled"),
        "Y",
        "the code past the failures left locked the account"
    );

    // unlocked, twelve codes at once, the right one among them: each refused one counted once, and the account locked
    update_user(
        &facade,
        "codes",
        &[
            ("successiveFailedLogins", Value::I64(0)),
            ("disabled", Value::string("N")),
            ("disabledDateTime", Value::Null),
        ],
    )
    .unwrap();
    let mut burst: Vec<_> = (0..11).map(|_| send("22222222")).collect();
    burst.push(send("70316001"));
    let verified = burst
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .filter(|verified| *verified)
        .count();
    let account = load_user(&facade, "codes");
    let counted = i64_field(&account, "successiveFailedLogins");
    // The test database's transactions each work on a snapshot with no row lock, so two counts committed together can
    // still keep one; on Postgres the update waits for the other and counts again (write_failed_increment), which the
    // security proof V6Authentication 6.6.3 shows. Here: no more than the failures left were compared, and it locked.
    assert_eq!(
        text(&account, "disabled"),
        "Y",
        "counted {counted}, verified {verified}"
    );
    assert!(counted > policy::max_failures(), "counted {counted}");
}

/// SEC-WEB-87: a factor's code is taken by one conditional update: a single-use code while it has not ended, an
/// authenticator factor's step only after the last one it took. Two right submissions at once are the host test
/// `second_factor_codes` on Postgres, as this test database has no row locks.
#[test]
fn a_code_is_taken_by_a_conditional_update() {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::bounded(2, 16),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    {
        let _authz = ctx.disable_authz();
        crate::service::load_definitions().unwrap();
    }
    create_user(&facade, "twice", "Secret1!", |_| {});
    for (factor_id, kind) in [("TWICE_1", "UafSingleUse"), ("TWICE_T", "UafTotp")] {
        let mut factor = facade.make_value("moqui.security.UserAuthcFactor").unwrap();
        factor.set("factorId", Value::string(factor_id));
        factor.set("userId", Value::string("twice"));
        factor.set("factorTypeEnumId", Value::string(kind));
        factor.set(
            "factorOption",
            Value::string(super::super::factor::single_use_hash("70316001").unwrap()),
        );
        factor.set("fromDate", stamp(now_millis() - 60_000));
        // a printed code is in date for a year
        factor.set("thruDate", stamp(now_millis() + 365 * 86_400_000));
        factor.create(&facade).unwrap();
    }
    assert_eq!(
        check_counted_code("twice", "70316001").unwrap().as_deref(),
        Some("TWICE_1")
    );
    assert_eq!(
        check_counted_code("twice", "70316001").unwrap(),
        None,
        "the code was taken"
    );
    // two takes that read the same thruDate, the second with an earlier now (a request that began first and was held
    // on the row lock): the second matches nothing once the first has ended the code
    let read = facade
        .find(USER_AUTHC_FACTOR)
        .unwrap()
        .eq("factorId", Value::string("TWICE_T"))
        .one()
        .unwrap()
        .and_then(|row| row.get("thruDate").cloned())
        .expect("a thruDate a year ahead");
    let tx = facade.transactions_for(USER_AUTHC_FACTOR).unwrap();
    let now = now_millis();
    assert!(take_single_use(&facade, &tx, "TWICE_T", &read, now).unwrap());
    assert!(
        !take_single_use(&facade, &tx, "TWICE_T", &read, now - 5_000).unwrap(),
        "the later take of the same read"
    );
    let ended = facade
        .find(USER_AUTHC_FACTOR)
        .unwrap()
        .eq("factorId", Value::string("TWICE_T"))
        .one()
        .unwrap()
        .and_then(|row| row.get("thruDate").and_then(value_millis))
        .expect("ended");
    assert_eq!(ended, now);
    assert!(
        !take_factor_code("TWICE_1", None).unwrap(),
        "a single-use code ended is not taken again"
    );
    assert!(take_factor_code("TWICE_T", Some(5)).unwrap());
    assert!(!take_factor_code("TWICE_T", Some(5)).unwrap(), "the same step");
    assert!(!take_factor_code("TWICE_T", Some(4)).unwrap(), "an earlier step");
    assert!(take_factor_code("TWICE_T", Some(6)).unwrap());
}

#[test]
fn concurrent_logins_of_one_user_all_succeed() {
    let (ctx, facade) = open_ctx();
    create_user(&facade, "par", "Secret1!", |_| {});
    let factory = Arc::clone(ctx.factory());
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let factory = Arc::clone(&factory);
            std::thread::spawn(move || {
                let context = factory.new_context();
                let _entered = context.enter();
                login_user("par", "Secret1!").is_ok()
            })
        })
        .collect();
    for thread in threads {
        assert!(thread.join().unwrap());
    }
}

use std::time::{SystemTime, UNIX_EPOCH};

use moqui_lib::object::{basic_convert, Value};

use super::super::password::{passwords_match, simple_hash};
use super::super::pre_authc::PRE_AUTHC_USERNAME;
use super::super::session;

use super::*;
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;

#[test]
fn login_user_sets_current_username_and_logout_clears_it() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    session::add_flash_message("keep");
    assert_eq!(login_user("", "Secret1!").unwrap_err().to_string(), INVALID_LOGIN);
    assert_eq!(login_user("ada", "").unwrap_err().to_string(), INVALID_LOGIN);
    assert_eq!(
        login_user("missing", "Secret1!").unwrap_err().to_string(),
        INVALID_LOGIN
    );
    assert_eq!(session::flash_messages().unwrap(), vec!["keep".to_string()]);
    assert!(session::current_username().unwrap().is_none());

    login_anonymous().unwrap();
    assert!(session::current_username().unwrap().is_none());
    assert!(session::is_anonymous().unwrap());

    create_user(&facade, "ada", "Secret1!", |value| {
        value.set("locale", Value::string("en"));
        value.set("timeZone", Value::string("UTC"));
    });
    login_user("ada", "Secret1!").unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    assert!(!session::is_anonymous().unwrap());
    assert_eq!(session::locale().unwrap().as_deref(), Some("en"));
    assert_eq!(session::time_zone().unwrap().as_deref(), Some("UTC"));
    assert_eq!(session::csrf_token().unwrap().len(), 40);
    assert_eq!(session::flash_messages().unwrap(), vec!["keep".to_string()]);

    logout().unwrap();
    assert!(session::current_username().unwrap().is_none());
    assert!(!session::is_anonymous().unwrap());
    let row = load_user(&facade, "ada");
    assert_eq!(text(&row, "hasLoggedOut"), "Y");
    session::reset_session();
}

/// A job's borrowed sign-in (internal login, then `logout_local`) writes nothing to the account: a person's
/// `hasLoggedOut` stays as it was, set or not, so a job neither ends nor brings back the person's sessions; a person's
/// own sign-in clears it, and `logout` sets it.
#[test]
fn a_jobs_login_and_logout_local_leave_has_logged_out_alone() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "job.user", "Secret1!", |_| {});
    let flag = || text(&load_user(&facade, "job.user"), "hasLoggedOut");
    let before = flag();
    internal_login_user("job.user").unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("job.user"));
    logout_local().unwrap();
    assert!(session::current_username().unwrap().is_none());
    assert_eq!(flag(), before, "not marked logged out");

    login_user("job.user", "Secret1!").unwrap();
    logout().unwrap();
    assert_eq!(flag(), "Y");
    internal_login_user("job.user").unwrap();
    logout_local().unwrap();
    assert_eq!(flag(), "Y", "a job's login does not clear it");
    login_user("job.user", "Secret1!").unwrap();
    assert_eq!(flag(), "N", "a person's sign-in clears it");
    logout_local().unwrap();
    session::reset_session();
}

/// A person's sign-in by an SSH key the host checked clears `hasLoggedOut`, as a password does; the session's
/// operations after it (an internal login each, ended by `logout_local`) leave it as it is.
#[test]
fn an_ssh_key_sign_in_is_a_persons_and_clears_has_logged_out() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "key.user", "Secret1!", |_| {});
    let flag = || text(&load_user(&facade, "key.user"), "hasLoggedOut");
    login_user("key.user", "Secret1!").unwrap();
    logout().unwrap();
    assert_eq!(flag(), "Y");
    login_ssh_key_user("key.user", "").unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("key.user"));
    assert_eq!(flag(), "N", "a key sign-in is a person's");
    logout_local().unwrap();
    assert_eq!(flag(), "N", "an operation's borrowed login ends without a sign-out");
    session::reset_session();
}

/// SEC-FIL-89: an SSH key sign-in checks the account's ipAllowed against the SSH peer, as the SSH password login does,
/// and is recorded in the login history.
#[test]
fn an_ssh_key_sign_in_checks_ip_allowed_and_is_recorded() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ssh.key", "Secret1!", |value| {
        value.set("ipAllowed", Value::string("10.1.*.*"));
    });
    assert!(login_ssh_key_user("ssh.key", "192.0.2.10").is_err());
    assert!(session::current_username().unwrap().is_none());
    login_ssh_key_user("ssh.key", "10.1.2.3").unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ssh.key"));
    logout_local().unwrap();
    let history = facade
        .find(USER_LOGIN_HISTORY)
        .unwrap()
        .eq("userId", Value::string("ssh.key"))
        .list()
        .unwrap();
    assert!(!history.is_empty(), "a key sign-in leaves a history row");
    session::reset_session();
}

/// What a user turned off for agents stays off over a logout and another user's login when an internal login signs them in
/// again (user/withhold.rs), so a service that works as someone else widens nothing. A sign-in with a credential after a
/// sign-out is whole, but for what its own credential withholds; a local login puts back what was kept.
#[test]
fn a_sign_in_with_a_credential_is_whole_and_an_internal_login_as_narrow_as_before() {
    use super::super::withhold::{floor_scope, set_withheld, withheld, Withheld};
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "narrow.user", "Secret1!", |_| {});
    create_user(&facade, "other.user", "Secret1!", |_| {});
    login_user("narrow.user", "Secret1!").unwrap();
    let key = get_login_key(None).unwrap();
    let off = Some(Arc::new(Withheld {
        permissions: ["P1".to_string()].into(),
        ..Withheld::default()
    }));
    let narrow = || {
        logout().unwrap();
        internal_login_user("narrow.user").unwrap();
        set_withheld(off.clone());
        internal_login_user("other.user").unwrap();
        assert_eq!(withheld(), None, "another user is whole");
        internal_login_user("narrow.user").unwrap();
        assert_eq!(withheld(), off, "the user again, by an internal login");
        logout().unwrap();
        internal_login_user("narrow.user").unwrap();
        assert_eq!(withheld(), off, "and after a sign-out");
        drop(login_user_local("other.user", "Secret1!").unwrap());
        logout_local().unwrap();
        drop(login_user_local("other.user", "Secret1!").unwrap());
        internal_login_user("narrow.user").unwrap();
        assert_eq!(withheld(), off, "and after a local login of another user");
        logout().unwrap();
    };
    let whole = |how: &str| {
        assert_eq!(session::current_username().unwrap().as_deref(), Some("narrow.user"));
        assert!(withheld().is_none_or(|held| !held.permissions.contains("P1")), "{how}");
        logout().unwrap();
        internal_login_user("narrow.user").unwrap();
        assert!(
            withheld().is_none_or(|held| !held.permissions.contains("P1")),
            "{how}, then an internal login"
        );
    };
    narrow();
    login_user("narrow.user", "Secret1!").unwrap();
    whole("a password");
    narrow();
    login_user_key(&key).unwrap();
    whole("a login key");
    narrow();
    login_external_user("narrow.user", None).unwrap();
    whole("an identity provider");
    narrow();
    login_ssh_key_user("narrow.user", "").unwrap();
    whole("an SSH key");
    assert_eq!(floor_scope(), None);
    session::reset_session();
}

/// ASVS v5.0.0-11.5.1: an app password, and the first administrator's setup secret made as one, has 128 random bits or
/// more, and is told from an account's password by its form.
#[test]
fn an_app_password_has_at_least_128_random_bits() {
    let password = new_app_password().unwrap();
    let key = app_password_key(&password);
    let symbols: std::collections::BTreeSet<char> = (0..40)
        .flat_map(|_| {
            app_password_key(&new_app_password().unwrap())
                .chars()
                .collect::<Vec<_>>()
        })
        .collect();
    let bits = (symbols.len() as f64).log2() * key.len() as f64;
    assert!(bits >= 128.0, "{bits} bits: {} of {} symbols", key.len(), symbols.len());
    assert!(password.split('-').all(|group| group.len() == 4), "groups of four");
    assert!(looks_like_app_password(&password));
    assert!(!looks_like_app_password(&password[1..]));
}

/// SEC-WEB-06: a request by a login key or an app password after a sign-out elsewhere signs the request in but leaves
/// `hasLoggedOut` set, so a session that made no request since the sign-out still ends at its next one; only an
/// interactive sign-in (a password, an identity provider) clears it.
#[test]
fn a_key_or_app_password_login_leaves_has_logged_out_set() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "race.user", "Secret1!", |_| {});
    let user_id = text(&load_user(&facade, "race.user"), "userId");
    let flag = || text(&load_user(&facade, "race.user"), "hasLoggedOut");
    internal_login_user("race.user").unwrap();
    let key = get_login_key(None).unwrap();
    logout_local().unwrap();
    let password = new_app_password().unwrap();
    let mut row = facade.make_value(USER_APP_PASSWORD).unwrap();
    row.set("appPasswordId", Value::string("AP_race"));
    row.set("userId", Value::string(&user_id));
    row.set("scope", Value::string("dav"));
    row.set(
        "passwordHash",
        Value::string(password::hash_login_key(&app_password_key(&password)).unwrap()),
    );
    row.create(&facade).unwrap();

    login_user("race.user", "Secret1!").unwrap();
    logout().unwrap();
    assert_eq!(flag(), "Y");
    login_user_key(&key).unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("race.user"));
    logout_local().unwrap();
    assert_eq!(flag(), "Y", "a login key does not undo the sign-out");
    login_app_password("race.user", &password, "dav").unwrap();
    logout_local().unwrap();
    assert_eq!(flag(), "Y", "an app password does not undo the sign-out");
    login_external_user("race.user", None).unwrap();
    assert_eq!(flag(), "N", "an identity provider's sign-in is a person's");
    logout().unwrap();
    login_user("race.user", "Secret1!").unwrap();
    assert_eq!(flag(), "N", "a password sign-in clears it");
    logout_local().unwrap();
    session::reset_session();
}

#[test]
fn a_legacy_hash_verifies_and_the_stored_value_becomes_an_argon2_string() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    login_user("ada", "Secret1!").unwrap();
    let row = load_user(&facade, "ada");
    let stored = text(&row, "currentPassword");
    assert!(stored.starts_with("$argon2id$"), "{stored}");
    assert_eq!(text(&row, "passwordHashType"), "argon2");
    assert!(passwords_match("Secret1!", &stored, "argon2", "", false).unwrap());
    logout().unwrap();
    session::reset_session();
}

/// A stored argon2 hash under the conf's cost (the crate defaults, which this build wrote before the cost was a
/// setting) is made again at that cost by the sign-in that proves the password.
#[test]
fn an_argon2_hash_under_the_confs_cost_is_made_again_at_the_next_sign_in() {
    use argon2::password_hash::PasswordHasher as _;
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let cheaper = argon2::Argon2::default()
        .hash_password(b"Secret1!")
        .unwrap()
        .to_string();
    assert!(cheaper.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{cheaper}");
    create_user(&facade, "ada", "Secret1!", |value| {
        value.set("currentPassword", Value::string(cheaper.clone()));
        value.set("passwordSalt", Value::string(""));
        value.set("passwordHashType", Value::string("argon2"));
    });
    login_user("ada", "Secret1!").unwrap();
    let stored = text(&load_user(&facade, "ada"), "currentPassword");
    assert!(stored.starts_with("$argon2id$v=19$m=65536,t=3,p=1$"), "{stored}");
    assert!(passwords_match("Secret1!", &stored, "argon2", "", false).unwrap());
    logout().unwrap();
    session::reset_session();
}

#[test]
fn a_count_the_driver_gives_as_a_decimal_is_its_number() {
    // Postgres reads a NUMERIC(20,0) column, such as successiveFailedLogins, as a decimal
    assert_eq!(value_i64(&Value::Decimal("3".parse().unwrap())), Some(3));
    assert_eq!(value_i64(&Value::Decimal("3.5".parse().unwrap())), None);
    assert_eq!(value_i64(&Value::I32(2)), Some(2));
}

#[test]
fn the_fourth_failed_login_disables_the_account_the_third_does_not_and_it_survives_rollback() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    session::add_flash_message("keep");
    create_user(&facade, "ada", "Secret1!", |_| {});
    crate::web::take_auth_failure();
    for _ in 0..3 {
        assert_eq!(login_user("ada", "wrong").unwrap_err().to_string(), INVALID_LOGIN);
        // noted for the web protection, once taken
        assert!(crate::web::take_auth_failure());
        assert!(!crate::web::take_auth_failure());
    }
    let before = load_user(&facade, "ada");
    assert_eq!(i64_field(&before, "successiveFailedLogins"), 3);
    assert_ne!(text(&before, "disabled"), "Y");

    facade.begin(USER_ACCOUNT, None).unwrap();
    let mut hinted = load_user(&facade, "ada");
    hinted.set("passwordHint", Value::string("changed"));
    hinted.update(&facade).unwrap();
    let failed = login_user("ada", "wrong");
    facade.rollback(USER_ACCOUNT).unwrap();
    assert_eq!(failed.unwrap_err().to_string(), INVALID_LOGIN);

    let after = load_user(&facade, "ada");
    assert_eq!(i64_field(&after, "successiveFailedLogins"), 4);
    assert_eq!(text(&after, "disabled"), "Y");
    assert!(!after.get("disabledDateTime").is_none_or(Value::is_null));
    assert_eq!(text(&after, "passwordHint"), "original");
    assert!(session::current_username().unwrap().is_none());
    assert_eq!(session::flash_messages().unwrap(), vec!["keep".to_string()]);
    session::reset_session();
}

#[test]
fn disabled_without_a_timestamp_stays_disabled_and_terminate_does_not_increment() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "stuck", "Secret1!", |value| {
        value.set("disabled", Value::string("Y"));
    });
    assert_eq!(login_user("stuck", "Secret1!").unwrap_err().to_string(), INVALID_LOGIN);
    let stuck = load_user(&facade, "stuck");
    assert_eq!(text(&stuck, "disabled"), "Y");
    assert_eq!(i64_field(&stuck, "successiveFailedLogins"), 1);
    assert!(!text(&stuck, "currentPassword").starts_with("$argon2"));

    create_user(&facade, "gone", "Secret1!", |value| {
        value.set("terminateDate", stamp(1));
    });
    assert_eq!(login_user("gone", "Secret1!").unwrap_err().to_string(), INVALID_LOGIN);
    let gone = load_user(&facade, "gone");
    assert_eq!(i64_field(&gone, "successiveFailedLogins"), 0);
    assert!(!text(&gone, "currentPassword").starts_with("$argon2"));
    session::reset_session();
}

/// What is decided as another user ([`super::super::as_user`]) goes on for an open account, one locked for a while after
/// failed sign-ins and one with an end date ahead.
#[test]
fn an_open_account_and_one_locked_for_a_while_decide_as_their_user() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "open", "Secret1!", |_| {});
    create_user(&facade, "locked", "Secret1!", |value| {
        value.set("disabled", Value::string("Y"));
        value.set("disabledDateTime", stamp(now_millis()));
    });
    create_user(&facade, "leaving", "Secret1!", |value| {
        value.set("terminateDate", stamp(now_millis() + 86_400_000));
    });
    for user in ["open", "locked", "leaving"] {
        let decided = super::super::as_user(user, || session::current_user_id().unwrap()).flatten();
        assert_eq!(decided.as_deref(), Some(user));
    }
}

/// SEC-WEB-01: failed logins on an account disabled for good never give it a lock time, which would end by itself.
#[test]
fn failed_logins_do_not_turn_a_permanent_disable_into_a_timed_lock() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "stuck", "Secret1!", |value| {
        value.set("disabled", Value::string("Y"));
    });
    for _ in 0..6 {
        assert_eq!(login_user("stuck", "wrong").unwrap_err().to_string(), INVALID_LOGIN);
    }
    let stuck = load_user(&facade, "stuck");
    assert_eq!(text(&stuck, "disabled"), "Y");
    assert!(stuck.get("disabledDateTime").is_none_or(Value::is_null));
    assert_eq!(i64_field(&stuck, "successiveFailedLogins"), 6);
    assert_eq!(login_user("stuck", "Secret1!").unwrap_err().to_string(), INVALID_LOGIN);
    session::reset_session();
}

/// SEC-ADM-01: a password change ends a tarpit lock but leaves an account disabled for good disabled.
#[test]
fn a_password_change_keeps_a_permanent_disable_and_ends_a_timed_lock() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "stuck", "Secret1!", |value| {
        value.set("disabled", Value::string("Y"));
    });
    change_password("stuck", "Secret2!").unwrap();
    let stuck = load_user(&facade, "stuck");
    assert_eq!(text(&stuck, "disabled"), "Y");
    assert_eq!(login_user("stuck", "Secret2!").unwrap_err().to_string(), INVALID_LOGIN);

    create_user(&facade, "locked", "Secret1!", |value| {
        value.set("disabled", Value::string("Y"));
        value.set("disabledDateTime", stamp(now_millis()));
    });
    change_password("locked", "Secret2!").unwrap();
    assert_eq!(text(&load_user(&facade, "locked"), "disabled"), "N");
    session::reset_session();
}

/// SEC-WEB-03, SEC-COM-12: a password tried during a lock window counts but does not restart the window, and an
/// internal login (an XMPP service call, queued work) or a valid key tried no password and counts nothing, nor is it
/// noted for the web protection. A key and a job's login are not stopped by the window, count nothing and leave it
/// (Sealed-Secrets §3.6).
#[test]
fn attempts_during_a_lock_window_do_not_restart_it_and_internal_logins_do_not_count() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let locked_at = now_millis() - 2 * 60_000;
    create_user(&facade, "ada", "Secret1!", |_| {});
    internal_login_user("ada").unwrap();
    let key = get_login_key(None).unwrap();
    logout().unwrap();
    update_user(
        &facade,
        "ada",
        &[
            ("disabled", Value::string("Y")),
            ("disabledDateTime", stamp(locked_at)),
            ("successiveFailedLogins", Value::I64(4)),
        ],
    )
    .unwrap();
    crate::web::take_auth_failure();

    assert_eq!(login_user("ada", "wrong").unwrap_err().to_string(), INVALID_LOGIN);
    assert!(crate::web::take_auth_failure());
    let after_password = load_user(&facade, "ada");
    assert_eq!(i64_field(&after_password, "successiveFailedLogins"), 5);
    assert_eq!(field_millis(&after_password, "disabledDateTime"), Some(locked_at));

    // the lock stops the password, not the account (Sealed-Secrets §3.6): its key and its jobs go on, count nothing and
    // do not end the lock
    for _ in 0..3 {
        internal_login_user("ada").unwrap();
        logout().unwrap();
        internal_login_queued_user("ada").unwrap();
        logout().unwrap();
        login_user_key(&key).unwrap();
        assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
        logout().unwrap();
    }
    assert!(
        !crate::web::take_auth_failure(),
        "a valid key is not a failed credential"
    );
    let after = load_user(&facade, "ada");
    assert_eq!(i64_field(&after, "successiveFailedLogins"), 5);
    assert_eq!(text(&after, "disabled"), "Y");
    assert_eq!(field_millis(&after, "disabledDateTime"), Some(locked_at));
    // and the right password is still refused, and counted, until the window ends
    assert_eq!(login_user("ada", "Secret1!").unwrap_err().to_string(), INVALID_LOGIN);
    assert_eq!(i64_field(&load_user(&facade, "ada"), "successiveFailedLogins"), 6);

    // once the window is over, the next wrong password starts a new one
    update_user(
        &facade,
        "ada",
        &[("disabledDateTime", stamp(now_millis() - 6 * 60_000))],
    )
    .unwrap();
    assert_eq!(login_user("ada", "wrong").unwrap_err().to_string(), INVALID_LOGIN);
    let relocked = field_millis(&load_user(&facade, "ada"), "disabledDateTime").unwrap();
    assert!(relocked > now_millis() - 60_000);
    session::reset_session();
}

/// SEC-RTE-07: a request's own credentials name their user before the body is read, with no login: Basic with the
/// account password (only where the caller takes it), and nothing for wrong or missing ones.
#[test]
fn credentials_name_their_user_without_a_login() {
    use base64::Engine as _;
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    let basic = |password: &str| {
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("ada:{password}"))
        )
    };
    let right = basic("Secret1!");
    assert_eq!(
        credential_user(None, None, Some(&right), true, None)
            .unwrap()
            .as_deref(),
        Some("ada")
    );
    assert_eq!(credential_user(None, None, Some(&right), false, None).unwrap(), None);
    assert_eq!(
        credential_user(None, None, Some(&basic("wrong")), true, None).unwrap(),
        None
    );
    assert!(
        crate::web::take_auth_failure(),
        "a wrong password counts, as a login with it would"
    );
    let stranger = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode("nobody:Secret1!")
    );
    assert_eq!(credential_user(None, None, Some(&stranger), true, None).unwrap(), None);
    assert!(
        crate::web::take_auth_failure(),
        "an unknown name does the work of a wrong password and is noted as one"
    );
    assert_eq!(credential_user(None, None, None, true, None).unwrap(), None);
    assert_eq!(
        credential_user(Some("no-such-key"), None, None, true, None).unwrap(),
        None
    );
    assert!(session::current_username().unwrap().is_none(), "nobody is logged in");
}

/// SEC-WEB-02, SEC-ADM-02: the old password of a password change is behind the login gate. A wrong one counts and is
/// noted; during the lock window even the right one is refused, counted and noted; an unknown user is refused; a reset
/// password in date is taken, an ended one is not.
#[test]
fn the_old_password_of_a_change_is_behind_the_login_gate() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    crate::web::take_auth_failure();
    assert_eq!(
        check_old_password("ada", "Secret1!", "").unwrap(),
        Some(Proof::Password)
    );
    assert!(!crate::web::take_auth_failure());
    for _ in 0..4 {
        assert_eq!(check_old_password("ada", "wrong", "").unwrap(), None);
        assert!(crate::web::take_auth_failure());
    }
    let locked = load_user(&facade, "ada");
    assert_eq!(text(&locked, "disabled"), "Y");
    assert_eq!(i64_field(&locked, "successiveFailedLogins"), 4);
    assert_eq!(
        check_old_password("ada", "Secret1!", "").unwrap(),
        None,
        "the lock window refuses the right one"
    );
    assert!(crate::web::take_auth_failure());
    assert_eq!(i64_field(&load_user(&facade, "ada"), "successiveFailedLogins"), 5);

    assert_eq!(check_old_password("nobody", "Secret1!", "").unwrap(), None);
    assert_eq!(check_old_password("", "Secret1!", "").unwrap(), None);
    assert!(crate::web::take_auth_failure());

    let reset_hash = hash_password("Reset-1234").unwrap();
    create_user(&facade, "bob", "Secret1!", |value| {
        value.set("resetPassword", Value::string(&reset_hash));
        value.set("resetPasswordSetDate", stamp(now_millis()));
    });
    assert_eq!(
        check_old_password("bob", "Reset-1234", "").unwrap(),
        Some(Proof::ResetPassword)
    );
    // one mailed before the last is good for its own time
    for (id, plain, hours) in [("EARLIER", "Reset-5678", 47), ("ENDED", "Reset-9012", 49)] {
        let mut earlier = facade.make_value(RESET_PASSWORD).unwrap();
        earlier.set("userResetPasswordId", Value::string(id));
        earlier.set("userId", Value::string("bob"));
        earlier.set("resetPassword", Value::string(hash_password(plain).unwrap()));
        earlier.set("fromDate", stamp(now_millis() - hours * 3_600_000));
        earlier.create(&facade).unwrap();
    }
    assert_eq!(
        check_old_password("bob", "Reset-5678", "").unwrap(),
        Some(Proof::ResetPassword)
    );
    assert_eq!(check_old_password("bob", "Reset-9012", "").unwrap(), None);
    // a sign-in code beside them, however it is typed, for its own time and not for the reset passwords'
    let code = |digits: &str, left: i64| {
        let mut row = facade.make_value(RESET_PASSWORD).unwrap();
        row.set("userResetPasswordId", Value::string(format!("CODE{left}")));
        row.set("userId", Value::string("bob"));
        row.set("resetPassword", Value::string(hash_password(digits).unwrap()));
        row.set("fromDate", stamp(now_millis()));
        row.set("expireDate", stamp(now_millis() + left));
        row.set("issuedByUserId", Value::string("ada"));
        row.create(&facade).unwrap();
    };
    code("1234567890123456", 600_000);
    code("6543210987654321", -1);
    for typed in ["1234567890123456", "1234 5678 9012 3456", " 1234-5678-9012-3456 "] {
        assert_eq!(
            check_old_password("bob", typed, "").unwrap(),
            Some(Proof::SignInCode),
            "{typed}"
        );
    }
    assert_eq!(
        check_old_password("bob", "Reset-1234", "").unwrap(),
        Some(Proof::ResetPassword)
    );
    assert_eq!(check_old_password("bob", "6543 2109 8765 4321", "").unwrap(), None);
    update_user(
        &facade,
        "bob",
        &[("resetPasswordSetDate", stamp(now_millis() - 49 * 3_600_000))],
    )
    .unwrap();
    assert_eq!(check_old_password("bob", "Reset-1234", "").unwrap(), None);
    assert_eq!(i64_field(&load_user(&facade, "bob"), "successiveFailedLogins"), 3);
    session::reset_session();
}

#[test]
fn a_correct_password_logs_in_after_the_disable_window() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let opened = now_millis() - 6 * 60_000;
    create_user(&facade, "ada", "Secret1!", |value| {
        value.set("disabled", Value::string("Y"));
        value.set("disabledDateTime", stamp(opened));
        value.set("successiveFailedLogins", Value::I64(4));
    });
    login_user("ada", "Secret1!").unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    let row = load_user(&facade, "ada");
    assert_eq!(text(&row, "disabled"), "N");
    assert!(row.get("disabledDateTime").is_none_or(Value::is_null));
    assert_eq!(i64_field(&row, "successiveFailedLogins"), 0);
    assert!(text(&row, "currentPassword").starts_with("$argon2id$"));
    logout().unwrap();
    session::reset_session();
}

#[test]
fn require_password_change_and_an_old_password_fail_without_rehash() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "must", "Secret1!", |value| {
        value.set("requirePasswordChange", Value::string("Y"));
    });
    let err = login_user("must", "Secret1!").unwrap_err();
    assert!(err.to_string().contains("password change"), "{err}");
    assert_eq!(i64_field(&load_user(&facade, "must"), "successiveFailedLogins"), 0);
    assert!(!text(&load_user(&facade, "must"), "currentPassword").starts_with("$argon2"));

    let old = now_millis() - 105 * WEEK_MILLIS;
    create_user(&facade, "stale", "Secret1!", |value| {
        value.set("passwordSetDate", stamp(old));
    });
    let err = login_user("stale", "Secret1!").unwrap_err();
    assert!(err.to_string().contains("must be changed"), "{err}");
    assert!(!text(&load_user(&facade, "stale"), "currentPassword").starts_with("$argon2"));
    assert!(session::current_username().unwrap().is_none());
    session::reset_session();
}

#[test]
fn a_login_once_the_account_is_known_leaves_one_history_row_a_minute() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let history = |user: &str| {
        facade
            .find(USER_LOGIN_HISTORY)
            .unwrap()
            .eq("userId", Value::string(user))
            .list()
            .unwrap()
    };
    create_user(&facade, "ada", "Secret1!", |_| {});
    assert_eq!(login_user("ada", "wrong").unwrap_err().to_string(), INVALID_LOGIN);
    let rows = history("ada");
    let row = rows.iter().next().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(text(row, "successfulLogin"), "N");
    // The password tried is never stored: the entity has no field for it.
    assert!(row.get("passwordUsed").is_none());
    // SEC-WEB-85: a success claims a minute of its own, so a wrong password first does not keep it out (nor the
    // new-device notice its row starts); a second success of the same visit within the minute is not kept.
    login_user("ada", "Secret1!").unwrap();
    let rows = history("ada");
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|row| text(row, "successfulLogin") == "Y"));
    logout().unwrap();
    login_user("ada", "Secret1!").unwrap();
    assert_eq!(history("ada").len(), 2);
    logout().unwrap();
    // SEC-WEB-85: the sign-in a second factor finishes is recorded as a success
    let mut group = facade.make_value("moqui.security.UserGroup").unwrap();
    group.set("userGroupId", Value::string("FACTOR"));
    group.set("requireAuthcFactor", Value::string("Y"));
    group.create(&facade).unwrap();
    create_user(&facade, "fay", "Secret1!", |_| {});
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string("FACTOR"));
    member.set("userId", Value::string("fay"));
    member.set("fromDate", stamp(1));
    member.create(&facade).unwrap();
    login_user("fay", "Secret1!").unwrap();
    assert!(session::current_username().unwrap().is_none());
    internal_login_user("fay").unwrap();
    let rows = history("fay");
    assert_eq!(rows.len(), 2, "the password step and the factor's finish");
    assert!(rows.iter().any(|row| text(row, "successfulLogin") == "Y"));
    logout().unwrap();

    create_user(&facade, "bob", "Secret1!", |_| {});
    login_user("bob", "Secret1!").unwrap();
    let rows = history("bob");
    let row = rows.iter().next().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(text(row, "successfulLogin"), "Y");
    logout().unwrap();

    // A right password that fails after the check is a failure.
    create_user(&facade, "cy", "Secret1!", |value| {
        value.set("requirePasswordChange", Value::string("Y"));
    });
    assert!(login_user("cy", "Secret1!").is_err());
    let rows = history("cy");
    let row = rows.iter().next().unwrap();
    assert_eq!(text(row, "successfulLogin"), "N");

    // An unknown or disabled account has no user to keep a row for.
    create_user(&facade, "stuck", "Secret1!", |value| {
        value.set("disabled", Value::string("Y"));
    });
    assert!(login_user("stuck", "Secret1!").is_err());
    assert!(login_user("nobody", "Secret1!").is_err());
    assert!(history("stuck").is_empty());
    assert!(history("nobody").is_empty());
    session::reset_session();
}

/// ASVS 6.3.5: what the owner of an account is told of an attempt is in its history row, whatever failures are in the
/// same minute: the one that locks the account, once for each lock; a right password that waits for its code; and how
/// many failures came before a sign-in, by a password and by the code that finishes one.
#[test]
fn an_attempt_the_owner_is_told_of_says_what_it_was() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let history = |user: &str| {
        let rows = facade
            .find(USER_LOGIN_HISTORY)
            .unwrap()
            .eq("userId", Value::string(user))
            .list()
            .unwrap();
        let mut kinds: Vec<(String, String, i64)> = rows
            .iter()
            .map(|row| {
                (
                    text(row, "successfulLogin"),
                    text(row, "resultEnumId"),
                    i64_field(row, "failedBefore"),
                )
            })
            .collect();
        kinds.sort();
        kinds
    };
    let row = |successful: &str, result: &str, failed: i64| (successful.to_string(), result.to_string(), failed);
    create_user(&facade, "ada", "Secret1!", |_| {});
    for _ in 0..3 {
        assert!(login_user("ada", "wrong").is_err());
    }
    assert_eq!(history("ada"), [row("N", "", 0)]);
    // the fourth locks the account, and the fifth finds it locked
    assert!(login_user("ada", "wrong").is_err());
    assert!(login_user("ada", "wrong").is_err());
    assert_eq!(history("ada"), [row("N", "", 0), row("N", LOCKED, 0)]);
    let mut account = load_user(&facade, "ada");
    account.set("disabledDateTime", stamp(now_millis() - 6 * 60_000));
    account.update(&facade).unwrap();
    login_user("ada", "Secret1!").unwrap();
    assert_eq!(history("ada"), [row("N", "", 0), row("N", LOCKED, 0), row("Y", "", 5)]);
    logout().unwrap();

    // a lock in an account's first minute is one row: the attempt that locks it writes no failure beside it
    create_user(&facade, "eve", "Secret1!", |value| {
        value.set("successiveFailedLogins", Value::I64(policy::max_failures()));
    });
    assert!(login_user("eve", "wrong").is_err());
    assert_eq!(history("eve"), [row("N", LOCKED, 0)]);

    // a second factor: the wrong password first keeps neither the wait for the code nor the finish out
    let mut group = facade.make_value("moqui.security.UserGroup").unwrap();
    group.set("userGroupId", Value::string("FACTOR"));
    group.set("requireAuthcFactor", Value::string("Y"));
    group.create(&facade).unwrap();
    create_user(&facade, "fay", "Secret1!", |_| {});
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string("FACTOR"));
    member.set("userId", Value::string("fay"));
    member.set("fromDate", stamp(1));
    member.create(&facade).unwrap();
    assert!(login_user("fay", "wrong").is_err());
    login_user("fay", "Secret1!").unwrap();
    assert_eq!(history("fay"), [row("N", "", 0), row("N", CODE_ASKED, 0)]);
    internal_login_user("fay").unwrap();
    assert_eq!(
        history("fay"),
        [row("N", "", 0), row("N", CODE_ASKED, 0), row("Y", "", 1)]
    );
    // the control: a sign-in with nothing before it says nothing of failures
    logout().unwrap();
    create_user(&facade, "gil", "Secret1!", |_| {});
    login_user("gil", "Secret1!").unwrap();
    assert_eq!(history("gil"), [row("Y", "", 0)]);
    logout().unwrap();
    session::reset_session();
}

/// An attempt that did not sign in says from where it came by its row, since a refused request takes its visit back, and
/// whether a session of the account made it: its owner is told other things of a guess from outside than of a session
/// that somebody else may be using (`AccountNotice.js`).
#[test]
fn a_failed_attempt_says_its_client_and_whether_the_account_was_signed_in() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let _request = session::VisitRequestGuard::set(session::VisitRequest {
        user_agent: format!("Firefox/140.0 {}", "x".repeat(300)),
        client_ip: "203.0.113.77".to_string(),
        ..session::VisitRequest::default()
    });
    let history = |user: &str| {
        let rows = facade
            .find(USER_LOGIN_HISTORY)
            .unwrap()
            .eq("userId", Value::string(user))
            .list()
            .unwrap();
        let mut kept: Vec<[String; 4]> = rows
            .iter()
            .map(|row| {
                let agent = text(row, "clientUserAgent");
                assert!(agent.chars().count() <= 255, "{agent}");
                [
                    text(row, "successfulLogin") + &text(row, "resultEnumId"),
                    text(row, "clientIpAddress"),
                    agent.chars().take(13).collect(),
                    text(row, "signedInSession"),
                ]
            })
            .collect();
        kept.sort();
        kept
    };
    let row = |what: &str, client: [&str; 2], signed_in: &str| {
        [what, client[0], client[1], signed_in].map(ToString::to_string)
    };
    let (known, none) = (["203.0.113.77", "Firefox/140.0"], ["", ""]);
    let at_most = policy::max_failures();
    let nearly = |value: &mut EntityValue| value.set("successiveFailedLogins", Value::I64(at_most));

    // from outside
    create_user(&facade, "hal", "Secret1!", nearly);
    assert!(login_user("hal", "wrong").is_err());
    assert_eq!(history("hal"), [row("NUlrLocked", known, "")]);

    // by a session of the account, with a wrong old password; the sign-in itself needs neither, as its visit stays
    create_user(&facade, "ida", "Secret1!", |_| {});
    login_user("ida", "Secret1!").unwrap();
    let mut account = load_user(&facade, "ida");
    account.set("successiveFailedLogins", Value::I64(at_most));
    account.update(&facade).unwrap();
    assert!(!matches!(check_old_password("ida", "wrong", ""), Ok(Some(_))));
    assert_eq!(history("ida"), [row("NUlrLocked", known, "Y"), row("Y", none, "")]);

    // the control: a session of another account is outside
    create_user(&facade, "jon", "Secret1!", nearly);
    assert!(!matches!(check_old_password("jon", "wrong", ""), Ok(Some(_))));
    assert_eq!(history("jon"), [row("NUlrLocked", known, "")]);
    logout().unwrap();
    session::reset_session();
}

/// SEC-WEB-85: a failure and a success of one user in the same millisecond are both kept (the success's starts the
/// new-device notice): each row has an id of its own (plans/archive/Data-Model-Review.md, fault B10).
#[test]
fn a_failure_and_a_success_in_one_millisecond_leave_two_history_rows() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "tick", "Secret1!", |_| {});
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX));
    ctx.set_effective_time(Some(now));
    assert_eq!(login_user("tick", "wrong").unwrap_err().to_string(), INVALID_LOGIN);
    login_user("tick", "Secret1!").unwrap();
    ctx.set_effective_time(None);
    let rows = facade
        .find(USER_LOGIN_HISTORY)
        .unwrap()
        .eq("userId", Value::string("tick"))
        .list()
        .unwrap();
    let mut kinds: Vec<String> = rows.iter().map(|row| text(row, "successfulLogin")).collect();
    kinds.sort();
    assert_eq!(kinds, ["N", "Y"]);
    let keys: Vec<String> = rows.iter().map(|row| text(row, "userLoginHistoryId")).collect();
    assert!(!keys[0].is_empty() && keys[0] != keys[1], "{keys:?}");
    logout().unwrap();
    session::reset_session();
}

#[test]
fn a_socket_key_check_is_read_only_and_observes_expiry_revocation_and_user_changes() {
    let (ctx, facade) = open_ctx();
    let _entered = ctx.enter();
    create_user(&facade, "socket", "Secret1!", |_| {});
    internal_login_user("socket").unwrap();
    let user = super::session::current_user_id().unwrap().unwrap();
    let key = get_login_key(None).unwrap();
    let hash = password::hash_login_key(&key).unwrap();
    logout().unwrap();
    for _ in 0..3 {
        assert_eq!(login_key_user_by_hash(&hash).unwrap(), Some(user.clone()));
        assert!(super::session::current_user_id().unwrap().is_none());
    }
    assert!(facade.find(USER_LOGIN_HISTORY).unwrap().list().unwrap().is_empty());
    let mut row = facade
        .find(USER_LOGIN_KEY)
        .unwrap()
        .eq("loginKey", Value::string(&hash))
        .one()
        .unwrap()
        .unwrap();
    row.set("thruDate", stamp(now_millis() - 1000));
    row.update(&facade).unwrap();
    assert!(login_key_user_by_hash(&hash).unwrap().is_none());
    row.set("thruDate", Value::Null);
    row.update(&facade).unwrap();
    assert_eq!(login_key_user_by_hash(&hash).unwrap(), Some(user));
    create_user(&facade, "socket-other", "Secret1!", |_| {});
    let other = text(&load_user(&facade, "socket-other"), "userId");
    row.set("userId", Value::string(&other));
    row.update(&facade).unwrap();
    assert_eq!(login_key_user_by_hash(&hash).unwrap(), Some(other));
    let mut account = load_user(&facade, "socket-other");
    account.set("disabled", Value::string("Y"));
    account.update(&facade).unwrap();
    assert!(login_key_user_by_hash(&hash).unwrap().is_none());
    row.delete(&facade).unwrap();
    assert!(login_key_user_by_hash(&hash).unwrap().is_none());
    session::reset_session();
}

#[test]
fn key_app_password_and_external_logins_leave_history_rows() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let history = |user: &str| -> Vec<String> {
        facade
            .find(USER_LOGIN_HISTORY)
            .unwrap()
            .eq("userId", Value::string(user))
            .list()
            .unwrap()
            .iter()
            .map(|row| text(row, "successfulLogin"))
            .collect()
    };
    let user_id = |username: &str| text(&load_user(&facade, username), "userId");

    // a login key, good and expired
    create_user(&facade, "kim", "Secret1!", |_| {});
    create_user(&facade, "kit", "Secret1!", |_| {});
    internal_login_user("kim").unwrap();
    let key = get_login_key(None).unwrap();
    logout().unwrap();
    internal_login_user("kit").unwrap();
    let expired = get_login_key(Some(0.0)).unwrap();
    logout().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert!(history(&user_id("kim")).is_empty(), "an internal login is not recorded");
    login_user_key(&key).unwrap();
    logout().unwrap();
    assert_eq!(history(&user_id("kim")), ["Y"]);
    assert!(login_user_key(&expired).is_err());
    assert_eq!(history(&user_id("kit")), ["N"]);

    // an app password, good and revoked
    let app_password = |username: &str, revoked: bool| {
        let password = new_app_password().unwrap();
        let mut row = facade.make_value(USER_APP_PASSWORD).unwrap();
        row.set("appPasswordId", Value::string(format!("AP_{username}")));
        row.set("userId", Value::string(user_id(username)));
        row.set("scope", Value::string("dav"));
        row.set(
            "passwordHash",
            Value::string(password::hash_login_key(&app_password_key(&password)).unwrap()),
        );
        if revoked {
            row.set("revokedDate", stamp(now_millis() - 1000));
        }
        row.create(&facade).unwrap();
        password
    };
    create_user(&facade, "dav", "Secret1!", |_| {});
    create_user(&facade, "old", "Secret1!", |_| {});
    let good = app_password("dav", false);
    let revoked = app_password("old", true);
    login_app_password("dav", &good, "dav").unwrap();
    logout().unwrap();
    assert_eq!(history(&user_id("dav")), ["Y"]);
    assert!(login_app_password("old", &revoked, "dav").is_err());
    assert_eq!(history(&user_id("old")), ["N"]);

    // an identity provider login
    create_user(&facade, "sso", "Secret1!", |_| {});
    login_external_user("sso", None).unwrap();
    logout().unwrap();
    assert_eq!(history(&user_id("sso")), ["Y"]);

    // a disabled account the gate stops leaves no row, as for a password login
    create_user(&facade, "off", "Secret1!", |_| {});
    internal_login_user("off").unwrap();
    let off_key = get_login_key(None).unwrap();
    logout().unwrap();
    update_user(&facade, &user_id("off"), &[("disabled", Value::string("Y"))]).unwrap();
    assert!(login_user_key(&off_key).is_err());
    assert!(history(&user_id("off")).is_empty());
    session::reset_session();
}

/// SEC-COM-11, SEC-COM-22: an XMPP SCRAM or FAST sign-in by an app password the session verified checks the account's
/// ipAllowed against the session's address, and is recorded in the login history with the app password's last use;
/// another user's or a revoked app password is refused.
/// SEC-COM-21: an app password made for one protocol is taken by that protocol's login only, the check before a body
/// too; one with no scope is taken by none; an XMPP sign-in the protocol verified itself takes one made for XMPP. A `carddav` one is taken only where `carddav` is asked, where a `dav` one is taken too (the DAV server
/// asks it for the address books).
#[test]
fn an_app_password_is_taken_only_by_the_protocol_it_was_made_for() {
    use base64::Engine as _;
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "pat", "Secret1!", |_| {});
    let made = |id: &str, scope: &str| {
        let password = new_app_password().unwrap();
        let mut row = facade.make_value(USER_APP_PASSWORD).unwrap();
        row.set("appPasswordId", Value::string(id));
        row.set("userId", Value::string("pat"));
        row.set(
            "passwordHash",
            Value::string(password::hash_login_key(&app_password_key(&password)).unwrap()),
        );
        if !scope.is_empty() {
            row.set("scope", Value::string(scope));
        }
        row.create(&facade).unwrap();
        password
    };
    let dav = made("AP_DAV", "dav");
    let none = made("AP_NONE", "");
    let carddav = made("AP_CARDDAV", "carddav");
    for scope in super::APP_PASSWORD_SCOPES {
        assert_eq!(
            login_app_password("pat", &dav, scope).is_ok(),
            scope == "dav" || scope == "carddav",
            "{scope}"
        );
        logout().unwrap();
        assert_eq!(
            login_app_password("pat", &carddav, scope).is_ok(),
            scope == "carddav",
            "a carddav password by {scope}"
        );
        logout().unwrap();
        assert!(
            login_app_password("pat", &none, scope).is_err(),
            "one with no scope, by {scope}"
        );
    }
    let basic = |password: &str| {
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("pat:{password}"))
        )
    };
    let pat = Some("pat".to_string());
    assert_eq!(
        credential_user(None, None, Some(&basic(&dav)), false, Some("dav")).unwrap(),
        pat
    );
    assert_eq!(
        credential_user(None, None, Some(&basic(&dav)), false, Some("ssh")).unwrap(),
        None
    );
    assert_eq!(
        credential_user(None, None, Some(&basic(&dav)), false, None).unwrap(),
        pat,
        "any, for a check before the login"
    );
    assert_eq!(
        credential_user(None, None, Some(&basic(&none)), false, None).unwrap(),
        None,
        "one with no scope, by the check before the login"
    );
    assert_eq!(
        credential_user(None, None, Some(&basic(&carddav)), false, Some("dav")).unwrap(),
        None,
        "a carddav password opens no other DAV path"
    );
    assert_eq!(
        credential_user(None, None, Some(&basic(&carddav)), false, Some("carddav")).unwrap(),
        pat
    );
    assert!(
        login_verified_app_password("pat", Some("AP_DAV")).is_err(),
        "not made for XMPP"
    );
    logout().unwrap();
    assert!(
        login_verified_app_password("pat", Some("AP_NONE")).is_err(),
        "made for nothing"
    );
    made("AP_XMPP", "xmpp");
    login_verified_app_password("pat", Some("AP_XMPP")).unwrap();
    logout().unwrap();
}

/// The phone's contacts sync (plans/archive/Comms-Messaging2.md §4): an app password made for a device key (`deviceLoginKey`)
/// is refused once that key's row is gone, past its `thruDate` or another user's, by the login and the check before a
/// body alike, however the key ended; a live key's is taken.
#[test]
fn an_app_password_made_for_a_device_lives_only_as_long_as_its_key() {
    use base64::Engine as _;
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "dee", "Secret1!", |_| {});
    let device_key = issue_device_key("dee", "Pixel").unwrap();
    let hashed = password::hash_login_key(&device_key).unwrap();
    let password = new_app_password().unwrap();
    let mut row = facade.make_value(USER_APP_PASSWORD).unwrap();
    row.set("appPasswordId", Value::string("AP_PHONE"));
    row.set("userId", Value::string("dee"));
    row.set(
        "passwordHash",
        Value::string(password::hash_login_key(&app_password_key(&password)).unwrap()),
    );
    row.set("scope", Value::string("carddav"));
    row.set("deviceLoginKey", Value::string(&hashed));
    row.create(&facade).unwrap();
    let basic = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("dee:{password}"))
    );
    let taken = || {
        let login = login_app_password("dee", &password, "carddav").is_ok();
        logout().unwrap();
        let check = credential_user(None, None, Some(&basic), false, Some("carddav"))
            .unwrap()
            .is_some();
        assert_eq!(login, check, "the login and the check before a body agree");
        login
    };
    let set_key = |fields: &[(&str, Value)]| {
        facade
            .find(USER_LOGIN_KEY)
            .unwrap()
            .eq("loginKey", Value::string(&hashed))
            .update_all(fields.iter().map(|(name, value)| ((*name).to_string(), value.clone())))
            .unwrap();
    };
    assert!(taken(), "its key is live");
    // ended (a revoke, revoke#AllAccess, an end of the credential) or expired: past its thruDate
    set_key(&[("thruDate", stamp_value(now_millis() - 1000))]);
    assert!(!taken(), "its key has ended");
    set_key(&[("thruDate", stamp_value(now_millis() + 60_000))]);
    assert!(taken(), "a thruDate still to come");
    set_key(&[("userId", Value::string("someone.else"))]);
    assert!(!taken(), "another user's key");
    set_key(&[("userId", Value::string("dee"))]);
    // deleted, as an expired key is at the next make_key
    facade
        .find(USER_LOGIN_KEY)
        .unwrap()
        .eq("loginKey", Value::string(&hashed))
        .delete_all()
        .unwrap();
    assert!(!taken(), "its key is gone");
}

#[test]
fn a_verified_app_password_sign_in_checks_ip_allowed_and_is_recorded() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "xmpp", "Secret1!", |value| {
        value.set("ipAllowed", Value::string("10.1.*.*"));
    });
    create_user(&facade, "other", "Secret1!", |_| {});
    let mut row = facade.make_value(USER_APP_PASSWORD).unwrap();
    row.set("appPasswordId", Value::string("AP_XMPP"));
    row.set("userId", Value::string("xmpp"));
    row.set("scope", Value::string("xmpp"));
    row.set("passwordHash", Value::string("unused"));
    row.create(&facade).unwrap();
    let last_used = || {
        facade
            .find(USER_APP_PASSWORD)
            .unwrap()
            .eq("appPasswordId", Value::string("AP_XMPP"))
            .one()
            .unwrap()
            .and_then(|row| field_millis(&row, "lastUsedDate"))
    };

    with_client_ip("10.1.2.3", || login_verified_app_password("xmpp", Some("AP_XMPP"))).unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("xmpp"));
    logout().unwrap();
    assert!(last_used().is_some());
    let history = facade
        .find(USER_LOGIN_HISTORY)
        .unwrap()
        .eq("userId", Value::string("xmpp"))
        .list()
        .unwrap();
    assert!(history.iter().any(|row| text(row, "successfulLogin") == "Y"));

    let refused = with_client_ip("192.0.2.10", || login_verified_app_password("xmpp", Some("AP_XMPP")));
    assert_eq!(refused.unwrap_err().to_string(), INVALID_LOGIN);
    assert!(session::current_username().unwrap().is_none());

    assert_eq!(
        with_client_ip("10.1.2.3", || login_verified_app_password("other", Some("AP_XMPP")))
            .unwrap_err()
            .to_string(),
        INVALID_LOGIN
    );
    update_user(&facade, "xmpp", &[("ipAllowed", Value::Null)]).unwrap();
    let mut revoked = facade.make_value(USER_APP_PASSWORD).unwrap();
    revoked.set("appPasswordId", Value::string("AP_XMPP"));
    revoked.set("revokedDate", stamp(now_millis() - 1000));
    revoked.update(&facade).unwrap();
    assert!(login_verified_app_password("xmpp", Some("AP_XMPP")).is_err());
    session::reset_session();
}

#[test]
fn a_password_below_the_current_policy_still_logs_in() {
    // The policy applies when a password is set. Java does not check it at login, so a user
    // whose password predates the policy is not locked out.
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "secret", |_| {});
    login_user("ada", "secret").unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    assert!(text(&load_user(&facade, "ada"), "currentPassword").starts_with("$argon2"));
    session::reset_session();
}

#[test]
fn internal_login_skips_the_password_and_anonymous_does_not_set_a_username() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    internal_login_user("ada").unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    assert!(!text(&load_user(&facade, "ada"), "currentPassword").starts_with("$argon2"));
    login_anonymous().unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    logout().unwrap();
    login_anonymous().unwrap();
    assert!(session::current_username().unwrap().is_none());
    assert!(session::is_anonymous().unwrap());
    assert_eq!(
        internal_login_user("").unwrap_err().to_string(),
        "No username specified"
    );
    session::reset_session();
}

/// A password login is a recent sign-in, an internal login is not, and the code that finishes a second factor is; the
/// sign-in is the user's own (another user's session does not take it), and a logout drops it.
#[test]
fn a_password_login_and_a_finished_second_factor_are_recent_sign_ins_an_internal_login_is_not() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    create_user(&facade, "bob", "Secret1!", |_| {});
    internal_login_user("ada").unwrap();
    assert!(!recent_auth(300_000));
    assert_eq!(last_auth_millis(), None);
    login_user("ada", "Secret1!").unwrap();
    assert!(recent_auth(300_000));
    let at = last_auth_millis().unwrap();
    assert!((now_millis() - at).abs() < 5_000);
    assert!(!recent_auth(-1));
    // a local login (a service run with credentials) leaves the session user's sign-in as it was
    drop(login_user_local("bob", "Secret1!").unwrap());
    assert!(recent_auth(300_000));
    // another user's internal login in the same session does not take ada's sign-in, and drops it: ada coming back
    // without signing in has none
    internal_login_user("bob").unwrap();
    assert!(!recent_auth(300_000));
    internal_login_user("ada").unwrap();
    assert!(!recent_auth(300_000));
    logout().unwrap();
    internal_login_user("ada").unwrap();
    assert!(!recent_auth(300_000));
    // the internal login that finishes a second factor (the password was checked, then the code)
    logout().unwrap();
    awaits_code(&facade, "bob");
    internal_login_user("bob").unwrap();
    assert!(recent_auth(300_000));
    session::reset_session();
}

/// A strong sign-in (plans/archive/Vault-Instances.md §9, Nov 19): the code that finishes a second factor and an SSO login
/// are; a password alone, an internal login and a session's login key are not; a paired device's key is, with a recent
/// sign-in on the device. Each is the user's own, recent within the age asked, and a logout drops it.
#[test]
fn a_strong_sign_in_is_a_second_factor_sso_or_a_devices_key_and_recent() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    create_user(&facade, "bob", "Secret1!", |_| {});
    internal_login_user("ada").unwrap();
    assert!(!strong_recent_auth(300_000));
    login_user("ada", "Secret1!").unwrap();
    assert!(recent_auth(300_000));
    assert!(!strong_recent_auth(300_000));
    // the internal login that finishes a second factor (the password was checked, then the code)
    logout().unwrap();
    // without the caller saying it verified the code, the session's flags alone are no strong sign-in
    awaits_code(&facade, "bob");
    internal_login_user("bob").unwrap();
    assert!(recent_auth(300_000));
    assert!(!strong_recent_auth(300_000));
    logout().unwrap();
    // the caller's word with no password checked first signs nobody in
    assert_eq!(
        internal_login_user_verified("bob", true).unwrap_err().to_string(),
        INVALID_LOGIN
    );
    assert_eq!(session::current_username().unwrap(), None);
    awaits_code(&facade, "bob");
    internal_login_user_verified("bob", true).unwrap();
    assert!(strong_recent_auth(300_000));
    assert!(!strong_recent_auth(-1));
    // another user's login drops it, and so does a logout
    internal_login_user("ada").unwrap();
    assert!(!strong_recent_auth(300_000));
    internal_login_user("bob").unwrap();
    assert!(!strong_recent_auth(300_000));
    // an SSO login at the provider's sign-in time: strong, and as old as that time
    logout().unwrap();
    login_external_user("ada", Some(now_millis() - 600_000)).unwrap();
    assert!(!strong_recent_auth(300_000));
    assert!(strong_recent_auth(900_000));
    logout().unwrap();
    assert!(!strong_recent_auth(900_000));
    session::reset_session();

    // a device's key made after a password alone is not, whatever its re-authentications by password; a session's
    // login key with a recent sign-in is not
    login_user("ada", "Secret1!").unwrap();
    let weak = get_device_key("Ada's laptop").unwrap();
    let session_key = get_login_key(None).unwrap();
    session::reset_session();
    login_user_key(&weak).unwrap();
    note_recent_auth("ada");
    assert!(recent_auth(300_000));
    assert!(!strong_recent_auth(300_000));
    session::reset_session();
    login_user_key(&weak).unwrap();
    assert!(recent_auth(300_000));
    assert!(!strong_recent_auth(300_000));
    session::reset_session();
    login_user_key(&session_key).unwrap();
    note_recent_auth("ada");
    assert!(!strong_recent_auth(300_000));
    session::reset_session();
    // a strong re-authentication in a request the weak key signs in makes it a strong one, for its next requests
    login_user_key(&weak).unwrap();
    note_recent_auth("ada");
    note_strong_auth("ada");
    session::reset_session();
    login_user_key(&weak).unwrap();
    assert!(strong_recent_auth(300_000));
    session::reset_session();

    // a device's key made right after a strong sign-in is a strong one: strong while that sign-in is recent, and then
    // with a recent re-authentication on the device, by password too
    login_external_user("ada", Some(now_millis())).unwrap();
    let strong = get_device_key("Ada's phone").unwrap();
    session::reset_session();
    login_user_key(&strong).unwrap();
    assert!(strong_recent_auth(300_000));
    let hashed = password::hash_login_key(&strong).unwrap();
    facade
        .find(USER_LOGIN_KEY)
        .unwrap()
        .eq("loginKey", Value::string(hashed))
        .update_all([("strongAuthDate".to_string(), stamp_value(now_millis() - 3_600_000))])
        .unwrap();
    session::reset_session();
    login_user_key(&strong).unwrap();
    assert!(!strong_recent_auth(300_000));
    note_recent_auth("ada");
    assert!(strong_recent_auth(300_000));
    session::reset_session();
}

/// A re-authentication checks the signed-in user's password without changing the login: a wrong one fails and counts,
/// a right one is a recent sign-in.
#[test]
fn a_reauthentication_checks_the_password_and_counts_a_wrong_one() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    internal_login_user("ada").unwrap();
    assert_eq!(
        check_reauth_password("ada", "wrong").unwrap_err().to_string(),
        INVALID_LOGIN
    );
    assert_eq!(i64_field(&load_user(&facade, "ada"), "successiveFailedLogins"), 1);
    assert!(!reauth_password_checked("ada"));
    check_reauth_password("ada", "Secret1!").unwrap();
    assert!(reauth_password_checked("ada"));
    assert_eq!(i64_field(&load_user(&facade, "ada"), "successiveFailedLogins"), 0);
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    note_recent_auth("ada");
    assert!(recent_auth(300_000));
    assert!(!reauth_password_checked("ada"));
    session::reset_session();
}

/// SEC-CLI-107: the apps sign every request in by the device's key, each a session of its own, so a re-authentication
/// made in one request is kept on the key and the key's next requests have it: the checked password while it waits for
/// the code, then the recent sign-in. Another key of the user, and a session's key, carry none, and a stamp is as old
/// as it was.
#[test]
fn a_device_keys_reauthentication_counts_in_its_next_requests_and_no_others() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    internal_login_user("ada").unwrap();
    let device = get_device_key("Ada's laptop").unwrap();
    let other = get_device_key("Ada's phone").unwrap();
    let session_key = get_login_key(None).unwrap();
    session::reset_session();

    // a request of the device: its password checked; the next request has it, waiting for the code
    login_user_key(&device).unwrap();
    assert!(!recent_auth(300_000));
    check_reauth_password("ada", "Secret1!").unwrap();
    session::reset_session();
    login_user_key(&device).unwrap();
    assert!(reauth_password_checked("ada"));
    assert!(!recent_auth(300_000));
    // the code finishes it: the next request is a recent sign-in, and the checked password is spent
    note_recent_auth("ada");
    session::reset_session();
    login_user_key(&device).unwrap();
    assert!(recent_auth(300_000));
    assert!(!reauth_password_checked("ada"));
    session::reset_session();

    // another key of the user, and a session's key (whose re-authentication is kept nowhere), have none
    login_user_key(&other).unwrap();
    assert!(!recent_auth(300_000));
    session::reset_session();
    login_user_key(&session_key).unwrap();
    note_recent_auth("ada");
    session::reset_session();
    login_user_key(&session_key).unwrap();
    assert!(!recent_auth(300_000));
    session::reset_session();

    // a stamp an hour old is an hour old
    let hashed = password::hash_login_key(&device).unwrap();
    facade
        .find("moqui.security.UserLoginKeyUse")
        .unwrap()
        .eq("loginKey", Value::string(hashed))
        .update_all([("lastAuthDate".to_string(), stamp_value(now_millis() - 3_600_000))])
        .unwrap();
    login_user_key(&device).unwrap();
    assert!(!recent_auth(300_000));
    assert!(recent_auth(2 * 3_600_000));
    session::reset_session();
}

#[test]
fn change_password_stores_argon2_and_rejects_history() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    // Two distinct history entries can share a date. Evict just the oldest by id.
    for millis in [1, 1, 2, 3, 4] {
        let mut row = facade.make_value(PASSWORD_HISTORY).unwrap();
        row.set("userId", Value::string("ada"));
        row.set("fromDate", stamp(millis));
        row.set("password", Value::string("not-a-real-hash"));
        row.set("passwordSalt", Value::string("s4lt"));
        row.set("passwordHashType", Value::string("SHA-256"));
        row.create(&facade).unwrap();
    }
    change_password("ada", "Secret2!").unwrap();
    let account = load_user(&facade, "ada");
    let stored = text(&account, "currentPassword");
    assert!(stored.starts_with("$argon2id$"), "{stored}");
    assert_eq!(text(&account, "passwordHashType"), "argon2");
    let history = facade
        .find(PASSWORD_HISTORY)
        .unwrap()
        .eq("userId", Value::string("ada"))
        .order_by("fromDate", false)
        .list()
        .unwrap();
    assert_eq!(history.len(), 5);
    assert_eq!(
        history
            .iter()
            .filter(|row| field_millis(row, "fromDate") == Some(1))
            .count(),
        1
    );
    assert!(history.iter().all(|row| !text(row, "userPasswordHistoryId").is_empty()));
    let current = change_password("ada", "Secret2!").unwrap_err();
    assert!(current.to_string().contains("current"), "{current}");
    let reused = change_password("ada", "Secret1!").unwrap_err();
    assert!(reused.to_string().contains("last"), "{reused}");
    session::reset_session();
}

/// A service that sets a password and signs its user in does both in one transaction: the sign-in finds the password
/// that transaction holds.
#[test]
fn a_sign_in_in_the_transaction_that_set_the_password_stands() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    let tx = facade.transactions_for(USER_ACCOUNT).unwrap();
    tx.run(crate::transaction::TransactionAttribute::ForceCache, None, || {
        change_password("ada", "Secret2!").unwrap();
        login_user("ada", "Secret2!").unwrap();
        Ok(())
    })
    .unwrap();
    assert_eq!(session::current_user_id().unwrap().as_deref(), Some("ada"));
    logout().unwrap();
    login_user("ada", "Secret2!").unwrap();
    logout().unwrap();
    session::reset_session();
}

#[test]
fn a_user_with_a_factor_or_a_requiring_group_is_pre_authenticated_not_logged_in() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    let mut factor = facade.make_value("moqui.security.UserAuthcFactor").unwrap();
    factor.set("factorId", Value::string("ADA_TOTP"));
    factor.set("userId", Value::string("ada"));
    factor.set("factorTypeEnumId", Value::string("UafTotp"));
    factor.set("factorOption", Value::string(super::super::factor::totp_secret()));
    factor.set("fromDate", stamp(1));
    factor.create(&facade).unwrap();
    login_user("ada", "Secret1!").unwrap();
    assert!(session::current_username().unwrap().is_none());
    assert_eq!(session::session_attribute(PRE_AUTHC_USERNAME).as_deref(), Some("ada"));
    assert!(session::session_attribute_flag(AUTHC_FACTOR_REQUIRED));
    // The password was right, so a legacy hash is replaced as on a full login.
    assert!(text(&load_user(&facade, "ada"), "currentPassword").starts_with("$argon2id$"));
    // A wrong password does not pre-authenticate, and clears the earlier attempt.
    assert_eq!(login_user("ada", "wrong").unwrap_err().to_string(), INVALID_LOGIN);
    assert_eq!(session::session_attribute(PRE_AUTHC_USERNAME), None);
    // The factor is the second step: the internal login after a verified code sets the user.
    internal_login_user("ada").unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    logout().unwrap();

    create_user(&facade, "bob", "Secret1!", |_| {});
    let mut group = facade.make_value("moqui.security.UserGroup").unwrap();
    group.set("userGroupId", Value::string("STRICT"));
    group.set("requireAuthcFactor", Value::string("Y"));
    group.create(&facade).unwrap();
    assert!(!super::super::factor::second_factor_required("bob").unwrap());
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string("STRICT"));
    member.set("userId", Value::string("bob"));
    member.set("fromDate", stamp(1));
    member.create(&facade).unwrap();
    assert!(super::super::factor::second_factor_required("bob").unwrap());
    login_user("bob", "Secret1!").unwrap();
    assert!(session::current_username().unwrap().is_none());
    assert_eq!(session::session_attribute(PRE_AUTHC_USERNAME).as_deref(), Some("bob"));
    session::reset_session();
}

/// A password whose code is still to come signs nobody in: another user's session is left by them, the account's own goes
/// on as it was. The code makes either a person's.
#[test]
fn a_password_that_waits_for_its_code_leaves_nobody_elses_session() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    create_user(&facade, "bob", "Secret1!", |_| {});
    let mut factor = facade.make_value("moqui.security.UserAuthcFactor").unwrap();
    factor.set("factorId", Value::string("ADA_TOTP"));
    factor.set("userId", Value::string("ada"));
    factor.set("factorTypeEnumId", Value::string("UafTotp"));
    factor.set("factorOption", Value::string(super::super::factor::totp_secret()));
    factor.set("fromDate", stamp(1));
    factor.create(&facade).unwrap();
    let user = || session::current_username().unwrap();
    // bob, whose program signed in with a header
    login_request_user("bob", "Secret1!").unwrap();
    note_header_login();
    assert!(header_login_session());
    login_user("ada", "Secret1!").unwrap();
    assert_eq!(user(), None);
    assert_eq!(last_auth_millis(), None);
    internal_login_user_verified("ada", true).unwrap();
    assert_eq!(user().as_deref(), Some("ada"));
    assert!(!header_login_session());

    // ada again, in a session of a header's: it stays that until the code
    note_header_login();
    login_user("ada", "Secret1!").unwrap();
    assert_eq!(user().as_deref(), Some("ada"));
    assert!(header_login_session());
    internal_login_user_verified("ada", true).unwrap();
    assert!(!header_login_session());

    // work with the credentials of its own runs as nobody, and what was before comes back
    internal_login_user("bob").unwrap();
    {
        let _local = login_user_local("ada", "Secret1!").unwrap();
        assert_eq!(user(), None);
    }
    assert_eq!(user().as_deref(), Some("bob"));
    session::reset_session();
}

#[test]
fn ip_allowed_on_the_account_or_a_group_refuses_another_client_ip() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let _web = crate::web::install(std::collections::BTreeMap::new());
    let from = |address: &str| {
        let mut request = crate::web::WebRequest::new("POST", "/Login/login");
        request.peer_ip = address.to_string();
        crate::web::set_request_info(&request);
    };
    create_user(&facade, "ada", "Secret1!", |value| {
        value.set("ipAllowed", Value::string("10.1.*.*"));
    });
    from("10.1.2.3");
    login_user("ada", "Secret1!").unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    logout().unwrap();
    // A password change asks the address as a sign-in does.
    assert!(check_old_password("ada", "Secret1!", "").unwrap().is_some());
    from("192.168.0.4");
    assert!(check_old_password("ada", "Secret1!", "").unwrap().is_none());
    // SEC-WEB-90: refused before the password is compared, with the invalid login error, so the right password and a
    // wrong one get the same answer there and neither names the address
    let refused = login_user("ada", "Secret1!").unwrap_err().to_string();
    assert_eq!(refused, INVALID_LOGIN);
    assert_eq!(login_user("ada", "Wrong1!!").unwrap_err().to_string(), INVALID_LOGIN);
    assert!(session::current_username().unwrap().is_none());
    // No password was compared: the count is not raised.
    assert_eq!(i64_field(&load_user(&facade, "ada"), "successiveFailedLogins"), 0);
    // The internal login after a second-factor code is checked as well.
    assert!(internal_login_user("ada").is_err());

    // A group the user is in adds its list; any one matching allows.
    create_user(&facade, "bob", "Secret1!", |_| {});
    let mut group = facade.make_value("moqui.security.UserGroup").unwrap();
    group.set("userGroupId", Value::string("OFFICE"));
    group.set("ipAllowed", Value::string("192.168.0.1-5"));
    group.create(&facade).unwrap();
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string("OFFICE"));
    member.set("userId", Value::string("bob"));
    member.set("fromDate", stamp(1));
    member.create(&facade).unwrap();
    login_user("bob", "Secret1!").unwrap();
    logout().unwrap();
    from("192.168.0.9");
    assert!(login_user("bob", "Secret1!").is_err());
    // The account's own list matches although the group's does not.
    let mut bob = load_user(&facade, "bob");
    bob.set("ipAllowed", Value::string("192.168.0.9"));
    bob.update(&facade).unwrap();
    login_user("bob", "Secret1!").unwrap();
    logout().unwrap();
    session::reset_session();
}

/// ASVS 8.2.4: a socket or stream that stands on a web session or a login key is asked about again with the address it
/// came from, so a list set since then ends it at its next check, and one it allows does not.
#[test]
fn an_open_socket_is_held_to_the_addresses_its_account_is_allowed() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    internal_login_user("ada").unwrap();
    let hash = password::hash_login_key(&get_login_key(None).unwrap()).unwrap();
    logout_local().unwrap();
    let stand = |address: &str| {
        with_client_ip(address, || {
            (
                session_user_stands("ada").unwrap(),
                login_key_user_by_hash(&hash).unwrap().is_some(),
            )
        })
    };
    assert_eq!(stand("203.0.113.9"), (true, true), "held to no list");
    let mut ada = load_user(&facade, "ada");
    ada.set("ipAllowed", Value::string("10.1.*.*"));
    ada.update(&facade).unwrap();
    assert_eq!(stand("203.0.113.9"), (false, false));
    assert_eq!(stand("10.1.2.3"), (true, true));
    assert!(!session_user_stands("nobody").unwrap());
}

/// Sealed-Secrets §3.6 "fails closed": a credential's sign-in that gives no client address (a password, a login key, an
/// SSH key) is refused for an account held to `ipAllowed`, where it was taken unchecked before; a job's or a run-as login,
/// which has no client, is not; an account with no `ipAllowed` signs in with no address as before.
#[test]
fn a_credential_sign_in_with_no_address_is_refused_for_an_account_held_to_ip_allowed() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "held", "Secret1!", |value| {
        value.set("ipAllowed", Value::string("10.1.*.*"));
    });
    create_user(&facade, "free", "Secret1!", |_| {});
    assert_eq!(login_user("held", "Secret1!").unwrap_err().to_string(), INVALID_LOGIN);
    assert!(session::current_username().unwrap().is_none());
    assert!(login_ssh_key_user("held", "").is_err());
    assert!(session::current_username().unwrap().is_none());
    // a job's login as the user has no client: not checked
    internal_login_user("held").unwrap();
    let key = get_login_key(None).unwrap();
    logout_local().unwrap();
    assert!(
        login_user_key(&key).is_err(),
        "a key with no address is refused for the held account"
    );
    assert!(session::current_username().unwrap().is_none());
    with_client_ip("10.1.2.3", || login_user_key(&key)).unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("held"));
    logout_local().unwrap();
    login_user("free", "Secret1!").unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("free"));
    logout().unwrap();
    session::reset_session();
}

#[test]
fn an_api_key_logs_in_until_it_is_revoked_or_expires() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    assert!(get_login_key(None).is_err(), "a key needs a logged-in user");
    create_user(&facade, "ada", "Secret1!", |_| {});
    internal_login_user("ada").unwrap();
    let key = get_login_key(None).unwrap();
    assert_eq!(key.len(), 40);
    // A key that ends now is kept, and is expired a moment later.
    let short = get_login_key(Some(0.0)).unwrap();
    logout().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));

    let stored = facade
        .find(USER_LOGIN_KEY)
        .unwrap()
        .eq("userId", Value::string("ada"))
        .list()
        .unwrap();
    assert_eq!(stored.len(), 2);
    let hashed = password::hash_login_key(&key).unwrap();
    let row = stored
        .iter()
        .find(|row| text(row, "loginKey") == hashed)
        .expect("only the hash is stored");
    let thru = field_millis(row, "thruDate").unwrap() - field_millis(row, "fromDate").unwrap();
    assert_eq!(thru, 144 * 60 * 60 * 1000, "the conf default is six days");

    apply_header_keys(Some(&key), None, None).unwrap();
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    logout().unwrap();
    assert_eq!(login_user_key(&short).unwrap_err().to_string(), INVALID_LOGIN);

    // Revoke: the admin deletes the key's row.
    row.delete(&facade).unwrap();
    assert_eq!(
        apply_header_keys(Some(&key), None, None).unwrap_err().to_string(),
        INVALID_LOGIN
    );
    assert!(session::current_username().unwrap().is_none());
    session::reset_session();
}

#[test]
fn a_device_key_lasts_ninety_days_notes_its_use_and_signs_out_alone() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    internal_login_user("ada").unwrap();
    let device = get_device_key("  Ada's laptop  ").unwrap();
    let other = get_device_key("Ada's phone").unwrap();
    let session = get_login_key(None).unwrap();
    // the key with its use (UserLoginKeyUse, D4)
    let row_of = |key: &str| {
        let hashed = password::hash_login_key(key).unwrap();
        facade
            .find("moqui.security.UserLoginKeyAndUse")
            .unwrap()
            .eq("loginKey", Value::string(hashed))
            .one()
            .unwrap()
            .expect("the key's row")
    };
    let key_stamp = |key: &str| {
        let hashed = password::hash_login_key(key).unwrap();
        facade
            .find(USER_LOGIN_KEY)
            .unwrap()
            .eq("loginKey", Value::string(hashed))
            .use_cache(false)
            .one()
            .unwrap()
            .and_then(|row| row.get("lastUpdatedStamp").map(moqui_lib::object::to_plain_string))
    };
    let row = row_of(&device);
    assert_eq!(text(&row, "deviceName"), "Ada's laptop");
    let thru = field_millis(&row, "thruDate").unwrap() - field_millis(&row, "fromDate").unwrap();
    assert_eq!(thru, 2160 * 60 * 60 * 1000, "the conf default is 90 days");
    assert!(field_millis(&row, "lastUsedDate").is_none());
    assert_eq!(text(&row_of(&session), "deviceName"), "");
    logout().unwrap();

    // a sign-in by the device's key notes its use, on its use's row: the key's own row (a credential) is not written
    let stamp = key_stamp(&device);
    login_user_key(&device).unwrap();
    let used = field_millis(&row_of(&device), "lastUsedDate").expect("the use is noted");
    assert_eq!(key_stamp(&device), stamp, "a use leaves the key's row alone");
    logout().unwrap();
    login_user_key(&device).unwrap();
    assert_eq!(
        field_millis(&row_of(&device), "lastUsedDate"),
        Some(used),
        "at most once a minute"
    );
    logout().unwrap();
    login_user_key(&session).unwrap();
    assert!(field_millis(&row_of(&session), "lastUsedDate").is_none());

    // signing the device out ends its key only
    assert!(revoke_login_key(&device).unwrap());
    assert!(!revoke_login_key("not a key").unwrap());
    logout().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert_eq!(login_user_key(&device).unwrap_err().to_string(), INVALID_LOGIN);
    login_user_key(&other).unwrap();
    logout().unwrap();
    session::reset_session();
}

#[test]
fn a_service_call_with_credentials_puts_the_callers_user_back() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |value| {
        value.set("locale", Value::string("en"));
    });
    create_user(&facade, "bob", "Secret2!", |value| {
        value.set("locale", Value::string("fr"));
    });
    let path = std::env::temp_dir().join(format!("moqui-login-local-{}.xml", std::process::id()));
    std::fs::write(
        &path,
        r#"<services>
                <service verb="who" noun="Am" authenticate="true" transaction="ignore">
                    <out-parameters><parameter name="who"/></out-parameters>
                    <actions><set field="who" from="ec.user.username"/></actions>
                </service>
            </services>"#,
    )
    .unwrap();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    login_user("ada", "Secret1!").unwrap();
    let token = session::csrf_token().unwrap();
    let mut parameters = std::collections::BTreeMap::new();
    parameters.insert("authUsername".to_string(), Value::string("bob"));
    parameters.insert("authPassword".to_string(), Value::string("Secret2!"));
    let out = crate::service::sync("who#Am", &parameters).unwrap();
    assert_eq!(out.get("who").and_then(Value::as_str), Some("bob"));
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    assert_eq!(session::current_user_id().unwrap().as_deref(), Some("ada"));
    assert_eq!(session::locale().unwrap().as_deref(), Some("en"));
    assert_eq!(session::csrf_token().unwrap(), token);

    parameters.insert("authPassword".to_string(), Value::string("wrong"));
    assert!(crate::service::sync("who#Am", &parameters).unwrap().is_empty());
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
}

/// v5.0.0-16.3.1, v5.0.0-16.4.1: each sign-in attempt is one log line with its result, method, second factor, name, account
/// and address, an unknown name's too, quoted so it forges no line; no credential is in it. A key a program sends with each
/// request is one line a minute, its refusals each one.
#[test]
fn every_sign_in_attempt_is_logged_with_its_method_and_no_credential() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "lola", "Secret1!", |_| {});
    let lola = text(&load_user(&facade, "lola"), "userId");
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let forged = "eve\nSign-in signed in: name \"lola\"";
    let key = tracing::subscriber::with_default(crate::testing::LogSubscriber(lines.clone()), || {
        with_client_ip("192.0.2.77", || {
            assert!(login_user("lola", "Wrong-Secret9").is_err());
            assert!(login_user(forged, "Wrong-Secret9").is_err());
            login_user("lola", "Secret1!").unwrap();
            let key = get_login_key(None).unwrap();
            logout().unwrap();
            for _ in 0..3 {
                login_user_key(&key).unwrap();
                logout().unwrap();
            }
            for _ in 0..2 {
                assert!(login_user_key("no-such-key").is_err());
            }
            key
        })
    });
    let all = lines.lock().unwrap().clone();
    let attempts: Vec<&str> = all
        .iter()
        .filter(|line| line.contains("message=Sign-in "))
        .map(String::as_str)
        .collect();
    let count = |parts: &[&str]| {
        attempts
            .iter()
            .filter(|line| line.contains("from 192.0.2.77") && parts.iter().all(|part| line.contains(part)))
            .count()
    };
    let named = format!("name \"lola\", user {lola},");
    assert_eq!(
        count(&["refused: method password, factor none, name \"lola\", user"]),
        1,
        "{attempts:?}"
    );
    assert_eq!(
        count(&["refused: method password", "name \"eve\\nSign-in signed in"]),
        1,
        "{attempts:?}"
    );
    assert_eq!(
        count(&["signed in: method password, factor none", &named]),
        1,
        "{attempts:?}"
    );
    assert_eq!(count(&["signed in: method login key", &named]), 1, "{attempts:?}");
    assert_eq!(count(&["refused: method login key"]), 2, "{attempts:?}");
    assert_eq!(attempts.len(), 6, "{attempts:?}");
    for line in &all {
        assert!(
            !line.contains("Secret1!") && !line.contains("Wrong-Secret9") && !line.contains(&key),
            "{line}"
        );
    }
    session::reset_session();
}

/// v5.0.0-16.3.1: a login a script asks for with no password (`ec.user.internalLoginUser`) that is refused has its line too:
/// of an unknown name, a display account and a closed one. One that signs in is no attempt of a person's.
#[test]
fn a_refused_internal_login_is_one_line_of_the_log() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "lola", "Secret1!", |_| {});
    create_user(&facade, "lobby", "Secret1!", |account| {
        account.set("displayAccount", Value::string("Y"));
    });
    create_user(&facade, "gone", "Secret1!", |account| {
        account.set("disabled", Value::string("Y"));
    });
    for (username, wanted) in [("nobody", 1), ("lobby", 1), ("gone", 1), ("lola", 0)] {
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let result = tracing::subscriber::with_default(crate::testing::LogSubscriber(lines.clone()), || {
            with_client_ip("192.0.2.78", || internal_login_user(username))
        });
        assert_eq!(result.is_err(), wanted == 1, "{username}");
        let lines = lines.lock().unwrap();
        let line = format!("Sign-in refused: method internal, factor none, name \"{username}\", user");
        assert_eq!(
            lines.iter().filter(|text| text.contains(&line)).count(),
            wanted,
            "{lines:?}"
        );
        assert_eq!(
            lines.iter().filter(|text| text.contains("Sign-in ")).count(),
            wanted,
            "{lines:?}"
        );
    }
    session::reset_session();
}

/// A login asks where its visit's address is, once for a visit, and not at all with
/// `server-stats@visit-ip-info-on-login` false.
#[test]
fn a_login_asks_for_the_place_of_its_address_unless_turned_off() {
    let ctx = ExecutionContextFactory::test_context_with("", crate::service::ServicePools::inline());
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let factory = std::sync::Arc::clone(ctx.factory());
    let services = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/base/framework/service/org/moqui/impl/ServerServices.xml"
    );
    crate::service::lint(&[services.into()]).unwrap();
    create_user(&facade, "ada", "Secret1!", |_| {});
    // what a login leaves to the workers: other work too, the same each time
    let left_by_a_login = |place: Option<&str>| {
        session::reset_session();
        super::super::visit::record_visit().unwrap();
        let mut visit = facade.make_value(session::VISIT).unwrap();
        visit.set("visitId", Value::string(session::visit_id().unwrap().unwrap()));
        visit.set("clientIpAddress", Value::string("203.0.113.9"));
        if let Some(place) = place {
            visit.set("clientIpTimeZone", Value::string(place));
        }
        visit.update(&facade).unwrap();
        let before = factory.service_pools().pending();
        login_user("ada", "Secret1!").unwrap();
        factory.service_pools().pending() - before
    };
    let asked = left_by_a_login(None);
    let placed = left_by_a_login(Some("Europe/Paris"));
    assert_eq!(asked, placed + 1, "one known to be somewhere is not asked for");
    let setting = "server-stats@visit-ip-info-on-login".to_string();
    factory.set_conf_overlay([(setting, "false".to_string())].into());
    assert_eq!(left_by_a_login(None), placed, "turned off");
    session::reset_session();
}

fn open_ctx() -> (crate::context::ExecutionContext, EntityFacade) {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

fn create_user(facade: &EntityFacade, username: &str, password: &str, fill: impl FnOnce(&mut EntityValue)) {
    let stored = simple_hash(password, "s4lt", "SHA-256", false).unwrap();
    let mut value = facade.make_value(USER_ACCOUNT).unwrap();
    value.set("userId", Value::string(username));
    value.set("username", Value::string(username));
    value.set("currentPassword", Value::string(stored));
    value.set("passwordSalt", Value::string("s4lt"));
    value.set("passwordHashType", Value::string("SHA-256"));
    value.set("passwordBase64", Value::string("N"));
    value.set("passwordHint", Value::string("original"));
    fill(&mut value);
    value.create(facade).unwrap();
}

/// The session as the password step of `username`'s sign-in leaves it when a code is asked next.
fn awaits_code(facade: &EntityFacade, username: &str) {
    let account = load_user(facade, username);
    pre_authc::note(&account, Proof::SignIn).unwrap();
    session::set_session_attribute(AUTHC_FACTOR_REQUIRED, Some("true"));
}

fn load_user(facade: &EntityFacade, username: &str) -> EntityValue {
    facade
        .find(USER_ACCOUNT)
        .unwrap()
        .eq("username", Value::string(username))
        .one()
        .unwrap()
        .unwrap_or_else(|| panic!("missing {username}"))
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
    basic_convert(&Value::I64(millis), "Timestamp").value
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

/// A login key's thruDate is an exclusive end, as every effective-dated row's: one ended at this millisecond is ended.
/// revoke#UserHeldKey sets it to now, and a login in the same millisecond took the revoked key (seen as an
/// order-dependent failure of a_scoped_key_opens_only_its_scope_and_its_holder_ends_it).
#[test]
fn a_key_ended_this_millisecond_is_ended() {
    assert!(super::key_ended(1_000, 1_000));
    assert!(super::key_ended(1_000, 1_001));
    assert!(!super::key_ended(1_001, 1_000));
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-6.5.3 (docs/security/proofs/V6-Authentication.md), in-process: the
/// seeds and codes of the second factors are drawn from the operating system's random source (`getrandom`, in
/// `factor.rs` `totp_secret` and `random_code`), never a seeded or time-based generator. A TOTP seed
/// (`create#UserAuthcFactorTotp`, `ec.user.totpSecret()`) is 20 random bytes in base32, 160 bits; a code sent by email
/// or SMS (`create#SingleUseAuthcFactor`, `ec.user.randomCode(6)`) is six digits and a printed recovery code
/// (`create#SingleUseAuthcCodes`, `ec.user.randomCode(8)`) eight, each a uniform draw (the top of the `u32` range that
/// would bias the remainder is drawn again). Two thousand seeds are all different and their bytes take every value; two
/// thousand codes of each width are of that width, take every digit in every place, and spread their leading digit
/// evenly. The scripts' calls give the same, and `UserServices.xml` makes its seeds and codes with them and has no
/// `Math.random`. It does not judge the operating system's generator.
#[test]
fn factor_seeds_and_codes_come_from_the_operating_systems_random_source() {
    let mut seeds = std::collections::HashSet::new();
    let mut byte_values = [false; 256];
    for _ in 0..2000 {
        let seed = crate::user::totp_secret();
        assert_eq!(seed.len(), 32, "{seed}");
        let bytes = super::super::totp::key(&seed).expect("base32");
        assert_eq!(bytes.len(), 20, "{seed}");
        for byte in bytes {
            byte_values[usize::from(byte)] = true;
        }
        seeds.insert(seed);
    }
    assert_eq!(seeds.len(), 2000, "every seed is new");
    assert!(
        byte_values.iter().all(|seen| *seen),
        "the seeds' bytes take every value"
    );

    for width in [6, 8] {
        let mut codes = std::collections::HashSet::new();
        let mut digits = vec![[0_u32; 10]; width];
        for _ in 0..2000 {
            let code = crate::user::random_code(width).unwrap();
            assert_eq!(code.len(), width, "{code}");
            for (place, digit) in code.chars().enumerate() {
                let digit = digit.to_digit(10).expect("a digit") as usize;
                digits[place][digit] += 1;
            }
            codes.insert(code);
        }
        // 2000 draws of 10^6 or more values: a repeat is possible, many are not
        assert!(codes.len() >= 1990, "width {width}: {} distinct", codes.len());
        for (place, counts) in digits.iter().enumerate() {
            assert!(
                counts.iter().all(|count| *count > 0),
                "width {width}, place {place}: {counts:?}"
            );
        }
        // about 200 each; a generator stuck on a few values, or one biased to low digits, falls outside
        assert!(
            digits[0].iter().all(|count| (100..=320).contains(count)),
            "width {width}, leading digit: {:?}",
            digits[0]
        );
    }

    let ctx = ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    let script = |expression: &str| moqui_lib::object::to_plain_string(&crate::script::eval_value(expression).unwrap());
    for width in [6, 8] {
        let code = script(&format!("ec.user.randomCode({width})"));
        assert!(
            code.len() == width && code.chars().all(|ch| ch.is_ascii_digit()),
            "{code}"
        );
    }
    let seed = script("ec.user.totpSecret()");
    assert_eq!(
        super::super::totp::key(&seed).map(|bytes| bytes.len()),
        Some(20),
        "{seed}"
    );
    assert_ne!(seed, script("ec.user.totpSecret()"));
    crate::script::clear_context_stack();

    let services = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/base/framework/service/org/moqui/impl/UserServices.xml"
    ))
    .unwrap();
    let body = |noun: &str| {
        let start = services
            .find(&format!("noun=\"{noun}\""))
            .unwrap_or_else(|| panic!("{noun}"));
        let end = services[start..].find("</service>").expect("its end") + start;
        services[start..end].to_string()
    };
    assert!(body("SingleUseAuthcCodes").contains("ec.user.randomCode(8)"));
    assert!(body("SingleUseAuthcFactor").contains("ec.user.randomCode(6)"));
    assert!(body("UserAuthcFactorTotp").contains("ec.user.totpSecret()"));
    assert!(
        !services.contains("Math.random"),
        "no code from the script engine's own generator"
    );
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-6.2.10 (docs/security/proofs/V6-Authentication.md), in-process, of
/// a Configuration row: a password stays valid until it is changed when `user-facade/password@change-weeks` is 0, a
/// password set ten years ago signing in as one set today does; under the value `MoquiDefaultConf.xml` ships (104, read
/// from the file) the same account is refused once its password is older than that many weeks, and signs in while it
/// is not. So the deployer must set `change-weeks` to 0 (a `moqui_conf__user_facade__password__change_weeks` of 0, or
/// the attribute in the runtime conf) for no periodic rotation.
#[test]
fn a_password_stays_valid_with_change_weeks_zero_and_the_shipped_default_rotates_it() {
    let shipped_conf = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"
    ))
    .unwrap();
    let (_, after) = shipped_conf
        .split_once("change-weeks=\"")
        .expect("the shipped change-weeks");
    let shipped: i64 = after.split('"').next().unwrap().parse().unwrap();
    assert!(shipped > 0, "the shipped default expires a password: {shipped}");

    let sign_in = |change_weeks: i64, set_weeks_ago: i64| {
        session::reset_session();
        let ctx = ExecutionContextFactory::test_context_with_conf(&format!(
            r#"<moqui-conf><user-facade><password change-weeks="{change_weeks}"/></user-facade></moqui-conf>"#
        ));
        let facade = crate::testing::open();
        ctx.factory().set_entity(facade.clone());
        let _guard = ctx.enter();
        assert_eq!(policy::change_weeks(), change_weeks);
        create_user(&facade, "rotate", "Secret1!", |value| {
            value.set("passwordSetDate", stamp(now_millis() - set_weeks_ago * WEEK_MILLIS));
        });
        let outcome = login_user("rotate", "Secret1!").map_err(|err| err.to_string());
        if outcome.is_ok() {
            logout().unwrap();
        }
        session::reset_session();
        outcome
    };
    assert_eq!(sign_in(0, 520), Ok(()), "ten years old, with change-weeks 0");
    assert_eq!(sign_in(0, 0), Ok(()));
    let expired = sign_in(shipped, shipped + 1).expect_err("older than the shipped default");
    assert!(expired.contains("must be changed"), "{expired}");
    assert_eq!(
        sign_in(shipped, shipped - 1),
        Ok(()),
        "younger than the shipped default"
    );
}

/// SEC-WEB-84: an account with no password (it signs in through an identity provider) confirms who it is by a code to
/// its verified address, whatever its provider does: the code alone is a recent sign-in, a wrong one counts as a failed
/// login, and an account with a password or without a verified address is offered none.
#[test]
fn an_account_without_a_password_confirms_by_a_code_to_its_verified_address() {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::bounded(2, 16),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    {
        let _authz = ctx.disable_authz();
        crate::service::load_definitions().unwrap();
    }
    create_user(&facade, "sso.only", "unused", |value| {
        value.set("currentPassword", Value::Null);
        value.set("emailAddress", Value::string("sso.only@example.com"));
    });
    create_user(&facade, "unverified", "unused", |value| {
        value.set("currentPassword", Value::Null);
        value.set("emailAddress", Value::string("unverified@example.com"));
    });
    create_user(&facade, "with.password", "Secret1!", |value| {
        value.set("emailAddress", Value::string("with.password@example.com"));
    });
    for user in ["sso.only", "with.password"] {
        let mut verified = facade.make_value("moqui.security.public.VerifiedAddress").unwrap();
        verified.set("userId", Value::string(user));
        verified.set("emailAddress", Value::string(format!("{user}@example.com")));
        verified.set("verifiedDate", stamp(1));
        verified.create(&facade).unwrap();
    }
    assert!(crate::user::reauth_email_code_offered("sso.only").unwrap());
    assert!(!crate::user::reauth_email_code_offered("unverified").unwrap());
    assert!(!crate::user::reauth_email_code_offered("with.password").unwrap());

    internal_login_user("unverified").unwrap();
    assert!(crate::user::send_reauth_email_code().is_err(), "no verified address");
    logout_local().unwrap();

    internal_login_user("sso.only").unwrap();
    assert!(!recent_auth(300_000));
    let made = {
        let _authz = ctx.disable_authz();
        crate::service::sync(
            "org.moqui.impl.UserServices.create#SingleUseAuthcFactor",
            &BTreeMap::from([
                ("userId".to_string(), Value::string("sso.only")),
                ("fromFactorId".to_string(), Value::string("UserAccountEmail")),
            ]),
        )
        .unwrap()
    };
    let code = moqui_lib::object::to_plain_string(&made["code"]);
    assert!(crate::user::reauthenticate("", "000000x").is_err(), "a wrong code");
    assert_eq!(i64_field(&load_user(&facade, "sso.only"), "successiveFailedLogins"), 1);
    assert_eq!(
        crate::user::reauthenticate("", &code).unwrap(),
        crate::user::CodeLogin::LoggedIn
    );
    assert!(recent_auth(300_000));

    // a mailed code is good for ten minutes, and at most five go to the address in an hour, whatever the session
    let codes = || {
        facade
            .find("moqui.security.UserAuthcFactor")
            .unwrap()
            .eq("userId", Value::string("sso.only"))
            .eq("fromFactorId", Value::string("UserAccountEmail"))
            .list()
            .unwrap()
    };
    let before = codes().len();
    crate::user::send_reauth_email_code().unwrap();
    let rows = codes();
    assert_eq!(rows.len(), before + 1);
    let newest = rows
        .iter()
        .max_by_key(|row| moqui_lib::object::to_plain_string(row.get("fromDate").unwrap()))
        .unwrap();
    let millis = |name: &str| field_millis(newest, name).unwrap_or_default();
    let good_for = millis("thruDate") - millis("fromDate");
    assert!((9 * 60_000..=10 * 60_000 + 5_000).contains(&good_for), "{good_for}");
    for _ in 0..3 {
        session::set_session_attribute("moquiReauthCodeSent", None);
        crate::user::send_reauth_email_code().unwrap();
    }
    session::set_session_attribute("moquiReauthCodeSent", None);
    let refused = crate::user::send_reauth_email_code().unwrap_err();
    assert!(refused.to_string().contains("too many times"), "{refused}");
    logout_local().unwrap();
    session::reset_session();
}

/// Sealed-Secrets §3.6, §4 S7: guesses of the account password on every path that takes one share one count, so the
/// password form, a password change's old password and a re-authentication cannot each be guessed up to the limit.
#[test]
fn guesses_on_every_password_path_share_one_count() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    assert!(login_user("ada", "wrong").is_err());
    assert_eq!(check_old_password("ada", "wrong", "").unwrap(), None);
    assert_eq!(i64_field(&load_user(&facade, "ada"), "successiveFailedLogins"), 2);
    login_user("ada", "Secret1!").unwrap();
    assert!(reauth_password("ada", "wrong").is_err());
    assert_eq!(i64_field(&load_user(&facade, "ada"), "successiveFailedLogins"), 1);
    session::reset_session();
}

/// Sealed-Secrets §3.6: an account disabled for good stays disabled, whatever is tried: a key and a job's login are
/// refused as a password is, and failed passwords never turn it into a timed lock.
#[test]
fn an_account_disabled_for_good_refuses_every_path() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    internal_login_user("ada").unwrap();
    let key = get_login_key(None).unwrap();
    logout().unwrap();
    update_user(&facade, "ada", &[("disabled", Value::string("Y"))]).unwrap();
    for _ in 0..6 {
        assert!(login_user("ada", "wrong").is_err());
    }
    assert!(login_user_key(&key).is_err());
    assert!(internal_login_user("ada").is_err());
    let after = load_user(&facade, "ada");
    assert_eq!(text(&after, "disabled"), "Y");
    assert!(field_millis(&after, "disabledDateTime").is_none());
    assert!(session::current_username().unwrap().is_none());
}

/// Sealed-Secrets §3.6 "Credential scope": a request signed in by an app password holds no sealed permission but its
/// route's own, while the account's password sign-in holds them all.
#[test]
fn an_app_password_sign_in_holds_no_sealed_permission_but_its_routes() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    create_user(&facade, "ada", "Secret1!", |_| {});
    let grant = |entity: &str, fields: &[(&str, &str)]| {
        let mut value = facade.make_value(entity).unwrap();
        for (name, field) in fields {
            value.set(*name, Value::string(*field));
        }
        if entity != "moqui.security.UserGroup" {
            value.set("fromDate", stamp(0));
        }
        value.create(&facade).unwrap();
    };
    grant("moqui.security.UserGroup", &[("userGroupId", "SCOPE_ADMIN")]);
    grant(
        "moqui.security.UserGroupMember",
        &[("userGroupId", "SCOPE_ADMIN"), ("userId", "ada")],
    );
    for permission in ["CONF_EDIT", "LlmGatewayUse"] {
        grant(
            "moqui.security.UserGroupPermission",
            &[("userGroupId", "SCOPE_ADMIN"), ("userPermissionId", permission)],
        );
    }
    let app_password = |scope: &str| {
        let password = new_app_password().unwrap();
        let mut row = facade.make_value(USER_APP_PASSWORD).unwrap();
        row.set("appPasswordId", Value::string(format!("AP_{scope}")));
        row.set("userId", Value::string("ada"));
        row.set("scope", Value::string(scope));
        row.set(
            "passwordHash",
            Value::string(password::hash_login_key(&app_password_key(&password)).unwrap()),
        );
        row.create(&facade).unwrap();
        password
    };
    let (dav, ai) = (app_password("dav"), app_password("ai"));

    login_user("ada", "Secret1!").unwrap();
    assert!(crate::user::has_permission("CONF_EDIT").unwrap());
    logout().unwrap();

    // taken for DAV: neither, the gateway's permission being another route's
    login_app_password("ada", &dav, "dav").unwrap();
    assert!(session::narrow_credential());
    assert_eq!(session::narrow_scope().as_deref(), Some("dav"));
    assert!(
        !crate::user::has_permission("CONF_EDIT").unwrap(),
        "a sealed permission"
    );
    assert!(
        !crate::user::has_permission("LlmGatewayUse").unwrap(),
        "another route's own"
    );
    // the scope travels with the work the request starts: its narrowing withholds the sealed permissions
    let carried = crate::user::withhold::withheld().expect("a narrowing the work it starts carries");
    assert!(carried.permissions.contains("CONF_EDIT"), "{carried:?}");
    // a later narrowing (an agent run's, or one lifted for a while) keeps it
    {
        let _lifted = crate::user::withhold::scoped_withheld(None);
        assert!(crate::user::withhold::withheld().is_some_and(|held| held.permissions.contains("CONF_EDIT")));
    }
    logout().unwrap();
    assert!(crate::user::withhold::withheld().is_none());
    // taken for the LLM gateway, A2A and MCP: the gateway's own, and still no other
    login_app_password("ada", &ai, "ai").unwrap();
    assert!(
        crate::user::has_permission("LlmGatewayUse").unwrap(),
        "the gateway's own"
    );
    assert!(!crate::user::has_permission("CONF_EDIT").unwrap());
    logout().unwrap();
    assert!(!session::narrow_credential());
    assert_eq!(session::narrow_scope(), None);
}

/// Each piece of work of a session that signed in by an app password has the scope of it, and so has the work it starts;
/// the work of a session with a whole sign-in has none.
#[test]
fn the_later_work_of_a_session_keeps_the_scope_of_its_sign_in() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    narrow_bed(&facade, "xmpp");
    internal_login_scoped("ada", Some(XMPP_SCOPE)).unwrap();
    assert!(session::narrow_credential());
    assert_eq!(session::narrow_scope().as_deref(), Some(XMPP_SCOPE));
    assert!(!crate::user::has_permission("CONF_EDIT").unwrap());
    let origin = crate::service::pool::current_origin().expect("an origin for the work it starts");
    assert_eq!(origin.floor_scope.as_deref(), Some(XMPP_SCOPE));
    logout_local().unwrap();
    for whole in [None, Some("")] {
        let ctx = ctx.factory().new_context();
        let _guard = ctx.enter();
        internal_login_scoped("ada", whole).unwrap();
        assert!(!session::narrow_credential());
        assert!(crate::user::has_permission("CONF_EDIT").unwrap());
    }
}

/// Work run as a user who is the caller is as narrow as the caller, and work run as another has that user's own rights.
#[test]
fn work_as_the_caller_keeps_the_scope_of_their_sign_in() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    narrow_bed(&facade, "dav");
    create_user(&facade, "bob", "Secret2!", |_| {});
    let work = || {
        (
            crate::user::withhold::floor_scope(),
            crate::user::has_permission("CONF_EDIT").unwrap(),
        )
    };
    let narrow = (Some("dav".to_string()), false);
    internal_login_user("ada").unwrap();
    assert_eq!(crate::user::as_user("ada", work), Some((None, true)));
    // and as a row says it was asked for
    let kept = crate::user::as_user("ada", || {
        crate::user::withhold::set_narrowing(None, Some("dav"));
        work()
    });
    assert_eq!(kept, Some(narrow.clone()));
    logout_local().unwrap();
    internal_login_scoped("ada", Some("dav")).unwrap();
    assert_eq!(crate::user::as_user("ada", work), Some(narrow));
    assert_eq!(crate::user::as_user("bob", work), Some((None, false)));
    // what the account itself holds, however it is signed in
    assert_eq!(crate::user::as_user_whole("ada", work), Some((None, true)));
}

/// `ada` in a group granting the sealed `CONF_EDIT` and the gateway's `LlmGatewayUse`, with an app password of `scope`:
/// the password it gives back.
fn narrow_bed(facade: &EntityFacade, scope: &str) -> String {
    create_user(facade, "ada", "Secret1!", |_| {});
    let grant = |entity: &str, fields: &[(&str, &str)]| {
        let mut value = facade.make_value(entity).unwrap();
        for (name, field) in fields {
            value.set(*name, Value::string(*field));
        }
        if entity != "moqui.security.UserGroup" {
            value.set("fromDate", stamp(0));
        }
        value.create(facade).unwrap();
    };
    grant("moqui.security.UserGroup", &[("userGroupId", "SCOPE_ADMIN")]);
    grant(
        "moqui.security.UserGroupMember",
        &[("userGroupId", "SCOPE_ADMIN"), ("userId", "ada")],
    );
    for permission in ["CONF_EDIT", "LlmGatewayUse"] {
        grant(
            "moqui.security.UserGroupPermission",
            &[("userGroupId", "SCOPE_ADMIN"), ("userPermissionId", permission)],
        );
    }
    let app_password = new_app_password().unwrap();
    let mut row = facade.make_value(USER_APP_PASSWORD).unwrap();
    row.set("appPasswordId", Value::string("AP1"));
    row.set("userId", Value::string("ada"));
    row.set("scope", Value::string(scope));
    row.set(
        "passwordHash",
        Value::string(password::hash_login_key(&app_password_key(&app_password)).unwrap()),
    );
    row.create(facade).unwrap();
    app_password
}

/// A local sign-in in the middle of a narrow credential's request (an owner's or a service's own login, put back when
/// its guard drops) leaves the request as it signed in: its scope and its scope's own sealed permission
/// (plans/archive/Sealed-Secrets.md §3.6).
#[test]
fn a_local_sign_in_round_trip_keeps_the_narrow_scope() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let app_password = narrow_bed(&facade, "ai");
    create_user(&facade, "owner", "Secret2!", |_| {});
    login_app_password("ada", &app_password, "ai").unwrap();
    assert!(crate::user::has_permission("LlmGatewayUse").unwrap());
    {
        let _local = login_user_local("owner", "Secret2!").unwrap();
        assert_eq!(session::narrow_scope(), None, "the local user signed in by password");
    }
    assert_eq!(session::narrow_scope().as_deref(), Some("ai"));
    assert!(session::narrow_credential());
    assert!(
        crate::user::has_permission("LlmGatewayUse").unwrap(),
        "the scope's own permission after the round trip"
    );
    assert!(!crate::user::has_permission("CONF_EDIT").unwrap());
    logout().unwrap();
}

/// A sign-in that proves the password (and its factor) on a context a narrow credential signed in on first holds the
/// user's full authority again: the credential's floor goes, and what the user turned off for agents stays.
#[test]
fn a_password_sign_in_after_a_narrow_one_drops_the_credentials_floor() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let app_password = narrow_bed(&facade, "dav");
    login_app_password("ada", &app_password, "dav").unwrap();
    assert!(!crate::user::has_permission("CONF_EDIT").unwrap());
    let turned_off = std::sync::Arc::new(crate::user::withhold::Withheld {
        permissions: ["AGENT_OFF".to_string()].into(),
        ..Default::default()
    });
    crate::user::withhold::set_withheld(Some(turned_off));
    login_user("ada", "Secret1!").unwrap();
    assert_eq!(crate::user::withhold::floor_scope(), None);
    assert!(
        crate::user::has_permission("CONF_EDIT").unwrap(),
        "the password sign-in's own authority"
    );
    let kept = crate::user::withhold::withheld().expect("what the user turned off stays");
    assert!(
        kept.permissions.contains("AGENT_OFF") && !kept.permissions.contains("CONF_EDIT"),
        "{kept:?}"
    );
    logout().unwrap();
}

/// Work carried to another context (a worker, a run's step) with a narrow credential's scope in its origin keeps the
/// scope there: a sealed permission the user holds is refused, also under a narrowing lifted for a while.
#[test]
fn a_context_given_an_origins_floor_scope_keeps_the_credentials_scope() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    narrow_bed(&facade, "dav");
    {
        let _authz = ctx.disable_authz();
        internal_login_user("ada").unwrap();
    }
    assert!(crate::user::has_permission("CONF_EDIT").unwrap());
    ctx.set_agent_origin(Some(crate::context::AgentOrigin {
        mesh_session: None,
        agent_id: "assist".to_string(),
        run_id: Some("R1".to_string()),
        withheld: None,
        floor_scope: Some("dav".to_string()),
    }));
    assert_eq!(crate::user::withhold::floor_scope().as_deref(), Some("dav"));
    assert!(!session::narrow_credential() && crate::user::withhold::acts_by_narrow_credential());
    assert!(!crate::user::has_permission("CONF_EDIT").unwrap());
    {
        let _lifted = crate::user::withhold::scoped_withheld(None);
        assert!(
            !crate::user::has_permission("CONF_EDIT").unwrap(),
            "a narrowing lifted for a while"
        );
    }
    // the work it starts carries the scope on
    let carried = crate::service::pool::current_origin().expect("an origin");
    assert_eq!(carried.floor_scope.as_deref(), Some("dav"));
    ctx.set_agent_origin(None);
    logout().unwrap();
}

/// With no visits a sign-in's rows name the session by its key, so the password that waited for a code and the sign-in that
/// followed it are told as one (`AccountNotice.js` `sameWay`), and two browsers within a minute are two rows. Nothing of the
/// client is kept of a success.
#[test]
fn with_no_visits_the_history_names_the_session_by_its_key() {
    let ctx = ExecutionContextFactory::test_context_with("", crate::service::ServicePools::inline());
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let factory = std::sync::Arc::clone(ctx.factory());
    factory.set_conf_overlay([("server-stats@visit-enabled".to_string(), "false".to_string())].into());
    let mut group = facade.make_value("moqui.security.UserGroup").unwrap();
    group.set("userGroupId", Value::string("FACTOR"));
    group.set("requireAuthcFactor", Value::string("Y"));
    group.create(&facade).unwrap();
    create_user(&facade, "fay", "Secret1!", |_| {});
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string("FACTOR"));
    member.set("userId", Value::string("fay"));
    member.set("fromDate", stamp(1));
    member.create(&facade).unwrap();
    for key in ["session:one", "session:two"] {
        session::reset_session();
        session::set_visit(key, None);
        login_user("fay", "Secret1!").unwrap();
        internal_login_user("fay").unwrap();
        assert_eq!(session::session_key().as_deref(), Some(key));
    }
    factory.service_pools().run_pending();
    let rows = facade
        .find("moqui.security.UserLoginHistory")
        .unwrap()
        .use_cache(false)
        .list()
        .unwrap();
    let text = |row: &crate::entity::EntityValue, name: &str| {
        row.get(name)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };
    let mut ways: Vec<(String, String)> = rows
        .iter()
        .map(|row| (text(row, "sessionKey"), text(row, "successfulLogin")))
        .collect();
    ways.sort();
    let expected = ["session:one", "session:two"]
        .iter()
        .flat_map(|key| {
            [
                ((*key).to_string(), "N".to_string()),
                ((*key).to_string(), "Y".to_string()),
            ]
        })
        .collect::<Vec<_>>();
    assert_eq!(ways, expected);
    assert!(rows.iter().all(|row| text(row, "visitId").is_empty()));
    session::reset_session();
}
