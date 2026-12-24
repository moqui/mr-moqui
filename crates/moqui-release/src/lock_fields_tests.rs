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
//! struct of a crate gives a mutex or a read-write lock to other crates as a public field, alone or in a map or list of them,
//! none is a public static, and no public function returns one or its guard. Code outside asks for what it needs by a function,
//! so the order of locks is decided in one place. It does not prove that the order is kept, and a lock seen only within its
//! crate (`pub(crate)`) is allowed, as is a type of the crate's own that holds one privately.

use std::path::{Path, PathBuf};

use regex::Regex;

/// Allowed, by file and name.
const ALLOWED: [(&str, &str); 7] = [
    // what tests read of a run, or hold for the settings of the process
    ("crates/moqui-entity/src/testing.rs", "tape"),
    ("crates/moqui-entity/src/testing.rs", "LogSubscriber"),
    ("crates/moqui-ml/src/js/test_util.rs", "logs"),
    ("crates/moqui-core/src/user/session.rs", "cookie_property_lock"),
    ("crates/moqui-core/src/screen/pdf.rs", "pdf_test_lock"),
    // ListenReport is pub(crate)
    ("crates/moqui-host/src/http.rs", "posts"),
    // the client apps' list of accounts, which the desktop and mobile shells hold for one read or change; no code of the server
    ("crates/moqui-client/src/app.rs", "accounts"),
];

/// The parts of a list of types or parameters.
fn parts(list: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0_i32, 0);
    for (at, one) in list.char_indices() {
        match one {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&list[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    out.push(&list[start..]);
    out
}

/// The public locks of a source: a field, static or function by its name, a tuple struct's by the struct's. A function that
/// is given a lock and returns its guard (moqui-lib's `sync`) gives nobody a lock they had not.
fn public_locks(text: &str) -> Vec<String> {
    let pattern = |pattern: &str| Regex::new(pattern).expect("a pattern");
    let lock = pattern(r"\b(?:Mutex|RwLock|FairMutex|ReentrantMutex)<|\b(?:\w*MutexGuard|RwLock\w*Guard)\b");
    // a field's type ends with the comma that ends its line, or with its struct
    let named = pattern(r"(?m)^\s*pub\s+(?:static\s+)?(\w+)\s*:([^;{}=]*?)(?:,[ \t]*(?://.*)?$|=|\n\s*\})");
    let tuple = pattern(r"\bstruct\s+(\w+)(?:<[^>]*>)?\s*\(([^;]*)\)");
    let public = pattern(r"^\s*pub\s+[^(]");
    let function = pattern(
        r"\bpub\s+(?:async\s+|const\s+|unsafe\s+)*fn\s+(\w+)((?:[^{;\[]|\[[^\]]*\])*)->\s*((?:[^{;\[]|\[[^\]]*\])*)",
    );
    let fields = named
        .captures_iter(text)
        .filter(|found| lock.is_match(&found[2]))
        .map(|found| found[1].to_string());
    let tuples = tuple
        .captures_iter(text)
        .filter(|found| {
            parts(found.get(2).map_or("", |types| types.as_str()))
                .iter()
                .any(|part| public.is_match(part) && lock.is_match(part))
        })
        .map(|found| found[1].to_string());
    let functions = function
        .captures_iter(text)
        .filter(|found| lock.is_match(&found[3]) && !lock.is_match(&found[2]))
        .map(|found| found[1].to_string());
    fields.chain(tuples).chain(functions).collect()
}

#[test]
fn no_lock_is_public() {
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
                if ALLOWED.contains(&(file.as_str(), field.as_str())) {
                    allowed += 1;
                } else {
                    wrong.push(format!("{file}: {field}"));
                }
            }
        }
    }
    assert!(read > 1000, "the sources were found: {read}");
    assert_eq!(allowed, ALLOWED.len(), "each exception is still there");
    assert!(
        wrong.is_empty(),
        "a public lock: make it private and give what needs it a function:\n{}",
        wrong.join("\n")
    );
}

/// The rule's control.
#[test]
fn a_public_lock_is_found() {
    let text = "
pub struct A {
    pub one: Mutex<u8>,
    pub two:
        Arc<std::sync::RwLock<Vec<u8>>>,
    three: Mutex<u8>,
    pub(crate) four: Mutex<u8>,
    pub five: u8, // no Mutex<u8>
    /// The locks by name.
    pub map: HashMap<String, Arc<Mutex<u8>>>,
    six: HashMap<String, Mutex<u8>>,
}
pub static SIX: Mutex<u8> = Mutex::new(0);
pub struct Seven(u8, pub Arc<Mutex<u8>>);
pub struct Eight(Mutex<u8>);
pub struct Nine(pub HashMap<u8, Mutex<u8>>);
pub struct Ten(pub u8, HashMap<u8, Mutex<u8>>);
impl A {
    pub fn eleven(&self, key: [u8; 4]) -> &Mutex<u8> {
        &self.three
    }
    pub fn twelve(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, u8>, String> {
        lock(&self.three)
    }
    pub(crate) fn thirteen(&self) -> &Mutex<u8> {
        &self.three
    }
    pub fn fourteen(&self) -> Eight {
        let one: &Mutex<u8> = &self.three;
    }
}
pub fn fifteen<T>(one: &Mutex<T>) -> MutexGuard<'_, T> {
    lock(one)
}
";
    assert_eq!(
        public_locks(text),
        ["one", "two", "map", "SIX", "Seven", "Nine", "eleven", "twelve"]
    );
}
