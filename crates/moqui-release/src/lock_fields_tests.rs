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

//! A lock is private to the code that holds it (docs/security/proofs/V15-Secure-Coding-and-Architecture.md, v5.0.0-15.4.3): no
//! struct of a crate gives a mutex or a read-write lock to other crates as a public field, and none is a public static. Code
//! outside asks for what it needs by a function, so the order of locks is decided in one place. It does not prove that the
//! order is kept, and a lock seen only within its crate (`pub(crate)`) is allowed.

use std::path::{Path, PathBuf};

use regex::Regex;

/// Not of the server or a client: what tests read of a run, by file and field.
const FOR_TESTS: [(&str, &str); 4] = [
    ("crates/moqui-entity/src/testing.rs", "tape"),
    ("crates/moqui-entity/src/testing.rs", "LogSubscriber"),
    // ListenReport is pub(crate)
    ("crates/moqui-host/src/http.rs", "posts"),
    ("crates/moqui-ml/src/js/test_util.rs", "logs"),
];

/// The public locks of a source: a field or static by its name, a tuple struct's by the struct's.
fn public_locks(text: &str) -> Vec<String> {
    let lock = r"[^,;{}()=]*\b(?:Mutex|RwLock|FairMutex|ReentrantMutex)<";
    let named = Regex::new(&format!(r"(?m)^\s*pub\s+(?:static\s+)?(\w+)\s*:{lock}")).expect("a pattern");
    let tuple = Regex::new(&format!(r"\bstruct\s+(\w+)(?:<[^>]*>)?\s*\((?:[^;]*,)?\s*pub\s{lock}")).expect("a pattern");
    [named, tuple]
        .iter()
        .flat_map(|pattern| pattern.captures_iter(text).map(|found| found[1].to_string()))
        .collect()
}

#[test]
fn no_lock_is_a_public_field() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut walk: Vec<PathBuf> = vec![root.join("crates")];
    let (mut read, mut wrong, mut allowed) = (0, Vec::new(), 0);
    while let Some(dir) = walk.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten() {
            let path = entry.expect("a directory entry").path();
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
            if path.is_dir() {
                if !["target", "tests", "patches", "gen", "node_modules"].contains(&name.as_str()) {
                    walk.push(path);
                }
                continue;
            }
            if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "tests.rs" {
                continue;
            }
            let file = path
                .strip_prefix(&root)
                .expect("under the root")
                .to_string_lossy()
                .replace('\\', "/");
            read += 1;
            for field in public_locks(&std::fs::read_to_string(&path).expect("a source")) {
                if FOR_TESTS.contains(&(file.as_str(), field.as_str())) {
                    allowed += 1;
                } else {
                    wrong.push(format!("{file}: {field}"));
                }
            }
        }
    }
    assert!(read > 1000, "the sources were found: {read}");
    assert_eq!(allowed, FOR_TESTS.len(), "each exception is still there");
    assert!(
        wrong.is_empty(),
        "a public lock: make it private and give what needs it a function:\n{}",
        wrong.join("\n")
    );
}

/// The rule's control.
#[test]
fn a_public_lock_is_found() {
    let text = "pub struct A {\n    pub one: Mutex<u8>,\n    pub two:\n        Arc<std::sync::RwLock<Vec<u8>>>,\n    three: Mutex<u8>,\n    \
                pub(crate) four: Mutex<u8>,\n    pub five: u8,\n}\npub static SIX: Mutex<u8> = Mutex::new(0);\n\
                pub struct Seven(u8, pub Arc<Mutex<u8>>);\npub struct Eight(Mutex<u8>);\n";
    assert_eq!(public_locks(text), ["one", "two", "SIX", "Seven"]);
}
