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

//! The security proof of OWASP ASVS 5.0.0 v5.0.0-11.1.3 (docs/security/proofs/V11-Cryptography.md): every file of this
//! repository that encrypts, agrees on a key, signs, makes or checks a MAC, derives a key, handles a certificate's key,
//! hashes or takes random bytes is found by what it calls, in Rust, in the scripts and XML actions of the framework's
//! components and in the Android code, and is in docs/security/Crypto-Inventory.md with those kinds of call. A new file, or
//! a new kind of call in a listed one, fails until it is listed; so does a row of what is no longer there. One that
//! protects something says what for.
//!
//! It reads the calls by name, so it does not see a primitive written by hand (moqui-host's
//! `cryptography_comes_from_the_validated_libraries_and_none_is_home_made` looks for those), nor a crate a `Cargo.toml` renames or a
//! function another file gives a name of its own, nor one a library runs on its own (TLS, SSH, DTLS: `deny.toml` holds those to the libraries allowed), nor whether a use is right. The applications'
//! repositories are not read. `UPDATE_GOLDEN=1 cargo test -p moqui-release crypto_inventory` writes the kinds and the list
//! of digests and random values again; the reason of a new row is written by hand.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use regex::Regex;

const INVENTORY: &str = "docs/security/Crypto-Inventory.md";
const PROTECTS: &str = "## What protects something";
const OTHERS: &str = "## Digests and random values";
/// The kinds of call, in the order a row names them. The last two alone protect nothing.
const KINDS: [&str; 8] = [
    "encrypt",
    "agree",
    "sign",
    "mac",
    "derive",
    "certificate",
    "hash",
    "random",
];

const RUST: [(&str, &str); 8] = [
    (
        "encrypt",
        r"\b(aes|aes_gcm|cbc|ctr|cfb8|des|chacha20|chacha20poly1305)::|\bAes(128|256)\w*\b|\baws_lc_rs::(aead|cipher)\b|\baws_lc_rs::\{[^;]*\b(aead|cipher)\b|\baead::(seal|open|\w*Key\b)|\bhpke::|\bage::(encrypt|decrypt|seal|open|Enc|Dec)\w*",
    ),
    (
        "agree",
        r"\b(x25519|x25519_dalek|ml_kem|x_wing)::|\baws_lc_rs::agreement\b|\baws_lc_rs::\{[^;]*\bagreement\b|\becdh::",
    ),
    (
        "sign",
        r"\baws_lc_rs::signature\b|\baws_lc_rs::\{[^;]*\bsignature\b|\bsignature::(Ed|EC|RSA|Unparsed)|\brsa::|\becdsa::|\bed25519(_dalek)?::|\bmoqui_vault::sign\b|\bsign::(sign|verify)|\bsigner::",
    ),
    ("mac", r"\bhmac::|\bHmac(<|::<)|\bhmac_\w+\(|\bsiphasher::"),
    (
        "derive",
        r"\b(hkdf|pbkdf2|argon2|kdf)::|\bHkdf\b|\bpbkdf2_\w+|\bArgon2\b",
    ),
    ("certificate", r"\brcgen::|\baws_lc_rs::default_provider\b"),
    (
        "hash",
        r"\b(sha1|sha2|sha3|md5|md_5|blake2|blake3)::|\bSha(1|224|256|384|512)\b|\bMd5\b|\baws_lc_rs::digest\b|\baws_lc_rs::\{[^;]*\bdigest\b|\bdigest::(digest|SHA)|\bsha(1|256|512)_?\w*\(",
    ),
    (
        "random",
        r"\bgetrandom::|\bOsRng\b|\brand::|\brand_core::|\bSystemRandom\b",
    ),
];
const SCRIPT: [(&str, &str); 6] = [
    (
        "encrypt",
        r"\bsubtle\s*\.\s*(encrypt|decrypt|wrapKey|unwrapKey|generateKey|importKey)|\baead(Encrypt|Decrypt)\(|\bsdk\.(EncryptedAttachment|Attachment)|\bOlmMachine\.\w",
    ),
    ("sign", r"\bsubtle\s*\.\s*(sign|verify)|\bserverGrant\(|\bmakeGrant\("),
    ("mac", r"\.hmac\(|\bhmac\w*\(|\bsecretCodeHash\("),
    (
        "derive",
        r"\bsubtle\s*\.\s*(deriveKey|deriveBits)|\.(hashPassword|passwordsMatch|printedCodeHashes|matchSingleUseCode)\(",
    ),
    (
        "hash",
        r"\bsubtle\s*\.\s*digest|\.singleUseCodeHash\(|\.digest(Text|Bytes)?\(|\bsha(1|256|512)\w*\(",
    ),
    (
        "random",
        r"\bgetRandomValues\b|\brandomUUID\b|\.(getRandomString|randomString|randomCode|totpSecret)\(",
    ),
];
const ANDROID: [(&str, &str); 6] = [
    (
        "encrypt",
        r"\bCipher\.getInstance|\bKeyGenerator\.getInstance|\bKeyGenParameterSpec\b",
    ),
    ("sign", r"\bSignature\.getInstance|\bKeyPairGenerator\.getInstance"),
    ("mac", r"\bMac\.getInstance"),
    ("derive", r"\bSecretKeyFactory\b"),
    ("hash", r"\bMessageDigest\.getInstance"),
    ("random", r"\bSecureRandom\b|\bUUID\.randomUUID"),
];

