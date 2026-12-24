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

use std::time::Instant;

use moqui_lib::markdown::{sections, Section};
use serde_json::Value as Json;

use super::*;

/// How long after its last such change a document with no one in it waits for another before it is saved and closed.
pub(crate) const HOLD: Duration = Duration::from_secs(60);
/// How long a service that writes a page waits for its open document, which another thread may hold while that waits for
/// the page.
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
            level: section.level,
            revision: text_hash(words)[..8].to_string(),
            start: section.start,
            body: section.body,
            end: section.end,
        }
    };
    sections(text).into_iter().map(of).collect()
}

/// The part of `text` that `name` names: as [`named`] calls it, with or without the marks of a heading.
fn part_of<'a>(parts: &'a [Named], name: &str) -> Option<&'a Named> {
    let bare = name.trim().trim_start_matches('#').trim();
    let found = parts.iter().find(|part| part.name == bare);
    found.or_else(|| {
        let mut alike = parts.iter().filter(|part| part.name.eq_ignore_ascii_case(bare));
        alike.next().filter(|_| alike.next().is_none())
    })
}

/// What the part of `text` that `name` names is called there.
pub(crate) fn section_name(text: &str, name: &str) -> Option<String> {
    part_of(&named(text), name).map(|part| part.name.clone())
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
    /// The text as it is now, and the names of the parts that are another by it. `before` is the text it was made on, when
    /// it was changed.
    Written {
        text: String,
        changed: Vec<String>,
        before: Option<String>,
    },
    /// Nothing: the text as it is now, for the caller to make its changes anew.
    Moved { text: String, moved: Vec<Moved> },
}

fn wrong(change: usize, why: impl std::fmt::Display) -> Refusal {
    Refusal::new(400, format!("change {change}: {why}"))
}

/// `text` with `piece` put in at `at` as blocks of its own.
fn put_in(text: &str, at: usize, piece: &str) -> String {
    let (before, after) = (text[..at].trim_end(), text[at..].trim_start_matches(['\n', '\r']));
    let parts = [before, piece.trim_matches(['\n', '\r']), after];
    let parts: Vec<&str> = parts.into_iter().filter(|part| !part.trim().is_empty()).collect();
    parts.join("\n\n") + "\n"
}

/// `text` with `changes` made in their order, all or none.
pub(crate) fn changed(text: &str, changes: &[Json]) -> Result<Result<String, Vec<Moved>>, Refusal> {
    if changes.len() > MOST {
        return Err(Refusal::new(400, format!("give at most {MOST} changes")));
    }
    let read = named(text);
    let mut now = text.to_string();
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
        let mut stale = |why: String| {
            moved.push(Moved {
                change: number,
                section: section.clone().unwrap_or_default(),
                why,
            });
        };
        // the revision is of the page as it was read, before the changes of this call
        if let Some(revision) = words("revision")? {
            let Some(name) = &section else {
                return Err(wrong(number, "a revision goes with a section"));
            };
            if part_of(&read, name).is_none_or(|part| part.revision != revision.trim()) {
                stale("the section is another since you read it".to_string());
                continue;
            }
        }
        let parts = named(&now);
        let part = match &section {
            None => None,
            Some(name) => match part_of(&parts, name) {
                Some(part) => Some(part.clone()),
                None => {
                    stale("there is no such section now".to_string());
                    continue;
                }
            },
        };
        let delete = given("delete").is_some_and(|value| value == true || value == "true");
        let (find, replace, insert, text) = (words("find")?, words("replace")?, words("insert")?, words("text")?);
        let kinds = [find.is_some(), insert.is_some(), text.is_some(), delete];
        if kinds.iter().filter(|kind| **kind).count() != 1 {
            return Err(wrong(
                number,
                "give one of find (with replace), insert, text (with section and revision) or delete (with section and revision)",
            ));
        }
        if let Some(find) = find {
            let Some(replace) = replace else {
                return Err(wrong(number, "find goes with replace, which may be empty"));
            };
            if find.trim().is_empty() {
                return Err(wrong(number, "find is empty"));
            }
            let (from, to) = part.as_ref().map_or((0, now.len()), |part| (part.start, part.end));
            let mut places = now[from..to].match_indices(&find).map(|(at, _)| from + at);
            match (places.next(), places.next()) {
                (Some(at), None) => now.replace_range(at..at + find.len(), &replace),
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
            let (body, end) = part.map_or((0, now.len()), |part| (part.body, part.end));
            now = put_in(&now, if first { body } else { end }, &insert);
        } else {
            let Some(part) = part else {
                return Err(wrong(number, "say which section"));
            };
            if given("revision").is_none() {
                return Err(wrong(number, "give the section's revision, as you read it"));
            }
            let from = if delete { part.start } else { part.body };
            let mut text = text.unwrap_or_default();
            // one that gives the section with its heading does not want that twice
            let heading = now[part.start..part.body].trim();
            if let Some(rest) = text.trim_start().strip_prefix(heading).filter(|_| part.level > 0) {
                if rest.trim_start_matches([' ', '\t']).is_empty()
                    || rest.trim_start_matches([' ', '\t']).starts_with('\n')
                {
                    text = rest.to_string();
                }
            }
            now = put_in(&format!("{}{}", &now[..from], &now[part.end..]), from, &text);
        }
    }
    Ok(if moved.is_empty() { Ok(now) } else { Err(moved) })
}

