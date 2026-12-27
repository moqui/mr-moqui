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

//! The HEMP registry (plans/archive/Dev-HEMP.md §3.2, §3.3, H28, H29): the file kinds of a `hemp/` set, the kinds of
//! item a link can name with their id letters, and the link types with what each is from and to, the file it is written
//! in, its flow, whether a tag mirrors it, what state it counts for and whether it carries a pin. The extractor, the
//! check, the trace, the pins and the coverage lines are made from these tables, so a link type is added here and
//! nowhere else.

/// Where the files of a kind are under `hemp/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// One file (`actors.xml`); the name is the path without `.xml`.
    Single(&'static str),
    /// A file per artifact in a directory (`story/<Name>.xml`).
    Dir(&'static str),
}

/// A kind of HEMP file.
#[derive(Clone, Copy, Debug)]
pub struct FileKind {
    /// The kind of the file's artifact in the index (`story`), the kind in front of its index id.
    pub kind: &'static str,
    /// The root element (`process-story`); empty for a board, which is Excalidraw JSON.
    pub root: &'static str,
    pub place: Place,
    /// The file's extension.
    pub extension: &'static str,
    /// The attribute of the root naming the artifact the file is named for (`story` in an analysis), renamed with it.
    pub names: Option<&'static str>,
}

/// The kinds of HEMP file. A layout sketch (`outline/<Screen>.excalidraw`) is a `board` found in `outline/`.
pub const FILES: &[FileKind] = &[
    file("business-case", "business-case", Place::Single("business-case"), None),
    file("actors", "actors", Place::Single("actors"), None),
    file("requirements", "requirements", Place::Single("requirements"), None),
    file("story", "process-story", Place::Dir("story"), None),
    file(
        "experience",
        "experience-story",
        Place::Dir("experience"),
        Some("actor"),
    ),
    file("analysis", "analysis", Place::Dir("analysis"), Some("story")),
    file("outline", "screen-outline", Place::Dir("outline"), None),
    file("data-concept", "data-concept", Place::Dir("data-statement"), None),
    file("process-outline", "process-outline", Place::Dir("process"), None),
    file("interface", "system-interface", Place::Dir("interface"), None),
    file("scenario", "test-scenario", Place::Dir("scenario"), Some("story")),
    file("review", "implementation-review", Place::Dir("review"), Some("story")),
    file("graphic-design", "graphic-design", Place::Dir("graphic-design"), None),
    file("deployment-plan", "deployment-plan", Place::Dir("deployment"), None),
    // the board is last: [`file_of_path`] takes the last row for an `.excalidraw`
    FileKind {
        kind: "board",
        root: "",
        place: Place::Dir("board"),
        extension: "excalidraw",
        names: None,
    },
];

const fn file(kind: &'static str, root: &'static str, place: Place, names: Option<&'static str>) -> FileKind {
    FileKind {
        kind,
        root,
        place,
        extension: "xml",
        names,
    }
}

/// The directories under `hemp/` that hold no artifacts: supporting documents, checked to exist from a story.
pub const UNREAD_DIRS: &[&str] = &["supporting"];

/// A kind of item inside a HEMP file that a link can name.
#[derive(Clone, Copy, Debug)]
pub struct ItemKind {
    /// The item's kind in the index (`activity`).
    pub kind: &'static str,
    /// The root element of the file it is in.
    pub root: &'static str,
    /// Its element.
    pub element: &'static str,
    /// The letter its id starts with; `None` for an actor, whose id is its name without spaces.
    pub prefix: Option<char>,
}

/// The kinds of item. Two kinds may share an element in different files (`field`, `step`).
pub const ITEMS: &[ItemKind] = &[
    item("objective", "business-case", "objective", Some('o')),
    item("actor", "actors", "actor", None),
    item("requirement", "requirements", "requirement", Some('r')),
    item("idea", "requirements", "idea", Some('i')),
    item("activity", "process-story", "activity", Some('a')),
    item("paragraph", "experience-story", "paragraph", Some('p')),
    item("overlap", "analysis", "overlap", Some('n')),
    item("gap", "analysis", "gap", Some('n')),
    item("outline-section", "screen-outline", "section", Some('s')),
    item("outline-element", "screen-outline", "element", Some('e')),
    item("outline-field", "screen-outline", "field", Some('f')),
    item("data-statement", "data-concept", "statement", Some('d')),
    item("process-step", "process-outline", "step", Some('t')),
    item("interface-field", "system-interface", "field", Some('f')),
    item("scenario-step", "test-scenario", "step", Some('c')),
    item("review-item", "implementation-review", "item", Some('v')),
    item("style-rule", "graphic-design", "rule", Some('g')),
    item("environment", "deployment-plan", "environment", Some('e')),
    item("migration-item", "deployment-plan", "migration", Some('m')),
    item("cutover-step", "deployment-plan", "step", Some('c')),
];

const fn item(kind: &'static str, root: &'static str, element: &'static str, prefix: Option<char>) -> ItemKind {
    ItemKind {
        kind,
        root,
        element,
        prefix,
    }
}

/// Which way a link points along the process (§3.3). The trace follows one flow (§3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// From a later artifact back to what it came from.
    Requirements,
    /// From a requirement or design toward what is built.
    Implementation,
    /// A high-level activity to its detailed story: walked toward implementation, and backwards toward requirements.
    Detail,
    /// Not walked: an actor is a hub, a board and the Screen Flow are siblings.
    None,
}

