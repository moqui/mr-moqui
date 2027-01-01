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

//! Static checks of the Android app's settings that this crate's traffic and the app's WebView rely on, the proofs of
//! OWASP MASVS v2.1.0 controls of a Configuration status (docs/security/proofs/clients/README.md). The app
//! (`crates/moqui-mobile`) is outside the workspace, so its files are read here by path from the repository root, and
//! `cargo test --workspace` (`./moq test-framework`) checks them on every push: this crate is the one workspace member
//! the app carries, and on Android its requests are checked by the platform's trust manager, whose trust anchors these
//! settings decide. The checks after the proofs hold the app's fixes of the security review's findings, each by its
//! register id (`SEC-CLI-*`, plans/archive/Security-Review-Low.md).

use std::path::{Path, PathBuf};

/// The repository's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The app's Gradle project.
fn android() -> PathBuf {
    root().join("crates/moqui-mobile/gen/android")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// The source sets of the app module (`app/src/<name>`), with their names, but for the unit and device tests'.
fn source_sets() -> Vec<(String, PathBuf)> {
    let mut sets: Vec<(String, PathBuf)> = std::fs::read_dir(android().join("app/src"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), path))
        .filter(|(name, _)| name != "test" && name != "androidTest")
        .collect();
    sets.sort();
    assert!(sets.iter().any(|(name, _)| name == "main"), "{sets:?}");
    sets
}

/// The phone APK's plugin crates (`crates/tauri-plugin-*`, plans/archive/Comms-Messaging2.md §2): each has an Android library
/// (`android/`) of its own package, merged into the APK only with its feature, and keep rules of its own
/// (`android/consumer-rules.pro`).
fn plugin_crates() -> Vec<PathBuf> {
    let mut crates: Vec<PathBuf> = std::fs::read_dir(root().join("crates"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("tauri-plugin-"))
        })
        .collect();
    crates.sort();
    for wanted in ["tauri-plugin-sim-dialer", "tauri-plugin-sim-sms"] {
        assert!(crates.iter().any(|path| path.ends_with(wanted)), "{wanted}: {crates:?}");
    }
    crates
}

/// The Kotlin package of a plugin crate's Android library (`tauri-plugin-sim-sms` → `org.moqui.simsms`).
fn plugin_package(plugin: &Path) -> String {
    let name = plugin.file_name().unwrap().to_string_lossy();
    format!(
        "org.moqui.{}",
        name.trim_start_matches("tauri-plugin-").replace('-', "")
    )
}

/// The source sets of the plugin libraries (`crates/tauri-plugin-*/android/src/<name>`), named `<crate>/<name>`, but for
/// the unit and device tests'.
fn plugin_sets() -> Vec<(String, PathBuf)> {
    let mut sets = Vec::new();
    for plugin in plugin_crates() {
        let crate_name = plugin.file_name().unwrap().to_string_lossy().into_owned();
        let Ok(entries) = std::fs::read_dir(plugin.join("android/src")) else {
            continue;
        };
        for path in entries.map(|entry| entry.unwrap().path()).filter(|path| path.is_dir()) {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name != "test" && name != "androidTest" {
                sets.push((format!("{crate_name}/{name}"), path));
            }
        }
    }
    sets.sort();
    assert!(sets.len() >= 2, "each plugin's main: {sets:?}");
    sets
}

/// Every source set an APK may merge: the app's ([`source_sets`]) and the plugin libraries' ([`plugin_sets`]).
fn every_set() -> Vec<(String, PathBuf)> {
    let mut sets = source_sets();
    sets.extend(plugin_sets());
    sets
}

/// The files under `dir` (recursively) whose name `wanted` takes, but in what a build leaves there: `build`, and `.tauri`,
/// where Tauri puts its own library beside a plugin.
fn files_under(dir: &Path, wanted: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "build" && name != ".tauri" {
                found.extend(files_under(&path, wanted));
            }
        } else if wanted(&name) {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// `text` with its comments blanked (`code`), and with its string and character literals' contents blanked too
/// (`bare`), each byte for a byte so offsets agree, for Kotlin and Rust: `//`, `/* */`, `"..."`, `"""..."""`,
/// `r#"..."#` and `'x'` (a Rust lifetime is left as code).
struct Lexed {
    code: String,
    bare: String,
}

fn lex(text: &str) -> Lexed {
    let bytes = text.as_bytes();
    let mut code = bytes.to_vec();
    let mut bare = bytes.to_vec();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for byte in &mut out[from..to] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    let find = |from: usize, end: &[u8]| {
        bytes[from..]
            .windows(end.len())
            .position(|window| window == end)
            .map_or(bytes.len(), |at| from + at)
    };
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if rest.starts_with(b"//") {
            let end = find(at, b"\n");
            blank(&mut code, at, end);
            blank(&mut bare, at, end);
            at = end;
        } else if rest.starts_with(b"/*") {
            let end = (find(at + 2, b"*/") + 2).min(bytes.len());
            blank(&mut code, at, end);
            blank(&mut bare, at, end);
            at = end;
        } else if rest.starts_with(b"\"\"\"") {
            let end = find(at + 3, b"\"\"\"");
            blank(&mut bare, at + 3, end);
            at = (end + 3).min(bytes.len());
        } else if rest[0] == b'r' && (rest.starts_with(b"r\"") || rest.starts_with(b"r#")) {
            let hashes = rest[1..].iter().take_while(|byte| **byte == b'#').count();
            if rest.get(1 + hashes) == Some(&b'"') {
                let mut close = vec![b'"'];
                close.resize(1 + hashes, b'#');
                let start = at + 2 + hashes;
                let end = find(start, &close);
                blank(&mut bare, start, end);
                at = (end + close.len()).min(bytes.len());
            } else {
                at += 1;
            }
        } else if rest[0] == b'"' {
            let mut end = at + 1;
            while end < bytes.len() && bytes[end] != b'"' {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            let end = end.min(bytes.len());
            blank(&mut bare, at + 1, end);
            at = end + 1;
        } else if rest[0] == b'\'' {
            // 'x' or '\x...': a character literal; else a Rust lifetime
            let end = if rest.get(1) == Some(&b'\\') {
                bytes[at + 2..]
                    .iter()
                    .position(|byte| *byte == b'\'')
                    .map(|to| at + 2 + to)
            } else {
                let width = text[at + 1..].chars().next().map_or(1, char::len_utf8);
                (bytes.get(at + 1 + width) == Some(&b'\'')).then_some(at + 1 + width)
            };
            match end {
                Some(end) => {
                    blank(&mut bare, at + 1, end);
                    at = end + 1;
                }
                None => at += 1,
            }
        } else {
            at += 1;
        }
    }
    Lexed {
        code: String::from_utf8(code).unwrap(),
        bare: String::from_utf8(bare).unwrap(),
    }
}

/// The name of the innermost block (`name {`) around `offset` in `lexed`, as written (`getByName("debug")`), or empty at
/// the top level.
fn block_of(lexed: &Lexed, offset: usize) -> String {
    let mut depth = 0;
    for (at, byte) in lexed.bare.as_bytes()[..offset].iter().enumerate().rev() {
        match byte {
            b'}' => depth += 1,
            b'{' if depth == 0 => {
                let line = lexed.code[..at]
                    .rfind(['\n', '{', '}', ';'])
                    .map_or(0, |start| start + 1);
                return lexed.code[line..at].trim().to_string();
            }
            b'{' => depth -= 1,
            _ => {}
        }
    }
    String::new()
}

/// The innermost block (`{ ... }`) of `lexed` around `offset`: the offsets of its `{` and its `}` (the text's end when it
/// is not closed); none at the top level.
fn block_around(lexed: &Lexed, offset: usize) -> Option<(usize, usize)> {
    let bare = lexed.bare.as_bytes();
    let mut depth = 0;
    let mut open = None;
    for at in (0..offset.min(bare.len())).rev() {
        match bare[at] {
            b'}' => depth += 1,
            b'{' if depth == 0 => {
                open = Some(at);
                break;
            }
            b'{' => depth -= 1,
            _ => {}
        }
    }
    let open = open?;
    let mut depth = 0;
    for (at, byte) in bare.iter().enumerate().skip(open + 1) {
        match byte {
            b'{' => depth += 1,
            b'}' if depth == 0 => return Some((open, at)),
            b'}' => depth -= 1,
            _ => {}
        }
    }
    Some((open, bare.len()))
}

/// The body, as code, of the first block whose header has `header` (`fun onCreate(`, `init {`).
fn body_of<'a>(lexed: &'a Lexed, header: &str) -> Option<&'a str> {
    let at = lexed.code.find(header)?;
    let open = at + lexed.bare[at..].find('{')?;
    let (_, close) = block_around(lexed, open + 1)?;
    Some(&lexed.code[open + 1..close])
}

/// The braces of the function (`fun name(...) {`) around `offset` in `lexed`: the first enclosing block whose header,
/// from the statement before it, has `fun `.
fn function_around(lexed: &Lexed, offset: usize) -> Option<(usize, usize)> {
    let mut at = offset;
    loop {
        let (open, close) = block_around(lexed, at)?;
        let start = lexed.bare[..open].rfind([';', '{', '}']).map_or(0, |start| start + 1);
        if lexed.code[start..open].contains("fun ") {
            return Some((open, close));
        }
        at = open;
    }
}

/// The start tags of the elements `name` (`meta-data`) in `xml`, without their `<name` and `>`.
fn start_tags<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}");
    let mut tags = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find(&open) {
        rest = &rest[at + open.len()..];
        // `<activity`, not `<activity-alias`
        if !rest.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            continue;
        }
        let end = rest.find('>').unwrap_or(rest.len());
        tags.push(&rest[..end]);
        rest = &rest[end..];
    }
    tags
}

/// `xml` less its elements `name`, each from its start tag to its end tag (or the empty element).
fn without_elements(xml: &str, name: &str) -> String {
    let (open, close) = (format!("<{name}"), format!("</{name}>"));
    let mut out = String::new();
    let mut rest = xml;
    while let Some(at) = rest.find(&open) {
        let after = &rest[at + open.len()..];
        if !after.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            out.push_str(&rest[..at + open.len()]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..at]);
        let tag = after.find('>').map_or(after.len(), |end| end + 1);
        rest = if after[..tag].ends_with("/>") {
            &after[tag..]
        } else {
            after.find(&close).map_or("", |end| &after[end + close.len()..])
        };
    }
    out.push_str(rest);
    out
}

/// The `android:name` and `android:value` of each `<meta-data>` in `xml`.
fn meta_data(xml: &str) -> Vec<(String, String)> {
    start_tags(xml, "meta-data")
        .into_iter()
        .map(|tag| {
            let first = |name: &str| attribute_values(tag, name).into_iter().next().unwrap_or_default();
            (first("android:name"), first("android:value"))
        })
        .collect()
}

/// `text` with its XML comments blanked.
fn without_xml_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("<!--") {
        out.push_str(before);
        rest = after.split_once("-->").map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out
}

