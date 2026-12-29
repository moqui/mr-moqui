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

//! What a book's package file says: its details, the list of its files and the order they are read in. And what the files beside
//! it in `META-INF` say: where it is, and which files are locked.
//!
//! These are read as far as they go: a browser reads none of them, and a book with one wrong tag in its details is still read
//! by every reader.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::lists::INLINE;
use super::tree::{Element, Rules, Tree, What};
use super::Fault;

/// The longest name, title or label, and the longest description, in characters.
pub(super) const MOST_LABEL: usize = 500;
const MOST_DESCRIPTION: usize = 20_000;
/// The longest id of an item, in bytes; one with a longer is left out.
const MOST_ID: usize = 1024;
/// The most people, subjects or identifiers of a book.
const MOST_OF_A_KIND: usize = 100;

/// How a font is hidden from who opens the zip: neither is a lock, and a reader undoes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Hidden {
    Idpf,
    Adobe,
}

/// What the files of `META-INF` say.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Container {
    /// The package file, as written.
    pub(super) package: String,
    /// The files that are encrypted, as written, and how a hidden font is.
    pub(super) locked: Vec<(String, Option<Hidden>)>,
    /// Whether the reader of one maker is told that the pages are of a fixed layout.
    pub(super) fixed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Person {
    pub(super) name: String,
    /// The relator code of MARC, `aut`, `ill`, `nrt`, or the word that the book has.
    pub(super) role: String,
    pub(super) sort_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Identifier {
    pub(super) scheme: Option<String>,
    pub(super) value: String,
}

/// A file of the manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Item {
    pub(super) id: String,
    pub(super) href: String,
    pub(super) media_type: String,
    pub(super) properties: Vec<String>,
    pub(super) fallback: Option<String>,
    pub(super) overlay: Option<String>,
}

/// A page of the spine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Page {
    pub(super) item: String,
    pub(super) linear: bool,
    pub(super) properties: Vec<String>,
    /// Its step in the package file's CFI, with its id when it has one.
    pub(super) step: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Package {
    pub(super) version: String,
    pub(super) title: Option<String>,
    pub(super) subtitle: Option<String>,
    pub(super) sort_title: Option<String>,
    pub(super) people: Vec<Person>,
    pub(super) languages: Vec<String>,
    pub(super) publisher: Option<String>,
    pub(super) published: Option<String>,
    pub(super) identifiers: Vec<Identifier>,
    /// The identifier that fonts are hidden by, as written.
    pub(super) unique: String,
    pub(super) description: Option<String>,
    pub(super) subjects: Vec<String>,
    pub(super) series: Option<String>,
    pub(super) series_position: Option<String>,
    /// The item that is the cover's picture, by its id or its address.
    pub(super) cover: Option<String>,
    pub(super) fixed: Option<bool>,
    pub(super) viewport: Option<(u32, u32)>,
    pub(super) spread: Option<String>,
    pub(super) orientation: Option<String>,
    pub(super) flow: Option<String>,
    /// `ltr` or `rtl`.
    pub(super) direction: Option<String>,
    pub(super) items: Vec<Item>,
    pub(super) pages: Vec<Page>,
    /// The step of the spine in the package file.
    pub(super) spine_step: usize,
    /// The table of contents of EPUB 2, by its item's id.
    pub(super) ncx: Option<String>,
    /// The places of EPUB 2's guide: what each is, its label and its address.
    pub(super) guide: Vec<(String, String, String)>,
}

/// The attribute `name` of whatever namespace: old packages write `opf:role`, new ones `role`.
fn attr<'a>(element: &'a Element, name: &str) -> &'a str {
    let found = element.attrs.iter().find(|attr| attr.name == name);
    found.map_or("", |attr| attr.value.trim())
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().take(32).map(str::to_string).collect()
}

/// A text with its blanks as one and no control character, of `most` characters at most; none for an empty one.
pub(super) fn label(text: &str, most: usize) -> Option<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text: String = text.chars().filter(|c| !c.is_control()).take(most).collect();
    (!text.is_empty()).then_some(text)
}

