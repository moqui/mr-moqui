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

//! The role report's own parts (plans/archive/Sealed-Secrets.md §3.9 item 6).

use super::{env_secrets, key_files, KeyFile};

/// A scratch runtime directory under `target/`, removed when dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch")
            .join(format!("surface-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_report_names_each_key_file_on_disk_and_nothing_else() {
    let runtime = Scratch::new("keys");
    assert!(key_files(&runtime.0).is_empty());
    runtime.write("cert/erp.example/privkey.pem", "k");
    runtime.write("cert/erp.example/fullchain.pem", "c");
    runtime.write("cert/shop.example.key", "k");
    runtime.write("cert/shop.example.crt", "c");
    runtime.write("db/edge_member_key", "k");
    runtime.write("conf/qz-private-key.pem", "k");
    runtime.write("db/instance_id", "not a key");
    let found = key_files(&runtime.0);
    let expected = [
        ("cert/erp.example/privkey.pem", "TLS private key"),
        ("cert/shop.example.key", "TLS private key (an operator's)"),
        ("conf/qz-private-key.pem", "QZ Tray signing key"),
        ("db/edge_member_key", "edge link key of this cluster member"),
    ]
    .map(|(path, what)| KeyFile {
        path: path.to_string(),
        what,
    });
    assert_eq!(found, expected);
}

#[test]
fn the_report_names_the_secrets_in_runtime_env_never_their_values() {
    let runtime = Scratch::new("env");
    assert!(env_secrets(&runtime.0).is_empty());
    runtime.write(
        ".env",
        "moqui_conf__media_server__turn_server__auth_secret=sekrit-value\nmoqui_conf__instance__purpose=production\n",
    );
    let names = env_secrets(&runtime.0);
    assert_eq!(names, ["moqui_conf__media_server__turn_server__auth_secret"]);
    assert!(!format!("{names:?}").contains("sekrit-value"));
}