/// The values of the attribute `name` (`android:usesCleartextTraffic`) wherever it is set in `xml`.
fn attribute_values(xml: &str, name: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find(name) {
        rest = &rest[at + name.len()..];
        let after = rest.trim_start();
        let Some(after) = after.strip_prefix('=') else { continue };
        let after = after.trim_start();
        let Some(quote) = after.chars().next().filter(|quote| *quote == '"' || *quote == '\'') else {
            continue;
        };
        let value = after[1..].split(quote).next().unwrap_or_default();
        values.push(value.to_string());
    }
    values
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-NETWORK-1 (docs/security/proofs/clients/README.md), static, of the
/// mobile app's Configuration row: no build but the `debug` build type lets the WebView's own loads go in clear text.
/// The application's `android:usesCleartextTraffic` is the manifest placeholder (or `false`), which the Gradle build
/// sets `false` in `defaultConfig` and `true` only in the `debug` build type; no other build type, flavor or source
/// set's manifest that a release build merges (`fcm`, the git-ignored `tauri.build.gradle.kts` when present) turns it
/// on. The client's own requests and sockets refuse clear text by `base_url` (`plain_http_is_for_this_machine_only`).
#[test]
fn only_the_debug_build_lets_the_android_apps_webview_load_clear_text() {
    let manifest = without_xml_comments(&read(&android().join("app/src/main/AndroidManifest.xml")));
    let application = manifest
        .split_once("<application")
        .and_then(|(_, rest)| rest.split_once('>'))
        .map(|(tag, _)| tag)
        .expect("the main manifest's application element");
    let set = attribute_values(application, "android:usesCleartextTraffic");
    assert!(
        set == ["${usesCleartextTraffic}"] || set == ["false"],
        "the application's usesCleartextTraffic: {set:?}"
    );
    assert_eq!(
        attribute_values(&manifest, "android:usesCleartextTraffic").len(),
        1,
        "set once, on the application"
    );
    for (name, dir) in every_set() {
        let path = dir.join("AndroidManifest.xml");
        if name == "main" || name == "debug" || !path.exists() {
            continue;
        }
        let values = attribute_values(&without_xml_comments(&read(&path)), "android:usesCleartextTraffic");
        assert!(
            values.iter().all(|value| value == "false"),
            "{}: {values:?}",
            path.display()
        );
    }

    let gradle_path = android().join("app/build.gradle.kts");
    let gradle = lex(&read(&gradle_path));
    let placeholder = "manifestPlaceholders[\"usesCleartextTraffic\"]";
    let mut by_block = Vec::new();
    for (at, _) in gradle.code.match_indices("usesCleartextTraffic") {
        let start = at.saturating_sub("manifestPlaceholders[\"".len());
        assert!(
            gradle.code[start..].starts_with(placeholder),
            "usesCleartextTraffic set some other way at byte {at} of {}",
            gradle_path.display()
        );
        let value = gradle.code[start + placeholder.len()..]
            .trim_start()
            .strip_prefix('=')
            .and_then(|rest| rest.trim_start().strip_prefix('"'))
            .and_then(|rest| rest.split_once('"'))
            .map(|(value, _)| value.to_string())
            .unwrap_or_else(|| panic!("the placeholder at byte {at} is not set to a string"));
        by_block.push((block_of(&gradle, at), value));
    }
    assert!(
        by_block.contains(&("defaultConfig".to_string(), "false".to_string())),
        "defaultConfig sets it false: {by_block:?}"
    );
    for (block, value) in &by_block {
        assert!(
            value == "false" || block == "getByName(\"debug\")",
            "{block} sets usesCleartextTraffic to {value}"
        );
    }
    let generated = android().join("app/tauri.build.gradle.kts");
    if generated.exists() {
        assert!(!lex(&read(&generated)).code.contains("usesCleartextTraffic"));
    }
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-NETWORK-1 (docs/security/proofs/clients/README.md), static, of what
/// the mobile app's Configuration row takes from the platform: the WebView and the trust manager rustls-platform-verifier
/// asks (this crate's requests and sockets on Android) trust the system's authorities only. That is Android's default
/// configuration for an app that targets API 24 or later, so `targetSdk` is at least 24, and no network security
/// configuration of a source set a release build merges trusts the user's authorities (`<certificates src="user">`) or
/// permits clear text; a manifest's `android:networkSecurityConfig` names one of them. Today there is none.
#[test]
fn the_android_app_trusts_no_user_authority_and_permits_no_clear_text_by_its_network_configuration() {
    let gradle = lex(&read(&android().join("app/build.gradle.kts")));
    let target = gradle
        .code
        .match_indices("targetSdk")
        .filter_map(|(at, _)| {
            let value = gradle.code[at + "targetSdk".len()..].trim_start().strip_prefix('=')?;
            Some((
                at,
                value
                    .trim_start()
                    .split(|c: char| !c.is_ascii_digit())
                    .next()?
                    .parse::<u32>()
                    .ok()?,
            ))
        })
        .collect::<Vec<_>>();
    assert_eq!(target.len(), 1, "one targetSdk: {target:?}");
    assert_eq!(block_of(&gradle, target[0].0), "defaultConfig");
    assert!(
        target[0].1 >= 24,
        "targetSdk {} trusts the user's authorities by default",
        target[0].1
    );

    // the app's and the phone APK's plugin libraries'
    let released: Vec<PathBuf> = every_set()
        .into_iter()
        .filter(|(name, _)| name != "debug" && !name.ends_with("/debug"))
        .map(|(_, dir)| dir)
        .collect();
    let mut configs = Vec::new();
    for dir in &released {
        for path in files_under(&dir.join("res"), &|file| file.ends_with(".xml")) {
            let xml = without_xml_comments(&read(&path));
            if !xml.contains("<network-security-config") {
                continue;
            }
            for (attribute, refused) in [("src", "user"), ("cleartextTrafficPermitted", "true")] {
                assert!(
                    !attribute_values(&xml, attribute).iter().any(|value| value == refused),
                    "{}: {attribute}=\"{refused}\"",
                    path.display()
                );
            }
            configs.push(format!("@xml/{}", path.file_stem().unwrap().to_string_lossy()));
        }
    }
    for dir in &released {
        let manifest = dir.join("AndroidManifest.xml");
        if !manifest.exists() {
            continue;
        }
        for named in attribute_values(&without_xml_comments(&read(&manifest)), "android:networkSecurityConfig") {
            assert!(
                configs.contains(&named),
                "{} names {named}, not one checked here",
                manifest.display()
            );
        }
    }
    // the matrix's evidence is that there is none: a new one is read, and the row with it
    assert!(configs.is_empty(), "a network security configuration: {configs:?}");
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-NETWORK-1 (docs/security/proofs/clients/README.md), static: no code
/// the mobile app ships turns a certificate or name check off. In the Kotlin (the app's, the phone APK's plugin
/// libraries' and the patched wry's) no WebView `onReceivedSslError` handler (so the WebView's default, cancel, holds),
/// no `SslErrorHandler` and no trust manager or host name verifier of its own; in the Rust of the client crates, the
/// app and its plugins (`moqui-client`, `moqui-client-tauri`, `moqui-mobile`, `tauri-plugin-*`; tests left out) no
/// reqwest `danger_*` option and no rustls `dangerous()` verifier, so every request and socket keeps
/// rustls-platform-verifier's check. One verifier is the crate's own, the key pin's (`moqui-client/src/pins.rs`,
/// MASVS-NETWORK-2), which rustls takes in no other way: it may only add to the platform's check, so it asks that first,
/// gives up on its refusal, and says yes to nothing by itself (`tests/key_pin.rs` shows it over TLS).
#[test]
fn no_code_of_the_mobile_app_turns_a_certificate_or_name_check_off() {
    let mobile = root().join("crates/moqui-mobile");
    let mut kotlin = files_under(&mobile.join("patches/wry/src/android/kotlin"), &|name| {
        name.ends_with(".kt")
    });
    for (_, dir) in every_set() {
        kotlin.extend(files_under(&dir, &|name| {
            name.ends_with(".kt") || name.ends_with(".java")
        }));
    }
    assert!(kotlin.len() > 20, "the Kotlin was found: {kotlin:?}");
    for path in &kotlin {
        let code = lex(&read(path)).code;
        for refused in [
            "onReceivedSslError",
            "SslErrorHandler",
            "X509TrustManager",
            "HostnameVerifier",
            "TrustAllCerts",
        ] {
            assert!(!code.contains(refused), "{} has {refused}", path.display());
        }
    }

    let mut rust = Vec::new();
    let mut dirs: Vec<PathBuf> = [
        "crates/moqui-client/src",
        "crates/moqui-client-tauri/src",
        "crates/moqui-mobile/src",
    ]
    .iter()
    .map(|dir| root().join(dir))
    .collect();
    // the phone APK's plugins' too
    dirs.extend(plugin_crates().iter().map(|plugin| plugin.join("src")));
    for dir in &dirs {
        rust.extend(files_under(dir, &|name| {
            name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs")
        }));
    }
    assert!(rust.len() > 30, "the Rust was found: {rust:?}");
    let mut pins = 0;
    for path in &rust {
        let within = path.strip_prefix(root()).unwrap_or(path);
        if within.components().any(|part| part.as_os_str() == "tests") {
            continue;
        }
        let code = lex(&read(path)).code;
        let pin = within == Path::new("crates/moqui-client/src/pins.rs");
        if pin {
            pins += 1;
            let count = |text: &str| code.matches(text).count();
            assert_eq!(count("impl ServerCertVerifier for "), 1, "one verifier");
            assert_eq!(count(".dangerous()"), 1, "used in one place");
            assert_eq!(
                count("self.usual.verify_server_cert(certificate, chain, name, ocsp, now)?;"),
                1,
                "the platform's check comes first, and its refusal is the end"
            );
            assert_eq!(count("rustls_platform_verifier::Verifier::new("), 1);
            for signature in [
                "self.usual.verify_tls12_signature(",
                "self.usual.verify_tls13_signature(",
            ] {
                assert_eq!(count(signature), 1, "{signature}");
            }
            assert!(!code.contains("::assertion()"), "it says yes to nothing by itself");
        }
        for refused in [
            "danger_accept_invalid",
            "tls_danger",
            ".dangerous()",
            "danger::",
            "NoVerifier",
        ] {
            let taken = pin && matches!(refused, ".dangerous()" | "danger::");
            assert!(taken || !code.contains(refused), "{} has {refused}", path.display());
        }
    }
    assert_eq!(pins, 1, "the pin's verifier was read");
}

/// What the app's code asks for by name of one of its classes at run time.
#[derive(Debug, PartialEq)]
enum Wanted {
    /// the class only
    Class,
    /// a method it names (through JNI, or Kotlin's reflection)
    Method(String),
    /// a native method Rust exports (`Java_org_moqui_mobile_<Class>_<method>`), found by the class's and its own name
    Native(String),
    /// a method whose name is not written beside the class's: every member
    Every,
}

/// A `-keep` rule of a ProGuard file: the class names it names (ProGuard's wildcards, a `!` one against), and the
/// members it keeps (none: the class only).
struct Keep {
    classes: Vec<String>,
    members: Vec<String>,
}

impl Keep {
    /// Whether the rule keeps `class` by its name: its first name that matches decides, a `!` one against.
    fn names(&self, class: &str) -> bool {
        self.classes
            .iter()
            .find_map(|pattern| {
                let (against, pattern) = match pattern.strip_prefix('!') {
                    Some(pattern) => (true, pattern),
                    None => (false, pattern.as_str()),
                };
                class_matches(pattern.as_bytes(), class.as_bytes()).then_some(!against)
            })
            .unwrap_or(false)
    }

    /// Whether the rule keeps `wanted` of a class it names.
    fn keeps(&self, wanted: &Wanted) -> bool {
        let every = |member: &str| member == "*" || member == "<methods>";
        let named = |member: &str, name: &str| {
            member
                .split_once('(')
                .is_some_and(|(head, _)| head.split_whitespace().last() == Some(name))
        };
        match wanted {
            Wanted::Class => true,
            Wanted::Every => self.members.iter().any(|member| every(member)),
            Wanted::Method(name) => self.members.iter().any(|member| every(member) || named(member, name)),
            Wanted::Native(name) => self
                .members
                .iter()
                .any(|member| every(member) || member == "native <methods>" || named(member, name)),
        }
    }
}

/// Whether ProGuard's class name `pattern` (`?` one character but a `.`, `*` any but a `.`, `**` any) matches `name`.
fn class_matches(pattern: &[u8], name: &[u8]) -> bool {
    match pattern {
        [] => name.is_empty(),
        [b'*', b'*', rest @ ..] => (0..=name.len()).any(|at| class_matches(rest, &name[at..])),
        [b'*', rest @ ..] => (0..=name.len())
            .take_while(|at| !name[..*at].contains(&b'.'))
            .any(|at| class_matches(rest, &name[at..])),
        [b'?', rest @ ..] => name.first().is_some_and(|c| *c != b'.') && class_matches(rest, &name[1..]),
        [c, rest @ ..] => name.first() == Some(c) && class_matches(rest, &name[1..]),
    }
}

/// The `-keep` rules of the ProGuard file `text` that keep classes by their names: not `-keepclassmembers` or
/// `-keepnames`, not one with an `allow...` modifier (which lets R8 remove or rename what it names), and not one for
/// the classes that extend or implement another (`-keep class * extends ...`), which names none.
fn keep_rules(text: &str) -> Vec<Keep> {
    let mut directives: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default();
        if line.trim_start().starts_with('-') {
            directives.push(String::new());
        }
        if let Some(last) = directives.last_mut() {
            last.push_str(line);
            last.push('\n');
        }
    }
    let mut rules = Vec::new();
    for directive in &directives {
        let Some(rest) = directive.trim_start().strip_prefix("-keep") else {
            continue;
        };
        if !rest.starts_with([' ', '\t', '\n', ',']) {
            continue;
        }
        let (head, body) = match rest.split_once('{') {
            Some((head, body)) => (head, body.split('}').next().unwrap_or_default()),
            None => (rest, ""),
        };
        let tokens: Vec<&str> = head
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|token| !token.is_empty())
            .collect();
        let Some(kind) = tokens
            .iter()
            .position(|token| matches!(*token, "class" | "interface" | "enum" | "@interface"))
        else {
            continue;
        };
        let names = &tokens[kind + 1..];
        if tokens[..kind].iter().any(|token| token.starts_with("allow"))
            || names.iter().any(|token| *token == "extends" || *token == "implements")
        {
            continue;
        }
        rules.push(Keep {
            classes: names.iter().map(|name| name.to_string()).collect(),
            members: body
                .split(';')
                .map(|member| member.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|member| !member.is_empty())
                .collect(),
        });
    }
    rules
}

/// The packages of the classes the APKs' code asks for by name: the app's, and the phone APK's plugin libraries'
/// (plans/archive/Comms-Messaging2.md §2), each outside the app's so a native export names its class after its own prefix.
fn named_packages() -> Vec<String> {
    let mut packages = vec!["org.moqui.mobile".to_string()];
    packages.extend(plugin_crates().iter().map(|plugin| plugin_package(plugin)));
    packages
}

/// What the Rust file `path` asks for by name of the APKs' classes (`org.moqui.mobile.*`, and the plugin libraries'
/// `org.moqui.simsms.*` and `org.moqui.simdialer.*`): a string that names one (`jni_str!("org.moqui.mobile.KeyVault")`,
/// or `org/moqui/mobile/...`), with the methods named in the `call_static_method`s on the name its statement binds it
/// to (`let class = app_class(..)`) in its block; and the native methods the file exports
/// (`Java_org_moqui_mobile_Native_init`, `Java_org_moqui_simsms_SimSmsNative_*`: the class is the part after the
/// package's own prefix).
fn rust_by_name(path: &Path) -> Vec<(String, Wanted)> {
    let mut wanted = Vec::new();
    for package in named_packages() {
        wanted.extend(rust_by_name_in(path, &package));
    }
    wanted
}

/// [`rust_by_name`] for one package.
fn rust_by_name_in(path: &Path, package: &str) -> Vec<(String, Wanted)> {
    let lexed = lex(&read(path));
    let (code, bare) = (&lexed.code, &lexed.bare);
    let mut wanted = Vec::new();
    let dotted = format!("{package}.");
    let slashed = format!("{}/", package.replace('.', "/"));
    for prefix in [dotted.as_str(), slashed.as_str()] {
        for (at, _) in code.match_indices(prefix) {
            // in a string, whose contents bare blanks
            if bare.as_bytes()[at] == code.as_bytes()[at] {
                continue;
            }
            let name: String = code[at + prefix.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.' | '/'))
                .collect();
            let name = name.trim_end_matches(['.', '/']);
            if !name
                .rsplit(['.', '/'])
                .next()
                .is_some_and(|last| last.starts_with(|c: char| c.is_ascii_uppercase()))
            {
                continue;
            }
            let class = format!("{package}.{}", name.replace('/', "."));
            let start = bare[..at].rfind([';', '{', '}']).map_or(0, |start| start + 1);
            let binding = code[start..at]
                .trim_start()
                .strip_prefix("let ")
                .and_then(|rest| rest.split_once('='))
                .map(|(name, _)| name.trim().trim_start_matches("mut ").trim().to_string());
            let mut methods = Vec::new();
            if let (Some(binding), Some((open, close))) = (binding, block_around(&lexed, at)) {
                let call = "call_static_method(";
                for (call_at, _) in code[open..close].match_indices(call) {
                    let args = &code[open + call_at + call.len()..];
                    let Some(rest) = args
                        .trim_start()
                        .strip_prefix('&')
                        .and_then(|rest| rest.strip_prefix(binding.as_str()))
                        .and_then(|rest| rest.trim_start().strip_prefix(','))
                    else {
                        continue;
                    };
                    let method = rest
                        .trim_start()
                        .strip_prefix("jni_str!(\"")
                        .and_then(|rest| rest.split_once('"'))
                        .map(|(method, _)| method.to_string());
                    methods.push(method.map_or(Wanted::Every, Wanted::Method));
                }
            }
            if methods.is_empty() {
                methods.push(Wanted::Class);
            }
            wanted.extend(methods.into_iter().map(|method| (class.clone(), method)));
        }
    }
    let export = format!("Java_{}_", package.replace('.', "_"));
    for (at, _) in code.match_indices(&export) {
        if bare.as_bytes()[at] != code.as_bytes()[at] {
            continue;
        }
        let name: String = code[at + export.len()..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if let Some((class, method)) = name.split_once('_') {
            wanted.push((format!("{package}.{class}"), Wanted::Native(method.to_string())));
        }
    }
    wanted
}

/// What the Kotlin file `path` asks for by name of the APKs' classes through reflection
/// (`Class.forName("org.moqui.mobile.FcmPush")`, `loadClass`; a plugin library's `org.moqui.mobile.Native` for its
/// `ensure`): the method asked for on it by its name (`.getMethod("start", ...)`), every member for one asked for by
/// another name, or the class only.
fn kotlin_by_name(path: &Path) -> Vec<(String, Wanted)> {
    let code = lex(&read(path)).code;
    let packages = named_packages();
    let mut wanted = Vec::new();
    for call in ["Class.forName(", ".loadClass("] {
        for (at, _) in code.match_indices(call) {
            let Some((name, rest)) = code[at + call.len()..]
                .trim_start()
                .strip_prefix('"')
                .and_then(|rest| rest.split_once('"'))
            else {
                continue;
            };
            if !packages.iter().any(|package| name.starts_with(&format!("{package}."))) {
                continue;
            }
            let after = rest.split_once(')').map_or("", |(_, after)| after).trim_start();
            let asks = [".getMethod(", ".getDeclaredMethod("]
                .iter()
                .find_map(|asks| after.strip_prefix(asks));
            let method = asks
                .and_then(|args| args.trim_start().strip_prefix('"'))
                .and_then(|rest| rest.split_once('"'))
                .map(|(method, _)| method.to_string());
            let what = match (asks, method) {
                (_, Some(method)) => Wanted::Method(method),
                (Some(_), None) => Wanted::Every,
                (None, None) => Wanted::Class,
            };
            wanted.push((name.to_string(), what));
        }
    }
    wanted
}

/// SEC-CLI-127: R8 keeps what the app's code asks for by name at run time, which it cannot see is used. The release
/// build optimizes (`optimization { enable = true }`), so each class of the app (`org.moqui.mobile.*`) that the mobile
/// crate's Rust names in a string (the JNI calls of src/android.rs), whose native methods it exports
/// (`Java_org_moqui_mobile_Native_*`), or that its Kotlin asks for through reflection (`Push.startFcm`'s `FcmPush`)
/// has a `-keep` rule in `proguard-rules.pro` that names it (or a wildcard that covers it) and keeps the methods named
/// with it (`{ *; }` when they are not written there). `ScreenSecurity.set` and `CalendarIntent.insert` had none.
///
/// The phone APK's plugin libraries (plans/archive/Comms-Messaging2.md §2, §3) too: their Rust (`crates/tauri-plugin-*/src`)
/// and Kotlin (`android/src`) are scanned for their own packages (`org.moqui.simsms`, `org.moqui.simdialer`) and the
/// app's, and a class of a plugin's package is kept by that plugin's `android/consumer-rules.pro`, which the APK merges
/// only with it; a class of the app's (a plugin's reflection on `org.moqui.mobile.Native`) by `proguard-rules.pro`.
#[test]
fn every_class_and_method_the_mobile_apps_code_asks_for_by_name_has_a_keep_rule() {
    let mobile = root().join("crates/moqui-mobile");
    let plugins = plugin_crates();
    let mut wanted = Vec::new();
    let not_a_test = |name: &str| name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs");
    let mut rust = files_under(&mobile.join("src"), &not_a_test);
    for plugin in &plugins {
        rust.extend(files_under(&plugin.join("src"), &not_a_test));
    }
    for path in &rust {
        wanted.extend(
            rust_by_name(path)
                .into_iter()
                .map(|(class, what)| (class, what, path.clone())),
        );
    }
    let mut kotlin = files_under(&mobile.join("patches/wry/src/android/kotlin"), &|name| {
        name.ends_with(".kt")
    });
    for (_, dir) in every_set() {
        kotlin.extend(files_under(&dir, &|name| {
            name.ends_with(".kt") || name.ends_with(".java")
        }));
    }
    for path in &kotlin {
        wanted.extend(
            kotlin_by_name(path)
                .into_iter()
                .map(|(class, what)| (class, what, path.clone())),
        );
    }
    // a scan that finds nothing does not pass
    let method = |name: &str| Wanted::Method(name.to_string());
    for (class, what) in [
        ("org.moqui.mobile.ScreenSecurity", method("set")),
        ("org.moqui.mobile.CalendarIntent", method("insert")),
        ("org.moqui.mobile.Push", method("startFcm")),
        ("org.moqui.mobile.FcmPush", method("start")),
        // SEC-CLI-100 and SEC-CLI-121: a sign-out's
        ("org.moqui.mobile.ChatNotifications", method("forgetAccount")),
        ("org.moqui.mobile.Push", method("stopFcm")),
        ("org.moqui.mobile.FcmPush", method("stop")),
        ("org.moqui.mobile.KeyVault", Wanted::Every),
        ("org.moqui.mobile.Native", Wanted::Native("init".to_string())),
        // MG7: the contacts sync's (src/android.rs, src/contacts.rs)
        ("org.moqui.mobile.ContactsSync", method("addAccount")),
        ("org.moqui.mobile.ContactsSync", method("removeAccount")),
        ("org.moqui.mobile.Native", Wanted::Native("contactsSync".to_string())),
        // the phone APK's plugins' pushes (src/native.rs)
        ("org.moqui.mobile.Native", Wanted::Native("pluginPush".to_string())),
    ] {
        assert!(
            wanted.iter().any(|(named, asked, _)| named == class && *asked == what),
            "{class} {what:?} was not found by the scan: {wanted:?}"
        );
    }
    let app_rules = keep_rules(&read(&android().join("app/proguard-rules.pro")));
    assert!(app_rules.len() > 10, "the rules were read");
    let plugin_rules: Vec<(String, PathBuf, Vec<Keep>)> = plugins
        .iter()
        .map(|plugin| {
            let path = plugin.join("android/consumer-rules.pro");
            let rules = keep_rules(&read(&path));
            (format!("{}.", plugin_package(plugin)), path, rules)
        })
        .collect();
    for (class, what, path) in &wanted {
        let (rules, file) = match plugin_rules
            .iter()
            .find(|(prefix, _, _)| class.starts_with(prefix.as_str()))
        {
            Some((_, file, rules)) => (rules, file.display().to_string()),
            None => (&app_rules, "proguard-rules.pro".to_string()),
        };
        assert!(
            rules.iter().any(|rule| rule.names(class) && rule.keeps(what)),
            "{} asks for {class} {what:?} by name, which no -keep rule of {file} keeps",
            path.display()
        );
    }
}

/// SEC-CLI-104 (Gradle's wrapper): the wrapper checks the Gradle distribution it downloads against the SHA-256 it names
/// (`distributionSha256Sum`, 64 hex digits) and runs no other zip; the distribution is Gradle's own, over https. A new
/// `distributionUrl` takes the `.sha256` published beside its zip.
#[test]
fn the_android_apps_gradle_wrapper_checks_its_distribution_by_its_sha256() {
    let properties = read(&android().join("gradle/wrapper/gradle-wrapper.properties"));
    let values = |key: &str| -> Vec<String> {
        properties
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with('#') && !line.starts_with('!'))
            .filter_map(|line| line.split_once(['=', ':']))
            .filter(|(name, _)| name.trim() == key)
            .map(|(_, value)| value.trim().replace("\\:", ":"))
            .collect()
    };
    let sums = values("distributionSha256Sum");
    assert_eq!(sums.len(), 1, "one distributionSha256Sum: {sums:?}");
    assert!(
        sums[0].len() == 64
            && sums[0]
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "distributionSha256Sum is not a SHA-256 in hex: {}",
        sums[0]
    );
    let urls = values("distributionUrl");
    assert_eq!(urls.len(), 1, "one distributionUrl: {urls:?}");
    assert!(
        urls[0].starts_with("https://services.gradle.org/distributions/gradle-") && urls[0].ends_with(".zip"),
        "{}",
        urls[0]
    );
}

/// SEC-CLI-115: a chat notification that carries a text's one-time code (the one with Copy code) is posted
/// `VISIBILITY_SECRET`, so a secure lock screen shows nothing of it, and the function that builds it sets no other
/// visibility and no public version: Android shows a `VISIBILITY_PRIVATE` notification's public version only when the
/// user set the lock screen to hide sensitive content, so under its default the code would show. On a device:
/// `ChatNotificationsTest.aOneTimeCodeIsSecretOnTheLockScreen`.
#[test]
fn a_chat_notification_with_a_one_time_code_is_secret_on_the_lock_screen() {
    let path = android().join("app/src/main/java/org/moqui/mobile/ChatNotifications.kt");
    let lexed = lex(&read(&path));
    let at = lexed
        .code
        .match_indices("copyAction(")
        .map(|(at, _)| at)
        .find(|at| !lexed.code[..*at].ends_with("fun "))
        .expect("Copy code's action");
    let (open, close) = block_around(&lexed, at).expect("the block that adds Copy code");
    assert!(
        lexed.code[open..close].contains("setVisibility(NotificationCompat.VISIBILITY_SECRET)"),
        "{}: the code's notification is not VISIBILITY_SECRET",
        path.display()
    );
    let (open, close) = function_around(&lexed, at).expect("the function that builds it");
    for refused in ["setPublicVersion", "VISIBILITY_PRIVATE", "VISIBILITY_PUBLIC"] {
        assert!(
            !lexed.code[open..close].contains(refused),
            "{}: the code's notification has {refused}",
            path.display()
        );
    }
}

/// SEC-CLI-121: a Firebase build reaches Google only once an account is signed in here. `src/fcm`'s manifest turns
/// FCM's auto-init off (`firebase_messaging_auto_init_enabled` false, and no manifest sets it otherwise), so Firebase
/// makes no token at the start; `Push.start` asks for one (`Push.startFcm`, the one place that names `FcmPush`) only
/// after `Native.accounts` has an account, and a sign-in asks from Rust (`MobileHost::account_signed_in`, `fcm_start`).
#[test]
fn a_firebase_build_asks_fcm_for_a_token_only_once_an_account_is_signed_in() {
    let key = "firebase_messaging_auto_init_enabled";
    let fcm = without_xml_comments(&read(&android().join("app/src/fcm/AndroidManifest.xml")));
    let application = without_elements(&fcm, "service");
    assert!(
        meta_data(&application).contains(&(key.to_string(), "false".to_string())),
        "src/fcm's manifest does not turn FCM's auto-init off: {:?}",
        meta_data(&fcm)
    );
    for (_, dir) in every_set() {
        let path = dir.join("AndroidManifest.xml");
        if !path.exists() {
            continue;
        }
        for (name, value) in meta_data(&without_xml_comments(&read(&path))) {
            assert!(name != key || value == "false", "{}: {name}={value}", path.display());
        }
    }

    let push = lex(&read(&android().join("app/src/main/java/org/moqui/mobile/Push.kt")));
    let start = body_of(&push, "fun start(").expect("Push.start");
    let accounts = start.find("Native.accounts(").expect("Push.start reads the accounts");
    let asks = start.find("startFcm(").expect("Push.start asks Firebase");
    assert!(accounts < asks, "Push.start asks Firebase before it reads the accounts");
    let start_fcm = body_of(&push, "fun startFcm(").expect("Push.startFcm");
    assert_eq!(start_fcm.matches("org.moqui.mobile.FcmPush").count(), 1);
    // and Push.stopFcm, the last sign-out's (the_last_sign_out_deletes_firebases_token_and_installation)
    let stop_fcm = body_of(&push, "fun stopFcm(").expect("Push.stopFcm");
    assert_eq!(stop_fcm.matches("org.moqui.mobile.FcmPush").count(), 1);
    assert_eq!(
        push.code.matches("FcmPush").count(),
        2,
        "FcmPush is named in Push.startFcm and Push.stopFcm only"
    );

    let host = lex(&read(&root().join("crates/moqui-mobile/src/host.rs")));
    let signed_in = body_of(&host, "fn account_signed_in(").expect("MobileHost::account_signed_in");
    assert!(signed_in.contains("fcm_start()"), "a sign-in does not start FCM");
}

/// SEC-CLI-121 (the last sign-out): with no account signed in here, the phone stays registered with Google for none.
/// `MobileHost::account_signed_out` (every sign-out, one its server did not hear included) asks
/// `native::push_signed_out` whether no account is left, which then forgets the FCM token (`PushRecord::forget_token`,
/// so the next sign-in's new token registers), and only then calls `fcm_stop`, which tells `Push.stopFcm` through JNI;
/// that asks for `FcmPush.stop` by name (nothing in a build without Firebase), which deletes the token and then the
/// Firebase installation (`firebase-installations` in the Firebase build).
#[test]
fn the_last_sign_out_deletes_firebases_token_and_installation() {
    let mobile = root().join("crates/moqui-mobile/src");
    let host = lex(&read(&mobile.join("host.rs")));
    let signed_out = body_of(&host, "fn account_signed_out(").expect("MobileHost::account_signed_out");
    let last = signed_out
        .find("crate::native::push_signed_out(")
        .expect("account_signed_out asks whether no account is left");
    let stop = signed_out.find("fcm_stop()").expect("account_signed_out stops FCM");
    assert!(last < stop, "FCM is stopped before the account is known to be the last");
    assert!(
        signed_out[..stop].trim_end().ends_with("if last {"),
        "FCM is stopped at a sign-out that is not the last: {signed_out}"
    );
    assert!(
        body_of(&host, "fn fcm_stop(").is_some_and(|body| body.contains("crate::android::fcm_stop()")),
        "fcm_stop does not tell the native code"
    );
    let native = lex(&read(&mobile.join("native.rs")));
    let forgets = body_of(&native, "fn push_signed_out(").expect("native::push_signed_out");
    assert!(
        forgets.contains("let last = keyed_ids(core).is_empty();") && forgets.contains("last && record.forget_token()"),
        "push_signed_out does not forget the token with no account left: {forgets}"
    );
    let android_rs = lex(&read(&mobile.join("android.rs")));
    assert!(
        body_of(&android_rs, "fn fcm_stop(").is_some_and(|body| body.contains("jni_str!(\"stopFcm\")")),
        "android::fcm_stop does not call Push.stopFcm"
    );
    let push = lex(&read(&android().join("app/src/main/java/org/moqui/mobile/Push.kt")));
    let stop_fcm = body_of(&push, "fun stopFcm(").expect("Push.stopFcm");
    assert!(
        stop_fcm.contains("if (!BuildConfig.FCM) return")
            && stop_fcm
                .contains("Class.forName(\"org.moqui.mobile.FcmPush\").getMethod(\"stop\", Context::class.java)"),
        "{stop_fcm}"
    );
    let path = android().join("app/src/fcm/java/org/moqui/mobile/PushService.kt");
    let fcm = lex(&read(&path));
    let stopped = body_of(&fcm, "fun stop(").expect("FcmPush.stop");
    let token = stopped
        .find("FirebaseMessaging.getInstance().deleteToken()")
        .unwrap_or_else(|| panic!("{}: FcmPush.stop does not delete the token", path.display()));
    let installation = stopped
        .find("FirebaseInstallations.getInstance().delete()")
        .unwrap_or_else(|| panic!("{}: FcmPush.stop does not delete the installation", path.display()));
    assert!(
        token < installation,
        "the installation goes before the token, which needs it"
    );
    let gradle = lex(&read(&android().join("app/build.gradle.kts")));
    assert!(gradle
        .code
        .contains("implementation(\"com.google.firebase:firebase-installations\")"));
}

/// SEC-CLI-100: every sign-out takes the account's chat notifications and conversation shortcuts off the phone, one its
/// server did not hear included (no network, a key the server no longer takes). The shared hook, which
/// `signed_out_in` calls once the key is gone, is `MobileHost::account_signed_out`; it calls `forget_chats`, which
/// tells `ChatNotifications.forgetAccount` through JNI, and it makes no request (a request before the TLS verifier is
/// ready panics), while it also takes the account's number from the phone's dialer and its UnifiedPush instance.
/// `forgetAccount` clears the account's room notifications (`clearAll`) and its other ones, removes its rooms'
/// long-lived shortcuts (dynamic and cached, by the id `showRoom` gives them) and forgets a room of it shown. On a
/// device: `ChatNotificationsTest.aSignOutRemovesTheAccountsNotificationsAndShortcutsAndKeepsAnothers`.
#[test]
fn a_sign_out_takes_the_accounts_chat_notifications_and_shortcuts_off_the_phone() {
    let tauri = lex(&read(&root().join("crates/moqui-client-tauri/src/commands.rs")));
    let signed_out_in = body_of(&tauri, "fn signed_out_in(").expect("moqui_client_tauri's signed_out_in");
    assert!(
        signed_out_in.contains("state.shell.account_signed_out(id)"),
        "a sign-out does not tell the host"
    );
    let mobile = root().join("crates/moqui-mobile/src");
    let host = lex(&read(&mobile.join("host.rs")));
    let signed_out = body_of(&host, "fn account_signed_out(").expect("MobileHost::account_signed_out");
    for wanted in [
        "forget_chats(account)",
        "self.set_dial_account(account, false)",
        "unified_register_all()",
    ] {
        assert!(signed_out.contains(wanted), "account_signed_out has no {wanted}");
    }
    for refused in [
        "return",
        "network_ready",
        "ProxyPoster",
        "unregister_push",
        "register_or_retry",
        "test_push",
    ] {
        assert!(
            !signed_out.contains(refused),
            "account_signed_out has {refused}: it does all, with no request"
        );
    }
    assert!(
        body_of(&host, "fn forget_chats(").is_some_and(|body| body.contains("crate::android::forget_account(account)")),
        "forget_chats does not tell the native code"
    );
    let android_rs = lex(&read(&mobile.join("android.rs")));
    assert!(
        body_of(&android_rs, "fn forget_account(").is_some_and(|body| body.contains("jni_str!(\"forgetAccount\")")),
        "android::forget_account does not call ChatNotifications.forgetAccount"
    );
    let path = android().join("app/src/main/java/org/moqui/mobile/ChatNotifications.kt");
    let chats = lex(&read(&path));
    let forget = body_of(&chats, "fun forgetAccount(").expect("ChatNotifications.forgetAccount");
    // its room and other notifications (a test, a reminder) go in signOut, with the sign-out counted in the same lock
    let sign_out = body_of(&chats, "fun signOut(").expect("ChatNotifications.signOut");
    for wanted in [
        "order.signedOut(prefix, account)",
        "ChatRules.otherTag(account, \"\")",
        "manager(context).cancel(ChatRules.summaryTag(account), SUMMARY_ID)",
    ] {
        assert!(sign_out.contains(wanted), "{}: signOut has no {wanted}", path.display());
    }
    for wanted in [
        "signOut(app, plainAccount)",
        "ChatRules.shortcutId(plainAccount, \"\")",
        "FLAG_MATCH_DYNAMIC or ShortcutManagerCompat.FLAG_MATCH_CACHED",
        "ShortcutManagerCompat.removeLongLivedShortcuts(app, ids)",
        "shownRoom = null",
    ] {
        assert!(
            forget.contains(wanted),
            "{}: forgetAccount has no {wanted}",
            path.display()
        );
    }
    let room = body_of(&chats, "fun postRoom(").expect("ChatNotifications.postRoom");
    assert!(
        room.contains("val shortcutId = ChatRules.shortcutId(account, room)"),
        "{}: a room's shortcut is not named by the id forgetAccount finds",
        path.display()
    );
    let other = body_of(&chats, "fun showOther(").expect("ChatNotifications.showOther");
    assert!(
        other.contains("ChatRules.otherTag(account, payload.optString(\"tag\""),
        "{}: an account's other notification is not tagged by it",
        path.display()
    );
}

/// SEC-CLI-123 (the phone's part): the app's WebView sends Google no metrics, on a phone whose owner allows usage reports
/// too: the main manifest's application (not one of its components) has `android.webkit.WebView.MetricsOptOut` true,
/// and no source set's manifest sets it otherwise.
#[test]
fn the_android_apps_webview_sends_google_no_metrics() {
    let key = "android.webkit.WebView.MetricsOptOut";
    let manifest = without_xml_comments(&read(&android().join("app/src/main/AndroidManifest.xml")));
    let mut application = manifest
        .split_once("<application")
        .map(|(_, rest)| rest.to_string())
        .expect("the main manifest's application element");
    for component in ["activity", "activity-alias", "service", "receiver", "provider"] {
        application = without_elements(&application, component);
    }
    assert!(
        meta_data(&application).contains(&(key.to_string(), "true".to_string())),
        "the application's meta-data: {:?}",
        meta_data(&application)
    );
    for (_, dir) in every_set() {
        let path = dir.join("AndroidManifest.xml");
        if !path.exists() {
            continue;
        }
        for (name, value) in meta_data(&without_xml_comments(&read(&path))) {
            assert!(name != key || value == "true", "{}: {name}={value}", path.display());
        }
    }
}

/// SEC-CLI-116: below Android 12, which itself drops a touch that passes through an untrusted overlay, the app does
/// (`filterTouchesWhenObscured`), so another app's window cannot pass the user's taps through to a call's Answer, a
/// permission question or a dialog's button: each activity the manifests declare sets it on its decor view in its
/// `onCreate`, after `super.onCreate` (`ObscuredTouches.refuse(window.decorView)`); wry's `RustWebView` on itself in
/// its `init`; and each Kotlin file that builds an `AlertDialog` shows each one through its side's helper
/// (`ObscuredTouches.show`, wry's `RustWebView.refuseObscuredTouches` on the shown dialog's window), whose bodies set
/// it. Nothing sets it false.
#[test]
fn every_activity_webview_and_dialog_of_the_android_app_drops_touches_through_another_apps_window() {
    let on = "filterTouchesWhenObscured = true";
    let app = android().join("app/src/main/java/org/moqui/mobile");
    let wry = root().join("crates/moqui-mobile/patches/wry/src/android/kotlin");
    let helper = lex(&read(&app.join("ObscuredTouches.kt")));
    assert!(body_of(&helper, "fun refuse(").is_some_and(|body| body.contains(on)));
    assert!(body_of(&helper, "fun show(").is_some_and(|body| body.contains("refuse(")));
    let view = lex(&read(&wry.join("RustWebView.kt")));
    assert!(body_of(&view, "fun refuseObscuredTouches(").is_some_and(|body| body.contains(on)));
    assert!(
        body_of(&view, "init {").is_some_and(|body| body.contains("refuseObscuredTouches(this)")),
        "RustWebView's init does not refuse obscured touches"
    );

    // a plugin library names no app class (it builds without the app), so one with dialogs has a helper of its own,
    // held to the app's
    for plugin in plugin_crates() {
        for path in files_under(&plugin.join("android/src/main"), &|name| name == "ObscuredTouches.kt") {
            let helper = lex(&read(&path));
            assert!(
                body_of(&helper, "fun refuse(").is_some_and(|body| body.contains(on)),
                "{}",
                path.display()
            );
            assert!(
                body_of(&helper, "fun show(").is_some_and(|body| body.contains("refuse(")),
                "{}",
                path.display()
            );
        }
    }

    let mut kotlin = Vec::new();
    let mut activities = Vec::new();
    for (_, dir) in every_set() {
        kotlin.extend(files_under(&dir, &|name| name.ends_with(".kt")));
        let manifest = dir.join("AndroidManifest.xml");
        if manifest.exists() {
            for tag in start_tags(&without_xml_comments(&read(&manifest)), "activity") {
                activities.extend(attribute_values(tag, "android:name"));
            }
        }
    }
    assert!(activities.len() >= 2, "the activities were found: {activities:?}");
    for activity in &activities {
        let class = activity.rsplit('.').next().unwrap_or_default();
        let path = kotlin
            .iter()
            .find(|path| path.file_stem().and_then(|stem| stem.to_str()) == Some(class))
            .unwrap_or_else(|| panic!("no Kotlin file of {activity}"));
        let lexed = lex(&read(path));
        let created = body_of(&lexed, "fun onCreate(")
            .and_then(|body| body.split_once("super.onCreate("))
            .map(|(_, after)| after)
            .unwrap_or_else(|| panic!("{}: no onCreate calling super.onCreate", path.display()));
        assert!(
            created.contains("ObscuredTouches.refuse(window.decorView)")
                || created.contains("window.decorView.filterTouchesWhenObscured = true"),
            "{}: onCreate does not refuse obscured touches on its decor view after super.onCreate",
            path.display()
        );
    }

    kotlin.extend(files_under(&wry, &|name| name.ends_with(".kt")));
    let mut dialogs = 0;
    for path in &kotlin {
        let code = lex(&read(path)).code;
        for refused in [
            "filterTouchesWhenObscured = false",
            "setFilterTouchesWhenObscured(false)",
        ] {
            assert!(!code.contains(refused), "{} has {refused}", path.display());
        }
        let built = code.matches("AlertDialog.Builder(").count() + code.matches("MaterialAlertDialogBuilder(").count();
        let shown =
            code.matches("ObscuredTouches.show(").count() + code.matches("RustWebView.refuseObscuredTouches(").count();
        assert!(
            shown >= built,
            "{}: {built} dialogs built, {shown} shown refusing obscured touches",
            path.display()
        );
        dialogs += built;
    }
    assert!(dialogs >= 7, "the dialogs were found: {dialogs}");
}

/// SEC-CLI-120 (the `notify` half): a page's notification never asks for the notification permission, since any server
/// page may call `notify`: no Rust of the app calls the notification plugin's `request_permission`, and `notify` reads
/// the permission's state and fails without it ("Notifications are off for this app"). Android's question comes with
/// its reason after a sign-in (`MainActivity.askForCallsOnce`).
#[test]
fn no_page_notification_asks_for_the_notification_permission() {
    let src = root().join("crates/moqui-mobile/src");
    let rust = files_under(&src, &|name| {
        name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs")
    });
    assert!(rust.len() > 10, "the Rust was found: {rust:?}");
    for path in &rust {
        assert!(
            !lex(&read(path)).code.contains("request_permission"),
            "{} asks for a permission",
            path.display()
        );
    }
    let commands = lex(&read(&src.join("commands.rs")));
    let notify = body_of(&commands, "fn notify(").expect("the notify command");
    assert!(
        notify.contains("permission_state()") && notify.contains("Notifications are off for this app"),
        "notify does not fail without the permission"
    );
}

/// The offset of the bracket that closes the one at `open` (`(` or `{`) in `lexed`, its strings and comments left out;
/// the text's end when it is not closed.
fn closing(lexed: &Lexed, open: usize) -> usize {
    let bare = lexed.bare.as_bytes();
    let (opens, closes) = match bare[open] {
        b'(' => (b'(', b')'),
        b'{' => (b'{', b'}'),
        other => panic!("not an opening bracket: {}", other as char),
    };
    let mut depth = 0;
    for (at, byte) in bare.iter().enumerate().skip(open) {
        if *byte == opens {
            depth += 1;
        } else if *byte == closes {
            depth -= 1;
            if depth == 0 {
                return at;
            }
        }
    }
    bare.len()
}

/// The text of the string resource `name` in the resources `xml` (`<string name="...">text</string>`).
fn string_resource(xml: &str, name: &str) -> Option<String> {
    let open = format!("<string name=\"{name}\">");
    let (_, rest) = xml.split_once(&open)?;
    rest.split_once("</string>").map(|(text, _)| text.to_string())
}

/// SEC-CLI-89 and SEC-CLI-110: a camera capture from a page's file input, photo or video, stays in the app: the
/// FileProvider's paths (`res/xml/file_paths.xml`, and any other of a source set a release build merges) have no
/// `root-path` entry, none of shared storage (`external-*`) but the app's own `Download/` folder, where Android 8 and 9
/// keep what the person downloaded, and none of a whole folder (`path="."`); of the cache only `captures/`; wry's
/// `RustWebChromeClient` writes no external files folder (`getExternalFilesDir`), its photo and its video capture
/// each give the camera app an `EXTRA_OUTPUT` made by `createCaptureFile` in the cache's `captures/`, delete it when
/// nothing was taken, and the video's no longer fails (`!!`) on a camera app that returns no data; the folder is
/// emptied as the next webview's chrome client starts (its `init`).
#[test]
fn a_camera_capture_from_a_page_stays_in_the_apps_cache() {
    let mut paths = Vec::new();
    for (name, dir) in source_sets() {
        if name == "debug" {
            continue;
        }
        for path in files_under(&dir.join("res"), &|file| file.ends_with(".xml")) {
            if without_xml_comments(&read(&path)).contains("<paths") {
                paths.push(path);
            }
        }
    }
    let main = android().join("app/src/main/res/xml/file_paths.xml");
    assert!(paths.contains(&main), "the FileProvider's paths were found: {paths:?}");
    for path in &paths {
        let mut xml = without_xml_comments(&read(path));
        if *path == main {
            // Downloads.kt's, which no page writes a capture to: `getExternalFilesDir` is refused in wry's client below
            let downloads = "<external-files-path name=\"downloads\" path=\"Download/\" />";
            assert_eq!(
                xml.matches(downloads).count(),
                1,
                "{}: the Download folder",
                path.display()
            );
            xml = xml.replace(downloads, "");
        }
        for refused in ["<root-path", "<external-"] {
            assert!(!xml.contains(refused), "{}: a {refused} entry", path.display());
        }
        for value in attribute_values(&xml, "path") {
            let folder = value.trim().trim_start_matches("./").trim_matches('/');
            assert!(
                !folder.is_empty() && folder != ".",
                "{}: path=\"{value}\" gives a whole folder",
                path.display()
            );
        }
    }
    let main_xml = without_xml_comments(&read(&main));
    let entries = start_tags(&main_xml, "cache-path");
    assert_eq!(entries.len(), 1, "{}: one cache-path", main.display());
    assert_eq!(attribute_values(entries[0], "path"), ["captures/"]);

    let path = root().join("crates/moqui-mobile/patches/wry/src/android/kotlin/RustWebChromeClient.kt");
    let chrome = lex(&read(&path));
    for refused in [
        "getExternalFilesDir",
        "getExternalStoragePublicDirectory",
        "getExternalCacheDir",
    ] {
        assert!(!chrome.code.contains(refused), "{}: {refused}", path.display());
    }
    assert!(
        chrome.code.contains("const val CAPTURES = \"captures\""),
        "{}: the captures folder",
        path.display()
    );
    let create = body_of(&chrome, "fun createCaptureFile(").expect("createCaptureFile");
    assert!(
        create.contains("File(activity.cacheDir, CAPTURES)"),
        "a capture is not made in the cache's captures/"
    );
    for intent in ["MediaStore.ACTION_IMAGE_CAPTURE", "MediaStore.ACTION_VIDEO_CAPTURE"] {
        let at = chrome
            .code
            .find(intent)
            .unwrap_or_else(|| panic!("{}: no {intent}", path.display()));
        let (open, close) = function_around(&chrome, at).expect("the capture's function");
        let capture = &chrome.code[open..close];
        for wanted in ["createCaptureFile(", "putExtra(MediaStore.EXTRA_OUTPUT", ".delete()"] {
            assert!(
                capture.contains(wanted),
                "{}: the {intent} capture has no {wanted}",
                path.display()
            );
        }
        assert!(
            !capture.contains("!!"),
            "{}: the {intent} capture fails on no data",
            path.display()
        );
    }
    assert!(
        body_of(&chrome, "init {").is_some_and(|init| init.contains("sweepCaptures()")),
        "{}: the chrome client's init does not empty the captures",
        path.display()
    );
    assert!(
        body_of(&chrome, "fun sweepCaptures(").is_some_and(|sweep| sweep.contains("File(activity.cacheDir, CAPTURES)")),
        "{}: sweepCaptures does not empty the cache's captures/",
        path.display()
    );
}

/// SEC-CLI-119: a page's alert, confirm and prompt are the app's own dialogs, so each names who asks: wry's
/// `RustWebChromeClient` sets each one's title (`dialogTitle`), which is the server's host for the app origin, set by
/// Rust as it opens a server's pages (`open_remote`, through `RustWebChromeClient.pageServer`) and cleared as they close
/// (`close_remotes`); `onJsPrompt` refuses (`result.cancel()`) on the app's two origins before it builds a dialog, so a
/// page of one account's server cannot ask as the app for another account's password; and a page's `notify` is titled
/// by `notification_title` (commands_tests.rs).
#[test]
fn a_pages_dialogs_name_who_asks_and_a_prompt_is_refused_on_the_apps_origins() {
    let path = root().join("crates/moqui-mobile/patches/wry/src/android/kotlin/RustWebChromeClient.kt");
    let chrome = lex(&read(&path));
    for origin in [
        "const val SHELL_ORIGIN = \"http://moqui-shell.localhost\"",
        "const val APP_ORIGIN = \"http://moqui-app.localhost\"",
    ] {
        assert!(chrome.code.contains(origin), "{}: no {origin}", path.display());
    }
    for handler in ["fun onJsAlert(", "fun onJsConfirm(", "fun onJsPrompt("] {
        let body = body_of(&chrome, handler).unwrap_or_else(|| panic!("{}: no {handler}", path.display()));
        assert!(
            body.contains(".setTitle(dialogTitle(url))"),
            "{}: {handler} shows a dialog with no title of who asks",
            path.display()
        );
    }
    let title = body_of(&chrome, "fun dialogTitle(").expect("dialogTitle");
    assert!(
        title.contains("SHELL_ORIGIN ->") && title.contains("APP_ORIGIN -> appServer"),
        "{title}"
    );

    let header = chrome.code.find("fun onJsPrompt(").expect("onJsPrompt");
    let open = header + chrome.bare[header..].find('{').expect("onJsPrompt's body");
    let close = closing(&chrome, open);
    let built = chrome.code[open..close]
        .find("AlertDialog.Builder(")
        .expect("the prompt's dialog")
        + open;
    let refused = chrome.code[open..built].match_indices("if (").any(|(at, _)| {
        let condition = open + at + "if ".len();
        let end = closing(&chrome, condition);
        let then = end + chrome.bare[end..].find('{').unwrap_or(0);
        let block = &chrome.code[then..closing(&chrome, then).min(built)];
        let condition = &chrome.code[condition..end];
        condition.contains("SHELL_ORIGIN")
            && condition.contains("APP_ORIGIN")
            && block.contains("result.cancel()")
            && block.contains("return true")
    });
    assert!(
        refused,
        "{}: onJsPrompt does not cancel on the app's origins before its dialog",
        path.display()
    );

    let mobile = root().join("crates/moqui-mobile/src");
    let android = lex(&read(&mobile.join("android.rs")));
    assert!(
        body_of(&android, "fn page_server(").is_some_and(|body| body.contains("jni_str!(\"pageServer\")")),
        "page_server does not tell RustWebChromeClient.pageServer"
    );
    let host = lex(&read(&mobile.join("host.rs")));
    let open_remote = body_of(&host, "fn open_remote(").expect("open_remote");
    let told = open_remote
        .find("tell_page_server(server")
        .expect("open_remote tells the server");
    for shows in ["self.navigate_fresh(", "self.show("] {
        let shown = open_remote.find(shows).expect("open_remote shows the page");
        assert!(
            told < shown,
            "open_remote shows the page ({shows}) before it tells its server"
        );
    }
    assert!(
        body_of(&host, "fn close_remotes(").is_some_and(|body| body.contains("tell_page_server(None)")),
        "close_remotes does not clear the pages' server"
    );
    assert!(
        body_of(&host, "fn tell_page_server(").is_some_and(|body| body.contains("crate::android::page_server(")),
        "tell_page_server does not tell the chrome client"
    );
    let commands = lex(&read(&mobile.join("commands.rs")));
    let notify = body_of(&commands, "fn notify(").expect("the notify command");
    assert!(
        notify.contains("notification_title("),
        "notify's title does not name the page's server"
    );
}

/// SEC-CLI-90: the WebView gives the camera, the microphone and the location only to the app's own origins, and of the
/// resources a page asks for grants only the camera and the microphone. In wry's chrome client (the patch), each of
/// `onPermissionRequest` and `onGeolocationPermissionsShowPrompt` refuses an origin `isPageOrigin` does not take before
/// it asks Rust or Android anything, `isPageOrigin` takes `SHELL_ORIGIN` and `APP_ORIGIN` only, and what is granted
/// passes `filterKnownPermissions`, which names the audio and video capture and no other resource.
#[test]
fn only_the_apps_own_origins_get_the_camera_the_microphone_or_the_location() {
    let path = root().join("crates/moqui-mobile/patches/wry/src/android/kotlin/RustWebChromeClient.kt");
    let chrome = lex(&read(&path));
    let check = body_of(&chrome, "fun isPageOrigin(").unwrap_or_else(|| panic!("{}: no isPageOrigin", path.display()));
    assert!(
        check.contains("pageOrigin(url)")
            && check.contains("origin == SHELL_ORIGIN || origin == APP_ORIGIN")
            && !check.contains("true"),
        "isPageOrigin takes more than the app's two origins: {check}"
    );
    for (handler, asks, refuses) in [
        (
            "fun onPermissionRequest(",
            "onPermissionRequestNative(",
            "!isPageOrigin(request.origin.toString())",
        ),
        (
            "fun onGeolocationPermissionsShowPrompt(",
            "onGeolocationPermissionRequestNative(",
            "!isPageOrigin(origin)",
        ),
    ] {
        let body = body_of(&chrome, handler).unwrap_or_else(|| panic!("{}: no {handler}", path.display()));
        let refused = body
            .find(refuses)
            .unwrap_or_else(|| panic!("{handler} does not refuse another origin ({refuses})"));
        let asked = body.find(asks).unwrap_or_else(|| panic!("{handler} does not ask Rust"));
        assert!(refused < asked, "{handler} asks before it checks the origin");
        let after = &body[refused..asked];
        assert!(
            after.contains("request.deny()") || after.contains("callback.invoke(origin, false, false)"),
            "{handler} does not refuse another origin: {after}"
        );
        assert!(
            after.contains("return"),
            "{handler} goes on after refusing another origin"
        );
    }
    let request = body_of(&chrome, "fun onPermissionRequest(").expect("onPermissionRequest");
    assert!(
        request.contains("val resources = filterKnownPermissions(")
            && request.contains("grantPermissionRequest(request, resources)"),
        "onPermissionRequest grants what filterKnownPermissions did not pass: {request}"
    );
    let known = body_of(&chrome, "fun filterKnownPermissions(").expect("filterKnownPermissions");
    let named: Vec<&str> = known
        .match_indices("PermissionRequest.RESOURCE_")
        .map(|(at, _)| {
            let rest = &known[at + "PermissionRequest.".len()..];
            &rest[..rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len())]
        })
        .collect();
    assert_eq!(
        named,
        ["RESOURCE_AUDIO_CAPTURE", "RESOURCE_VIDEO_CAPTURE"],
        "filterKnownPermissions grants more than the camera and the microphone"
    );
}

/// SEC-CLI-120 (the microphone half): the app asks for the microphone after a sign-in only behind a dialog that says
/// why: in `MainActivity.askForCallsOnce`, every `requestPermissions` is in the dialog's buttons and listeners (within
/// its one `ObscuredTouches.show(...)`), and each title and reason it picks when the microphone is missing
/// (`microphone` in the arm's condition) names the microphone and a call answered on a locked phone.
#[test]
fn the_android_app_asks_for_the_microphone_only_after_a_dialog_that_says_why() {
    let main = android().join("app/src/main");
    let path = main.join("java/org/moqui/mobile/MainActivity.kt");
    let activity = lex(&read(&path));
    let header = activity.code.find("fun askForCallsOnce(").expect("askForCallsOnce");
    let open = header + activity.bare[header..].find('{').expect("askForCallsOnce's body");
    let close = closing(&activity, open);
    let body = &activity.code[open..close];
    assert!(
        body.contains("Manifest.permission.RECORD_AUDIO"),
        "askForCallsOnce asks for the microphone"
    );
    let shows: Vec<usize> = body
        .match_indices("ObscuredTouches.show(")
        .map(|(at, _)| open + at)
        .collect();
    assert_eq!(shows.len(), 1, "{}: one dialog in askForCallsOnce", path.display());
    let dialog_open = shows[0] + "ObscuredTouches.show".len();
    let dialog_close = closing(&activity, dialog_open);
    let asks: Vec<usize> = body
        .match_indices("requestPermissions(")
        .map(|(at, _)| open + at)
        .collect();
    assert!(!asks.is_empty(), "askForCallsOnce asks for nothing");
    for at in asks {
        assert!(
            (dialog_open..dialog_close).contains(&at),
            "{}: askForCallsOnce asks for permissions outside its dialog's buttons (byte {at})",
            path.display()
        );
    }
    let dialog = &activity.code[dialog_open..dialog_close];
    assert!(
        dialog.contains(".setTitle(heading)") && dialog.contains(".setMessage(reason)"),
        "{dialog}"
    );

    let chosen = body
        .find("val (heading, reason) = when {")
        .expect("the dialog's title and reason, by what is missing");
    let when_open = open + chosen + body[chosen..].find('{').unwrap();
    let arms = &activity.code[when_open + 1..closing(&activity, when_open)];
    let strings = read(&main.join("res/values/strings.xml"));
    let mut microphone_arms = 0;
    for arm in arms.lines().filter(|line| line.contains("->")) {
        let (condition, value) = arm.split_once("->").unwrap();
        let names: Vec<&str> = value
            .split("R.string.")
            .skip(1)
            .map(|rest| {
                rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(names.len(), 2, "a title and a reason: {arm}");
        let asks_microphone = condition
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '!')
            .any(|word| word == "microphone");
        if !asks_microphone {
            continue;
        }
        microphone_arms += 1;
        let reason = string_resource(&strings, names[1]).unwrap_or_else(|| panic!("no string {}", names[1]));
        assert!(
            reason.contains("microphone") && reason.contains("locked phone"),
            "{}: the reason shown for the microphone does not say why: {reason}",
            names[1]
        );
        assert!(string_resource(&strings, names[0]).is_some(), "no string {}", names[0]);
    }
    assert!(
        microphone_arms >= 2,
        "the arms that ask for the microphone were found: {arms}"
    );
}

/// MG2 (Comms-Messaging2 row 12): the phone numbers permission, which Telecom asks of an app on Android 12 to 14 before it
/// says whether the app's own calling account is on, is declared for those versions alone (`maxSdkVersion="34"`), and
/// asked only by `DialAccount.fix` (the notification check's Calling accounts row) inside its one dialog, whose reason
/// says what the app uses it for and that it reads no phone number; no other Kotlin of the app asks for it.
#[test]
fn the_phone_numbers_permission_is_asked_only_by_the_calling_account_check_after_a_dialog_that_says_why() {
    let main = android().join("app/src/main");
    let manifest = without_xml_comments(&read(&main.join("AndroidManifest.xml")));
    let declared: Vec<&str> = start_tags(&manifest, "uses-permission")
        .into_iter()
        .filter(|tag| tag.contains("\"android.permission.READ_PHONE_NUMBERS\""))
        .collect();
    assert_eq!(declared.len(), 1, "{declared:?}");
    assert!(
        declared[0].contains("android:maxSdkVersion=\"34\""),
        "READ_PHONE_NUMBERS is declared past Android 14: {}",
        declared[0]
    );

    let java = main.join("java");
    for path in files_under(&java, &|name| name.ends_with(".kt")) {
        if path.ends_with("DialAccount.kt") {
            continue;
        }
        assert!(
            !lex(&read(&path)).code.contains("READ_PHONE_NUMBERS"),
            "{} asks for the phone numbers permission",
            path.display()
        );
    }
    let path = java.join("org/moqui/mobile/DialAccount.kt");
    let account = lex(&read(&path));
    let header = account.code.find("fun fix(").expect("DialAccount.fix");
    let open = header + account.bare[header..].find('{').expect("fix's body");
    let close = closing(&account, open);
    let shows: Vec<usize> = account.code[open..close]
        .match_indices("ObscuredTouches.show(")
        .map(|(at, _)| open + at)
        .collect();
    assert_eq!(shows.len(), 1, "{}: one dialog in fix", path.display());
    let dialog_open = shows[0] + "ObscuredTouches.show".len();
    let dialog_close = closing(&account, dialog_open);
    let asks: Vec<usize> = account
        .code
        .match_indices("requestPermissions(")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(asks.len(), 1, "{}: one question, the fix's", path.display());
    assert!(
        (dialog_open..dialog_close).contains(&asks[0]),
        "{}: the phone numbers permission is asked outside the fix's dialog",
        path.display()
    );
    let dialog = &account.code[dialog_open..dialog_close];
    assert!(
        dialog.contains(".setTitle(R.string.ask_phone_numbers_title)")
            && dialog.contains(".setMessage(R.string.ask_phone_numbers_reason)"),
        "{dialog}"
    );
    let strings = read(&main.join("res/values/strings.xml"));
    let reason = string_resource(&strings, "ask_phone_numbers_reason").expect("ask_phone_numbers_reason");
    assert!(
        reason.contains("calling account") && reason.contains("reads no phone number"),
        "the reason does not say why: {reason}"
    );
}

/// The sim-sms library's main source set (plans/archive/Comms-Messaging2.md §2).
fn sim_sms_main() -> PathBuf {
    root().join("crates/tauri-plugin-sim-sms/android/src/main")
}

/// The element `<kind android:name="name"...>` of the manifest `xml`: its start tag to its end tag, or the empty
/// element.
fn manifest_element<'a>(xml: &'a str, kind: &str, name: &str) -> &'a str {
    let (open, close) = (format!("<{kind}"), format!("</{kind}>"));
    let named = format!("android:name=\"{name}\"");
    let mut from = 0;
    while let Some(at) = xml[from..].find(&open).map(|at| from + at) {
        let tag_end = at + xml[at..].find('>').unwrap_or(xml.len() - at) + 1;
        if xml[at..tag_end].contains(&named) {
            if xml[..tag_end].ends_with("/>") {
                return &xml[at..tag_end];
            }
            let end = xml[tag_end..]
                .find(&close)
                .map_or(xml.len(), |end| tag_end + end + close.len());
            return &xml[at..end];
        }
        from = tag_end;
    }
    panic!("no {kind} {name} in the sim-sms manifest")
}

