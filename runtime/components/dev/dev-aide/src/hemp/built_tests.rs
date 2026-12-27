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

//! A built-for link and its tag in one change set (plans/archive/Dev-HEMP.md §3.4). The tags of these fixtures are
//! built from
//! `TAG`, so that the index's line scan of this file does not read them as Dev AIDE's own.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde_json::Value as Json;

use super::*;
use crate::hemp::changes::{run, Disk, Written};
use crate::workspace::sha256;

const TAG: &str = concat!("hemp", ":");

/// Files in memory: read, written (a write of `fail` refused, as a save the pipeline refuses), put back, and some
/// locked (an upstream file).
#[derive(Default)]
struct Memory {
    files: HashMap<String, String>,
    locked: HashSet<String>,
    fail: Option<String>,
}

impl Memory {
    fn with(files: &[(&str, &str)]) -> Self {
        Self {
            files: files
                .iter()
                .map(|(path, text)| (path.to_string(), text.to_string()))
                .collect(),
            ..Self::default()
        }
    }
}

impl Files for Memory {
    fn read(&self, _root_id: &str, relative: &str) -> Result<Option<Loaded>, LibError> {
        Ok(self.files.get(relative).map(|text| Loaded {
            text: text.clone(),
            hash: sha256(text.as_bytes()),
        }))
    }

    fn writable(&self, _root_id: &str, relative: &str) -> Result<(), LibError> {
        if self.locked.contains(relative) {
            Err(LibError::new("upstream is upstream: extend it in site"))
        } else {
            Ok(())
        }
    }
}

impl Disk for Memory {
    fn current(&self, _root_id: &str, relative: &str) -> Result<Option<Vec<u8>>, LibError> {
        Ok(self.files.get(relative).map(|text| text.as_bytes().to_vec()))
    }

    fn write(&mut self, change: &FileChange, _problems: &mut Vec<Json>) -> Result<(Option<String>, bool), LibError> {
        if self.fail.as_deref() == Some(change.relative.as_str()) {
            return Err(LibError::new("the save was refused"));
        }
        match &change.text {
            Some(text) => {
                self.files.insert(change.relative.clone(), text.clone());
                Ok((Some(sha256(text.as_bytes())), false))
            }
            None => {
                self.files.remove(&change.relative);
                Ok((None, false))
            }
        }
    }

    fn put_back(&mut self, file: &Written, _removal: bool) -> Result<(), LibError> {
        match &file.before {
            Some(bytes) => self
                .files
                .insert(file.relative.clone(), String::from_utf8_lossy(bytes).into_owned()),
            None => self.files.remove(&file.relative),
        };
        Ok(())
    }
}

fn set() -> Set {
    Set {
        component: "site".into(),
        root_id: "r".into(),
        root_path: PathBuf::from("/nowhere"),
        dir: "site".into(),
        site: true,
        own: true,
        indexed: false,
        has_hemp: true,
    }
}

const PROCESS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<process-outline title="Reserve">
    <trigger>An order is placed</trigger>
    <step id="t1aaa"><text>for each item, reserve it</text></step>
</process-outline>
"#;

const SERVICES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<services>
    <service verb="reserve" noun="Order">
        <actions/>
    </service>
</services>
"#;

const SERVICE: &str = "service:site.OrderServices.reserve#Order";

fn at(relative: &str) -> Located {
    Located {
        root_id: "r".into(),
        relative: relative.into(),
        line: None,
    }
}

fn design() -> (Set, String) {
    (set(), "process/Reserve.xml".to_string())
}

