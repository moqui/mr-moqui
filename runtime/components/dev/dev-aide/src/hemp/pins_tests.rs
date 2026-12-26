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
use crate::hemp::links::rewrite_xml;
use crate::hemp::rename::moved_text;

/// The HEMP files of components, each a root of its component's name: `my-site/outline/Pack.xml` is the file
/// `hemp/outline/Pack.xml` of the root `my-site`.
#[derive(Default)]
struct Files(HashMap<(String, String), String>);

impl Files {
    fn of(files: &[(&str, &str, &str)]) -> Self {
        Self(
            files
                .iter()
                .map(|(component, path, text)| ((component.to_string(), format!("hemp/{path}")), text.to_string()))
                .collect(),
        )
    }

    fn at(&self, component: &str, path: &str) -> &str {
        &self.0[&(component.to_string(), format!("hemp/{path}"))]
    }

    /// The change that writes `text` over a file that is there, or makes it.
    fn change(&self, component: &str, path: &str, text: &str) -> FileChange {
        let relative = format!("hemp/{path}");
        if self.0.contains_key(&(component.to_string(), relative.clone())) {
            FileChange::update(component, &relative, "read", text.to_string())
        } else {
            FileChange::create(component, &relative, text.to_string())
        }
    }

    /// The files after the change set, its pins settled.
    fn after(&self, mut changes: Vec<FileChange>, remap: &Remap) -> Self {
        let reach: Vec<Place> = self
            .0
            .keys()
            .filter_map(|(component, relative)| self.place(component, relative))
            .collect();
        for renewal in renewals(self, &changes, remap, &reach) {
            let place = &renewal.place;
            let text = pinned::write(&self.read(place).unwrap(), &renewal.pins).unwrap();
            changes.push(FileChange::update(&place.root_id, &place.relative, "read", text));
        }
        settle(self, &mut changes, remap).unwrap();
        let mut files = self.0.clone();
        for change in changes {
            let key = (change.root_id, change.relative);
            match change.text {
                Some(text) => files.insert(key, text),
                None => files.remove(&key),
            };
        }
        Self(files)
    }
}

impl Texts for Files {
    fn place(&self, root_id: &str, relative: &str) -> Option<Place> {
        let path = relative.strip_prefix("hemp/")?;
        Some(Place {
            root_id: root_id.to_string(),
            relative: relative.to_string(),
            component: root_id.to_string(),
            path: path.to_string(),
        })
    }

    fn read(&self, place: &Place) -> Option<String> {
        self.0.get(&(place.root_id.clone(), place.relative.clone())).cloned()
    }

    fn locate(&self, _root_id: &str, component: &str, path: &str) -> Option<Place> {
        self.place(component, &format!("hemp/{path}"))
    }

    fn stories(&self, _root_id: &str) -> Vec<Place> {
        self.0
            .keys()
            .filter(|(_, relative)| relative.starts_with("hemp/story/"))
            .filter_map(|(component, relative)| self.place(component, relative))
            .collect()
    }
}

fn story(activities: &str) -> String {
    format!("<process-story title=\"Fulfil\">\n    {activities}\n</process-story>\n")
}

fn activity(id: &str, actors: &str, action: &str) -> String {
    format!("<activity id=\"{id}\" actors=\"{actors}\"><action>{action}</action></activity>")
}

fn outline(links: &str) -> String {
    format!("<screen-outline title=\"Pack\"><section id=\"s1aaa\"><element id=\"e1aaa\">{links}</element></section></screen-outline>\n")
}

fn designs(reference: &str, pin: &str) -> String {
    if pin.is_empty() {
        format!("<link type=\"designs\" ref=\"{reference}\"/>")
    } else {
        format!("<link type=\"designs\" ref=\"{reference}\" pin=\"{pin}\"/>")
    }
}

fn says(actors: &str, action: &str) -> String {
    Said::new(actors, "", action).pin()
}

fn actor(component: &str, id: &str) -> Reference {
    Reference {
        component: Some(component.to_string()),
        path: "actors".into(),
        id: Some(id.to_string()),
    }
}

const OLD: &str = "0ld0ld00";

