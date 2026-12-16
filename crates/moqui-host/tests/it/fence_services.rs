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

//! Every service written in Rust says what it does where nothing may be changed (`moqui_core::entity::fence`): it only reads,
//! by its verb or `read-only`; or it acts outside the database and its definition says so (`outside-effect`), so that it is
//! refused before it runs; or `testdata/fence_services.txt` names it, as one that changes the database only or refuses what
//! it does itself. A new service in none of these fails here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use moqui_lib::node::MNode;

/// The verbs that only read, as a static screen takes them.
const READS: [&str; 18] = [
    "get", "find", "check", "list", "search", "preview", "count", "validate", "render", "read", "compare", "parse",
    "resolve", "estimate", "plan", "explain", "inspect", "view",
];
/// The files whose every service checks what it changes as it changes it (`dev_aide`'s `workspace::unfenced`).
const OWN_CHECK: &str = "org.moqui.devaide.";

fn service_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            service_files(&path, found);
        } else if path.extension().is_some_and(|kind| kind == "xml") {
            found.push(path);
        }
    }
}

#[test]
fn every_rust_service_says_what_it_does_outside_the_database() {
    let components = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components");
    let mut silent: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut services = 0;
    for component in [
        "base/framework",
        "base/tools",
        "base/webroot",
        "base/basic-comms",
        "base/agent-code",
        "dev/dev-aide",
    ] {
        let root = components.join(component).join("service");
        let mut files = Vec::new();
        service_files(&root, &mut files);
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            let node = MNode::parse_text(&file.display().to_string(), &text).unwrap();
            let relative = file.strip_prefix(&root).unwrap().with_extension("");
            let package = relative.to_string_lossy().replace(['/', '\\'], ".");
            for service in node.children().iter().filter(|child| child.has_name("service")) {
                let named = |name: &str| service.attribute(name).unwrap_or_default().to_string();
                if named("type") != "rust" {
                    continue;
                }
                services += 1;
                let verb = named("verb");
                if named("outside-effect").is_empty()
                    && named("read-only") != "true"
                    && !READS.contains(&verb.as_str())
                    && !package.starts_with(OWN_CHECK)
                {
                    silent
                        .entry(package.clone())
                        .or_default()
                        .insert(format!("{verb}#{}", named("noun")));
                }
            }
        }
    }
    assert!(services > 800, "the services are found: {services}");
    let mut known: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for line in include_str!("testdata/fence_services.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        if let Some((package, names)) = line.split_once(": ") {
            known
                .entry(package.to_string())
                .or_default()
                .extend(names.split(' ').map(str::to_string));
        }
    }
    for (package, names) in &silent {
        let new: Vec<&String> = names
            .iter()
            .filter(|name| !known.get(package).is_some_and(|all| all.contains(*name)))
            .collect();
        assert!(
            new.is_empty(),
            "{package}: {new:?} say nothing of what they do outside the database. One that writes files, runs or changes what \
             the server runs, or calls another system in its own Rust code has outside-effect in its definition; one that does \
             not, or whose code refuses it by fence::check_effect, goes in tests/it/testdata/fence_services.txt."
        );
    }
    for (package, names) in &known {
        let gone: Vec<&String> = names
            .iter()
            .filter(|name| !silent.get(package).is_some_and(|all| all.contains(*name)))
            .collect();
        assert!(
            gone.is_empty(),
            "{package}: {gone:?} are in testdata/fence_services.txt and need not be"
        );
    }
}
