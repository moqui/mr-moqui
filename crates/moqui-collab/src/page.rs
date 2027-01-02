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

//! A wiki page read and changed by the server's own code: for an agent that works on it with others ([`read_page_text`],
//! [`edit_page`]), and for a service that writes the page's text while people edit it ([`before_write`], [`after_write`]).
//!
//! An agent names what it changes by the page's own words: a text to replace, or a section by its heading. Its changes are
//! made on the text as it is at that moment, on every server: the stored document is held while what others stored of it is
//! merged, the changes are checked and the result is written. So of two agents that change one section on two servers, the
//! second is told that it changed, and nothing is written of its call.

use std::cell::RefCell;
use std::ops::Range;
use std::time::Instant;

use moqui_lib::markdown::{sections, Section};
use serde_json::Value as Json;

use super::*;

/// How long after its last such change a document with no one in it waits for another before it is saved and closed.
pub(crate) const HOLD: Duration = Duration::from_secs(60);
/// How long a service that writes a page waits for its open document. Nobody holds that while they wait for the page
/// ([`write_room`]), so it comes free as soon as what is done in it is.
const LIVE_WITHIN: Duration = Duration::from_millis(1500);
/// The most changes of one call.
const MOST: usize = 100;

/// A page as an agent reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageText {
    pub text: String,
    /// The user may change it, and it is of a kind that is edited together.
    pub can_edit: bool,
    /// Its file is Markdown. One that is not (HTML, plain text) is read as its file has it.
    pub markdown: bool,
}

/// A part of a page, as a change names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// Its heading, with a number after it when the page has others alike. Empty for what is before the first.
    pub name: String,
    pub heading: String,
    pub level: usize,
    /// Another when what is under the heading, or the heading, is another.
    pub revision: String,
    pub start: usize,
    pub body: usize,
    pub end: usize,
}

/// The parts of `text`, each under a name of its own.
#[must_use]
pub fn named(text: &str) -> Vec<Named> {
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let of = |section: Section| {
        let mut name = section.heading.clone();
        let mut number = 1;
        while !taken.insert(name.clone()) {
            number += 1;
            name = format!("{} ({number})", section.heading);
        }
        let words = text[section.start..section.end].trim_end();
        Named {
            name,
            heading: section.heading,
            level: section.level,
            revision: text_hash(words)[..8].to_string(),
            start: section.start,
            body: section.body,
            end: section.end,
        }
    };
    sections(text).into_iter().map(of).collect()
}

/// Which of `parts` `name` names: as [`named`] calls it, with or without the marks of a heading.
fn part_of(parts: &[Named], name: &str) -> Option<usize> {
    let bare = name.trim().trim_start_matches('#').trim();
    let found = parts.iter().position(|part| part.name == bare);
    found.or_else(|| {
        let mut alike = (0..parts.len()).filter(|at| parts[*at].name.eq_ignore_ascii_case(bare));
        alike.next().filter(|_| alike.next().is_none())
    })
}

/// What the part of `text` that `name` names is called there.
pub(crate) fn section_name(text: &str, name: &str) -> Option<String> {
    let mut parts = named(text);
    part_of(&parts, name).map(|at| parts.swap_remove(at).name)
}

/// Why nothing was written of a call: what one of its changes is of is not as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    /// Which of the changes, from 1.
    pub change: usize,
    /// The section it names, empty for none.
    pub section: String,
    pub why: String,
}

/// What [`edit_page`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEdit {
    /// The text as it is now, and the names of the parts that are another by it, and of those that are gone. `before` is the
    /// text it was made on, when it was changed.
    Written {
        text: String,
        changed: Vec<String>,
        removed: Vec<String>,
        before: Option<String>,
    },
    /// Nothing: the text as it is now, for the caller to make its changes anew.
    Moved { text: String, moved: Vec<Moved> },
}

fn wrong(change: usize, why: impl std::fmt::Display) -> Refusal {
    Refusal::new(400, format!("change {change}: {why}"))
}

/// What `piece` in place of `at` of `text`, as blocks of its own, replaces and with what.
fn put_in(text: &str, at: Range<usize>, piece: &str) -> (Range<usize>, String) {
    let from = text[..at.start].trim_end().len();
    let after = text[at.end..].trim_start_matches(['\n', '\r']);
    let last = after.trim().is_empty();
    let to = if last { text.len() } else { text.len() - after.len() };
    let piece = Some(piece.trim_matches(['\n', '\r'])).filter(|piece| !piece.trim().is_empty());
    let mut with = String::new();
    if from > 0 && (piece.is_some() || !last) {
        with.push_str("\n\n");
    }
    if let Some(piece) = piece {
        with.push_str(piece);
        if !last {
            with.push_str("\n\n");
        }
    }
    if last {
        with.push('\n');
    }
    (from..to, with)
}

/// A text while the changes of a call are made, with its parts as they were read: a change means the part that had its name
/// then, wherever the ones before it put that and whatever they made of the others.
struct Changing {
    text: String,
    read: Vec<Named>,
    /// The parts now, each with its place among those read; none for one that a change put in.
    now: Vec<(Section, Option<usize>)>,
}

impl Changing {
    fn new(text: &str) -> Self {
        let now = sections(text).into_iter().enumerate();
        Self {
            text: text.to_string(),
            read: named(text),
            now: now.map(|(at, part)| (part, Some(at))).collect(),
        }
    }

    /// The part named `name` when the text was read, else one of that name that a change put in.
    fn part(&self, name: &str) -> Option<Section> {
        let found = match part_of(&self.read, name) {
            Some(at) => self.now.iter().find(|(_, of)| *of == Some(at)),
            None => part_of(&named(&self.text), name)
                .and_then(|at| self.now.get(at))
                .filter(|(_, of)| of.is_none()),
        };
        found.map(|(part, _)| part.clone())
    }