/// The phone APK's SIM texts (plans/archive/Comms-Messaging2.md §2, *The Android parts*): the sim-sms library declares the SMS
/// permissions (and READ_PHONE_STATE for the SIMs; not READ_PHONE_NUMBERS, which the default SMS app's READ_SMS stands
/// for) and each component Android's SMS role needs, exported only with the system permission that guards it:
/// `SmsDeliverReceiver` (`SMS_DELIVER`, `BROADCAST_SMS`), `MmsDeliverReceiver` (`WAP_PUSH_DELIVER` of
/// `application/vnd.wap.mms-message`, `BROADCAST_WAP_PUSH`), `SimRespondService` (`RESPOND_VIA_MESSAGE`,
/// `SEND_RESPOND_VIA_MESSAGE`), and `SimComposeActivity` for the `sms:`, `smsto:`, `mms:` and `mmsto:` links (`SENDTO`)
/// and `SEND`/`SEND_MULTIPLE` by type. The crate's own receiver, the role's activity and the MMS FileProvider are not
/// exported. Each component has its Kotlin class.
#[test]
fn the_sim_texts_role_components_are_declared_each_with_its_system_permission() {
    let main = sim_sms_main();
    let manifest = without_xml_comments(&read(&main.join("AndroidManifest.xml")));
    let declared: Vec<String> = start_tags(&manifest, "uses-permission")
        .into_iter()
        .flat_map(|tag| attribute_values(tag, "android:name"))
        .collect();
    for permission in [
        "android.permission.SEND_SMS",
        "android.permission.RECEIVE_SMS",
        "android.permission.READ_SMS",
        "android.permission.RECEIVE_MMS",
        "android.permission.RECEIVE_WAP_PUSH",
        "android.permission.READ_PHONE_STATE",
    ] {
        assert!(
            declared.iter().any(|name| name == permission),
            "sim-sms does not declare {permission}"
        );
    }
    assert!(
        !manifest.contains("READ_PHONE_NUMBERS"),
        "sim-sms asks for READ_PHONE_NUMBERS"
    );

    for (kind, name, permission, action) in [
        (
            "receiver",
            "org.moqui.simsms.SmsDeliverReceiver",
            "android.permission.BROADCAST_SMS",
            "android.provider.Telephony.SMS_DELIVER",
        ),
        (
            "receiver",
            "org.moqui.simsms.MmsDeliverReceiver",
            "android.permission.BROADCAST_WAP_PUSH",
            "android.provider.Telephony.WAP_PUSH_DELIVER",
        ),
        (
            "service",
            "org.moqui.simsms.SimRespondService",
            "android.permission.SEND_RESPOND_VIA_MESSAGE",
            "android.intent.action.RESPOND_VIA_MESSAGE",
        ),
    ] {
        let element = manifest_element(&manifest, kind, name);
        let tag = &element[..element.find('>').unwrap()];
        assert!(
            tag.contains("android:exported=\"true\""),
            "{name} is not exported: {tag}"
        );
        assert!(
            tag.contains(&format!("android:permission=\"{permission}\"")),
            "{name} is not guarded by {permission}: {tag}"
        );
        assert!(
            element.contains(&format!("<action android:name=\"{action}\"")),
            "{name} takes no {action}"
        );
    }
    assert!(
        manifest_element(&manifest, "receiver", "org.moqui.simsms.MmsDeliverReceiver")
            .contains("android:mimeType=\"application/vnd.wap.mms-message\""),
        "the WAP push receiver is not for MMS"
    );
    let compose = manifest_element(&manifest, "activity", "org.moqui.simsms.SimComposeActivity");
    assert!(compose.contains("android:exported=\"true\""));
    assert!(compose.contains("<action android:name=\"android.intent.action.SENDTO\""));
    for action in ["android.intent.action.SEND", "android.intent.action.SEND_MULTIPLE"] {
        assert!(
            compose.contains(&format!("<action android:name=\"{action}\"")),
            "the compose takes no {action}"
        );
    }
    for mime in ["text/plain", "image/*", "video/*"] {
        assert!(
            compose.contains(&format!("android:mimeType=\"{mime}\"")),
            "the compose takes no {mime}"
        );
    }
    let respond = manifest_element(&manifest, "service", "org.moqui.simsms.SimRespondService");
    for scheme in ["sms", "smsto", "mms", "mmsto"] {
        let data = format!("<data android:scheme=\"{scheme}\"");
        assert!(compose.contains(&data), "the compose takes no {scheme}: link");
        assert!(respond.contains(&data), "the quick reply takes no {scheme}:");
    }
    for (kind, name) in [
        ("receiver", "org.moqui.simsms.SimSentReceiver"),
        ("activity", "org.moqui.simsms.SimRoleActivity"),
        ("provider", "org.moqui.simsms.SimFileProvider"),
    ] {
        let element = manifest_element(&manifest, kind, name);
        assert!(
            element.contains("android:exported=\"false\""),
            "{name} is exported: {element}"
        );
    }
    assert!(
        manifest_element(&manifest, "provider", "org.moqui.simsms.SimFileProvider")
            .contains("android:authorities=\"${applicationId}.simsms\"")
    );

    let java = main.join("java/org/moqui/simsms");
    for kind in ["receiver", "service", "activity", "provider"] {
        for tag in start_tags(&manifest, kind) {
            for name in attribute_values(tag, "android:name") {
                let class = name.rsplit('.').next().unwrap_or_default();
                assert!(java.join(format!("{class}.kt")).exists(), "no Kotlin file of {name}");
            }
        }
    }
}