/// `width=1024, height=768`, as a page of a fixed layout says its size.
pub(super) fn viewport(text: &str) -> Option<(u32, u32)> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let side = |wanted: &str| {
        text.split([',', ';']).find_map(|part| {
            let (name, value) = part.split_once('=')?;
            let whole = value.trim_end_matches("px").split('.').next()?;
            let side: u32 = whole.parse().ok().filter(|side| (1..=20_000).contains(side))?;
            name.eq_ignore_ascii_case(wanted).then_some(side)
        })
    };
    side("width").zip(side("height"))
}

/// What `META-INF/container.xml` says, and the two that may be beside it.
///
/// # Errors
///
/// The first names no package file, or the second is not read: a book must not be taken for one that is not locked.
pub(super) fn container(container: &str, encryption: Option<&str>, options: Option<&str>) -> Result<Container, Fault> {
    let tree = Tree::of_xml(container, Rules::Eased)?;
    let mut out = Container::default();
    for id in tree.walk(0) {
        let Some(element) = tree.element(id).filter(|element| element.name == "rootfile") else {
            continue;
        };
        let kind = attr(element, "media-type");
        if out.package.is_empty() && (kind.is_empty() || kind == "application/oebps-package+xml") {
            out.package = attr(element, "full-path").to_string();
        }
    }
    if out.package.is_empty() {
        return Err(Fault::Damaged);
    }
    if let Some(encryption) = encryption {
        let tree = Tree::of_xml(encryption, Rules::Kept)?;
        let encrypted = tree
            .walk(0)
            .filter(|id| tree.element(*id).is_some_and(|element| element.name == "EncryptedData"));
        for id in encrypted {
            let (mut how, mut file) = (None, String::new());
            for element in tree.walk(id).filter_map(|id| tree.element(id)) {
                match element.name.as_str() {
                    "EncryptionMethod" if how.is_none() => {
                        how = match attr(element, "Algorithm") {
                            "http://www.idpf.org/2008/embedding" => Some(Hidden::Idpf),
                            "http://ns.adobe.com/pdf/enc#RC" => Some(Hidden::Adobe),
                            _ => None,
                        };
                    }
                    "CipherReference" => file = attr(element, "URI").to_string(),
                    _ => {}
                }
            }
            out.locked.push((file, how));
        }
    }
    if let Some(tree) = options.and_then(|options| Tree::of_xml(options, Rules::Eased).ok()) {
        out.fixed = tree.walk(0).any(|id| {
            let is_it = |element: &Element| element.name == "option" && attr(element, "name") == "fixed-layout";
            tree.element(id).is_some_and(is_it) && tree.words(id) == "true"
        });
    }
    Ok(out)
}

