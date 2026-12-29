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

//! A page made from a story, and what is read of one (plans/archive/Dev-HEMP.md H38).

use super::*;
use crate::hemp::built::plan;
use crate::hemp::read::story_rows;

const STORY: &str = r#"<process-story title="Fulfil Order">
    <activity id="a1ord" actors="Customer"><action>places an order</action></activity>
    <activity id="a2pck" actors="Packer"><condition>When all items of the order are picked and nothing is missing from the
        shelves of the warehouse</condition><action>packs the shipment, weighs it and prints its label</action></activity>
    <activity id="a3old" removed="true"><action>is gone</action></activity>
    <alternate after="a2pck"><activity id="a5dmg" actors="Packer"><action>sets a damaged item aside</action></activity></alternate>
    <period name="weekly"><activity id="a4cnt" actors="Packer"><action>counts the boxes</action></activity></period>
</process-story>
"#;

#[test]
fn a_page_from_a_story_has_its_steps_as_headings_and_goes_with_its_link() {
    let outline = outline_of(STORY).unwrap();
    let rows = story_rows(&outline, "site", &|actor| actor.to_string());
    let hemp = Text {
        root_id: "r".into(),
        relative: "site/hemp/story/Fulfil.xml".into(),
        base: Some("h".into()),
        text: STORY.into(),
    };
    let page = Text {
        root_id: "r".into(),
        relative: "site/docs/Fulfil.md".into(),
        base: None,
        text: new_page_text("Fulfil Order", &story_parts(&rows)),
    };
    let built = Built::File("docs/Fulfil.md".into());
    let reference = Reference::parse("site:story/Fulfil").unwrap();
    let changes = plan(&hemp, "site", None, "documents", &built, &page, None, &reference).unwrap();
    let text_of = |end: &str| {
        let change = changes.iter().find(|change| change.relative.ends_with(end)).unwrap();
        change.text.clone().unwrap()
    };
    assert_eq!(
        text_of(".md"),
        "# Fulfil Order\n<!-- hemp: site:story/Fulfil -->\n\n## Customer places an order\n\n## When all items of the \
         order are picked and nothing is missing from the shelves of the ...\n\nWhen all items of the order are picked and \
         nothing is missing from the shelves of the warehouse, Packer packs the shipment, weighs it and prints its \
         label.\n\n### Packer sets a damaged item aside\n\n## weekly\n\n### Packer counts the boxes\n"
    );
    let story = text_of(".xml");
    assert!(
        story
            .contains("title=\"Fulfil Order\">\n    <link type=\"documents\" file=\"docs/Fulfil.md\"/>\n    <activity"),
        "{story}"
    );
    assert_eq!(
        documented(&outline_of(&story).unwrap(), "site"),
        [("component://site/docs/Fulfil.md".to_string(), None)]
    );
}

#[test]
fn a_page_is_named_under_docs_and_titled_by_its_first_heading() {
    assert_eq!(page_file("", "Fulfil").unwrap(), "docs/Fulfil.md");
    assert_eq!(page_file("screen/Packing", "Fulfil").unwrap(), "docs/screen/Packing.md");
    assert_eq!(page_file("docs/a.md", "Fulfil").unwrap(), "docs/a.md");
    assert!(page_file("docs/plans/a.md", "Fulfil").is_err());
    assert!(page_file("../a.md", "Fulfil").is_err());
    assert_eq!(
        page_title("docs/a.md", "---\nx: 1\n---\n\n```\n# code\n```\n## Packing ##\n"),
        "Packing"
    );
    assert_eq!(page_title("docs/a.md", "Packing\n=======\n"), "Packing");
    assert_eq!(page_title("docs/screen/a.md", "no heading\n"), "a");
}
