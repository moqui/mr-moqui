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

//! The offer from a diff over a small index: a story with two activities, an outline element designing one of them
//! and implemented by a form of the Pack screen (tagged, beside an untagged form), a process outline designing the
//! other with a tagged Rust file, and a file of no design.

use moqui_devkit::autodoc::source::MemorySource;
use moqui_devkit::index::extract::extract;
use moqui_devkit::index::{FileInfo, MemoryIndex};
use moqui_devkit::ArtifactKind;

use super::*;

const PACK: &str = "my-site:story/FulfilOrder#a7k2";
const LABEL: &str = "my-site:story/FulfilOrder#a4tc";

const FILES: &[(ArtifactKind, &str, &str)] = &[
    (
        ArtifactKind::Hemp,
        "hemp/story/FulfilOrder.xml",
        r#"<process-story title="Fulfil Order">
    <activity id="a7k2" actors="Packer"><action>packs the shipment</action></activity>
    <activity id="a4tc" actors="Packer"><action>labels it</action></activity>
</process-story>"#,
    ),
    (
        ArtifactKind::Hemp,
        "hemp/outline/Pack.xml",
        r#"<screen-outline title="Pack">
    <element id="e3m9" kind="form" label="Packed quantities">
        <link type="designs" ref="story/FulfilOrder#a7k2"/>
        <link type="implements" artifact="form:component://my-site/screen/MySite/Pack.xml#PackForm"/>
    </element>
</screen-outline>"#,
    ),
    (
        ArtifactKind::Hemp,
        "hemp/process/Reserve.xml",
        r#"<process-outline title="Reserve"><link type="designs" ref="story/FulfilOrder#a4tc"/>
    <step id="t1rs"><text>Reserve the stock</text></step></process-outline>"#,
    ),
    (
        ArtifactKind::Screen,
        "screen/MySite/Pack.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<screen>
    <widgets>
        <!-- TAG my-site:outline/Pack#e3m9 -->
        <form-single name="PackForm">
            <field name="quantity"><default-field><text-line/></default-field></field>
        </form-single>
        <form-single name="NotesForm">
            <field name="note"><default-field><text-line/></default-field></field>
        </form-single>
    </widgets>
</screen>"#,
    ),
    (
        ArtifactKind::Rust,
        "src/reserve.rs",
        "// hemp: my-site:process/Reserve#t1rs\nfn reserve() {}\n",
    ),
];

/// The index the extractor and the resolver make of [`FILES`] and `more`, each file at `/c/my-site/<file>`.
fn index(more: &[(ArtifactKind, &str, &str)]) -> MemoryIndex {
    let mut index = MemoryIndex::default();
    for (kind, file, text) in FILES.iter().chain(more) {
        let location = format!("component://my-site/{file}");
        let path = format!("/c/my-site/{file}");
        let info = FileInfo {
            path: &path,
            location: &location,
            component: "my-site",
            kind: *kind,
        };
        // the fixture writes its tag as TAG, so moqui check --hemp does not read it as this file's own
        let text = text.replace("<!-- TAG ", "<!-- hemp: ");
        let read = extract(&info, &text).unwrap_or_else(|err| panic!("{file}: {err}"));
        index.artifacts.extend(read.artifacts);
        index.refs.extend(read.refs.into_iter().map(|row| (path.clone(), row)));
    }
    index.resolve_all(&|_| false);
    index
}

fn input(path: &str, ranges: &[(u32, u32)]) -> Input {
    Input {
        changed: Changed {
            path: path.to_string(),
            ranges: ranges.to_vec(),
            whole: ranges.is_empty(),
            deleted: false,
        },
        file: PathBuf::from(format!("/c/my-site/{path}")),
        component: "my-site".to_string(),
        component_dir: String::new(),
    }
}

/// The offer of `inputs` over the fixture, with `texts` for the files the index has nothing of.
fn offered(inputs: &[Input], texts: &[(&str, &str)]) -> Offer {
    offered_with(&[], inputs, texts)
}

/// [`offered`] over the fixture with the files `more`.
fn offered_with(more: &[(ArtifactKind, &str, &str)], inputs: &[Input], texts: &[(&str, &str)]) -> Offer {
    let index = index(more);
    let source = MemorySource::new(&index);
    let of_file = |path: &Path| {
        let path = path.display().to_string();
        index
            .artifacts
            .iter()
            .filter(|row| row.path == path)
            .cloned()
            .collect::<Vec<_>>()
    };
    let read = |path: &Path| {
        texts
            .iter()
            .find(|(file, _)| path.ends_with(file))
            .map(|(_, text)| (*text).to_string())
    };
    offer(
        inputs,
        &Sources {
            index: &source,
            of_file: &of_file,
            read: &read,
        },
    )
}

