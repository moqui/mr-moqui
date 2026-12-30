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

//! A page of a book cleaned, with each element left where it was.
//!
//! **How positions stay.** EPUB's positions (CFI) count the elements of each element, and the characters of the text between
//! two of them. So no element is ever taken out or put in, and no text of one that stays is changed:
//!
//! - One that is **refused** stays as an empty `x-removed` (in SVG an empty `g`, in MathML an empty `mrow`): what was in it is
//!   gone, and all else has the steps it had. These are scripts, frames, objects, embedded things, controls of a form,
//!   templates, `base`, each `meta` but the page's size, each `link` but a style sheet, SVG's animations and all that SVG has
//!   beside its drawing.
//! - One that only **holds** other things stays as an `x-part` with all that is in it: a form, `noscript`, a sound, a
//!   film or a canvas (what is in it is for a browser that has none), and any that HTML does not know. In MathML it is an
//!   `mrow`.
//! - Both keep their `id`, `class` and language, and say in `data-moqui-was` what they were. No other attribute of a book begins
//!   with `data-moqui`.
//!
//! **What an element keeps** is on the lists of [`super::lists`]: an attribute that is on none goes, each event's too. An
//! address is written in the form of [`super::refs`] or goes; an address out of the book is kept in `data-moqui-href` for
//! the reader to ask about, with no `href` that a browser would follow. Styles are cleaned by [`super::css`].

use super::bounds::{self, Styles};
use super::css::{self, Place};
use super::lists::{
    EVERY, HTML, HTML_ATTRIBUTES, HTML_EMPTIED, MATH, MATH_ATTRIBUTES, MATH_EMPTIED, SVG, SVG_ATTRIBUTES,
};
use super::refs::{Found, Kind, Refs};
use super::tree::{Attr, Element, Node, Space, Tree, What};

/// The names that a refused element and one that only holds others have in HTML.
pub(super) const EMPTIED: &str = "x-removed";
pub(super) const KEPT: &str = "x-part";
/// The attributes that are this module's own begin so.
const OWN: &str = "data-moqui";

/// The attributes of SVG that are read as CSS and may name something to load.
const PAINT: &[&str] = &[
    "clip-path",
    "fill",
    "filter",
    "marker",
    "marker-end",
    "marker-mid",
    "marker-start",
    "mask",
    "stroke",
];

/// What becomes of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    Stays,
    /// Another name, and all that is in it.
    Holds,
    Emptied,
}

/// Clean `tree` in place; answers what its own styles come to.
pub(super) fn clean(tree: &mut Tree, refs: &Refs) -> Styles {
    let mut styles = Styles::default();
    let Some(root) = tree.root() else { return styles };
    let is_drawing = tree.element(root).is_some_and(|root| root.space == Space::Svg);
    // a drawing by itself is as a part of one
    let around = if is_drawing { Space::Svg } else { Space::Html };
    let mut next = vec![(root, around)];
    while let Some((id, within)) = next.pop() {
        let Node {
            what: What::Element(element),
            children,
            ..
        } = &mut tree.nodes[id]
        else {
            continue;
        };
        let (space, fate) = fate(element, within);
        let is_style = fate == Fate::Stays && element.name.eq_ignore_ascii_case("style");
        rename(element, (space, within), fate, refs);
        if fate == Fate::Emptied {
            children.clear();
            continue;
        }
        let space = element.space;
        // the styles that a drawing has are of the whole page that it is in
        let place = match space {
            Space::Svg if is_drawing => Place::Drawing,
            _ => Place::Page,
        };
        let children = children.clone();
        if is_style {
            restyle(tree, id, &children, refs, &mut styles, place);
        } else {
            // in the order of the page: of a style sheet that is named again the first counts
            next.extend(children.into_iter().rev().map(|child| (child, space)));
        }
    }
    styles
}

