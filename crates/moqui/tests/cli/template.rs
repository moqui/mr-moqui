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

//! The component template (`runtime/components/dev/template`, its README): a component that `./moq component-create`
//! makes from it passes its own specs under `moqui test`, whole (its screens in qvt and tui, its services, its REST API)
//! and REST API only. The template itself, beside them in `components/dev`, never loads.

#![cfg(unix)]

use std::path::Path;
use std::process::Command;

use super::repo;
use super::test::{moqui_test, test_runtime};

fn component_create(runtime: &Path, args: &[&str]) {
    let output = Command::new("bash")
        .arg(repo().join("moq"))
        .arg("component-create")
        .args(args)
        .arg("--no-git")
        .current_dir(repo())
        .env("MOQUI_RUNTIME", runtime)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

/// The transitions of the screens under `dir` that name no HTTP method, and how many there are in all.
fn transitions_with_no_method(dir: &Path, none: &mut Vec<String>) -> usize {
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            count += transitions_with_no_method(&path, none);
        } else if path.extension().is_some_and(|extension| extension == "xml") {
            let text = std::fs::read_to_string(&path).unwrap();
            for tag in text.split("<transition ").skip(1) {
                let tag = tag.split('>').next().unwrap_or_default();
                count += 1;
                if !tag.contains(" method=\"") {
                    none.push(format!("{}: {tag}", path.display()));
                }
            }
        }
    }
    count
}

/// A component starts with transitions that take one method each (OWASP ASVS 3.5.3 and 4.1.4), those of every kind.
#[test]
fn each_transition_of_the_template_names_its_method() {
    let mut none = Vec::new();
    let count = transitions_with_no_method(&repo().join("runtime/components/dev/template"), &mut none);
    assert!(count > 4, "{count}");
    assert_eq!(none, Vec::<String>::new());
}

#[test]
fn a_component_from_the_template_passes_its_specs() {
    let Some(runtime) = test_runtime("template", &[]) else {
        return;
    };
    std::fs::create_dir_all(runtime.dir.join("components/dev")).unwrap();
    std::os::unix::fs::symlink(
        repo().join("runtime/components/dev/template"),
        runtime.dir.join("components/dev/template"),
    )
    .unwrap();
    component_create(&runtime.dir, &["tpl-shop"]);
    component_create(&runtime.dir, &["tpl-api", "--rest"]);
    let (out, err, ok) = moqui_test(&runtime, &["tpl-shop", "tpl-api"]);
    assert!(ok, "{out}\n{err}");
    assert!(
        out.contains("TplShopScreens > the item detail shows the item  PASSED"),
        "{out}"
    );
    assert!(
        out.contains("TplShopServices > create#Item refuses an item with no name  PASSED"),
        "{out}"
    );
    assert!(
        out.contains("TplShopApi > POST creates an item that GET then returns  PASSED"),
        "{out}"
    );
    assert!(out.contains("TplApiApi > GET lists the demo items  PASSED"), "{out}");
    assert!(!out.contains("TplApiScreens"), "{out}");
    // the screen sweep is the template's acceptance test; the REST-only component has none
    let (out, err, ok) = moqui_test(&runtime, &["tpl-shop", "--acceptance"]);
    assert!(ok, "{out}\n{err}");
    assert!(
        out.contains("TplShopScreenSweep > \"EditItem\" renders in \"tui\"  PASSED"),
        "{out}"
    );
    let (_, err, ok) = moqui_test(&runtime, &["tpl-api", "--acceptance"]);
    assert!(!ok && err.contains("has no test/acceptance/*.spec.js files"), "{err}");
}