fn compiled(patterns: &[(&'static str, &str)]) -> Vec<(&'static str, Regex)> {
    patterns
        .iter()
        .map(|(kind, pattern)| (*kind, Regex::new(pattern).expect("a kind's pattern")))
        .collect()
}

/// `text` with the names it gives a crate (`use aes_gcm as gcm;`) or the browser's `crypto.subtle` (`const c = crypto.subtle`)
/// replaced by their own, so a call by another name is read as what it is.
fn by_their_names(text: &str, renames: &Regex, script: bool) -> String {
    let mut out = text.to_string();
    for found in renames.captures_iter(text) {
        let mut names = found.iter().skip(1).flatten().map(|name| name.as_str());
        let (of, name) = match (names.next(), names.next()) {
            (Some(of), Some(name)) => (of, name),
            (Some(name), None) => ("subtle", name),
            _ => continue,
        };
        if of == name || name == "_" {
            continue;
        }
        let (used, own) = if script {
            (format!(r"\b{name}(?:\(\))?\s*\."), format!("{of}."))
        } else {
            (format!(r"\b{name}::"), format!("{of}::"))
        };
        let used = Regex::new(&used).expect("a name's pattern");
        out = used.replace_all(&out, own.as_str()).to_string();
    }
    out
}

/// Directories whose files are not the shipped code: tests and their data, documents and plans, what others wrote (the
/// vendored patches, the browser's libraries), builds.
const SKIPPED_DIRS: [&str; 18] = [
    "test",
    "tests",
    "benches",
    "testdata",
    "examples",
    "patches",
    "libs",
    "libs-src",
    "node_modules",
    "target",
    "plan",
    "plans",
    "docs",
    "hemp",
    "generated",
    "addon",
    ".git",
    ".gradle",
];

fn skipped_file(name: &str) -> bool {
    let rust_test = ["_tests.rs", "_test.rs"].iter().any(|end| name.ends_with(end))
        || ["tests.rs", "testing.rs", "testnet.rs", "testutil.rs"].contains(&name);
    // the desktop's precompiled screens and the shell's precompiled templates are made from files that are read
    rust_test
        || name.ends_with(".test.js")
        || name.contains(".min.")
        || name == "bundled-screens.js"
        || name.ends_with(".qvt.render.js")
}

/// The kinds of call of each file under `root`'s crates and framework components, by its path; files with none are left out.
fn found(root: &Path) -> BTreeMap<String, Vec<&'static str>> {
    let (rust, script, android) = (compiled(&RUST), compiled(&SCRIPT), compiled(&ANDROID));
    let html_comment = Regex::new(r"(?s)<!--.*?-->").expect("a pattern");
    // a line comment starts its line or follows a space, so a URL's // stays
    let comment = Regex::new(r"(?s)(?m:(^|\s)//[^\n]*)|(^|\s)/\*.*?\*/").expect("a pattern");
    let crate_as =
        Regex::new(r"\b(?:use\s+(?:::)?|extern\s+crate\s+)(\w+)(?:::\{\s*self)?\s+as\s+(\w+)").expect("a pattern");
    let subtle_as =
        Regex::new(r"(?m)\b(?:const|let|var)\s+(\w+)\s*=[^;\n]*\bsubtle\s*(?:[;,)]|$)|\bsubtle\s*:\s*(\w+)")
            .expect("a pattern");
    let mut out = BTreeMap::new();
    let mut walk: Vec<PathBuf> = vec![root.join("crates"), root.join("runtime/components")];
    while let Some(dir) = walk.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten() {
            let path = entry.expect("a directory entry").path();
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
            if path.is_dir() {
                let built = name == "build" && path.components().any(|part| part.as_os_str() == "android");
                if !built && !SKIPPED_DIRS.contains(&name.as_str()) {
                    walk.push(path);
                }
                continue;
            }
            let patterns = match path.extension().and_then(|end| end.to_str()) {
                Some("rs") => &rust,
                Some("js" | "mjs" | "qvue" | "xml" | "qvt" | "html") => &script,
                Some("kt" | "java") => &android,
                _ => continue,
            };
            if skipped_file(&name) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let text = html_comment.replace_all(&text, "");
            let text = comment.replace_all(&text, " ");
            let text = match path.extension().and_then(|end| end.to_str()) {
                Some("rs") => by_their_names(&text, &crate_as, false),
                Some("kt" | "java") => text.to_string(),
                _ => by_their_names(&text, &subtle_as, true),
            };
            let kinds: Vec<&'static str> = KINDS
                .into_iter()
                .filter(|kind| {
                    patterns
                        .iter()
                        .any(|(of, pattern)| of == kind && pattern.is_match(&text))
                })
                .collect();
            if !kinds.is_empty() {
                let file = path
                    .strip_prefix(root)
                    .expect("under the root")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(file, kinds);
            }
        }
    }
    out
}

