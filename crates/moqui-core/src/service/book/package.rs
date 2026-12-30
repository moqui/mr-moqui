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

//! A book as it is kept: what its package says, with each name led to the member it names.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use sha1::Sha1;
use sha2::{Digest, Sha256};

use super::archive::{self, Entry};
use super::away::{ask, Ask, Contents};
use super::bounds::Size;
use super::contents::Place;
use super::looks::Looks;
use super::opf::{Container, Hidden, Package};
use super::refs::{fragment, located, type_of, written, Kind};
use super::sheets::{Sheet, Sheets};
use super::{Fault, Limits};
use crate::resource::source::ByteSource;

/// Reads a member by its path; `None` where the book has no such one.
type Reader<'a> = &'a dyn Fn(&str) -> Option<Result<Vec<u8>, Fault>>;

/// The most bytes of names of members in what is said of a book ([`Book::names`]).
const MOST_NAMES: usize = 16 << 20;
/// The most style sheets of a book, and those that one process reads.
const MOST_SHEETS: usize = 2000;
const SHEETS_AT_ONCE: usize = 200;
const CONTAINER: &str = "META-INF/container.xml";
const ENCRYPTION: &str = "META-INF/encryption.xml";
const OPTIONS: &str = "META-INF/com.apple.ibooks.display-options.xml";

/// A file of the book that its manifest names and that is there.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Member {
    pub(super) id: String,
    pub(super) path: String,
    pub(super) kind: Kind,
    media_type: String,
    entry: Entry,
    hidden: Option<Hidden>,
    /// Whether it is encrypted, with a key that the book does not have.
    locked: bool,
}

/// A page of the spine.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Leaf {
    /// Its member; none where the manifest names none, or none that is a page.
    pub(super) member: Option<usize>,
    linear: bool,
    properties: Vec<String>,
    /// Its place in the package file as a CFI has it, `/6/4[chapter-1]`.
    pub(super) step: String,
    overlay: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Book {
    package: Package,
    pub(super) members: Vec<Member>,
    pub(super) spine: Vec<Leaf>,
    contents: Contents,
    sheets: Sheets,
    /// What the style sheets make of elements, for the pages that take them in.
    pub(super) looks: Looks,
    /// The paths that addresses are from: those of the page of lists, of the ncx and of the guide.
    nav_path: String,
    ncx_path: String,
    package_path: String,
    cover: Option<usize>,
    fixed: bool,
    files: usize,
    pub(super) tag: String,
}

impl Book {
    /// Read what the package in `source` says.
    ///
    /// # Errors
    ///
    /// Why it is no book that can be read here.
    pub(super) fn read(source: &dyn ByteSource, limits: &Limits) -> Result<Self, Fault> {
        let zip = archive::members(source, limits)?;
        let text = |name: &str| {
            let entry = zip.get(name)?;
            Some(archive::member(source, name, entry, limits.text_bytes, limits))
        };
        let Some(container) = text(CONTAINER) else {
            return Err(Fault::Unsupported);
        };
        let mut parts = vec![container?];
        // a list of locked files that is there and cannot be read is no reason to take none for locked
        let encryption = text(ENCRYPTION).transpose()?;
        let options = text(OPTIONS).and_then(Result::ok);
        let question = Ask::Container {
            encryption: encryption.is_some(),
            options: options.is_some(),
        };
        parts.extend(encryption.into_iter().chain(options));
        let (container, _): (Container, _) = ask(question, &parts, limits.left()?)?;

        let known = |path: &str| zip.contains_key(path);
        let package_path = located("", &container.package, known).ok_or(Fault::Damaged)?;
        let part = text(&package_path).ok_or(Fault::Damaged)??;
        let question = Ask::Package {
            most_items: limits.members,
        };
        let (package, _): (Package, _) = ask(question, &[part], limits.left()?)?;

        let mut locked = HashMap::new();
        for (file, how) in &container.locked {
            if let Some(path) = located("", file, known) {
                locked.insert(path, *how);
            }
        }
        let mut members: Vec<Member> = Vec::new();
        let mut paths = HashSet::new();
        for item in &package.items {
            let Some(path) = located(&package_path, &item.href, known) else {
                continue;
            };
            // the package's own files are no members, and one has one id
            if path.starts_with("META-INF/") || path == package_path || !paths.insert(path.clone()) {
                continue;
            }
            let how = locked.get(&path);
            members.push(Member {
                id: item.id.clone(),
                kind: Kind::of(&item.media_type, &path),
                media_type: item.media_type.chars().take(100).collect(),
                entry: zip[&path],
                hidden: how.copied().flatten(),
                locked: how.is_some_and(Option::is_none),
                path,
            });
        }
        let mut book = Self {
            spine: Vec::new(),
            contents: Contents::default(),
            sheets: Sheets::default(),
            looks: Looks::default(),
            nav_path: String::new(),
            ncx_path: String::new(),
            package_path,
            cover: None,
            fixed: package.fixed.unwrap_or(container.fixed),
            files: zip.len(),
            tag: String::new(),
            package,
            members,
        };
        book.set_spine()?;
        book.cover = book.find_cover();
        book.read_contents(&text, limits)?;
        book.read_sheets(&text, limits)?;
        if book.names() > MOST_NAMES {
            return Err(Fault::TooLarge);
        }
        Ok(book)
    }

