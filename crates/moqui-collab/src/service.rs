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

//! `org.moqui.resource.CollabServices`: a co-edited document (the crate root) saved as a version of its record now, and
//! its open state, for the editor's screen.

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_core::rust_service;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, save_document)?;
    rust_service!(map, save_meeting_board)?;
    rust_service!(map, get_document)?;
    rust_service!(map, recheck_meeting_boards)?;
    rust_service!(map, append_markdown)?;
    rust_service!(map, get_board)?;
    rust_service!(map, edit_board)?;
    rust_service!(map, get_page)?;
    rust_service!(map, edit_page)?;
    rust_service!(map, merge_page_text)?;
    rust_service!(map, store_page_text)?;
    Ok(())
}

/// `append#CollabMarkdown`: append a markdown text to a wiki page open in the co-editor on this server, as the current
/// user (`crate::append`). Out: `appended`, false when the page is not open here (the caller writes the page).
fn append_markdown(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut out = BTreeMap::new();
    let (Some(key), Some(markdown)) = (text(parameters, "documentKey"), text(parameters, "markdown")) else {
        ExecutionContext::with_current(|ec| ec.message().add_error("documentKey and markdown are required"));
        return Ok(out);
    };
    let user_id = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    if user_id.is_empty() {
        ExecutionContext::with_current(|ec| ec.message().add_error("A page is changed by a signed-in user"));
        return Ok(out);
    }
    match crate::append(&key, &user_id, &markdown) {
        Ok(appended) => {
            out.insert("appended".to_string(), Value::Bool(appended));
        }
        Err(refusal) => {
            ExecutionContext::with_current(|ec| ec.message().add_error(refusal.message));
        }
    }
    Ok(out)
}

/// The document key, the current user and the call's leg of a board's service.
fn board_call(
    parameters: &BTreeMap<String, Value>,
) -> Result<(String, String, Option<crate::Meeting>), crate::Refusal> {
    let key = text(parameters, "documentKey").ok_or_else(|| crate::Refusal::new(400, "documentKey is required"))?;
    let user_id = moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| crate::Refusal::new(401, "log in to open a board"))?;
    let meeting = match (text(parameters, "callSessionId"), text(parameters, "callLegId")) {
        (Some(call_id), Some(leg_id)) => Some(crate::Meeting {
            call_id,
            leg_id,
            user_id: user_id.clone(),
            credential: None,
        }),
        _ => None,
    };
    Ok((key, user_id, meeting))
}

/// `get#CollabBoard`: a board's scene as it is now (`crate::read_board`). Out: `scene`, `canEdit`.
fn get_board(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut out = BTreeMap::new();
    let read =
        board_call(parameters).and_then(|(key, user_id, meeting)| crate::read_board(&key, &user_id, meeting.as_ref()));
    match read {
        Ok((scene, can_edit)) => {
            out.insert("scene".to_string(), Value::string(scene));
            out.insert("canEdit".to_string(), Value::Bool(can_edit));
        }
        Err(refusal) => {
            ExecutionContext::with_current(|ec| ec.message().add_error(refusal.message));
        }
    }
    Ok(out)
}

/// `edit#CollabBoard`: whole elements put on a board (`crate::edit_board`). Out: `elementList` as written, or
/// `changedIdList`, what someone changed since the caller read the board, when nothing was written.
fn edit_board(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut out = BTreeMap::new();
    let elements = match parameters.get("elementList").map(moqui_lib::json::to_json) {
        Some(serde_json::Value::Array(elements)) => elements,
        _ => Vec::new(),
    };
    let edited = board_call(parameters)
        .and_then(|(key, user_id, meeting)| crate::edit_board(&key, &user_id, &elements, meeting.as_ref()));
    match edited {
        Ok(crate::BoardEdit::Written(elements)) => {
            let written = elements.iter().map(moqui_lib::json::from_json).collect();
            out.insert("elementList".to_string(), Value::List(written));
        }
        Ok(crate::BoardEdit::ChangedSince(ids)) => {
            let ids = ids.into_iter().map(Value::string).collect();
            out.insert("changedIdList".to_string(), Value::List(ids));
        }
        Err(refusal) => {
            ExecutionContext::with_current(|ec| ec.message().add_error(refusal.message));
        }
    }
    Ok(out)
}