    fn replace(&mut self, at: Range<usize>, with: &str) {
        self.text.replace_range(at.clone(), with);
        let was = std::mem::take(&mut self.now);
        let end = at.start + with.len();
        let place_of = |start: usize| {
            was.iter()
                .skip(1)
                .find(|(part, _)| part.start == start)
                .and_then(|(_, of)| *of)
        };
        // the headings within what was replaced: each is the one there of its words, or as many as there were in their order
        let within = |part: &Section| at.contains(&part.start);
        let mut gone: Vec<&(Section, Option<usize>)> = was.iter().skip(1).filter(|(part, _)| within(part)).collect();
        let mut come: Vec<usize> = Vec::new();
        for (index, part) in sections(&self.text).into_iter().enumerate() {
            let of = if index == 0 {
                Some(0)
            } else if part.start < at.start {
                place_of(part.start)
            } else if part.start >= end {
                place_of(part.start - end + at.end)
            } else {
                let same = gone.iter().position(|(known, _)| known.heading == part.heading);
                if same.is_none() {
                    come.push(index);
                }
                same.and_then(|same| gone.remove(same).1)
            };
            self.now.push((part, of));
        }
        if come.len() == gone.len() {
            for (index, (_, of)) in come.into_iter().zip(gone) {
                self.now[index].1 = *of;
            }
        }
    }
}

/// `text` with `changes` made in their order, all or none.
pub(crate) fn changed(text: &str, changes: &[Json]) -> Result<Result<String, Vec<Moved>>, Refusal> {
    if changes.len() > MOST {
        return Err(Refusal::new(400, format!("give at most {MOST} changes")));
    }
    let mut now = Changing::new(text);
    let mut moved = Vec::new();
    for (index, change) in changes.iter().enumerate() {
        let number = index + 1;
        let given = |name: &str| change.get(name).filter(|value| !value.is_null());
        let words = |name: &str| match given(name) {
            None => Ok(None),
            Some(Json::String(words)) => Ok(Some(words.replace("\r\n", "\n"))),
            Some(_) => Err(wrong(number, format!("{name} is a text"))),
        };
        let section = words("section")?;
        let revision = words("revision")?.filter(|revision| !revision.trim().is_empty());
        let delete = given("delete").is_some_and(|value| value == true || value == "true");
        let (find, replace, insert, text) = (words("find")?, words("replace")?, words("insert")?, words("text")?);
        let kinds = [find.is_some(), insert.is_some(), text.is_some(), delete];
        if kinds.iter().filter(|kind| **kind).count() != 1 {
            return Err(wrong(
                number,
                "give one of find (with replace), insert, text (with section and revision) or delete (with section and revision)",
            ));
        }
        let mut stale = |why: String| {
            moved.push(Moved {
                change: number,
                section: section.clone().unwrap_or_default(),
                why,
            });
        };
        // the revision is of the page as it was read, before the changes of this call
        if let Some(revision) = &revision {
            let Some(name) = &section else {
                return Err(wrong(number, "a revision goes with a section"));
            };
            if part_of(&now.read, name).is_none_or(|at| now.read[at].revision != revision.trim()) {
                stale("the section is another since you read it".to_string());
                continue;
            }
        }
        // an empty name is what is before the first heading for the text of a part, and the page for the others
        let whole_part = text.is_some() || delete;
        let part = match section.as_ref().filter(|name| whole_part || !name.trim().is_empty()) {
            None => None,
            Some(name) => match now.part(name) {
                Some(part) => Some(part),
                None => {
                    stale("there is no such section now".to_string());
                    continue;
                }
            },
        };
        if let Some(find) = find {
            let Some(replace) = replace else {
                return Err(wrong(number, "find goes with replace, which may be empty"));
            };
            if find.trim().is_empty() {
                return Err(wrong(number, "find is empty"));
            }
            let (from, to) = part.as_ref().map_or((0, now.text.len()), |part| (part.start, part.end));
            let mut places = now.text[from..to].match_indices(&find).map(|(at, _)| from + at);
            match (places.next(), places.next()) {
                (Some(at), None) => now.replace(at..at + find.len(), &replace),
                (Some(_), Some(_)) => {
                    return Err(wrong(
                        number,
                        "the text to find is there more than once: give more of it, or its section",
                    ))
                }
                (None, _) => stale("the text to find is not there now".to_string()),
            }
        } else if let Some(insert) = insert {
            let first = match words("at")?.as_deref() {
                None | Some("" | "end") => false,
                Some("start") => true,
                Some(_) => return Err(wrong(number, "at is start or end")),
            };
            let (body, end) = part.map_or((0, now.text.len()), |part| (part.body, part.end));
            let at = if first { body } else { end };
            let (at, with) = put_in(&now.text, at..at, &insert);
            now.replace(at, &with);
        } else {
            let Some(part) = part else {
                return Err(wrong(number, "say which section"));
            };
            if revision.is_none() {
                return Err(wrong(number, "give the section's revision, as you read it"));
            }
            let from = if delete { part.start } else { part.body };
            let mut text = text.unwrap_or_default();
            // one that gives the section with its heading does not want that twice
            let heading = now.text[part.start..part.body].trim();
            if let Some(rest) = text.trim_start().strip_prefix(heading).filter(|_| part.level > 0) {
                if rest.trim_start_matches([' ', '\t']).is_empty()
                    || rest.trim_start_matches([' ', '\t']).starts_with('\n')
                {
                    text = rest.to_string();
                }
            }
            let (at, with) = put_in(&now.text, from..part.end, &text);
            now.replace(at, &with);
        }
    }
    Ok(if moved.is_empty() { Ok(now.text) } else { Err(moved) })
}

/// What `changes`, and `working`, would come to on the page of `key` as it is now, for `user_id`, who may change it. Nothing is
/// written.
///
/// # Errors
///
/// As [`edit_page`].
pub fn preview_page(
    key: &str,
    user_id: &str,
    changes: &[Json],
    working: Option<&agents::Working>,
) -> Result<PageEdit, Refusal> {
    let page = read_page_text(key, user_id)?;
    if !page.markdown {
        return Err(Refusal::new(400, "only a Markdown page is changed this way"));
    }
    if !page.can_edit {
        return Err(Refusal::new(403, "you may not change this page"));
    }
    let text = page.text;
    Ok(match changed(&text, changes)? {
        Ok(wanted) => {
            let wanted = markdown::normal(&wanted);
            if let Some(working) = working {
                working.check(&wanted)?;
            }
            let (changed, removed) = parts_changed(&markdown::normal(&text), &wanted);
            PageEdit::Written {
                changed,
                removed,
                text: wanted,
                before: Some(text),
            }
        }
        Err(moved) => PageEdit::Moved { text, moved },
    })
}

