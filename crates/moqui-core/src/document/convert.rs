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

//! `convert#Document` (DocumentServices.xml has the contract): a file as the Markdown of one page, or a book's of a page for
//! each chapter, with its pictures (plans/File-Opening.md). The formats are in [`markup`]; here are the service, the process
//! of its own that all but plain text is read in, and what a person is told.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_helper::process::apart::Frames;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value, ValueMap};
use serde_json::{json, Value as Json};

use super::formats::markup::{self, Converted, Notes, Picture, Section};
use super::{away, max_bytes, readers, setting, Document, Permit, Result};
use crate::apart;
use crate::context::ExecutionContext;
use crate::entity::EntityFacade;
use crate::resource::source::{read_all, ByteSource, MemorySource};
use crate::script::host::{upload::stream_value, StreamBytes};
use crate::web::multipart::UploadedFile;

type Map = BTreeMap<String, Value>;

/// The work's name.
pub(crate) const APART: &str = "document-markdown";

/// What is told of each note, with `${count}`.
const NOTES: [(&str, &str); 20] = [
    (
        markup::PICTURES_MISSING,
        "Pictures left out, as they are not in the file: ${count}",
    ),
    (
        markup::PICTURES_REFUSED,
        "Pictures left out, as a page cannot hold their kind: ${count}",
    ),
    (
        markup::PICTURES_BEYOND,
        "Pictures left out, as they are too many or too large: ${count}",
    ),
    (
        markup::PICTURES_ELSEWHERE,
        "Pictures that stay on other websites: ${count}",
    ),
    (
        markup::LINKS_AS_WORDS,
        "Links kept as words only, as they lead to no website: ${count}",
    ),
    (
        markup::PARTS_UNREAD,
        "Parts left out, as they could not be read: ${count}",
    ),
    (
        markup::CHARACTERS,
        "Some characters may be wrong, as the file does not say how it is written",
    ),
    (
        markup::CODE_PAGE,
        "Some characters may be wrong, as the file uses an old encoding that is not known here",
    ),
    (markup::ARTICLE, "Only the main article of the web page is kept"),
    (
        markup::OBJECTS,
        "Charts, diagrams and embedded objects left out: ${count}",
    ),
    (
        markup::EQUATIONS,
        "Equations kept as plain text, to be checked: ${count}",
    ),
    (
        markup::NUMBERING,
        "Lists that have plain numbers here, not their own such as 1.1 or (a): ${count}",
    ),
    (markup::HEADING_NUMBERS, "Headings kept without their numbers: ${count}"),
    (markup::SYMBOLS, "Signs of a symbol font left out: ${count}"),
    (markup::HEADERS, "Headers and footers are left out"),
    (markup::COMMENTS, "Comments left out: ${count}"),
    (
        markup::DELETED,
        "Text deleted in tracked changes is left out, and text added in them is kept",
    ),
    (markup::HIDDEN, "Hidden text is left out"),
    (markup::HIDDEN_SLIDES, "Hidden slides left out: ${count}"),
    (
        markup::SPEAKER_NOTES,
        "Slides whose speaker notes are left out: ${count}",
    ),
];
const NO_TEXT: &str = "No text was found in the file";
/// The title of what is in a book before its first chapter.
const OPENING: &str = "Opening pages";
/// What a slide without a title is called.
const SLIDE: &str = "Slide ${number}";

pub(crate) fn register(
    map: &mut BTreeMap<&'static str, crate::extension::RustServiceFn>,
) -> std::result::Result<(), String> {
    crate::rust_service!(map, convert_document)
}

pub(super) fn localized(text: &str) -> String {
    crate::l10n::localize(text).unwrap_or_else(|_| text.to_string())
}