fn refused(refusal: crate::Refusal) {
    ExecutionContext::with_current(|ec| ec.message().add_error(refusal.message));
}

fn map<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Map(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
    )
}

/// The parts of a page, the agents at it and the people whose own changes are in no version yet, as `get#CollabPage` and
/// `edit#CollabPage` answer them.
fn page_parts(key: &str, text: &str) -> Result<[(String, Value); 3], crate::Refusal> {
    let sections = crate::page::named(text)
        .into_iter()
        .filter(|part| part.level > 0 || part.end > part.start);
    let sections = sections.map(|part| {
        map([
            ("section", Value::string(part.name)),
            ("level", Value::I64(i64::try_from(part.level).unwrap_or(0))),
            ("revision", Value::string(part.revision)),
            ("heading", Value::string(&text[part.start..part.body])),
            ("text", Value::string(&text[part.body..part.end])),
        ])
    });
    let own = crate::agents::own_key()?;
    let agents = crate::agents::at([key])?.remove(key).unwrap_or_default();
    let agents = agents.into_iter().map(|one| {
        map([
            ("own", Value::Bool(own.as_ref() == Some(&one.agent_key))),
            ("agent", Value::string(one.agent)),
            ("userId", Value::string(one.user_id)),
            ("section", Value::string(one.section)),
            ("taken", Value::Bool(one.taken)),
            (
                "untilDate",
                jiff::Timestamp::from_millisecond(one.until).map_or(Value::Null, Value::Timestamp),
            ),
        ])
    });
    let editors = crate::page::being_edited_by(key)?;
    let people = editors
        .iter()
        .filter(|editor| crate::user_of(editor) == editor.as_str());
    Ok([
        ("sectionList".to_string(), Value::List(sections.collect())),
        ("agentList".to_string(), Value::List(agents.collect())),
        (
            "editorIdList".to_string(),
            Value::List(people.map(Value::string).collect()),
        ),
    ])
}

fn page_call(parameters: &BTreeMap<String, Value>) -> Result<(String, String), crate::Refusal> {
    let key = text(parameters, "documentKey").ok_or_else(|| crate::Refusal::new(400, "documentKey is required"))?;
    let user_id = moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty());
    let user_id = user_id.ok_or_else(|| crate::Refusal::new(401, "log in to open a page"))?;
    Ok((key, user_id))
}

