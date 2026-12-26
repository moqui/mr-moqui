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
use crate::index::extract::{extract, FileInfo};
use crate::ArtifactKind;

/// The memory index of the files of `hemp/` in `dir`, each a component, a path and its text, written there.
fn set_in(dir: &Path, files: &[(&str, &str, &str)]) -> MemoryIndex {
    for (component, path, text) in files {
        let at = dir.join(component).join("hemp").join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    read(dir, files)
}

fn read(dir: &Path, files: &[(&str, &str, &str)]) -> MemoryIndex {
    let mut index = MemoryIndex::default();
    for (component, path, _) in files {
        let at = dir.join(component).join("hemp").join(path).display().to_string();
        let info = FileInfo {
            path: &at,
            location: &format!("component://{component}/hemp/{path}"),
            component,
            kind: ArtifactKind::Hemp,
        };
        let text = std::fs::read_to_string(&at).unwrap();
        index.take_rows(at.clone(), extract(&info, &text).unwrap());
    }
    index.resolve_all(&|_: &str| false);
    index
}

const STORY: &str = r#"<process-story title="Fulfil">
    <activity id="a7k2" actors="Packer"><action>packs the shipment</action></activity>
    <activity id="a8wn" actors="Packer"><action>weighs it</action></activity>
</process-story>"#;

const OUTLINE: &str = "<screen-outline title=\"Pack\">\r\n  <section id=\"s1aa\">\r\n    <element id=\"e3m9\"><link type=\"designs\"   ref=\"story/Fulfil#a7k2\"/></element>\r\n    <element id=\"e4aa\"><link type=\"designs\" ref=\"story/Fulfil#a8wn\"/><link type=\"designs\" ref=\"story/Gone#a1aa\"/></element>\r\n  </section>\r\n</screen-outline>\r\n";

const SCENARIO: &str = r#"<test-scenario story="my-site:story/Fulfil"><step id="c1aa"><text>pack</text><link type="tests" ref="my-site:story/Fulfil#a7k2"/></step></test-scenario>"#;

#[test]
fn the_command_pins_what_has_none_and_confirms_what_changed() {
    let dir = std::env::temp_dir().join(format!("moqui-hemp-pins-{}", std::process::id()));
    let dir = dir.as_path();
    let files = [
        ("my-site", "story/Fulfil.xml", STORY),
        ("my-site", "outline/Pack.xml", OUTLINE),
        ("upstream", "scenario/Fulfil.xml", SCENARIO),
    ];
    let text =
        |component: &str, path: &str| std::fs::read_to_string(dir.join(component).join("hemp").join(path)).unwrap();
    let every = |_: &str| true;
    let index = set_in(dir, &files);

    // a pin on every link with an activity, of the set asked for, and nothing else of the file changed
    let plan = missing(&index, &["my-site".to_string()]);
    assert_eq!((plan.count(), plan.files.len(), plan.no_activity), (2, 1, 1));
    let report = write_plan(&plan, &every);
    assert_eq!((report.written.len(), report.failed.len()), (1, 0));
    let packs = crate::hemp::pin::Said::new("Packer", "", "packs the shipment").pin();
    let weighs = crate::hemp::pin::Said::new("Packer", "", "weighs it").pin();
    let pinned = OUTLINE
        .replace("#a7k2\"", &format!("#a7k2\" pin=\"{packs}\""))
        .replace("#a8wn\"", &format!("#a8wn\" pin=\"{weighs}\""));
    assert_eq!(text("my-site", "outline/Pack.xml"), pinned);
    assert_eq!(text("upstream", "scenario/Fulfil.xml"), SCENARIO);

    // the second time there is nothing to write; a component that is read only is told and left
    let index = read(dir, &files);
    assert_eq!(missing(&index, &["my-site".to_string()]).count(), 0);
    let upstream = missing(&index, &["upstream".to_string()]);
    let report = write_plan(&upstream, &|component| component != "upstream");
    assert_eq!((report.written.len(), report.read_only.get("upstream")), (0, Some(&1)));
    assert!(write_plan(&upstream, &every).failed.is_empty());

    // both activities change: a design's item confirms its own link, the activity every link to it
    let changed = STORY.replace("packs", "wraps").replace("weighs", "measures");
    std::fs::write(dir.join("my-site/hemp/story/Fulfil.xml"), changed).unwrap();
    let index = read(dir, &files);
    assert_eq!(missing(&index, &["my-site".to_string()]).count(), 0);
    let item = changed_of(&index, "my-site:outline/Pack#e4aa").unwrap();
    assert_eq!(item.count(), 1);
    assert!(write_plan(&item, &every).failed.is_empty());
    let wraps = crate::hemp::pin::Said::new("Packer", "", "wraps the shipment").pin();
    let measures = crate::hemp::pin::Said::new("Packer", "", "measures it").pin();
    assert_eq!(text("my-site", "outline/Pack.xml"), pinned.replace(&weighs, &measures));
    let index = read(dir, &files);
    let activity = changed_of(&index, "my-site:story/Fulfil#a7k2").unwrap();
    assert_eq!((activity.count(), activity.files.len()), (2, 2));
    assert!(write_plan(&activity, &every).failed.is_empty());
    assert_eq!(
        text("my-site", "outline/Pack.xml"),
        pinned.replace(&weighs, &measures).replace(&packs, &wraps)
    );
    let index = read(dir, &files);
    assert_eq!(changed_of(&index, "my-site:outline/Pack").unwrap().count(), 0);

    // what is no item to confirm is told
    assert!(changed_of(&index, "my-site:story/Fulfil").is_err());
    assert!(changed_of(&index, "my-site:outline/Nope").is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

/// An actor renamed by a pull: the links the rename alone changed are renewed, one whose activity says something else
/// too is not.
#[test]
fn an_actors_reference_renews_what_its_rename_alone_changed() {
    let dir = std::env::temp_dir().join(format!("moqui-hemp-renamed-{}", std::process::id()));
    let dir = dir.as_path();
    let pin = |actors: &str, action: &str| Said::new(actors, "", action).pin();
    let packs = pin("Packer Checker", "packs the shipment");
    let weighed = pin("Packer", "weighed it");
    let actors = r#"<actors><actor name="Packing Clerk" was="Packer"/><actor name="Checker"/></actors>"#;
    let story = STORY
        .replacen("\"Packer\"", "\"PackingClerk Checker\"", 1)
        .replace("\"Packer\"", "\"PackingClerk\"");
    let outline = OUTLINE
        .replace("#a7k2\"", &format!("#a7k2\" pin=\"{packs}\""))
        .replace("#a8wn\"", &format!("#a8wn\" pin=\"{weighed}\""));
    let files = [
        ("my-site", "actors.xml", actors),
        ("my-site", "story/Fulfil.xml", story.as_str()),
        ("my-site", "outline/Pack.xml", outline.as_str()),
    ];
    let index = set_in(dir, &files);
    let plan = changed_of(&index, "my-site:actors#PackingClerk").unwrap();
    assert!(write_plan(&plan, &|_| true).failed.is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.join("my-site/hemp/outline/Pack.xml")).unwrap(),
        outline.replace(&packs, &pin("PackingClerk Checker", "packs the shipment"))
    );
    assert!(changed_of(&index, "my-site:actors#Checker").is_err());
    // with another actor of the earlier id, an activity may have been given from that one to this
    let two = actors.replace("</actors>", "<actor name=\"Packer\"/></actors>");
    let index = set_in(dir, &[("my-site", "actors.xml", two.as_str()), files[1], files[2]]);
    let refused = changed_of(&index, "my-site:actors#PackingClerk")
        .err()
        .unwrap()
        .to_string();
    assert!(
        refused.contains("my-site:actors#Packer is another actor now"),
        "{refused}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_changed_since_it_was_read_is_not_pinned_by_line_alone() {
    let file = FilePins {
        component: "my-site".into(),
        pins: vec![PinWrite {
            line: 1,
            column: 1,
            pin: "11111111".into(),
            from: "my-site:outline/Pack#e3m9".into(),
            to: "my-site:story/Fulfil#a7k2".into(),
        }],
    };
    assert!(pinned_text(OUTLINE, &file).is_err());
}
