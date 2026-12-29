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

use serde_json::json;

use super::*;
use crate::testutil::scratch;

/// What packages name and where addresses lead, with every address asked for kept: no network.
#[derive(Default)]
struct Told {
    addresses: BTreeMap<&'static str, Vec<&'static str>>,
    reached: BTreeMap<&'static str, Reached>,
    asked: std::sync::Mutex<Vec<String>>,
}

impl Lookup for Told {
    fn addresses(&self, package: &Package) -> Result<Vec<String>, String> {
        let raw = self
            .addresses
            .get(package.name.as_str())
            .ok_or("the registry does not answer")?;
        Ok(raw.iter().filter_map(|url| clean_url(url)).collect())
    }

    /// An address nothing is said of is served where it is asked for.
    fn reach(&self, url: &str) -> Reached {
        self.asked.lock().unwrap().push(url.to_string());
        self.reached
            .get(url)
            .cloned()
            .unwrap_or_else(|| Reached::At(url.to_string()))
    }
}

fn packages(names: &[&str]) -> Locked {
    let package = |name: &&str| Package {
        name: name.to_string(),
        version: "1.0.0".to_string(),
        git: None,
    };
    Locked {
        packages: names.iter().map(package).collect(),
        unread: Vec::new(),
    }
}

/// A set file with one generated set of these lines, its `none` as given.
fn file(none: &str, lines: &str) -> String {
    format!(
        "<git-mirrors>\n    <mirror-set name=\"hand\" title=\"By hand\">\n        <repository url=\"https://example.org/a/b\"/>\n    \
         </mirror-set>\n    <!-- written by the tool -->\n    <mirror-set name=\"crates\" title=\"Crates\">\n        \
         <generated from=\"cargo\" manifests=\"Cargo.toml\"{none}/>\n{lines}    </mirror-set>\n</git-mirrors>\n"
    )
}

/// The file's text brought up to date with the locks, and what the update says.
fn updated(text: &str, locked: &Locked, told: &Told) -> (String, Update) {
    let sets = parse(text).unwrap();
    let set = &sets[1];
    let generated = set.generated.as_ref().unwrap();
    let update = update(set, generated, locked, told);
    (rewrite(text, set, generated, &update), update)
}

#[test]
fn an_address_is_the_repositorys_without_its_pages() {
    for (raw, clean) in [
        ("https://github.com/serde-rs/serde", "https://github.com/serde-rs/serde"),
        (
            "https://github.com/RustCrypto/KEMs/tree/master/x-wing",
            "https://github.com/RustCrypto/KEMs",
        ),
        (
            "https://github.com/notify-rs/notify.git",
            "https://github.com/notify-rs/notify",
        ),
        (
            "http://www.github.com/tailhook/quick-error/",
            "https://github.com/tailhook/quick-error",
        ),
        (
            "git+https://github.com/babel/babel.git#main",
            "https://github.com/babel/babel",
        ),
        (
            "git+https://github.com/moqui/candle?rev=07871cb#07871cb",
            "https://github.com/moqui/candle",
        ),
        (
            "git+ssh://git@github.com/owner/name.git",
            "https://github.com/owner/name",
        ),
        ("git@github.com:owner/name.git", "https://github.com/owner/name"),
        ("git://github.com/owner/name", "https://github.com/owner/name"),
        ("github:owner/name", "https://github.com/owner/name"),
        ("owner/name", "https://github.com/owner/name"),
        (
            "https://gitlab.com/group/sub/name/-/tree/main/x",
            "https://gitlab.com/group/sub/name",
        ),
        (
            "https://gitlab.gnome.org/World/Rust/soup3-rs",
            "https://gitlab.gnome.org/World/Rust/soup3-rs",
        ),
        (
            "https://codeberg.org/dirs/dirs-rs/src/branch/main",
            "https://codeberg.org/dirs/dirs-rs",
        ),
        (
            "https://chromium.googlesource.com/chromium/src/+/main",
            "https://chromium.googlesource.com/chromium/src",
        ),
        (
            "https://code.haverbeke.berlin/codemirror/view.git",
            "https://code.haverbeke.berlin/codemirror/view",
        ),
    ] {
        assert_eq!(clean_url(raw).as_deref(), Some(clean), "{raw}");
    }
    for raw in [
        "",
        "https://github.com",
        "https://github.com/owner",
        "none",
        "file:///srv/git/x",
        "https://a.b/\"x",
    ] {
        assert_eq!(clean_url(raw), None, "{raw}");
    }
    // a homepage is taken for the repository only on a forge
    assert_eq!(
        named(None, Some("https://github.com/debris/tiny-keccak")),
        ["https://github.com/debris/tiny-keccak"]
    );
    assert!(named(None, Some("https://tauri.app/")).is_empty());
    assert_eq!(
        named(Some("https://github.com/a/b"), Some("https://github.com/A/B#readme")),
        ["https://github.com/a/b"]
    );
}

