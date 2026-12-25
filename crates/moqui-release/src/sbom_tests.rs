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

use std::path::Path;

use super::*;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn strings<'a>(components: &'a [Value], key: &str) -> Vec<&'a str> {
    components.iter().filter_map(|c| c[key].as_str()).collect()
}

/// The inventory of this repository as a release makes it (`./moq sbom`): each crate cargo links into the server or the ML
/// helper, with the lock's checksum; the crates that only build it, marked so; every library of the webroot's manifest, with
/// its archive's sum; the pinned programs and browser engines, and the Android builds' libraries (ASVS 15.1.2). What it does not show: that the versions are free of advisories,
/// which `advisories` checks.
#[test]
fn the_inventory_lists_the_crates_the_libraries_and_the_programs() {
    let root = repository();
    let text = run(&Options {
        root: root.clone(),
        version: "9.9.9".to_string(),
        // scripts/moq/build.sh package_features: the release's
        builds: vec![
            ("moqui".to_string(), "maximal,devtools".to_string()),
            ("moqui-ml-helper".to_string(), "vulkan".to_string()),
        ],
        target: Some("x86_64-unknown-linux-gnu,aarch64-apple-darwin".to_string()),
        locks: vec!["crates/moqui-client-tauri/Cargo.lock".to_string()],
        pins: Vec::new(),
    })
    .unwrap();
    let document: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(document["bomFormat"], "CycloneDX");
    assert_eq!(document["specVersion"], "1.6");
    assert_eq!(document["metadata"]["component"]["version"], "9.9.9");
    let components = document["components"].as_array().unwrap();
    let named = |name: &str| {
        components
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("{name} is not listed"))
    };

    // the lock's own entry of a crate this binary links
    let lock = locked(&std::fs::read_to_string(root.join("Cargo.lock")).unwrap());
    let regex = lock.iter().find(|l| l.name == "regex").unwrap();
    let listed = named("regex");
    assert_eq!(listed["version"], regex.version.as_str());
    assert_eq!(listed["purl"], format!("pkg:cargo/regex@{}", regex.version));
    assert_eq!(listed["scope"], "required");
    assert_eq!(listed["hashes"][0]["content"], regex.checksum.as_deref().unwrap());
    assert_eq!(listed["licenses"][0]["expression"], "MIT OR Apache-2.0");
    // a proc macro runs in the build alone; the repository's own crates are not third parties
    assert_eq!(named("proc-macro2")["scope"], "excluded");
    assert!(!strings(components, "name").contains(&"moqui-host"));

    // every library of the webroot's manifest, by its name there
    let manifest =
        std::fs::read_to_string(root.join("runtime/components/base/webroot/screen/webroot/libs/MANIFEST.json"));
    let manifest: Value = serde_json::from_str(&manifest.unwrap()).unwrap();
    let purls = strings(components, "purl");
    let libraries: Vec<String> = manifest["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| {
            let version = l["version"].as_str().unwrap();
            let name = l["npm"].as_str()?;
            Some(format!(
                "{}@{version}",
                name.strip_suffix(&format!("@{version}")).unwrap_or(name)
            ))
        })
        .collect();
    assert!(libraries.len() > 20, "{libraries:?}");
    for library in libraries {
        let purl = format!(
            "pkg:npm/{}",
            library.replacen('@', "%40", usize::from(library.starts_with('@')))
        );
        assert!(purls.contains(&purl.as_str()), "{purl} is not listed");
    }
    // a package that is in no manifest by itself: CodeMirror's bundle holds it, and its lock names it
    assert_eq!(
        named("crelt")["properties"][0]["value"],
        "runtime/components/base/webroot/build/libs/package-lock.json"
    );
    // sha512 in hexadecimal: 64 bytes
    let fonts = named("font-awesome");
    assert_eq!(fonts["hashes"][0]["alg"], "SHA-512");
    assert_eq!(fonts["hashes"][0]["content"].as_str().unwrap().len(), 128);

    // a crate the apps have and the server does not, from their own lock
    let tauri = named("tauri");
    assert_eq!(tauri["properties"][0]["value"], "crates/moqui-client-tauri/Cargo.lock");
    assert_eq!(tauri["hashes"][0]["alg"], "SHA-256");

    for program in ["postgresql", "pgvector", "opensearch"] {
        let version = named(program)["version"].as_str().unwrap();
        assert!(version.starts_with(|c: char| c.is_ascii_digit()), "{program} {version}");
    }
    // the browser engines, each with its archive's sum, and what the Android builds name
    for browser in ["cef", "chromium"] {
        assert_eq!(named(browser)["hashes"][0]["content"].as_str().unwrap().len(), 64);
    }
    let work = named("work-runtime");
    assert!(work["purl"]
        .as_str()
        .unwrap()
        .starts_with("pkg:maven/androidx.work/work-runtime@"));
    assert_eq!(
        (&work["scope"], &named("junit")["scope"]),
        (&json!("required"), &json!("excluded"))
    );
    // a reference names one component
    let mut references = strings(components, "bom-ref");
    let count = references.len();
    references.sort_unstable();
    references.dedup();
    assert_eq!((references.len(), count), (components.len(), components.len()));
}

