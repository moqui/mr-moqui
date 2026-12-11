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

use moqui_lib::node::MNode;

use super::{expand, has_home_widgets};

fn screen(widgets: &str) -> MNode {
    MNode::parse_text("Home.xml", &format!("<screen><widgets>{widgets}</widgets></screen>")).unwrap()
}

/// `saved-find-pins` and `recent-records` become a section whose actions ask the home services, with the attributes as
/// string literals, and whose widgets are a link per row; nothing else in the screen changes.
#[test]
fn the_home_widgets_are_sections_of_links_with_their_attributes_as_literals() {
    let node = screen(
        r#"<label text="before"/><container id="Side"><saved-find-pins id="Pins" screen-root="component://app/screen/app.xml"
        under="component://app/screen/'); ec.x('" link-base="../.." limit="6" counts="false" title="My finds"/></container>
        <recent-records app="app" screen-root="component://app/screen/app.xml" limit="5"/>"#,
    );
    assert!(has_home_widgets(&node));
    expand(&node, "Home.xml").unwrap();
    assert!(!has_home_widgets(&node));
    let first = node.first_named("widgets").unwrap().first_child().unwrap();
    assert_eq!(
        (first.name().as_str(), first.attribute("text").as_deref()),
        ("label", Some("before"))
    );
    let pins = node
        .first_named("widgets")
        .unwrap()
        .first_named("container")
        .unwrap()
        .first_named("section")
        .unwrap();
    assert_eq!(pins.attribute("name").as_deref(), Some("Pins"));
    let set = pins.first_named("actions").unwrap().first_named("set").unwrap();
    assert_eq!(set.attribute("field").as_deref(), Some("PinsList"));
    let from = set.attribute("from").unwrap_or_default();
    assert!(from.contains("get#SavedFindPins"), "{from}");
    assert!(
        from.contains(r#"screenRoot: "component://app/screen/app.xml", under: "component://app/screen/'); ec.x('", limit: 6, counts: false"#),
        "{from}"
    );
    let link = &pins
        .first_named("widgets")
        .unwrap()
        .first_named("container")
        .unwrap()
        .children_named("section-iterate")[0]
        .first_named("widgets")
        .unwrap()
        .children_named("link")[0];
    assert_eq!(link.attribute("url").as_deref(), Some("../../${pin.path}"));
    assert_eq!(
        link.attribute("parameter-map").as_deref(),
        Some("{formListFindId: pin.formListFindId}")
    );
    let title = pins
        .first_named("widgets")
        .unwrap()
        .first_named("container")
        .unwrap()
        .children_named("label");
    assert_eq!(title[0].attribute("text").as_deref(), Some("My finds"));
    // under the title, "None yet" while the list is empty (no heading with nothing under it)
    assert_eq!(title[1].attribute("text").as_deref(), Some("None yet"));
    assert_eq!(title[1].attribute("condition").as_deref(), Some("!PinsList?.length"));
    let recent = node.first_named("widgets").unwrap().children_named("section");
    assert_eq!(recent[0].attribute("name").as_deref(), Some("RecentRecords"));
    let from = recent[0]
        .first_named("actions")
        .unwrap()
        .first_named("set")
        .unwrap()
        .attribute("from")
        .unwrap_or_default();
    assert!(
        from.contains(
            r#"get#RecentRecords').parameters({app: "app", screenRoot: "component://app/screen/app.xml", limit: 5})"#
        ),
        "{from}"
    );
}

/// An attribute not of its form refuses the screen: an expression in link-base, an id that is no name, a limit out of
/// range, no screen-root, no app.
#[test]
fn a_home_widget_with_a_bad_attribute_is_refused() {
    for widgets in [
        r#"<saved-find-pins screen-root="component://a/screen/a.xml" link-base="${x}"/>"#,
        r#"<saved-find-pins id="a-b" screen-root="component://a/screen/a.xml"/>"#,
        r#"<saved-find-pins screen-root="component://a/screen/a.xml" limit="500"/>"#,
        r#"<saved-find-pins/>"#,
        r#"<recent-records/>"#,
        r#"<recent-records app="a b" screen-root="component://a/screen/a.xml"/>"#,
        r#"<recent-records app="a"/>"#,
    ] {
        let error = expand(&screen(widgets), "Home.xml").expect_err(widgets);
        assert!(error.to_string().contains("Home.xml"), "{error}");
    }
}