/// `get#CollabPage`: a wiki page's text as it is now (`crate::page::read_page_text`), its parts and the agents at it.
fn get_page(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Result<BTreeMap<String, Value>, LibError> {
    let read = page_call(parameters).and_then(|(key, user_id)| {
        if is_true(parameters, "onlyEdited") && crate::page::being_edited_by(&key)?.is_empty() {
            return Ok(BTreeMap::new());
        }
        let page = crate::page::read_page_text(&key, &user_id)?;
        let mut out: BTreeMap<String, Value> = page_parts(&key, &page.text)?.into();
        out.insert("canEdit".to_string(), Value::Bool(page.can_edit));
        out.insert("markdown".to_string(), Value::Bool(page.markdown));
        out.insert("text".to_string(), Value::string(page.text));
        Ok(out)
    });
    Ok(read.unwrap_or_else(|refusal| {
        refused(refusal);
        BTreeMap::new()
    }))
}

/// `edit#CollabPage`: changes made on a wiki page (`crate::page::edit_page`). Out: the page's text and parts as they are
/// then, with `changedSectionList`, or `movedList` when nothing was written.
fn edit_page(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let changes = match parameters.get("changeList").map(moqui_lib::json::to_json) {
        Some(serde_json::Value::Array(changes)) => changes,
        _ => Vec::new(),
    };
    let working = match parameters.get("workingOn") {
        None | Some(Value::Null) => None,
        Some(section) => Some(crate::agents::Working {
            section: to_plain_string(section),
            minutes: text(parameters, "workingMinutes").and_then(|minutes| minutes.parse().ok()),
        }),
    };
    let preview = is_true(parameters, "previewOnly");
    let texts = |name: &str, one: &str, other: &str| match parameters.get(name) {
        Some(Value::Map(texts)) => {
            let of = |name: &str| texts.get(name).filter(|value| !value.is_null()).map(to_plain_string);
            Some((of(one).unwrap_or_default(), of(other).unwrap_or_default()))
        }
        _ => None,
    };
    let back = texts("takeBack", "before", "after");
    let rewrite = texts("rewrite", "from", "to");
    let of_rewrite = |name: &str| match parameters.get("rewrite") {
        Some(Value::Map(given)) => given.get(name).filter(|value| !value.is_null()).map(to_plain_string),
        _ => None,
    };
    let edited = page_call(parameters).and_then(|(key, user_id)| {
        let mut left = Vec::new();
        let edit = match (&back, &rewrite) {
            (Some((before, after)), _) => {
                let (edit, kept) = crate::page::take_back(&key, &user_id, before, after)?;
                left = kept.into_iter().map(Value::string).collect();
                edit
            }
            (None, Some((from, to))) => {
                // with no text it was made of, all of the page would be there twice
                if of_rewrite("from").is_none() {
                    let text = "Read the page again, then edit it.";
                    let text = moqui_core::l10n::localize(text).unwrap_or_else(|_| text.to_string());
                    return Err(crate::Refusal::new(400, text));
                }
                let section = of_rewrite("section");
                let made = crate::page::Rewrite {
                    section: section.as_deref(),
                    from,
                    to,
                    mine: of_rewrite("mine").as_deref() == Some("true"),
                };
                let (edit, both) = crate::page::put_together(&key, &user_id, made)?;
                left = both.into_iter().map(Value::string).collect();
                edit
            }
            _ if preview => crate::page::preview_page(&key, &user_id, &changes, working.as_ref())?,
            _ => crate::page::edit_page(&key, &user_id, &changes, working.as_ref())?,
        };
        let (mut was, mut gone) = (None, Vec::new());
        let (now, name, list) = match edit {
            crate::page::PageEdit::Written {
                text,
                changed,
                removed,
                before,
            } => {
                was = before;
                gone = removed.into_iter().map(Value::string).collect();
                (
                    text,
                    "changedSectionList",
                    changed.into_iter().map(Value::string).collect(),
                )
            }
            crate::page::PageEdit::Moved { text, moved } => {
                let list = moved.into_iter().map(|one| {
                    map([
                        ("change", Value::I64(i64::try_from(one.change).unwrap_or(0))),
                        ("section", Value::string(one.section)),
                        ("why", Value::string(one.why)),
                    ])
                });
                (text, "movedList", list.collect())
            }
        };
        let mut out: BTreeMap<String, Value> = page_parts(&key, &now)?.into();
        out.insert(name.to_string(), Value::List(list));
        out.insert("removedSectionList".to_string(), Value::List(gone));
        out.insert("beforeText".to_string(), was.map_or(Value::Null, Value::string));
        out.insert("leftList".to_string(), Value::List(left));
        out.insert("text".to_string(), Value::string(now));
        Ok(out)
    });
    Ok(edited.unwrap_or_else(|refusal| {
        refused(refusal);
        BTreeMap::new()
    }))
}

/// `merge#CollabPageText`: what others write in a page's document goes into a text about to be written as the page
/// (`crate::page::before_write`), or a whiteboard about to be written is refused while others draw on it
/// (`crate::page::before_board_write`).
fn merge_page_text(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let whole = |name: &str| {
        parameters
            .get(name)
            .filter(|value| !value.is_null())
            .map(to_plain_string)
    };
    let key = text(parameters, "documentKey").unwrap_or_default();
    // the caller holds the page: its file is read now, and not as the caller's transaction read it before
    let location = text(parameters, "pageLocation").unwrap_or_default();
    let merged = crate::file_now(&location).and_then(|(file, _)| {
        let page_text = whole("pageText").unwrap_or_default();
        if location.ends_with(".excalidraw") {
            return crate::page::before_board_write(&key, &file, &page_text).map(|()| None);
        }
        crate::page::before_write(&key, &file, whole("baseText").as_deref(), &page_text)
    });
    let mut out = BTreeMap::new();
    match merged {
        Ok(Some(writing)) => {
            out.insert(
                "mergedText".to_string(),
                writing.text.map_or(Value::Null, Value::string),
            );
            out.insert(
                "documentState".to_string(),
                writing.state.map_or(Value::Null, Value::Bytes),
            );
            // the document's own save ends what is unsaved in it, though the page has it all already
            let own = moqui_core::watch::saving_document(&key);
            out.insert("documentSave".to_string(), Value::Bool(own));
        }
        Ok(None) => {}
        Err(refusal) => {
            // others changed it too, and not anything that a later try would get past
            let conflict = refusal.code == 409 && !crate::page::is_busy(&refusal);
            out.insert("conflict".to_string(), Value::Bool(conflict));
            refused(refusal);
        }
    }
    Ok(out)
}

/// `store#CollabPageText`: a page's document becomes the text that was written (`crate::page::after_write`).
fn store_page_text(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let Some(Value::Bytes(state)) = parameters.get("documentState") else {
        return Ok(BTreeMap::new());
    };
    let page_text = parameters
        .get("pageText")
        .filter(|value| !value.is_null())
        .map(to_plain_string);
    let key = text(parameters, "documentKey").unwrap_or_default();
    let version = text(parameters, "versionName");
    crate::page::after_write(&key, &page_text.unwrap_or_default(), version.as_deref(), state)
        .map_err(|err| LibError::new(err.message()))?;
    Ok(BTreeMap::new())
}

fn is_true(parameters: &BTreeMap<String, Value>, key: &str) -> bool {
    parameters
        .get(key)
        .is_some_and(|value| to_plain_string(value) == "true")
}

fn text(parameters: &BTreeMap<String, Value>, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .filter(|text| !text.trim().is_empty())
}

/// `save#CollabDocument`: save the document as a version of its record, as the current user. Out: `versionName`.
fn save_document(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut out = BTreeMap::new();
    let Some(key) = text(parameters, "documentKey") else {
        ExecutionContext::with_current(|ec| ec.message().add_error("documentKey is required"));
        return Ok(out);
    };
    match crate::save(&key, text(parameters, "versionNote").as_deref()) {
        Ok(version) => {
            out.insert("versionName".to_string(), version.map_or(Value::Null, Value::string));
        }
        Err(refusal) => {
            ExecutionContext::with_current(|ec| ec.message().add_error(refusal.message));
        }
    }
    Ok(out)
}

/// The call engine finalizes an open board before it closes the call's board rows.
fn save_meeting_board(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let call = text(parameters, "callSessionId").unwrap_or_default();
    let page = text(parameters, "wikiPageId").unwrap_or_default();
    let key = format!("WikiPage:{page}");
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let board = facade
        .find("moqui.call.CallBoard")?
        .eq("callSessionId", Value::string(&call))
        .eq("wikiPageId", Value::string(&page))
        .one()?;
    if board.is_none() {
        return Err(LibError::new("board does not belong to this call"));
    }
    let session = facade
        .find("moqui.call.CallSession")?
        .eq("callSessionId", Value::string(&call))
        .one()?;
    let writer = session
        .as_ref()
        .and_then(|s| s.get("startedByUserId"))
        .map(to_plain_string)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| LibError::new("no host to save the meeting board"))?;
    let note = meeting_note(facade, session.as_ref());
    let result = (|| -> Result<Option<String>, crate::Refusal> {
        crate::check_live(&key)?;
        let done = crate::save_found(&key, &writer, Some(&note), || {
            if let Some(room) = crate::open_room(&key) {
                let unsaved = !crate::lock(&room).unsaved.is_empty();
                // or by editors at another server, which the save takes in
                let unsaved = unsaved || !crate::stored_editors(&key)?.is_empty();
                return Ok(unsaved.then_some(room));
            }
            if crate::stored(&key)?.is_none() || crate::stored_editors(&key)?.is_empty() {
                return Ok(None);
            }
            let access = crate::access(&page, &writer)?;
            if !access.can_edit {
                return Err(crate::Refusal::new(403, "host cannot save this board"));
            }
            crate::load(&key, &page, access.on_database).map(Some)
        })?;
        Ok(done.and_then(|(_, version)| version))
    })();
    let version = result.map_err(|err| LibError::new(err.message))?;
    Ok(BTreeMap::from([(
        "versionName".into(),
        version.map_or(Value::Null, Value::string),
    )]))
}