#[test]
fn packages_of_one_repository_are_one_entry_at_the_address_it_is_served_at() {
    let told = Told {
        addresses: BTreeMap::from([
            ("serde", vec!["https://github.com/serde-rs/serde"]),
            ("serde_derive", vec!["https://github.com/Serde-rs/Serde.git"]),
            ("old-name", vec!["https://github.com/old/name/tree/main/x"]),
            ("new-name", vec!["https://github.com/new/name"]),
            ("dunce", vec!["https://gitlab.com/kornelski/dunce"]),
        ]),
        reached: BTreeMap::from([
            (
                "https://github.com/old/name",
                Reached::At("https://github.com/new/name".to_string()),
            ),
            (
                "https://gitlab.com/kornelski/dunce",
                Reached::At("https://gitlab.com/kornelski/dunce.git".to_string()),
            ),
        ]),
        ..Told::default()
    };
    let locked = packages(&["serde", "serde_derive", "old-name", "new-name", "dunce"]);
    let (text, update) = updated(&file("", ""), &locked, &told);
    let lines = "        <repository url=\"https://github.com/new/name\" for=\"new-name,old-name\"/>\n        \
                 <repository url=\"https://github.com/serde-rs/serde\" for=\"serde,serde_derive\"/>\n        \
                 <repository url=\"https://gitlab.com/kornelski/dunce.git\" for=\"dunce\"/>\n";
    // the hand-written set, the comment and the rest of the file are as they were
    assert_eq!(text, file("", lines));
    assert!(update.problems.is_empty() && update.none.is_empty(), "{update:?}");
    // the two serde addresses are one, asked for once
    assert_eq!(told.asked.lock().unwrap().len(), 4);

    // again, with nothing to ask
    let again = Told::default();
    assert_eq!(updated(&text, &locked, &again).0, text);
    assert!(again.asked.lock().unwrap().is_empty());
}

#[test]
fn an_entry_of_a_locked_package_stays_as_it_was_corrected() {
    let before = "        <!-- the crate names its old home -->\n        \
                  <repository url=\"https://codeberg.org/moved/here\" for=\"moved\"/>\n        \
                  <repository url=\"https://example.org/by/hand\"/>\n        \
                  <repository url=\"https://github.com/a/gone\" for=\"gone\"/>\n        \
                  <repository url=\"https://github.com/a/part\" for=\"dropped,part\" depth=\"1\"/> <!-- a note -->\n";
    let told = Told {
        addresses: BTreeMap::from([
            ("moved", vec!["https://github.com/moved/there"]),
            ("added", vec!["https://github.com/a/added"]),
        ]),
        ..Told::default()
    };
    let (text, _) = updated(&file("", before), &packages(&["moved", "part", "added"]), &told);
    let after = "        <!-- the crate names its old home -->\n        \
                 <repository url=\"https://codeberg.org/moved/here\" for=\"moved\"/>\n        \
                 <repository url=\"https://example.org/by/hand\"/>\n        \
                 <repository url=\"https://github.com/a/added\" for=\"added\"/>\n        \
                 <repository url=\"https://github.com/a/part\" for=\"part\" depth=\"1\"/> <!-- a note -->\n";
    // The new entry is put before the first that sorts after it: a/gone, which is dropped.
    assert_eq!(text, file("", after));
    assert_eq!(*told.asked.lock().unwrap(), ["https://github.com/a/added"]);
}