#[test]
fn a_link_and_its_tag_are_one_change_set() {
    let mut disk = Memory::with(&[
        ("site/hemp/process/Reserve.xml", PROCESS),
        ("site/service/site/OrderServices.xml", SERVICES),
    ]);
    let (set, path) = design();
    let design = Design {
        set: &set,
        path,
        id: None,
    };
    let built = Built::Artifact(SERVICE.into());
    let changes = prepare(
        &disk,
        &design,
        "implements",
        &built,
        &at("site/service/site/OrderServices.xml"),
        "",
    )
    .unwrap();
    assert_eq!(changes.len(), 2, "{changes:?}");
    run(&mut disk, &changes).unwrap();
    let process = &disk.files["site/hemp/process/Reserve.xml"];
    assert!(
        process.contains(&format!(
            "<process-outline title=\"Reserve\">\n    <link type=\"implements\" artifact=\"{SERVICE}\"/>\n    <trigger>"
        )),
        "{process}"
    );
    let services = &disk.files["site/service/site/OrderServices.xml"];
    assert!(
        services.contains(&format!(
            "<services>\n    <!-- {TAG} site:process/Reserve -->\n    <service verb=\"reserve\" noun=\"Order\">"
        )),
        "{services}"
    );
    // twice is once: the link kept and the tag only ensured
    let again = prepare(
        &disk,
        &design,
        "implements",
        &built,
        &at("site/service/site/OrderServices.xml"),
        "",
    )
    .unwrap();
    assert!(again.is_empty(), "{again:?}");
}

#[test]
fn a_pages_tag_goes_below_its_title_and_a_style_sheets_in_its_own_comment() {
    let tag = |text: &str, name: &str| tag_code(text, name, "site:story/Pack", None);
    let page = tag("---\ntags: x\n---\n\n# Packing\n\nText.\n", "Packing.md");
    assert_eq!(
        page,
        format!("---\ntags: x\n---\n\n# Packing\n<!-- {TAG} site:story/Pack -->\n\nText.\n")
    );
    // a second design joins the tag that is there, and each goes by itself
    let both = tag_code(&page, "Packing.md", "site:outline/Pack", None);
    assert!(
        both.contains(&format!("<!-- {TAG} site:story/Pack site:outline/Pack -->")),
        "{both}"
    );
    assert_eq!(untag_code(&both, "Packing.md", "site:outline/Pack"), page);
    // a sample of a tag in the page's code is no tag
    let sample = format!("# Tags\n\n```\n<!-- {TAG} site:story/Pack -->\n```\n");
    let tagged = tag(&sample, "Tags.md");
    assert!(
        tagged.starts_with(&format!("# Tags\n<!-- {TAG} site:story/Pack -->\n\n```\n")),
        "{tagged}"
    );
    assert_eq!(untag_code(&tagged, "Tags.md", "site:story/Pack"), sample);
    // below the title a comment stands above, and at the top of a page with no title
    let tagged = tag("<!--\nA license.\n-->\n\n# Packing\n\nText.\n", "Packing.md");
    assert_eq!(
        tagged,
        format!("<!--\nA license.\n-->\n\n# Packing\n<!-- {TAG} site:story/Pack -->\n\nText.\n")
    );
    let untitled = "<!-- A license. -->\nText.\n";
    assert_eq!(
        tag(untitled, "Packing.md"),
        format!("<!-- {TAG} site:story/Pack -->\n{untitled}")
    );
    let sheet = "@charset \"utf-8\";\n/* License. */\n.late { color: red; }\n";
    let tagged = tag(sheet, "site.css");
    assert_eq!(
        tagged,
        format!("@charset \"utf-8\";\n/* License. */\n/* {TAG} site:story/Pack */\n.late {{ color: red; }}\n")
    );
    assert_eq!(untag_code(&tagged, "site.css", "site:story/Pack"), sheet);
}

/// Only the tag's line is written: every other line keeps its own end, and a last line with none stays without.
#[test]
fn a_tag_leaves_the_ends_of_the_other_lines() {
    for page in [
        "# Packing\r\n\nOne.\nTwo.\r\n",
        "# Packing\n\nOne.\r\nTwo.",
        "# Packing",
        "",
    ] {
        let tagged = tag_code(page, "Packing.md", "site:story/Pack", None);
        let both = tag_code(&tagged, "Packing.md", "site:outline/Pack", None);
        for line in page.split_inclusive('\n').skip(1) {
            assert!(both.contains(line), "{line:?} in {both:?}");
        }
        assert_eq!(untag_code(&both, "Packing.md", "site:outline/Pack"), tagged);
        assert_eq!(untag_code(&tagged, "Packing.md", "site:story/Pack"), page);
    }
}