/// What a person is told of a file that is not converted.
fn refusal(code: &str, name: &str) -> String {
    let extension = name.rsplit_once('.').map(|(_, end)| end.to_ascii_lowercase());
    localized(match code {
        "busy" => "The server is reading other files. Try again in a moment.",
        "timeout" => "The file takes too long to read.",
        "canceled" => "The reading of the file was stopped.",
        "limit" => "The file is too large, or has too much text for a page.",
        "encrypted" => "The file is protected. Save a copy without a password and use that.",
        "featureOff" => "This server does not read files of this kind.",
        "unavailable" => "The file could not be opened.",
        // as FileKinds.js says it
        "unsupportedFormat" => match extension.as_deref() {
            Some("doc") => "Save it as DOCX or ODT to read or import it here",
            Some("ppt") => "Save it as PPTX or ODP to read or import it here",
            Some("xls") => "Save it as XLSX or ODS to read or import it here",
            Some("msg") => "Save it as EML to read it here",
            _ => "A file of this kind cannot be made a page.",
        },
        _ => "The file could not be read. It may be damaged.",
    })
}

fn notes_told(notes: &Notes, has_text: bool) -> Vec<Value> {
    let count = |code: &str| notes.get(code).copied().unwrap_or_default();
    let told = NOTES
        .iter()
        .filter(|(code, _)| count(code) > 0)
        .map(|(code, text)| localized(text).replace("${count}", &count(code).to_string()));
    let empty = (!has_text).then(|| localized(NO_TEXT));
    empty.into_iter().chain(told).map(Value::String).collect()
}

/// The file's content, that of a location or given.
fn source_of(parameters: &Map) -> std::result::Result<Option<Arc<dyn ByteSource>>, LibError> {
    let location = parameters.get("location").filter(|value| !is_empty(value));
    if let Some(location) = location.map(to_plain_string) {
        let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
            .ok_or_else(|| LibError::new("convert#Document needs an execution context"))?;
        return Ok(factory.resource().open(&location)?.map(|opened| opened.source));
    }
    match parameters.get("content") {
        Some(Value::Bytes(bytes)) => return Ok(Some(Arc::new(MemorySource::new(bytes.clone())))),
        Some(Value::Object(object)) => {
            if let Some(stream) = object.downcast::<StreamBytes>() {
                return Ok(Some(Arc::clone(&stream.source)));
            }
            if let Some(file) = object.downcast::<UploadedFile>() {
                return Ok(Some(file.source()?));
            }
        }
        _ => {}
    }
    Err(LibError::new("convert#Document needs a location or content"))
}

/// All of a file, when it is there and no larger than the server reads.
pub(super) fn bytes_of(source: Option<Arc<dyn ByteSource>>) -> Result<Vec<u8>> {
    let source = source.ok_or("unavailable")?;
    if source.len() > max_bytes() as u64 {
        return Err("limit");
    }
    read_all(source.as_ref()).map_err(|err| {
        tracing::warn!("A file could not be read: {err}");
        "unavailable"
    })
}

fn convert_document(parameters: &Map, _: &EntityFacade) -> std::result::Result<Map, LibError> {
    let text = |name: &str| parameters.get(name).map(to_plain_string).unwrap_or_default();
    let (name, mime) = (text("fileName"), text("contentType"));
    let split = matches!(parameters.get("split"), Some(Value::Bool(true)));
    let started = Instant::now();
    let source = source_of(parameters)?;
    let converted = convert_source(source, &name, &mime, split);
    // no name and no text of the file here
    tracing::debug!(
        outcome = converted.as_ref().err().copied().unwrap_or("ok"),
        format = converted.as_ref().map_or("", |converted| converted.format.as_str()),
        elapsed_ms = started.elapsed().as_millis(),
        "document converted"
    );
    let converted = match converted {
        Ok(converted) => converted,
        Err(code) => {
            return Ok(Map::from([
                ("reasonCode".to_string(), Value::string(code)),
                ("message".to_string(), Value::String(refusal(code, &name))),
            ]))
        }
    };
    let title = match converted.title.as_str() {
        "" => {
            let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            if stem.is_empty() { name } else { stem }.to_string()
        }
        title => title.to_string(),
    };
    let several = converted.sections.len() > 1;
    let has_text = converted
        .sections
        .iter()
        .any(|section| !section.markdown.trim().is_empty());
    let map = |fields: Vec<(&str, Value)>| -> Value {
        Value::Map(
            fields
                .into_iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect::<ValueMap>(),
        )
    };
    let sections = converted.sections.into_iter().map(|section| {
        let title = match section.title {
            named if !named.is_empty() => named,
            _ if several => localized(OPENING),
            _ => title.clone(),
        };
        map(vec![
            ("title", Value::String(title)),
            ("markdown", Value::String(section.markdown)),
            (
                "filenameList",
                Value::List(section.files.into_iter().map(Value::String).collect()),
            ),
        ])
    });
    let pictures = converted.pictures.into_iter().map(|picture| {
        map(vec![
            ("filename", Value::String(picture.filename)),
            ("contentType", Value::string(picture.content_type)),
            (
                "size",
                Value::I64(i64::try_from(picture.bytes.len()).unwrap_or(i64::MAX)),
            ),
            // a stream goes through a script without a copy in its heap
            ("content", stream_value(Arc::new(MemorySource::new(picture.bytes)))),
        ])
    });
    Ok(Map::from([
        ("sectionList".to_string(), Value::List(sections.collect())),
        ("imageList".to_string(), Value::List(pictures.collect())),
        (
            "noteList".to_string(),
            Value::List(notes_told(&converted.notes, has_text)),
        ),
        ("title".to_string(), Value::String(title)),
        ("format".to_string(), Value::String(converted.format)),
    ]))
}