fn protects(kinds: &[&str]) -> bool {
    kinds.iter().any(|kind| !["hash", "random"].contains(kind))
}

/// The rows of the inventory: a file's kinds, and what for ("" for a digest or random value alone).
fn listed(text: &str) -> BTreeMap<String, (Vec<String>, String)> {
    let mut out = BTreeMap::new();
    let (first, others) = text.split_once(OTHERS).expect("the inventory's second part");
    let first = first.split_once(PROTECTS).expect("the inventory's first part").1;
    for line in first.lines().filter(|line| line.starts_with("| `")) {
        let cells: Vec<&str> = line.trim_matches('|').split(" | ").map(str::trim).collect();
        let [file, kinds, what] = cells.as_slice() else {
            panic!("a row of three cells: {line}");
        };
        let kinds = kinds.split(", ").map(str::to_string).collect();
        out.insert(
            file.trim_matches('`').to_string(),
            (kinds, what.trim_end_matches('|').trim().to_string()),
        );
    }
    for line in others.lines().filter(|line| line.starts_with("- `")) {
        let (dir, files) = line[3..].split_once("`: ").expect("a directory and its files");
        for file in files.split("; ") {
            let (name, kinds) = file
                .trim_start_matches('`')
                .split_once("` ")
                .expect("a file and its kinds");
            let kinds = kinds.split(", ").map(str::to_string).collect();
            out.insert(format!("{dir}/{name}"), (kinds, String::new()));
        }
    }
    out
}

/// The inventory with the kinds as found, the reasons as they were.
fn written(text: &str, found: &BTreeMap<String, Vec<&'static str>>) -> String {
    let reasons = listed(text);
    let head = text.split_once(PROTECTS).expect("the inventory's first part").0;
    let mut out = format!("{head}{PROTECTS}\n\n| File | Calls | What for |\n| --- | --- | --- |\n");
    for (file, kinds) in found.iter().filter(|(_, kinds)| protects(kinds)) {
        let what = reasons.get(file).map_or("", |(_, what)| what.as_str());
        out.push_str(&format!("| `{file}` | {} | {what} |\n", kinds.join(", ")));
    }
    out.push_str(&format!("\n{OTHERS}\n\n"));
    let intro = text
        .split_once(OTHERS)
        .map_or("", |(_, rest)| rest.split_once("\n- `").map_or("", |(intro, _)| intro));
    out.push_str(&format!("{}\n\n", intro.trim()));
    let mut dirs: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (file, kinds) in found.iter().filter(|(_, kinds)| !protects(kinds)) {
        let (dir, name) = file.rsplit_once('/').expect("a file in a directory");
        dirs.entry(dir)
            .or_default()
            .push(format!("`{name}` {}", kinds.join(", ")));
    }
    for (dir, files) in dirs {
        out.push_str(&format!("- `{dir}`: {}\n", files.join("; ")));
    }
    out
}

