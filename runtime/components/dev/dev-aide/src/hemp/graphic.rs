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

//! Graphic Design (plans/archive/Dev-HEMP.md H38): `graphic-design/<Name>.xml`, what a graphic design covers, its style
//! rules (what each is of, the rule and why; ids `g` and four characters), its mockups (images beside the file, kept as
//! an outline's attached wireframes are: [`images`]) and its links: the outlines it is for (`styles`), and with their
//! tags the data file of a theme made from it (`implements`) and the style sheets and code files that keep it (`code`,
//! of the file or of a rule).
//!
//! Its file is one of [`super::sections`]. A delete is `delete#HempItem`'s tombstone, a `styles` link `add#HempLink`, a
//! built-for link `link#HempBuilt`, and Rename `move#HempFile`, which takes the mockups with it.

use std::collections::BTreeSet;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::OutlineNode;
use serde_json::{json, Value as Json};

use super::outline::images::{self, images_in, GRAPHIC_DESIGN};
use super::process::{self, Kind};
use super::read::{header, link_rows, Catalog};
use super::sections::{self, asked, files, Section};
use super::{child_text, set_of, Set};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

// hemp: dev-aide:outline/GraphicDesign
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_graphic_designs), get_graphic_designs)?;
    registry.service_function(
        moqui_core::service_location!(create_graphic_design),
        create_graphic_design,
    )?;
    registry.service_function(
        moqui_core::service_location!(update_graphic_design),
        update_graphic_design,
    )?;
    registry.service_function(moqui_core::service_location!(create_style_rule), create_style_rule)?;
    registry.service_function(moqui_core::service_location!(update_style_rule), update_style_rule)?;
    registry.service_function(moqui_core::service_location!(move_style_rule), move_style_rule)?;
    registry.service_function(moqui_core::service_location!(get_mockup), get_mockup)?;
    registry.service_function(moqui_core::service_location!(upload_mockup), upload_mockup)?;
    registry.service_function(moqui_core::service_location!(remove_mockup), remove_mockup)
}

/// A Graphic Design's file, with its style rules.
pub(crate) const KIND: Kind = Kind {
    dir: "graphic-design",
    root: "graphic-design",
    what: "graphic design",
    param: "design",
    heads: &[],
    item: "rule",
    prefix: 'g',
    item_param: "ruleId",
    order: &["description", "link", "rule"],
};

/// Its style rules.
pub(crate) const RULES: Section = Section {
    kind: &KIND,
    what: "style rule",
    title: true,
    texts: &["text", "reason"],
    actors: false,
};

/// The links of a row ([`link_rows`]) of the types `names`, their targets as written.
fn targets(links: &[Json], names: &[&str]) -> Vec<String> {
    links
        .iter()
        .filter(|link| link["type"].as_str().is_some_and(|name| names.contains(&name)))
        .filter_map(|link| link["target"].as_str().map(str::to_string))
        .collect()
}

/// A graphic design as a row of the list: its rules counted, the outlines it is for by title, what was made from it and
/// its mockups.
fn file_row(catalog: &Catalog<'_>, set: &Set, name: &str, outline: &OutlineNode, hash: &str) -> Json {
    let links = link_rows(catalog, outline, &set.component);
    let styles: Vec<&Json> = links.iter().filter(|link| link["type"] == json!("styles")).collect();
    let titles: Vec<&str> = styles.iter().filter_map(|link| link["summary"].as_str()).collect();
    let made = targets(&links, &["implements", "code"]);
    let images = images_in(&set.hemp_dir().join(KIND.dir), name);
    json!({
        "name": name, "title": outline.attr("title").unwrap_or(name),
        "description": child_text(outline, "description"),
        "reference": format!("{}:{}/{name}", set.component, KIND.dir),
        "path": set.relative(&format!("{}/{name}.xml", KIND.dir)), "hash": hash,
        "itemCount": outline.children.iter()
            .filter(|node| node.name == KIND.item && node.attr("removed") != Some("true")).count(),
        "outlines": styles.iter().map(|link| link["reference"].clone()).collect::<Vec<_>>(),
        "outlinesText": titles.join(", "), "madeText": made.join(", "),
        "images": images, "imageCount": images.len(), "links": links,
    })
}