pub(super) fn seconds() -> Duration {
    Duration::from_secs(setting("timeout-seconds", 30).min(300) as u64)
}

/// The kind a file is converted as; the readers' own kind, but one for each name of a format.
fn kind_of(name: &str, mime: &str, bytes: &[u8]) -> Result<&'static str> {
    Ok(match readers::kind_of(name, mime, bytes)?.0.as_str() {
        "html" | "htm" => "html",
        "md" | "markdown" => "md",
        // a text whose name has no end is a log to the readers
        "txt" | "log" => "txt",
        "epub" => "epub",
        "docx" => "docx",
        "odt" => "odt",
        "odp" => "odp",
        "pptx" => "pptx",
        "rtf" => "rtf",
        _ => return Err("unsupportedFormat"),
    })
}

/// Markdown and plain text of up to this take none of the few places of the document reader: they are read in little time and
/// memory, and WikiImport.js has the Markdown of each page of a book read again, which must not fail for a reading beside it.
const SMALL_TEXT: usize = 4 * markup::PAGE;

fn takes_place(kind: &str, size: usize) -> bool {
    size > SMALL_TEXT || !matches!(kind, "md" | "txt")
}

fn convert_source(source: Option<Arc<dyn ByteSource>>, name: &str, mime: &str, split: bool) -> Result<Converted> {
    // a large file has its place before it is in memory
    let is_large = source.as_ref().is_some_and(|source| source.len() > SMALL_TEXT as u64);
    let early = is_large.then(Permit::take).transpose()?;
    let bytes = bytes_of(source)?;
    let _place = match early {
        None if takes_place(kind_of(name, mime, &bytes)?, bytes.len()) => Some(Permit::take()?),
        early => early,
    };
    convert(name, mime, &bytes, split, seconds())
}

fn convert(name: &str, mime: &str, bytes: &[u8], split: bool, time: Duration) -> Result<Converted> {
    let mut doc = Document {
        deadline: Some(Instant::now() + time),
        ..Document::default()
    };
    let kind = kind_of(name, mime, bytes)?;
    let converted = if matches!(kind, "md" | "txt") || !apart::on() {
        convert_here(kind, mime, bytes, split, &localized(SLIDE), &mut doc)?
    } else {
        convert_apart(kind, mime, bytes, split, &doc)?
    };
    doc.check()?;
    Ok(converted)
}

/// `slide` is what a slide without a title is called, as the user reads it.
fn convert_here(
    kind: &str,
    mime: &str,
    bytes: &[u8],
    split: bool,
    slide: &str,
    doc: &mut Document,
) -> Result<Converted> {
    match kind {
        "html" => markup::html(bytes, mime),
        "md" => markup::markdown::read(bytes, mime, doc),
        "txt" => markup::text(bytes, mime),
        "epub" => markup::epub::read(bytes, split, doc),
        "docx" => markup::docx::read(bytes, doc),
        "odt" => markup::odf::read(bytes, None, doc),
        "odp" => markup::odf::read(bytes, Some(slide), doc),
        "pptx" => markup::pptx::read(bytes, slide, doc),
        "rtf" => markup::rtf::read(bytes, doc),
        _ => Err("unsupportedFormat"),
    }
}