/// What `changes` would come to on the page of `key` as it is now, for `user_id`, who may change it. Nothing is written.
///
/// # Errors
///
/// As [`edit_page`].
pub fn preview_page(key: &str, user_id: &str, changes: &[Json]) -> Result<PageEdit, Refusal> {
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
            PageEdit::Written {
                changed: parts_changed(&text, &wanted),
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

/// The parts of `now` that `before` does not have as they are, by their names in `now`.
fn parts_changed(before: &str, now: &str) -> Vec<String> {
    let mut known: Vec<(String, String)> = named(before)
        .into_iter()
        .map(|part| (part.name, part.revision))
        .collect();
    let mut out = Vec::new();
    for part in named(now) {
        match known
            .iter()
            .position(|(name, revision)| *name == part.name && *revision == part.revision)
        {
            Some(at) => {
                known.remove(at);
            }
            None => out.push(part.name),
        }
    }
    out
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
            let room = lock(&room);
            (room.target.clone(), room.target.codec.render(&room.doc))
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
            agents::note(key, user_id, &page.text, &[], Some(working))?;
        }
        return Ok(PageEdit::Written {
            text: page.text,
            changed: Vec::new(),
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
    let (target, ..) = read_page(page_id, access.on_database)?;
    if matches!(target.codec, Codec::Board) {
        return Err(Refusal::new(
            400,
            "that page is a whiteboard: change it with board_change",
        ));
    }
    if !target.markdown {
        return Err(Refusal::new(400, "only a Markdown page is changed this way"));
    }
    let shared = loop {
        let room = load(key, page_id, access.on_database)?;
        if !lock(&room).closed {
            break room;
        }
    };
    let mut guard = lock(&shared);
    if guard.closed {
        return Err(Refusal::new(409, "the page just closed: try again"));
    }
    let editor = agent_tools::editor_key(user_id);
    let mut unsaved = guard.unsaved.clone();
    unsaved.insert(editor.clone());
    // what the call comes to, made on the document as it is once what others stored is in it
    let mut made: Result<(PageEdit, Vec<u8>), Refusal> = Err(Refusal::new(500, "the page was not read"));
    let room = &mut *guard;
    let written = {
        let codec = room.target.codec;
        let mut edit = |doc: &Doc, nesting: &mut nesting::Nesting| {
            made = change_text(codec, (doc, nesting), &mut *work, |text| match working {
                Some(working) => working.check(text),
                None => Ok(()),
            });
            matches!(&made, Ok((_, update)) if !update.is_empty())
        };
        write_row(
            key,
            (codec, &room.doc, &mut room.nesting),
            (Stored::Merge, room.stamp),
            None,
            None,
            (&unsaved, &room.meeting_names),
            Some(&editor),
            Some(&mut edit),
        )
    };
    let update = match &made {
        Ok((_, update)) if !update.is_empty() => Some(update.clone()),
        _ => None,
    };
    let stored = match written {
        Ok(written) => {
            wrote(key, room, written);
            true
        }
        // the document has it all the same, and is stored by the next tick
        Err(err) if update.is_some() => {
            tracing::error!("co-edited {key}: an edit is not stored yet: {}", err.message());
            false
        }
        Err(err) => return Err(err.into()),
    };
    if update.is_some() {
        room.touched();
        if stored {
            room.dirty = None;
        }
        room.unsaved = unsaved;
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
    if let PageEdit::Written { text, changed, .. } = &edit {
        agents::note(key, user_id, text, changed, working)?;
        if !changed.is_empty() {
            tell_watches(key, user_id);
        }
    }
    Ok(edit)
}

/// Make the change `work` in the document, once all of it holds. Out: what came of it, and the update for its clients, empty when
/// it has none.
fn change_text(
    codec: Codec,
    (doc, nesting): (&Doc, &mut nesting::Nesting),
    work: Work<'_>,
    check: impl Fn(&str) -> Result<(), Refusal>,
) -> Result<(PageEdit, Vec<u8>), Refusal> {
    let text = codec.render(doc).map_err(|why| Refusal::new(413, why))?;
    let wanted = match work(&text)? {
        Ok(wanted) => markdown::normal(&wanted),
        Err(moved) => return Ok((PageEdit::Moved { text, moved }, Vec::new())),
    };
    check(&wanted)?;
    let changed = parts_changed(&text, &wanted);
    let update = if wanted == text {
        Vec::new()
    } else {
        rewritten(codec, (doc, nesting), &wanted)?
    };
    let now = codec.render(doc).map_err(|why| Refusal::new(413, why))?;
    let edit = PageEdit::Written {
        before: (!update.is_empty()).then_some(text),
        text: now,
        changed,
    };
    Ok((edit, update))
}

/// Make the document `text`, tried on a copy first. Out: the update that did it.
fn rewritten(codec: Codec, (doc, nesting): (&Doc, &mut nesting::Nesting), text: &str) -> Result<Vec<u8>, Refusal> {
    let too_large = || Refusal::new(413, format!("the document is larger than {} bytes", max_state_bytes()));
    if text.len() > max_state_bytes() {
        return Err(too_large());
    }
    let copy = Doc::new();
    let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
    let update = yrs::Update::decode_v1(&state).map_err(|err| Refusal::new(500, format!("not read: {err}")))?;
    let applied = copy.transact_mut().apply_update(update);
    applied.map_err(|err| Refusal::new(500, format!("not read: {err}")))?;
    let before = copy.transact().state_vector();
    markdown::rewrite(&copy, text);
    let same = markdown::render(&copy).is_ok_and(|now| markdown::normal(&now) == markdown::normal(text));
    if !same {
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
        .apply(doc, checked)
        .map_err(|(status, why)| Refusal::new(status, why))?;
    Ok(update)
}

/// A page that is written while it may be open ([`before_write`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Writing {
    /// The text to write in place of the caller's, with what others wrote and is in no version yet.
    pub text: Option<String>,
    /// The document that text was made of, for [`after_write`].
    pub state: Vec<u8>,
}

/// A service is about to write `text` as the page of `key`, whose file has `base` now, and which it holds: what others
/// wrote in the document since `base` goes into it. None when the page has no document, or is written by the save of it.
///
/// # Errors
///
/// Someone's change that is in no version yet is of the same lines: their names are in the message.
pub fn before_write(key: &str, base: &str, text: &str) -> Result<Option<Writing>, Refusal> {
    if moqui_core::watch::saving_document(key) {
        return Ok(None);
    }
    let Some(row) = stored(key)? else { return Ok(None) };
    let doc = Doc::new();
    let mut nesting = nesting::Nesting::for_room(key);
    // one that is not read is read from the page's text by who opens it next
    let read = |doc: &Doc, nesting: &mut nesting::Nesting, state: &[u8]| {
        merge_checked(key, Codec::Markdown, (doc, nesting), state).is_ok()
    };
    let state = bytes_of(&row, "stateData");
    if state.is_empty() || !read(&doc, &mut nesting, &state) {
        return Ok(None);
    }
    let mut editors = stored_editors(key)?;
    if let Some(live) = room_of(key).and_then(|room| {
        let room = held_within(&room, LIVE_WITHIN)?;
        editors.extend(room.unsaved.iter().cloned());
        let live = room.doc.transact().encode_state_as_update_v1(&StateVector::default());
        Some(live)
    }) {
        read(&doc, &mut nesting, &live);
    }
    let base = markdown::normal(base);
    let wanted = markdown::normal(text);
    if wanted == base && !editors.is_empty() {
        // no change of the text: what others write goes on
        return Ok(None);
    }
    let ours = markdown::render(&doc).map_err(|why| Refusal::new(413, why))?;
    let mut merged = None;
    if ours != base && !editors.is_empty() {
        let both = markdown::merge(&base, &ours, &wanted);
        if !both.refused.is_empty() {
            let me = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
            let who = called(&me, &editors);
            return Err(Refusal::new(409, moqui_core::l10n::localize(
                "${names} changed the same part of this page and it is not saved as a version yet. Open the page, or read it again, and make your change anew.")
                .unwrap_or_default()
                .replace("${names}", &who)));
        }
        merged = Some(both.text);
    }
    let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
    Ok(Some(Writing { text: merged, state }))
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
/// that, and each server that has it open takes it from the row at its next tick once this is committed.
///
/// # Errors
///
/// When the row cannot be written.
pub fn after_write(key: &str, text: &str, version: Option<&str>, state: &[u8]) -> Result<(), Error> {
    let facade = entity()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let row = facade
        .find(COLLAB_DOCUMENT)?
        .eq("documentKey", Value::string(key))
        .for_update(true)
        .one()?;
    let Some(row) = row else { return Ok(()) };
    become_text(&facade, key, row, state, text, version)?;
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

/// Make the document of `state` say `text` and store it in `row`, with what that has besides.
fn become_text(
    facade: &moqui_core::entity::EntityFacade,
    key: &str,
    mut row: moqui_core::entity::EntityValue,
    state: &[u8],
    text: &str,
    version: Option<&str>,
) -> Result<(), Error> {
    let doc = Doc::new();
    let mut nesting = nesting::Nesting::for_room(key);
    let refused = |()| Error::new(format!("co-edited {key}: its stored state is refused"));
    merge_checked(key, Codec::Markdown, (&doc, &mut nesting), state).map_err(refused)?;
    markdown::rewrite(&doc, text);
    merge_checked(key, Codec::Markdown, (&doc, &mut nesting), &bytes_of(&row, "stateData")).map_err(refused)?;
    let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
    row.set("stateData", Value::Bytes(state));
    row.set(
        "snapshotText",
        markdown::render(&doc).map_or(Value::Null, Value::string),
    );
    row.set("baseTextHash", Value::string(text_hash(text)));
    if let Some(version) = version {
        row.set("baseVersionName", Value::string(version));
    }
    row.update(facade)?;
    Ok(())
}

/// The page's text was changed outside co-editing with no change open: its stored document becomes that text, so another
/// server that has it open still has the same one. False when the row has no document to keep.
pub(crate) fn adopt(key: &str, page_id: &str, text: &str, version: Option<&str>) -> Result<bool, Error> {
    let facade = entity()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let tx = facade.transactions_for(COLLAB_DOCUMENT)?;
    tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        let page = facade
            .find("moqui.resource.wiki.WikiPage")?
            .eq("wikiPageId", Value::string(page_id))
            .for_update(true)
            .one()?;
        let row = facade
            .find(COLLAB_DOCUMENT)?
            .eq("documentKey", Value::string(key))
            .for_update(true)
            .one()?;
        let Some(row) = row.filter(|_| page.is_some()) else {
            return Ok(false);
        };
        let state = bytes_of(&row, "stateData");
        if state.is_empty() {
            return Ok(false);
        }
        // another server was first, or someone edits it again
        let same = row.get("baseTextHash").map(to_plain_string) == Some(text_hash(text));
        if !same && editors_of(&facade, key)?.is_empty() {
            become_text(&facade, key, row, &state, text, version)?;
        }
        Ok(true)
    })
    .map_err(Error::from)
}
