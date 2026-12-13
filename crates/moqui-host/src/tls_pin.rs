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

//! The pinned-key TLS verifier the cluster listener, the edge link, the manager link and the LAN path use: moqui-lib's
//! [`moqui_lib::tls_pin`], which the apps share for their LAN path (plans/archive/Chat-Mesh.md §4.8).

// the public key pins and their hex form are the edge link's, the manager link's and the LAN path's; a deferred pin is
// an accepting end's (an edge node, a manager)
#[allow(unused_imports)]
pub(crate) use moqui_lib::tls_pin::{hex, parse_hex, public_key_sha256, Pin, PinVerifier};