#[test]
fn a_failed_tag_write_puts_the_link_back() {
    let mut disk = Memory::with(&[
        ("site/hemp/process/Reserve.xml", PROCESS),
        ("site/service/site/OrderServices.xml", SERVICES),
    ]);
    disk.fail = Some("site/service/site/OrderServices.xml".into());
    let (set, path) = design();
    let design = Design {
        set: &set,
        path,
        id: None,
    };
    let changes = prepare(
        &disk,
        &design,
        "implements",
        &Built::Artifact(SERVICE.into()),
        &at("site/service/site/OrderServices.xml"),
        "",
    )
    .unwrap();
    let err = run(&mut disk, &changes).unwrap_err().to_string();
    assert!(err.contains("nothing was written"), "{err}");
    assert_eq!(disk.files["site/hemp/process/Reserve.xml"], PROCESS);
    assert_eq!(disk.files["site/service/site/OrderServices.xml"], SERVICES);
}

#[test]
fn a_target_in_a_locked_upstream_file_is_refused() {
    let mut disk = Memory::with(&[
        ("site/hemp/process/Reserve.xml", PROCESS),
        ("upstream/service/up/OrderServices.xml", SERVICES),
    ]);
    disk.locked.insert("upstream/service/up/OrderServices.xml".into());
    let (set, path) = design();
    let design = Design {
        set: &set,
        path,
        id: None,
    };
    let err = prepare(
        &disk,
        &design,
        "implements",
        &Built::Artifact("service:up.OrderServices.reserve#Order".into()),
        &at("upstream/service/up/OrderServices.xml"),
        "",
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("may not write") && err.contains("upstream"), "{err}");
}

#[test]
fn a_stale_hemp_file_is_refused() {
    let disk = Memory::with(&[
        ("site/hemp/process/Reserve.xml", PROCESS),
        ("site/service/site/OrderServices.xml", SERVICES),
    ]);
    let (set, path) = design();
    let design = Design {
        set: &set,
        path,
        id: None,
    };
    let err = prepare(
        &disk,
        &design,
        "implements",
        &Built::Artifact(SERVICE.into()),
        &at("site/service/site/OrderServices.xml"),
        "not-the-hash",
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("changed since it was read"), "{err}");
}

#[test]
fn an_unnamed_eca_rule_a_usage_link_and_a_job_are_refused() {
    let unnamed = "seca:component://site/service/Site.secas.xml#site.OrderServices.place#Order:post-service";
    let err = check_built("implements", "process-outline", &Built::Artifact(unnamed.into()))
        .unwrap_err()
        .to_string();
    assert!(err.contains("no id"), "{err}");
    assert!(check_built(
        "implements",
        "process-outline",
        &Built::Artifact("seca:component://site/service/Site.secas.xml#ReserveOnPlace".into())
    )
    .is_ok());
    let err = check_built("maps", "interface-field", &Built::Artifact("field:a.B.c".into()))
        .unwrap_err()
        .to_string();
    assert!(err.contains("HEMP file only"), "{err}");
    let err = check_built(
        "implements",
        "process-outline",
        &Built::Artifact("job:reserve_all".into()),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("the service the job runs"), "{err}");
    // a rule found by its line that has no id is refused as well
    let secas = "<secas>\n    <seca service=\"a.B.run\" when=\"post-service\"/>\n</secas>\n";
    let err = tag_xml(secas, "seca:component://c/A.secas.xml#Named", "site:process/R", Some(2))
        .unwrap_err()
        .to_string();
    assert!(err.contains("no id"), "{err}");
}

