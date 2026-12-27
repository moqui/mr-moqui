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

use super::*;
use moqui_lib::xml_edit::outline;

fn pin(actors: &str, condition: &str, action: &str) -> String {
    Said::new(actors, condition, action).pin()
}

#[test]
fn a_pin_is_of_the_words_an_activity_says_and_not_of_how_they_are_written() {
    let said = Said::new(
        "Packer other:Shipper",
        "When all items are picked,",
        "packs the shipment.",
    );
    assert_eq!(
        said.sentence(),
        "When all items are picked, Packer and Shipper packs the shipment."
    );
    let pin_of = said.pin();
    assert_eq!(pin_of.len(), PIN_LENGTH);
    assert!(pin_of.chars().all(|ch| ch.is_ascii_hexdigit() && !ch.is_uppercase()));
    // spacing, the stop it ends with and an actor's component are not what it says
    assert_eq!(
        pin(
            " other:Packer  Shipper ",
            "\n  When all\n  items are picked ",
            "packs  the shipment"
        ),
        pin_of
    );
    // a word, the actors' order and the field a word is in are
    for (actors, condition, action) in [
        ("Packer Shipper", "When all items are packed", "packs the shipment"),
        ("Shipper Packer", "When all items are picked", "packs the shipment"),
        ("Packer Shipper", "When all items are picked packs", "the shipment"),
        ("Packer", "Shipper When all items are picked", "packs the shipment"),
        ("Packer Shipper", "", "When all items are picked, packs the shipment"),
    ] {
        assert_ne!(
            pin(actors, condition, action),
            pin_of,
            "{actors} | {condition} | {action}"
        );
    }
    // it is in files: another hash would mark every link changed
    assert_eq!(pin("Packer", "", "packs the shipment"), "ec69a885");
}

#[test]
fn a_node_and_an_outline_say_the_same_and_the_rest_of_an_activity_is_not_in_it() {
    let xml = r#"<process-story><activity id="a7k2" actors="Packer" phase="1" detail="story/Pack">
        <condition>When picked &amp; checked,</condition><action><![CDATA[packs <it>.]]></action><note>n</note>
    </activity></process-story>"#;
    let root = MNode::parse_text("x", xml).unwrap();
    let said = Said::of(&root.first_named("activity").unwrap());
    assert_eq!(said, Said::of_outline(&outline(xml).unwrap().children[0]));
    assert_eq!(said, Said::new("Packer", "When picked & checked", "packs <it>"));
}

#[test]
fn a_link_is_changed_only_when_its_pin_and_its_activitys_are_known_and_differ() {
    assert!(is_changed(Some("1a2b3c4d"), Some("00000000")));
    assert!(!is_changed(Some(" 1a2b3c4d "), Some("1a2b3c4d")));
    assert!(!is_changed(None, Some("1a2b3c4d")));
    assert!(!is_changed(Some(""), Some("1a2b3c4d")));
    assert!(!is_changed(Some("1a2b3c4d"), None));
    assert!(!is_changed(Some(RECORD), Some("1a2b3c4d")));
}
