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

//! Speech on the phone in a build without the `speech` feature (`speech.rs`, the default until the APK's size is
//! judged, plans/archive/Machine-Learning.md D40): nothing installed, and the shell's speech commands answer that the
//! build has none (moqui-client-tauri's `speech_off.rs`).

use std::path::Path;

use tauri::AppHandle;

pub(crate) fn install(_app: &AppHandle, _files: &dyn tauri::Assets<tauri::DynRuntime>, _data: &Path) {}

pub(crate) fn set_foreground(_app: &AppHandle, _foreground: bool) {}