fn references(offer: &Offer) -> Vec<&str> {
    offer
        .activities
        .iter()
        .map(|offered| offered.reference.as_str())
        .collect()
}

#[test]
fn a_diff_parses_to_the_new_side_of_each_hunk() {
    let diff = "diff --git a/screen/MySite/Pack.xml b/screen/MySite/Pack.xml\nindex 1..2 100644\n\
        --- a/screen/MySite/Pack.xml\n+++ b/screen/MySite/Pack.xml\n@@ -5 +5,2 @@ <screen>\n-a\n+b\n+c\n\
        @@ -9,3 +10,0 @@\n-x\n-y\n-z\n\
        diff --git a/data/Old Seed.xml b/data/Old Seed.xml\ndeleted file mode 100644\n--- a/data/Old Seed.xml\t\n+++ /dev/null\n\
        @@ -1,2 +0,0 @@\n-a\n-b\n\
        diff --git a/bin/run.sh b/bin/run.sh\nold mode 100644\nnew mode 100755\n\
        diff --git a/img/Old.png b/img/Old.png\ndeleted file mode 100644\nindex 1..0\nBinary files a/img/Old.png and /dev/null differ\n\
        diff --git a/img/New.png b/img/New.png\nnew file mode 100644\nindex 0..1\nBinary files /dev/null and b/img/New.png differ\n\
        diff --git a/x.xml b/x.xml\n--- a/x.xml\n+++ b/x.xml\n@@ -1 +4294967295,9 @@\n";
    let files = parse_diff(diff);
    assert_eq!(files.len(), 6, "{files:?}");
    assert_eq!(files[0].path, "screen/MySite/Pack.xml");
    assert_eq!(files[0].ranges, [(5, 6), (10, 10)]);
    assert!(!files[0].whole && !files[0].deleted);
    assert_eq!((files[1].path.as_str(), files[1].deleted), ("data/Old Seed.xml", true));
    // a change of mode alone has no lines; a deleted binary file is deleted, a new one whole
    assert_eq!((files[2].path.as_str(), files[2].whole), ("bin/run.sh", false));
    assert_eq!(
        (files[3].path.as_str(), files[3].deleted, files[3].whole),
        ("img/Old.png", true, false)
    );
    assert_eq!((files[4].path.as_str(), files[4].whole), ("img/New.png", true));
    assert_eq!(files[5].ranges, [(u32::MAX, u32::MAX)]);
}

/// A file the index has not read gives the tags nearest each changed range: the last at or above its start and those
/// in it, never one below a range; a whole file gives every tag.
#[test]
fn the_tags_nearest_the_changed_lines() {
    let tags = vec![(3, "a"), (10, "b"), (20, "c"), (30, "d")];
    let changed = |ranges: &[(u32, u32)]| Changed {
        path: "f.js".to_string(),
        ranges: ranges.to_vec(),
        whole: ranges.is_empty(),
        deleted: false,
    };
    let kept = |ranges: &[(u32, u32)]| -> Vec<&str> {
        nearest_tags(tags.clone(), &changed(ranges))
            .into_iter()
            .map(|(_, tag)| tag)
            .collect()
    };
    assert_eq!(kept(&[(12, 12)]), ["b"]);
    assert_eq!(kept(&[(12, 21), (31, 31)]), ["b", "c", "d"]);
    assert!(kept(&[(1, 2)]).is_empty());
    assert_eq!(kept(&[]), ["a", "b", "c", "d"]);
}

/// A hunk in the tagged form: its nearest artifact is the form, whose tag's element designs a7k2; why says the file,
/// the line and the artifact. A hunk in the untagged form goes up to the screen. The story file's changed line is its
/// activity; the Rust file's tag reaches a4tc through the process outline; a file of no design is listed.
#[test]
fn from_a_diff_to_the_activities_with_why() {
    let found = offered(
        &[
            input("screen/MySite/Pack.xml", &[(6, 6)]),
            input("hemp/story/FulfilOrder.xml", &[(3, 3)]),
            input("src/reserve.rs", &[(2, 2)]),
            input("data/Seed.xml", &[(1, 4)]),
        ],
        &[("data/Seed.xml", "<entity-facade-xml/>\n")],
    );
    assert_eq!(references(&found), [PACK, LABEL], "{found:?}");
    assert_eq!(
        found.activities[0].why[0],
        Why {
            path: "screen/MySite/Pack.xml".to_string(),
            line: 6,
            artifact: "form-field:component://my-site/screen/MySite/Pack.xml#PackForm@quantity".to_string(),
        }
    );
    assert_eq!(found.activities[0].sentence, "Packer packs the shipment.");
    let label_why: Vec<&str> = found.activities[1].why.iter().map(|why| why.path.as_str()).collect();
    assert_eq!(label_why, ["hemp/story/FulfilOrder.xml", "src/reserve.rs"]);
    assert_eq!(found.unmatched, ["data/Seed.xml"]);
    assert_eq!((found.files, found.truncated), (4, false));

    // the untagged form's field: no activity of its own or its form's, so its screen's
    let up = offered(&[input("screen/MySite/Pack.xml", &[(9, 9)])], &[]);
    assert_eq!(references(&up), [PACK], "{up:?}");
    assert_eq!(
        up.activities[0].why[0].artifact,
        "form-field:component://my-site/screen/MySite/Pack.xml#NotesForm@note"
    );
    // the story's own line (its title) delivers none
    let title = offered(&[input("hemp/story/FulfilOrder.xml", &[(1, 1)])], &[]);
    assert!(
        title.activities.is_empty() && title.unmatched == ["hemp/story/FulfilOrder.xml"],
        "{title:?}"
    );
}

