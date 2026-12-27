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

//! Make activity (plans/archive/Dev-HEMP.md H35): the notes of a board as activities of a story, each note linked to
//! the one made from it, the story and the board in one change set. Which notes, their order and their words are the
//! board screen's (`Boards.js`, `makeActivities`).

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::Value as Json;

use super::changes::{self, FileChange};
use super::ids::new_id;
use super::place::story::add_row_text;
use super::story::{story_of, Fields};
use super::{file_ref, given, outline_of, taken_ids, valid_name};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(add_activities), add_activities)
}

/// An activity to add, and the link that stands in the board's text for the one to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Note {
    fields: Fields,
    link: String,
}

impl Note {
    fn of(item: &Json) -> Self {
        let field = |name: &str| {
            item.get(name)
                .and_then(Json::as_str)
                .map(|value| value.split_whitespace().collect::<Vec<_>>().join(" "))
        };
        Self {
            fields: Fields {
                actors: field("actors"),
                condition: field("condition"),
                action: field("action"),
                phase: field("phase"),
            },
            link: field("link").unwrap_or_default(),
        }
    }
}

/// `text`, a story, with an activity of each of `ids` and `notes` in their order below the row `previous` as the lanes
/// show it, first for none.
fn add_notes_text(text: &str, ids: &[String], notes: &[Note], previous: &str) -> Result<String, LibError> {
    let mut out = text.to_string();
    let mut previous = previous;
    for (id, note) in ids.iter().zip(notes) {
        if note.fields.action.as_deref().unwrap_or_default().is_empty() {
            return Err(LibError::new("write what the actor does (the action) for each note"));
        }
        out = add_row_text(&out, id, previous, &note.fields)?;
        previous = id;
    }
    Ok(out)
}

/// `board`, a board's text, with the link of each note the one to its activity of `story` (`my-site:story/Pack`).
///
/// # Errors
///
/// Returns an error when a note's link is not in the text once: then it is no text made for these notes.
fn link_notes_text(board: &str, story: &str, ids: &[String], notes: &[Note]) -> Result<String, LibError> {
    let mut out = board.to_string();
    for (id, note) in ids.iter().zip(notes) {
        let placed = Json::from(note.link.as_str()).to_string();
        if note.link.is_empty() || out.matches(&placed).count() != 1 {
            return Err(LibError::new("the board does not have each note once"));
        }
        out = out.replace(&placed, &Json::from(format!("hemp:{story}#{id}")).to_string());
    }
    Ok(out)
}

/// `add#HempActivities`: the `activities` added to the story in their order below the row `previousSiblingId`, and with
/// `boardPath` the board's new text `boardText`, read at `boardHash` (none for a new board), in which the `link` of each
/// is made the link to it: one change set.
fn add_activities(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    if text(parameters, "hash").trim().is_empty() {
        return Err(LibError::new("give the hash of the story as it was read"));
    }
    let (set, path, loaded) = story_of(&context, parameters)?;
    let notes: Vec<Note> = match parameters.get("activities").map(moqui_lib::json::to_json) {
        Some(Json::Array(items)) => items.iter().map(Note::of).collect(),
        _ => Vec::new(),
    };
    if notes.is_empty() {
        return Err(LibError::new("no activity to add"));
    }
    let mut taken = taken_ids(&context, &set, &path, &outline_of(&loaded.text)?);
    let mut ids = Vec::new();
    for _ in &notes {
        let id = new_id('a', &taken)?;
        taken.insert(id.clone());
        ids.push(id);
    }
    let new = add_notes_text(&loaded.text, &ids, &notes, text(parameters, "previousSiblingId").trim())?;
    let mut files = vec![FileChange::update(
        &set.root_id,
        &set.relative(&path),
        &loaded.hash,
        new,
    )];
    if given(parameters, "boardPath") {
        let board = text(parameters, "boardPath");
        let name = board
            .strip_prefix("board/")
            .or_else(|| board.strip_prefix("outline/"))
            .and_then(|name| name.strip_suffix(".excalidraw"));
        if !name.is_some_and(valid_name) {
            return Err(LibError::new(format!("{board} is no board")));
        }
        let story = format!("{}:{}", set.component, file_ref(&path));
        let new = link_notes_text(&text(parameters, "boardText"), &story, &ids, &notes)?;
        let (at, hash) = (set.relative(&board), text(parameters, "boardHash"));
        files.push(if hash.is_empty() {
            FileChange::create(&set.root_id, &at, new)
        } else {
            FileChange::update(&set.root_id, &at, &hash, new)
        });
    }
    let mut out = changes::commit(&context, files)?;
    out.insert("ids".into(), json_value(&ids));
    out.insert(
        "reference".into(),
        Value::string(format!("{}:{}", set.component, file_ref(&path))),
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const STORY: &str = "<process-story title=\"Pack\">\n    <activity id=\"a1\" actors=\"Packer\"><action>packs</action></activity>\n    <activity id=\"a2\"><action>ships</action></activity>\n</process-story>\n";

    fn notes() -> Vec<Note> {
        [
            json!({"actors": "Clerk", "condition": "If it\n is late", "action": "calls", "link": "hemp:new:1"}),
            json!({"action": "signs <it>", "link": "hemp:new:2"}),
        ]
        .iter()
        .map(Note::of)
        .collect()
    }

    #[test]
    fn notes_become_activities_in_their_order() {
        let ids = ["b1".to_string(), "b2".to_string()];
        let made = add_notes_text(STORY, &ids, &notes(), "a1").unwrap();
        let first = "    <activity id=\"b1\" actors=\"Clerk\">\n        <condition>If it is late</condition>\n        <action>calls</action>\n    </activity>\n";
        let second = "    <activity id=\"b2\"><action>signs &lt;it&gt;</action></activity>\n";
        let at = STORY.find("    <activity id=\"a2\"").unwrap();
        assert_eq!(made, format!("{}{first}{second}{}", &STORY[..at], &STORY[at..]));
        let mut empty = notes();
        empty[1].fields.action = Some(String::new());
        assert!(add_notes_text(STORY, &ids, &empty, "a1").is_err());
    }

    #[test]
    fn each_note_is_linked_to_its_own_activity() {
        let ids = ["b1".to_string(), "b2".to_string()];
        let board =
            "{\"elements\":[\n{\"id\":\"n2\",\"link\":\"hemp:new:2\"},\n{\"id\":\"n1\",\"link\":\"hemp:new:1\"}\n]}\n";
        let linked = link_notes_text(board, "site:story/Pack", &ids, &notes()).unwrap();
        assert_eq!(
            linked,
            "{\"elements\":[\n{\"id\":\"n2\",\"link\":\"hemp:site:story/Pack#b2\"},\n{\"id\":\"n1\",\"link\":\"hemp:site:story/Pack#b1\"}\n]}\n"
        );
        assert!(link_notes_text("{\"elements\":[]}", "site:story/Pack", &ids, &notes()).is_err());
    }
}