/// The carrier call screen (`SimCallActivity`) is made again only when something on it but the call's time changed:
/// it was made anew each second (its `tick`), so TalkBack lost its place every second and uiautomator never found it
/// idle (seen on the emulator, a ring and a call). Each second only its status line's text changes.
#[test]
fn the_call_screen_is_not_made_again_each_second() {
    let dir = root().join("crates/tauri-plugin-sim-dialer/android/src/main/java/org/moqui/simdialer");
    let activity = lex(&read(&dir.join("SimCallActivity.kt")));
    let render = body_of(&activity, "private fun render(").expect("SimCallActivity.render");
    let same = render
        .find("shape == lastShape")
        .expect("the shape compared with the last");
    let early = render[same..]
        .find("return")
        .map(|at| same + at)
        .expect("returns when it is the same");
    let made = render.rfind("setContentView(column)").expect("the screen made");
    assert!(
        same < early && early < made,
        "the same shape returns before the screen is made again"
    );
    assert!(
        render[same..early].contains("shown.text = statusText"),
        "the time goes to the status line"
    );
    let shape = &render[render.find("val shape =").expect("the shape")..same];
    for part in [
        "state",
        "controls",
        "keypad",
        "tones",
        "SimAudio.muted",
        "SimAudio.route",
        "name",
        "number",
        "otherShown",
    ] {
        assert!(shape.contains(part), "the shape has no {part}");
    }
}

/// A compose Android hands the phone APK (`sms:`, `smsto:`, Share, a notification's tap) names its numbers as the
/// threads' keys have them, E.164 with the SIM's country (`SimProvider.addr`): Chat finds the thread of a number by its
/// key, so a link's `6505551212` opened an empty new thread beside the thread `+16505551212` (seen on the emulator).
#[test]
fn a_compose_from_android_names_its_numbers_in_e164() {
    let java = sim_sms_main().join("java/org/moqui/simsms");
    let activity = lex(&read(&java.join("SimComposeActivity.kt")));
    let hand = body_of(&activity, "private fun hand(").expect("SimComposeActivity.hand");
    let compose = hand.find("SimSmsNative.compose(").expect("the compose handed to Rust");
    let e164 = hand.find("SimProvider.addr(").expect("each number made E.164");
    assert!(e164 < compose, "the numbers are made E.164 before the compose is kept");
    assert!(hand[e164..compose].contains("\"e164\""));
}

/// The phone APK knows the default APK's id (plans/archive/Comms-Messaging2.md §2, the phone APK): `build.gradle.kts` sets the
/// `defaultAppId` placeholder (`MOQUI_ANDROID_DEFAULT_APP_ID`), which the sim-sms manifest names in its `<queries>` (so
/// Android 11 and later show that package) and in the application's `org.moqui.simsms.DEFAULT_APP_ID` meta-data, which
/// `SimSms.otherAppInstalled` reads (the shell then says to remove the other app, so notifications do not come twice).
#[test]
fn the_phone_apk_names_the_default_apk_to_its_kotlin() {
    let manifest = without_xml_comments(&read(&sim_sms_main().join("AndroidManifest.xml")));
    let queries =
        &manifest[manifest.find("<queries>").expect("<queries>")..manifest.find("</queries>").expect("</queries>")];
    assert!(queries.contains("<package android:name=\"${defaultAppId}\""));
    let meta = manifest_element(&manifest, "meta-data", "org.moqui.simsms.DEFAULT_APP_ID");
    assert!(meta.contains("android:value=\"${defaultAppId}\""), "{meta}");
    let application = &manifest[manifest.find("<application").expect("<application")..];
    assert!(
        application.contains("org.moqui.simsms.DEFAULT_APP_ID"),
        "the meta-data is the application's"
    );
    let gradle = read(&root().join("crates/moqui-mobile/gen/android/app/build.gradle.kts"));
    assert!(gradle.contains("manifestPlaceholders[\"defaultAppId\"] = defaultAppId"));
    let sms = lex(&read(&sim_sms_main().join("java/org/moqui/simsms/SimSms.kt")));
    let other = body_of(&sms, "fun otherAppInstalled(").expect("SimSms.otherAppInstalled");
    assert!(sms
        .code
        .contains("DEFAULT_APP_ID = \"org.moqui.simsms.DEFAULT_APP_ID\""));
    assert!(other.contains("metaData?.getString(DEFAULT_APP_ID)") && other.contains("getPackageInfo(other, 0)"));
    assert!(
        other.contains("it != context.packageName"),
        "the phone APK is not the other app"
    );
}

/// A picture or video shared into a SIM compose (`SEND`'s `EXTRA_STREAM`) is read only from another app's `content:`
/// address. The app reads it with its own rights, so it would be a confused deputy: a `file:` address, an authority
/// with a user id (`0@<package>.fileprovider` passes a prefix check), a provider Android resolves to the app's own
/// package, or one the app reads only by its own permissions (SMS, MMS, contacts, the call log) could send the app's
/// private files or the user's texts by MMS. `SimShareRules` refuses those (its JVM tests check each), before the
/// read; the copy runs on a thread of its own (a cloud provider downloads first: never on the main thread), within an
/// MMS's few files and bytes.
#[test]
fn a_shared_file_is_read_only_from_another_apps_content_address() {
    let java = sim_sms_main().join("java/org/moqui/simsms");
    let activity = lex(&read(&java.join("SimComposeActivity.kt")));
    let shared = body_of(&activity, "private fun shared(").expect("SimComposeActivity.shared");
    let resolved = shared
        .find("packageManager.resolveContentProvider(it, 0)")
        .expect("the provider resolved");
    let guard = shared
        .find("SimShareRules.refused(uri.scheme, authority, packageName, provider, holdsReadPermission(info, uri))")
        .expect("the rules' guard");
    let held = body_of(&activity, "private fun holdsReadPermission(").expect("SimComposeActivity.holdsReadPermission");
    assert!(
        held.contains("info.readPermission")
            && held.contains("pathPermissions")
            && held.contains("checkSelfPermission("),
        "a provider whose read permission the app holds is refused"
    );
    let stream = shared.find("openInputStream(uri)").expect("the stream read");
    assert!(resolved < guard && guard < stream, "the guard comes before the read");
    assert!(
        shared.contains("SimShareRules.TOTAL_MAX") && shared.contains("SimShareRules.FILES_MAX"),
        "a share's size and count are capped"
    );
    let rules = lex(&read(&java.join("SimShareRules.kt")));
    let refused = body_of(&rules, "fun refused(").expect("SimShareRules.refused");
    for check in [
        "scheme != \"content\" || heldPermission",
        "name.contains('@')",
        "providerPackage == ownPackage",
        "name in OWN_PERMISSION_AUTHORITIES",
    ] {
        assert!(refused.contains(check), "SimShareRules.refused has no {check}");
    }
    for authority in [
        "\"mms\"",
        "\"sms\"",
        "\"mms-sms\"",
        "\"com.android.contacts\"",
        "\"contacts\"",
        "\"call_log\"",
    ] {
        assert!(rules.code.contains(authority), "{authority} is not refused");
    }
    let created = body_of(&activity, "override fun onCreate(").expect("SimComposeActivity.onCreate");
    let worker = created
        .find("thread(name = \"sim-compose-share\")")
        .expect("the copy's thread");
    assert!(
        created[worker..].contains("shared(given)"),
        "the files are copied on the thread"
    );
    assert!(!created[..worker].contains("shared("), "never on the main thread");
    assert!(
        created.contains("main.postDelayed(giveUp, SHARE_TIMEOUT_MS)")
            && activity.code.contains("SHARE_TIMEOUT_MS = 60_000L"),
        "the copy is given up after a minute"
    );
    // Copy code takes the code from the action's data, which a fill-in cannot change, never from an extra
    let receiver = lex(&read(&java.join("SimSentReceiver.kt")));
    assert!(receiver
        .code
        .contains("intent.data?.getQueryParameter(SimNotifications.CODE)"));
}

/// A SIM text's notification after its Reply (the phone APK on Android 15 and later): Android keeps a notification
/// whose direct reply is under way (`FLAG_LIFETIME_EXTENDED_BY_DIRECT_REPLY`) and drops the app's cancel, so a reply's
/// plain cancel left the thread's notification in the shade with the reply in it (seen on the emulator, API 36). The
/// Reply's handler takes it off by `SimNotifications.replied`: posted again without that flag, then cancelled once
/// Android has posted it.
#[test]
fn a_sim_texts_notification_goes_after_its_reply_on_android_15() {
    let java = sim_sms_main().join("java/org/moqui/simsms");
    let receiver = lex(&read(&java.join("SimSentReceiver.kt")));
    let at = receiver
        .code
        .find("SimNotifications.ACTION_REPLY ->")
        .expect("the Reply's branch");
    let open = at + receiver.bare[at..].find('{').expect("its block");
    let close = closing(&receiver, open);
    let reply = &receiver.code[open..close];
    assert!(
        reply.contains("SimNotifications.replied(context, threadId)"),
        "the Reply takes the notification off by replied()"
    );
    assert!(
        !reply.contains("SimNotifications.cancel("),
        "a plain cancel after a direct reply is dropped by Android 15"
    );
    let notifications = lex(&read(&java.join("SimNotifications.kt")));
    let replied = body_of(&notifications, "fun replied(").expect("SimNotifications.replied");
    let posted = replied.find(".notify(TAG").expect("the notification posted again");
    let cancelled = replied.rfind("cancel(context, threadId)").expect("then cancelled");
    assert!(posted < cancelled);
    assert!(replied.contains("LIFETIME_EXTENDED.inv()") && replied.contains("Thread.sleep(REPOST_MS)"));
    assert!(notifications.code.contains("LIFETIME_EXTENDED = 0x10000"));
    // posted again only from Android 15, and cancelled only while it shows the message replied to (a newer text posted
    // in that second under the same tag and id stays): SimNotifyRulesTest checks the rules
    assert!(replied.contains("SimNotifyRules.repostFirst(Build.VERSION.SDK_INT)"));
    let guard = replied[posted..]
        .find("SimNotifyRules.cancelAfterReply(")
        .expect("the cancel's guard");
    assert!(posted + guard < cancelled);
    let show = body_of(&notifications, "fun show(").expect("SimNotifications.show");
    assert!(
        show.contains("putString(STAMP, SimNotifyRules.stamp("),
        "each notification names its message"
    );
}

/// A chat notification's Reply from the shade (Android 15 and later), as a SIM text's above: Android drops the app's
/// cancel while a direct reply is under way (`FLAG_LIFETIME_EXTENDED_BY_DIRECT_REPLY`), so the room's notification
/// stayed after a reply (the A3 walk over a local ntfy server). What follows the Reply (the room's clear or repost, a
/// failed reply's notice) and the receiver's finish go through `ChatNotifications.afterReply`: the notification is
/// posted again without that flag (`endReply`, in the lock of the posts), and the work runs a moment later on a
/// scheduled thread of its own, so the clear's cancel holds, a newer message posted meanwhile keeps the notification (the
/// clear's own rule), and no thread of the app's (`Native.work`) waits.
#[test]
fn a_chat_notification_goes_after_its_reply_on_android_15() {
    let java = android().join("app/src/main/java/org/moqui/mobile");
    let receiver = lex(&read(&java.join("ChatActionReceiver.kt")));
    let reply = body_of(&receiver, "REPLY -> {").expect("the Reply's branch");
    let after = reply
        .find("ChatNotifications.afterReply(app, account, room) {")
        .expect("what follows the Reply goes through afterReply");
    for wanted in [
        "ChatNotifications.clear(app, account, room, eventSeq.takeIf { it > 0 })",
        "ChatNotifications.repost(app, account, room)",
        "ChatNotifications.replyFailed(",
        "pending.finish()",
    ] {
        assert!(reply[after..].contains(wanted), "{wanted} is not in afterReply's work");
    }
    assert_eq!(
        reply.matches("pending.finish()").count(),
        1,
        "the receiver finishes once, after the work"
    );
    let chats = lex(&read(&java.join("ChatNotifications.kt")));
    assert!(
        !chats.code.contains("Thread.sleep("),
        "no thread waits for Android's post"
    );
    let later = body_of(&chats, "fun afterReply(").expect("ChatNotifications.afterReply");
    let reposted = later.find("endReply(context, tag)").expect("posted again first");
    let scheduled = later
        .find("later.schedule(logged, REPOST_MS")
        .expect("the work put off");
    assert!(reposted < scheduled);
    // an error of the put-off work is logged, not kept unseen in its future
    let logged = &later[later.find("val logged = Runnable {").expect("the work wrapped")..scheduled];
    assert!(logged.contains("work()") && logged.contains("Log.e(TAG"));
    let end = body_of(&chats, "fun endReply(").expect("ChatNotifications.endReply");
    assert!(
        end.contains("VERSION_CODES.VANILLA_ICE_CREAM"),
        "only where Android drops the cancel"
    );
    assert!(end.contains("LIFETIME_EXTENDED.inv()") && end.contains("manager.notify(tag, ROOM_ID, again)"));
    assert!(chats.code.contains("LIFETIME_EXTENDED = 0x10000"));
}

/// Taking the SMS role (plans/archive/Comms-Messaging2.md §2, *Taking the role*): Android's role dialog
/// (`RoleManager.createRequestRoleIntent(ROLE_SMS)`, and `ACTION_CHANGE_DEFAULT` below Android 10) is asked only by
/// `SimRoleActivity`, inside the Continue of its one dialog, which shows the warning that RCS chats on this SIM fall back
/// to SMS and MMS while MR Moqui is the texting app, and come back with Google Messages; no other Kotlin of the library
/// asks for the role, and the role's activity is reached only through `SimRole.request`.
#[test]
fn the_sms_role_is_asked_only_after_the_rcs_warning() {
    let main = sim_sms_main();
    let java = main.join("java/org/moqui/simsms");
    let asks = ["createRequestRoleIntent(", "ACTION_CHANGE_DEFAULT"];
    for path in files_under(&java, &|name| name.ends_with(".kt")) {
        if path.ends_with("SimRoleActivity.kt") {
            continue;
        }
        let code = lex(&read(&path)).code;
        for ask in asks {
            assert!(!code.contains(ask), "{} asks for the SMS role ({ask})", path.display());
        }
    }
    let path = java.join("SimRoleActivity.kt");
    let activity = lex(&read(&path));
    let shows: Vec<usize> = activity
        .code
        .match_indices("ObscuredTouches.show(")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(shows.len(), 1, "{}: one dialog", path.display());
    let dialog_open = shows[0] + "ObscuredTouches.show".len();
    let dialog_close = closing(&activity, dialog_open);
    let dialog = &activity.code[dialog_open..dialog_close];
    assert!(
        dialog.contains(".setMessage(R.string.sim_sms_rcs_warning)"),
        "{}: the dialog is not the RCS warning",
        path.display()
    );
    let positive = dialog_open
        + activity.code[dialog_open..dialog_close]
            .find(".setPositiveButton(")
            .expect("the warning's Continue")
        + ".setPositiveButton".len();
    // its listener, the lambda after its arguments
    let arguments_close = closing(&activity, positive);
    let listener = arguments_close
        + activity.bare[arguments_close..]
            .find('{')
            .expect("the Continue's listener");
    let positive_close = closing(&activity, listener);
    for ask in asks {
        let found: Vec<usize> = activity.code.match_indices(ask).map(|(at, _)| at).collect();
        assert_eq!(found.len(), 1, "{}: one {ask}", path.display());
        assert!(
            (positive..positive_close).contains(&found[0]),
            "{}: {ask} is outside the warning's Continue",
            path.display()
        );
    }
    let strings = read(&main.join("res/values/strings.xml"));
    let warning = string_resource(&strings, "sim_sms_rcs_warning").expect("sim_sms_rcs_warning");
    assert_eq!(
        warning,
        "While MR Moqui is your texting app, RCS chats on this SIM fall back to SMS and MMS. They come back if you make \
         Google Messages the default again."
    );
    let role = lex(&read(&java.join("SimRole.kt"))).code;
    assert!(role.contains("Intent(context, SimRoleActivity::class.java)"));
    for path in files_under(&java, &|name| name.ends_with(".kt")) {
        if path.ends_with("SimRole.kt") || path.ends_with("SimRoleActivity.kt") {
            continue;
        }
        assert!(
            !lex(&read(&path)).code.contains("SimRoleActivity"),
            "{} starts the role's activity",
            path.display()
        );
    }
}

