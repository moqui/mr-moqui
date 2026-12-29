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

//! The gate of a boot with no hook of its own when an operator is at its terminal (plans/archive/Sealed-Secrets.md
//! §3.3): `moqui load` and the other commands that boot a runtime ask there for what the seal needs (a passphrase,
//! recovery shares, the production seal of a runtime with the dev seal) instead of stopping, and `moqui save-db` and
//! `load-save`, which boot none, open the seal they read the cluster's passwords from with it. The `moqui` binary installs
//! it when its standard input and error are terminals; a test, a service and a detached server never do, and boot
//! unattended ([`super::open_unattended`]).

use std::sync::Mutex;

use super::UnsealHook;

/// The gate [`install`] set, if any.
static GATE: Mutex<Option<UnsealHook>> = Mutex::new(None);

/// Have this process's boots with no hook of their own open the seal by `gate`, or unattended again with `None`.
pub fn install(gate: Option<UnsealHook>) {
    *moqui_lib::sync::lock(&GATE) = gate;
}

/// The gate [`install`] set.
#[must_use]
pub fn gate() -> Option<UnsealHook> {
    moqui_lib::sync::lock(&GATE).clone()
}