/// The version note of a board saved as its meeting ends: the meeting by its link's or its room's name, in the
/// session's language.
fn meeting_note(facade: &EntityFacade, session: Option<&moqui_core::entity::EntityValue>) -> String {
    let named = |entity: &str, key: &str, field: &str| {
        let id = session?.get(key).map(to_plain_string).filter(|id| !id.is_empty())?;
        let row = facade.find(entity).ok()?.eq(key, Value::string(&id)).one().ok()??;
        row.get(field)
            .map(to_plain_string)
            .filter(|name| !name.trim().is_empty())
    };
    let localize = |text: &str| moqui_core::l10n::localize(text).unwrap_or_else(|_| text.to_string());
    match named("moqui.call.CallLink", "callLinkId", "name")
        .or_else(|| named("moqui.chat.ChatRoom", "chatRoomId", "roomName"))
    {
        Some(name) => localize("Meeting ${name} ended").replace("${name}", name.trim()),
        None => localize("Meeting ended"),
    }
}

/// `recheck#MeetingBoards`: once the caller's transaction commits (at once outside one), every server asks again the
/// meeting-board grants of the call (`callSessionId`), or of each call of the room (`chatRoomId`) not ended, at its
/// next co-editing tick ([`moqui_core::notify::COLLAB_RECHECK`]). A call is announced once per transaction on this
/// thread. Nothing is refused: a lost announcement only waits for the regular recheck.
fn recheck_meeting_boards(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut calls: Vec<String> = text(parameters, "callSessionId").into_iter().collect();
    if let Some(room) = text(parameters, "chatRoomId") {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        // the room's own boards (its space's access is its membership): their editors are asked again too
        let space = facade
            .find("moqui.chat.ChatRoom")?
            .eq("chatRoomId", Value::string(&room))
            .select_field("wikiSpaceId")
            .one()?
            .and_then(|row| row.get("wikiSpaceId").map(to_plain_string))
            .filter(|id| !id.is_empty());
        if let Some(space) = space {
            announce_after_commit(facade, Recheck::Space(space));
        }
        let sessions = facade
            .find("moqui.call.CallSession")?
            .eq("chatRoomId", Value::string(&room))
            .select_field("callSessionId,statusId")
            .list()?;
        calls.extend(
            sessions
                .iter()
                .filter(|row| row.get("statusId").map(to_plain_string).as_deref() != Some("CssEnded"))
                .filter_map(|row| row.get("callSessionId").map(to_plain_string)),
        );
    }
    for call in calls {
        announce_after_commit(facade, Recheck::Call(call));
    }
    Ok(BTreeMap::new())
}