    /// At most how many bytes of names an answer has: one for each place that is led to, and any may be the longest.
    fn names(&self) -> usize {
        fn count(places: &[Place]) -> usize {
            places.iter().map(|place| 1 + count(&place.children)).sum()
        }
        let lists = &self.contents.lists;
        let places = self.spine.len() + count(&lists.contents) + count(&lists.pages) + count(&lists.landmarks);
        let longest = self
            .members
            .iter()
            .map(|member| member.id.len() + member.path.len())
            .max();
        places.saturating_mul(longest.unwrap_or_default())
    }

    fn by_id(&self) -> HashMap<&str, usize> {
        // of two with one id the first
        let named = self.members.iter().enumerate().rev();
        named.map(|(at, member)| (member.id.as_str(), at)).collect()
    }

    fn set_spine(&mut self) -> Result<(), Fault> {
        let by_id = self.by_id();
        let items: HashMap<&str, _> = self.package.items.iter().map(|item| (item.id.as_str(), item)).collect();
        let is_page = |at: &usize| matches!(self.members[*at].kind, Kind::Markup | Kind::Drawing);
        let mut spine = Vec::new();
        for page in &self.package.pages {
            let mut item = items.get(page.item.as_str());
            let overlay = item.and_then(|item| item.overlay.clone());
            let mut member = None;
            // what no reader has to know names another file in its place
            for _ in 0..8 {
                let Some(one) = item else { break };
                member = by_id.get(one.id.as_str()).copied().filter(is_page);
                if member.is_some() {
                    break;
                }
                item = one.fallback.as_deref().and_then(|id| items.get(id));
            }
            spine.push(Leaf {
                member,
                linear: page.linear,
                properties: page.properties.clone(),
                step: format!("/{}{}", self.package.spine_step, page.step),
                overlay: overlay.and_then(|id| Some(self.members[*by_id.get(id.as_str())?].path.clone())),
            });
        }
        let pages: Vec<&Member> = spine
            .iter()
            .filter_map(|leaf| Some(&self.members[leaf.member?]))
            .collect();
        if pages.is_empty() {
            return Err(Fault::Damaged);
        }
        if pages.iter().any(|page| page.locked) {
            return Err(Fault::Protected);
        }
        let mut lines = String::from("moqui book 1\n");
        for leaf in &spine {
            let line = leaf.member.map_or_else(String::new, |at| {
                let member = &self.members[at];
                format!("{}\t{}\t{:08x}", member.path, member.entry.size, member.entry.crc)
            });
            lines.push_str(&line);
            lines.push('\n');
        }
        self.tag = digest(&lines);
        self.spine = spine;
        Ok(())
    }