/// The sim-sms library's classes its Rust names (src/android.rs): the two calls into `SimSms` (`call`, `bytes`) and the
/// `SimSmsNative` methods it exports, each with its `external fun` in the Kotlin, are found by the keep-rule scan and
/// kept by the library's `consumer-rules.pro`, as are the take's and the Blocked list's workers, which WorkManager makes
/// by their class names.
#[test]
fn the_sim_texts_classes_rust_names_are_kept_by_the_librarys_rules() {
    let plugin = root().join("crates/tauri-plugin-sim-sms");
    let wanted = rust_by_name(&plugin.join("src/android.rs"));
    let method = |name: &str| Wanted::Method(name.to_string());
    let native = |name: &str| Wanted::Native(name.to_string());
    let mut expected = vec![
        ("org.moqui.simsms.SimSms", method("call")),
        ("org.moqui.simsms.SimSms", method("bytes")),
    ];
    for name in [
        "received",
        "outgoing",
        "sent",
        "delivered",
        "mmsSent",
        "mmsPush",
        "mmsDownloaded",
        "notifyResp",
        "acknowledge",
        "roleAnswered",
        "take",
        "reply",
        "compose",
        "refreshScreening",
    ] {
        expected.push(("org.moqui.simsms.SimSmsNative", native(name)));
    }
    for (class, what) in &expected {
        assert!(
            wanted
                .iter()
                .any(|(named, asked)| named.as_str() == *class && asked == what),
            "{class} {what:?} was not found in src/android.rs: {wanted:?}"
        );
    }
    let natives = lex(&read(
        &plugin.join("android/src/main/java/org/moqui/simsms/SimSmsNative.kt"),
    ))
    .code;
    for (_, what) in &wanted {
        if let Wanted::Native(name) = what {
            assert!(
                natives.contains(&format!("external fun {name}(")),
                "SimSmsNative.kt has no external fun {name}"
            );
        }
    }
    let rules = keep_rules(&read(&plugin.join("android/consumer-rules.pro")));
    for (class, what) in &wanted {
        assert!(
            rules.iter().any(|rule| rule.names(class) && rule.keeps(what)),
            "consumer-rules.pro does not keep {class} {what:?}"
        );
    }
    for worker in ["org.moqui.simsms.SimTakeWorker", "org.moqui.simsms.SimScreeningWorker"] {
        assert!(
            rules.iter().any(|rule| rule.names(worker)),
            "consumer-rules.pro does not keep {worker}"
        );
    }
}

/// The service element of the manifest `xml` whose `android:name` is `name`, from its start tag to its end tag.
fn service_element<'a>(xml: &'a str, name: &str) -> &'a str {
    let named = format!("android:name=\"{name}\"");
    let mut rest = xml;
    while let Some(at) = rest.find("<service") {
        let element = &rest[at..];
        let end = element
            .find("</service>")
            .map_or(element.len(), |end| end + "</service>".len());
        let tag_end = element.find('>').unwrap_or(element.len());
        if element[..tag_end].contains(&named) {
            return &element[..end];
        }
        rest = &element[tag_end..];
    }
    panic!("no service {name} in the manifest")
}

/// MG7 (plans/archive/Comms-Messaging2.md §4, the contacts sync): the authenticator and the sync adapter are declared, each
/// service with its system action and its XML; both XMLs name the app's account type `@string/account_type`, which the
/// Gradle build sets as `<applicationId>.account` (a resValue, so `strings.xml` has none); the sync adapter syncs
/// `com.android.contacts` and uploads; no `android.provider.CONTACTS_STRUCTURE` (Android's writable fallback type); and
/// the sync's permissions are declared.
#[test]
fn the_contacts_sync_services_are_declared_with_the_apps_account_type_and_upload_to_the_contacts() {
    let main = android().join("app/src/main");
    let manifest = without_xml_comments(&read(&main.join("AndroidManifest.xml")));
    for (service, action, resource) in [
        (
            ".ContactsAuthenticatorService",
            "android.accounts.AccountAuthenticator",
            "@xml/authenticator",
        ),
        (
            ".ContactsSyncService",
            "android.content.SyncAdapter",
            "@xml/syncadapter",
        ),
    ] {
        let element = service_element(&manifest, service);
        assert!(
            element.contains(&format!("<action android:name=\"{action}\"")),
            "{service} has no {action}: {element}"
        );
        let meta: Vec<&str> = start_tags(element, "meta-data")
            .into_iter()
            .filter(|tag| tag.contains(&format!("android:name=\"{action}\"")))
            .collect();
        assert_eq!(meta.len(), 1, "{service}: {element}");
        assert!(
            meta[0].contains(&format!("android:resource=\"{resource}\"")),
            "{service}: {}",
            meta[0]
        );
    }
    let xml = main.join("res/xml");
    let authenticator = without_xml_comments(&read(&xml.join("authenticator.xml")));
    assert_eq!(
        attribute_values(&authenticator, "android:accountType"),
        vec!["@string/account_type".to_string()]
    );
    let adapter = without_xml_comments(&read(&xml.join("syncadapter.xml")));
    for (attribute, value) in [
        ("android:accountType", "@string/account_type"),
        ("android:contentAuthority", "com.android.contacts"),
        ("android:supportsUploading", "true"),
        ("android:allowParallelSyncs", "false"),
    ] {
        assert_eq!(
            attribute_values(&adapter, attribute),
            vec![value.to_string()],
            "syncadapter.xml {attribute}"
        );
    }
    let gradle = read(&android().join("app/build.gradle.kts"));
    assert!(
        gradle.contains("resValue(\"string\", \"account_type\", \"$appId.account\")"),
        "the account type is not <applicationId>.account"
    );
    // AGP 9 fails the build's configuration on a resValue unless the feature is on
    assert!(
        gradle.contains("resValues = true"),
        "buildFeatures has no resValues = true, which the account type's resValue needs"
    );
    assert!(
        string_resource(&read(&main.join("res/values/strings.xml")), "account_type").is_none(),
        "strings.xml has account_type too (a duplicate of the resValue)"
    );
    assert!(
        !manifest.contains("CONTACTS_STRUCTURE") && !xml.join("contacts.xml").exists(),
        "a contacts structure makes the account read only in AOSP Contacts"
    );
    for permission in [
        "WRITE_CONTACTS",
        "READ_SYNC_SETTINGS",
        "WRITE_SYNC_SETTINGS",
        "READ_SYNC_STATS",
    ] {
        assert!(
            start_tags(&manifest, "uses-permission")
                .iter()
                .any(|tag| tag.contains(&format!("\"android.permission.{permission}\""))),
            "{permission} is not declared"
        );
    }
}

/// MG7 (the contacts sync's permission): `WRITE_CONTACTS` is asked only by `ContactsSync.ask`, inside its one dialog,
/// whose reason says the account's contacts sync both ways with the server and the phone's other contacts stay on the
/// phone; no other Kotlin of the app names it.
#[test]
fn write_contacts_is_asked_only_by_the_contacts_sync_after_a_dialog_that_says_why() {
    let main = android().join("app/src/main");
    let java = main.join("java");
    for path in files_under(&java, &|name| name.ends_with(".kt")) {
        if path.ends_with("ContactsSync.kt") {
            continue;
        }
        assert!(
            !lex(&read(&path)).code.contains("WRITE_CONTACTS"),
            "{} asks for the contacts' write permission",
            path.display()
        );
    }
    let path = java.join("org/moqui/mobile/ContactsSync.kt");
    let sync = lex(&read(&path));
    let header = sync.code.find("fun ask(").expect("ContactsSync.ask");
    let open = header + sync.bare[header..].find('{').expect("ask's body");
    let close = closing(&sync, open);
    let shows: Vec<usize> = sync.code[open..close]
        .match_indices("ObscuredTouches.show(")
        .map(|(at, _)| open + at)
        .collect();
    assert_eq!(shows.len(), 1, "{}: one dialog in ask", path.display());
    let dialog_open = shows[0] + "ObscuredTouches.show".len();
    let dialog_close = closing(&sync, dialog_open);
    let asks: Vec<usize> = sync
        .code
        .match_indices("requestPermissions(")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(asks.len(), 1, "{}: one question, ask's", path.display());
    assert!(
        (dialog_open..dialog_close).contains(&asks[0]),
        "{}: the contacts permissions are asked outside ask's dialog",
        path.display()
    );
    let dialog = &sync.code[dialog_open..dialog_close];
    assert!(
        dialog.contains("Manifest.permission.WRITE_CONTACTS")
            && dialog.contains(".setTitle(R.string.ask_contacts_sync_title)")
            && dialog.contains(".setMessage(R.string.ask_contacts_sync_reason)"),
        "{dialog}"
    );
    let strings = read(&main.join("res/values/strings.xml"));
    let reason = string_resource(&strings, "ask_contacts_sync_reason").expect("ask_contacts_sync_reason");
    assert!(
        reason.contains("both ways") && reason.contains("server") && reason.contains("stay on this phone"),
        "the reason does not say why: {reason}"
    );
}

/// MG7 (the contacts sync's server flag): `contacts_sync_enable` turns the sync on only for an account whose server has
/// contact books (`server.features.contacts`, `ServerSync::contacts_url`): `contacts::enable` answers `Unavailable`
/// without it before it asks for any permission or password. The rule itself is tested in the mobile crate
/// (`contacts_tests.rs`).
#[test]
fn the_contacts_sync_is_turned_on_only_for_an_account_whose_server_has_contact_books() {
    let mobile = root().join("crates/moqui-mobile/src");
    let commands = lex(&read(&mobile.join("commands.rs")));
    let enable_command = body_of(&commands, "fn contacts_sync_enable(").expect("contacts_sync_enable");
    assert!(
        enable_command.contains(".server_sync_of(&account).contacts_url")
            && enable_command.contains("crate::contacts::enable("),
        "contacts_sync_enable does not hand the server's flag to contacts::enable"
    );
    let contacts = lex(&read(&mobile.join("contacts.rs")));
    let enable = body_of(&contacts, "fn enable(").expect("contacts::enable");
    let flag = enable
        .find("if contacts_url.is_none_or(")
        .expect("enable checks the server's flag");
    let refused = enable[flag..]
        .find("return Ok(Enabled::Unavailable)")
        .map(|at| flag + at);
    for later in ["phone.ask()", "PASSWORD_PATH", "credentials.save("] {
        let at = enable.find(later).unwrap_or_else(|| panic!("enable has no {later}"));
        assert!(
            refused.is_some_and(|refused| refused < at),
            "contacts::enable does {later} before it refuses a server without contact books"
        );
    }
}

/// The permissions only the phone APK asks for (plans/archive/Comms-Messaging2.md §2, §3): the default SMS app's and the default
/// phone app's. Google Play allows them only for an app that holds the role, so the default APK has none.
const PHONE_APK_PERMISSIONS: [&str; 11] = [
    "android.permission.SEND_SMS",
    "android.permission.RECEIVE_SMS",
    "android.permission.READ_SMS",
    "android.permission.RECEIVE_MMS",
    "android.permission.RECEIVE_WAP_PUSH",
    "android.permission.CALL_PHONE",
    "android.permission.READ_CALL_LOG",
    "android.permission.WRITE_CALL_LOG",
    "android.permission.ANSWER_PHONE_CALLS",
    "android.permission.READ_PHONE_STATE",
    "android.permission.PROCESS_OUTGOING_CALLS",
];

/// What a role's component is known by: the intents Android sends the default SMS app and phone app, and the system
/// permissions that guard them.
const ROLE_COMPONENT_NAMES: [&str; 10] = [
    "android.provider.Telephony.SMS_DELIVER",
    "android.provider.Telephony.WAP_PUSH_DELIVER",
    "android.intent.action.RESPOND_VIA_MESSAGE",
    "android.telecom.InCallService",
    "android.telecom.CallScreeningService",
    "android.permission.BROADCAST_SMS",
    "android.permission.BROADCAST_WAP_PUSH",
    "android.permission.SEND_RESPOND_VIA_MESSAGE",
    "android.permission.BIND_INCALL_SERVICE",
    "android.permission.BIND_SCREENING_SERVICE",
];

/// The phone APK (plans/archive/Comms-Messaging2.md §2, §3): the default APK asks for no SMS, MMS, call log, call or phone-state
/// permission and declares no component of the default SMS app's or phone app's role. Those are the plugin libraries'
/// (`crates/tauri-plugin-sim-sms`, `-sim-dialer`), merged into the APK only with their features: none of the app's own
/// manifests (`app/src/*`, every source set) names one.
#[test]
fn the_default_apk_asks_for_no_sms_call_or_phone_permission_and_has_no_role_component() {
    let mut manifests = files_under(&android().join("app/src"), &|name| name == "AndroidManifest.xml");
    manifests.push(android().join("app/build.gradle.kts"));
    assert!(manifests.len() >= 3, "the app's manifests were found: {manifests:?}");
    for path in &manifests {
        let text = if path.extension().is_some_and(|extension| extension == "xml") {
            without_xml_comments(&read(path))
        } else {
            lex(&read(path)).code
        };
        for permission in PHONE_APK_PERMISSIONS {
            assert!(
                !text.contains(&format!("\"{permission}\"")),
                "{} asks for {permission}, which only the phone APK's plugins may",
                path.display()
            );
        }
        for name in ROLE_COMPONENT_NAMES {
            assert!(
                !text.contains(name),
                "{} declares {name}, a role's component, which only the phone APK's plugins may",
                path.display()
            );
        }
    }
}

/// The sim-dialer library's Android sources (`crates/tauri-plugin-sim-dialer/android/src/main`).
fn dialer_main() -> PathBuf {
    root().join("crates/tauri-plugin-sim-dialer/android/src/main")
}

/// The element `<tag ... android:name="name" ...>` of `xml` (to its end tag, or its own end): `tag` is `activity`,
/// `receiver` or `provider`.
fn element_named<'a>(xml: &'a str, tag: &str, name: &str) -> &'a str {
    let named = format!("android:name=\"{name}\"");
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut rest = xml;
    while let Some(at) = rest.find(&open) {
        let element = &rest[at..];
        let tag_end = element.find('>').unwrap_or(element.len());
        if element[..tag_end].contains(&named) {
            let end = if element[..=tag_end.min(element.len() - 1)].ends_with("/>") {
                tag_end + 1
            } else {
                element.find(&close).map_or(element.len(), |end| end + close.len())
            };
            return &element[..end];
        }
        rest = &element[tag_end..];
    }
    panic!("no {tag} {name} in the manifest")
}

/// The phone APK's emergency rule (plans/archive/Comms-Messaging2.md §3, Emergency numbers): in the sim-dialer library only
/// `SimCalls.kt` calls `placeCall`, and in each of its functions that does, the first statement asks `isEmergency`
/// (Telephony's check from Android 10, `PhoneNumberUtils`' below), and the SIM's account handle is put only when the
/// number is not an emergency one (`if (!emergency)`), so an emergency number goes to the carrier at once with no
/// account handle, whatever line was picked; the keypad and the call screen place nothing themselves.
#[test]
fn the_phone_app_places_an_emergency_number_on_the_carrier_first_and_only_simcalls_places_a_call() {
    let dir = dialer_main().join("java/org/moqui/simdialer");
    let kotlin = files_under(&dir, &|name| name.ends_with(".kt"));
    assert!(kotlin.len() >= 8, "the library's Kotlin was found: {kotlin:?}");
    let mut placing = 0;
    for path in &kotlin {
        let lexed = lex(&read(path));
        let calls: Vec<usize> = lexed.code.match_indices("placeCall(").map(|(at, _)| at).collect();
        let name = path.file_name().unwrap().to_string_lossy();
        if name != "SimCalls.kt" {
            assert!(
                calls.is_empty(),
                "{} calls placeCall: only SimCalls.place does",
                path.display()
            );
            assert!(
                !lexed.code.contains("ACTION_CALL"),
                "{} places a call by an intent",
                path.display()
            );
            continue;
        }
        for at in calls {
            placing += 1;
            let (open, close) = function_around(&lexed, at).expect("placeCall in a function");
            let body = &lexed.code[open + 1..close];
            let first = body.trim_start().lines().next().unwrap_or_default();
            assert!(
                first.contains("isEmergency("),
                "{}: the first statement of a function that places a call is not the emergency check: {first}",
                path.display()
            );
            for handle in body.match_indices("EXTRA_PHONE_ACCOUNT_HANDLE") {
                assert!(
                    block_of(&lexed, open + 1 + handle.0).contains("if (!emergency)"),
                    "{}: the SIM's account handle is put for an emergency number",
                    path.display()
                );
            }
        }
        let check = body_of(&lexed, "fun isEmergency(").expect("SimCalls.isEmergency");
        assert!(
            check.contains(".isEmergencyNumber(plain)") && check.contains("PhoneNumberUtils.isEmergencyNumber(plain)"),
            "isEmergency asks Telephony (Android 10+) and the older check"
        );
    }
    assert_eq!(placing, 1, "one placeCall, in SimCalls.place");
    // the keypad's Call and the long 1 go through SimCalls.place; its emergency check and call are on the main thread,
    // before anything is queued behind the library's loading
    let keypad = lex(&read(&dir.join("SimDialActivity.kt")));
    assert!(keypad.code.contains("SimCalls.place("));
    let call = body_of(&keypad, "fun call(").expect("SimDialActivity.call");
    let checked = call
        .find("SimCalls.isEmergency(")
        .expect("the keypad's emergency check");
    assert!(
        call[checked..].find("SimCalls.place(") < call[checked..].find("worker.execute"),
        "the keypad's emergency call waits behind its worker"
    );
    assert!(checked < call.find("worker.execute").unwrap_or(usize::MAX));

    // Android refusing an emergency call (no CALL_PHONE without the role): the phone's own dialer, which needs no
    // permission, opens with the number filled in, and the person calls from there
    let calls = lex(&read(&dir.join("SimCalls.kt")));
    let place = body_of(&calls, "fun place(").unwrap();
    assert!(
        place.matches("toEmergencyDialer(").count() >= 3,
        "each way place fails for an emergency number opens another dialer"
    );
    let opens = body_of(&calls, "fun openEmergencyDialer(").expect("openEmergencyDialer");
    // ACTION_DIAL to each dialer that is not this app until one starts (SimCallRules.dialerCandidates: the system's
    // dialer first); Telecom's createLaunchEmergencyDialerIntent is a system API, which does not compile against the
    // public SDK (the phone APK's build broke on it); the fallback places no call itself
    assert!(opens.contains("Intent.ACTION_DIAL") && opens.contains("SimCallRules.dialerCandidates("));
    let tries = opens.find("for (dialer in candidates)").expect("each candidate tried");
    assert!(opens[tries..].contains("startActivity(") && opens[tries..].contains("catch (err: Exception)"));
    assert!(
        !opens.contains("placeCall") && !opens.contains("ACTION_CALL"),
        "the fallback places no call"
    );
    assert!(
        opens.contains("systemDialerPackage")
            && opens.contains("defaultDialerPackage")
            && opens.contains("context.packageName"),
        "the system's and the default dialer are asked, and this app left out"
    );
    assert!(
        !calls.code.contains("createLaunchEmergencyDialerIntent"),
        "createLaunchEmergencyDialerIntent is a system API: no app can call it"
    );
    let rules = lex(&read(&dir.join("SimCallRules.kt")));
    // an expression body: its two lines (the system's dialer before the default, this app left out)
    let at = rules
        .code
        .find("fun dialerCandidates(")
        .expect("SimCallRules.dialerCandidates");
    let order: String = rules.code[at..].lines().take(2).collect();
    assert!(order.contains("listOfNotNull(system, default)") && order.contains("it != own"));

    // the emergency centre's callback always rings: the screening's first statement lets it through
    let screening = lex(&read(&dir.join("SimScreeningService.kt")));
    let screen = body_of(&screening, "fun onScreenCall(").unwrap();
    assert!(
        screen.trim_start().starts_with("if (emergencyCallback(callDetails))"),
        "the screening asks about an emergency callback first"
    );
    let callback = body_of(&screening, "fun emergencyCallback(").unwrap();
    for wanted in [
        "PROPERTY_EMERGENCY_CALLBACK_MODE",
        "PROPERTY_NETWORK_IDENTIFIED_EMERGENCY_CALL",
        "inEmergencyWindow(",
    ] {
        assert!(
            callback.contains(wanted),
            "the screening's emergency callback has no {wanted}"
        );
    }

    // overlay taps are let through only on an emergency call's screen and the keypad of an emergency number
    let touches = lex(&read(&dir.join("ObscuredTouches.kt")));
    let for_call = body_of(&touches, "fun forCall(").expect("ObscuredTouches.forCall");
    assert!(for_call.contains("VERSION_CODES.S") && for_call.contains("= !emergency"));
    for path in &kotlin {
        let name = path.file_name().unwrap().to_string_lossy();
        if !["SimCallActivity.kt", "SimDialActivity.kt"].contains(&name.as_ref()) {
            assert!(
                !lex(&read(path)).code.contains("ObscuredTouches.forCall("),
                "{} lets overlay taps through",
                path.display()
            );
        }
    }
}

