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
    Reader, XmlVersion,
};
use std::collections::{HashMap, HashSet};

type Attrs = HashMap<String, String>;

/// Parse each start tag's attributes only once. Stop a pathologically wide start tag
/// before XML duplicate checks become quadratic.
fn attrs(tag: &BytesStart<'_>) -> Result<Attrs> {
    let mut out = Attrs::new();
    for (i, a) in tag.attributes().enumerate() {
        if i >= 128 {
            return Err("limit");
        }
        let a = a.map_err(|_| "malformed")?;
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

/// Read a manifest or a relationship file, in file order.
fn tags(data: &[u8], doc: &Document, mut visit: impl FnMut(&str, &Attrs) -> Result) -> Result {
    let mut reader = xml(data)?;
    let mut depth = 0usize;
    loop {
        doc.check()?;
        match reader.read_event().map_err(|_| "malformed")? {
            Event::Start(tag) => {
                depth += 1;
                if depth > 128 {
                    return Err("limit");
                }
                visit(tag.local_name().as_ref(), &attrs(&tag)?)?;
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or("malformed")?,
            Event::DocType(_) => return Err("malformed"),
            Event::Eof => return if depth == 0 { Ok(()) } else { Err("malformed") },
            _ => {}
        }
    }
}

fn resolve(base: &str, path: &str) -> Result<String> {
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

fn relationships(zip: &mut Package<'_>, source: &str, kind: &str, doc: &Document) -> Result<HashMap<String, String>> {
    let name = source
        .rsplit_once('/')
        .map(|(dir, file)| format!("{dir}/_rels/{file}.rels"))
        .ok_or("malformed")?;
    let mut rels = HashMap::new();
    if zip.index_for_name(&name).is_none() {
        return Ok(rels);
    }
    tags(&part(zip, &name, doc)?, doc, |tag, a| {
        if tag == "Relationship"
            && a.get("Type").is_some_and(|v| v.rsplit('/').next() == Some(kind))
            && !a.get("TargetMode").is_some_and(|v| v.eq_ignore_ascii_case("external"))
        {
            let id = a.get("Id").ok_or("malformed")?;
            let path = resolve(source, a.get("Target").ok_or("malformed")?)?;
            if rels.insert(id.clone(), path).is_some() {
                return Err("malformed");
            }
        }
        if rels.len() > super::MEMBERS {
            return Err("limit");
        }
        Ok(())
    })?;
    Ok(rels)
}

fn ordered(zip: &mut Package<'_>, epub: bool, doc: &mut Document) -> Result<Vec<Option<String>>> {
    let mut paths = HashMap::new();
    let mut refs = Vec::new();
    let mut file = "ppt/presentation.xml".to_owned();
    if epub {
        if zip.index_for_name("META-INF/encryption.xml").is_some() {
            return Err("encrypted");
        }
        let mut root = None;
        tags(&part(zip, "META-INF/container.xml", doc)?, doc, |tag, a| {
            if tag == "rootfile" && root.is_none() {
                root = a.get("full-path").cloned()
            }
            Ok(())
        })?;
        file = root.filter(|n| safe(n)).ok_or("malformed")?;
    } else {
        paths = relationships(zip, &file, "slide", doc)?;
    }
    tags(&part(zip, &file, doc)?, doc, |tag, a| {
        match tag {
            "item"
                if epub
                    && a.get("media-type")
                        .is_some_and(|ty| matches!(ty.as_str(), "application/xhtml+xml" | "text/html")) =>
            {
                let target = resolve(&file, a.get("href").ok_or("malformed")?)?;
                if paths.insert(a.get("id").ok_or("malformed")?.clone(), target).is_some() {
                    return Err("malformed");
                }
            }
            "itemref" if epub => refs.push(a.get("idref").cloned().ok_or("malformed")?),
            "sldId" if !epub => refs.push(a.get("r:id").cloned().ok_or("malformed")?),
            _ => {}
        }
        if paths.len() > super::MEMBERS || refs.len() > super::MEMBERS {
            return Err("limit");
        }
        Ok(())
    })?;
    if refs.is_empty() {
        return Err("malformed");
    }
    Ok(refs.iter().map(|id| paths.get(id).cloned()).collect())
}

pub(super) fn read(ext: &str, data: &[u8], range: &Value, doc: &mut Document) -> Result {
    let mut zip = archive::open(data, doc)?;
    let mut stream = Text::new(ext, range);
    if matches!(ext, "docx" | "odt" | "odp") {
        let name = if ext == "docx" {
            "word/document.xml"
        } else {
            "content.xml"
        };
        if ext != "docx" && zip.index_for_name("META-INF/manifest.xml").is_some() {
            tags(&part(&mut zip, "META-INF/manifest.xml", doc)?, doc, |name, _| {
                if name == "encryption-data" {
                    Err("encrypted")
                } else {
                    Ok(())
                }
            })?;
        }
        stream.emit(&part(&mut zip, name, doc)?, doc)?;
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
fn hidden_element(kind: &str, name: &str, attributes: &Attrs) -> bool {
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
                || value("style")
                    .split(';')
                    .filter_map(|p| p.split_once(':'))
                    .any(|(key, value)| {
                        let key = key.trim();
                        let value = value.split('!').next().unwrap_or_default().trim();
                        (key.eq_ignore_ascii_case("display") && value.eq_ignore_ascii_case("none"))
                            || (key.eq_ignore_ascii_case("visibility") && value.eq_ignore_ascii_case("hidden"))
                    })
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
        loop {
            doc.check()?;
            match xml.read_event().map_err(|_| "malformed")? {
                Event::Start(tag) => {
                    depth += 1;
                    if depth > 128 {
                        return Err("limit");
                    }
                    if skip > 0 {
                        continue;
                    }
                    let local = tag.local_name();
                    let tag_name = local.as_ref();
                    let a = attrs(&tag)?;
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
                            || a.get("presentation:visibility").is_some_and(|v| v == "hidden");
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
                        "s" if !office => text.push(' '),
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
                        text.push_str(quick_xml::escape::resolve_xml_entity(&r).ok_or("malformed")?)
                    }
                }
                Event::DocType(_) => return Err("malformed"),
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