/// What a `meta` says of another element of the details, by that one's id.
type Refined<'a> = HashMap<&'a str, Vec<(&'a str, String)>>;

struct Details<'a> {
    tree: &'a Tree,
    /// The elements of the details with their ids in the tree.
    all: Vec<(usize, &'a Element)>,
    refined: Refined<'a>,
}

impl<'a> Details<'a> {
    fn of(tree: &'a Tree, metadata: usize) -> Self {
        // the first packages had another element around some of them
        let all: Vec<(usize, &Element)> = tree
            .walk(metadata)
            .filter_map(|id| Some((id, tree.element(id)?)))
            .collect();
        let mut refined = Refined::new();
        for (id, element) in &all {
            if let Some(of) = attr(element, "refines").strip_prefix('#') {
                let said = (attr(element, "property"), tree.words(*id));
                refined.entry(of).or_default().push(said);
            }
        }
        Self { tree, all, refined }
    }

    fn named(&self, name: &'a str) -> impl Iterator<Item = (usize, &'a Element)> + '_ {
        self.all
            .iter()
            .copied()
            .filter(move |(_, element)| element.name == name)
    }

    /// What is said of the element by a `meta` that refines it.
    fn said(&self, element: &Element, property: &str) -> Option<&str> {
        let all = self.refined.get(attr(element, "id"))?;
        all.iter()
            .find(|(known, value)| *known == property && !value.is_empty())
            .map(|(_, value)| value.as_str())
    }

    /// `<meta property="name">value</meta>` of the whole book, as EPUB 3 has it.
    fn property(&self, name: &str) -> Option<String> {
        let is_it = |element: &Element| attr(element, "property") == name && attr(element, "refines").is_empty();
        let (id, _) = self.named("meta").find(|(_, element)| is_it(element))?;
        label(&self.tree.words(id), MOST_LABEL)
    }

    /// `<meta name="name" content="value"/>`, as EPUB 2 has it.
    fn content(&self, name: &str) -> Option<String> {
        let (_, element) = self
            .named("meta")
            .find(|(_, element)| attr(element, "name").eq_ignore_ascii_case(name))?;
        label(attr(element, "content"), MOST_LABEL)
    }

    fn text(&self, id: usize) -> Option<String> {
        label(&self.tree.words(id), MOST_LABEL)
    }

    fn texts(&self, name: &'a str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for text in self.named(name).filter_map(|(id, _)| self.text(id)) {
            if out.len() < MOST_OF_A_KIND && !out.contains(&text) {
                out.push(text);
            }
        }
        out
    }

    fn titles(&self, out: &mut Package) {
        let titles: Vec<(usize, &Element)> = self.named("title").collect();
        let of_type = |wanted: &str| {
            titles
                .iter()
                .find(|(_, element)| self.said(element, "title-type") == Some(wanted))
        };
        let Some((id, element)) = of_type("main").or(titles.first()) else {
            return;
        };
        out.title = self.text(*id);
        out.sort_title = self
            .said(element, "file-as")
            .map(str::to_string)
            .or_else(|| self.content("calibre:title_sort"));
        out.subtitle = of_type("subtitle").and_then(|(id, _)| self.text(*id));
    }

    fn people(&self) -> Vec<Person> {
        let mut out: Vec<Person> = Vec::new();
        for (kind, usual) in [("creator", "aut"), ("contributor", "ctb")] {
            for (id, element) in self.named(kind) {
                let role = Some(attr(element, "role")).filter(|role| !role.is_empty());
                let role = role.or_else(|| self.said(element, "role")).unwrap_or(usual);
                let role = label(&role.to_lowercase(), 40).unwrap_or_default();
                // the program that made the file
                if role == "bkp" {
                    continue;
                }
                let sort_name = Some(attr(element, "file-as")).filter(|name| !name.is_empty());
                let sort_name = sort_name.or_else(|| self.said(element, "file-as"));
                let Some(name) = self.text(id).filter(|_| out.len() < MOST_OF_A_KIND) else {
                    continue;
                };
                if !out.iter().any(|known| known.name == name && known.role == role) {
                    out.push(Person {
                        name,
                        role,
                        sort_name: sort_name.and_then(|name| label(name, MOST_LABEL)),
                    });
                }
            }
        }
        out
    }

    fn identifiers(&self, unique: &str, out: &mut Package) {
        for (id, element) in self.named("identifier") {
            let text = self.tree.words(id);
            if attr(element, "id") == unique || out.unique.is_empty() {
                out.unique.clone_from(&text);
            }
            let said = attr(element, "scheme").to_lowercase();
            let (scheme, value) = identifier(&said, &text);
            let found = label(&value, MOST_LABEL).map(|value| Identifier { scheme, value });
            let found = found.filter(|found| !out.identifiers.contains(found));
            out.identifiers
                .extend(found.filter(|_| out.identifiers.len() < MOST_OF_A_KIND));
        }
    }

    fn published(&self) -> Option<String> {
        let dates = || {
            self.named("date")
                .map(|(id, element)| (attr(element, "event"), self.tree.words(id)))
        };
        let of_event = dates().find(|(event, _)| event.contains("publication"));
        let (_, date) = of_event.or_else(|| dates().find(|(event, _)| event.is_empty()))?;
        day(&date)
    }

    fn series(&self, out: &mut Package) {
        for (id, element) in self.named("meta") {
            if attr(element, "property") == "belongs-to-collection"
                && self
                    .said(element, "collection-type")
                    .is_none_or(|kind| kind == "series")
            {
                out.series = self.text(id);
                out.series_position = self.said(element, "group-position").and_then(position);
                if out.series.is_some() {
                    return;
                }
            }
        }
        out.series = self.content("calibre:series");
        if out.series.is_some() {
            out.series_position = self.content("calibre:series_index").as_deref().and_then(position);
        }
    }

    /// How the pages are laid out.
    fn layout(&self, out: &mut Package) {
        let one_of =
            |property: &str, known: &[&str]| self.property(property).filter(|value| known.contains(&value.as_str()));
        out.fixed = match self.property("rendition:layout").as_deref() {
            Some("pre-paginated") => Some(true),
            Some("reflowable") => Some(false),
            _ => self.content("fixed-layout").map(|fixed| fixed == "true"),
        };
        out.viewport = self
            .property("rendition:viewport")
            .as_deref()
            .and_then(viewport)
            .or_else(|| {
                let text = self.content("original-resolution")?;
                let (width, height) = text.split_once(['x', 'X'])?;
                viewport(&format!("width={},height={}", width.trim(), height.trim()))
            });
        out.spread = one_of("rendition:spread", &["none", "landscape", "both", "auto"]).or_else(|| {
            self.property("rendition:spread")
                .filter(|spread| spread == "portrait")
                .map(|_| "both".to_string())
        });
        out.orientation = one_of("rendition:orientation", &["landscape", "portrait", "auto"]).or_else(|| {
            self.content("orientation-lock")
                .filter(|lock| lock == "landscape" || lock == "portrait")
        });
        out.flow = one_of(
            "rendition:flow",
            &["paginated", "scrolled-continuous", "scrolled-doc", "auto"],
        );
        out.direction = self
            .content("primary-writing-mode")
            .filter(|mode| mode.ends_with("-rl"))
            .map(|_| "rtl".to_string());
    }
}

