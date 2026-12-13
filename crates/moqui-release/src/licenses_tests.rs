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

use super::*;
use crate::testutil::scratch;

#[test]
fn expressions_take_the_best_choice_and_the_worst_term() {
    assert_eq!(classify("MIT OR Apache-2.0"), Class::Permissive);
    assert_eq!(classify("MIT/Apache-2.0"), Class::Permissive);
    assert_eq!(classify("MPL-2.0 OR Apache-2.0"), Class::Permissive);
    assert_eq!(classify("MIT AND MPL-2.0"), Class::WeakCopyleft);
    assert_eq!(classify("LGPL-2.1-only"), Class::WeakCopyleft);
    assert_eq!(classify("(MIT OR Apache-2.0) AND GPL-3.0-only"), Class::StrongCopyleft);
    assert_eq!(classify("GPL-2.0-or-later OR MIT"), Class::Permissive);
    assert_eq!(
        classify("GPL-2.0-only WITH Classpath-exception-2.0"),
        Class::WeakCopyleft
    );
    assert_eq!(classify("Apache-2.0 WITH LLVM-exception"), Class::Permissive);
    assert_eq!(classify("AGPL-3.0"), Class::StrongCopyleft);
    assert_eq!(classify("SomethingElse"), Class::Unknown);
    assert_eq!(classify("MIT AND"), Class::Unknown);
    assert_eq!(classify("(MIT"), Class::Unknown);
    assert_eq!(classify(""), Class::Unknown);
    assert_eq!(classify("OFL-1.1 AND MIT"), Class::WeakCopyleft);
}

#[test]
fn cargo_deny_json_lines_become_diagnostics() {
    let stderr = r#"{"fields":{"code":"vulnerability","severity":"error","message":"Path traversal","advisory":{"id":"RUSTSEC-2026-0665"},"labels":[{"span":"lettre 0.11.24 registry+https://github.com/rust-lang/crates.io-index"}]},"type":"diagnostic"}
{"fields":{"code":"license-exception-not-encountered","severity":"warning","message":"license exception was not encountered","labels":[{"span":"colored"}]},"type":"diagnostic"}
not json
{"fields":{"advisories":{"errors":1}},"type":"summary"}"#;
    let found = diagnostics_of(stderr);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].subject, "lettre 0.11.24");
    assert_eq!(found[0].advisory.as_deref(), Some("RUSTSEC-2026-0665"));
    assert_eq!(found[1].severity, "warning");
    let result = DenyResult {
        ok: false,
        diagnostics: found,
    };
    assert_eq!(result.errors().count(), 1);
    assert_eq!(result.warnings().count(), 1);
}

#[test]
fn the_deny_policy_is_read_from_deny_toml() {
    let text = r#"
[advisories]
ignore = []

[licenses]
confidence-threshold = 0.8
allow = [
    "MIT",
    "Apache-2.0", # a comment
]
exceptions = [
    { allow = ["MPL-2.0"], crate = "cssparser" },
    # A comment between entries ...
    { allow = ["Apache-2.0 WITH LLVM-exception"], crate = "rustc_apfloat" },
]

[bans]
allow = ["ignored"]
"#;
    let (allow, exceptions) = deny_policy(text);
    assert_eq!(allow, ["MIT", "Apache-2.0"]);
    assert_eq!(
        exceptions,
        [
            ("cssparser".to_string(), vec!["MPL-2.0".to_string()]),
            (
                "rustc_apfloat".to_string(),
                vec!["Apache-2.0 WITH LLVM-exception".to_string()]
            )
        ]
    );
    let one_line = deny_policy("[licenses]\nallow = [\"MIT\", \"ISC\"]\n");
    assert_eq!(one_line.0, ["MIT", "ISC"]);
}

#[test]
fn metadata_packages_and_npm_manifests_are_read() {
    let json = r#"{"packages":[
        {"name":"a","version":"1.0.0","license":"MIT","license_file":null,"source":"registry+https://x","manifest_path":"/r/a/Cargo.toml"},
        {"name":"b","version":"2.0.0","license":null,"license_file":"LICENSE","source":null,"manifest_path":"/r/b/Cargo.toml"},
        {"name":"c","version":"3.0.0","license":"MIT","source":"git+https://y#abc","manifest_path":"/r/c/Cargo.toml"}
    ]}"#;
    let packages = packages_of(json).unwrap();
    assert_eq!(packages.len(), 3);
    assert_eq!(packages[1].license_text(), "file LICENSE");
    assert_eq!(packages[1].class(), Class::Unknown);
    assert_eq!(by_license(&packages)[0], ("MIT".to_string(), 2, Class::Permissive));

    let root = scratch("npm");
    let libs = root.join("runtime/components/base/webroot/libs");
    std::fs::create_dir_all(libs.join("node_modules/x")).unwrap();
    std::fs::write(libs.join("NOTICES.md"), "notices").unwrap();
    let sha: String = Sha256::digest(b"notices").iter().map(|b| format!("{b:02x}")).collect();
    let manifest = format!(
        r#"{{"libraries":[{{"id":"a","name":"A","npm":"a@1.0.0","version":"1.0.0","license":"MIT"}},
            {{"id":"license-texts","name":"License texts","license":"n/a"}},
            {{"id":"q","name":"Q","version":"2.3.0","license":"LGPL-2.1-only"}}],
           "notices":{{"path":"NOTICES.md","sha256":"{sha}"}}}}"#
    );
    std::fs::write(libs.join("MANIFEST.json"), manifest).unwrap();
    std::fs::write(libs.join("node_modules/x/MANIFEST.json"), "{\"libraries\":[]}").unwrap();
    let found = npm_manifests(&root);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].file, "runtime/components/base/webroot/libs/MANIFEST.json");
    let names: Vec<&str> = found[0].libraries.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["a@1.0.0", "Q"]);
    assert_eq!(found[0].notices_problem, None);
    std::fs::write(libs.join("NOTICES.md"), "changed").unwrap();
    assert!(npm_manifests(&root)[0]
        .notices_problem
        .as_deref()
        .unwrap()
        .contains("does not match"));
}