/// The phone APK's default phone app components (plans/archive/Comms-Messaging2.md §3): Telecom alone binds them, each with its
/// system permission and exported as Android's reference wants (`SimInCallService` with `BIND_INCALL_SERVICE`, its UI
/// and not its ringing, and no `INCLUDE_SELF_MANAGED_CALLS`, so the app's own calls never show twice;
/// `SimScreeningService` with `BIND_SCREENING_SERVICE`); the role's `DIAL` filters with and without `tel:`; the call
/// screen over the lock screen and not exported, as are the role's activity, the notification's receiver and the start
/// provider; the call and phone permissions are this library's (the default APK has none); and no Kotlin of the library
/// turns a component off at run time (Android takes the role from an app that does).
#[test]
fn the_phone_apps_services_are_bound_by_telecom_alone_and_its_permissions_are_the_librarys() {
    let manifest = without_xml_comments(&read(&dialer_main().join("AndroidManifest.xml")));
    for permission in [
        "android.permission.CALL_PHONE",
        "android.permission.READ_CALL_LOG",
        "android.permission.WRITE_CALL_LOG",
        "android.permission.READ_PHONE_STATE",
    ] {
        assert!(
            manifest.contains(&format!("<uses-permission android:name=\"{permission}\" />")),
            "the library does not ask for {permission}"
        );
    }
    assert!(
        !manifest.contains("ANSWER_PHONE_CALLS"),
        "Call.answer needs no ANSWER_PHONE_CALLS"
    );
    assert!(!manifest.contains("INCLUDE_SELF_MANAGED_CALLS"));

    let in_call = service_element(&manifest, ".SimInCallService");
    assert!(in_call.contains("android:exported=\"true\""));
    assert!(in_call.contains("android:permission=\"android.permission.BIND_INCALL_SERVICE\""));
    assert!(in_call.contains("<action android:name=\"android.telecom.InCallService\" />"));
    let meta = meta_data(in_call);
    assert!(meta.contains(&("android.telecom.IN_CALL_SERVICE_UI".to_string(), "true".to_string())));
    assert!(meta.contains(&(
        "android.telecom.IN_CALL_SERVICE_RINGING".to_string(),
        "false".to_string()
    )));

    let screening = service_element(&manifest, ".SimScreeningService");
    assert!(screening.contains("android:exported=\"true\""));
    assert!(screening.contains("android:permission=\"android.permission.BIND_SCREENING_SERVICE\""));
    assert!(screening.contains("<action android:name=\"android.telecom.CallScreeningService\" />"));

    let dial = element_named(&manifest, "activity", ".SimDialActivity");
    assert_eq!(
        dial.matches("<action android:name=\"android.intent.action.DIAL\" />")
            .count(),
        2
    );
    assert!(dial.contains("<data android:scheme=\"tel\" />"));
    let screen = element_named(&manifest, "activity", ".SimCallActivity");
    for wanted in [
        "android:exported=\"false\"",
        "android:showWhenLocked=\"true\"",
        "android:turnScreenOn=\"true\"",
    ] {
        assert!(screen.contains(wanted), "SimCallActivity has no {wanted}");
    }
    for (tag, name) in [
        ("activity", ".SimRoleActivity"),
        ("receiver", ".SimCallActionReceiver"),
        ("provider", ".SimDialerStart"),
    ] {
        assert!(
            element_named(&manifest, tag, name).contains("android:exported=\"false\""),
            "{name} is exported"
        );
    }

    let call_screen = lex(&read(
        &dialer_main().join("java/org/moqui/simdialer/SimCallActivity.kt"),
    ));
    let created = body_of(&call_screen, "fun onCreate(").unwrap();
    assert!(
        created.contains("setShowWhenLocked(true)")
            && created.contains("setTurnScreenOn(true)")
            && created.contains("FLAG_SHOW_WHEN_LOCKED"),
        "the call screen shows over the lock screen from Android 8.0"
    );
    for path in files_under(&dialer_main(), &|name| name.ends_with(".kt")) {
        let code = lex(&read(&path)).code;
        assert!(
            !code.contains("setComponentEnabledSetting"),
            "{} turns a component off",
            path.display()
        );
    }
}

/// The default phone app's role is asked only after the app's dialog (plans/archive/Comms-Messaging2.md §3, Taking the role):
/// Android's question (`RoleManager.createRequestRoleIntent(ROLE_DIALER)`, `ACTION_CHANGE_DEFAULT_DIALER` below Android
/// 10) is only in `SimRoleActivity.askRole`, which only the Continue of its one dialog calls; the dialog's reason says
/// emergency calls stay with the carrier; no other Kotlin of the library asks for the role.
#[test]
fn the_phone_apps_role_is_asked_only_after_a_dialog_that_says_what_it_means() {
    let dir = dialer_main().join("java/org/moqui/simdialer");
    let path = dir.join("SimRoleActivity.kt");
    let lexed = lex(&read(&path));
    let ask = body_of(&lexed, "fun askRole(").expect("askRole");
    assert!(
        ask.contains("createRequestRoleIntent(RoleManager.ROLE_DIALER)")
            && ask.contains("ACTION_CHANGE_DEFAULT_DIALER")
    );
    for asks in ["createRequestRoleIntent(", "ACTION_CHANGE_DEFAULT_DIALER"] {
        assert_eq!(lexed.code.matches(asks).count(), 1, "{asks} outside askRole");
    }
    let explain = lexed.code.find("fun explain(").expect("explain");
    let shows: Vec<usize> = lexed
        .code
        .match_indices("ObscuredTouches.show(")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(shows.len(), 1, "one dialog");
    assert!(shows[0] > explain);
    let dialog_open = shows[0] + "ObscuredTouches.show".len();
    let dialog = dialog_open..closing(&lexed, dialog_open);
    let calls: Vec<usize> = lexed
        .code
        .match_indices("askRole()")
        .map(|(at, _)| at)
        .filter(|at| !lexed.code[..*at].ends_with("fun "))
        .collect();
    assert!(!calls.is_empty(), "askRole is called");
    for at in calls {
        assert!(
            dialog.contains(&at),
            "askRole is called outside the dialog's buttons (byte {at})"
        );
    }
    let buttons = &lexed.code[dialog];
    assert!(buttons.contains(".setPositiveButton(R.string.simdialer_continue)") && buttons.contains("askRole()"));
    assert!(buttons.contains(".setMessage(R.string.simdialer_role_reason)"));
    let strings = read(&dialer_main().join("res/values/strings.xml"));
    let reason = string_resource(&strings, "simdialer_role_reason").expect("the role's reason");
    assert!(
        reason.contains("Emergency calls") && reason.contains("carrier"),
        "the role's reason does not say emergency calls stay with the carrier: {reason}"
    );
    for other in files_under(&dir, &|name| name.ends_with(".kt") && name != "SimRoleActivity.kt") {
        let code = lex(&read(&other)).code;
        assert!(
            !code.contains("createRequestRoleIntent(") && !code.contains("ACTION_CHANGE_DEFAULT_DIALER"),
            "{} asks for the role",
            other.display()
        );
    }
}

/// The phone APK's plugin libraries and the app build without each other (plans/archive/Comms-Messaging2.md §2): no Kotlin,
/// Java or resource of the app (`app/src`, its tests too) names `org.moqui.simsms` or `org.moqui.simdialer` (it would not
/// compile without the feature), and no plugin's Kotlin imports a class of the app's or is in its package (a library
/// cannot depend on `:app`; it reaches `org.moqui.mobile.Native.ensure` by reflection only). Each library is an
/// Android library of its own package on Tauri's Android API, with its keep rules for the app's release build, and its
/// crate a member of moqui-mobile's workspace that builds the library (`links`, `tauri`, `tauri-plugin`'s
/// `android_path`), an optional dependency of the app behind its feature.
#[test]
fn the_app_and_the_phone_apks_plugin_libraries_build_without_each_other() {
    let packages: Vec<String> = plugin_crates().iter().map(|plugin| plugin_package(plugin)).collect();
    assert_eq!(packages, ["org.moqui.simdialer", "org.moqui.simsms"]);
    let app_files = files_under(&android().join("app/src"), &|name| {
        name.ends_with(".kt") || name.ends_with(".java") || name.ends_with(".xml")
    });
    assert!(app_files.len() > 40, "the app's files were found");
    for path in &app_files {
        let text = read(path);
        let code = if path.extension().is_some_and(|extension| extension == "xml") {
            without_xml_comments(&text)
        } else {
            lex(&text).code
        };
        for package in &packages {
            assert!(!code.contains(package.as_str()), "{} names {package}", path.display());
        }
    }

    let mobile = read(&root().join("crates/moqui-mobile/Cargo.toml"));
    for plugin in plugin_crates() {
        let name = plugin.file_name().unwrap().to_string_lossy().into_owned();
        let package = plugin_package(&plugin);
        for (_, dir) in plugin_sets()
            .into_iter()
            .filter(|(set, _)| set.starts_with(&format!("{name}/")))
        {
            for path in files_under(&dir, &|file| file.ends_with(".kt") || file.ends_with(".java")) {
                let code = lex(&read(&path)).code;
                assert!(
                    !code.contains("import org.moqui.mobile.") && !code.contains("package org.moqui.mobile"),
                    "{} names a class of the app's",
                    path.display()
                );
                assert!(
                    code.contains(&format!("package {package}")),
                    "{} is not in {package}",
                    path.display()
                );
            }
        }
        let gradle = lex(&read(&plugin.join("android/build.gradle.kts"))).code;
        for wanted in [
            "id(\"com.android.library\")".to_string(),
            format!("namespace = \"{package}\""),
            "consumerProguardFiles(\"consumer-rules.pro\")".to_string(),
            "project(\":tauri-android\")".to_string(),
        ] {
            assert!(gradle.contains(&wanted), "{name}'s build.gradle.kts has no {wanted}");
        }
        assert!(
            !gradle.contains("project(\":app\")"),
            "{name}'s library depends on the app"
        );
        let manifest = read(&plugin.join("Cargo.toml"));
        for wanted in [
            format!("links = \"{name}\""),
            "workspace = \"../moqui-mobile\"".to_string(),
            "tauri = {".to_string(),
            "tauri-plugin = {".to_string(),
        ] {
            assert!(manifest.contains(&wanted), "{name}'s Cargo.toml has no {wanted}");
        }
        assert!(read(&plugin.join("build.rs")).contains(".android_path(\"android\")"));
        let ignored = read(&plugin.join(".gitignore"));
        assert!(ignored.contains("/android/.tauri") && ignored.contains("/android/build"));
        assert!(
            mobile.contains(&format!("{name} = {{ path = \"../{name}\", optional = true }}"))
                && mobile.contains(&format!("\"../{name}\"")),
            "{name} is not an optional dependency and a workspace member of moqui-mobile"
        );
    }
}

/// UnifiedPush on a phone without Firebase (`UnifiedPushes.kt`): the connector saves the phone's default distributor
/// unacknowledged, and a distributor acknowledges only a registration, so `registerAll` goes by the distributor saved
/// (`getSavedDistributor`), not the acknowledged one (`getAckDistributor`), or no account ever registers with it (seen
/// on the emulator with ntfy: the distributor saved with no ack and no registration, at every start).
#[test]
fn unifiedpush_registers_with_the_distributor_saved_not_only_one_that_answered() {
    let source = read(&android().join("app/src/main/java/org/moqui/mobile/UnifiedPushes.kt"));
    let body = &source[source
        .find("fun registerAll(")
        .expect("UnifiedPushes has no registerAll")..];
    let guard = &body[..body.find("Native.work").expect("registerAll registers on Native.work")];
    assert!(
        guard.contains("chosen(app) == null") && !guard.contains("distributor(app)"),
        "registerAll is guarded by the acknowledged distributor, which no registration has made yet: {guard}"
    );
    // and the app's start keeps a distributor picked but not yet answered, not the default in its place
    let start = &source[source.find("fun start(").expect("UnifiedPushes has no start")..];
    let start = &start[..start
        .find("tryUseDefaultDistributor")
        .expect("start takes the default distributor")];
    assert!(
        start.contains("chosen(app) != null") && !start.contains("distributor(app)"),
        "start goes by the acknowledged distributor, so one picked but not yet answered is replaced: {start}"
    );
    let chosen = &source[source.find("private fun chosen(").expect("UnifiedPushes has no chosen")..];
    assert!(
        chosen[..chosen.find('}').unwrap()].contains("UnifiedPush.getSavedDistributor(context)"),
        "chosen is not the connector's saved distributor"
    );
}

/// The vault's device memory key is used through BiometricPrompt (`KeyVault.kt`), whose `authenticate` throws a
/// SecurityException for an app that does not declare `USE_BIOMETRIC`: each Remember and Open from this device failed
/// before any prompt showed (seen on the emulator, Android 16).
#[test]
fn an_app_that_shows_a_biometric_prompt_declares_use_biometric() {
    let main = android().join("app/src/main");
    let prompts = std::fs::read_dir(main.join("java/org/moqui/mobile"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "kt"))
        .filter(|path| read(path).contains("BiometricPrompt.Builder("))
        .count();
    assert!(
        prompts > 0,
        "no Kotlin source shows a BiometricPrompt any more: drop this check"
    );
    let manifest = without_xml_comments(&read(&main.join("AndroidManifest.xml")));
    assert!(
        start_tags(&manifest, "uses-permission")
            .iter()
            .any(|tag| tag.contains("\"android.permission.USE_BIOMETRIC\"")),
        "USE_BIOMETRIC is not declared"
    );
}

/// The app's own end (the activity finished: backed out, or swiped from the recent apps in front) ends the process at
/// once (`Process.killProcess`, src/android.rs `end_process`), before Tauri's exit: an exit ran the C and C++ static
/// destructors while the WebView's render threads still used them, and a swipe ended in a native crash (SIGABRT
/// "pthread_mutex_lock called on a destroyed mutex" in hwuiTask, or SIGSEGV in RenderThread) three times in eight on
/// the emulator (Mobile-Desktop-Exit-Checks MD6).
#[test]
fn the_apps_own_end_kills_the_process_before_any_exit() {
    let lib = read(&root().join("crates/moqui-mobile/src/lib.rs"));
    let ended = &lib[lib
        .find("shut_down(app, \"the activity ended\")")
        .expect("lib.rs has no end of the activity")..];
    let ended = &ended[..ended
        .find("app.exit(0)")
        .expect("the activity's end has no fallback exit")];
    assert!(
        ended.contains("android::end_process()"),
        "the activity's end exits with no end_process first: {ended}"
    );
    let android = read(&root().join("crates/moqui-mobile/src/android.rs"));
    let end = &android[android.find("fn end_process(").expect("android.rs has no end_process")..];
    assert!(
        end[..end.find("\n}\n").unwrap()].contains("jni_str!(\"killProcess\")"),
        "end_process does not kill the process"
    );
}

/// A swipe from the recent apps is `REASON_USER_REQUESTED` as a force stop is, so on Android 15+ the "app was stopped"
/// notice goes by whether this process started after a force stop (`ApplicationStartInfo.wasForceStopped`): on the
/// emulator (API 36) a swipe alone showed it, though pushes still came (Mobile-Desktop-Exit-Checks MD6).
#[test]
fn a_swipe_from_the_recent_apps_is_not_told_as_a_force_stop() {
    let source = read(&android().join("app/src/main/java/org/moqui/mobile/PushCheck.kt"));
    let body = &source[source
        .find("fun forceStoppedDate(")
        .expect("PushCheck has no forceStoppedDate")..];
    let body = &body[..body.find("\n    }\n").unwrap()];
    let started = body
        .find("wasForceStopped()")
        .expect("forceStoppedDate does not ask whether the start followed a force stop");
    let exited = body
        .find("getHistoricalProcessExitReasons")
        .expect("forceStoppedDate reads no exit reasons");
    assert!(
        started < exited,
        "the start's force stop is asked after the exit reasons are taken: {body}"
    );
}

/// What calls need (notifications, the microphone) is asked after each sign-in from Rust (`account_signed_in`,
/// `android::ask_for_calls`, `CallManager.accountSignedIn`), not only at the activity's next resume, which a first
/// sign-in in the app in front does not bring (Mobile-Desktop-Exit-Checks MD6 check 3).
#[test]
fn what_calls_need_is_asked_after_a_sign_in() {
    let host = read(&root().join("crates/moqui-mobile/src/host.rs"));
    let signed = &host[host
        .find("fn account_signed_in(")
        .expect("host.rs has no account_signed_in")..];
    let guard = &signed[..signed
        .find("network_ready()")
        .expect("account_signed_in has its network guard")];
    assert!(
        guard.contains("android::ask_for_calls()"),
        "the sign-in asks nothing before its network guard: {guard}"
    );
    let manager = read(&android().join("app/src/main/java/org/moqui/mobile/CallManager.kt"));
    let asked = &manager[manager
        .find("fun accountSignedIn(")
        .expect("CallManager has no accountSignedIn")..];
    assert!(
        asked[..asked.find("\n    }\n").unwrap()].contains("askForCallsOnce()"),
        "accountSignedIn asks nothing"
    );
}

/// What calls need is asked once, also when a resume and a sign-in both ask (`askForCallsOnce`): each reads the flag
/// before its background check and sets it in the post to the main thread, so the post reads it again there before it
/// sets it, or two dialogs stack.
#[test]
fn what_calls_need_is_asked_once_when_a_resume_and_a_sign_in_both_ask() {
    let source = read(&android().join("app/src/main/java/org/moqui/mobile/MainActivity.kt"));
    let body = &source[source
        .find("fun askForCallsOnce(")
        .expect("MainActivity has no askForCallsOnce")..];
    let post = &body[body
        .find("main.post {")
        .expect("askForCallsOnce posts to the main thread")..];
    let read_at = post
        .find("getBoolean(\"askedForCalls\"")
        .expect("the post does not read askedForCalls again");
    let set_at = post
        .find("putBoolean(\"askedForCalls\", true)")
        .expect("the post does not set askedForCalls");
    assert!(read_at < set_at, "the post sets askedForCalls before it reads it");
}

/// A page's `navigator.vibrate` (Chat's swipe to reply, Send later's long press, the message sheet) answers true in
/// the WebView and vibrates nothing unless the app declares `VIBRATE` (Chromium's VibrationManagerImpl checks it): seen
/// on the emulator (Android 16, WebView 157), where only the WebView's own long-press haptic came.
#[test]
fn an_app_whose_pages_vibrate_declares_vibrate() {
    let comms = root().join("runtime/components/base/basic-comms/screen/BasicComms");
    let vibrating = files_under(&comms, &|name: &str| name.ends_with(".qvue") || name.ends_with(".js"))
        .into_iter()
        .filter(|path| read(path).contains("navigator.vibrate("))
        .count();
    assert!(
        vibrating > 0,
        "no Comms screen calls navigator.vibrate any more: drop this check"
    );
    let manifest = without_xml_comments(&read(&android().join("app/src/main/AndroidManifest.xml")));
    assert!(
        start_tags(&manifest, "uses-permission")
            .iter()
            .any(|tag| tag.contains("\"android.permission.VIBRATE\"")),
        "VIBRATE is not declared"
    );
}

/// The intents the app and its patched WebView client find an app for with `resolveActivity` (a page's file input with
/// `capture`: the camera's IMAGE_CAPTURE and VIDEO_CAPTURE) are named in the manifest's `<queries>`: Android 11 and later
/// hide the other apps from this one otherwise, so `resolveActivity` found no camera and Chat's Attach › Camera opened
/// the photo picker (seen on the emulator, Android 16: "AppsFilter … com.android.camera2 BLOCKED"). The same for
/// `ExternalLinks.openExternal`'s web link (VIEW), whose default browser it looks for when the build takes the link.
#[test]
fn every_intent_the_app_resolves_is_in_the_manifests_queries() {
    let actions = [
        ("MediaStore.ACTION_IMAGE_CAPTURE", "android.media.action.IMAGE_CAPTURE"),
        ("MediaStore.ACTION_VIDEO_CAPTURE", "android.media.action.VIDEO_CAPTURE"),
        ("Intent.ACTION_VIEW", "android.intent.action.VIEW"),
    ];
    let sources: Vec<PathBuf> = [
        android().join("app/src/main/java/org/moqui/mobile"),
        root().join("crates/moqui-mobile/patches/wry/src/android/kotlin"),
    ]
    .iter()
    .flat_map(|dir| files_under(dir, &|name: &str| name.ends_with(".kt")))
    .filter(|path| !path.to_string_lossy().contains("/generated/"))
    .collect();
    let mut resolved = Vec::new();
    for path in &sources {
        let text = read(path);
        for (at, _) in text.match_indices(".resolveActivity(") {
            let before = &text[..at];
            let intent = before
                .rfind("Intent(")
                .expect("resolveActivity with no Intent before it");
            let made = &before[intent..];
            let (_, action) = actions
                .iter()
                .find(|(constant, _)| {
                    made.starts_with(&format!("Intent({constant})")) || made.starts_with(&format!("Intent({constant},"))
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{}: an intent resolved that this check does not know: {}",
                        path.display(),
                        &made[..made.len().min(80)]
                    )
                });
            resolved.push(*action);
        }
    }
    assert!(
        !resolved.is_empty(),
        "no Kotlin source resolves an intent any more: drop this check"
    );
    let manifest = without_xml_comments(&read(&android().join("app/src/main/AndroidManifest.xml")));
    let queries = manifest
        .find("<queries>")
        .map(|start| {
            &manifest[start
                ..manifest[start..]
                    .find("</queries>")
                    .map_or(manifest.len(), |end| start + end)]
        })
        .unwrap_or("");
    for action in resolved {
        assert!(
            queries.contains(&format!("android:name=\"{action}\"")),
            "{action} is resolved but not in the manifest's <queries>"
        );
    }
}

/// Every vault session locks on SCREEN_ON as well as SCREEN_OFF, the lock before the wake is noted: Android 14 and later
/// deliver the two as one most-recent group held back while the process is cached, so a process the OS started for
/// the autofill or the provider got only the SCREEN_ON and kept its vault open past the phone's lock (the autofill
/// walk's relock, on the emulator, Android 16).
#[test]
fn the_vault_locks_on_screen_on_too() {
    let native = read(&android().join("app/src/main/java/org/moqui/mobile/Native.kt"));
    let receiver = &native[native.find("fun watchScreenOff(").expect("Native.watchScreenOff")..];
    let receiver = &receiver[..receiver
        .find("ContextCompat.registerReceiver(")
        .expect("its registration")];
    let branch = |action: &str| {
        let at = receiver
            .find(&format!("Intent.{action} ->"))
            .unwrap_or_else(|| panic!("the receiver has no branch for {action}"));
        let rest = &receiver[at..];
        let end = rest[1..].find("Intent.ACTION_").map_or(rest.len(), |next| next + 1);
        rest[..end].to_string()
    };
    assert!(branch("ACTION_SCREEN_OFF").contains("lockVault()"), "SCREEN_OFF locks");
    let on = branch("ACTION_SCREEN_ON");
    let lock = on.find("lockVault()").expect("SCREEN_ON locks the vault");
    let awake = on.find("noteAwake()").expect("SCREEN_ON notes the wake");
    assert!(lock < awake, "SCREEN_ON locks before it notes the wake");
    assert!(
        receiver.contains("addAction(Intent.ACTION_SCREEN_ON)"),
        "the receiver hears SCREEN_ON"
    );
}

/// Each browser whose site the autofill service takes is named in the manifest's `<queries>`: the service reads the
/// signing certificates of the app it fills (`AutofillFields.certificates`), which Android 11 and later hide from it
/// otherwise, and a request with none is answered with nothing (on the emulator, Android 16: "AppsFilter: interaction
/// … org.moqui.mobile -> com.android.chrome BLOCKED", no fill offered in Chrome).
#[test]
fn the_autofill_services_browsers_are_in_the_manifests_queries() {
    let manifest = without_xml_comments(&read(&android().join("app/src/main/AndroidManifest.xml")));
    let queries = manifest
        .find("<queries>")
        .map(|start| {
            &manifest[start
                ..manifest[start..]
                    .find("</queries>")
                    .map_or(manifest.len(), |end| start + end)]
        })
        .unwrap_or("");
    for browser in moqui_vault::fill::app::KNOWN_BROWSERS {
        assert!(
            queries.contains(&format!("<package android:name=\"{}\"", browser.package)),
            "{} is a known browser of the autofill service but not in the manifest's <queries>",
            browser.package
        );
    }
}

/// The WebView's renderer gone (a crash, or Android ending it for memory) mid-call: unhandled, the WebView ends the
/// app's whole process (on the emulator, Android 16: "Force finishing activity", the call's other party left hearing
/// nothing). The patched WebView client handles it (`onRenderProcessGone` answers true) and makes the activity again.
#[test]
fn the_apps_webview_client_survives_its_renderer_gone() {
    let client = read(&root().join("crates/moqui-mobile/patches/wry/src/android/kotlin/RustWebViewClient.kt"));
    let at = client
        .find("override fun onRenderProcessGone(")
        .expect("the WebView client does not handle onRenderProcessGone: the renderer's end ends the app");
    let body = &client[at..];
    let body = &body[..body.find("\n    }\n").expect("onRenderProcessGone's end")];
    assert!(
        body.contains("return true"),
        "onRenderProcessGone does not answer true: {body}"
    );
    assert!(
        body.contains(".recreate()"),
        "onRenderProcessGone does not make the activity again: {body}"
    );
    // the app's WebViews share one renderer: each client of its own handles the renderer's end too (the site sign-in's,
    // the storage reset's), or one of them unhandled ends the app all the same
    let sources: Vec<PathBuf> = files_under(&android().join("app/src/main/java/org/moqui/mobile"), &|name: &str| {
        name.ends_with(".kt")
    })
    .into_iter()
    .filter(|path| !path.to_string_lossy().contains("/generated/"))
    .collect();
    let mut clients = 0;
    for path in sources {
        let text = read(&path);
        let made = text.matches(": WebViewClient()").count();
        clients += made;
        assert!(
            text.matches("override fun onRenderProcessGone(").count() >= made,
            "{}: a WebViewClient that does not handle onRenderProcessGone",
            path.display()
        );
    }
    assert!(clients >= 2, "the app's own WebViewClients are gone: change this check");
}