#[test]
fn a_change_set_pins_the_links_it_adds_to_what_the_activity_says_once_it_is_written() {
    let files = Files::of(&[
        (
            "my-site",
            "story/Fulfil.xml",
            &story(&activity("a1aaa", "Packer", "packs it")),
        ),
        (
            "my-site",
            "outline/Pack.xml",
            &outline(&designs("story/Fulfil#a1aaa", "")),
        ),
    ]);
    // the outline gets a link to an activity the same change set adds, beside one that never had a pin
    let two = format!(
        "{}{}",
        activity("a1aaa", "Packer", "packs it"),
        activity("a2aaa", "Packer", "weighs it")
    );
    let links = format!(
        "{}{}",
        designs("story/Fulfil#a1aaa", ""),
        designs("story/Fulfil#a2aaa", "")
    );
    let changes = vec![
        files.change("my-site", "outline/Pack.xml", &outline(&links)),
        files.change("my-site", "story/Fulfil.xml", &story(&two)),
        files.change(
            "my-site",
            "process/Pack.xml",
            "<process-outline title=\"Pack\"><link type=\"designs\" ref=\"story/Fulfil#a1aaa\"/></process-outline>",
        ),
    ];
    let after = files.after(changes, &Remap::default());
    let weighs = says("Packer", "weighs it");
    assert_eq!(
        after.at("my-site", "outline/Pack.xml"),
        outline(&format!(
            "{}{}",
            designs("story/Fulfil#a1aaa", ""),
            designs("story/Fulfil#a2aaa", &weighs)
        ))
    );
    assert!(after
        .at("my-site", "process/Pack.xml")
        .contains(&designs("story/Fulfil#a1aaa", &says("Packer", "packs it"))));
    // an activity said anew leaves the pins of its links: they are changed since
    let anew = story(&activity("a2aaa", "Packer", "weighs the box"));
    let later = after.after(
        vec![after.change("my-site", "story/Fulfil.xml", &anew)],
        &Remap::default(),
    );
    assert!(later.at("my-site", "outline/Pack.xml").contains(&weighs));
}

/// Renaming an actor changes what each of its activities says: a pin that matched is renewed, in a file the rename
/// writes for another reason or not, and in another component; one that did not match stays, and a link with none gets
/// none.
#[test]
fn renaming_an_actor_renews_the_pins_that_matched_and_leaves_the_others() {
    let packs = says("Packer", "packs it");
    let files = Files::of(&[
        (
            "my-site",
            "story/Fulfil.xml",
            &story(&format!(
                "{}{}",
                activity("a1aaa", "Packer", "packs it"),
                activity("a2aaa", "Shipper", "ships it")
            )),
        ),
        (
            "my-site",
            "outline/Pack.xml",
            &outline(&format!(
                "{}{}",
                designs("story/Fulfil#a1aaa", &packs),
                designs("story/Fulfil#a2aaa", &says("Shipper", "ships it"))
            )),
        ),
        (
            "my-site",
            "outline/Old.xml",
            &outline(&designs("story/Fulfil#a1aaa", OLD)),
        ),
        (
            "my-site",
            "outline/None.xml",
            &outline(&designs("story/Fulfil#a1aaa", "")),
        ),
        (
            "other",
            "outline/Pack.xml",
            &outline(&designs("my-site:story/Fulfil#a1aaa", &packs)),
        ),
    ]);
    let mut remap = Remap::default();
    remap.add(actor("my-site", "Packer"), actor("my-site", "PackingClerk"));
    let renamed = rewrite_xml(files.at("my-site", "story/Fulfil.xml"), "my-site", &remap)
        .unwrap()
        .unwrap();
    let after = files.after(vec![files.change("my-site", "story/Fulfil.xml", &renamed)], &remap);
    let now = says("PackingClerk", "packs it");
    assert!(after
        .at("my-site", "story/Fulfil.xml")
        .contains("actors=\"PackingClerk\""));
    assert_eq!(
        after.at("my-site", "outline/Pack.xml"),
        files.at("my-site", "outline/Pack.xml").replace(&packs, &now)
    );
    assert_eq!(
        after.at("other", "outline/Pack.xml"),
        files.at("other", "outline/Pack.xml").replace(&packs, &now)
    );
    for same in ["outline/Old.xml", "outline/None.xml"] {
        assert_eq!(after.at("my-site", same), files.at("my-site", same));
    }
}