const ENTITIES: &str = r#"<entities>
    <entity entity-name="Pack" package="site.pack">
        <field name="packId" type="id" is-pk="true"/>
        <relationship type="one" title="Carrier" related="mantle.party.Party"/>
    </entity>
    <extend-entity entity-name="Party" package="mantle.party">
        <field name="nickname" type="text-medium"/>
    </extend-entity>
</entities>
"#;

#[test]
fn the_element_of_an_index_id_is_found() {
    let outline = outline_of(ENTITIES).unwrap();
    let name = |id: &str| element_of(&outline, id, None).map(|node| (node.name.clone(), node.path.clone()));
    assert_eq!(name("entity:site.pack.Pack"), Some(("entity".into(), vec![0])));
    assert_eq!(name("field:site.pack.Pack.packId"), Some(("field".into(), vec![0, 0])));
    assert_eq!(
        name("field:mantle.party.Party.nickname"),
        Some(("field".into(), vec![1, 0]))
    );
    assert_eq!(
        name("relationship:site.pack.Pack@Carrier#mantle.party.Party"),
        Some(("relationship".into(), vec![0, 1]))
    );
    assert_eq!(
        name("extend-entity:component://site/entity/SiteEntities.xml#mantle.party.Party"),
        Some(("extend-entity".into(), vec![1]))
    );
    assert_eq!(name("entity:mantle.party.Party"), None);
    assert_eq!(
        name("data:component://site/data/A.xml"),
        Some(("entities".into(), vec![]))
    );

    let screen = "<screen>\n    <transition name=\"pack\"/>\n    <widgets><form-single name=\"PackForm\"/></widgets>\n</screen>\n";
    let outline = outline_of(screen).unwrap();
    assert_eq!(
        element_of(&outline, "form:component://site/screen/Pack.xml#PackForm", None).map(|node| node.path.clone()),
        Some(vec![1, 0])
    );
    assert_eq!(
        element_of(&outline, "transition:component://site/screen/Pack.xml#pack", None).map(|node| node.path.clone()),
        Some(vec![0])
    );

    let rest = "<resource name=\"site\">\n    <resource name=\"orders\">\n        <method type=\"post\"><service name=\"x\"/></method>\n        <id name=\"orderId\"><method type=\"get\"><service name=\"y\"/></method></id>\n    </resource>\n</resource>\n";
    let outline = outline_of(rest).unwrap();
    assert_eq!(
        element_of(&outline, "rest:/site/orders:post", None).map(|node| node.path.clone()),
        Some(vec![0, 0])
    );
    assert_eq!(
        element_of(&outline, "rest:/site/orders/{orderId}:get", None).map(|node| node.path.clone()),
        Some(vec![0, 1, 0])
    );
    assert_eq!(
        element_of(&outline, "rest:/site/orders", None).map(|node| node.path.clone()),
        Some(vec![0])
    );
}

#[test]
fn an_xml_tag_names_each_item_once_and_goes_with_its_last() {
    let one = tag_xml(
        ENTITIES,
        "field:mantle.party.Party.nickname",
        "site:data-statement/Party#d1aaa",
        None,
    )
    .unwrap();
    assert!(
        one.contains(&format!(
            "    <extend-entity entity-name=\"Party\" package=\"mantle.party\">\n        <!-- {TAG} site:data-statement/Party#d1aaa -->\n        <field name=\"nickname\""
        )),
        "{one}"
    );
    let two = tag_xml(
        &one,
        "field:mantle.party.Party.nickname",
        "site:data-statement/Party#d2bbb",
        None,
    )
    .unwrap();
    assert!(
        two.contains(&format!(
            "<!-- {TAG} site:data-statement/Party#d1aaa site:data-statement/Party#d2bbb -->"
        )),
        "{two}"
    );
    assert_eq!(
        tag_xml(
            &two,
            "field:mantle.party.Party.nickname",
            "site:data-statement/Party#d2bbb",
            None
        )
        .unwrap(),
        two
    );
    let back = untag_xml(
        &two,
        "field:mantle.party.Party.nickname",
        "site:data-statement/Party#d2bbb",
        None,
    )
    .unwrap();
    assert_eq!(back, one);
    assert_eq!(
        untag_xml(
            &back,
            "field:mantle.party.Party.nickname",
            "site:data-statement/Party#d1aaa",
            None
        )
        .unwrap(),
        ENTITIES
    );
    // a whole data file's tag goes before its root
    let data = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<entity-facade-xml type=\"seed\"/>\n";
    let tagged = tag_xml(
        data,
        "data:component://site/data/Seed.xml",
        "site:data-statement/Party#d1aaa",
        None,
    )
    .unwrap();
    assert!(
        tagged.contains(&format!(
            "?>\n<!-- {TAG} site:data-statement/Party#d1aaa -->\n<entity-facade-xml"
        )),
        "{tagged}"
    );
    let err = tag_xml(ENTITIES, "entity:mantle.party.Party", "site:x/Y", None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("not defined in its file"), "{err}");
}