/// The scheme and the value of an identifier: by what the package says, by how it begins, or an ISBN by its digits.
fn identifier(said: &str, text: &str) -> (Option<String>, String) {
    let lower = text.to_ascii_lowercase();
    for (start, scheme) in [
        ("urn:isbn:", "isbn"),
        ("isbn:", "isbn"),
        ("urn:uuid:", "uuid"),
        ("urn:issn:", "issn"),
        ("urn:doi:", "doi"),
        ("doi:", "doi"),
        ("https://doi.org/", "doi"),
    ] {
        if lower.starts_with(start) {
            let value = text.get(start.len()..).unwrap_or_default();
            return (Some(scheme.to_string()), number_of(scheme, value));
        }
    }
    let digits = number_of("isbn", text);
    let is_isbn = digits.len() == 13 && (digits.starts_with("978") || digits.starts_with("979"));
    match said {
        "" if is_isbn => (Some("isbn".to_string()), digits),
        "" => (None, text.to_string()),
        said => (label(said, 40), number_of(said, text)),
    }
}

/// An ISBN with no blanks and hyphens; any other as it is.
fn number_of(scheme: &str, value: &str) -> String {
    let short: String = value.chars().filter(|c| !matches!(c, '-' | ' ')).collect();
    let is_number = short.len() >= 10 && short.chars().all(|c| c.is_ascii_digit() || matches!(c, 'x' | 'X'));
    if scheme == "isbn" && is_number {
        short.to_uppercase()
    } else {
        value.to_string()
    }
}

/// `2.5` of `2.50`: a number of at most four places before the point.
fn position(text: &str) -> Option<String> {
    let number: f64 = text.trim().parse().ok()?;
    let fits = number.is_finite() && (0.0..100_000.0).contains(&number);
    fits.then(|| format!("{}", (number * 100.0).round() / 100.0))
}

/// The day, month or year that a date begins with.
fn day(text: &str) -> Option<String> {
    let text = text.trim();
    let whole = text.get(..10).and_then(|day| day.parse::<jiff::civil::Date>().ok());
    let year = |text: &str| {
        let year: i16 = text.get(..4)?.parse().ok()?;
        // a program writes the year 101 for a date that nobody gave
        (year >= 1000).then_some(year)
    };
    if let Some(day) = whole {
        return (day.year() >= 1000).then(|| day.to_string());
    }
    let year = year(text)?;
    let month = text
        .get(4..7)
        .and_then(|rest| rest.strip_prefix('-')?.parse::<u8>().ok());
    Some(match month.filter(|month| (1..=12).contains(month)) {
        Some(month) => format!("{year:04}-{month:02}"),
        None => format!("{year:04}"),
    })
}

