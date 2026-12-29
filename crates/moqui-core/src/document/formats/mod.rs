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

//! Package, mail and personal document readers (plans/archive/Document-Reading.md DR4 and DR6).
//! A member is addressed by ordinal, never by a path or URL supplied by the caller.

use super::Document;
use serde_json::{json, Value};

mod archive;
pub(super) mod markup;
mod office;
mod personal;
mod rtf;

type Result<T = ()> = std::result::Result<T, &'static str>;
const EXPANDED: usize = 64 * 1024 * 1024;
const MEMBER_BYTES: usize = 16 * 1024 * 1024;
const MEMBERS: usize = 1_000;
/// The name of a file that was compressed alone without saying its name.
pub(super) const UNNAMED: &str = "content.txt";

/// Apply the same container checks before delegating to the workbook reader.
#[cfg(feature = "xlsx")]
pub(super) fn check_package(bytes: &[u8], doc: &mut Document) -> Result {
    let mut zip = archive::open(bytes, doc)?;
    // a list of parts that does not read is no reason to refuse a workbook that does
    if doc.format == "ods" && office::check_manifest(&mut zip, doc) == Err("encrypted") {
        return Err("encrypted");
    }
    // The streaming spreadsheet reader skips an empty cell, including a formula without
    // a saved result. Notice these before making claims about a search across sheets.
    if !doc.info && matches!(doc.format.as_str(), "xlsx" | "xlsm") {
        let paths: Vec<_> = zip
            .file_names()
            .filter_map(|name| name.ok())
            .filter(|name| name.starts_with("xl/worksheets/") && name.ends_with(".xml"))
            .map(|name| name.into_owned())
            .collect();
        for path in paths {
            if office::missing_values(&archive::part(&mut zip, &path, doc)?, doc)? {
                doc.warn("Some formulas have no saved value. No formulas were recalculated.");
                break;
            }
        }
    }
    Ok(())
}

pub(super) fn parse(ext: &str, bytes: &[u8], range: &Value, doc: &mut Document) -> Result {
    doc.check()?;
    let member = range
        .get("member")
        .map(|v| v.as_str().ok_or("invalidRange"))
        .transpose()?;
    if member.is_some() && !matches!(ext, "zip" | "tar" | "tgz" | "gz" | "eml" | "mbox") {
        return Err("invalidRange");
    }
    match ext {
        "zip" => archive::list_zip(bytes, member, doc)?,
        "tar" | "gz" | "tgz" => archive::compressed(ext, bytes, member, doc)?,
        "docx" | "odt" | "pptx" | "odp" | "epub" => office::read(ext, bytes, range, doc)?,
        "eml" | "mbox" => personal::mail(ext, bytes, member, doc)?,
        "ics" | "vcf" => personal::cards(ext, bytes, doc)?,
        "rtf" => rtf::read(bytes, doc)?,
        _ => return Err("unsupportedFormat"),
    }
    if member.is_some() && doc.member.is_none() {
        return Err("invalidRange");
    }
    doc.check()
}

/// Charge declared sizes *and* enforce the same bound on reads. In particular, an archive inside
/// an archive shares its parent's budget. Images and attachments share that limit too.
fn charge(doc: &mut Document, count: usize, size: usize) -> Result {
    doc.expanded = doc.expanded.saturating_add(size);
    doc.member_count = doc.member_count.saturating_add(count);
    if doc.expanded > EXPANDED || doc.member_count > MEMBERS {
        return Err("limit");
    }
    doc.check()
}

fn member_entry(doc: &mut Document, selected: Option<&str>, index: usize, name: &str, size: Option<usize>) -> bool {
    let id = format!("m{index}");
    doc.outline.push(json!({"member":id,"name":name,"size":size}));
    if !doc.info && selected.is_none() {
        doc.text(json!({"member":id}), name);
    }
    selected == Some(&id)
}

#[cfg(test)]
mod tests;