    fn find_cover(&self) -> Option<usize> {
        let by_id = self.by_id();
        let is_picture = |at: &usize| self.members[*at].kind.is_picture() && !self.members[*at].locked;
        let of_property = self.package.items.iter().find_map(|item| {
            let is_it = item.properties.iter().any(|property| property == "cover-image");
            by_id.get(item.id.as_str()).copied().filter(|_| is_it)
        });
        let of_meta = || {
            let said = self.package.cover.as_deref()?;
            let of_path = || {
                let path = located(&self.package_path, said, |path| self.at(path).is_some())?;
                self.at(&path)
            };
            by_id.get(said).copied().or_else(of_path)
        };
        let of_name = || {
            [
                "cover-image",
                "coverimage",
                "cover_image",
                "cover",
                "cover.jpg",
                "cover.jpeg",
                "cover.png",
            ]
            .iter()
            .find_map(|name| by_id.get(name).copied().filter(is_picture))
        };
        of_property
            .filter(is_picture)
            .or_else(|| of_meta().filter(is_picture))
            .or_else(of_name)
    }

    #[cfg(any(test, feature = "image"))]
    pub(super) fn cover_member(&self) -> Option<&Member> {
        Some(&self.members[self.cover?])
    }

    fn at(&self, path: &str) -> Option<usize> {
        self.members.iter().position(|member| member.path == path)
    }

    fn read_contents(&mut self, text: Reader<'_>, limits: &Limits) -> Result<(), Fault> {
        let by_id = self.by_id();
        let nav = self
            .package
            .items
            .iter()
            .find(|item| item.properties.iter().any(|property| property == "nav"));
        let nav = nav.and_then(|item| by_id.get(item.id.as_str()).copied());
        let is_ncx = |member: &Member| member.media_type == "application/x-dtbncx+xml";
        let ncx = self
            .package
            .ncx
            .as_deref()
            .and_then(|id| by_id.get(id).copied())
            .or_else(|| self.members.iter().position(is_ncx));
        // the first page says the size of all where the package does not
        let first = self.spine.iter().find_map(|leaf| leaf.member);
        let first = first.filter(|_| self.fixed && self.package.viewport.is_none());
        let read = |at: Option<usize>| match text(&self.members[at?].path)? {
            Ok(bytes) => Some(Ok(bytes)),
            // the storage's fault is none of the book's
            Err(Fault::Failed(why)) => Some(Err(Fault::Failed(why))),
            Err(_) => None,
        };
        let nav_bytes = read(nav).transpose()?;
        let ncx_bytes = read(ncx).transpose()?;
        let page_bytes = read(first).transpose()?;
        let question = Ask::Contents {
            nav: nav_bytes.is_some(),
            ncx: ncx_bytes.is_some(),
            page: first.filter(|_| page_bytes.is_some()).map(|at| self.members[at].kind),
        };
        let parts: Vec<Vec<u8>> = [nav_bytes, ncx_bytes, page_bytes].into_iter().flatten().collect();
        if parts.is_empty() {
            return Ok(());
        }
        let from_nav = nav.map(|at| self.members[at].path.clone());
        let from_ncx = ncx.map(|at| self.members[at].path.clone());
        let (contents, _) = ask(question, &parts, limits.left()?)?;
        self.contents = contents;
        self.nav_path = from_nav.unwrap_or_default();
        self.ncx_path = from_ncx.unwrap_or_default();
        Ok(())
    }