/// Take back an edit that made the page of `key` from `before` to `after`, as `user_id`: what someone changed since stays.
/// Out: the edit, and the lines left as they are.
///
/// # Errors
///
/// As [`edit_page`].
pub fn take_back(key: &str, user_id: &str, before: &str, after: &str) -> Result<(PageEdit, Vec<String>), Refusal> {
    let mut left = Vec::new();
    let edit = edit_with(key, user_id, None, &mut |text| {
        let both = markdown::merge(after, text, before);
        left = both.refused;
        Ok(Ok(both.text))
    })?;
    Ok((edit, left))
}

/// What someone made of a page, or of one section of it, in an editor of their own.
#[derive(Debug, Clone, Copy)]
pub struct Rewrite<'a> {
    pub section: Option<&'a str>,
    pub from: &'a str,
    pub to: &'a str,
    /// Lines that others changed too are to be as `to` has them.
    pub mine: bool,
}

/// Make the page of `key` what `user_id` made of it. What others changed since stays. When it is of the same lines nothing is
/// written ([`PageEdit::Moved`]), but for [`Rewrite::mine`]. Out: the edit, and these lines as the page has them.
///
/// # Errors
///
/// As [`edit_page`].
pub fn put_together(key: &str, user_id: &str, made: Rewrite<'_>) -> Result<(PageEdit, Vec<String>), Refusal> {
    let (from, to) = (markdown::normal(made.from), markdown::normal(made.to));
    // where that is in `text`, and what comes of both there; none when its section is there no more
    let merged = |text: &str| -> Option<(Range<usize>, markdown::Merged)> {
        let at = match made.section {
            None => 0..text.len(),
            Some(_) => place_of(text, &from)?,
        };
        let now = markdown::normal(&text[at.clone()]);
        let (from, to) = (with_marks(&from, &now), with_marks(&to, &now));
        let both = if made.mine {
            markdown::merge(&from, &to, &now)
        } else {
            markdown::merge(&from, &now, &to)
        };
        Some((at, both))
    };
    let mut both_changed = Vec::new();
    let edit = edit_with(key, user_id, None, &mut |text| {
        let moved = |why: &str| {
            vec![Moved {
                change: 1,
                section: made.section.unwrap_or_default().to_string(),
                why: why.to_string(),
            }]
        };
        let Some((at, both)) = merged(text) else {
            return Ok(Err(moved(
                "Someone took this section out of the page, or gave it another heading.",
            )));
        };
        both_changed = both.refused;
        if !both_changed.is_empty() && !made.mine {
            return Ok(Err(moved("")));
        }
        if made.section.is_none() {
            return Ok(Ok(both.text));
        }
        let (at, with) = put_in(text, at, &both.text);
        Ok(Ok(format!("{}{with}{}", &text[..at.start], &text[at.end..])))
    })?;
    let edit = match edit {
        PageEdit::Moved { text, moved } if moved.iter().any(|one| !one.why.is_empty()) => {
            let moved = moved.into_iter().map(|one| Moved {
                why: said(&one.why),
                ..one
            });
            PageEdit::Moved {
                text,
                moved: moved.collect(),
            }
        }
        PageEdit::Moved { text, mut moved } => {
            // who, once the page is let go, where that is certain: one other alone has changes in no version yet, and the
            // last version is not of these lines
            let editors = being_edited_by(key)?;
            let one_other = editors.len() == 1 && !editors.contains(user_id);
            let is_theirs = one_other && {
                let page_id = wiki_page_id(key)?;
                let (_, file, _) = read_page(page_id, access(page_id, user_id)?.on_database)?;
                merged(&markdown::normal(&file)).is_some_and(|(_, both)| both.refused.is_empty())
            };
            let why = if is_theirs {
                said("${names} changed the same lines of this page.").replace("${names}", &called(user_id, &editors))
            } else {
                said("Someone changed the same lines of this page.")
            };
            moved.iter_mut().for_each(|one| one.why.clone_from(&why));
            PageEdit::Moved { text, moved }
        }
        written => written,
    };
    Ok((edit, both_changed))
}

/// Where the section `from`, as it was read, is in `text` now: of the sections with its heading the one that has the most of its
/// lines. None when no one alone is it: the names of [`named`] go by their order, which is another when one alike is put in.
fn place_of(text: &str, from: &str) -> Option<Range<usize>> {
    let read = named(from).into_iter().find(|part| part.level > 0)?;
    // of lines that say something, how often each is there
    let lines = |text: &str| {
        let mut lines: HashMap<String, usize> = HashMap::new();
        for line in text.lines().filter(|line| line.contains(char::is_alphanumeric)) {
            *lines.entry(without_marks(line.trim())).or_default() += 1;
        }
        lines
    };
    let under = lines(&from[read.body..]);
    let heading = without_marks(&read.heading);
    let shared = |part: &Named| -> usize {
        let there = lines(&text[part.body..part.end]);
        let both = under
            .iter()
            .map(|(line, count)| there.get(line).map_or(0, |now| *now.min(count)));
        both.sum()
    };
    let parts = named(text).into_iter();
    let alike = parts.filter(|part| part.level == read.level && without_marks(&part.heading) == heading);
    let alike: Vec<(usize, Named)> = alike.map(|part| (shared(&part), part)).collect();
    let most = alike.iter().map(|(count, _)| *count).max()?;
    if most == 0 && !under.is_empty() {
        return None;
    }
    let mut best = alike.into_iter().filter(|(count, _)| *count == most);
    let (_, part) = best.next()?;
    best.next().is_none().then_some(part.start..part.end)
}

