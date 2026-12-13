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

//! The Tauri plugin build (plans/archive/Comms-Messaging2.md §2, the phone APK, shared with §3): no commands of its own (the
//! shell's `sim_*` are moqui-mobile's). For an Android target it copies Tauri's Android API into `android/.tauri` and
//! prints the crate's `android_library_path`, which moqui-mobile's tauri-build writes into the app's Gradle project as
//! a library the app depends on; a build without the feature runs no build script here, so the library is not in the
//! APK.

fn main() {
    tauri_plugin::Builder::new(&[])
        .android_path("android")
        .try_build()
        .expect("the sim-dialer plugin's build steps failed");
}
