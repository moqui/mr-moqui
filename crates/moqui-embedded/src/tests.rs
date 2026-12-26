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

use std::path::{Path, PathBuf};

use super::select::{gather, is_excluded, pack, Level};
use super::{first_differing_line, Archive, Difference, Kind, Set};

/// An empty directory of its own for one test, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-embedded-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The component set directories of the runtime `runtime`, as [`compare`] takes them.
fn component_dirs(runtime: &Path) -> Vec<(Set, PathBuf)> {
    let framework = runtime.join("components/base/framework");
    Set::COMPONENTS
        .into_iter()
        .map(|set| (set, set.dir_in(runtime, &framework)))
        .collect()
}

fn borrowed(dirs: &[(Set, PathBuf)]) -> Vec<(Set, &Path)> {
    dirs.iter().map(|(set, dir)| (*set, dir.as_path())).collect()
}

#[test]
fn the_first_differing_line_counts_from_one() {
    assert_eq!(first_differing_line(b"a\nb\nc", b"a\nb\nd"), 3);
    assert_eq!(first_differing_line(b"a", b"b"), 1);
    assert_eq!(first_differing_line(b"a\n", b"a\nb"), 2);
}

#[test]
fn the_archive_excludes_are_left_out_at_any_depth_and_target_at_the_top() {
    for name in [
        ".git",
        ".gitignore",
        ".venv",
        "__pycache__",
        ".DS_Store",
        "notes~",
        "postmaster.pid",
    ] {
        assert!(is_excluded(name, false), "{name}");
        assert!(is_excluded(name, true), "{name}");
    }
    assert!(is_excluded("target", true));
    assert!(!is_excluded("target", false), "a target/ deeper in a component is kept");
    for name in ["component.xml", "screen", "test", "plan", "data~old"] {
        assert!(!is_excluded(name, true), "{name}");
    }
}