    /// Read what the style sheets come to and what they take in of each other. One that is not read, of more than [`MOST_SHEETS`] or of
    /// more text than a page may have, is not given.
    fn read_sheets(&mut self, text: Reader<'_>, limits: &Limits) -> Result<(), Fault> {
        let (mut read, mut room) = (Vec::new(), limits.text_bytes);
        let sheets = self.members.iter().filter(|member| member.kind == Kind::Style);
        for member in sheets.filter(|member| !member.locked).take(MOST_SHEETS) {
            let Some(left) = room.checked_sub(member.work()) else {
                continue;
            };
            room = left;
            match text(&member.path) {
                Some(Ok(css)) => read.push((member.path.clone(), css)),
                // the storage's fault, or that of the time, is none of the book's
                Some(Err(fault @ (Fault::Failed(_) | Fault::TooMuch))) => return Err(fault),
                _ => {}
            }
        }
        let mut sheets = BTreeMap::new();
        let mut read = read.into_iter().peekable();
        while read.peek().is_some() {
            let (paths, parts): (Vec<String>, Vec<Vec<u8>>) = read.by_ref().take(SHEETS_AT_ONCE).unzip();
            let question = Ask::Sheets {
                paths: paths.clone(),
                members: self.kinds(),
                fixed: self.has_fixed_pages(),
            };
            match ask::<Vec<Sheet>>(question, &parts, limits.left()?) {
                Ok((found, _)) => sheets.extend(paths.into_iter().zip(found)),
                Err(Fault::Failed(why)) => return Err(Fault::Failed(why)),
                Err(_) => {}
            }
        }
        for sheet in sheets.values_mut() {
            self.looks.add(std::mem::take(&mut sheet.looks));
        }
        self.sheets = Sheets::of(&sheets);
        Ok(())
    }

    /// Whether `member` is a style sheet that was not read, and so is not given.
    pub(super) fn is_unread(&self, member: &Member) -> bool {
        member.kind == Kind::Style && !member.locked && !self.sheets.has(&member.path)
    }

    /// The layout that a page says for itself, whatever that of the book is.
    fn own_layout(leaf: &Leaf) -> Option<bool> {
        let says = |property: &str| leaf.properties.iter().any(|said| said == property);
        if says("rendition:layout-pre-paginated") {
            Some(true)
        } else {
            says("rendition:layout-reflowable").then_some(false)
        }
    }

    fn has_fixed_pages(&self) -> bool {
        let mut leaves = self.spine.iter();
        leaves.any(|leaf| Self::own_layout(leaf).unwrap_or(self.fixed))
    }

    /// Whether `member` is a page of a fixed layout, or a style sheet that may be of one.
    pub(super) fn is_fixed(&self, member: &Member) -> bool {
        if member.kind == Kind::Style {
            return self.has_fixed_pages();
        }
        let mut leaves = self.spine.iter();
        let is_this = |leaf: &&Leaf| leaf.member.is_some_and(|at| self.members[at].path == member.path);
        leaves.find(is_this).and_then(Self::own_layout).unwrap_or(self.fixed)
    }

    /// What `member` may name: [`Self::kinds`] but for the style sheets that were not read; for one of them those that it takes in.
    pub(super) fn named(&self, member: &Member) -> HashMap<String, Kind> {
        let mut kinds = self.kinds();
        let imports = self.sheets.imports(&member.path);
        kinds.retain(|path, kind| {
            *kind != Kind::Style
                || if member.kind == Kind::Style {
                    imports.contains(path)
                } else {
                    self.sheets.has(path)
                }
        });
        kinds
    }

    /// Those of `named`, the style sheets of a page in their order, that are too much for it with what they take in, and what the page
    /// comes to with the others.
    pub(super) fn over(&self, named: &[String], page: Size) -> (Vec<String>, Size) {
        self.sheets.over(named, page)
    }

    /// The member that a manifest's id or a path within the package names.
    pub(super) fn member(&self, id: &str, path: &str) -> Option<&Member> {
        let of = |member: &&Member| {
            if id.is_empty() {
                member.path == path
            } else {
                member.id == id
            }
        };
        self.members.iter().find(of)
    }

    /// What each member is, by its path: what the markup and the styles of one may name.
    pub(super) fn kinds(&self) -> HashMap<String, Kind> {
        let open = self.members.iter().filter(|member| !member.locked);
        open.map(|member| (member.path.clone(), member.kind)).collect()
    }

    /// The bytes of a member, a hidden font as it was before.
    pub(super) fn bytes(&self, source: &dyn ByteSource, member: &Member, limits: &Limits) -> Result<Vec<u8>, Fault> {
        if member.locked {
            return Err(Fault::Protected);
        }
        let most = match member.kind {
            Kind::Picture | Kind::Font => limits.file_bytes,
            _ => limits.text_bytes,
        };
        let mut bytes = archive::member(source, &member.path, &member.entry, most, limits)?;
        // some books name a font as hidden that is not
        if let Some(hidden) = member.hidden.filter(|_| type_of(&bytes).is_none()) {
            self.uncover(&mut bytes, hidden);
        }
        Ok(bytes)
    }

