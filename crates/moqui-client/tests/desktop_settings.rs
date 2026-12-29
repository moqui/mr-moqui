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

//! Static checks of the desktop app's settings, the proofs of OWASP MASVS v2.1.0 controls of its rows
//! (docs/security/proofs/clients/README.md), as `android_settings.rs` has the mobile app's. The app
//! (`crates/moqui-desktop`) is outside the workspace and builds with CEF, so its configuration is read here by path, and
//! `./moq test-framework` checks it on every push.

use std::path::Path;

/// The security proof of OWASP MASVS v2.1.0 MASVS-CODE-1, static, of the desktop app's part: the macOS app says it needs
/// macOS 13.0 (`LSMinimumSystemVersion`), as the CEF framework in it does (its `minos`), so an older macOS says so and
/// does not open an app whose browser engine cannot load. Without the setting Tauri writes 10.13.
#[test]
fn the_macos_app_asks_for_the_macos_its_browser_engine_needs() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../moqui-desktop/tauri.conf.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let conf: serde_json::Value = serde_json::from_str(&text).unwrap();
    let least = conf["bundle"]["macOS"]["minimumSystemVersion"]
        .as_str()
        .expect("bundle.macOS.minimumSystemVersion");
    let major: u32 = least.split('.').next().unwrap().parse().unwrap();
    assert!(major >= 13, "macOS {least} is under what CEF needs, 13.0");
}
