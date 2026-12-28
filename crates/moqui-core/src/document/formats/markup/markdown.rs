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

//! A Markdown file: its text as it is, but for a picture in it as data, which becomes a file of the page, a picture that is
//! beside the file, a link that no page may have, and the data before the text (front matter), which becomes a block of code.

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use super::{leading_heading, one_line, text_of, whole, Address, Converted, Kept, Section};
use super::{LINKS, LINKS_AS_WORDS, PAGE, PICTURES_MISSING};
use crate::document::{Document, Result};

pub(in crate::document) fn read(bytes: &[u8], mime: &str, doc: &Document) -> Result<Converted> {
    let mut kept = Kept::default();
    let text = text_of(bytes, mime, &mut kept)?.replace("\r\n", "\n");
    let (front, body) = match front_matter(&text) {
        Some((front, body)) => (Some(front), body),
        None => (None, text.as_str()),
    };
    let body = settled(body, &mut kept, doc)?;
    let title = front.map(title_of).filter(|title| !title.is_empty());
    let title = title.unwrap_or_else(|| leading_heading(&body));
    let markdown = match front {
        Some(front) => {
            let longest = front.split(|c| c != '`').map(str::len).max().unwrap_or_default();
            let fence = "`".repeat((longest + 1).max(3));
            format!("{fence}yaml\n{front}\n{fence}\n\n{}", body.trim_start_matches('\n'))
        }
        None => body,
    };
    if markdown.len() > PAGE {
        return Err("limit");
    }
    let section = Section {
        title: String::new(),
        markdown,
        files: kept.pictures.iter().map(|picture| picture.filename.clone()).collect(),
    };
    Ok(whole("md", title, section, kept))
}

/// The YAML between a first line `---` and the next, and what follows it.
fn front_matter(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("---\n")?;
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        if matches!(line.trim_end(), "---" | "...") {
            let front = rest[..at].trim_end();
            // a rule and a text with another rule under it is no data
            let first = front
                .lines()
                .find(|line| !line.trim().is_empty() && !line.starts_with('#'))?;
            let (key, _) = first.split_once(':')?;
            let named = !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '"'));
            return named.then(|| (front, &rest[at + line.len()..]));
        }
        at += line.len();
    }
    None
}

fn title_of(front: &str) -> String {
    let title = front
        .lines()
        .find_map(|line| line.strip_prefix("title:"))
        .unwrap_or_default();
    let title = title.trim();
    let quoted = ['"', '\'']
        .into_iter()
        .find_map(|quote| title.strip_prefix(quote)?.strip_suffix(quote));
    match quoted {
        Some(title) => one_line(title),
        // the text is on the lines after it
        None if matches!(title.trim_end_matches(['+', '-']), ">" | "|") => String::new(),
        None => one_line(title),
    }
}

/// What a link or a picture becomes.
enum To {
    /// It stays as it is.
    Itself,
    /// Its words, or a picture's alternative text.
    Words,
    Picture(String),
}

struct Open {
    whole: Range<usize>,
    /// Its words, in the text.
    words: Range<usize>,
    to: To,
}

/// The text with its links and pictures as a page may have them.
fn settled(text: &str, kept: &mut Kept, doc: &Document) -> Result<String> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_FOOTNOTES;
    let events = Parser::new_ext(text, options).into_offset_iter();
    let mut edits: Vec<(Range<usize>, String)> = events
        .reference_definitions()
        .iter()
        .filter(|(_, definition)| is_of_other_scheme(&definition.dest))
        .map(|(_, definition)| (definition.span.clone(), String::new()))
        .collect();
    let mut open: Vec<Open> = Vec::new();
    for (count, (event, range)) in events.enumerate() {
        if count % 1024 == 0 {
            doc.check()?;
        }
        let begun = match &event {
            Event::Start(Tag::Link { dest_url, .. }) => Some((
                1,
                if is_of_other_scheme(dest_url) {
                    kept.note(LINKS_AS_WORDS);
                    To::Words
                } else {
                    To::Itself
                },
            )),
            Event::Start(Tag::Image { dest_url, .. }) => {
                let to = match kept.address(dest_url) {
                    Address::Data(Some(address)) => To::Picture(address),
                    Address::Data(None) => To::Words,
                    Address::Elsewhere(_) => To::Itself,
                    Address::Near => {
                        kept.note(PICTURES_MISSING);
                        To::Words
                    }
                };
                doc.check()?;
                Some((2, to))
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                if let Some(done) = open.pop() {
                    let (before, after) = match done.to {
                        To::Itself => continue,
                        To::Words => (String::new(), String::new()),
                        To::Picture(address) => ("![".to_string(), format!("]({address})")),
                    };
                    edits.push((done.whole.start..done.words.start, before));
                    edits.push((done.words.end..done.whole.end, after));
                }
                None
            }
            _ => None,
        };
        if let Some(around) = open.last_mut() {
            around.words.end = around.words.end.max(range.end).min(around.whole.end);
        }
        if let Some((mark, to)) = begun {
            // after its `[`, `![` or `<`
            let start = range.start + mark;
            open.push(Open {
                whole: range,
                words: start..start,
                to,
            });
        }
    }
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, new) in edits {
        // a definition is in no link, and a link's two edits are on both sides of those in it
        let Some(between) = text.get(at..range.start) else {
            continue;
        };
        out.push_str(between);
        out.push_str(&new);
        at = range.end;
    }
    out.push_str(&text[at..]);
    Ok(out)
}

/// Whether an address names a scheme, as a browser reads it, that no link of a page may have.
fn is_of_other_scheme(address: &str) -> bool {
    let read: String = address
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .take_while(|c| !matches!(c, '/' | '?' | '#'))
        // longer than any scheme
        .take(64)
        .collect();
    let Some((scheme, _)) = read.split_once(':') else {
        return false;
    };
    scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && !LINKS.iter().any(|kept| scheme.eq_ignore_ascii_case(kept))
}