/// Marks of the direction of a text, which a terminal is not given (`moqui-tui`, `clean_text`).
fn is_direction_mark(ch: char) -> bool {
    matches!(ch, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn without_marks(line: &str) -> String {
    line.replace(is_direction_mark, "")
}

/// `text`, with each line that is one of `page` but for such marks as the page has it.
fn with_marks(text: &str, page: &str) -> String {
    let marked = page.lines().filter(|line| line.contains(is_direction_mark));
    let mut marked: HashMap<String, &str> = marked.map(|line| (without_marks(line), line)).collect();
    if marked.is_empty() {
        return text.to_string();
    }
    page.lines().for_each(|line| {
        marked.remove(line);
    });
    let lines = text.split('\n').map(|line| marked.get(line).copied().unwrap_or(line));
    lines.collect::<Vec<_>>().join("\n")
}

/// Whose changes of the page of `key` are in no version yet.
///
/// # Errors
///
/// When they cannot be read.
pub fn being_edited_by(key: &str) -> Result<BTreeSet<String>, Refusal> {
    let mut editors = stored_editors(key)?;
    if let Some(room) = room_of(key) {
        editors.extend(lock(&room).unsaved.iter().cloned());
    }
    Ok(editors)
}

/// The parts of `now` that `before` does not have as they are, by their names in `now`, and those of `before` that are gone, by
/// their names there.
fn parts_changed(before: &str, now: &str) -> (Vec<String>, Vec<String>) {
    let mut gone = named(before);
    let mut changed = Vec::new();
    let mut headings = Vec::new();
    // a revision is of the heading too, and not of the number that tells it from others
    for part in named(now) {
        match gone.iter().position(|known| known.revision == part.revision) {
            Some(at) => {
                gone.remove(at);
            }
            None => {
                changed.push(part.name);
                headings.push(part.heading);
            }
        }
    }
    // one that has another text now is not gone
    gone.retain(
        |part| match headings.iter().position(|heading| *heading == part.heading) {
            Some(at) => {
                headings.swap_remove(at);
                false
            }
            None => true,
        },
    );
    (changed, gone.into_iter().map(|part| part.name).collect())
}

/// The text of the page of `key` as it is now for `user_id`, open or not. Nothing is written.
///
/// # Errors
///
/// A page the user may not see, a board, or a page that is none.
pub fn read_page_text(key: &str, user_id: &str) -> Result<PageText, Refusal> {
    let page_id = wiki_page_id(key)?;
    let access = access(page_id, user_id)?;
    let none = || Refusal::new(404, "page not found");
    if !access.can_view {
        return Err(none());
    }
    let (target, text) = match room_of(key) {
        Some(room) => {
            let row = stored(key)?;
            let (target, file, _) = read_page(page_id, access.on_database)?;
            let (text, unsaved) = {
                let room = lock(&room);
                // the room takes what a service or another server stored at its next tick, and who reads after a save has it
                let newer = row
                    .as_ref()
                    .filter(|row| room.stamp.is_none() || stamp_of(row) != room.stamp);
                let both = newer.filter(|_| target.markdown).and_then(|row| {
                    let doc = Doc::new();
                    let mut nesting = nesting::Nesting::for_room(key);
                    for state in [state_of(&room.doc), bytes_of(row, "stateData")] {
                        if !state.is_empty() {
                            merge_checked(key, target.codec, (&doc, &mut nesting), &state).ok()?;
                        }
                    }
                    Some(doc)
                });
                (
                    target.codec.render(both.as_ref().unwrap_or(&room.doc)),
                    !room.unsaved.is_empty(),
                )
            };
            let open = unsaved || !stored_editors(key)?.is_empty();
            let text = text.map(|text| {
                let outside = row.filter(|_| target.markdown);
                outside
                    .and_then(|row| with_outside(&row, &file, &text, open))
                    .unwrap_or(text)
            });
            (target, text)
        }
        None => {
            let (target, text, _) = read_page(page_id, access.on_database)?;
            if target.markdown {
                let kept = kept(key, page_id, access.on_database)?;
                (target, kept.target.codec.render(&kept.doc))
            } else {
                (target, Ok(text))
            }
        }
    };
    if matches!(target.codec, Codec::Board) {
        return Err(Refusal::new(404, "that page is a whiteboard: read it with board_read"));
    }
    Ok(PageText {
        text: text.map_err(|why| Refusal::new(413, why))?,
        can_edit: access.can_edit && target.markdown,
        markdown: target.markdown,
    })
}

/// Make `changes` on the page of `key` as `user_id`, who may change it: all or none, only where the text differs, sent to
/// everyone who has it open. Each change is a map: `find` and `replace` (the text to find is there once, in `section` when
/// given), `insert` with `at` `start` or `end` of the `section` or the page, `text` for what is under the heading of
/// `section`, or `delete` of it with its heading; the last two with the `revision` the section was read with, which the
/// others may have too. With `working`, others see which section the agent works on ([`agents`]).
///
/// # Errors
///
/// No right to change it, a page that is not Markdown, a change that says nothing, or a size limit passed.
pub fn edit_page(
    key: &str,
    user_id: &str,
    changes: &[Json],
    working: Option<&agents::Working>,
) -> Result<PageEdit, Refusal> {
    if changes.is_empty() {
        let page = read_page_text(key, user_id)?;
        if !page.can_edit {
            return Err(Refusal::new(403, "you may not change this page"));
        }
        check_live(key)?;
        if let Some(working) = working {
            let _own = fence::own_save(&[("wikiPageId", wiki_page_id(key)?)]);
            agents::note(key, user_id, &page.text, None, Some(working))?;
        }
        return Ok(PageEdit::Written {
            text: page.text,
            changed: Vec::new(),
            removed: Vec::new(),
            before: None,
        });
    }
    edit_with(key, user_id, working, &mut |text| changed(text, changes))
}

/// The text a change makes of the present one, or why it makes none.
type Work<'a> = &'a mut dyn FnMut(&str) -> Result<Result<String, Vec<Moved>>, Refusal>;

fn edit_with(key: &str, user_id: &str, working: Option<&agents::Working>, work: Work<'_>) -> Result<PageEdit, Refusal> {
    let page_id = wiki_page_id(key)?;
    let access = access(page_id, user_id)?;
    if !access.can_view {
        return Err(Refusal::new(404, "page not found"));
    }
    if !access.can_edit {
        return Err(Refusal::new(403, "you may not change this page"));
    }
    check_live(key)?;
    let _own = fence::own_save(&[("wikiPageId", page_id)]);
    let row = stored(key)?;
    #[cfg(test)]
    meanwhile("editing");
    let (target, file, _) = read_page(page_id, access.on_database)?;
    if matches!(target.codec, Codec::Board) {
        return Err(Refusal::new(
            400,
            "that page is a whiteboard: change it with board_change",
        ));
    }
    if !target.markdown {
        return Err(Refusal::new(400, "only a Markdown page is changed this way"));
    }
    // one that nobody has open is read anew below; what is typed here and not stored yet is as much a change as the file's
    if let Some(room) = room_of(key).filter(|_| row.is_some_and(|row| !has_text(&row, &file))) {
        if lock(&room).dirty.is_some() {
            flush(key, &room)?;
        }
        adopt(key, page_id, access.on_database)?;
    }
    let editor = editor_of(user_id);
    // what the call comes to, made on the document as it is once what others stored is in it
    let mut made: Result<(PageEdit, Vec<u8>), Refusal> = Err(Refusal::new(500, "the page was not read"));
    // what the document took of a change that it stopped part way into
    let mut part = Vec::new();
    let mut shared: SharedRoom;
    let mut rounds = 0..LOAD_ROUNDS;
    let (held, written) = loop {
        if rounds.next().is_none() {
            return Err(Refusal::new(409, "the page is changing just now: try again"));
        }
        shared = load(key, page_id, access.on_database)?;
        #[cfg(test)]
        meanwhile("edit loaded");
        let (held, written) = write_room(key, &shared, |room, merged| {
            if room.closed {
                return Ok(None);
            }
            let mut unsaved = room.unsaved.clone();
            unsaved.insert(editor.clone());
            let codec = room.target.codec;
            let mut edit = |doc: &Doc, nesting: &mut nesting::Nesting| {
                let check = |text: &str| working.map_or(Ok(()), |working| working.check(text));
                made = change_text(codec, (doc, nesting), &mut *work, check, &mut part);
                matches!(&made, Ok((_, update)) if !update.is_empty())
            };
            let writes = Writes {
                stored: Stored::Merge,
                known: room.stamp,
                base: None,
                unsaved: &unsaved,
                meeting_names: &room.meeting_names,
                last_editor: Some(&editor),
                edit: Some(&mut edit),
            };
            write_held(key, (codec, &room.doc, &mut room.nesting), writes, merged).map(Some)
        });
        // one that closed while the page was waited for has nothing of the edit: the document is loaded again
        if !held.as_ref().is_some_and(|room| room.closed) {
            break (held, written);
        }
    };
    // the page was not come to, so nothing is changed
    let Some(mut guard) = held else {
        written?;
        return Err(Refusal::new(500, "the page was not read"));
    };
    let room = &mut *guard;
    let update = match &made {
        Ok((_, update)) if !update.is_empty() => Some(update.clone()),
        _ => None,
    };
    let stored = match written {
        Ok((Some(written), merged)) => {
            wrote(key, room, (written, merged));
            true
        }
        Ok((None, _)) => false,
        // the document has it all the same, or a part of it, and is stored by the next tick
        Err(err) if update.is_some() || !part.is_empty() => {
            tracing::error!("co-edited {key}: an edit is not stored yet: {}", err.message());
            false
        }
        Err(err) => return Err(err.into()),
    };
    if update.is_some() || !part.is_empty() {
        room.touched();
        if stored && part.is_empty() {
            room.dirty = None;
        } else {
            // counted by the row's write once that is made
            let more = update.as_ref().map_or(part.len(), Vec::len);
            room.state_bytes = room.state_bytes.saturating_add(more);
        }
        tell_taken(key, part);
        room.unsaved.insert(editor.clone());
        room.last_editor = Some(editor);
        room.held_until = Some(Instant::now() + HOLD);
    }
    drop(guard);
    let (edit, _) = made?;
    if let Some(update) = update {
        fence::note_live_change();
        lock(events()).push(Event::Update {
            document_key: key.to_string(),
            update,
        });
    }
    if let PageEdit::Written {
        text,
        changed,
        before: Some(_),
        ..
    } = &edit
    {
        // the edit is made and sent: an agent that is not shown is no reason to have it made again
        if let Err(refusal) = agents::note(key, user_id, text, Some(changed.as_slice()), working) {
            tracing::error!(
                "co-edited {key}: the agent that edited it is not shown there: {}",
                refusal.message
            );
        }
        tell_watches(key, user_id);
    } else if let PageEdit::Written { text, .. } = &edit {
        agents::note(key, user_id, text, None, working)?;
    }
    Ok(edit)
}

/// Make the change `work` in the document, once all of it holds. Out: what came of it, and the update for its clients, empty when
/// it has none; in `part` what the document took of one it stopped part way into.
fn change_text(
    codec: Codec,
    (doc, nesting): (&Doc, &mut nesting::Nesting),
    work: Work<'_>,
    check: impl Fn(&str) -> Result<(), Refusal>,
    part: &mut Vec<u8>,
) -> Result<(PageEdit, Vec<u8>), Refusal> {
    let text = codec.render(doc).map_err(|why| Refusal::new(413, why))?;
    let wanted = match work(&text)? {
        Ok(wanted) => markdown::normal(&wanted),
        Err(moved) => return Ok((PageEdit::Moved { text, moved }, Vec::new())),
    };
    check(&wanted)?;
    // an empty line or a space that someone just typed is no change of the call's
    let present = markdown::normal(&text);
    let (changed, removed) = parts_changed(&present, &wanted);
    let update = if wanted == present {
        Vec::new()
    } else {
        rewritten(codec, (doc, nesting), &wanted, part)?
    };
    let now = codec.render(doc).map_err(|why| Refusal::new(413, why))?;
    let edit = PageEdit::Written {
        before: (!update.is_empty()).then_some(text),
        text: now,
        changed,
        removed,
    };
    Ok((edit, update))
}

/// Make the document `text`, tried on a copy first. Out: the update that did it, or in `part` what the document took of it.
fn rewritten(
    codec: Codec,
    (doc, nesting): (&Doc, &mut nesting::Nesting),
    text: &str,
    part: &mut Vec<u8>,
) -> Result<Vec<u8>, Refusal> {
    let too_large = || Refusal::new(413, format!("the document is larger than {} bytes", max_state_bytes()));
    if text.len() > max_state_bytes() {
        return Err(too_large());
    }
    let copy = Doc::new();
    let state = state_of(doc);
    let update = yrs::Update::decode_v1(&state).map_err(|err| Refusal::new(500, format!("not read: {err}")))?;
    let applied = copy.transact_mut().apply_update(update);
    applied.map_err(|err| Refusal::new(500, format!("not read: {err}")))?;
    let before = copy.transact().state_vector();
    markdown::rewrite(&copy, text);
    // against a document of the text alone: what reads as something else once it is written does so in both
    let wanted = Doc::new();
    markdown::seed(&wanted, text);
    let said = |doc: &Doc| markdown::render(doc).ok().map(|now| markdown::normal(&now));
    if said(&copy) != said(&wanted) {
        return Err(Refusal::new(
            422,
            "the page cannot hold that text: change less of it at a time",
        ));
    }
    let update = copy.transact().encode_state_as_update_v1(&before);
    if state.len().saturating_add(update.len()) > max_state_bytes() {
        return Err(too_large());
    }
    let checked = nesting
        .check(doc, codec.shape(), &update)
        .map_err(|(status, why)| Refusal::new(status, why))?;
    nesting
        .apply_taken(doc, checked, part)
        .map_err(|(status, why)| Refusal::new(status, why))?;
    part.clear();
    Ok(update)
}

/// All of a document, as one update.
fn state_of(doc: &Doc) -> Vec<u8> {
    doc.transact().encode_state_as_update_v1(&StateVector::default())
}

/// A page that is written while it may be open ([`before_write`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Writing {
    /// The text to write in place of the caller's, with what others wrote.
    pub text: Option<String>,
    /// The document that text was made of, for [`after_write`]. None for a page that has none, or that goes on as it is.
    pub state: Option<Vec<u8>>,
}

/// The save of a document's own, on this thread.
pub(crate) struct OwnSave {
    key: String,
    /// The document as it is to be saved, and as [`before_write`] made it.
    state: Vec<u8>,
    /// The text that [`before_write`] gave for it.
    text: Option<String>,
    /// What the page's service made of that and wrote, once it had.
    written: Option<String>,
    /// Its row was stored with the page.
    pub stored: bool,
}

thread_local! {
    static OWN_SAVE: RefCell<Option<OwnSave>> = const { RefCell::new(None) };
}

/// Run `write`, which writes the page of `key` with `update#WikiPage`, as the save of its document `state`: what is written is
/// that with all that others wrote until the page is held ([`before_write`]), and the row is stored in the same transaction.
/// Out: what `write` answers, and what became of the save; the row is not stored for a page of a kind that service does not
/// merge.
pub(crate) fn own_save<T>(key: &str, state: Vec<u8>, write: impl FnOnce() -> T) -> (T, OwnSave) {
    let _of = moqui_core::watch::saves_document(key);
    let save = |state| OwnSave {
        key: key.to_string(),
        state,
        text: None,
        written: None,
        stored: false,
    };
    OWN_SAVE.with(|own| own.replace(Some(save(state))));
    let out = write();
    let own = OWN_SAVE.with(RefCell::take);
    (out, own.unwrap_or_else(|| save(Vec::new())))
}

/// The save `own` of the document of `key` failed. A file that is not undone with its transaction (in a folder, in a git
/// repository on disk) may have its text all the same: that is the document's then, and nobody's change of the file.
pub(crate) fn keep_written(key: &str, target: &WikiTarget, own: &OwnSave) -> Result<(), Error> {
    let Some(text) = own.written.as_ref().or(own.text.as_ref()) else {
        return Ok(());
    };
    let facade = entity()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let tx = facade.transactions_for(COLLAB_DOCUMENT)?;
    tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        let Some(row) = held_row(&facade, key, &target.wiki_page_id)? else {
            return Ok(());
        };
        let read = read_page(&target.wiki_page_id, target.on_database);
        let (_, file, version) = read.map_err(|why| moqui_lib::error::Error::new(why.message))?;
        if file != *text || has_text(&row, &file) {
            return Ok(());
        }
        let another = own.text.as_ref() != Some(text);
        become_text(&facade, key, row, &own.state, (text, another), version.as_deref())
            .map_err(|err| moqui_lib::error::Error::new(err.message()))
    })
    .map_err(Error::from)
}

