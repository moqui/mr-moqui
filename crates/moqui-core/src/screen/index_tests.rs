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

use std::sync::Arc;

use super::screen_index;
use crate::context::ExecutionContextFactory;

fn fixture_root() -> String {
    format!("{}/src/screen/testdata/Root.xml", env!("CARGO_MANIFEST_DIR"))
}

/// The index holds each screen's path, title and trail, and the transitions that run something with whether they
/// write; it is kept while its screens are current, and a top path starts it lower.
#[test]
fn the_screen_index_holds_paths_titles_and_the_transitions_that_run_something() {
    let context = ExecutionContextFactory::test_context();
    let factory = context.factory();
    let index = screen_index(factory, &fixture_root(), "").unwrap();
    let paths: Vec<&str> = index.screens.iter().map(|screen| screen.path.as_str()).collect();
    for path in ["/", "/Home", "/Sub", "/Sub/Deep", "/Sub/Deep/Leaf", "/Linked"] {
        assert!(paths.contains(&path), "{path}: {paths:?}");
    }
    let screen = |path: &str| index.screens.iter().find(|screen| screen.path == path).unwrap();
    assert_eq!(screen("/Linked").title, "Linked Items", "the item's menu title");
    assert_eq!(screen("/Home").title, "Start", "the screen's default menu title");
    assert_eq!(screen("/Sub/Deep").title, "Deep", "the name");
    assert_eq!(screen("/Sub/Deep/Leaf").trail, "Sub › Deep", "the titles under the top");
    let root = screen("/");
    let transition = |name: &str| root.transitions.iter().find(|transition| transition.name == name);
    assert!(transition("goUrl").is_none(), "a transition that only goes somewhere");
    assert!(transition("okTx").unwrap().writes);
    assert!(!transition("readTx").unwrap().writes, "read-only");
    assert_eq!(
        transition("service").unwrap().service.as_deref(),
        Some("moqui.Missing.noop")
    );
    assert!(
        Arc::ptr_eq(&index, &screen_index(factory, &fixture_root(), "").unwrap()),
        "kept while current"
    );

    let below = screen_index(factory, &fixture_root(), "/Sub").unwrap();
    assert_eq!(below.screens[0].path, "/Sub");
    assert!(below.screens.iter().all(|screen| screen.path.starts_with("/Sub")));
    let deep = below.screens.iter().find(|screen| screen.path == "/Sub/Deep").unwrap();
    assert_eq!(deep.trail, "", "the top's own title is not in the trail");
    let leaf = below
        .screens
        .iter()
        .find(|screen| screen.path == "/Sub/Deep/Leaf")
        .unwrap();
    assert_eq!(leaf.trail, "Deep");
    assert!(screen_index(factory, &fixture_root(), "/Nothing").is_err());
}

/// A `SubscreensItem` row written after an index was built makes it stale at once: the next index has the new screen,
/// with the user group its item is limited to.
#[test]
fn a_subscreens_item_row_builds_the_index_again_with_its_user_group() {
    use moqui_lib::object::Value;
    let context = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    context.factory().set_entity(facade.clone());
    let factory = context.factory();
    let _entered = context.enter();
    let before = screen_index(factory, &fixture_root(), "").unwrap();
    assert!(!before.screens.iter().any(|screen| screen.path == "/Admins"));
    {
        let _authz = context.disable_authz();
        let mut row = facade.make_value("moqui.screen.SubscreensItem").unwrap();
        row.set("screenLocation", Value::string(fixture_root()));
        row.set("subscreenName", Value::string("Admins"));
        row.set("userGroupId", Value::string("ADMIN"));
        row.set(
            "subscreenLocation",
            Value::string(format!(
                "{}/src/screen/testdata/Elsewhere/Other.xml",
                env!("CARGO_MANIFEST_DIR")
            )),
        );
        row.create(&facade).unwrap();
    }
    let after = screen_index(factory, &fixture_root(), "").unwrap();
    assert!(!Arc::ptr_eq(&before, &after), "built again");
    let admins = after.screens.iter().find(|screen| screen.path == "/Admins").unwrap();
    assert_eq!(admins.user_groups, ["ADMIN"]);
    assert!(
        after
            .screens
            .iter()
            .filter(|screen| screen.path != "/Admins")
            .all(|screen| screen.user_groups.is_empty()),
        "only the item's own path is limited"
    );
}