/// Write `text` at `path`, making its directory.
fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A small runtime with a component of each kind, and the crate files `gather` reads (a one-line webroot list and a
/// skeleton with the placeholder page).
fn small_runtime(root: &Path) -> (PathBuf, PathBuf) {
    let runtime = root.join("runtime");
    let crate_dir = root.join("crate");
    put(&crate_dir.join("webroot-files.txt"), "# the stub\ncomponent.xml\n");
    put(
        &crate_dir.join("skeleton/components/base/webroot/screen/webroot/qapps.xml"),
        "<screen placeholder/>",
    );
    let components = runtime.join("components");
    put(&components.join("components.xml"), "<components/>");
    for (component, extra) in [
        ("base/framework", "entity/A.xml"),
        ("base/tools", "screen/Tools.xml"),
        ("base/webroot", "screen/webroot/qapps.xml"),
        ("base/basic-comms", "service/Comms.xml"),
        ("addon/shop", "screen/Shop.xml"),
        ("dev/example", "screen/Example.xml"),
        ("test/fixture", "data/Fixture.xml"),
    ] {
        let dir = components.join(component);
        put(
            &dir.join("component.xml"),
            &format!("<component name=\"{component}\"/>"),
        );
        put(&dir.join(extra), "<x/>");
        put(&dir.join("test/Spec.js"), "// test");
        put(&dir.join("plan/Plan.md"), "# plan");
        put(&dir.join("hemp/actors.xml"), "<actors/>");
        put(&dir.join(".git/HEAD"), "ref");
        put(&dir.join("target/debug/out"), "build");
        put(&dir.join("src/target/kept.rs"), "// kept");
        put(&dir.join("data/old.xml~"), "backup");
    }
    put(&components.join("addon/README.md"), "# add-ons");
    put(
        &components.join("base/webroot").join(super::select::VAULT_MODULE),
        "wasm",
    );
    put(&runtime.join("conf/MoquiDevConf.xml"), "<moqui-conf/>");
    (runtime, crate_dir)
}

#[test]
fn the_whole_webroot_is_packed_only_with_the_vault_module_built() {
    let scratch = Scratch::new("vault-module");
    let (runtime, crate_dir) = small_runtime(&scratch.0);
    let module = format!("webroot/{}", super::select::VAULT_MODULE);
    assert!(gathered(&runtime, &crate_dir, Level::Production).contains(&module));
    assert!(!gathered(&runtime, &crate_dir, Level::Framework).contains(&module));

    std::fs::remove_file(
        runtime
            .join("components/base/webroot")
            .join(super::select::VAULT_MODULE),
    )
    .unwrap();
    for level in [Level::Production, Level::All] {
        let err = gather(&runtime, &crate_dir, level, &mut |_| {}).unwrap_err();
        assert!(
            err.to_string()
                .contains("moqui_vault.wasm is not built: run scripts/vault-wasm.sh"),
            "{err}"
        );
    }
    assert!(
        gather(&runtime, &crate_dir, Level::Framework, &mut |_| {}).is_ok(),
        "the stub has no module"
    );
}

/// The names `gather` takes from `runtime` at `level`.
fn gathered(runtime: &Path, crate_dir: &Path, level: Level) -> Vec<String> {
    gather(runtime, crate_dir, level, &mut |_| {})
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// An archive of `runtime` packed at `level`, as build.rs packs one, kept for the rest of the test run.
fn packed_at(runtime: &Path, crate_dir: &Path, level: Level) -> Archive {
    let files = gather(runtime, crate_dir, level, &mut |_| {}).unwrap();
    let (blob, index) = pack(&files).unwrap();
    Archive::new(
        Box::leak(blob.into_boxed_slice()),
        Box::leak(index.into_boxed_str()),
        level,
    )
}

#[test]
fn each_level_packs_its_components_less_tests_plans_and_the_archive_excludes() {
    let scratch = Scratch::new("levels");
    let (runtime, crate_dir) = small_runtime(&scratch.0);

    let framework = gathered(&runtime, &crate_dir, Level::Framework);
    assert!(framework.contains(&"framework/entity/A.xml".to_string()));
    assert!(
        framework.contains(&"framework/plan/Plan.md".to_string()),
        "{framework:?}"
    );
    assert!(framework.contains(&"framework/src/target/kept.rs".to_string()));
    assert!(framework.contains(&"webroot/component.xml".to_string()));
    assert!(
        !framework.contains(&"webroot/screen/webroot/qapps.xml".to_string()),
        "the stub only"
    );
    assert!(framework.contains(&super::select::PLACEHOLDER.to_string()));
    assert!(framework.contains(&"skeleton/components/components.xml".to_string()));
    assert!(framework.contains(&"conf/MoquiDevConf.xml".to_string()));
    assert!(
        !framework.iter().any(|name| name.starts_with("components/")),
        "{framework:?}"
    );
    for name in &framework {
        assert!(
            !name.contains("/test/") && !name.contains("/hemp/") && !name.contains(".git") && !name.ends_with('~'),
            "{name}"
        );
        assert!(!name.starts_with("framework/target/"), "{name}");
    }

    let production = gathered(&runtime, &crate_dir, Level::Production);
    for name in [
        "webroot/screen/webroot/qapps.xml",
        "components/base/basic-comms/component.xml",
        "components/base/basic-comms/service/Comms.xml",
        "components/addon/shop/screen/Shop.xml",
        "components/addon/shop/src/target/kept.rs",
        "components/addon/shop/hemp/actors.xml",
        "framework/hemp/actors.xml",
        "components/addon/README.md",
    ] {
        assert!(production.contains(&name.to_string()), "{name} in {production:?}");
    }
    assert!(!production.contains(&super::select::PLACEHOLDER.to_string()));
    for name in &production {
        assert!(
            !name.contains("/test/") && !name.contains("/plan/") && !name.contains(".git"),
            "{name}"
        );
        assert!(!name.contains("/shop/target/") && !name.ends_with('~'), "{name}");
        assert!(
            !name.starts_with("components/base/framework") && !name.starts_with("components/base/tools"),
            "{name}: the framework level's components are sets of their own"
        );
        assert!(
            !name.starts_with("components/dev/") && !name.starts_with("components/test/"),
            "{name}"
        );
    }

    let all = gathered(&runtime, &crate_dir, Level::All);
    for name in [
        "framework/test/Spec.js",
        "components/addon/shop/test/Spec.js",
        "components/addon/shop/plan/Plan.md",
        "components/addon/shop/hemp/actors.xml",
        "components/dev/example/screen/Example.xml",
        "components/test/fixture/data/Fixture.xml",
    ] {
        assert!(all.contains(&name.to_string()), "{name} in {all:?}");
    }
    assert!(!all
        .iter()
        .any(|name| name.contains(".git") || name.contains("/shop/target/")));
}

#[test]
fn a_production_archive_reads_writes_and_compares_its_components() {
    let scratch = Scratch::new("production");
    let (source, crate_dir) = small_runtime(&scratch.0);
    let shop = source.join("components/addon/shop");
    let library_files = [
        "script/libs/math.js",
        "screen/shop/libs/math.js",
        "screen/shop/libs/MANIFEST.json",
    ];
    for file in library_files {
        put(&shop.join(file), file);
    }
    let archive = packed_at(&source, &crate_dir, Level::Production);
    assert_eq!(archive.components(), vec!["addon/shop", "base/basic-comms"]);
    assert_eq!(
        archive.children(Set::Components, "addon"),
        vec![("README.md".to_string(), false), ("shop".to_string(), true)]
    );
    assert_eq!(
        archive.file(Set::Components, "addon/shop/screen/Shop.xml").unwrap(),
        Some(b"<x/>".to_vec())
    );

    for file in library_files {
        assert_eq!(
            archive.file(Set::Components, &format!("addon/shop/{file}")).unwrap(),
            Some(file.as_bytes().to_vec())
        );
    }
    let runtime = scratch.0.join("deployed");
    let framework = runtime.join("components/base/framework");
    let written = archive.write_runtime(&runtime, &framework).unwrap();
    assert!(written.contains(&runtime.join("components/addon/shop/component.xml")));
    assert!(runtime
        .join("components/base/webroot/screen/webroot/qapps.xml")
        .is_file());
    let dirs = component_dirs(&runtime);
    assert_eq!(archive.compare(&borrowed(&dirs)).unwrap(), Vec::<Difference>::new());

    let shop = runtime.join("components/addon/shop");
    std::fs::write(shop.join("screen/Shop.xml"), "<y/>").unwrap();
    std::fs::remove_file(runtime.join("components/base/basic-comms/service/Comms.xml")).unwrap();
    put(&shop.join("screen/New.xml"), "<new/>");
    put(&shop.join("test/Spec2.js"), "// not compared");
    put(&shop.join("target/out"), "// not compared");
    put(&runtime.join("components/addon/other/component.xml"), "<component/>");
    put(&runtime.join("components/dev/example/component.xml"), "<component/>");
    put(
        &runtime.join("components/base/webroot/screen/webroot/New.xml"),
        "<new/>",
    );

    let differences = archive.compare(&borrowed(&dirs)).unwrap();
    let found: Vec<(Set, &str, &Kind)> = differences
        .iter()
        .map(|difference| (difference.set, difference.path.as_str(), &difference.kind))
        .collect();
    assert_eq!(
        found,
        vec![
            (Set::Webroot, "screen/webroot/New.xml", &Kind::Added),
            (Set::Components, "addon/other", &Kind::NotBuiltIn),
            (Set::Components, "addon/shop/screen/New.xml", &Kind::Added),
            (
                Set::Components,
                "addon/shop/screen/Shop.xml",
                &Kind::Changed { first_line: 1 }
            ),
            (Set::Components, "base/basic-comms/service/Comms.xml", &Kind::Missing),
        ],
        "a whole webroot reports what is added; the dev set is not packed at production"
    );
    let diff = archive
        .unified_diff(
            Set::Components,
            "addon/shop/screen/Shop.xml",
            &runtime.join("components"),
        )
        .unwrap()
        .unwrap();
    assert!(diff.contains("+<y/>"), "{diff}");
}
