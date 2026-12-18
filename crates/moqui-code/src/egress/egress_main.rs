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

//! Standalone `moqui-egress` broker binary (plan 05, 32, D5, D77).

use std::sync::Arc;

use moqui_code::egress::server::{serve, EgressState};

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_owned())
}

fn main() {
    let env = env_or("MOQUI_ENV", "lab");
    let port = env_or("MOQUI_EGRESS_PORT", "8443");
    let fixture = env_or("MOQUI_EGRESS_FIXTURE_PROVIDERS", "true") == "true";
    let cap: u64 = env_or("MOQUI_EGRESS_BUDGET_CAP_MICROS", "10000000")
        .parse()
        .unwrap_or(10_000_000);
    let key = env_or("MOQUI_EGRESS_KEY", "lab-ephemeral-broker-key").into_bytes();

    let state = Arc::new(EgressState::new_lab(env, key, fixture, cap));
    let addr = format!("0.0.0.0:{port}");
    eprintln!("moqui-egress: listening on {addr} (fixtureProviders={fixture})");
    if let Err(err) = serve(&addr, state) {
        eprintln!("moqui-egress: fatal: {err}");
        std::process::exit(1);
    }
}
