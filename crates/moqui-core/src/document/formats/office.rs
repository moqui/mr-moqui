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

//! Ordered XML package readers for office files and EPUB (plans/archive/Document-Reading.md).
//! Only internal package relationships are ever resolved. Text is issued a paragraph at a time.

use super::{
    archive::{self, part, safe, Package},
    json, Document, Result, Value,
};
use quick_xml::{
    events::{BytesStart, Event},
    name::QName,
    Reader, XmlVersion,
};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

pub(super) type Attrs = HashMap<String, String>;

/// The most spaces that one counted run of an OpenDocument text is read as.
pub(super) const MOST_SPACES: usize = 1_000;

/// Whose XML a part is. A document type is only ever named: nothing is fetched for it, and none may declare anything.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    /// An Office part names no document type, and has XML's own five entities.
    Office,
    /// A part of a book may name the XHTML, OPF or NCX one before its root, and use the entities HTML names.
    Book,
}

impl Dialect {
    fn of(kind: &str) -> Self {
        if kind == "epub" {
            Self::Book
        } else {
            Self::Office
        }
    }

    /// Refuse a document type where there may be none, and any that has a subset of its own.
    fn check_type(self, named: &str, before_root: bool) -> Result {
        if self == Self::Book && before_root && !named.contains('[') {
            Ok(())
        } else {
            Err("malformed")
        }
    }

    /// What a tag is called without its prefix. OpenDocument has some names twice, one a drawing's and one a field's in the
    /// text: `svg:title` and `text:title`, `draw:measure` and `text:measure`. Of these one keeps its prefix.
    fn name(self, tag: QName<'_>) -> &str {
        match tag.into_inner() {
            name @ ("svg:title" | "svg:desc" | "text:measure") if self == Self::Office => name,
            _ => tag.local_name().into_inner(),
        }
    }

    fn entity(self, name: &str) -> Option<Cow<'static, str>> {
        if let Some(text) = quick_xml::escape::resolve_xml_entity(name) {
            return Some(Cow::Borrowed(text));
        }
        if self == Self::Office {
            return None;
        }
        // a name without its `;` is there too, and one that only begins others is there with no character
        let &(first, second) = html5ever::data::NAMED_ENTITIES.get(&format!("{name};"))?;
        let text: String = [first, second]
            .into_iter()
            .filter(|code| *code != 0)
            .filter_map(char::from_u32)
            .collect();
        (!text.is_empty()).then_some(Cow::Owned(text))
    }

    /// An attribute's value with the names only HTML knows written as numbers, which XML knows.
    fn by_number<'a>(self, value: &'a str) -> Cow<'a, str> {
        if self == Self::Office || !value.contains('&') {
            return Cow::Borrowed(value);
        }
        let mut out = String::with_capacity(value.len());
        let mut parts = value.split('&');
        out.push_str(parts.next().unwrap_or_default());
        for part in parts {
            out.push('&');
            let named = part.split_once(';').and_then(|(name, rest)| {
                let known = !name.starts_with('#') && quick_xml::escape::resolve_xml_entity(name).is_none();
                known.then(|| self.entity(name)).flatten().map(|text| (text, rest))
            });
            let Some((text, rest)) = named else {
                out.push_str(part);
                continue;
            };
            out.pop();
            for c in text.chars() {
                out.push_str(&format!("&#{};", u32::from(c)));
            }
            out.push_str(rest);
        }
        Cow::Owned(out)
    }
}

/// Parse each start tag's attributes only once. Stop a pathologically wide start tag
/// before XML duplicate checks become quadratic.
fn attrs(tag: &BytesStart<'_>, dialect: Dialect) -> Result<Attrs> {
    let mut out = Attrs::new();
    for (i, a) in tag.attributes().enumerate() {
        if i >= 128 {
            return Err("limit");
        }
        let mut a = a.map_err(|_| "malformed")?;
        if let Cow::Owned(value) = dialect.by_number(&a.value) {
            a.value = Cow::Owned(value);
        }
        let value = a.normalized_value(XmlVersion::Implicit1_0).map_err(|_| "malformed")?;
        out.insert(a.key.as_ref().to_owned(), value.into_owned());
    }
    Ok(out)
}

fn xml(bytes: &[u8]) -> Result<Reader<&[u8]>> {
    let text = std::str::from_utf8(bytes).map_err(|_| "malformed")?;
    let mut xml = Reader::from_str(text);
    xml.config_mut().expand_empty_elements = true;
    Ok(xml)
}

