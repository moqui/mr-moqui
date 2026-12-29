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

//! A book's lists of places: its contents, the pages of its print and its landmarks, by EPUB 3's page of lists or EPUB 2's file
//! of them (ncx).

use serde::{Deserialize, Serialize};

use super::opf::{label, MOST_LABEL};
use super::tree::{Element, Rules, Space, Tree};
use super::{pages, Fault};

/// The most places of a book, and how deep its contents go. What is deeper is left out.
const MOST_PLACES: usize = 20_000;
const DEEPEST: usize = 12;

/// A place of a list: its label, the address it leads to as written, and those under it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Place {
    pub(super) label: String,
    pub(super) href: Option<String>,
    /// What a landmark is: `bodymatter`, `toc`, `cover`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) kind: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub(super) children: Vec<Place>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Lists {
    pub(super) contents: Vec<Place>,
    pub(super) pages: Vec<Place>,
    pub(super) landmarks: Vec<Place>,
}

struct Reader<'a> {
    tree: &'a Tree,
    left: usize,
}

fn some_text(text: Option<&str>) -> Option<String> {
    text.map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
}

impl Reader<'_> {
    /// The first element `name` in `id`, that is not within another such.
    fn first(&self, id: usize, name: &str) -> Option<usize> {
        self.tree
            .walk(id)
            .find(|at| *at != id && self.tree.element(*at).is_some_and(|element| element.name == name))
    }

    /// The items of the list in `id`: each a link or a heading, and the list in it.
    fn list(&mut self, id: usize, depth: usize) -> Vec<Place> {
        let mut out = Vec::new();
        let Some(list) = self.first(id, "ol").filter(|_| depth < DEEPEST) else {
            return out;
        };
        let items: Vec<usize> = self
            .tree
            .elements(list)
            .filter(|(_, item)| item.name == "li")
            .map(|(id, _)| id)
            .collect();
        for item in items {
            if self.left == 0 {
                break;
            }
            self.left -= 1;
            let head = self.tree.elements(item).find(|(_, element)| element.name != "ol");
            // a link may have something around it
            let link = head.and_then(|(id, element)| match element.name.as_str() {
                "a" => Some(id),
                _ => self.first(id, "a"),
            });
            let shown = link.or(head.map(|(id, _)| id));
            let link = link.and_then(|id| self.tree.element(id));
            let place = Place {
                label: shown.and_then(|id| self.label(id)).unwrap_or_default(),
                href: some_text(link.and_then(|link| link.attr("href"))),
                kind: some_text(link.and_then(|link| link.attr_of(Space::Epub, "type"))),
                children: self.list(item, depth + 1),
            };
            if !place.label.is_empty() || !place.children.is_empty() {
                out.push(place);
            }
        }
        out
    }

    /// The words of an element, or what is said for its pictures.
    fn label(&self, id: usize) -> Option<String> {
        label(&self.tree.words(id), MOST_LABEL).or_else(|| {
            let said = |element: &Element| {
                let said = element.attr("alt").or(element.attr("title"))?;
                label(said, MOST_LABEL)
            };
            self.tree.walk(id).find_map(|id| said(self.tree.element(id)?))
        })
    }

    /// The points or targets `name` of the ncx in `id`.
    fn points(&mut self, id: usize, name: &str, depth: usize) -> Vec<Place> {
        let points: Vec<usize> = self
            .tree
            .elements(id)
            .filter(|(_, point)| point.name == name)
            .map(|(id, _)| id)
            .collect();
        let mut out = Vec::new();
        for point in points {
            if self.left == 0 || depth >= DEEPEST {
                break;
            }
            self.left -= 1;
            let of = |name: &str| self.tree.elements(point).find(|(_, element)| element.name == name);
            let place = Place {
                label: of("navLabel").and_then(|(id, _)| self.label(id)).unwrap_or_default(),
                href: some_text(of("content").and_then(|(_, content)| content.attr("src"))),
                kind: None,
                children: self.points(point, name, depth + 1),
            };
            if !place.label.is_empty() || !place.children.is_empty() {
                out.push(place);
            }
        }
        out
    }
}

/// The lists of EPUB 3's page of them.
///
/// # Errors
///
/// It is no page, or a too large one.
pub(super) fn of_nav(text: &str) -> Result<Lists, Fault> {
    let tree = pages::read(text)?;
    let mut reader = Reader {
        tree: &tree,
        left: MOST_PLACES,
    };
    let mut out = Lists::default();
    let navs: Vec<(usize, String)> = tree
        .walk(0)
        .filter_map(|id| Some((id, tree.element(id)?)))
        .filter(|(_, element)| element.name == "nav")
        .map(|(id, element)| (id, element.attr_of(Space::Epub, "type").unwrap_or_default().to_string()))
        .collect();
    for (id, kinds) in navs {
        for kind in kinds.split_whitespace() {
            match kind {
                "toc" if out.contents.is_empty() => out.contents = reader.list(id, 0),
                "page-list" if out.pages.is_empty() => out.pages = reader.list(id, DEEPEST - 1),
                "landmarks" if out.landmarks.is_empty() => out.landmarks = reader.list(id, DEEPEST - 1),
                _ => {}
            }
        }
    }
    Ok(out)
}

/// The lists of an ncx.
///
/// # Errors
///
/// It is no XML at all.
pub(super) fn of_ncx(text: &str) -> Result<Lists, Fault> {
    let tree = Tree::of_xml(text, Rules::Eased)?;
    let mut reader = Reader {
        tree: &tree,
        left: MOST_PLACES,
    };
    let mut out = Lists::default();
    if let Some(map) = reader.first(0, "navMap") {
        out.contents = reader.points(map, "navPoint", 0);
    }
    if let Some(list) = reader.first(0, "pageList") {
        out.pages = reader.points(list, "pageTarget", 0);
    }
    Ok(out)
}
