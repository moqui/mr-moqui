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

//! Phone calls when this build has no `sip` feature: nothing starts (the listener registry's `listeners/sip_off.rs`
//! records its row as not built and logs a switch turned on). The voice services report the feature missing
//! (`get#VoiceCapabilities` supported false).

use std::net::SocketAddr;

use moqui_core::context::ExecutionContextFactory;

/// Nothing to install: without the sip feature rustls has only aws-lc-rs.
pub(crate) fn install_crypto() {}

/// No SIP engine reads the pairings in this build.
#[cfg_attr(not(feature = "edge"), allow(dead_code))]
pub(crate) fn pairings_changed() {}

/// No SIP engine runs in this build.
pub(crate) fn address(_factory: &ExecutionContextFactory) -> Option<SocketAddr> {
    None
}

/// No SIP engine runs in this build: call media's dependents, in a build with call media, find none.
#[cfg_attr(not(feature = "rtc"), allow(dead_code))]
pub(crate) fn running(_factory: &ExecutionContextFactory) -> bool {
    false
}

/// No SIP engine stops in this build: call media's stop waits for none.
#[cfg_attr(not(feature = "rtc"), allow(dead_code))]
pub(crate) fn wait_stopped(_wait: std::time::Duration) {}