/// The row of the document of `key`, held with that of its page for the rest of the transaction. None when either is not there.
fn held_row(
    facade: &moqui_core::entity::EntityFacade,
    key: &str,
    page_id: &str,
) -> Result<Option<moqui_core::entity::EntityValue>, moqui_lib::error::Error> {
    let page = facade
        .find("moqui.resource.wiki.WikiPage")?
        .eq("wikiPageId", Value::string(page_id))
        .for_update(true)
        .one()?;
    if page.is_none() {
        return Ok(None);
    }
    let row = facade.find(COLLAB_DOCUMENT)?.eq("documentKey", Value::string(key));
    row.for_update(true).one()
}

/// Whether `file` is the text that the document of `row` was last the same as.
pub(crate) fn has_text(row: &moqui_core::entity::EntityValue, file: &str) -> bool {
    row.get("baseTextHash").map(to_plain_string) == Some(text_hash(file))
}

/// `text`, what the document of `row` says, with what its page's `file` got past `update#WikiPage` since the two were the same:
/// both, where they changed one line, as nobody can be asked. The file's text when no change of the document is `open`. None
/// when there is nothing of the kind.
fn with_outside(row: &moqui_core::entity::EntityValue, file: &str, text: &str, open: bool) -> Option<String> {
    if has_text(row, file) {
        return None;
    }
    if !open || row.get("baseTextHash").map(to_plain_string) == Some(text_hash(text)) {
        return Some(file.to_string());
    }
    let base = row.get("baseText").filter(|base| !base.is_null()).map(to_plain_string);
    let base = base.map(|base| markdown::normal(&base));
    let both = markdown::merge_both(base.as_deref(), &markdown::normal(text), &markdown::normal(file));
    Some(both)
}

