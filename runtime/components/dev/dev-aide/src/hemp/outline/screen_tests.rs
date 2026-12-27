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

//! Create screen's text and change set, Finish and Link element (plans/archive/Dev-HEMP.md §7.2, §3.3, §3.4).

use std::collections::HashMap;

use moqui_devkit::hemp::Reference;

use super::super::outline_path;
use super::super::test_support::pack;
use super::*;
use crate::hemp::changes::{run, Disk, Written};
use crate::workspace::sha256;

const SCREEN: &str = "screen:component://site/screen/Site/Pack.xml";
const LOCATION: &str = "component://site/screen/Site/Pack.xml";
const TAG: &str = "hemp:";

/// The outline's file and the new screen's, as Create screen holds them.
fn texts(outline: &str, screen: &str) -> (Text, Text) {
    (
        Text {
            root_id: "r".into(),
            relative: "site/hemp/outline/Pack.xml".into(),
            base: Some(sha256(outline.as_bytes())),
            text: outline.to_string(),
        },
        Text {
            root_id: "r".into(),
            relative: "site/screen/Site/Pack.xml".into(),
            base: None,
            text: screen.to_string(),
        },
    )
}

fn outline_reference() -> Reference {
    Reference::parse("site:outline/Pack").unwrap()
}

/// Create screen's two texts: the screen's and the outline's, from [`with_prototype_text`]'s changes.
fn prototype(
    outline: &str,
    screen: &str,
    artifact: &str,
    old: Option<&ScreenLink>,
    forms: &[(String, String)],
) -> Result<(String, String), LibError> {
    let (outline_file, screen_file) = texts(outline, screen);
    let changes = with_prototype_text(
        &outline_file,
        &screen_file,
        "site",
        &outline_reference(),
        artifact,
        old,
        forms,
    )?;
    let text_of = |relative: &str, otherwise: &str| {
        changes
            .iter()
            .find(|change| change.relative == relative)
            .and_then(|change| change.text.clone())
            .unwrap_or_else(|| otherwise.to_string())
    };
    // the screen is written first
    assert_eq!(changes[0].relative, "site/screen/Site/Pack.xml");
    Ok((
        text_of("site/screen/Site/Pack.xml", screen),
        text_of("site/hemp/outline/Pack.xml", outline),
    ))
}

/// An empty screen as the archetype's text.
const BASE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<screen default-menu-title="Pack">
    <widgets>
        <form-list name="PackedQuantitiesForm" list="[]"/>
    </widgets>
</screen>
"#;

