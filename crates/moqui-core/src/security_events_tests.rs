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

use std::time::{Duration, Instant};

use super::{
    log_left_out, note_sign_in, LineLimiter, SignIn, SignInResult, LIMITER_KEYS, OVERFLOW, REFUSED_SIGN_INS_LOGGED,
};

/// A client's flood is a few lines a minute, and the next minute's first line says how many more there were.
#[test]
fn a_flood_from_one_key_is_a_few_lines_a_minute() {
    let limiter = LineLimiter::default();
    let start = Instant::now();
    assert_eq!(limiter.take("a", 2, start), Some(0));
    assert_eq!(limiter.take("a", 2, start), Some(0));
    for _ in 0..7 {
        assert_eq!(limiter.take("a", 2, start + Duration::from_secs(59)), None);
    }
    // another key has lines of its own
    assert_eq!(limiter.take("b", 2, start), Some(0));
    assert_eq!(limiter.take("a", 2, start + Duration::from_secs(60)), Some(7));
    assert_eq!(limiter.take("a", 2, start + Duration::from_secs(60)), Some(0));
}

/// Keys past the most it holds share one, so many addresses at once neither fill the memory nor the log.
#[test]
fn more_keys_than_it_holds_share_one() {
    let limiter = LineLimiter::default();
    let now = Instant::now();
    let written = (0..LIMITER_KEYS + 50)
        .filter(|key| limiter.take(&key.to_string(), 1, now).is_some())
        .count();
    assert_eq!(written, LIMITER_KEYS + 1);
    // the minute over, the held keys go, and the 49 lines the shared one left out are still told
    let later = now + Duration::from_secs(61);
    assert_eq!(limiter.take("new", 1, later), Some(0));
    assert_eq!(moqui_lib::sync::lock(&limiter.keys).len(), 2);
    assert_eq!(limiter.overdue(later), (Vec::new(), true));
    let over = later + Duration::from_secs(60);
    assert_eq!(limiter.overdue(over), (vec![(OVERFLOW.to_string(), 49)], false));
    assert_eq!(limiter.overdue(over), (Vec::new(), false), "told once");
}

/// ASVS 16.3.1: a flood of refused sign-ins from one client is a bounded number of lines and one with the count of the
/// others, also when it stops and no attempt comes after it. A sign-in in the middle of it has its line.
#[test]
fn a_flood_of_refused_sign_ins_is_counted_and_the_count_is_logged() {
    const EXTRA: u32 = 7;
    let client = "198.51.100.216";
    let attempt = |result: SignInResult, username: &str| {
        note_sign_in(&SignIn {
            result,
            method: "password",
            factor: "none",
            username,
            user_id: "",
            address: client,
            each_request: false,
        });
    };
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    tracing::subscriber::with_default(crate::testing::LogSubscriber(lines.clone()), || {
        for name in 0..REFUSED_SIGN_INS_LOGGED + EXTRA {
            attempt(SignInResult::Refused, &format!("name{name}"));
        }
        attempt(SignInResult::SignedIn, "lola");
        log_left_out(Instant::now() + Duration::from_secs(61));
    });
    let lines = lines.lock().unwrap();
    let count = |part: &str| {
        lines
            .iter()
            .filter(|line| line.contains(client) && line.contains(part))
            .count()
    };
    assert_eq!(count("Sign-in refused: "), REFUSED_SIGN_INS_LOGGED as usize);
    assert_eq!(count("Sign-in signed in: "), 1);
    assert_eq!(count(&format!("Sign-ins refused: {EXTRA} more from ")), 1, "{lines:?}");
}

#[test]
fn an_ipv6_client_is_its_64_bits() {
    let client = super::client_of("2001:db8:1:2:aaaa::5");
    assert_eq!(client, "2001:db8:1:2::/64");
    assert_eq!(client, super::client_of("2001:db8:1:2::1"));
    assert_eq!(super::client_of("::ffff:192.0.2.9"), super::client_of("192.0.2.9"));
}

/// A program's key used with each request, from addresses of one /64: one client, so one line a minute.
#[test]
fn a_programs_sign_ins_from_one_network_are_one_line() {
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    tracing::subscriber::with_default(crate::testing::LogSubscriber(lines.clone()), || {
        for address in ["2001:db8:77:1::1", "2001:db8:77:1:aaaa::2", "2001:db8:77:2::1"] {
            note_sign_in(&SignIn {
                result: SignInResult::SignedIn,
                method: "login key",
                factor: "none",
                username: "robot",
                user_id: "NETWORK_ROBOT",
                address,
                each_request: true,
            });
        }
    });
    let lines = lines.lock().unwrap();
    let count = lines.iter().filter(|line| line.contains("user NETWORK_ROBOT")).count();
    assert_eq!(count, 2, "one for each network: {lines:?}");
}

/// Only the refusal is left to the attempt's line: a sign-in that failed for another reason is still an error of the log.
#[test]
fn a_sign_in_that_failed_is_still_an_error_line() {
    let context = crate::context::ExecutionContextFactory::test_context();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    tracing::subscriber::with_default(crate::testing::LogSubscriber(lines.clone()), || {
        context.message().add_login_error(crate::user::signin_core::REFUSAL);
        context.message().add_login_error("the database is gone");
    });
    let lines = lines.lock().unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("the database is gone"));
    assert_eq!(context.message().errors().len(), 2);
}
