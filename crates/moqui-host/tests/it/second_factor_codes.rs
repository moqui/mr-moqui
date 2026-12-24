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

//! Second factor codes on embedded Postgres, whose row locks the unit tests' database does not have: codes sent at once
//! (plans/archive/Security-Review-Medium.md SEC-WEB-87), where every wrong code is counted, none lost to another's write,
//! and of two right submissions of one single-use code only one verifies; and a password and code in one request, for an
//! account whose hash that sign-in makes again.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum"))]

use std::sync::{Arc, Barrier};

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::Value;

use crate::common::{cookies_of, exchange, http_request, start_with_data};

/// The codes of the burst; more than the failures an account has left (`user-facade/login@max-failures` 3, so 4).
const BURST: usize = 12;

fn data(hash: &str) -> String {
    format!(
        r#"<entity-facade-xml type="seed">
    <moqui.security.UserAccount userId="CODE_BURST" username="code.burst" userFullName="Code Burst"/>
    <moqui.security.UserAuthcFactor factorId="CODE_BURST_1" userId="CODE_BURST" factorTypeEnumId="UafSingleUse"
        factorOption="{hash}" fromDate="2020-01-01 00:00:00"/>
</entity-facade-xml>"#
    )
}

/// `body` on `threads` threads at once, each in a context of its own; their results.
fn at_once<T: Send + 'static>(
    factory: &Arc<ExecutionContextFactory>,
    threads: usize,
    body: impl Fn() -> T + Send + Sync + 'static,
) -> Vec<T> {
    let body = Arc::new(body);
    let start = Arc::new(Barrier::new(threads));
    let handles: Vec<_> = (0..threads)
        .map(|_| {
            let (factory, start, body) = (Arc::clone(factory), Arc::clone(&start), Arc::clone(&body));
            std::thread::spawn(move || {
                let context = factory.new_context();
                let _entered = context.enter();
                start.wait();
                body()
            })
        })
        .collect();
    handles.into_iter().map(|handle| handle.join().unwrap()).collect()
}

fn account_field(factory: &Arc<ExecutionContextFactory>, user_id: &str, field: &str) -> Value {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let account = factory
        .entity()
        .unwrap()
        .find("moqui.security.UserAccount")
        .unwrap()
        .eq("userId", Value::string(user_id))
        .one()
        .unwrap()
        .expect("the account");
    account.get(field).cloned().unwrap_or(Value::Null)
}

#[test]
fn codes_sent_at_once_are_each_counted_and_a_right_code_taken_once() {
    if !crate::common::own_process() {
        return;
    }
    let hash = moqui_core::user::single_use_hash("70316001").unwrap();
    let gate = start_with_data("second-factor-codes", &data(&hash));
    let factory = Arc::clone(gate.server.factory());

    let right = at_once(&factory, 2, || {
        moqui_core::user::check_counted_code("CODE_BURST", "70316001").unwrap()
    });
    assert_eq!(right.iter().flatten().count(), 1, "{right:?}");
    let counted = moqui_lib::object::to_plain_string(&account_field(&factory, "CODE_BURST", "successiveFailedLogins"));
    assert_eq!(counted, "1", "the second counted");

    let wrong = at_once(&factory, BURST, || {
        moqui_core::user::check_counted_code("CODE_BURST", "22222222").unwrap()
    });
    assert!(wrong.iter().all(Option::is_none));
    let counted = moqui_lib::object::to_plain_string(&account_field(&factory, "CODE_BURST", "successiveFailedLogins"));
    assert_eq!(counted, (BURST + 1).to_string(), "each code counted once");
    assert_eq!(
        moqui_lib::object::to_plain_string(&account_field(&factory, "CODE_BURST", "disabled")),
        "Y"
    );
}

/// Two accounts with a printed code each and the password `Older-Hash-7!`, stored as a salted SHA-256.
fn older_hashes(code: &str) -> String {
    let rows: String = ["CODE_OLDER_A", "CODE_OLDER_B"]
        .iter()
        .map(|user| {
            format!(
                r#"<moqui.security.UserAccount userId="{user}" username="{user}" userFullName="Older Hash"
        currentPassword="26f32e714a11efcedec15a03beaacbab0aff2be79fc225063a87d47e2c3d0005" passwordSalt="s4lt"
        passwordHashType="SHA-256" passwordBase64="N"/>
    <moqui.security.UserAuthcFactor factorId="{user}" userId="{user}" factorTypeEnumId="UafSingleUse"
        factorOption="{code}" fromDate="2020-01-01 00:00:00"/>
"#
            )
        })
        .collect();
    format!(r#"<entity-facade-xml type="seed">{rows}</entity-facade-xml>"#)
}

/// The login form's request with the code beside the password, as an API client sends it: one transaction, in which the
/// password's hash is made again and the code is checked.
#[test]
fn a_password_and_code_in_one_request_sign_in_with_an_older_hash_which_is_stored_anew() {
    if !crate::common::own_process() {
        return;
    }
    let hash = moqui_core::user::single_use_hash("70316001").unwrap();
    let gate = start_with_data("second-factor-older-hash", &older_hashes(&hash));
    let factory = Arc::clone(gate.server.factory());
    let address = gate.server.address();
    let login = |user: &str, code: &str| {
        let (_, headers, _) = exchange(address, &http_request("GET", "/Login", &[], ""));
        let post = http_request(
            "POST",
            "/Login/login",
            &[
                ("Cookie", &cookies_of(&headers)),
                ("Content-Type", "application/x-www-form-urlencoded"),
                ("Accept", "application/json"),
            ],
            &format!("username={user}&password=Older-Hash-7%21&code={code}"),
        );
        exchange(address, &post)
    };
    let text = |user: &str, field: &str| moqui_lib::object::to_plain_string(&account_field(&factory, user, field));

    let (status, _, body) = login("CODE_OLDER_A", "70316001");
    assert_eq!(status, 200, "{body}");
    assert!(!body.contains("is not valid"), "{body}");
    assert!(text("CODE_OLDER_A", "currentPassword").starts_with("$argon2id$"));
    assert_eq!(text("CODE_OLDER_A", "passwordHashType"), "argon2");
    let context = factory.new_context();
    let entered = context.enter();
    let authz = context.disable_authz();
    let visits = factory
        .entity()
        .unwrap()
        .find("moqui.server.Visit")
        .unwrap()
        .eq("userId", Value::string("CODE_OLDER_A"))
        .count()
        .unwrap();
    assert_eq!(visits, 1, "signed in: {body}");
    drop((authz, entered));

    let began = std::time::Instant::now();
    let (_, _, body) = login("CODE_OLDER_B", "22222222");
    assert!(body.contains("Authentication code is not valid"), "{body}");
    assert!(
        began.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(text("CODE_OLDER_B", "successiveFailedLogins"), "1");
    assert!(text("CODE_OLDER_B", "currentPassword").starts_with("$argon2id$"));
}
