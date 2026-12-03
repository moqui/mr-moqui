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

//! A radio driven by a helper process (plans/archive/Chat-Mesh.md §4.9): a program of its own, installed by the
//! operator, that speaks a radio's client API and JSON lines to mr-moqui. [`proto`] is the protocol, which the helper
//! links too (docs/interfaces/Mesh-Helper.md); `network` (feature `helper`) is mr-moqui's side, the radio's
//! [`crate::MeshNetwork`] over the helper's process.

#[cfg(feature = "helper")]
pub mod network;
pub mod proto;