    /// Undo what hides a font: its first bytes were combined with a key made of the book's identifier.
    fn uncover(&self, bytes: &mut [u8], hidden: Hidden) {
        let key: Vec<u8> = match hidden {
            Hidden::Idpf => {
                let id: String = self
                    .package
                    .unique
                    .chars()
                    .filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'))
                    .collect();
                Sha1::digest(id.as_bytes()).to_vec()
            }
            Hidden::Adobe => {
                let own = std::iter::once(self.package.unique.as_str());
                let ids = own.chain(self.package.identifiers.iter().map(|id| id.value.as_str()));
                ids.filter_map(uuid).next().unwrap_or_default()
            }
        };
        let most = if hidden == Hidden::Idpf { 1040 } else { 1024 };
        for (byte, key) in bytes.iter_mut().take(most).zip(key.iter().cycle()) {
            *byte ^= key;
        }
    }

    /// The page of the spine that an address in `from` leads to, and that address.
    fn place(place: &Place, from: &str, leaves: &HashMap<&str, Option<usize>>) -> Json {
        let href = place.href.as_deref().unwrap_or_default();
        let path = located(from, href, |path| leaves.contains_key(path));
        let fragment = fragment(href);
        let mut out = json!({ "label": place.label });
        if let Some(path) = path {
            out["href"] = json!(written(&path, fragment.as_deref()));
            if let Some(leaf) = leaves.get(path.as_str()).copied().flatten() {
                out["spineIndex"] = json!(leaf);
            }
            out["path"] = json!(path);
            out["fragment"] = json!(fragment);
        }
        if let Some(kind) = &place.kind {
            out["type"] = json!(kind);
        }
        let children: Vec<Json> = place
            .children
            .iter()
            .map(|child| Self::place(child, from, leaves))
            .collect();
        out["children"] = Json::Array(children);
        out
    }

    /// The first page of the spine that each member is, by the member's place in the manifest.
    pub(super) fn first_leaves(&self) -> Vec<Option<usize>> {
        let mut first = vec![None; self.members.len()];
        for (at, leaf) in self.spine.iter().enumerate() {
            if let Some(member) = leaf.member {
                first[member].get_or_insert(at);
            }
        }
        first
    }

    /// [`Self::first_leaves`] by the members' paths.
    fn leaves(&self) -> HashMap<&str, Option<usize>> {
        let paths = self.members.iter().map(|member| member.path.as_str());
        paths.zip(self.first_leaves()).collect()
    }

    /// The path that the addresses of the contents are from.
    fn contents_path(&self) -> &str {
        if self.contents.contents_of_ncx {
            &self.ncx_path
        } else {
            &self.nav_path
        }
    }

