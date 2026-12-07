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

//! The seal at the terminal in a build with no server (no `axum` with a database): nothing asks there, and every boot
//! opens its seal unattended.

use std::sync::Arc;

use moqui_core::seal::Keeper;

/// Nothing to install: this build boots unattended.
pub(crate) fn install() {}

/// Nothing installed.
#[allow(dead_code)]
pub(crate) fn uninstall() {}

/// No server waits sealed in this build.
#[allow(dead_code)]
pub(crate) fn attend(_keeper: &Arc<Keeper>) {}

/// Nothing is shown at a terminal in this build.
#[allow(dead_code)]
pub(crate) fn wait_shown() {}