/// The archives a build script pins (the GPL helper's `scripts/build-ffmpeg.sh`), with version, address and sum; a pin with
/// no sum is an error, not left out.
#[test]
fn a_build_scripts_pinned_archives_are_listed() {
    let script = "set -e\nFFMPEG_VERSION=8.0\nFFMPEG_URL=https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz\n\
                  FFMPEG_SHA256=4ac0\nOPUS_VERSION=1.6 # BSD\nOPUS_URL=https://example.org/opus.tar.gz\n";
    let refused = pinned("build.sh", script).unwrap_err();
    assert_eq!(refused, "build.sh has no OPUS_SHA256");
    let found = pinned("build.sh", &format!("{script}OPUS_SHA256=6ffc\n")).unwrap();
    assert_eq!(strings(&found, "bom-ref"), ["ffmpeg@8.0", "opus@1.6"]);
    assert_eq!(
        found[0]["externalReferences"][0]["url"],
        "https://ffmpeg.org/releases/ffmpeg-8.0.tar.xz"
    );
    assert_eq!(found[0]["hashes"][0]["content"], "4ac0");
    assert!(pinned("empty.sh", "echo\n").is_err());
}

/// A Gradle file's libraries: a BOM and a library with no version of its own too, a comment and a project of the build not.
#[test]
fn a_gradle_files_libraries_are_listed() {
    let found = gradle(
        "dependencies {\n    implementation(platform(\"com.google.firebase:firebase-bom:33.7.0\"))\n    \
         implementation(\"com.google.firebase:firebase-messaging\")\n    // implementation(\"a:b:1\")\n    \
         implementation(project(\":tauri-android\"))\n    testImplementation(\"junit:junit:4.13.2\")\n}\n",
    );
    assert_eq!(
        strings(&found, "purl"),
        [
            "pkg:maven/com.google.firebase/firebase-bom@33.7.0",
            "pkg:maven/com.google.firebase/firebase-messaging",
            "pkg:maven/junit/junit@4.13.2"
        ]
    );
    assert_eq!(strings(&found, "scope"), ["required", "required", "excluded"]);
}

/// A crate taken from git names its repository and commit, and a crate cargo tree lists with no entry in the lock is an
/// error, not left out.
#[test]
fn a_git_crate_names_its_commit_and_a_crate_not_in_the_lock_is_an_error() {
    let lock = locked(
        "version = 4\n\n[[package]]\nname = \"candle-core\"\nversion = \"0.11.1\"\nsource = \
         \"git+https://github.com/moqui/candle?rev=1690ee8#1690ee89cc\"\ndependencies = [\n \"other\",\n]\n\n[[package]]\n\
         name = \"ours\"\nversion = \"0.1.0\"\n",
    );
    let names = |all: &[(&str, &str)]| -> BTreeSet<(String, String)> {
        all.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    };
    let all = names(&[("candle-core", "0.11.1"), ("ours", "0.1.0")]);
    let found = crates(&lock, &all, &all, &[]).unwrap();
    assert_eq!(
        strings(&found, "purl"),
        ["pkg:cargo/candle-core@0.11.1?vcs_url=git%2Bhttps://github.com/moqui/candle%401690ee89cc"]
    );
    let missing = crates(&lock, &all, &names(&[("gone", "1.0.0")]), &[]).unwrap_err();
    assert!(missing.contains("gone 1.0.0"), "{missing}");
}