/// [`with_outside`] for the document itself. False when it stays as it is.
pub(crate) fn take_outside(
    doc: &Doc,
    row: &moqui_core::entity::EntityValue,
    file: &str,
    open: bool,
) -> Result<bool, Refusal> {
    let text = if open {
        markdown::render(doc).map_err(|why| Refusal::new(413, why))?
    } else {
        String::new()
    };
    let both = with_outside(row, file, &text, open);
    if let Some(both) = &both {
        markdown::rewrite(doc, both);
    }
    Ok(both.is_some())
}

/// A service is about to write `text` as the page of `key`, whose text is `file` now ([`file_now`]), and which it holds:
/// what others wrote in the document since goes into it, and with `base`, the text that the caller's was made from, what
/// the page has more than that. The save of the document itself comes here too: what it writes is made here ([`own_save`]).
/// What reads the same as before is written as the caller, or the file, has it. None when there is nothing to change or to
/// store.
///
/// # Errors
///
/// Someone's change is of the same lines: their names are in the message. Or the page is open and its document stays busy
/// for longer than [`LIVE_WITHIN`].
pub fn before_write(key: &str, file: &str, base: Option<&str>, text: &str) -> Result<Option<Writing>, Refusal> {
    let row = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let find = entity()?.find(COLLAB_DOCUMENT).map_err(Error::from)?;
        let row = find.eq("documentKey", Value::string(key)).for_update(true).one();
        row.map_err(Error::from)?
    };
    let doc = Doc::new();
    let mut nesting = nesting::Nesting::for_room(key);
    let mut read =
        |state: &[u8]| !state.is_empty() && merge_checked(key, Codec::Markdown, (&doc, &mut nesting), state).is_ok();
    if moqui_core::watch::saving_document(key) {
        let own = OWN_SAVE.with(|own| {
            own.borrow()
                .as_ref()
                .filter(|own| own.key == key)
                .map(|own| own.state.clone())
        });
        let (Some(row), Some(own)) = (row, own) else {
            return Ok(None);
        };
        if !read(&own) {
            return Err(Refusal::new(500, format!("co-edited {key}: its document is refused")));
        }
        // what was stored since it was written out: by a service that wrote the page, or by another server
        read(&bytes_of(&row, "stateData"));
        take_outside(&doc, &row, file, true)?;
        let now = markdown::render(&doc).map_err(|why| Refusal::new(413, why))?;
        let (text, state) = (markdown::as_written(file, &now), state_of(&doc));
        OWN_SAVE.with(|own| {
            if let Some(own) = &mut *own.borrow_mut() {
                own.text = Some(text.clone());
                own.state.clone_from(&state);
            }
        });
        return Ok(Some(Writing {
            text: Some(text),
            state: Some(state),
        }));
    }
    let present = markdown::normal(file);
    let mut wanted = markdown::normal(text);
    let mut merged = false;
    if let Some(base) = base.map(markdown::normal).filter(|base| *base != present) {
        let both = markdown::merge(&base, &present, &wanted);
        if !both.refused.is_empty() {
            let text = "Someone changed the same part of this page. Open the page, or read it again, and make your change anew.";
            return Err(Refusal::new(409, said(text)));
        }
        merged = both.text != wanted;
        wanted = both.text;
    }
    // the caller's words as it wrote them, and those of the page as that has them
    let as_written = |wanted: &str| markdown::as_written(text, &markdown::as_written(file, wanted));
    // a document that is not read is read from the page's text by who opens it next
    let Some(row) = row.filter(|row| read(&bytes_of(row, "stateData"))) else {
        return Ok(merged.then(|| Writing {
            text: Some(as_written(&wanted)),
            state: None,
        }));
    };
    let mut editors = stored_editors(key)?;
    if let Some(room) = room_of(key) {
        // what is in the open document alone is compared too, so a write waits for it, or is refused
        let Some(room) = held_within(&room, LIVE_WITHIN) else {
            return Err(Refusal::new(409, said(BUSY)));
        };
        editors.extend(room.unsaved.iter().cloned());
        let live = state_of(&room.doc);
        drop(room);
        read(&live);
    }
    take_outside(&doc, &row, file, !editors.is_empty())?;
    if wanted == present && !editors.is_empty() {
        // no change of the text: what others write goes on
        return Ok(merged.then(|| Writing {
            text: Some(file.to_string()),
            state: None,
        }));
    }
    let ours = markdown::render(&doc).map_err(|why| Refusal::new(413, why))?;
    let ours = markdown::normal(&ours);
    if ours != present && !editors.is_empty() {
        let both = markdown::merge(&present, &ours, &wanted);
        if !both.refused.is_empty() {
            return Err(same_part(&editors));
        }
        merged |= both.text != wanted;
        wanted = both.text;
    }
    Ok(Some(Writing {
        text: merged.then(|| as_written(&wanted)),
        state: Some(state_of(&doc)),
    }))
}