/// A file the index has nothing of: a new story file of a worktree by its lines, and a new tagged file by its tags.
#[test]
fn from_the_text_of_a_file_the_index_has_not_read() {
    let story = "<process-story title=\"Receive\">\n    <activity id=\"a5rc\"><action>receives</action></activity>\n\
        <activity id=\"a6pt\"><action>puts it away</action></activity>\n    <activity id=\"a9m4\" removed=\"true\"/>\n\
        </process-story>\n";
    let found = offered(
        &[input("hemp/story/Receive.xml", &[(3, 4)])],
        &[("hemp/story/Receive.xml", story)],
    );
    assert_eq!(references(&found), ["my-site:story/Receive#a6pt"], "{found:?}");
    assert_eq!(found.activities[0].sentence, "puts it away.");
    let whole = offered(
        &[input("hemp/story/Receive.xml", &[])],
        &[("hemp/story/Receive.xml", story)],
    );
    assert_eq!(
        references(&whole),
        ["my-site:story/Receive#a5rc", "my-site:story/Receive#a6pt"]
    );
    let tagged = offered(
        &[input("screen/MySite/pack.js", &[])],
        &[(
            "screen/MySite/pack.js",
            "// hemp: my-site:outline/Pack#e3m9\nfunction pack() {}\n// hemp: my-site:story/Other#a1aa\n",
        )],
    );
    assert_eq!(references(&tagged), [PACK, "my-site:story/Other#a1aa"], "{tagged:?}");
    assert_eq!(tagged.activities[0].why[0].artifact, "hemp: my-site:outline/Pack#e3m9");
    // of the Markdown files only a page has tags, as in the index
    let page = "# Packing\n<!-- hemp: my-site:story/Other#a1aa -->\n";
    for (path, offers) in [("docs/Packing.md", 1), ("README.md", 0), ("docs/plans/Next.md", 0)] {
        let found = offered(&[input(path, &[])], &[(path, page)]);
        assert_eq!(found.activities.len(), offers, "{path}: {found:?}");
    }
}

/// Two hunks at one artifact are one reason; two artifacts leading to one activity are two; past the cap of files no
/// more are looked at.
#[test]
fn a_large_diff_traces_each_artifact_once_and_stops_at_its_cap() {
    let found = offered(&[input("screen/MySite/Pack.xml", &[(6, 6), (7, 7), (9, 9)])], &[]);
    assert_eq!(references(&found), [PACK]);
    assert_eq!(found.activities[0].why.len(), 2, "{found:?}");
    let inputs: Vec<Input> = (0..MAX_FILES + 5)
        .map(|at| input(&format!("data/D{at}.xml"), &[]))
        .collect();
    let capped = offered(&inputs, &[]);
    assert!(capped.truncated);
    assert_eq!((capped.files, capped.unmatched.len()), (MAX_FILES + 5, MAX_FILES));
}

/// A screen of more untagged forms than the cap of traces: each is traced, then its screen, until the cap; past it no
/// parent is asked and no other file is looked at, and the offer says it is partial.
#[test]
fn past_the_cap_of_traces_the_offer_stops() {
    let forms: String = (0..MAX_ARTIFACTS + 10)
        .map(|at| format!("        <form-single name=\"F{at}\"/>\n"))
        .collect();
    let screen = format!("<screen>\n    <widgets>\n{forms}    </widgets>\n</screen>\n");
    let lines = u32::try_from(MAX_ARTIFACTS + 15).unwrap();
    let found = offered_with(
        &[(ArtifactKind::Screen, "screen/MySite/Big.xml", screen.as_str())],
        &[
            input("screen/MySite/Big.xml", &[(3, lines)]),
            input("hemp/story/FulfilOrder.xml", &[(3, 3)]),
        ],
        &[],
    );
    assert!(found.truncated, "{found:?}");
    assert!(found.activities.is_empty(), "{found:?}");
    assert_eq!(found.unmatched, ["screen/MySite/Big.xml"]);
}