/// What a part has, in its order.
pub(super) enum Item<'a> {
    Start(&'a str, &'a Attrs),
    /// Words, or a part of them.
    Text(&'a str),
    End(&'a str),
}

/// Read a manifest or a relationship file, in file order.
fn tags(data: &[u8], dialect: Dialect, doc: &Document, mut visit: impl FnMut(&str, &Attrs) -> Result) -> Result {
    walk(data, dialect, doc, |item| match item {
        Item::Start(name, attributes) => visit(name, attributes),
        _ => Ok(()),
    })
}

/// Read a part item by item. Each tag's attributes are read, wanted or not.
pub(super) fn walk(data: &[u8], dialect: Dialect, doc: &Document, mut visit: impl FnMut(Item<'_>) -> Result) -> Result {
    let mut reader = xml(data)?;
    let mut depth = 0usize;
    let mut root = false;
    loop {
        doc.check()?;
        match reader.read_event().map_err(|_| "malformed")? {
            Event::Start(tag) => {
                root = true;
                depth += 1;
                if depth > 128 {
                    return Err("limit");
                }
                visit(Item::Start(dialect.name(tag.name()), &attrs(&tag, dialect)?))?;
            }
            Event::End(tag) => {
                depth = depth.checked_sub(1).ok_or("malformed")?;
                visit(Item::End(dialect.name(tag.name())))?;
            }
            Event::Text(text) => visit(Item::Text(&text))?,
            Event::CData(text) => visit(Item::Text(&text))?,
            Event::GeneralRef(name) => {
                if let Ok(Some(c)) = name.resolve_char_ref() {
                    visit(Item::Text(c.encode_utf8(&mut [0; 4])))?;
                } else if let Some(text) = dialect.entity(&name) {
                    visit(Item::Text(&text))?;
                }
            }
            Event::DocType(named) => dialect.check_type(&named, !root)?,
            Event::Eof => return if depth == 0 { Ok(()) } else { Err("malformed") },
            _ => {}
        }
    }
}

pub(super) fn resolve(base: &str, path: &str) -> Result<String> {
    let mut fields: Vec<_> = base.split('/').collect();
    fields.pop();
    if path.starts_with('/') {
        fields.clear()
    }
    for item in path.strip_prefix('/').unwrap_or(path).split('/') {
        match item {
            "." => {}
            ".." => {
                fields.pop().ok_or("malformed")?;
            }
            s => fields.push(s),
        }
    }
    let name = fields.join("/");
    if !safe(&name) {
        return Err("malformed");
    }
    Ok(name)
}

/// What a part names as its own by an id.
pub(super) struct Relation {
    pub id: String,
    /// The last word of its type, as `image`.
    pub kind: String,
    /// As it is written: see [`Relation::part`].
    pub target: String,
    pub external: bool,
}

impl Relation {
    /// The part it leads to from the part `source`.
    pub fn part(&self, source: &str) -> Result<String> {
        if self.external {
            return Err("malformed");
        }
        resolve(source, &self.target)
    }
}

/// All that the part `source` names, in file order; with an empty name what the package itself does.
pub(super) fn relations(zip: &mut Package<'_>, source: &str, doc: &Document) -> Result<Vec<Relation>> {
    let (dir, file) = source
        .rsplit_once('/')
        .map_or((String::new(), source), |(dir, file)| (format!("{dir}/"), file));
    let name = format!("{dir}_rels/{file}.rels");
    let mut found = Vec::new();
    if zip.index_for_name(&name).is_none() {
        return Ok(found);
    }
    tags(&part(zip, &name, doc)?, Dialect::Office, doc, |tag, a| {
        if tag != "Relationship" {
            return Ok(());
        }
        if let (Some(id), Some(kind), Some(target)) = (a.get("Id"), a.get("Type"), a.get("Target")) {
            found.push(Relation {
                id: id.clone(),
                kind: kind.rsplit('/').next().unwrap_or_default().to_string(),
                target: target.clone(),
                external: a
                    .get("TargetMode")
                    .is_some_and(|mode| mode.eq_ignore_ascii_case("external")),
            });
        }
        Ok(())
    })?;
    Ok(found)
}

fn relationships(zip: &mut Package<'_>, source: &str, kind: &str, doc: &Document) -> Result<HashMap<String, String>> {
    let mut rels = HashMap::new();
    for relation in relations(zip, source, doc)? {
        if relation.kind != kind || relation.external {
            continue;
        }
        let path = relation.part(source)?;
        if rels.insert(relation.id, path).is_some() {
            return Err("malformed");
        }
        if rels.len() > super::MEMBERS {
            return Err("limit");
        }
    }
    Ok(rels)
}

/// The part an Office file begins with, which the package names; `usual` where it does not.
pub(super) fn main_part(zip: &mut Package<'_>, usual: &str, doc: &Document) -> Result<String> {
    let found = match relations(zip, "", doc) {
        Err("malformed") => Vec::new(),
        found => found?,
    };
    let named = found
        .iter()
        .find(|relation| relation.kind == "officeDocument")
        .and_then(|relation| relation.part("").ok())
        .filter(|name| zip.index_for_name(name).is_some());
    Ok(named.unwrap_or_else(|| usual.to_string()))
}

/// Whether a book's list of encrypted parts names more than fonts: the EPUB container format and Adobe's tools each have
/// a way to only obscure one, which protects no text.
pub(super) fn is_protected(zip: &mut Package<'_>, doc: &Document) -> Result<bool> {
    const LIST: &str = "META-INF/encryption.xml";
    const OBSCURED: [&str; 2] = ["http://www.idpf.org/2008/embedding", "http://ns.adobe.com/pdf/enc#RC"];
    if zip.index_for_name(LIST).is_none() {
        return Ok(false);
    }
    let (mut parts, mut obscured, mut other) = (0usize, 0usize, false);
    tags(&part(zip, LIST, doc)?, Dialect::Book, doc, |tag, a| {
        match tag {
            "EncryptedData" => parts += 1,
            "EncryptedKey" => other = true,
            "EncryptionMethod" => match a.get("Algorithm") {
                Some(name) if OBSCURED.contains(&name.as_str()) => obscured += 1,
                _ => other = true,
            },
            _ => {}
        }
        Ok(())
    })?;
    Ok(other || parts != obscured)
}

/// The parts of a book or a presentation in their order; none for one that is not in the file.
pub(super) fn ordered(zip: &mut Package<'_>, epub: bool, doc: &Document) -> Result<Vec<Option<String>>> {
    if epub {
        return Ok(super::markup::epub::Book::of(zip, doc)?.chapters);
    }
    let file = main_part(zip, "ppt/presentation.xml", doc)?;
    let paths = relationships(zip, &file, "slide", doc)?;
    let mut refs = Vec::new();
    tags(&part(zip, &file, doc)?, Dialect::Office, doc, |tag, a| {
        if tag == "sldId" {
            refs.push(a.get("r:id").cloned().ok_or("malformed")?);
        }
        if refs.len() > super::MEMBERS {
            return Err("limit");
        }
        Ok(())
    })?;
    if refs.is_empty() {
        return Err("malformed");
    }
    Ok(refs.iter().map(|id| paths.get(id).cloned()).collect())
}

/// Refuse an OpenDocument file whose list of parts says that they are encrypted.
pub(super) fn check_manifest(zip: &mut Package<'_>, doc: &Document) -> Result {
    const LIST: &str = "META-INF/manifest.xml";
    if zip.index_for_name(LIST).is_none() {
        return Ok(());
    }
    tags(&part(zip, LIST, doc)?, Dialect::Office, doc, |name, _| {
        if name == "encryption-data" {
            Err("encrypted")
        } else {
            Ok(())
        }
    })
}

pub(super) fn read(ext: &str, data: &[u8], range: &Value, doc: &mut Document) -> Result {
    let mut zip = archive::open(data, doc)?;
    let mut stream = Text::new(ext, range);
    if matches!(ext, "docx" | "odt" | "odp") {
        let name = if ext == "docx" {
            main_part(&mut zip, "word/document.xml", doc)?
        } else {
            "content.xml".to_string()
        };
        if ext != "docx" {
            check_manifest(&mut zip, doc)?;
        }
        stream.emit(&part(&mut zip, &name, doc)?, doc)?;
        if doc.info && ext != "odp" {
            doc.outline
                .insert(0, json!({"paragraphs":stream.paragraph,"tables":stream.table}));
        }
        if ext == "docx"
            && zip.file_names_raw().any(|n| {
                [
                    b"word/header".as_slice(),
                    b"word/footer",
                    b"word/footnotes",
                    b"word/endnotes",
                ]
                .iter()
                .any(|p| n.starts_with(p))
            })
        {
            doc.warn("Headers, footers and note parts were omitted");
        }
        return Ok(());
    }
    let epub = ext == "epub";
    let mut seen = HashSet::new();
    for (ordinal, path) in ordered(&mut zip, epub, doc)?.into_iter().enumerate() {
        doc.check()?;
        let number = ordinal + 1;
        let Some(path) = path else {
            doc.warn(&format!("Part {number} has no internal text relationship"));
            continue;
        };
        if !seen.insert(path.clone()) {
            return Err("malformed");
        }
        if epub {
            stream.section = number;
            doc.outline
                .push(json!({"section":format!("s{number}"),"chapter":number}));
        } else {
            stream.slide = number;
        }
        stream.notes = false;
        let result = part(&mut zip, &path, doc).and_then(|p| stream.emit(&p, doc));
        match result {
            Ok(false) => break,
            Err("malformed") => {
                doc.warn(&format!("Part {number} could not be read"));
                continue;
            }
            Err(reason) => return Err(reason),
            Ok(true) => {}
        }
        if !epub && (!stream.hidden || stream.include_hidden) {
            for note in relationships(&mut zip, &path, "notesSlide", doc)?.into_values() {
                if !stream.include_notes {
                    doc.warn("Speaker notes omitted");
                    break;
                }
                if !seen.insert(note.clone()) {
                    return Err("malformed");
                }
                stream.notes = true;
                if !stream.emit(&part(&mut zip, &note, doc)?, doc)? {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

// Direct visibility markers only. Layout and external style sheets are never evaluated.
pub(super) fn hidden_element(kind: &str, name: &str, attributes: &Attrs) -> bool {
    let value = |key: &str| attributes.get(key).map(String::as_str).unwrap_or_default();
    match kind {
        "odt" | "odp" => {
            matches!(name, "hidden-text" | "hidden-paragraph")
                || matches!(value("text:display"), "none" | "false")
                || matches!(value("table:visibility"), "collapse" | "filter")
                || matches!(value("draw:display"), "none" | "printer")
                || (name != "page" && value("presentation:visibility") == "hidden")
        }
        "epub" => {
            attributes.contains_key("hidden")
                || value("aria-hidden") == "true"
                || moqui_lib::html_md::is_hidden_style(value("style"))
        }
        _ => false,
    }
}

struct Text<'a> {
    kind: &'a str,
    include_notes: bool,
    include_hidden: bool,
    notes: bool,
    hidden: bool,
    section: usize,
    headings: Vec<(u8, String)>,
    slide: usize,
    paragraph: usize,
    table: usize,
    row: usize,
    cell: usize,
    /// The styles of hidden slides, and that which is read.
    hidden_styles: HashSet<String>,
    page_style: Option<String>,
}

impl<'a> Text<'a> {
    fn new(kind: &'a str, range: &Value) -> Self {
        Self {
            kind,
            include_notes: range["includeNotes"] == true,
            include_hidden: range["includeHidden"] == true,
            notes: false,
            hidden: false,
            section: 0,
            headings: Vec::new(),
            slide: 0,
            paragraph: 0,
            table: 0,
            row: 0,
            cell: 0,
            hidden_styles: HashSet::new(),
            page_style: None,
        }
    }

    fn paragraph(&mut self, doc: &mut Document, text: &str, heading: Option<u8>) -> bool {
        if text.trim().is_empty() {
            return true;
        }
        if let Some(level) = heading.filter(|_| self.slide == 0 && self.kind != "epub") {
            self.section += 1;
            self.headings.retain(|(prior, _)| *prior < level);
            let id = format!("s{}", self.section);
            self.headings.push((level, id.clone()));
            if doc.outline.len() < super::MEMBERS {
                let path: Vec<_> = self.headings.iter().map(|(_, id)| id).collect();
                doc.outline.push(json!({"section":id, "path":path, "title":text.chars().take(160).collect::<String>(),"paragraph":self.paragraph+1}));
            } else {
                doc.warn("Further heading titles omitted");
            }
        }
        self.paragraph += 1;
        let p = self.paragraph;
        let mut at = json!({"paragraphs":[p,p]});
        if self.section > 0 {
            at["section"] = json!(format!("s{}", self.section))
        }
        if self.slide > 0 {
            at["slides"] = json!([self.slide, self.slide])
        }
        if self.notes {
            at["notes"] = json!(true)
        }
        if self.hidden {
            at["hidden"] = json!(true)
        }
        if self.cell > 0 {
            at["table"] = json!(self.table);
            at["row"] = json!(self.row);
            at["cell"] = json!(self.cell)
        }
        doc.info || doc.text(at, text)
    }

    fn emit(&mut self, bytes: &[u8], doc: &mut Document) -> Result<bool> {
        let mut xml = xml(bytes)?;
        let mut depth = 0usize;
        let mut skip = 0;
        // Visibility for a Word run or PowerPoint shape is carried by a descendant
        // in its properties, preceding the text. Skip the enclosing run or shape.
        let mut containers = Vec::new();
        let mut heading = None;
        let mut text = String::new();
        let mut capture = 0;
        let mut root = false;
        if !self.notes {
            self.hidden = false;
        }
        self.cell = 0;
        let office = matches!(self.kind, "docx" | "pptx");
        let dialect = Dialect::of(self.kind);
        loop {
            doc.check()?;
            match xml.read_event().map_err(|_| "malformed")? {
                Event::Start(tag) => {
                    depth += 1;
                    if depth > 128 {
                        return Err("limit");
                    }
                    let local = tag.local_name();
                    let tag_name = local.as_ref();
                    // LibreOffice says in the style of a slide that it is hidden
                    if self.kind == "odp" && matches!(tag_name, "style" | "drawing-page-properties") {
                        let a = attrs(&tag, dialect)?;
                        if tag_name == "style" {
                            self.page_style = a.get("style:name").cloned();
                        } else if a.get("presentation:visibility").is_some_and(|v| v == "hidden") {
                            self.hidden_styles.extend(self.page_style.take());
                        }
                    }
                    if skip > 0 {
                        continue;
                    }
                    let a = attrs(&tag, dialect)?;
                    if depth == 1 {
                        if root {
                            return Err("malformed");
                        }
                        root = true;
                        let expected = match self.kind {
                            "pptx" if self.notes => "notes",
                            "pptx" => "sld",
                            "docx" => "document",
                            "epub" => "html",
                            _ => "document-content",
                        };
                        if tag_name != expected {
                            return Err("malformed");
                        }
                    }
                    if (matches!(self.kind, "odt" | "odp") && matches!(tag_name, "p" | "h"))
                        || (self.kind == "docx" && tag_name == "r")
                        || (self.kind == "pptx" && matches!(tag_name, "sp" | "grpSp" | "graphicFrame" | "cxnSp"))
                    {
                        containers.push(depth);
                    }
                    if let Some(&enclosing) = containers.last() {
                        let hidden_run = self.kind == "docx"
                            && matches!(tag_name, "vanish" | "webHidden" | "specVanish")
                            && !a
                                .get("w:val")
                                .is_some_and(|v| matches!(v.as_str(), "0" | "off" | "false"));
                        let hidden_shape = self.kind == "pptx"
                            && tag_name == "cNvPr"
                            && a.get("hidden")
                                .is_some_and(|v| matches!(v.as_str(), "1" | "on" | "true"));
                        let hidden_paragraph = matches!(self.kind, "odt" | "odp") && tag_name == "hidden-paragraph";
                        if hidden_paragraph {
                            text.clear();
                            heading = None;
                        }
                        if hidden_run || hidden_shape || hidden_paragraph {
                            skip = enclosing;
                            doc.warn("Hidden content omitted");
                            continue;
                        }
                    }
                    // where a paragraph's tabs stop, not a tab
                    if office && matches!(tag_name, "tabs" | "tabLst") {
                        skip = depth;
                        continue;
                    }
                    if hidden_element(self.kind, tag_name, &a)
                        || matches!(
                            tag_name,
                            "del"
                                | "moveFrom"
                                | "tracked-changes"
                                | "deletion"
                                | "script"
                                | "head"
                                | "style"
                                | "annotation"
                                | "binary-data"
                                | "image"
                                | "img"
                                | "pic"
                                | "chart"
                                | "blip"
                                | "object"
                                | "iframe"
                                | "fallback"
                                | "Fallback"
                        )
                    {
                        skip = depth;
                        doc.warn("Non-body content omitted");
                        continue;
                    }
                    if (tag_name == "sld" && self.kind == "pptx" && depth == 1)
                        || (tag_name == "page" && self.kind == "odp")
                    {
                        if self.kind == "odp" {
                            self.slide += 1
                        }
                        if self.slide > super::MEMBERS {
                            return Err("limit");
                        }
                        self.hidden = a
                            .get("show")
                            .is_some_and(|s| matches!(s.as_str(), "0" | "false" | "off"))
                            || a.get("presentation:visibility").is_some_and(|v| v == "hidden")
                            || a.get("draw:style-name")
                                .is_some_and(|name| self.hidden_styles.contains(name));
                        if self.hidden && !self.include_hidden {
                            skip = depth;
                            doc.warn(&format!("Hidden slide {} omitted", self.slide));
                            continue;
                        }
                        doc.outline.push(json!({"slide":self.slide,"hidden":self.hidden}));
                    }
                    match tag_name {
                        "notes" if self.kind == "odp" => {
                            if self.include_notes {
                                self.notes = true
                            } else {
                                skip = depth;
                                doc.warn("Speaker notes omitted")
                            }
                        }
                        "pStyle" => {
                            heading = a
                                .get("w:val")
                                .and_then(|v| v.strip_prefix("Heading"))
                                .map(|level| level.trim().parse::<u8>().unwrap_or(1).clamp(1, 10))
                        }
                        "h" => {
                            heading = Some(
                                a.get("text:outline-level")
                                    .and_then(|level| level.parse::<u8>().ok())
                                    .unwrap_or(1)
                                    .clamp(1, 10),
                            )
                        }
                        "tbl" | "table" => {
                            self.table += 1;
                            self.row = 0;
                        }
                        "tr" | "table-row" => {
                            self.row += 1;
                            self.cell = 0;
                        }
                        "tc" | "table-cell" => self.cell += 1,
                        "t" if office => capture = depth,
                        "body" if !office => capture = depth,
                        "tab" => text.push('\t'),
                        "br" | "line-break" => text.push('\n'),
                        "s" if matches!(self.kind, "odt" | "odp") => {
                            // the count is the file's own word: it makes no text of a size nobody typed
                            let count = a.get("text:c").and_then(|n| n.parse::<usize>().ok()).unwrap_or(1);
                            let room = super::super::MAX_CHARS.saturating_sub(text.len());
                            text.extend(std::iter::repeat_n(' ', count.min(MOST_SPACES).min(room)));
                        }
                        _ => {}
                    }
                }
                Event::End(end) => {
                    let local = end.local_name();
                    let tag = local.as_ref();
                    if skip == 0 {
                        if matches!(
                            tag,
                            "p" | "h" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "td" | "div" | "body" | "page"
                        ) {
                            if !self.paragraph(doc, &text, heading) {
                                return Ok(false);
                            }
                            text.clear();
                            heading = None;
                        }
                        if matches!(tag, "table" | "tbl" | "tr" | "table-row") {
                            self.cell = 0
                        }
                        if tag == "notes" {
                            self.notes = false
                        }
                        if depth == capture {
                            capture = 0
                        }
                    }
                    if containers.last() == Some(&depth) {
                        containers.pop();
                    }
                    if depth == skip {
                        skip = 0
                    }
                    depth = depth.checked_sub(1).ok_or("malformed")?;
                }
                Event::Text(t) if skip == 0 && capture != 0 => text.push_str(&t),
                Event::CData(t) if skip == 0 && capture != 0 => text.push_str(&t),
                Event::GeneralRef(r) if skip == 0 && capture != 0 => {
                    if let Some(c) = r.resolve_char_ref().map_err(|_| "malformed")? {
                        text.push(c)
                    } else {
                        text.push_str(&dialect.entity(&r).ok_or("malformed")?)
                    }
                }
                Event::DocType(named) => dialect.check_type(&named, !root)?,
                Event::Eof => return if depth == 0 && root { Ok(true) } else { Err("malformed") },
                _ => {}
            }
        }
    }
}

#[cfg(feature = "xlsx")]
pub(super) fn missing_values(data: &[u8], doc: &Document) -> Result<bool> {
    let mut reader = xml(data)?;
    let (mut formula, mut value, mut in_value) = (false, false, false);
    loop {
        doc.check()?;
        match reader.read_event().map_err(|_| "malformed")? {
            Event::Start(tag) => match tag.local_name().as_ref() {
                "c" => {
                    formula = false;
                    value = false;
                }
                "f" => formula = true,
                "v" => in_value = true,
                _ => {}
            },
            Event::Text(t) if in_value && !t.is_empty() => value = true,
            Event::End(tag) => match tag.local_name().as_ref() {
                "v" => in_value = false,
                "c" if formula && !value => return Ok(true),
                _ => {}
            },
            Event::DocType(_) => return Err("malformed"),
            Event::Eof => return Ok(false),
            _ => {}
        }
    }
}