thread_local! {
    /// The calls to announce when this thread's transaction commits, so a call is announced once per transaction.
    static PENDING: std::cell::RefCell<std::collections::BTreeSet<String>> = const {
        std::cell::RefCell::new(std::collections::BTreeSet::new())
    };
}

/// What a `collab-recheck` asks again: a call's meeting grants, or the grants of the editors of a space's pages.
enum Recheck {
    Call(String),
    Space(String),
}

fn announce_after_commit(facade: &EntityFacade, what: Recheck) {
    let (body, call) = match what {
        Recheck::Call(id) => (serde_json::json!({"callSessionId": id}), format!("call {id}")),
        Recheck::Space(id) => (serde_json::json!({"wikiSpaceId": id}), format!("space {id}")),
    };
    let send = {
        let facade = facade.clone();
        let call = call.clone();
        move || {
            let sent = moqui_core::cluster::prepare_message(body).and_then(|message| {
                moqui_core::cluster::publish(&facade, moqui_core::notify::COLLAB_RECHECK, &message)
            });
            if let Err(err) = sent {
                tracing::warn!("co-editing: the boards of {call} were not announced: {}", err.message());
            }
        }
    };
    let tx = match facade.default_transactions() {
        Ok(tx) if tx.in_transaction() => tx,
        _ => return send(),
    };
    if !PENDING.with(|pending| pending.borrow_mut().insert(call.clone())) {
        return;
    }
    let forget = |call: String| {
        move || {
            PENDING.with(|pending| pending.borrow_mut().remove(&call));
        }
    };
    let on_commit = {
        let forget = forget(call.clone());
        move || {
            forget();
            send();
        }
    };
    if let Err(err) = tx
        .on_commit(on_commit)
        .and_then(|()| tx.on_rollback(forget(call.clone())))
    {
        tracing::warn!("co-editing: the boards of {call} were not announced after the commit: {err}");
        forget(call)();
    }
}