/// A description as plain text: many are HTML, or HTML written as text.
fn plain_text(text: &str) -> Option<String> {
    let tree = Tree::of_html(text).ok()?;
    let mut out = String::new();
    for id in tree.walk(0) {
        match &tree.nodes[id].what {
            What::Text(words) => out.push_str(&words.replace(['\n', '\r', '\t'], " ")),
            What::Element(element) if element.name == "br" || !INLINE.contains(&element.name.as_str()) => {
                out.push('\n')
            }
            _ => {}
        }
    }
    let lines: Vec<String> = out.lines().filter_map(|line| label(line, MOST_DESCRIPTION)).collect();
    let text: String = lines.join("\n").chars().take(MOST_DESCRIPTION).collect();
    (!text.is_empty()).then_some(text)
}

/// What the package file says.
///
/// # Errors
///
/// It is no package file, names no page to read, or more files than a book may have.
pub(super) fn package(text: &str, most_items: usize) -> Result<Package, Fault> {
    let tree = Tree::of_xml(text, Rules::Eased)?;
    let root = tree.root().ok_or(Fault::Damaged)?;
    let Some(top) = tree.element(root).filter(|root| root.name == "package") else {
        return Err(Fault::Damaged);
    };
    let mut out = Package {
        version: attr(top, "version").chars().take(20).collect(),
        ..Package::default()
    };
    for (at, (id, element)) in tree.elements(root).enumerate() {
        match element.name.as_str() {
            "metadata" => {
                let details = Details::of(&tree, id);
                details.titles(&mut out);
                details.identifiers(attr(top, "unique-identifier"), &mut out);
                details.series(&mut out);
                details.layout(&mut out);
                out.people = details.people();
                out.languages = details.texts("language");
                out.publisher = details.texts("publisher").into_iter().next();
                out.subjects = details.texts("subject");
                out.published = details.published();
                let description = details.named("description").next();
                out.description = description.and_then(|(id, _)| {
                    let texts = tree.walk(id).filter_map(|id| match &tree.nodes[id].what {
                        What::Text(text) => Some(text.as_str()),
                        _ => None,
                    });
                    plain_text(&texts.collect::<Vec<_>>().join(" "))
                });
                out.cover = details.content("cover");
            }
            "manifest" => {
                for (_, item) in tree.elements(id).filter(|(_, item)| item.name == "item") {
                    if out.items.len() >= most_items {
                        return Err(Fault::TooLarge);
                    }
                    // an id is said wherever its item is named
                    if attr(item, "id").len() > MOST_ID {
                        continue;
                    }
                    let some = |name: &str| Some(attr(item, name).to_string()).filter(|text| !text.is_empty());
                    out.items.push(Item {
                        id: attr(item, "id").to_string(),
                        href: attr(item, "href").to_string(),
                        media_type: attr(item, "media-type").to_string(),
                        properties: words(attr(item, "properties")),
                        fallback: some("fallback"),
                        overlay: some("media-overlay"),
                    });
                }
            }
            "spine" if out.pages.is_empty() => {
                out.spine_step = 2 * (at + 1);
                out.ncx = Some(attr(element, "toc").to_string()).filter(|id| !id.is_empty());
                let direction = attr(element, "page-progression-direction");
                if matches!(direction, "ltr" | "rtl") {
                    out.direction = Some(direction.to_string());
                }
                for (at, (_, page)) in tree.elements(id).enumerate() {
                    if page.name != "itemref" {
                        continue;
                    }
                    if out.pages.len() >= most_items {
                        return Err(Fault::TooLarge);
                    }
                    let step = format!("/{}{}", 2 * (at + 1), super::search::said(attr(page, "id")));
                    out.pages.push(Page {
                        item: attr(page, "idref").to_string(),
                        linear: attr(page, "linear") != "no",
                        properties: words(attr(page, "properties")),
                        step,
                    });
                }
            }
            "guide" => {
                for (_, place) in tree.elements(id).take(MOST_OF_A_KIND) {
                    let said = |name: &str| label(attr(place, name), MOST_LABEL).unwrap_or_default();
                    out.guide
                        .push((said("type"), said("title"), attr(place, "href").to_string()));
                }
            }
            _ => {}
        }
    }
    if out.pages.is_empty() {
        return Err(Fault::Damaged);
    }
    Ok(out)
}