#[test]
fn a_code_tag_is_a_line_of_its_own() {
    let rust = "/*\n * License.\n */\n\n//! The module.\n\nuse std::fmt;\n\nfn reserve() {\n    let x = 1;\n}\n";
    let tagged = tag_code(rust, "pack.rs", "site:process/Reserve", None);
    assert_eq!(
        tagged,
        format!(
            "/*\n * License.\n */\n\n//! The module.\n\n// {TAG} site:process/Reserve\nuse std::fmt;\n\nfn reserve() {{\n    let x = 1;\n}}\n"
        )
    );
    // above a function's line, at its indent, and added to the tag line already there
    let above = tag_code(rust, "pack.rs", "site:process/Reserve#t1aaa", Some(10));
    assert!(
        above.contains(&format!(
            "fn reserve() {{\n    // {TAG} site:process/Reserve#t1aaa\n    let x = 1;"
        )),
        "{above}"
    );
    let both = tag_code(&tagged, "pack.rs", "site:process/Pick", Some(8));
    assert!(
        both.contains(&format!("// {TAG} site:process/Reserve site:process/Pick\nuse")),
        "{both}"
    );
    assert_eq!(tag_code(&both, "pack.rs", "site:process/Pick", None), both);
    assert_eq!(untag_code(&both, "pack.rs", "site:process/Pick"), tagged);
    assert_eq!(untag_code(&tagged, "pack.rs", "site:process/Reserve"), rust);
    // a .qvue writes an HTML comment
    let qvue = tag_code(
        "<template>\n    <div/>\n</template>\n",
        "Pack.qvue",
        "site:outline/Pack",
        None,
    );
    assert_eq!(
        qvue,
        format!("<!-- {TAG} site:outline/Pack -->\n<template>\n    <div/>\n</template>\n")
    );
    // a printed template a template comment, and an XML include an XML one below its declaration
    let fancy = "<#assign a = 1>\n<p>${a}</p>\n";
    let tagged = tag_code(fancy, "Note.print.html.fancy", "site:outline/Papers", None);
    assert_eq!(tagged, format!("<#-- {TAG} site:outline/Papers -->\n{fancy}"));
    let both = tag_code(&tagged, "Note.print.html.fancy", "site:process/Send", None);
    assert_eq!(
        both,
        format!("<#-- {TAG} site:outline/Papers site:process/Send -->\n{fancy}")
    );
    assert_eq!(untag_code(&both, "Note.print.html.fancy", "site:process/Send"), tagged);
    assert_eq!(
        untag_code(&tagged, "Note.print.html.fancy", "site:outline/Papers"),
        fancy
    );
    let include = tag_code(
        "<?xml version=\"1.0\"?>\n<!--\nLicense.\n-->\n<widgets/>\n",
        "Lines.xml",
        "site:outline/Pack",
        None,
    );
    assert_eq!(
        include,
        format!("<?xml version=\"1.0\"?>\n<!--\nLicense.\n-->\n<!-- {TAG} site:outline/Pack -->\n<widgets/>\n")
    );
}