#[test]
fn create_screen_makes_the_screen_with_its_tag_and_the_outline_its_prototype_link() {
    let outline_text = pack();
    let outline = outline_of(&outline_text).unwrap();
    let (placeheld, forms) = prototype_screen_text(BASE, &outline, LOCATION).unwrap();
    assert!(!placeheld.contains(TAG), "{placeheld}");
    let (screen, new_outline) = prototype(&outline_text, &placeheld, SCREEN, None, &forms).unwrap();
    assert!(
        screen.contains(&format!("<!-- {TAG} site:outline/Pack -->\n<screen")),
        "{screen}"
    );
    // a box for the section, the form element a form (its name not the archetype's), the button a link
    assert!(screen.contains(r#"<box-header title="Shipment"/>"#), "{screen}");
    assert!(
        screen.contains(&format!(
            "<!-- {TAG} site:outline/Pack#e1aaa -->\n                <form-single name=\"PackedQuantitiesForm2\">"
        )),
        "{screen}"
    );
    assert!(
        screen.contains(r#"<default-field title="Quantity"><text-line/></default-field>"#),
        "{screen}"
    );
    assert!(screen.contains(r#"<link url="." text="Pack"/>"#), "{screen}");
    assert_eq!(
        forms,
        vec![("e1aaa".to_string(), format!("form:{LOCATION}#PackedQuantitiesForm2"))]
    );
    assert!(
        new_outline.contains(&format!(
            "<link type=\"prototype\" artifact=\"{SCREEN}\"/>\n    <section"
        )),
        "{new_outline}"
    );
    assert!(
        new_outline.contains(&format!(
            "<link type=\"implements\" artifact=\"form:{LOCATION}#PackedQuantitiesForm2\"/>"
        )),
        "{new_outline}"
    );
    let parsed = outline_of(&new_outline).unwrap();
    let link = screen_link(&parsed).unwrap();
    assert_eq!((link.kind, link.artifact.as_str()), ("prototype", SCREEN));
    assert_eq!(ScreenState::of(Some(&link), true), ScreenState::Prototype);
    assert_eq!(ScreenState::of(Some(&link), false), ScreenState::Missing);
    // a second prototype is refused by the text; one to a screen that is gone is replaced
    assert!(prototype(&new_outline, &placeheld, SCREEN, None, &[]).is_err());
    let other = "screen:component://site/screen/Site/Pack2.xml";
    let (_, replaced) = prototype(&new_outline, &placeheld, other, Some(&link), &[]).unwrap();
    assert!(
        replaced.contains(other) && !replaced.contains(&format!("artifact=\"{SCREEN}\"")),
        "{replaced}"
    );
    // the forms of the screen that is gone go with it
    assert!(!replaced.contains(&format!("form:{LOCATION}#")), "{replaced}");
    // made again at the same path: the prototype and the form's link once each, the form's tag once
    let (screen, remade) = prototype(&new_outline, &placeheld, SCREEN, Some(&link), &forms).unwrap();
    assert_eq!(remade.matches(&format!("artifact=\"{SCREEN}\"")).count(), 1, "{remade}");
    assert_eq!(
        remade
            .matches(&format!("artifact=\"form:{LOCATION}#PackedQuantitiesForm2\""))
            .count(),
        1,
        "{remade}"
    );
    assert_eq!(screen.matches("site:outline/Pack#e1aaa").count(), 1, "{screen}");
    // a link that is there already is kept, not added twice
    let (_, twice) = prototype(
        &outline_text,
        &placeheld,
        SCREEN,
        None,
        &[forms[0].clone(), forms[0].clone()],
    )
    .unwrap();
    assert_eq!(twice.matches("PackedQuantitiesForm2").count(), 1);
}

#[test]
fn an_archetypes_own_tags_are_not_copied_into_the_new_screen() {
    // the tags made from TAG, so that the index's scan of this file does not read them as this file's own
    let base = format!(
        "<!-- {TAG} example:outline/Gallery -->\n<screen>\n    <widgets>\n        <!-- {TAG} example:outline/Gallery#e1zzz -->\n        <form-list name=\"Rows\" list=\"[]\"/>\n    </widgets>\n</screen>\n"
    );
    assert_eq!(
        without_tags(&base).unwrap(),
        "<screen>\n    <widgets>\n        <form-list name=\"Rows\" list=\"[]\"/>\n    </widgets>\n</screen>\n"
    );
    let (placeheld, _) = prototype_screen_text(&base, &outline_of(&pack()).unwrap(), LOCATION).unwrap();
    assert!(!placeheld.contains("example:outline/Gallery"), "{placeheld}");
    let (screen, _) = prototype(&pack(), &placeheld, SCREEN, None, &[]).unwrap();
    assert!(
        screen.starts_with(&format!("<!-- {TAG} site:outline/Pack -->\n<screen>")),
        "{screen}"
    );
}

#[test]
fn finish_makes_the_prototype_the_implementation() {
    let (_, outline_text) = prototype(&pack(), BASE, SCREEN, None, &[]).unwrap();
    let finished = finish_text(&outline_text).unwrap();
    assert!(
        finished.contains(&format!("<link type=\"implements\" artifact=\"{SCREEN}\"/>")),
        "{finished}"
    );
    let link = screen_link(&outline_of(&finished).unwrap()).unwrap();
    assert_eq!(ScreenState::of(Some(&link), true), ScreenState::Finished);
    assert!(finish_text(&finished)
        .unwrap_err()
        .to_string()
        .contains("Create screen first"));
    assert!(finish_text(&pack()).is_err());
    assert_eq!(ScreenState::of(None, false), ScreenState::None);
}

/// A screen with a transition and two forms, the first tagged for another outline's element (the tag made from
/// [`TAG`], so that the index's scan of this file does not read it as this file's own).
fn pack_screen() -> String {
    format!(
        r#"<screen>
    <transition name="pack" method="post"><default-response url="."/></transition>
    <widgets>
        <!-- {TAG} site:outline/Other#e9zzz -->
        <form-single name="PackForm" transition="pack"/>
        <container><form-list name="Lines" list="[]"/></container>
    </widgets>
</screen>
"#
    )
}

#[test]
fn an_element_is_linked_to_a_form_or_transition_with_its_tag_and_unlinked() {
    let screen = pack_screen();
    let base = screen.as_str();
    let parts = screen_parts(base, LOCATION).unwrap();
    assert_eq!(
        parts.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        vec![
            format!("transition:{LOCATION}#pack:post").as_str(),
            format!("form:{LOCATION}#PackForm").as_str(),
            format!("form:{LOCATION}#Lines").as_str()
        ]
    );
    let form = format!("form:{LOCATION}#PackForm");
    let outline = pack();
    let link = |text: &str, element: &str, part: &str| -> Result<(String, String), LibError> {
        let (hemp, target) = texts(&outline, text);
        let reference = Reference {
            id: Some(element.to_string()),
            ..outline_reference()
        };
        let mut new_screen = text.to_string();
        let mut new_outline = outline.clone();
        let built = Built::Artifact(part.to_string());
        for change in built::plan(
            &hemp,
            "site",
            Some(element),
            "implements",
            &built,
            &target,
            None,
            &reference,
        )? {
            if change.relative == hemp.relative {
                new_outline = change.text.unwrap_or_default();
            } else {
                new_screen = change.text.unwrap_or_default();
            }
        }
        Ok((new_screen, new_outline))
    };
    // a tag naming another item keeps it; the element's implements link is written with it
    let (tagged, linked) = link(base, "e1aaa", &form).unwrap();
    assert!(
        tagged.contains(&format!(
            "<!-- {TAG} site:outline/Other#e9zzz site:outline/Pack#e1aaa -->"
        )),
        "{tagged}"
    );
    assert!(
        linked.contains(&format!("<link type=\"implements\" artifact=\"{form}\"/>")),
        "{linked}"
    );
    // unlinked: the link out, and the tag back to what it named
    let (hemp, target) = texts(&linked, &tagged);
    let reference = Reference {
        id: Some("e1aaa".into()),
        ..outline_reference()
    };
    let removal = built::plan_removal(
        Some(&hemp),
        "site",
        Some("e1aaa"),
        "implements",
        &Built::Artifact(form.clone()),
        Some(&target),
        None,
        &reference,
    )
    .unwrap();
    assert_eq!(removal.len(), 2);
    assert_eq!(removal[0].text.as_deref(), Some(outline.as_str()));
    assert_eq!(removal[1].text.as_deref(), Some(base));
    // a transition is its name and method: pack is a post
    let transition = format!("transition:{LOCATION}#pack:post");
    let (tagged, _) = link(base, "e2aaa", &transition).unwrap();
    assert!(
        tagged.contains(&format!(
            "    <!-- {TAG} site:outline/Pack#e2aaa -->\n    <transition name=\"pack\""
        )),
        "{tagged}"
    );
    assert!(link(base, "e2aaa", &format!("transition:{LOCATION}#pack:get")).is_err());
    assert!(link(base, "e1aaa", &format!("form:{LOCATION}#Gone")).is_err());
    // a nested form
    let (nested, _) = link(base, "e1aaa", &format!("form:{LOCATION}#Lines")).unwrap();
    assert!(
        nested.contains(&format!("<!-- {TAG} site:outline/Pack#e1aaa -->")),
        "{nested}"
    );
    // the registry allows an element's implements link only to a form or transition
    assert!(link(base, "e1aaa", SCREEN).is_err());
}

/// A disk in memory that fails the write of `fail`.
#[derive(Default)]
struct Memory {
    files: HashMap<String, Vec<u8>>,
    fail: Option<String>,
}

impl Disk for Memory {
    fn current(&self, _root_id: &str, relative: &str) -> Result<Option<Vec<u8>>, LibError> {
        Ok(self.files.get(relative).cloned())
    }

    fn write(&mut self, change: &FileChange, _problems: &mut Vec<Json>) -> Result<(Option<String>, bool), LibError> {
        if self.fail.as_deref() == Some(change.relative.as_str()) {
            return Err(LibError::new("the save was refused"));
        }
        let text = change.text.clone().unwrap_or_default();
        self.files.insert(change.relative.clone(), text.as_bytes().to_vec());
        Ok((Some(sha256(text.as_bytes())), false))
    }

    fn put_back(&mut self, file: &Written, _removal: bool) -> Result<(), LibError> {
        match &file.before {
            Some(bytes) => self.files.insert(file.relative.clone(), bytes.clone()),
            None => self.files.remove(&file.relative),
        };
        Ok(())
    }
}

#[test]
fn create_screen_is_one_change_set_rolled_back_when_a_write_fails() {
    let outline_text = pack();
    let outline = outline_of(&outline_text).unwrap();
    let (placeheld, forms) = prototype_screen_text(BASE, &outline, LOCATION).unwrap();
    let (screen, new_outline) = prototype(&outline_text, &placeheld, SCREEN, None, &forms).unwrap();
    let (outline_file, screen_file) = texts(&outline_text, &placeheld);
    let changes = || {
        with_prototype_text(
            &outline_file,
            &screen_file,
            "site",
            &outline_reference(),
            SCREEN,
            None,
            &forms,
        )
        .unwrap()
    };
    let disk_with = |fail: Option<&str>| Memory {
        files: HashMap::from([(
            "site/hemp/outline/Pack.xml".to_string(),
            outline_text.as_bytes().to_vec(),
        )]),
        fail: fail.map(str::to_string),
    };
    // the outline's save refused: the screen written before it is taken away again
    let mut disk = disk_with(Some("site/hemp/outline/Pack.xml"));
    let err = run(&mut disk, &changes()).unwrap_err().to_string();
    assert!(err.contains("nothing was written"), "{err}");
    assert!(!disk.files.contains_key("site/screen/Site/Pack.xml"));
    assert_eq!(disk.files["site/hemp/outline/Pack.xml"], outline_text.as_bytes());
    // the screen's write refused: the outline is never written
    let mut disk = disk_with(Some("site/screen/Site/Pack.xml"));
    assert!(run(&mut disk, &changes()).is_err());
    assert_eq!(disk.files["site/hemp/outline/Pack.xml"], outline_text.as_bytes());
    // a screen of that name there already: nothing is written
    let mut disk = disk_with(None);
    disk.files
        .insert("site/screen/Site/Pack.xml".into(), b"<screen/>".to_vec());
    assert!(run(&mut disk, &changes())
        .unwrap_err()
        .to_string()
        .contains("is there already"));
    assert_eq!(disk.files["site/hemp/outline/Pack.xml"], outline_text.as_bytes());
    // both written
    let mut disk = disk_with(None);
    assert_eq!(run(&mut disk, &changes()).unwrap().saved.len(), 2);
    assert_eq!(disk.files["site/screen/Site/Pack.xml"], screen.as_bytes());
    assert_eq!(disk.files["site/hemp/outline/Pack.xml"], new_outline.as_bytes());
}

#[test]
fn an_outline_name_and_a_screen_place_are_checked() {
    assert_eq!(outline_path("outline/Pack.xml").unwrap(), "outline/Pack.xml");
    assert_eq!(outline_path("Pack").unwrap(), "outline/Pack.xml");
    assert!(outline_path("../Pack").is_err());
    // a name that reads as a numbered state of another outline, as its images are named
    let refused = crate::hemp::outline_name_refusal("Pack-2").unwrap();
    assert!(refused.contains("another state of Pack"), "{refused}");
    assert_eq!(crate::hemp::outline_name_refusal("Pack-List"), None);
    assert_eq!(crate::hemp::outline_name_refusal("Pack2"), None);
    assert_eq!(crate::hemp::outline_name_refusal("2024"), None);
    assert_eq!(screen_place(SCREEN), Some(("site", "screen/Site/Pack.xml")));
    assert_eq!(screen_place("screen:component://site/../x.xml"), None);
    assert_eq!(screen_place("form:component://site/screen/x.xml#F"), None);
    assert_eq!(identifier("Packed quantities", false, "X"), "PackedQuantities");
    assert_eq!(identifier("2 dates", true, "field"), "field");
    assert_eq!(identifier("Due Date", true, "field"), "dueDate");
}

#[test]
fn the_parents_of_other_components_are_offered_after_the_component_s_own() {
    let own = || vec!["screen/Site.xml".to_string(), "screen/Site/Pack.xml".to_string()];
    let others = || {
        vec![
            (
                "mr-boss".to_string(),
                vec!["screen/Sales.xml".to_string(), "screen/People.xml".to_string()],
            ),
            ("tools".to_string(), vec!["screen/Tools.xml".to_string()]),
        ]
        .into_iter()
    };
    let pair = |value: &str, label: &str| (value.to_string(), label.to_string());
    assert_eq!(
        parent_options(own(), others(), "pack"),
        vec![pair("screen/Site/Pack.xml", "screen/Site/Pack.xml")]
    );
    assert_eq!(
        parent_options(own(), others(), " Sales "),
        vec![pair("component://mr-boss/screen/Sales.xml", "mr-boss/screen/Sales.xml")]
    );
    // a site's own screen that fits does not hide the one it extends
    let own_sales = vec!["screen/Sales/Pack.xml".to_string()];
    assert_eq!(
        parent_options(own_sales, others(), "sales"),
        vec![
            pair("screen/Sales/Pack.xml", "screen/Sales/Pack.xml"),
            pair("component://mr-boss/screen/Sales.xml", "mr-boss/screen/Sales.xml")
        ]
    );
    // a new site component: every other one's
    assert_eq!(parent_options(Vec::new(), others(), "").len(), 3);
    // no more in all than the list takes
    let many = (0..PARENTS_LIMIT - 1).map(|at| format!("screen/S{at}.xml")).collect();
    assert_eq!(parent_options(many, others(), "").len(), PARENTS_LIMIT);
}

#[test]
fn a_parent_is_a_screen_file_of_the_component_or_the_location_of_another_ones() {
    let own = Parent {
        other: None,
        path: "screen/Site.xml".to_string(),
        directory: "screen/Site".to_string(),
    };
    assert_eq!(parent_of("/screen/Site.xml", "site").unwrap(), own);
    assert_eq!(parent_of("component://site/screen/Site.xml", "site").unwrap(), own);
    assert_eq!(
        parent_of("component://mr-boss/screen/Sales/Order.xml", "site").unwrap(),
        Parent {
            other: Some("mr-boss".to_string()),
            path: "screen/Sales/Order.xml".to_string(),
            directory: "screen/Sales/Order".to_string(),
        }
    );
    for wrong in [
        "",
        "component://mr-boss",
        "entity/Site.xml",
        "screen/Site",
        "screen/../Site.xml",
    ] {
        assert!(parent_of(wrong, "site").is_err(), "{wrong}");
    }
}