/// What a link may point to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// HEMP items or files of these kinds, by a reference (`ref`).
    Hemp(&'static [&'static str]),
    /// Implementation artifacts of these index kinds, by their index id (`artifact`).
    Artifact(&'static [&'static str]),
    /// A file of the component that the index does not otherwise read (`file`): Rust, `.qvue`, client JavaScript, CSS.
    File,
    /// A documentation page (`file`): a Markdown file of a component's `docs/`, the design's own component's by its path
    /// there (`docs/screen/Packing.md`), another's with it (`component://my-site/docs/Packing.md`).
    Page,
    /// Anything: a HEMP item or an implementation artifact (a board's element).
    Any,
}

/// Whether a tag in the target mirrors the link (§3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    /// The target has no tag: the link is to a HEMP item, which the index answers in reverse.
    NotApplicable,
    /// A usage link: in the HEMP file only, never a tag (an upstream screen, a mapped field).
    No,
    /// A built-for link: the target, when its file is in a component the user can write, carries a tag naming the
    /// item.
    Yes,
    /// The link is the tag itself (`hemp-tag`), written in the implementation file.
    IsTag,
}

/// A row of the link registry.
#[derive(Clone, Copy, Debug)]
pub struct LinkType {
    /// The `type` of a `<link>` (`designs`), or the attribute for the two written as attributes (`actors`, `detail`).
    pub name: &'static str,
    /// Its reference type in the artifact index (`hemp-designs`).
    pub ref_type: &'static str,
    /// The kinds of item or file it is from.
    pub from: &'static [&'static str],
    pub to: Target,
    pub flow: Flow,
    pub tag: Tag,
    /// For finding, never for counting: an outline element's form, a design's code file.
    pub optional: bool,
    /// What it counts for in the derived state (§3.6), for the coverage lines; empty when nothing.
    pub state: &'static str,
    /// The link, written on a file, also links that file's items to its target for the check of their tags
    /// (`hemp.unlinked`): a scenario's `spec` link covers the tag of each step above the feature made for it (§3.4). Only
    /// `spec` does.
    pub covers_items: bool,
    /// The link carries a pin (`pin="1a2b3c4d"`, [`super::pin`]): what its activity said when it was made or last
    /// confirmed. The links that something was made or judged by: a design, an analysis, a test, a review and a step of
    /// a deployment. What feeds a story (an objective, a requirement, an experience) takes none.
    pub pinned: bool,
}

/// The index kinds of a screen a design may be built as.
const SCREENS: &[&str] = &["screen", "screen-extend"];