#[test]
fn a_package_with_no_repository_is_named_and_one_that_failed_is_reported() {
    let told = Told {
        addresses: BTreeMap::from([
            ("nameless", vec![]),
            ("dead", vec!["https://github.com/dead/repository"]),
            ("busy", vec!["https://github.com/busy/server"]),
            ("fine", vec!["https://github.com/fine/one"]),
        ]),
        reached: BTreeMap::from([
            (
                "https://github.com/dead/repository",
                Reached::Gone("is not there (it answers 401)".to_string()),
            ),
            (
                "https://github.com/busy/server",
                Reached::Failed("answers 503".to_string()),
            ),
        ]),
        ..Told::default()
    };
    // `unknown` is one the registry does not answer for; `kept` too, which the file has in `none`
    let locked = packages(&["nameless", "dead", "busy", "fine", "unknown", "kept"]);
    let (text, update) = updated(&file(" none=\"kept,unlocked\"", ""), &locked, &told);
    let fine = "        <repository url=\"https://github.com/fine/one\" for=\"fine\"/>\n";
    assert_eq!(text, file(" none=\"dead,kept,nameless\"", fine));
    assert_eq!(
        update.gone,
        ["dead: https://github.com/dead/repository is not there (it answers 401)"]
    );
    assert_eq!(update.problems.len(), 3, "{:?}", update.problems);
    assert!(update.problems[0].starts_with("busy: https://github.com/busy/server answers 503"));

    // an entry written by hand for one of them takes it out of none
    let by_hand = "        <repository url=\"https://example.org/x/nameless\" for=\"nameless\"/>\n";
    let (text, _) = updated(&file(" none=\"nameless\"", by_hand), &packages(&["nameless"]), &told);
    assert_eq!(text, file("", by_hand));
}

#[test]
fn a_crate_from_git_is_of_the_repository_its_lock_names() {
    let mut locked = packages(&["other"]);
    locked.packages.insert(Package {
        name: "candle-core".to_string(),
        version: "0.11.1".to_string(),
        git: Some("https://github.com/moqui/candle?rev=07871cb#07871cb".to_string()),
    });
    let before = "        <repository url=\"https://github.com/huggingface/candle\" for=\"candle-core,other\"/>\n";
    let after = "        <repository url=\"https://github.com/huggingface/candle\" for=\"other\"/>\n        \
                 <repository url=\"https://github.com/moqui/candle\" for=\"candle-core\"/>\n";
    assert_eq!(updated(&file("", before), &locked, &Told::default()).0, file("", after));
    // a server that does not answer leaves it where it is
    let busy = Told {
        reached: BTreeMap::from([(
            "https://github.com/moqui/candle",
            Reached::Failed("answers 503".to_string()),
        )]),
        ..Told::default()
    };
    assert_eq!(updated(&file("", before), &locked, &busy).0, file("", before));
}

#[test]
fn a_lock_that_does_not_read_drops_nothing() {
    let before = "        <repository url=\"https://github.com/a/unseen\" for=\"unseen\"/>\n";
    let mut locked = packages(&[]);
    locked.unread.push("Cargo.toml: no such file".to_string());
    assert_eq!(
        updated(&file(" none=\"unseen-too\"", before), &locked, &Told::default()).0,
        file(" none=\"unseen-too\"", before)
    );
    let sets = parse(&file("", before)).unwrap();
    let stale = stale(&sets[1], sets[1].generated.as_ref().unwrap(), &locked);
    assert_eq!(stale, Stale::default());
    assert!(stale_lines(&locked, &stale).contains("not checked: Cargo.toml"));
}

#[test]
fn the_check_names_what_the_file_and_the_locks_do_not_share() {
    let root = scratch("mirror-sets");
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(".git/HEAD", "");
    write(
        "runtime/components/base/framework/component.xml",
        "<component name=\"framework\"/>",
    );
    let entries = "        <repository url=\"https://github.com/a/old\" for=\"old\"/>\n        \
                   <repository url=\"https://github.com/a/used\" for=\"gone,used\"/>\n";
    write(
        &format!("runtime/components/base/framework/{FILE}"),
        &file(" none=\"nameless\"", entries),
    );
    write("Cargo.toml", "[workspace]\nmembers = []\n");
    let registry = "source = \"registry+https://github.com/rust-lang/crates.io-index\"";
    let lock: String = ["new", "used", "nameless"]
        .iter()
        .map(|name| format!("[[package]]\nname = \"{name}\"\nversion = \"1.0.0\"\n{registry}\n\n"))
        .collect();
    write(
        "Cargo.lock",
        &format!("{lock}[[package]]\nname = \"ours\"\nversion = \"0.1.0\"\n"),
    );

    let mut report = Report::default();
    let text = audit(&root, &mut report);
    assert!(text.contains("locked packages in no entry: new\n"), "{text}");
    assert!(
        text.contains("entries no locked package needs: https://github.com/a/old\n"),
        "{text}"
    );
    assert_eq!(report.checks.len(), 1);
    // a warning, never a failed release
    assert_eq!(report.worst(), Status::Warn);

    let options = |mode, components: &[&str]| Options {
        root: root.clone(),
        components: components.iter().map(|c| c.to_string()).collect(),
        mode,
    };
    assert!(run(&options(Mode::Check, &["framework"]))
        .unwrap_err()
        .contains("no entry: new"));
    assert!(run(&options(Mode::Check, &["mr-none"]))
        .unwrap_err()
        .contains("no component mr-none"));
}