#[test]
fn a_link_taken_out_takes_its_tag() {
    let mut disk = Memory::with(&[
        ("site/hemp/process/Reserve.xml", PROCESS),
        ("site/service/site/OrderServices.xml", SERVICES),
    ]);
    let (set, path) = design();
    let design = Design {
        set: &set,
        path,
        id: None,
    };
    let built = Built::Artifact(SERVICE.into());
    let target = at("site/service/site/OrderServices.xml");
    let changes = prepare(&disk, &design, "implements", &built, &target, "").unwrap();
    run(&mut disk, &changes).unwrap();
    let removal = prepare_removal(&disk, &design, "implements", &built, Some(&target), "").unwrap();
    run(&mut disk, &removal).unwrap();
    assert_eq!(disk.files["site/hemp/process/Reserve.xml"], PROCESS);
    assert_eq!(disk.files["site/service/site/OrderServices.xml"], SERVICES);
}

/// A tag left behind is taken out alone: when nothing links to its page, and when its story, or its item there, is gone.
#[test]
fn a_tag_with_no_link_is_taken_out_alone() {
    let story = r#"<process-story title="Pack"><activity id="a1aaa"><action>packs</action></activity></process-story>"#;
    let built = Built::File("docs/Packing.md".into());
    let target = at("site/docs/Packing.md");
    let plain = "# Packing\n\nText.\n";
    for (path, id) in [
        ("story/Pack.xml", None),
        ("story/Pack.xml", Some("a9zzz")),
        ("story/Gone.xml", None),
        ("outline/Gone.xml", Some("e1aaa")),
    ] {
        let set = set();
        let design = Design {
            set: &set,
            path: path.into(),
            id: id.map(str::to_string),
        };
        let tagged = tag_code(plain, "Packing.md", &design.reference().to_string(), None);
        let mut disk = Memory::with(&[("site/hemp/story/Pack.xml", story), ("site/docs/Packing.md", &tagged)]);
        let removal = prepare_removal(&disk, &design, "documents", &built, Some(&target), "").unwrap();
        run(&mut disk, &removal).unwrap();
        assert_eq!(disk.files["site/docs/Packing.md"], plain, "{path}");
        assert_eq!(disk.files["site/hemp/story/Pack.xml"], story);
        // with no tag either there is nothing to take out
        assert!(prepare_removal(&disk, &design, "documents", &built, Some(&target), "").is_err());
    }
    // the HEMP file that is there is still to be the one that was read
    let disk = Memory::with(&[("site/hemp/story/Pack.xml", story), ("site/docs/Packing.md", plain)]);
    let set = set();
    let design = Design {
        set: &set,
        path: "story/Pack.xml".into(),
        id: None,
    };
    let err = prepare_removal(&disk, &design, "documents", &built, Some(&target), "0000").unwrap_err();
    assert!(err.to_string().contains("changed since it was read"), "{err}");
}

#[test]
fn a_code_link_goes_with_a_tag_line() {
    let mut disk = Memory::with(&[
        ("site/hemp/process/Reserve.xml", PROCESS),
        ("site/src/reserve.rs", "use std::fmt;\n\nfn reserve() {}\n"),
    ]);
    let (set, path) = design();
    let design = Design {
        set: &set,
        path,
        id: Some("t1aaa".into()),
    };
    let built = Built::File("src/reserve.rs".into());
    let mut target = at("site/src/reserve.rs");
    target.line = Some(3);
    let changes = prepare(&disk, &design, "code", &built, &target, "").unwrap();
    run(&mut disk, &changes).unwrap();
    assert!(
        disk.files["site/hemp/process/Reserve.xml"]
            .contains(r#"<step id="t1aaa"><text>for each item, reserve it</text> <link type="code" file="src/reserve.rs"/></step>"#),
        "{}",
        disk.files["site/hemp/process/Reserve.xml"]
    );
    assert_eq!(
        disk.files["site/src/reserve.rs"],
        format!("use std::fmt;\n\n// {TAG} site:process/Reserve#t1aaa\nfn reserve() {{}}\n")
    );
}