/// [`convert_here`] in a process of its own, whose answer is held to what it may be.
fn convert_apart(kind: &str, mime: &str, bytes: &[u8], split: bool, doc: &Document) -> Result<Converted> {
    let args = json!({"kind": kind, "mime": mime, "split": split, "slide": localized(SLIDE)});
    let (answer, mut reading) = away::ask(APART, args, bytes, doc, None)?;
    let text = |value: &Json| value.as_str().map(str::to_string).ok_or("malformed");
    let names = |value: &Json| -> Result<Vec<String>> {
        let names = value.as_array().ok_or("malformed")?;
        names.iter().map(&text).collect()
    };
    let filenames = names(&answer["pictures"])?;
    let known: HashSet<&String> = filenames.iter().collect();
    if known.len() != filenames.len()
        || filenames.len() > markup::PICTURES
        || !filenames.iter().all(|name| markup::is_picture_name(name))
    {
        return Err("malformed");
    }
    let mut sections = Vec::new();
    for section in answer["sections"].as_array().ok_or("malformed")? {
        let section = Section {
            title: text(&section["title"])?,
            markdown: text(&section["markdown"])?,
            files: names(&section["files"])?,
        };
        if section.markdown.len() > markup::PAGE || !section.files.iter().all(|name| known.contains(name)) {
            return Err("malformed");
        }
        sections.push(section);
    }
    let title = text(&answer["title"])?;
    let all: usize = sections.iter().map(|section| section.markdown.len()).sum();
    let titles = sections.iter().map(|section| &section.title).chain([&title]);
    if sections.is_empty()
        || (!split && sections.len() > 1)
        || all > markup::ALL_PAGES
        || !titles.into_iter().all(|title| title.chars().count() <= markup::TITLE)
    {
        return Err("malformed");
    }
    let mut pictures = Vec::with_capacity(filenames.len());
    let mut size = 0;
    for filename in filenames {
        let bytes = reading.bytes().map_err(|err| away::failed(err, doc))?;
        size += bytes.len();
        if bytes.len() > markup::PICTURE || size > markup::ALL_PICTURES {
            return Err("malformed");
        }
        let content_type = markup::kept_type(&bytes).ok_or("malformed")?;
        pictures.push(Picture {
            filename,
            content_type,
            bytes,
        });
    }
    let notes = NOTES.iter().filter_map(|(code, _)| {
        let count = answer["notes"][code].as_u64()?;
        Some((*code, usize::try_from(count).unwrap_or(usize::MAX)))
    });
    Ok(Converted {
        format: kind.to_string(),
        title,
        sections,
        notes: notes.collect(),
        pictures,
    })
}

/// The other side: convert the document as [`convert_apart`] asked, in this process.
pub(crate) fn work_apart(args: &Json, file: &[u8], out: &mut Frames<'_>) -> io::Result<()> {
    let text = |name: &str| args[name].as_str().unwrap_or_default();
    let mut doc = Document {
        deadline: Instant::now().checked_add(Duration::from_millis(args["millis"].as_u64().unwrap_or_default())),
        ..Document::default()
    };
    let converted = convert_here(
        text("kind"),
        text("mime"),
        file,
        args["split"] == true,
        text("slide"),
        &mut doc,
    );
    let converted = match converted.and_then(|converted| doc.check().map(|()| converted)) {
        Ok(converted) => converted,
        Err(refused) => return apart::refuse(out, refused),
    };
    let sections = converted
        .sections
        .iter()
        .map(|section| json!({"title": section.title, "markdown": section.markdown, "files": section.files}));
    apart::answer(
        out,
        &json!({
            "title": converted.title,
            "sections": sections.collect::<Vec<_>>(),
            "pictures": converted.pictures.iter().map(|picture| &picture.filename).collect::<Vec<_>>(),
            "notes": converted.notes,
        }),
    )?;
    converted
        .pictures
        .iter()
        .try_for_each(|picture| out.send(&picture.bytes))
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;