/// The link registry (§3.3). `implements` has a row for each kind of design; [`link_type`] finds the one for a
/// `from` kind.
pub const LINKS: &[LinkType] = &[
    link(
        "actors",
        "hemp-actor",
        &["activity", "cutover-step"],
        Target::Hemp(&["actor"]),
        Flow::None,
        Tag::NotApplicable,
        "",
    ),
    link(
        "detail",
        "hemp-detail",
        &["activity"],
        Target::Hemp(&["story"]),
        Flow::Detail,
        Tag::NotApplicable,
        "the least of the detail's",
    ),
    link(
        "objective",
        "hemp-objective",
        &["objective"],
        Target::Hemp(&["activity"]),
        Flow::Requirements,
        Tag::NotApplicable,
        "",
    ),
    link(
        "requires",
        "hemp-requires",
        &["requirement"],
        Target::Hemp(&["activity"]),
        Flow::Requirements,
        Tag::NotApplicable,
        "",
    ),
    link(
        "incorporates",
        "hemp-incorporates",
        &["idea"],
        Target::Hemp(&["activity"]),
        Flow::Requirements,
        Tag::NotApplicable,
        "",
    ),
    link(
        "experience",
        "hemp-experience",
        &["paragraph"],
        Target::Hemp(&["activity"]),
        Flow::Requirements,
        Tag::NotApplicable,
        "",
    ),
    LinkType {
        pinned: true,
        ..link(
            "analysed",
            "hemp-analysed",
            &["overlap", "gap"],
            Target::Hemp(&["activity"]),
            Flow::Requirements,
            Tag::NotApplicable,
            "analysed",
        )
    },
    link(
        "existing",
        "hemp-existing",
        &["overlap"],
        Target::Artifact(&["screen", "screen-extend", "form", "transition", "service", "rest"]),
        Flow::Implementation,
        Tag::No,
        "overlap",
    ),
    LinkType {
        pinned: true,
        ..link(
            "designs",
            "hemp-designs",
            &["outline-element", "process-outline", "interface", "data-statement"],
            Target::Hemp(&["activity"]),
            Flow::Requirements,
            Tag::NotApplicable,
            "designed, but not by a data statement alone",
        )
    },
    link(
        "styles",
        "hemp-styles",
        &["graphic-design"],
        Target::Hemp(&["outline"]),
        Flow::Requirements,
        Tag::NotApplicable,
        "the outline's graphic design",
    ),
    LinkType {
        pinned: true,
        ..link(
            "serves",
            "hemp-serves",
            &["cutover-step"],
            Target::Hemp(&["activity"]),
            Flow::Requirements,
            Tag::NotApplicable,
            "",
        )
    },
    link(
        "target",
        "hemp-target",
        &["outline-element"],
        Target::Hemp(&["outline"]),
        Flow::None,
        Tag::NotApplicable,
        "",
    ),
    link(
        "maps",
        "hemp-maps",
        &["outline-field", "interface-field"],
        Target::Artifact(&["field"]),
        Flow::Implementation,
        Tag::No,
        "",
    ),
    link(
        "maps",
        "hemp-maps",
        &["migration-item"],
        Target::Artifact(&["entity", "field"]),
        Flow::Implementation,
        Tag::No,
        "",
    ),
    link(
        "prototype",
        "hemp-prototype",
        &["outline"],
        Target::Artifact(&["screen"]),
        Flow::Implementation,
        Tag::Yes,
        "the wireframe's coverage",
    ),
    link(
        "implements",
        "hemp-implements",
        &["outline"],
        Target::Artifact(SCREENS),
        Flow::Implementation,
        Tag::Yes,
        "implemented",
    ),
    link(
        "implements",
        "hemp-implements",
        &["process-outline"],
        Target::Artifact(&["service", "seca", "eeca"]),
        Flow::Implementation,
        Tag::Yes,
        "implemented",
    ),
    link(
        "implements",
        "hemp-implements",
        &["interface"],
        Target::Artifact(&["service", "rest"]),
        Flow::Implementation,
        Tag::Yes,
        "implemented",
    ),
    link(
        "implements",
        "hemp-implements",
        &["data-statement"],
        Target::Artifact(&["entity", "extend-entity", "field", "relationship", "data"]),
        Flow::Implementation,
        Tag::Yes,
        "the statement's coverage",
    ),
    link(
        "implements",
        "hemp-implements",
        &["graphic-design"],
        Target::Artifact(&["data"]),
        Flow::Implementation,
        Tag::Yes,
        "",
    ),
    link(
        "implements",
        "hemp-implements",
        &["migration-item"],
        Target::Artifact(&["service", "data"]),
        Flow::Implementation,
        Tag::Yes,
        "the migration item's coverage",
    ),
    LinkType {
        optional: true,
        ..link(
            "implements",
            "hemp-implements",
            &["outline-element"],
            Target::Artifact(&["form", "transition"]),
            Flow::Implementation,
            Tag::Yes,
            "",
        )
    },
    LinkType {
        optional: true,
        ..link(
            "code",
            "hemp-code",
            &[
                "outline",
                "outline-element",
                "data-concept",
                "data-statement",
                "process-outline",
                "process-step",
                "interface",
                "scenario",
                "scenario-step",
                "graphic-design",
                "style-rule",
            ],
            Target::File,
            Flow::Implementation,
            Tag::Yes,
            "",
        )
    },
    link(
        "documents",
        "hemp-documents",
        &["story", "activity", "outline"],
        Target::Page,
        Flow::Implementation,
        Tag::Yes,
        "the story's and the outline's documentation",
    ),
    LinkType {
        covers_items: true,
        ..link(
            "spec",
            "hemp-spec",
            &["scenario"],
            Target::Artifact(&["script"]),
            Flow::Implementation,
            Tag::Yes,
            "",
        )
    },
    LinkType {
        pinned: true,
        ..link(
            "tests",
            "hemp-tests",
            &["scenario-step"],
            Target::Hemp(&["activity"]),
            Flow::Requirements,
            Tag::NotApplicable,
            "",
        )
    },
    LinkType {
        pinned: true,
        ..link(
            "reviews",
            "hemp-reviews",
            &["review-item"],
            Target::Hemp(&["activity"]),
            Flow::Requirements,
            Tag::NotApplicable,
            "supported, accepted",
        )
    },
    link(
        "drawn",
        "hemp-drawn",
        &["board"],
        Target::Any,
        Flow::None,
        Tag::NotApplicable,
        "",
    ),
    link("tag", "hemp-tag", &[], Target::Any, Flow::Requirements, Tag::IsTag, ""),
];

