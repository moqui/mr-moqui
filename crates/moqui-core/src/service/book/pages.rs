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

//! A page of a book or one of its style sheets, from its bytes to clean text.

use super::bounds::{Size, Styles};
use super::css::Place;
use super::looks::Looks;
use super::refs::{Kind, Refs};
use super::tree::{Rules, Space, Tree};
use super::{bounds, clean, css, opf, Fault};

/// The text of a file by the mark it begins with, what it says of itself, or UTF-8; and Windows' Latin letters for one that is
/// not what it says.
pub(super) fn text_of(bytes: &[u8]) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    let label = |before: &str| {
        let label = head.split_once(before)?.1.trim_start_matches(['"', '\'', ' ', '=']);
        let end = label.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')));
        // what could be read this far is not written in UTF-16
        encoding_rs::Encoding::for_label(&label.as_bytes()[..end.unwrap_or(label.len())])
            .map(encoding_rs::Encoding::output_encoding)
    };
    let said = match head.trim_start() {
        start if start.starts_with("<?xml") => label("encoding"),
        start if start.starts_with("@charset") => label("@charset"),
        start if start.starts_with('<') => label("charset="),
        _ => None,
    };
    let (text, _, lost) = said.unwrap_or(encoding_rs::UTF_8).decode(bytes);
    if lost && said.is_none_or(|said| said == encoding_rs::UTF_8) && std::str::from_utf8(bytes).is_err() {
        return encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned();
    }
    text.into_owned()
}

/// The tree of a page of XHTML: as XML, and when it is not well formed as a browser reads HTML.
///
/// # Errors
///
/// [`Fault::TooLarge`].
pub(super) fn read(text: &str) -> Result<Tree, Fault> {
    let is_page = |tree: &Tree| {
        let root = tree.root().and_then(|root| tree.element(root));
        root.is_some_and(|root| root.name.eq_ignore_ascii_case("html"))
    };
    match Tree::of_xml(text, Rules::Kept) {
        Ok(tree) if is_page(&tree) => Ok(tree),
        Ok(_) | Err(Fault::Damaged) => Tree::of_html(text),
        Err(fault) => Err(fault),
    }
}

/// The tree of a page of `kind`. A drawing is XML or nothing, as in a browser.
fn read_as(text: &str, kind: Kind) -> Result<Tree, Fault> {
    if kind != Kind::Drawing {
        return read(text);
    }
    let tree = Tree::of_xml(text, Rules::Kept)?;
    let root = tree.root().and_then(|root| tree.element(root));
    if root.is_some_and(|root| root.space == Space::Svg && root.name == "svg") {
        Ok(tree)
    } else {
        Err(Fault::Damaged)
    }
}

/// The tree of a page of `kind`, cleaned.
///
/// # Errors
///
/// As [`read`], and [`Fault::Damaged`] for a drawing that is none.
pub(super) fn cleaned(bytes: &[u8], kind: Kind, refs: &Refs) -> Result<Tree, Fault> {
    let mut tree = read_as(&text_of(bytes), kind)?;
    clean::clean(&mut tree, refs);
    Ok(tree)
}

/// The tree of a page of `kind` that is to be shown, cleaned and held to what a browser can do, and what it comes to; `sheets` has the
/// looks of the style sheets that it may take in.
///
/// # Errors
///
/// As [`cleaned`], and [`Fault::TooComplicated`].
pub(super) fn settled(bytes: &[u8], kind: Kind, refs: &Refs, sheets: Looks) -> Result<(Tree, Size), Fault> {
    // a tree that is more than one of this server's holds is more than a browser's too
    let mut tree = read_as(&text_of(bytes), kind).map_err(|fault| match fault {
        Fault::TooLarge => Fault::TooComplicated,
        other => other,
    })?;
    let styles = clean::clean(&mut tree, refs);
    let size = bounds::settle(&mut tree, &styles, sheets)?;
    Ok((tree, size))
}

/// A style sheet, cleaned, and what it comes to.
pub(super) fn style(bytes: &[u8], refs: &Refs) -> (String, Styles) {
    css::sheet(&text_of(bytes), refs, Place::Sheet)
}

/// The size of a page of a fixed layout, as it says itself.
pub(super) fn size(tree: &Tree) -> Option<(u32, u32)> {
    let root = tree.root()?;
    let top = tree.element(root)?;
    if top.space == Space::Svg {
        return size_of_drawing(top);
    }
    tree.walk(root)
        .filter_map(|id| tree.element(id))
        .filter(|element| element.name == "meta" && element.attr("name") == Some("viewport"))
        .find_map(|element| opf::viewport(element.attr("content")?))
}

fn size_of_drawing(svg: &super::tree::Element) -> Option<(u32, u32)> {
    let sides = svg.attr("viewBox").and_then(|sides| {
        let mut sides = sides.split([' ', ',']).filter(|side| !side.is_empty()).skip(2);
        Some((sides.next()?.to_string(), sides.next()?.to_string()))
    });
    let own = || Some((svg.attr("width")?.to_string(), svg.attr("height")?.to_string()));
    let (width, height) = sides.or_else(own)?;
    opf::viewport(&format!("width={width},height={height}"))
}