/// A service is about to write `text` as the whiteboard of `key`, whose page it holds and whose scene is `file` now. Two
/// drawings are not put together as two texts are, and an open board goes on from its own, so its next version would write
/// over this one. The save of the board itself is let through.
///
/// # Errors
///
/// The board is open on this server, or somebody's changes of it are in no version yet, on any server.
pub fn before_board_write(key: &str, file: &str, text: &str) -> Result<(), Refusal> {
    if text == file || moqui_core::watch::saving_document(key) {
        return Ok(());
    }
    // one who opens it from here on waits for this write (load_once)
    let text = if room_of(key).is_some() {
        "This whiteboard is open, or has changes that are in no version yet. Close it wherever it is open, wait a moment, and try again."
    } else if !stored_editors(key)?.is_empty() {
        // left by a server that ended, or by editors who may not save it any more: nothing makes their version by itself
        "This whiteboard has changes that are in no version yet. Open it and save it, close it wherever it is open, wait a moment, and try again."
    } else {
        return Ok(());
    };
    Err(Refusal::new(409, said(text)))
}

fn said(text: &str) -> String {
    moqui_core::l10n::localize(text).unwrap_or_else(|_| text.to_string())
}

/// What a writer is told of a page whose open document stays busy.
const BUSY: &str = "This page is open and busy just now, so nothing was saved. Wait a moment, and try again.";

/// Whether `refusal` is of a page whose open document stayed busy: a later try gets past it, unlike what others changed.
pub(crate) fn is_busy(refusal: &Refusal) -> bool {
    refusal.message == said(BUSY)
}

/// The refusal of a text that changes what `editors` changed.
fn same_part(editors: &BTreeSet<String>) -> Refusal {
    let me = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    let text = "${names} changed the same part of this page and it is not saved as a version yet. Open the page, or read it again, and make your change anew.";
    Refusal::new(409, said(text).replace("${names}", &called(&me, editors)))
}