const fn link(
    name: &'static str,
    ref_type: &'static str,
    from: &'static [&'static str],
    to: Target,
    flow: Flow,
    tag: Tag,
    state: &'static str,
) -> LinkType {
    LinkType {
        name,
        ref_type,
        from,
        to,
        flow,
        tag,
        optional: false,
        state,
        covers_items: false,
        pinned: false,
    }
}

/// The file kind of a root element.
pub fn file_of_root(root: &str) -> Option<&'static FileKind> {
    FILES.iter().find(|file| !file.root.is_empty() && file.root == root)
}

/// The file kind of an index kind (`story`).
pub fn file_of_kind(kind: &str) -> Option<&'static FileKind> {
    FILES.iter().find(|file| file.kind == kind)
}

/// The file kind of a path under `hemp/` (`story/FulfilOrder.xml`, `outline/Pack.excalidraw`), or `None` for a
/// supporting document, an image or anything else no kind holds.
pub fn file_of_path(path: &str) -> Option<&'static FileKind> {
    let (stem, extension) = path.rsplit_once('.')?;
    if extension == "excalidraw" {
        let (dir, name) = stem.split_once('/')?;
        return (matches!(dir, "board" | "outline") && !name.is_empty() && !name.contains('/'))
            .then(|| &FILES[FILES.len() - 1]);
    }
    if extension != "xml" {
        return None;
    }
    FILES.iter().find(|file| match file.place {
        Place::Single(name) => stem == name,
        Place::Dir(dir) => stem
            .strip_prefix(dir)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|name| !name.is_empty() && !name.contains('/')),
    })
}

/// The item kind of an element in a file of the root element `root`.
pub fn item_of_element(root: &str, element: &str) -> Option<&'static ItemKind> {
    ITEMS.iter().find(|item| item.root == root && item.element == element)
}

/// The item kind of an index kind (`activity`).
pub fn item_of_kind(kind: &str) -> Option<&'static ItemKind> {
    ITEMS.iter().find(|item| item.kind == kind)
}

/// The registry row of a link of the type `name` from an item or file of the kind `from`; `None` when the type may
/// not be written there.
pub fn link_type(name: &str, from: &str) -> Option<&'static LinkType> {
    LINKS.iter().find(|link| link.name == name && link.from.contains(&from))
}

/// The registry rows of a reference type (`hemp-implements` has several).
pub fn rows_of_ref_type(ref_type: &str) -> impl Iterator<Item = &'static LinkType> + '_ {
    LINKS.iter().filter(move |link| link.ref_type == ref_type)
}

/// The element of a round of an implementation review. The links of a round before the last are a record of what was
/// reviewed then: they keep their pins, which are compared with nothing.
pub const ROUND: &str = "round";

/// Whether the links of a reference type carry a pin ([`LinkType::pinned`]); every row of a type agrees.
pub fn is_pinned(ref_type: &str) -> bool {
    rows_of_ref_type(ref_type).any(|link| link.pinned)
}

/// The flow of a reference type, or `None` when it is not a HEMP type. Every row of a type shares its flow.
pub fn flow_of(ref_type: &str) -> Option<Flow> {
    rows_of_ref_type(ref_type).next().map(|link| link.flow)
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