#[test]
fn every_use_of_cryptography_is_in_the_inventory() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let found = found(&root);
    // the control: each language's files were found
    for known in [
        "crates/moqui-vault/src/aead.rs",
        "crates/moqui-mobile/gen/android/app/src/main/java/org/moqui/mobile/KeyVault.kt",
        "runtime/components/base/webroot/screen/webroot/js/MoquiLib.js",
        "runtime/components/base/framework/service/org/moqui/impl/UserServices.xml",
    ] {
        assert!(found.contains_key(known), "{known} was not found to use cryptography");
    }
    let path = root.join(INVENTORY);
    let mut text = std::fs::read_to_string(&path).expect("the inventory");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        text = written(&text, &found);
        std::fs::write(&path, &text).expect("the inventory is written");
    }
    let listed = listed(&text);
    let mut wrong = Vec::new();
    for (file, kinds) in &found {
        match listed.get(file) {
            None => wrong.push(format!("{file} is not listed: {}", kinds.join(", "))),
            Some((held, _)) if held != kinds => {
                wrong.push(format!(
                    "{file} is listed with {}, and calls {}",
                    held.join(", "),
                    kinds.join(", ")
                ));
            }
            Some((_, what)) if protects(kinds) && what.is_empty() => {
                wrong.push(format!("{file} does not say what for"))
            }
            Some(_) => {}
        }
    }
    wrong.extend(
        listed
            .keys()
            .filter(|file| !found.contains_key(*file))
            .map(|file| format!("{file} is listed, and calls nothing")),
    );
    assert!(
        wrong.is_empty(),
        "{INVENTORY} is not what the code calls. Read each use, then list it (UPDATE_GOLDEN=1 cargo test -p moqui-release \
         crypto_inventory, write what a new row is for, and put back the rows of hash or random alone that it took from the \
         first table):\n{}",
        wrong.join("\n")
    );
}

/// The control of the rule: a file that starts to encrypt is found, by each language's names, and a comment is not a call.
#[test]
fn a_new_use_is_found() {
    let dir = std::env::temp_dir().join(format!("moqui-crypto-inventory-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let write = |file: &str, text: &str| {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
        std::fs::write(path, text).expect("a file");
    };
    write(
        "crates/a/src/lib.rs",
        "fn f() { let c = aes_gcm::Aes256Gcm::new(k); let m = Hmac::<Sha256>::new(k); }",
    );
    write(
        "crates/a/src/said.rs",
        "// aes_gcm::Aes256Gcm\n/* sha2::Sha256 */\nfn f() {}",
    );
    write("crates/a/src/lib_tests.rs", "use sha2::Sha256;");
    // by the module a group names, and by a name of the file's own
    write(
        "crates/a/src/group.rs",
        "use aws_lc_rs::{aead, digest};\nfn f() { aead::LessSafeKey::new(k); }",
    );
    write(
        "crates/a/src/key.rs",
        "use super::group::aead;\nfn f() { aead::LessSafeKey::new(k); }",
    );
    write(
        "crates/a/src/named.rs",
        "use aes_gcm as gcm;\nuse sha2 as s;\nfn f() { gcm::Aes::new(k); s::digest(b); }",
    );
    write(
        "crates/a/src/other.rs",
        "use serde_json as s;\nfn f() { s::digest(b); }",
    );
    write(
        "runtime/components/base/x/service/X.xml",
        "<script>const h = ec.resource.digestText(t)</script><!-- subtle.sign -->",
    );
    write(
        "runtime/components/base/x/screen/x.js",
        "await crypto.subtle\n    .deriveBits(a, b, 256); // https://x",
    );
    write(
        "runtime/components/base/x/test/x.js",
        "crypto.subtle.digest('SHA-256', b)",
    );
    write(
        "runtime/components/base/x/screen/named.js",
        "const c = window.crypto && window.crypto.subtle;\nawait c.encrypt(a, k, b);",
    );
    write(
        "runtime/components/base/x/screen/taken.js",
        "const { subtle: s } = crypto; s.sign(a, k, b); const t = () => crypto.subtle; t().digest(a, b)",
    );
    write(
        "runtime/components/base/x/screen/unlike.js",
        "const c = pen.color; c.encrypt(a)",
    );
    let found = found(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    let kinds: Vec<(&str, String)> = found
        .iter()
        .map(|(file, kinds)| (file.as_str(), kinds.join(" ")))
        .collect();
    assert_eq!(
        kinds,
        [
            ("crates/a/src/group.rs", "encrypt hash".to_string()),
            ("crates/a/src/key.rs", "encrypt".to_string()),
            ("crates/a/src/lib.rs", "encrypt mac hash".to_string()),
            ("crates/a/src/named.rs", "encrypt hash".to_string()),
            ("runtime/components/base/x/screen/named.js", "encrypt".to_string()),
            ("runtime/components/base/x/screen/taken.js", "sign hash".to_string()),
            ("runtime/components/base/x/screen/x.js", "derive".to_string()),
            ("runtime/components/base/x/service/X.xml", "hash".to_string()),
        ]
    );
}