/// plans/archive/Autofill-Tools.md §3.12 (AT7), static (the Android build and its device run are on a machine with the
/// toolchain): the vault's autofill service is bound by the OS alone (`BIND_AUTOFILL_SERVICE`), names its settings
/// resource, and is on only from Android 11, where the vault's device memory key opens; its unlock and picker is not
/// exported and shows no WebView, and a save request's sign-in reaches it by a token alone; the share target for text,
/// images and files is in every build's main manifest (the link hosts' build file no longer adds one), its files copied
/// off the main thread within ShareRules (Rust's caps); the Kotlin calls Rust by the names Rust exports; and the call's
/// notification offers Mute by the page's microphone.
#[test]
fn the_autofill_service_the_share_target_and_the_call_s_mute_are_declared_as_the_rust_expects() {
    let app = android().join("app");
    let main = app.join("src/main");
    let manifest = without_xml_comments(&read(&main.join("AndroidManifest.xml")));
    let service_at = manifest
        .find("android:name=\".MoquiAutofillService\"")
        .expect("the autofill service");
    let service = &manifest[manifest[..service_at].rfind("<service").unwrap()..];
    let service = &service[..service.find("</service>").unwrap()];
    assert!(attribute_values(service, "android:permission")
        .contains(&"android.permission.BIND_AUTOFILL_SERVICE".to_string()));
    assert!(service.contains("android.service.autofill.AutofillService"));
    assert!(service.contains("android:resource=\"@xml/autofill_service\""));
    assert!(attribute_values(service, "android:enabled").contains(&"@bool/autofill_enabled".to_string()));
    assert!(read(&main.join("res/xml/autofill_service.xml")).contains("<autofill-service"));
    assert!(read(&main.join("res/values/bools.xml")).contains("<bool name=\"autofill_enabled\">false</bool>"));
    assert!(read(&main.join("res/values-v30/bools.xml")).contains("<bool name=\"autofill_enabled\">true</bool>"));
    let activity_at = manifest
        .find("android:name=\".AutofillActivity\"")
        .expect("the autofill's activity");
    let activity = &manifest[manifest[..activity_at].rfind("<activity").unwrap()..];
    let activity = &activity[..activity.find("/>").unwrap()];
    assert!(attribute_values(activity, "android:exported").contains(&"false".to_string()));
    let kotlin = main.join("java/org/moqui/mobile");
    let picker = read(&kotlin.join("AutofillActivity.kt"));
    assert!(!picker.contains("android.webkit"), "the picker shows no WebView");
    assert!(
        picker.contains("ClipDescription.EXTRA_IS_SENSITIVE"),
        "a code on the clipboard is sensitive"
    );
    // the share target: SEND of text, images and files and SEND_MULTIPLE of images and files on MainActivity in the
    // main manifest, none in the link hosts' manifest
    let main_activity = &manifest[manifest.find("android:name=\".MainActivity\"").unwrap()..];
    let main_activity = &main_activity[..main_activity.find("</activity>").unwrap()];
    let filter_of = |action: &str| -> String {
        let at = main_activity
            .find(&format!("<action android:name=\"{action}\""))
            .unwrap_or_else(|| panic!("MainActivity takes {action}"));
        let filter = &main_activity[main_activity[..at].rfind("<intent-filter").unwrap()..];
        filter[..filter.find("</intent-filter>").unwrap()].to_string()
    };
    let send = filter_of("android.intent.action.SEND");
    let multiple = filter_of("android.intent.action.SEND_MULTIPLE");
    for (filter, types) in [
        (&send, &["text/plain", "image/*", "*/*"][..]),
        (&multiple, &["image/*", "*/*"][..]),
    ] {
        let declared = attribute_values(filter, "android:mimeType");
        for kind in types {
            assert!(declared.contains(&kind.to_string()), "{kind} in {filter}");
        }
    }
    assert!(!read(&app.join("build.gradle.kts")).contains("android.intent.action.SEND"));
    // a share's files: copied off the main thread, only what ShareRules allows (another app's content: address), its
    // counts and sizes Rust's, into the folder Rust takes them from
    let activity_kotlin = read(&kotlin.join("MainActivity.kt"));
    let shared = &activity_kotlin[activity_kotlin.find("private fun shared(").unwrap()..];
    let thread_at = shared
        .find("thread(name = \"moqui-share\")")
        .expect("the copy's own thread");
    assert!(shared[thread_at..].contains("SharedFiles.copy(app, streams)"));
    assert!(
        !shared[..thread_at].contains("SharedFiles.copy("),
        "never on the main thread"
    );
    let files_kotlin = lex(&read(&kotlin.join("SharedFiles.kt")));
    let copy = body_of(&files_kotlin, "fun copy(").expect("SharedFiles.copy");
    let refusal = copy.find("taken(context, uri)").expect("the refusal");
    let taken = body_of(&files_kotlin, "fun taken(").expect("SharedFiles.taken");
    assert!(taken.contains("ShareRules.refused("));
    assert!(
        refusal < copy.find("openInputStream(uri)").expect("the stream read"),
        "refused before it is read"
    );
    assert!(copy.contains("ShareRules.FILES_MAX") && copy.contains("ShareRules.fits("));
    // what another app answers a page's file field with is taken by the same rules, in wry's chrome client
    assert!(
        lex(&activity_kotlin)
            .code
            .contains("fun takesPicked(uri: android.net.Uri): Boolean = SharedFiles.taken(this, uri, picked = true)"),
        "MainActivity.takesPicked"
    );
    let chrome = lex(&read(
        &root().join("crates/moqui-mobile/patches/wry/src/android/kotlin/RustWebChromeClient.kt"),
    ));
    let chosen = body_of(&chrome, "fun showFilePicker(").expect("showFilePicker");
    assert!(chosen.contains("onReceiveValue(picked(res))") && !chosen.contains("onReceiveValue(res)"));
    let rules = read(&kotlin.join("ShareRules.kt"));
    let share_rs = read(&root().join("crates/moqui-mobile/src/share.rs"));
    assert!(rules.contains("const val FILES_MAX = 10") && share_rs.contains("pub(crate) const FILES_MAX: usize = 10;"));
    assert!(
        rules.contains("const val FILE_MAX = 20L * 1024 * 1024")
            && share_rs.contains("pub(crate) const FILE_MAX: u64 = 20 * 1024 * 1024;")
    );
    assert!(rules.contains("const val DIR = \"share\"") && share_rs.contains("folder == \"share\""));
    // the save request: the sign-in held in the process by a token, never in the intent; the fill's answer names the
    // password to save and is a dataset's authentication, whose result is the dataset AutofillActivity answers
    let service_source = lex(&read(&kotlin.join("MoquiAutofillService.kt")));
    let save = body_of(&service_source, "override fun onSaveRequest(").expect("onSaveRequest");
    assert!(
        save.contains("AutofillSave.hold(picked)") && save.contains("putExtra(AutofillActivity.EXTRA_SAVE, token)")
    );
    assert_eq!(
        save.matches("putExtra(").count(),
        2,
        "the intent holds the request and the token alone"
    );
    assert!(save.contains("callback.onSuccess(sender)"));
    let fill = body_of(&service_source, "override fun onFillRequest(").expect("onFillRequest");
    assert!(fill.contains("setSaveInfo(") && fill.contains("addDataset(locked("));
    assert!(
        !fill.contains("response.setAuthentication("),
        "a response's authentication would need a response back"
    );
    // the held sign-in: read while the activity is made anew, dropped when the person leaves or saves, and by a timer
    // whether or not the activity opened; its password to Rust as bytes apart from the JSON, read on the main thread
    // under the holder's lock before the worker runs (a drop cannot clear it first), cleared after; the answer to
    // whichever activity shows the token then
    assert!(picker.contains("AutofillSave.peek(") && !picker.contains("AutofillSave.take("));
    assert!(picker.contains("if (!isChangingConfigurations) AutofillSave.drop(token)"));
    let picker_lexed = lex(&picker);
    let save_fn = body_of(&picker_lexed, "private fun save(").expect("AutofillActivity.save");
    let work_at = save_fn.find("Native.work {").expect("the save's worker");
    assert!(save_fn[..work_at].contains("AutofillSave.passwordBytes(token)"));
    // the bytes cleared and the answer posted in the worker's finally, an Error from the native call too, so the
    // token never stays in flight
    let finally_at = save_fn[work_at..].find("finally {").expect("the worker's finally") + work_at;
    assert!(save_fn[work_at..].contains("catch (err: Throwable)"));
    assert!(
        save_fn[finally_at..].contains("password.fill(0)")
            && save_fn[finally_at..].contains("AutofillSave.done(token, done)")
    );
    assert!(!picker.contains("String(picked.password)"), "no String of the password");
    assert!(
        read(&kotlin.join("MoquiAutofillService.kt")).contains("held[token]?.let { AutofillRules.utf8(it.password) }")
    );
    let holder = body_of(&service_source, "fun hold(").expect("AutofillSave.hold");
    assert!(holder.contains("timer.postDelayed({ drop(token) }, KEEP_MS)"));
    // a rotated app's signers newest first, so Rust pins the current key
    assert!(read(&kotlin.join("MoquiAutofillService.kt"))
        .contains("signing.signingCertificateHistory.orEmpty().reversed()"));
    // the vault key's prompt over the autofill's activity, before the app's own (kept in the background too)
    assert!(read(&kotlin.join("KeyVault.kt")).contains("promptActivity?.get() ?: CallManager.appActivity()"));
    // the names Rust exports, as Kotlin declares them
    let native = read(&kotlin.join("Native.kt"));
    assert!(native.contains("external fun shared(text: String, subject: String, files: String)"));
    assert!(native.contains(
        "external fun autofill(dataDir: String, op: String, request: String, vaultId: String, itemId: String): String?"
    ));
    assert!(
        native.contains("external fun autofillSave(")
            && native.contains("name: String, username: String, password: ByteArray,")
    );
    let rust = read(&root().join("crates/moqui-mobile/src/native.rs"));
    for name in [
        "Java_org_moqui_mobile_Native_shared",
        "Java_org_moqui_mobile_Native_autofill<",
        "Java_org_moqui_mobile_Native_autofillSave<",
    ] {
        assert!(rust.contains(name), "{name}");
    }
    assert!(read(&kotlin.join("CallManager.kt")).contains("fun pageCallMute(id: String, notice: String)"));
    let service_kotlin = read(&kotlin.join("CallService.kt"));
    assert!(service_kotlin.contains(".setAction(ACTION_MUTE)") && service_kotlin.contains("CallManager.muteNotice("));
}