/// A story moved to another component is the same activities: the links to them follow with the pins they had, and so do
/// the pins of the files that move with it.
#[test]
fn moving_a_story_keeps_every_pin_as_it_was() {
    let packs = says("Packer", "packs it");
    let links = |story: &str| {
        format!(
            "<analysis story=\"{story}\"><gap id=\"g1aaa\"><link type=\"analysed\" ref=\"{story}#a1aaa\" pin=\"{packs}\"/>\
             <link type=\"analysed\" ref=\"{story}#a2aaa\" pin=\"{OLD}\"/></gap></analysis>"
        )
    };
    let files = Files::of(&[
        (
            "my-site",
            "story/Fulfil.xml",
            &story(&format!(
                "{}{}",
                activity("a1aaa", "Packer", "packs it"),
                activity("a2aaa", "Packer", "weighs it")
            )),
        ),
        ("my-site", "analysis/Fulfil.xml", &links("story/Fulfil")),
        (
            "my-site",
            "outline/Pack.xml",
            &outline(&format!(
                "{}{}",
                designs("story/Fulfil#a1aaa", &packs),
                designs("story/Fulfil#a2aaa", "")
            )),
        ),
    ]);
    let file = |component: &str, path: &str| Reference {
        component: Some(component.to_string()),
        path: path.to_string(),
        id: None,
    };
    let mut remap = Remap::default();
    let mut changes = Vec::new();
    for path in ["story/Fulfil", "analysis/Fulfil"] {
        remap.add(file("my-site", path), file("other", path));
    }
    for path in ["story/Fulfil", "analysis/Fulfil"] {
        let xml = format!("{path}.xml");
        let (text, _) = moved_text(files.at("my-site", &xml), &file("my-site", path), &file("other", path)).unwrap();
        let text = rewrite_xml(&text, "other", &remap).unwrap().unwrap_or(text);
        changes.push(files.change("other", &xml, &text));
        changes.push(FileChange::remove(
            "my-site",
            &format!("hemp/{xml}"),
            "read",
            Some(format!("hemp/{xml}")),
        ));
    }
    let pack = rewrite_xml(files.at("my-site", "outline/Pack.xml"), "my-site", &remap)
        .unwrap()
        .unwrap();
    changes.push(files.change("my-site", "outline/Pack.xml", &pack));
    let after = files.after(changes, &remap);
    assert_eq!(
        after.at("my-site", "outline/Pack.xml"),
        outline(&format!(
            "{}{}",
            designs("other:story/Fulfil#a1aaa", &packs),
            designs("other:story/Fulfil#a2aaa", "")
        ))
    );
    let moved = after.at("other", "analysis/Fulfil.xml");
    assert!(
        moved.contains(&format!("ref=\"story/Fulfil#a1aaa\" pin=\"{packs}\"")),
        "{moved}"
    );
    assert!(
        moved.contains(&format!("ref=\"story/Fulfil#a2aaa\" pin=\"{OLD}\"")),
        "{moved}"
    );
}

#[test]
fn a_proposed_change_sets_pins_are_kept_with_it_and_written_on_the_links_it_names() {
    let files = Files::of(&[(
        "my-site",
        "story/Fulfil.xml",
        &story(&activity("a1aaa", "Packer", "packs it")),
    )]);
    let proposed = outline(&designs("story/Fulfil#a1aaa", ""));
    let found = added(&files, &[files.change("my-site", "outline/Pack.xml", &proposed)]);
    let packs = says("Packer", "packs it");
    let pin = LinkPin {
        from: "my-site:outline/Pack#e1aaa".into(),
        kind: "designs".into(),
        to: "my-site:story/Fulfil#a1aaa".into(),
        was: String::new(),
        pin: packs.clone(),
    };
    assert_eq!(found, [(0, vec![pin.clone()])]);
    assert_eq!(
        with_pins(&proposed, std::slice::from_ref(&pin)).unwrap(),
        outline(&designs("story/Fulfil#a1aaa", &packs))
    );
    // a link confirmed since, or gone, is left
    for text in [outline(&designs("story/Fulfil#a1aaa", OLD)), outline("")] {
        assert_eq!(with_pins(&text, std::slice::from_ref(&pin)).unwrap(), text);
    }
    // a line proposed with the pin of the link it was copied from gets its own
    let copied = outline(&designs("story/Fulfil#a1aaa", OLD));
    let found = added(&files, &[files.change("my-site", "outline/Pack.xml", &copied)]);
    let own = LinkPin { was: OLD.into(), ..pin };
    assert_eq!(found, [(0, vec![own.clone()])]);
    assert_eq!(
        with_pins(&copied, std::slice::from_ref(&own)).unwrap(),
        outline(&designs("story/Fulfil#a1aaa", &packs))
    );
}