#[test]
fn a_manifests_lock_gives_its_third_party_crates() {
    let dir = scratch("mirror-lock");
    let manifest = dir.join("Cargo.toml");
    std::fs::write(
        &manifest,
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nname = \"x\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("patches/wry")).unwrap();
    std::fs::write(dir.join("patches/wry/Cargo.toml"), "").unwrap();
    let entry = |name: &str, source: &str| format!("[[package]]\nname = \"{name}\"\nversion = \"1.0.0\"\n{source}\n");
    let write = |own: &str| {
        let lock = [
            entry(own, ""),
            entry("wry", ""),
            entry(
                "serde",
                "source = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
            ),
            entry(
                "yrs",
                "source = \"git+https://github.com/moqui/y-crdt?rev=6d6d#6d6d\"\n",
            ),
        ];
        std::fs::write(dir.join("Cargo.lock"), lock.concat()).unwrap();
    };
    write("app");
    let mut own = BTreeSet::new();
    let found = cargo_locked(&manifest, &mut own).unwrap();
    // the patched copy of a third-party crate is one of them, the manifest's own crate is not
    let names: Vec<&str> = found.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["wry", "serde", "yrs"]);
    assert_eq!(
        found[2].git.as_deref(),
        Some("https://github.com/moqui/y-crdt?rev=6d6d#6d6d")
    );
    assert_eq!(own, BTreeSet::from(["app".to_string()]));

    // the workspace's lock, copied there before a first build of the app
    write("workspace");
    assert!(cargo_locked(&manifest, &mut own).unwrap_err().contains("it has no app"));
}

#[test]
fn an_npm_lock_and_the_registry_give_a_packages_repository() {
    let lock = json!({"packages": {
        "": {"name": "libraries"},
        "tools/own": {"version": "1.0.0"},
        "node_modules/own": {"resolved": "tools/own", "link": true},
        "node_modules/@codemirror/view": {"version": "6.44.2"},
        "node_modules/a/node_modules/b": {"version": "2.0.0"},
        "node_modules/alias": {"name": "real", "version": "3.0.0"},
        "node_modules/forked": {"version": "1.0.0", "resolved": "git+ssh://git@github.com/x/forked.git#abc"},
    }});
    let found = npm_locked(&lock.to_string()).unwrap();
    let names: BTreeSet<&str> = found.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, BTreeSet::from(["@codemirror/view", "b", "forked", "real"]));

    let view = json!({"repository": {"type": "git", "url": "git+https://code.haverbeke.berlin/codemirror/view.git"}});
    assert_eq!(npm_named(&view), ["https://code.haverbeke.berlin/codemirror/view"]);
    let short = json!({"repository": "owner/name", "homepage": "https://example.org"});
    assert_eq!(npm_named(&short), ["https://github.com/owner/name"]);
    assert!(npm_named(&json!({"homepage": "https://example.org/x"})).is_empty());
}

#[test]
fn an_answer_says_where_a_repository_is_served() {
    let git = "application/x-git-upload-pack-advertisement";
    let answer = |status: &str, address: &str, kind: &str| {
        reached(&reply(&format!("0000\nversion 2\n{status} {address}{REFS} {kind}")).unwrap())
    };
    assert_eq!(
        answer("200", "https://gitlab.com/a/b.git", git),
        Reached::At("https://gitlab.com/a/b.git".to_string())
    );
    assert!(matches!(
        answer("200", "https://example.org/a", "text/html; charset=utf-8"),
        Reached::Gone(_)
    ));
    assert!(matches!(
        answer("401", "https://github.com/a/b", "text/plain"),
        Reached::Gone(_)
    ));
    assert!(matches!(
        answer("503", "https://github.com/a/b", ""),
        Reached::Failed(_)
    ));
}

#[test]
fn a_file_the_lists_cannot_be_written_in_is_refused() {
    for (lines, says) in [
        (
            "        <repository url=\"https://a.org/b\"></repository>\n",
            "on a line of its own",
        ),
        (
            "        <repository url=\"https://a.org/b\"/><repository url=\"https://a.org/c\"/>\n",
            "on a line of its own",
        ),
        ("        <repository for=\"x\"/>\n", "has no url"),
        ("        <mirror url=\"https://a.org/b\"/>\n", "no element mirror"),
    ] {
        let error = parse(&file("", lines)).unwrap_err();
        assert!(error.contains(says) && error.contains("line 8"), "{error}");
    }
    assert!(parse("<component name=\"x\"/>")
        .unwrap_err()
        .contains("not git-mirrors"));
}