/// plans/archive/Autofill-Tools.md §3.12, §3.13 (the Credential Manager provider), static: the provider is bound by the OS
/// alone (`BIND_CREDENTIAL_PROVIDER_SERVICE`), found by Credential Manager's intent filter, declares passwords and
/// passkeys in its `android.credentials.provider` resource, and is on only from Android 14 (API 34); its activity is
/// not exported and shows no WebView; a browser's origin is read only through `getOrigin` against Rust's allowlist,
/// and an app that set an origin without being on it is said to Rust as refused; the entries' pending intents are
/// mutable (the OS adds the request) and never one-shot; the Kotlin calls Rust by the name Rust exports.
#[test]
fn the_credential_provider_is_bound_by_the_os_alone_from_android_14() {
    let app = android().join("app");
    let main = app.join("src/main");
    let manifest = without_xml_comments(&read(&main.join("AndroidManifest.xml")));
    let service_at = manifest
        .find("android:name=\".MoquiCredentialProviderService\"")
        .expect("the credential provider");
    let service = &manifest[manifest[..service_at].rfind("<service").unwrap()..];
    let service = &service[..service.find("</service>").unwrap()];
    assert_eq!(
        attribute_values(service, "android:permission"),
        ["android.permission.BIND_CREDENTIAL_PROVIDER_SERVICE"]
    );
    assert!(service.contains("<action android:name=\"android.service.credentials.CredentialProviderService\""));
    let meta = start_tags(service, "meta-data");
    assert!(meta.iter().any(|tag| {
        attribute_values(tag, "android:name") == ["android.credentials.provider"]
            && attribute_values(tag, "android:resource") == ["@xml/credential_provider"]
    }));
    assert_eq!(
        attribute_values(service, "android:enabled"),
        ["@bool/credential_provider_enabled"]
    );
    let provider = without_xml_comments(&read(&main.join("res/xml/credential_provider.xml")));
    assert!(provider.contains("<credential-provider"));
    assert!(provider.contains("<capability name=\"android.credentials.TYPE_PASSWORD_CREDENTIAL\""));
    assert!(provider.contains("<capability name=\"androidx.credentials.TYPE_PUBLIC_KEY_CREDENTIAL\""));
    let off = without_xml_comments(&read(&main.join("res/values/bools.xml")));
    assert!(off.contains("<bool name=\"credential_provider_enabled\">false</bool>"));
    let on = without_xml_comments(&read(&main.join("res/values-v34/bools.xml")));
    assert!(on.contains("<bool name=\"credential_provider_enabled\">true</bool>"));
    for older in ["values-v30", "values-v31", "values-v33"] {
        let path = main.join("res").join(older).join("bools.xml");
        if path.exists() {
            assert!(
                !read(&path).contains("credential_provider_enabled"),
                "on only from API 34: {older}"
            );
        }
    }
    let activity_at = manifest
        .find("android:name=\".CredentialActivity\"")
        .expect("the provider's activity");
    let activity = &manifest[manifest[..activity_at].rfind("<activity").unwrap()..];
    let activity = &activity[..activity.find("/>").unwrap()];
    assert_eq!(attribute_values(activity, "android:exported"), ["false"]);
    assert!(!activity.contains("<intent-filter"));
    let gradle = read(&app.join("build.gradle.kts"));
    assert!(gradle.contains("implementation(\"androidx.credentials:credentials:"));
    assert!(
        !gradle.contains("credentials-play-services-auth"),
        "the provider needs no Google Play services"
    );
    let kotlin = main.join("java/org/moqui/mobile");
    let activity_kotlin = read(&kotlin.join("CredentialActivity.kt"));
    assert!(
        !activity_kotlin.contains("android.webkit"),
        "the activity shows no WebView"
    );
    assert!(activity_kotlin.contains("ObscuredTouches.refuse(window.decorView)"));
    assert!(activity_kotlin.contains("@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)"));
    let service_kotlin = read(&kotlin.join("MoquiCredentialProviderService.kt"));
    assert!(service_kotlin.contains("@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)"));
    // the origin only by getOrigin against Rust's allowlist; a caller that set one and is not on it is refused
    let service_lexed = lex(&service_kotlin);
    let caller = body_of(&service_lexed, "fun json(").expect("CredentialCaller.json");
    assert!(caller.contains("info.getOrigin(allowlist(context))"));
    assert!(
        caller.contains("catch (err: IllegalStateException)") && caller.contains("json.put(\"originRefused\", true)")
    );
    assert!(service_kotlin.contains("Native.passkey(Native.dataDir(context), \"allowlist\""));
    // the pending intents: mutable, so the OS can add the request, and not one-shot (a pick may be made again)
    let pending = body_of(&service_lexed, "fun pending(").expect("CredentialEntries.pending");
    assert!(pending.contains("PendingIntent.FLAG_MUTABLE"));
    assert!(!service_kotlin.contains("FLAG_ONE_SHOT"));
    assert!(pending.contains("CredentialRules.requestCode("));
    assert!(
        pending.contains(".setIdentifier(CredentialRules.identifier(mode, kind, vaultId, itemId, option))"),
        "each entry its own pending intent, whatever the request code's hash"
    );
    // the passkey says its user was verified only after a verification at this use, and an operation runs once over
    // a remake of the activity
    let activity_lexed = lex(&activity_kotlin);
    let verified = body_of(&activity_lexed, "private fun verified(").expect("CredentialActivity.verified");
    // the prompt over this activity, named, not KeyVault.promptActivity (set only once it is resumed)
    assert!(verified.contains("if (unlockedHere) return true") && verified.contains("KeyVault.verify(this, reason)"));
    assert!(activity_kotlin.contains("CredentialFlight.begin(token)"));
    assert!(activity_kotlin.contains("CredentialFlight.attach(token, this)?.let { end(it); return }"));
    assert!(attribute_values(activity, "android:configChanges")
        .first()
        .is_some_and(|changes| changes.contains("orientation") && changes.contains("screenSize")));
    assert!(read(&root().join("crates/moqui-mobile/src/passkey.rs"))
        .contains("let user_verified = json[\"userVerified\"] == json!(true);"));
    // the name Rust exports, as Kotlin declares it
    let native = read(&kotlin.join("Native.kt"));
    assert!(native.contains(
        "external fun passkey(dataDir: String, op: String, request: String, vaultId: String, itemId: String): String?"
    ));
    let rust = read(&root().join("crates/moqui-mobile/src/native.rs"));
    assert!(rust.contains("Java_org_moqui_mobile_Native_passkey<"));
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-STORAGE-2 (docs/security/proofs/clients/README.md), static: none of the
/// app's files go to a cloud backup or to another device. The application refuses backups (`allowBackup`, and
/// `fullBackupContent` for before Android 12), its rules for Android 12 and later leave out every domain both ways, and
/// no other manifest a build merges says otherwise.
#[test]
fn nothing_of_the_android_app_is_backed_up_or_moved_to_another_device() {
    let main = android().join("app/src/main");
    let manifest = without_xml_comments(&read(&main.join("AndroidManifest.xml")));
    let application = start_tags(&manifest, "application");
    assert_eq!(application.len(), 1);
    for (attribute, value) in [
        ("android:allowBackup", "false"),
        ("android:fullBackupContent", "false"),
        ("android:dataExtractionRules", "@xml/data_extraction_rules"),
    ] {
        assert_eq!(attribute_values(application[0], attribute), [value], "{attribute}");
    }
    for (name, dir) in every_set() {
        let path = dir.join("AndroidManifest.xml");
        if name == "main" || !path.exists() {
            continue;
        }
        let xml = without_xml_comments(&read(&path));
        for attribute in [
            "android:allowBackup",
            "android:fullBackupContent",
            "android:dataExtractionRules",
        ] {
            assert!(!xml.contains(attribute), "{}: {attribute}", path.display());
        }
    }
    let rules = without_xml_comments(&read(&main.join("res/xml/data_extraction_rules.xml")));
    assert!(!rules.contains("<include"), "a domain is let out: {rules}");
    for way in ["cloud-backup", "device-transfer"] {
        let part = rules
            .split_once(&format!("<{way}>"))
            .and_then(|(_, rest)| rest.split_once(&format!("</{way}>")))
            .map(|(part, _)| part)
            .unwrap_or_else(|| panic!("no {way} in {rules}"));
        let excluded = start_tags(part, "exclude");
        for domain in ["root", "file", "database", "sharedpref", "external"] {
            assert!(
                excluded
                    .iter()
                    .any(|tag| attribute_values(tag, "domain") == [domain] && attribute_values(tag, "path") == ["."]),
                "{way} lets {domain} out: {part}"
            );
        }
    }
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-PLATFORM-1 (docs/security/proofs/clients/README.md), static: every component
/// of the app and of the phone APK's libraries says whether other apps reach it, and those that they do are the ones
/// named here, each with the system permission a caller needs. The ones with none are the app's own page (whose links are
/// proven one by one, `src/lib.rs`), the two services Android's account and sync managers bind, and the activities that
/// Android's SMS and phone roles ask to be open. A new one belongs in this list with the reason another app may call it.
#[test]
fn other_apps_reach_only_the_components_named_here() {
    let expected = [
        ("debug", ".DebugRingReceiver", "android.permission.DUMP"),
        (
            "main",
            ".CallConnectionService",
            "android.permission.BIND_TELECOM_CONNECTION_SERVICE",
        ),
        ("main", ".ContactsAuthenticatorService", ""),
        ("main", ".ContactsSyncService", ""),
        ("main", ".MainActivity", ""),
        (
            "main",
            ".MoquiAutofillService",
            "android.permission.BIND_AUTOFILL_SERVICE",
        ),
        (
            "main",
            ".MoquiCredentialProviderService",
            "android.permission.BIND_CREDENTIAL_PROVIDER_SERVICE",
        ),
        ("tauri-plugin-sim-dialer/main", ".SimDialActivity", ""),
        (
            "tauri-plugin-sim-dialer/main",
            ".SimInCallService",
            "android.permission.BIND_INCALL_SERVICE",
        ),
        (
            "tauri-plugin-sim-dialer/main",
            ".SimScreeningService",
            "android.permission.BIND_SCREENING_SERVICE",
        ),
        (
            "tauri-plugin-sim-sms/main",
            "org.moqui.simsms.MmsDeliverReceiver",
            "android.permission.BROADCAST_WAP_PUSH",
        ),
        ("tauri-plugin-sim-sms/main", "org.moqui.simsms.SimComposeActivity", ""),
        (
            "tauri-plugin-sim-sms/main",
            "org.moqui.simsms.SimRespondService",
            "android.permission.SEND_RESPOND_VIA_MESSAGE",
        ),
        (
            "tauri-plugin-sim-sms/main",
            "org.moqui.simsms.SmsDeliverReceiver",
            "android.permission.BROADCAST_SMS",
        ),
    ];
    let mut reached = Vec::new();
    for (set, dir) in every_set() {
        let path = dir.join("AndroidManifest.xml");
        if !path.exists() {
            continue;
        }
        let xml = without_xml_comments(&read(&path));
        for kind in ["activity", "activity-alias", "service", "receiver", "provider"] {
            for tag in start_tags(&xml, kind) {
                let one = |name: &str| attribute_values(tag, name).into_iter().next().unwrap_or_default();
                let name = one("android:name");
                match one("android:exported").as_str() {
                    "true" => reached.push((set.clone(), name, one("android:permission"))),
                    "false" => {}
                    other => panic!("{}: {name} says exported=\"{other}\"", path.display()),
                }
            }
        }
    }
    reached.sort();
    let expected: Vec<(String, String, String)> = expected
        .iter()
        .map(|(set, name, permission)| (set.to_string(), name.to_string(), permission.to_string()))
        .collect();
    assert_eq!(reached, expected);
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-PLATFORM-1, static: a pending intent another app holds is one it cannot
/// change, but where Android itself fills in the answer: a chat notification's Reply, the autofill and the credential
/// provider's unlock, the USB permission's outcome and an SMS's result. Each file that makes such a one is named here
/// with how many, and gives it a target of the app's own, so what is filled in goes nowhere else.
#[test]
fn a_pending_intent_can_be_filled_in_only_where_android_answers_by_it() {
    let expected = [
        ("ChatNotifications.kt", 1, "ChatActionReceiver::class.java"),
        (
            "MeshRadio.kt",
            1,
            "Intent(ACTION_USB_PERMISSION).setPackage(context.packageName)",
        ),
        ("MoquiAutofillService.kt", 1, "AutofillActivity::class.java"),
        ("MoquiCredentialProviderService.kt", 1, "CredentialActivity::class.java"),
        ("SimSms.kt", 1, "SimSentReceiver::class.java"),
    ];
    let mut found = Vec::new();
    let mut made = 0;
    for (_, dir) in every_set() {
        for path in files_under(&dir, &|file| file.ends_with(".kt")) {
            let lexed = lex(&read(&path));
            made += lexed.bare.matches("PendingIntent.get").count();
            let mutable = lexed.bare.matches("FLAG_MUTABLE").count();
            if mutable > 0 {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let target = expected
                    .iter()
                    .find(|(file, ..)| *file == name)
                    .map(|(.., target)| *target);
                let target =
                    target.unwrap_or_else(|| panic!("{}: a pending intent others may fill in", path.display()));
                assert!(lexed.code.contains(target), "{}: no {target}", path.display());
                found.push((name, mutable));
            }
        }
    }
    assert!(made > 20, "the app's pending intents were found: {made}");
    found.sort();
    let expected: Vec<(String, usize)> = expected
        .iter()
        .map(|(name, count, _)| (name.to_string(), *count))
        .collect();
    assert_eq!(found, expected);
}

/// The least Android the app installs on (Android 8.0) and the one it is built for (Android 17). Raising them is a
/// change here too; the least is under MASVS-CODE-1's L2 (SEC-CLI-116).
const MIN_SDK: u32 = 26;
const TARGET_SDK: u32 = 37;

/// The Gradle files of the app and of the phone APK's libraries, but those the Tauri CLI writes at each build
/// (`tauri.settings.gradle`, `tauri.build.gradle.kts`, git-ignored: they only include its plugins' projects).
fn gradle_files() -> Vec<PathBuf> {
    let gradle =
        |name: &str| (name.ends_with(".gradle") || name.ends_with(".gradle.kts")) && !name.starts_with("tauri.");
    let mut files = files_under(&android(), &gradle);
    for plugin in plugin_crates() {
        files.extend(files_under(&plugin.join("android"), &gradle));
    }
    assert!(files.len() >= 6, "the Gradle files were found: {files:?}");
    files
}

/// What `code` sets each of its names that start with `prefix` to (`minSdk = 26`), as written, with the name.
fn settings_of(code: &str, prefix: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (at, _) in code.match_indices(prefix) {
        if code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let line = code[at..].lines().next().unwrap_or_default();
        let end = line
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(line.len());
        let value = line[end..].trim().trim_start_matches('=').trim();
        found.push((line[..end].to_string(), value.to_string()));
    }
    found
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-CODE-1 (docs/security/proofs/clients/README.md), static: the app and the
/// phone APK's libraries install on no Android older than [`MIN_SDK`] and are built for [`TARGET_SDK`], each set once,
/// in plain numbers, and Tauri's own minimum is the same. No manifest sets or overrides one (`<uses-sdk>`).
#[test]
fn the_android_app_installs_on_and_is_built_for_no_older_android_than_named_here() {
    let one = |path: &Path, prefix: &str, name: &str, least: u32| {
        let set = settings_of(&lex(&read(path)).code, prefix);
        assert!(
            set.len() == 1 && set[0].0 == name,
            "{}: one {name}, and no other {prefix}*: {set:?}",
            path.display()
        );
        let value: u32 = set[0]
            .1
            .parse()
            .unwrap_or_else(|_| panic!("{}: {name} is no plain number: {}", path.display(), set[0].1));
        assert!(value >= least, "{}: {name} {value} is under {least}", path.display());
        value
    };
    let app = android().join("app/build.gradle.kts");
    let min = one(&app, "minSdk", "minSdk", MIN_SDK);
    let target = one(&app, "targetSdk", "targetSdk", TARGET_SDK);
    let compile = one(&app, "compileSdk", "compileSdk", TARGET_SDK);
    assert!(compile >= target, "built with {compile} for {target}");
    let libraries: Vec<PathBuf> = plugin_crates()
        .iter()
        .map(|plugin| plugin.join("android/build.gradle.kts"))
        .collect();
    for library in &libraries {
        assert_eq!(one(library, "minSdk", "minSdk", MIN_SDK), min, "{}", library.display());
        one(library, "compileSdk", "compileSdk", TARGET_SDK);
    }
    for path in gradle_files() {
        if path != app && !libraries.contains(&path) {
            let code = lex(&read(&path)).code;
            for prefix in ["minSdk", "targetSdk", "compileSdk"] {
                assert!(settings_of(&code, prefix).is_empty(), "{}: {prefix}", path.display());
            }
        }
    }
    let conf: serde_json::Value =
        serde_json::from_str(&read(&root().join("crates/moqui-mobile/tauri.conf.json"))).unwrap();
    assert_eq!(conf["bundle"]["android"]["minSdkVersion"], min, "tauri.conf.json");
    for (_, dir) in every_set() {
        let path = dir.join("AndroidManifest.xml");
        if path.exists() {
            assert!(
                !without_xml_comments(&read(&path)).contains("<uses-sdk"),
                "{}",
                path.display()
            );
        }
    }
}

/// The dependencies named with no version in the Gradle files, each with what pins it instead.
const UNVERSIONED: [(&str, &str); 3] = [
    // the version of the Rust crate it belongs to, in the committed crates/moqui-mobile/Cargo.lock
    (
        "org.rustls:rustls-platform-verifier",
        "useVersion(rustlsPlatformVerifierVersion.get())",
    ),
    // Firebase's bill of materials, itself at a version
    (
        "com.google.firebase:firebase-messaging",
        "platform(\"com.google.firebase:firebase-bom:",
    ),
    (
        "com.google.firebase:firebase-installations",
        "platform(\"com.google.firebase:firebase-bom:",
    ),
];

/// Whether `version` is one release: it starts with a digit and has no range, `+`, variable or `SNAPSHOT`
/// (`latest.release` and the like start with a letter).
fn pinned(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !version.to_ascii_lowercase().contains("snapshot")
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-CODE-3 (docs/security/proofs/clients/README.md), static: every library
/// and plugin the Gradle files name is at one release, so a build takes no version its review did not: no dynamic
/// version (`1.+`, a range, `latest.release`), no `SNAPSHOT`, none from a variable. The ones with no version are
/// [`UNVERSIONED`]. The Maven archive rustls-platform-verifier keeps on GitHub is read at a commit, not a branch.
#[test]
fn every_gradle_dependency_of_the_android_app_is_pinned_to_one_release() {
    let mut named = 0;
    let mut unversioned = Vec::new();
    for path in gradle_files() {
        let lexed = lex(&read(&path));
        let shown = path.display();
        if path.extension().is_some_and(|extension| extension == "gradle") {
            // Groovy, whose strings lex does not read: the project's settings, which name none
            assert!(!lexed.code.contains("dependencies"), "{shown} names dependencies");
            continue;
        }
        for (at, _) in lexed.bare.match_indices("dependencies {") {
            let (open, close) = block_around(&lexed, at + "dependencies {".len()).unwrap();
            let (code, bare) = (&lexed.code[open..close], &lexed.bare[open..close]);
            for other in ["group =", "version", "strictly", "isChanging"] {
                assert!(
                    !bare.contains(other),
                    "{shown}: a dependency not written group:name:version ({other})"
                );
            }
            let quotes: Vec<usize> = bare.match_indices('"').map(|(quote, _)| quote).collect();
            for pair in quotes.chunks(2) {
                let text = &code[pair[0] + 1..pair[1]];
                // `:tauri-android` is a project of this build, `*.aar` a build's own files
                if text.starts_with(':') || !text.contains(':') {
                    continue;
                }
                named += 1;
                match text.splitn(3, ':').collect::<Vec<_>>()[..] {
                    [_, _, version] => assert!(pinned(version), "{shown}: {text} is not one release"),
                    _ => {
                        let pin = UNVERSIONED
                            .iter()
                            .find(|(name, _)| *name == text)
                            .map(|(_, pin)| *pin)
                            .unwrap_or_else(|| panic!("{shown}: {text} has no version"));
                        assert!(lexed.code.contains(pin), "{shown}: {text} without {pin}");
                        unversioned.push(text.to_string());
                    }
                }
            }
        }
        // `id("...") version "..."` of a plugins block
        for (at, _) in lexed.bare.match_indices(") version \"") {
            let version = lexed.code[at..].split('"').nth(1).unwrap_or_default();
            assert!(pinned(version), "{shown}: a plugin at {version}");
        }
        let moved = lexed.code.matches("useVersion(").count();
        let from_lock = lexed.code.matches(UNVERSIONED[0].1).count();
        assert_eq!(moved, from_lock, "{shown}: a version set by a rule");
    }
    assert!(named >= 20, "the dependencies were found: {named}");
    unversioned.sort();
    let mut expected: Vec<&str> = UNVERSIONED.iter().map(|(name, _)| *name).collect();
    expected.sort_unstable();
    assert_eq!(unversioned, expected);
    assert!(pinned("1.2.0-alpha03") && !pinned("1.+") && !pinned("[1.0,2.0)") && !pinned("latest.release"));
    assert!(!pinned("1.0-SNAPSHOT") && !pinned("$version") && !pinned(""));

    let app = lex(&read(&android().join("app/build.gradle.kts"))).code;
    assert!(app.contains("lockFile.set(layout.projectDirectory.file(\"../../../Cargo.lock\"))"));
    let commit = app
        .split_once("\"https://github.com/rustls/rustls-platform-verifier/raw/\" +")
        .and_then(|(_, rest)| rest.split('"').nth(1))
        .and_then(|path| path.split('/').next())
        .expect("the rustls-platform-verifier archive");
    assert!(
        commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "the archive is read at {commit}, not a commit"
    );
    let catalogs = files_under(&android(), &|name| name.ends_with(".versions.toml"));
    assert!(
        catalogs.is_empty(),
        "a version catalog this test does not read: {catalogs:?}"
    );
}

/// Every permission a manifest of the app or of the phone APK's libraries asks for: the source set, the permission
/// (`android.permission.` left out), the last Android it is asked on when it has one, and what it is for.
const PERMISSIONS: &[(&str, &str, &str, &str)] = &[
    ("main", "INTERNET", "", "the user's server, over TLS"),
    (
        "main",
        "POST_NOTIFICATIONS",
        "",
        "messages, mentions and calls told with the app closed",
    ),
    (
        "main",
        "USE_FULL_SCREEN_INTENT",
        "",
        "an incoming call over the lock screen",
    ),
    (
        "main",
        "MANAGE_OWN_CALLS",
        "",
        "the app's calls told to Telecom, so they do not cross the phone's own",
    ),
    (
        "main",
        "FOREGROUND_SERVICE",
        "",
        "what each service type below needs too",
    ),
    ("main", "FOREGROUND_SERVICE_PHONE_CALL", "", "an ongoing call"),
    (
        "main",
        "FOREGROUND_SERVICE_MICROPHONE",
        "",
        "a call's microphone when the app is left",
    ),
    (
        "main",
        "FOREGROUND_SERVICE_CAMERA",
        "",
        "a call's camera when the app is left",
    ),
    (
        "main",
        "FOREGROUND_SERVICE_MEDIA_PROJECTION",
        "",
        "the screen shared in a call",
    ),
    (
        "main",
        "FOREGROUND_SERVICE_MEDIA_PLAYBACK",
        "",
        "a page's audio or video in the background",
    ),
    ("main", "WAKE_LOCK", "", "the screen off at the ear in a voice call"),
    (
        "main",
        "RECORD_AUDIO",
        "",
        "calls, and what a page of the app's records",
    ),
    ("main", "CAMERA", "", "video calls, and photos and videos taken to send"),
    (
        "main",
        "MODIFY_AUDIO_SETTINGS",
        "",
        "a call's speaker, earpiece or headset",
    ),
    (
        "main",
        "REQUEST_IGNORE_BATTERY_OPTIMIZATIONS",
        "",
        "pushes that arrive while the phone sleeps, from the user's tap",
    ),
    ("main", "ACCESS_NETWORK_STATE", "", "a call moved to another network"),
    (
        "main",
        "CHANGE_WIFI_MULTICAST_STATE",
        "",
        "the server found on the local network",
    ),
    (
        "main",
        "READ_CONTACTS",
        "",
        "names and search on the phone, and the contacts sync",
    ),
    (
        "main",
        "WRITE_CONTACTS",
        "",
        "the contacts sync, once the user turns it on",
    ),
    ("main", "READ_SYNC_SETTINGS", "", "the contacts sync's schedule"),
    ("main", "WRITE_SYNC_SETTINGS", "", "the contacts sync's schedule"),
    ("main", "READ_SYNC_STATS", "", "the contacts sync's last run"),
    (
        "main",
        "READ_PHONE_NUMBERS",
        "34",
        "whether the app's calling account is on, which Android 12 to 14 tell only with it",
    ),
    (
        "main",
        "ACCESS_COARSE_LOCATION",
        "",
        "a place or a live location the user shares",
    ),
    (
        "main",
        "ACCESS_FINE_LOCATION",
        "",
        "the same, exact; and a Bluetooth scan before Android 12",
    ),
    (
        "main",
        "FOREGROUND_SERVICE_LOCATION",
        "",
        "a live location share while it lasts",
    ),
    (
        "main",
        "ACCESS_BACKGROUND_LOCATION",
        "",
        "a share resumed after the phone restarts",
    ),
    (
        "main",
        "RECEIVE_BOOT_COMPLETED",
        "",
        "a share resumed after the phone restarts",
    ),
    (
        "main",
        "ACCESS_LOCAL_NETWORK",
        "",
        "from Android 17, a server or the user's Wi-Fi mesh radio on the local network",
    ),
    (
        "main",
        "HIDE_OVERLAY_WINDOWS",
        "",
        "no other app's window over the live location confirmation",
    ),
    (
        "main",
        "USE_BIOMETRIC",
        "",
        "the vault's device memory opened with the phone's lock",
    ),
    ("main", "VIBRATE", "", "a page's vibration"),
    ("main", "BLUETOOTH", "30", "the user's mesh radio, before Android 12"),
    (
        "main",
        "BLUETOOTH_ADMIN",
        "30",
        "the scan for the user's mesh radio, before Android 12",
    ),
    (
        "main",
        "BLUETOOTH_SCAN",
        "",
        "the scan for the user's mesh radio, never for the location",
    ),
    (
        "main",
        "BLUETOOTH_CONNECT",
        "",
        "the connection to the user's mesh radio",
    ),
    (
        "main",
        "FOREGROUND_SERVICE_CONNECTED_DEVICE",
        "",
        "a mesh radio the user keeps in the background",
    ),
    (
        "main",
        "CHANGE_NETWORK_STATE",
        "",
        "what Android 14 asks of the service of a Wi-Fi mesh radio",
    ),
    (
        "tauri-plugin-sim-dialer/main",
        "CALL_PHONE",
        "",
        "a call placed on the SIM",
    ),
    (
        "tauri-plugin-sim-dialer/main",
        "READ_CALL_LOG",
        "",
        "the phone's calls in the app",
    ),
    (
        "tauri-plugin-sim-dialer/main",
        "WRITE_CALL_LOG",
        "",
        "the phone's calls in the app",
    ),
    (
        "tauri-plugin-sim-dialer/main",
        "READ_PHONE_STATE",
        "",
        "the SIMs to call from",
    ),
    ("tauri-plugin-sim-sms/main", "SEND_SMS", "", "the SMS role"),
    ("tauri-plugin-sim-sms/main", "RECEIVE_SMS", "", "the SMS role"),
    ("tauri-plugin-sim-sms/main", "READ_SMS", "", "the SMS role"),
    ("tauri-plugin-sim-sms/main", "RECEIVE_MMS", "", "the SMS role"),
    ("tauri-plugin-sim-sms/main", "RECEIVE_WAP_PUSH", "", "the SMS role"),
    (
        "tauri-plugin-sim-sms/main",
        "READ_PHONE_STATE",
        "",
        "the SIMs a text goes from",
    ),
];

/// The permissions of the manifest `xml`, `android.permission.` left out, with their `maxSdkVersion` or empty; one a
/// library asks for and the manifest takes out (`tools:node="remove"`) is none.
fn permissions_of(xml: &str) -> Vec<(String, String)> {
    ["uses-permission", "uses-permission-sdk-23"]
        .iter()
        .flat_map(|element| start_tags(xml, element))
        .filter(|tag| attribute_values(tag, "tools:node") != ["remove"])
        .map(|tag| {
            let one = |name: &str| attribute_values(tag, name).into_iter().next().unwrap_or_default();
            let name = one("android:name");
            let short = name.strip_prefix("android.permission.").unwrap_or(&name).to_string();
            (short, one("android:maxSdkVersion"))
        })
        .collect()
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-PRIVACY-1 (docs/security/proofs/clients/README.md), static: the app's
/// manifests and the phone APK's libraries' ask for the permissions of [`PERMISSIONS`] and no other, so a new one is
/// listed there with its reason first. The scan for Bluetooth radios stays declared as never for the location. What
/// the Maven libraries' own manifests add to a built APK is not seen here (docs/Signed-Builds.md, the merged manifest).
#[test]
fn the_android_app_asks_for_no_permission_but_those_listed_here_with_their_reason() {
    let mut asked = Vec::new();
    for (set, dir) in every_set() {
        let path = dir.join("AndroidManifest.xml");
        if !path.exists() {
            continue;
        }
        let xml = without_xml_comments(&read(&path));
        for tag in start_tags(&xml, "uses-permission") {
            if attribute_values(tag, "android:name") == ["android.permission.BLUETOOTH_SCAN"] {
                assert_eq!(
                    attribute_values(tag, "android:usesPermissionFlags"),
                    ["neverForLocation"]
                );
            }
        }
        asked.extend(
            permissions_of(&xml)
                .into_iter()
                .map(|(name, max)| (set.clone(), name, max)),
        );
    }
    // the links' manifest is written by the build
    assert!(!lex(&read(&android().join("app/build.gradle.kts")))
        .code
        .contains("uses-permission"));
    asked.sort();
    let mut listed: Vec<(String, String, String)> = PERMISSIONS
        .iter()
        .map(|(set, name, max, _)| (set.to_string(), name.to_string(), max.to_string()))
        .collect();
    listed.sort();
    let unlisted: Vec<_> = asked.iter().filter(|one| !listed.contains(one)).collect();
    assert!(
        unlisted.is_empty(),
        "asked for and not in PERMISSIONS with a reason: {unlisted:?}"
    );
    let gone: Vec<_> = listed.iter().filter(|one| !asked.contains(one)).collect();
    assert!(gone.is_empty(), "in PERMISSIONS and not asked for: {gone:?}");
}

/// Android's runtime permissions (protection level `dangerous`), `android.permission.` left out, from the platform's own
/// manifest at API 37 (`aapt2 dump xmltree <sdk>/platforms/android-37.0/android.jar --file AndroidManifest.xml`).
const RUNTIME_PERMISSIONS: [&str; 44] = [
    "READ_CONTACTS",
    "WRITE_CONTACTS",
    "READ_CALENDAR",
    "WRITE_CALENDAR",
    "SEND_SMS",
    "RECEIVE_SMS",
    "READ_SMS",
    "RECEIVE_WAP_PUSH",
    "RECEIVE_MMS",
    "READ_CELL_BROADCASTS",
    "READ_EXTERNAL_STORAGE",
    "READ_MEDIA_AUDIO",
    "READ_MEDIA_VIDEO",
    "READ_MEDIA_IMAGES",
    "READ_MEDIA_VISUAL_USER_SELECTED",
    "WRITE_EXTERNAL_STORAGE",
    "ACCESS_MEDIA_LOCATION",
    "ACCESS_FINE_LOCATION",
    "ACCESS_COARSE_LOCATION",
    "ACCESS_BACKGROUND_LOCATION",
    "READ_CALL_LOG",
    "WRITE_CALL_LOG",
    "PROCESS_OUTGOING_CALLS",
    "READ_PHONE_STATE",
    "READ_PHONE_NUMBERS",
    "CALL_PHONE",
    "com.android.voicemail.permission.ADD_VOICEMAIL",
    "USE_SIP",
    "ANSWER_PHONE_CALLS",
    "ACCEPT_HANDOVER",
    "RECORD_AUDIO",
    "ACTIVITY_RECOGNITION",
    "CAMERA",
    "BODY_SENSORS",
    "BODY_SENSORS_BACKGROUND",
    "POST_NOTIFICATIONS",
    "BLUETOOTH_SCAN",
    "BLUETOOTH_CONNECT",
    "BLUETOOTH_ADVERTISE",
    "UWB_RANGING",
    "NEARBY_WIFI_DEVICES",
    "ACCESS_LOCAL_NETWORK",
    "RANGING",
    "GET_ACCOUNTS",
];

/// The security proof of OWASP MASVS v2.1.0 MASVS-PRIVACY-3 (docs/security/proofs/clients/README.md), static: each
/// permission the default APK asks the person for (Android's `dangerous` ones) is named in what the project declares to
/// Google Play, the Declarations and Data safety entries of docs/Signed-Builds.md, which say what it reads and what is sent.
#[test]
fn each_permission_the_person_is_asked_for_is_named_in_the_play_declarations() {
    let guide = read(&root().join("docs/Signed-Builds.md"));
    let entry = |name: &str| {
        let start = format!("\n- **{name}");
        let (_, rest) = guide.split_once(&start).unwrap_or_else(|| panic!("no {name} entry"));
        rest.split("\n- **").next().unwrap_or_default().to_string()
    };
    let declared = entry("Declarations:**") + &entry("Data safety**");
    let mut runtime = 0;
    for (name, dir) in source_sets() {
        let path = dir.join("AndroidManifest.xml");
        if !path.exists() {
            continue;
        }
        for (permission, _) in permissions_of(&without_xml_comments(&read(&path))) {
            // health data's are runtime permissions too, in a group of their own
            if RUNTIME_PERMISSIONS.contains(&permission.as_str()) || permission.starts_with("health.") {
                runtime += 1;
                assert!(
                    declared.contains(&format!("`{permission}`")),
                    "{name}: {permission} is not named in docs/Signed-Builds.md, Declarations or Data safety"
                );
            }
        }
    }
    assert!(runtime >= 11, "the runtime permissions were found: {runtime}");
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-PRIVACY-1 (docs/security/proofs/clients/README.md), static: the local
/// network, which Android 17 opens to an app built for it only by `ACCESS_LOCAL_NETWORK`, is asked for in one place, after
/// the app's dialog that says why, and only where Rust says it is needed: no activity asks for it as the app starts.
#[test]
fn the_android_app_asks_for_the_local_network_only_when_it_needs_it_and_says_why_first() {
    let app = root().join("crates/moqui-mobile/gen/android/app/src/main");
    let mut asking = Vec::new();
    for entry in std::fs::read_dir(app.join("java/org/moqui/mobile")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "kt") {
            let code = read(&path);
            if code.contains("ACCESS_LOCAL_NETWORK") || code.contains("LocalNetwork.ask") {
                asking.push((path.file_name().unwrap().to_string_lossy().into_owned(), code));
            }
        }
    }
    assert_eq!(
        asking.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
        ["LocalNetwork.kt"]
    );
    let code = &asking[0].1;
    assert_eq!(code.matches("requestPermissions(").count(), 1);
    let at = |text: &str| {
        code.find(text)
            .unwrap_or_else(|| panic!("no {text} in LocalNetwork.kt"))
    };
    let order = [
        at("ObscuredTouches.show("),
        at("R.string.ask_local_network_reason"),
        at(".setPositiveButton(R.string.ask_continue)"),
        at("requestPermissions("),
        at(".setNegativeButton(R.string.ask_not_now"),
    ];
    assert!(
        order.is_sorted(),
        "the reason, then Continue, then Android's question: {order:?}"
    );
    assert!(read(&app.join("res/values/strings.xml")).contains("<string name=\"ask_local_network_reason\">"));
    let main = read(&app.join("java/org/moqui/mobile/MainActivity.kt"));
    assert!(main.contains("LocalNetwork.ASK_LOCAL_NETWORK) LocalNetwork.answered()"));
    // Rust asks where the local network is needed (moqui-client's own tests cover each place)
    let mobile = read(&root().join("crates/moqui-mobile/src/lib.rs"));
    assert!(mobile.contains("moqui_client::local_network::set_ask(Box::new(android::local_network_ask))"));
}