/// `get#CollabDocument`: the stored state of a document the current user may view: its markdown, who changed it last
/// and when, and whose changes are in no version yet.
fn get_document(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut out = BTreeMap::new();
    let Some(key) = text(parameters, "documentKey") else {
        ExecutionContext::with_current(|ec| ec.message().add_error("documentKey is required"));
        return Ok(out);
    };
    if let Err(refusal) = crate::check_view(&key) {
        ExecutionContext::with_current(|ec| ec.message().add_error(refusal.message));
        return Ok(out);
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let row = facade
        .find("moqui.resource.CollabDocument")?
        .eq("documentKey", Value::string(&key))
        .one()?;
    let open = crate::snapshot(&key);
    let active = crate::present_in(&key)
        .map(|present| {
            crate::lock(&present)
                .grants
                .iter()
                .filter(|(_, grant)| grant.can_edit && grant.clients > 0)
                .filter_map(|(user, grant)| {
                    let user = grant.meeting.as_ref().map_or(user, |scope| &scope.user_id);
                    (!user.is_empty()).then_some(user)
                })
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(Value::string)
                .collect()
        })
        .unwrap_or_default();
    out.insert("activeEditorIdList".to_string(), Value::List(active));
    let field = |name: &str| {
        row.as_ref()
            .and_then(|row| row.get(name).cloned())
            .unwrap_or(Value::Null)
    };
    out.insert("exists".to_string(), Value::Bool(row.is_some()));
    out.insert("isOpen".to_string(), Value::Bool(open.is_some()));
    out.insert(
        "snapshotText".to_string(),
        open.map_or_else(|| field("snapshotText"), Value::string),
    );
    let editors: Vec<Value> = if row.is_some() {
        let editors = crate::editors_of(facade, &key)?;
        let users: std::collections::BTreeSet<&str> = editors.iter().map(|editor| crate::user_of(editor)).collect();
        users.into_iter().map(Value::string).collect()
    } else {
        Vec::new()
    };
    out.insert("unsavedUserIdList".to_string(), Value::List(editors));
    for name in ["lastChangeDate", "lastChangeUserId", "lastSaveDate"] {
        out.insert(name.to_string(), field(name));
    }
    Ok(out)
}