/// The namespace an element counts as, and what becomes of it; `within` is its parent's.
fn fate(element: &Element, within: Space) -> (Space, Fate) {
    let name = element.name.to_ascii_lowercase();
    match element.space {
        // a page that does not say it is XHTML
        Space::Html | Space::None if element.space == Space::Html || within == Space::Html => {
            let fate = if HTML.contains(&name.as_str()) || is_page_part(element, &name) {
                Fate::Stays
            } else if HTML_EMPTIED.contains(&name.as_str()) {
                Fate::Emptied
            } else {
                Fate::Holds
            };
            (Space::Html, fate)
        }
        Space::Svg if SVG.contains(&element.name.as_str()) => (Space::Svg, Fate::Stays),
        Space::Svg => (Space::Svg, Fate::Emptied),
        Space::Math if MATH.contains(&name.as_str()) => (Space::Math, Fate::Stays),
        Space::Math if MATH_EMPTIED.contains(&name.as_str()) => (Space::Math, Fate::Emptied),
        Space::Math => (Space::Math, Fate::Holds),
        // of another's namespace: words of a page, and nothing that a drawing shows
        _ if within == Space::Svg => (Space::Svg, Fate::Emptied),
        _ => (within, Fate::Holds),
    }
}

/// What the styles of an element of `space` are for: of a drawing in a page only its parts have the units of a drawing.
fn place_of(space: Space, within: Space) -> Place {
    if space == Space::Svg && within == Space::Svg {
        Place::Drawing
    } else {
        Place::Page
    }
}

/// Whether it is a `link` to a style sheet that counts, or the `meta` that says a page's size.
fn is_page_part(element: &Element, name: &str) -> bool {
    let says = |attribute: &str, wanted: &str| {
        let value = element.attr(attribute).unwrap_or_default();
        value.split_whitespace().any(|word| word.eq_ignore_ascii_case(wanted))
    };
    match name {
        "link" => says("rel", "stylesheet") && !says("rel", "alternate"),
        "meta" => says("name", "viewport"),
        _ => false,
    }
}

fn plain_attr(name: &str, value: impl Into<String>) -> Attr {
    Attr {
        space: Space::None,
        name: name.to_string(),
        value: value.into(),
    }
}

/// Give the element the name and the attributes that it keeps.
fn rename(element: &mut Element, (space, within): (Space, Space), fate: Fate, refs: &Refs) {
    let place = place_of(space, within);
    let was = element.name.to_ascii_lowercase();
    let attrs = std::mem::take(&mut element.attrs);
    element.space = space;
    if space == Space::Html || space == Space::Math {
        element.name.clone_from(&was);
    }
    if fate != Fate::Stays {
        element.name = match (space, fate) {
            (Space::Svg, _) => "g",
            (Space::Math, _) => "mrow",
            (_, Fate::Emptied) => EMPTIED,
            _ => KEPT,
        }
        .to_string();
        let is_word = was.len() <= 40
            && was
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        element.attrs.push(plain_attr(
            "data-moqui-was",
            if is_word { was.as_str() } else { "other" },
        ));
    }
    for attr in attrs {
        let kept = match fate {
            Fate::Stays => keep(&element.name, (space, place), attr, refs),
            _ => every(&attr, (&element.name, place), refs)
                .filter(|attr| attr.space == Space::Xml || attr.name != "style"),
        };
        // one name twice is no XML
        if let Some(kept) = kept.filter(|kept| element.attr_of(kept.space, &kept.name).is_none()) {
            element.attrs.push(kept);
        }
    }
}

/// An attribute that every element may have.
fn every(attr: &Attr, (element, place): (&str, Place), refs: &Refs) -> Option<Attr> {
    let name = match attr.space {
        Space::None => attr.name.to_ascii_lowercase(),
        Space::Xml if matches!(attr.name.as_str(), "lang" | "space") => return Some(attr.clone()),
        Space::Epub if attr.name == "type" => return Some(attr.clone()),
        _ => return None,
    };
    if name == "style" {
        return Some(css::declarations(&attr.value, refs, place, bounds::is_picture(element)))
            .filter(|style| !style.is_empty())
            .map(|style| plain_attr("style", style));
    }
    let is_said = (name.starts_with("data-") && !name.starts_with(OWN)) || name.starts_with("aria-");
    let is_word = name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    ((is_said && is_word) || EVERY.contains(&name.as_str())).then(|| plain_attr(&name, &*attr.value))
}