    /// The label in the contents for each page of the spine: that of the last place that leads to it or to one before it.
    pub(super) fn labels(&self) -> Vec<Option<String>> {
        fn each<'a>(places: &'a [Place], out: &mut Vec<&'a Place>) {
            for place in places {
                out.push(place);
                each(&place.children, out);
            }
        }
        let leaves = self.leaves();
        let mut places = Vec::new();
        each(&self.contents.lists.contents, &mut places);
        let mut first: Vec<Option<&str>> = vec![None; self.spine.len()];
        for place in places {
            let path = located(
                self.contents_path(),
                place.href.as_deref().unwrap_or_default(),
                |path| leaves.contains_key(path),
            );
            if let Some(leaf) = path.and_then(|path| leaves.get(path.as_str()).copied().flatten()) {
                first[leaf].get_or_insert(&place.label);
            }
        }
        let mut last = None;
        let labels = first.into_iter().map(|label| {
            last = label.or(last);
            last.map(str::to_string)
        });
        labels.collect()
    }

    /// What `read#BookPackage` answers.
    pub(super) fn answer(&self) -> Json {
        let package = &self.package;
        let leaves = self.leaves();
        let list = |places: &[Place], from: &str| -> Vec<Json> {
            places.iter().map(|place| Self::place(place, from, &leaves)).collect()
        };
        let pages_path = if self.contents.pages_of_ncx {
            &self.ncx_path
        } else {
            &self.nav_path
        };
        let spine: Vec<Json> = self
            .spine
            .iter()
            .enumerate()
            .map(|(at, leaf)| self.leaf(at, leaf))
            .collect();
        let landmarks = if self.contents.lists.landmarks.is_empty() {
            let guide = package.guide.iter().map(|(kind, label, href)| Place {
                label: label.clone(),
                href: Some(href.clone()),
                kind: Some(kind.clone()),
                children: Vec::new(),
            });
            guide
                .map(|place| Self::place(&place, &self.package_path, &leaves))
                .collect()
        } else {
            list(&self.contents.lists.landmarks, &self.nav_path)
        };
        let size = package.viewport.or(self.contents.size).filter(|_| self.fixed);
        let isbn = package
            .identifiers
            .iter()
            .find(|id| id.scheme.as_deref() == Some("isbn"));
        json!({
            "version": package.version,
            "title": package.title,
            "subtitle": package.subtitle,
            "sortTitle": package.sort_title,
            "creatorList": package.people,
            "language": package.languages.first(),
            "languageList": package.languages,
            "publisher": package.publisher,
            "publishedDate": package.published,
            "identifierList": package.identifiers,
            "isbn": isbn.map(|id| &id.value),
            "description": package.description,
            "subjectList": package.subjects,
            "seriesName": package.series,
            "seriesPosition": package.series_position,
            "coverMemberId": self.cover.map(|at| &self.members[at].id),
            "coverPath": self.cover.map(|at| &self.members[at].path),
            "layout": if self.fixed { "fixed" } else { "reflowable" },
            "viewportWidth": size.map(|(width, _)| width),
            "viewportHeight": size.map(|(_, height)| height),
            "spread": package.spread,
            "orientation": package.orientation,
            "flow": package.flow,
            "direction": package.direction,
            "spineList": spine,
            "contentsList": list(&self.contents.lists.contents, self.contents_path()),
            "pageList": list(&self.contents.lists.pages, pages_path),
            "landmarkList": landmarks,
            "memberCount": self.files,
            "structureTag": self.tag,
        })
    }

    fn leaf(&self, at: usize, leaf: &Leaf) -> Json {
        let says = |property: &str| leaf.properties.iter().any(|said| said == property);
        let member = leaf.member.map(|at| &self.members[at]);
        let layout = Self::own_layout(leaf).map(|is_fixed| if is_fixed { "fixed" } else { "reflowable" });
        let side = ["left", "right", "center"]
            .into_iter()
            .find(|side| says(&format!("page-spread-{side}")) || says(&format!("rendition:page-spread-{side}")));
        json!({
            "spineIndex": at,
            "memberId": member.map(|member| &member.id),
            "path": member.map(|member| &member.path),
            "href": member.map(|member| written(&member.path, None)),
            "size": member.map(|member| member.entry.size),
            "linear": leaf.linear,
            "layout": layout,
            "pageSpread": side,
            "propertyList": leaf.properties,
            "mediaOverlay": leaf.overlay,
            "cfi": leaf.step,
        })
    }
}

/// 40 hex digits of the SHA-256 of `text`.
pub(super) fn digest(text: &str) -> String {
    let hash = Sha256::digest(text);
    hash.iter().take(20).map(|byte| format!("{byte:02x}")).collect()
}

/// The bytes of a UUID, with or without what says that it is one.
fn uuid(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    let digits: String = text.rsplit(':').next()?.chars().filter(|c| *c != '-').collect();
    if digits.len() != 32 || !digits.is_ascii() {
        return None;
    }
    (0..16)
        .map(|at| u8::from_str_radix(&digits[2 * at..2 * at + 2], 16).ok())
        .collect()
}

impl Member {
    /// The bytes that reading it goes through.
    pub(super) fn work(&self) -> u64 {
        self.entry.work()
    }
}