/// A link that names its activity by an earlier reference is a link to it: a new one gets its pin, a rename renews the
/// pin that matched, and the present reference in its place keeps what it had. So does a file written anew.
#[test]
fn a_link_by_an_earlier_reference_is_one_to_the_activity_there_now() {
    let packs = says("Packer", "packs it");
    let new =
        story(&activity("a1aaa", "Packer", "packs it")).replace("<process-story", "<process-story was=\"story/Old\"");
    let files = Files::of(&[
        ("my-site", "story/Fulfil.xml", &new),
        (
            "my-site",
            "outline/Pack.xml",
            &outline(&designs("story/Old#a1aaa", &packs)),
        ),
        ("my-site", "outline/Odd.xml", &outline(&designs("story/Old#a1aaa", OLD))),
    ]);
    let present = outline(&designs("story/Fulfil#a1aaa", OLD));
    let after = files.after(
        vec![
            files.change("my-site", "outline/New.xml", &outline(&designs("story/Old#a1aaa", ""))),
            files.change("my-site", "outline/Anew.xml", &present),
            FileChange::remove("my-site", "hemp/outline/Odd.xml", "read", None),
        ],
        &Remap::default(),
    );
    assert!(after.at("my-site", "outline/New.xml").contains(&packs));
    assert_eq!(after.at("my-site", "outline/Anew.xml"), present);
    let same = files.after(
        vec![files.change("my-site", "outline/Odd.xml", &present)],
        &Remap::default(),
    );
    assert_eq!(same.at("my-site", "outline/Odd.xml"), present);

    let mut remap = Remap::default();
    remap.add(actor("my-site", "Packer"), actor("my-site", "PackingClerk"));
    let renamed = rewrite_xml(&new, "my-site", &remap).unwrap().unwrap();
    let after = files.after(vec![files.change("my-site", "story/Fulfil.xml", &renamed)], &remap);
    assert!(after
        .at("my-site", "outline/Pack.xml")
        .contains(&says("PackingClerk", "packs it")));
}

/// A link that is changed since and goes to another file, or to another item of its file, stays so; one that is copied
/// while the first stays gets its own pin.
#[test]
fn a_changed_link_that_is_moved_stays_changed_and_a_copied_one_gets_its_own_pin() {
    let packs = says("Packer", "packs it");
    let link = designs("story/Fulfil#a1aaa", OLD);
    let own = designs("story/Fulfil#a1aaa", &packs);
    let files = Files::of(&[
        (
            "my-site",
            "story/Fulfil.xml",
            &story(&activity("a1aaa", "Packer", "packs it")),
        ),
        ("my-site", "outline/Pack.xml", &outline(&link)),
        ("my-site", "outline/Ship.xml", &outline("")),
    ]);
    let change = |pack: &str, ship: &str| {
        let changes = vec![
            files.change("my-site", "outline/Ship.xml", ship),
            files.change("my-site", "outline/Pack.xml", pack),
        ];
        files.after(changes, &Remap::default())
    };
    let moved = change(&outline(""), &outline(&link));
    assert_eq!(moved.at("my-site", "outline/Ship.xml"), outline(&link));
    let titled = outline(&link).replace("\"Pack\"", "\"Packing\"");
    let copied = change(&titled, &outline(&link));
    assert_eq!(copied.at("my-site", "outline/Pack.xml"), titled);
    assert_eq!(copied.at("my-site", "outline/Ship.xml"), outline(&own));
    // in one file: the element given a new id, and copied
    let new_id = outline(&link).replace("e1aaa", "e2aaa");
    assert_eq!(change(&new_id, &outline("")).at("my-site", "outline/Pack.xml"), new_id);
    let copy = |link: &str| {
        outline(&designs("story/Fulfil#a1aaa", OLD)).replace(
            "</section>",
            &format!("<element id=\"e2aaa\">{link}</element></section>"),
        )
    };
    assert_eq!(
        change(&copy(&link), &outline("")).at("my-site", "outline/Pack.xml"),
        copy(&own)
    );
}