/// The outlines of `component` that none of `styled` (the outlines graphic designs are for, with their component) is.
fn unstyled(catalog: &Catalog<'_>, set: &Set, styled: &BTreeSet<String>) -> Vec<Json> {
    super::names_in(set, "outline")
        .into_iter()
        .map(|name| {
            let reference = Reference {
                component: Some(set.component.clone()),
                path: format!("outline/{name}"),
                id: None,
            };
            json!({"reference": reference.to_string(), "name": name, "title": catalog.summary(&reference)})
        })
        .filter(|row| {
            row["reference"]
                .as_str()
                .is_some_and(|reference| !styled.contains(reference))
        })
        .collect()
}

/// `get#HempGraphicDesigns`: a component's Graphic Designs, each with its rules counted, the outlines it is for, what
/// was made from it and its mockups; the outlines that have none; and with `design`, that design's rules in order, its
/// removed ones and its links.
fn get_graphic_designs(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let asked = asked(&KIND, parameters)?;
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("path".into(), Value::string(set.relative(&format!("{}/", KIND.dir))));
    out.insert("design".into(), Value::string(&asked));
    let mut rows = Vec::new();
    let mut styled = BTreeSet::new();
    for (name, read) in files(&KIND, &context, &set)? {
        let (outline, hash) = match read {
            Ok(read) => read,
            Err(row) => {
                rows.push(row);
                continue;
            }
        };
        let row = file_row(&catalog, &set, &name, &outline, &hash);
        styled.extend(
            row["outlines"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|reference| reference.as_str().map(str::to_string)),
        );
        if name == asked {
            let rules = sections::rows(&RULES, &catalog, &set, &name, &outline);
            out.insert("file".into(), json_value(&row));
            out.insert("rules".into(), json_value(&sections::only(&rules, false)));
            out.insert("removedItems".into(), json_value(&sections::only(&rules, true)));
        }
        rows.push(row);
    }
    out.insert("files".into(), json_value(&rows));
    out.insert("withoutDesign".into(), json_value(&unstyled(&catalog, &set, &styled)));
    Ok(out)
}

/// `create#HempGraphicDesign`: a Graphic Design, `graphic-design/<name>.xml` named from its `title` when no `name` is
/// given, with its `description`.
fn create_graphic_design(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let name = match text(parameters, "name") {
        name if name.trim().is_empty() => super::name_of_title(&text(parameters, "title")),
        name => name.trim().to_string(),
    };
    if let Some(why) = super::image_name_refusal(&name, KIND.what) {
        return Err(LibError::new(why));
    }
    process::create_file(&KIND, ec, parameters)
}

/// `update#HempGraphicDesign`: a design's title and description, those given.
fn update_graphic_design(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    process::update_file(&KIND, ec, parameters)
}

/// `create#HempStyleRule`: a style rule: what it is of (`title`), the rule (`text`) and why (`reason`), below the rule
/// `after` or at the end.
fn create_style_rule(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    sections::create(&RULES, ec, parameters)
}

/// `update#HempStyleRule`: a rule's title, text and reason, those given.
fn update_style_rule(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    sections::update(&RULES, ec, parameters)
}

/// `move#HempStyleRule`: a rule one place up or down.
fn move_style_rule(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    process::move_item(&KIND, ec, parameters)
}

/// `get#HempMockup`: a mockup's bytes and content type.
fn get_mockup(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    images::get(&GRAPHIC_DESIGN, ec, parameters)
}

/// `upload#HempMockup`: a mockup kept beside its design.
fn upload_mockup(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    images::upload(&GRAPHIC_DESIGN, ec, parameters)
}

/// `remove#HempMockup`: a mockup taken away.
fn remove_mockup(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    images::remove(&GRAPHIC_DESIGN, ec, parameters)
}