/// The attribute as `element` of `space` keeps it.
fn keep(element: &str, (space, place): (Space, Place), attr: Attr, refs: &Refs) -> Option<Attr> {
    if let Some(attr) = every(&attr, (element, place), refs) {
        return Some(attr);
    }
    if attr.space != Space::None && attr.space != Space::Xlink {
        return None;
    }
    let lower = attr.name.to_ascii_lowercase();
    if ["href", "src", "background"].contains(&lower.as_str()) {
        return address(element, space, &lower, &attr.value, refs);
    }
    if attr.space == Space::Xlink {
        return None;
    }
    if element == "link" && lower == "rel" {
        return Some(plain_attr("rel", "stylesheet"));
    }
    // the only one that stays, whatever else it is called
    if element == "meta" && lower == "name" {
        return Some(plain_attr("name", "viewport"));
    }
    let of_one = match element {
        "link" => ["type", "media"].contains(&lower.as_str()),
        "meta" => lower == "content",
        "a" | "map" => lower == "name",
        _ => false,
    };
    let known = |list: &[&str], name: &str| list.contains(&name);
    match space {
        Space::Html if of_one || known(HTML_ATTRIBUTES, &lower) => {
            bounds::attribute(space, element, &lower, &attr.value).map(|value| plain_attr(&lower, value))
        }
        Space::Math if known(MATH_ATTRIBUTES, &lower) => {
            bounds::attribute(space, element, &lower, &attr.value).map(|value| plain_attr(&lower, value))
        }
        Space::Svg if known(SVG_ATTRIBUTES, &attr.name) => {
            let value = if PAINT.contains(&attr.name.as_str()) {
                css::value(&attr.name, &attr.value, refs)?
            } else {
                bounds::attribute(space, element, &attr.name, &attr.value)?
            };
            Some(plain_attr(&attr.name, value))
        }
        _ => None,
    }
}

/// An address, in the attribute that is right for what it leads to.
fn address(element: &str, space: Space, name: &str, value: &str, refs: &Refs) -> Option<Attr> {
    let is_link = matches!((space, element), (Space::Html, "a" | "area") | (Space::Svg, "a"));
    let is_picture = matches!(
        (space, element, name),
        (Space::Html, "img", "src") | (Space::Html, _, "background") | (Space::Svg, "image", "href")
    );
    if is_picture {
        return refs.load(value, Kind::Picture).map(|address| plain_attr(name, address));
    }
    if name != "href" {
        return None;
    }
    if element == "link" {
        return refs.sheet(value).map(|address| plain_attr("href", address));
    }
    match refs.find(value) {
        Found::Own(id) if is_link || space == Space::Svg => Some(plain_attr("href", format!("#{id}"))),
        Found::Member(_, address) if is_link => Some(plain_attr("href", address)),
        Found::Outside(address) if is_link => Some(plain_attr("data-moqui-href", address)),
        _ => None,
    }
}

/// Clean the CSS of the `style` element `id`: its text is one, whatever was in it.
fn restyle(tree: &mut Tree, id: usize, children: &[usize], refs: &Refs, styles: &mut Styles, place: Place) {
    let mut text = String::new();
    for child in children {
        if let What::Text(part) = &tree.nodes[*child].what {
            text.push_str(part);
        }
    }
    let (css, own) = css::sheet(&text, refs, place);
    styles.add(own);
    match children.first() {
        Some(first) => {
            tree.nodes[*first].what = What::Text(css);
            tree.nodes[*first].children.clear();
            tree.nodes[id].children.truncate(1);
        }
        None => tree.nodes[id].children.clear(),
    }
}