/// What `viewer` is told the `editors` are called, in a row.
fn called(viewer: &str, editors: &BTreeSet<String>) -> String {
    names::ask(viewer, editors.iter().map(String::as_str));
    let name_of = |editor: &String| {
        let peer = serde_json::json!({"userId": editor, "name": names::public(editor)});
        let told = names::told(viewer, &peer).unwrap_or(peer);
        let name = told["name"].as_str().unwrap_or_default().to_string();
        Some(name).filter(|name| !name.is_empty())
    };
    let someone = || moqui_core::l10n::localize("Someone").unwrap_or_else(|_| "Someone".to_string());
    let names: Vec<String> = editors
        .iter()
        .map(|editor| name_of(editor).unwrap_or_else(someone))
        .collect();
    names.join(", ")
}

/// Lock `room` when it comes free within `within`.
fn held_within(room: &Mutex<Room>, within: Duration) -> Option<std::sync::MutexGuard<'_, Room>> {
    let started = Instant::now();
    loop {
        match room.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) if started.elapsed() < within => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(std::sync::TryLockError::WouldBlock) => return None,
        }
    }
}

/// The page of `key` was written as `text`, in the caller's transaction: its document, `state` of [`before_write`], becomes
/// that, and each server that has it open takes it from the row at its next tick once this is committed. By the save of the
/// document itself nobody's change is unsaved any more: all that is stored of anyone's is in it, as the page is held.
///
/// # Errors
///
/// When the row cannot be written.
pub fn after_write(key: &str, text: &str, version: Option<&str>, state: &[u8]) -> Result<(), Error> {
    OWN_SAVE.with(|own| {
        if let Some(own) = own.borrow_mut().as_mut().filter(|own| own.key == key) {
            own.written = Some(text.to_string());
        }
    });
    let facade = entity()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let row = facade
        .find(COLLAB_DOCUMENT)?
        .eq("documentKey", Value::string(key))
        .for_update(true)
        .one()?;
    let Some(mut row) = row else { return Ok(()) };
    let own = moqui_core::watch::saving_document(key);
    // the page's service may clean what it is given to write
    let given = OWN_SAVE.with(|save| {
        save.borrow()
            .as_ref()
            .is_some_and(|save| save.text.as_deref() == Some(text))
    });
    if own {
        row.set("lastSaveDate", now_value());
        row.set("meetingEditorNames", Value::Null);
        write_editors(&facade, key, &BTreeSet::new(), false)?;
    }
    become_text(&facade, key, row, state, (text, !(own && given)), version)?;
    if own {
        OWN_SAVE.with(|save| {
            if let Some(save) = &mut *save.borrow_mut() {
                save.stored = true;
            }
        });
    }
    #[cfg(test)]
    meanwhile("stored");
    // the room here reads the row at its next tick also when both were written in one millisecond
    let read_again = {
        let key = key.to_string();
        move || {
            if let Some(room) = room_of(&key) {
                lock(&room).stamp = None;
            }
        }
    };
    let tx = facade.transactions_for(COLLAB_DOCUMENT)?;
    if tx.in_transaction() {
        tx.on_commit(read_again)?;
    } else {
        read_again();
    }
    Ok(())
}

/// Store the document of `state` in `row`, with what that has besides, as the one of the page's `text`: made to say that when
/// it is `another`.
fn become_text(
    facade: &moqui_core::entity::EntityFacade,
    key: &str,
    row: moqui_core::entity::EntityValue,
    state: &[u8],
    (text, another): (&str, bool),
    version: Option<&str>,
) -> Result<(), Error> {
    let doc = Doc::new();
    let mut nesting = nesting::Nesting::for_room(key);
    let refused = |()| Error::new(format!("co-edited {key}: its stored state is refused"));
    merge_checked(key, Codec::Markdown, (&doc, &mut nesting), state).map_err(refused)?;
    if another {
        markdown::rewrite(&doc, text);
    }
    // one that is refused is not in the page either, and is written over
    let _ = merge_checked(key, Codec::Markdown, (&doc, &mut nesting), &bytes_of(&row, "stateData"));
    store_document(facade, row, &doc, text, version)
}

/// Store `doc` in `row` as the document of the page's `text`.
fn store_document(
    facade: &moqui_core::entity::EntityFacade,
    mut row: moqui_core::entity::EntityValue,
    doc: &Doc,
    text: &str,
    version: Option<&str>,
) -> Result<(), Error> {
    let state = state_of(doc);
    row.set("stateData", Value::Bytes(state));
    row.set("snapshotText", markdown::render(doc).map_or(Value::Null, Value::string));
    set_base(&mut row, Codec::Markdown, text, version);
    row.update(facade)?;
    Ok(())
}

/// The page's file was changed past `update#WikiPage`: its stored document takes that in ([`with_outside`]), so that another
/// server that has it open still has the same one, and a room here takes it from the row. False when the row has no document to
/// keep.
pub(crate) fn adopt(key: &str, page_id: &str, on_database: bool) -> Result<bool, Error> {
    let facade = entity()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let tx = facade.transactions_for(COLLAB_DOCUMENT)?;
    tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        let Some(row) = held_row(&facade, key, page_id)? else {
            return Ok(false);
        };
        let refused = |why: String| moqui_lib::error::Error::new(why);
        let doc = Doc::new();
        let mut nesting = nesting::Nesting::for_room(key);
        let state = bytes_of(&row, "stateData");
        if state.is_empty() {
            return Ok(false);
        }
        merge_checked(key, Codec::Markdown, (&doc, &mut nesting), &state)
            .map_err(|()| refused(format!("co-edited {key}: its stored state is refused")))?;
        // the file as it is now that the page is held: who saved it meanwhile has stored the document of it
        let (_, file, version) = read_page(page_id, on_database).map_err(|why| refused(why.message))?;
        let open = !editors_of(&facade, key)?.is_empty();
        if take_outside(&doc, &row, &file, open).map_err(|why| refused(why.message))? {
            store_document(&facade, row, &doc, &file, version.as_deref())?;
        }
        Ok(true)
    })
    .map_err(Error::from)
}
