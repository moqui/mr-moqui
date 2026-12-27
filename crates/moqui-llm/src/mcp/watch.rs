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

//! Watching for changes over MCP, for agents of other programs (docs/ai/MCP.md "Watching for changes";
//! [`crate::agent_watch::outside`]): the tool `watch` in a form of its own, and the poll part of the MCP Events extension
//! (`io.modelcontextprotocol/events`), `events/list` and `events/poll`, for a client that asks by itself.
//!
//! Both are reads, so a read-only grant may use them. A client holds its own place in the changes, a [`Position`]: `since`
//! of the tool, the `cursor` of a poll. It gets the same changes again for the same place, so an answer that did not
//! arrive loses nothing.

use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use serde_json::{json, Value as Json};

use super::server::McpError;
use super::tools::{count_hit, tool_result, Called, Ctx, Listed, Runs};
use super::Caller;
use crate::agent_watch::outside::{self, Connection, Position, Waiting};
use crate::agent_watch::tell::{lines_of, Line};
use crate::agent_watch::{self, end, endpoint, Asker, EndReason, Told, WatchRow, TOOL};
use crate::prompt;
use crate::run::{now_millis, quietly};
use crate::tools::format::ToolError;
use crate::tools::watch::{begin, hours_of, target_of, text, unread, Place, ARGUMENTS, NOT_WATCHED, TOO_MANY};
use crate::tools::{Classification, ToolOutcome};
use moqui_core::context::ExecutionContextFactory;

/// The Events extension, in the server's capabilities.
pub const EVENTS: &str = "io.modelcontextprotocol/events";
/// The one event there is.
pub const CHANGED: &str = "moqui.changed";
/// How long a wait lasts that names no time, and at most: clients end a call after a minute.
const SECONDS: u64 = 45;
const SECONDS_MAX: u64 = 50;
/// When a client is to poll again.
const NEXT_POLL_MS: u64 = 10_000;
/// The events of one answer.
const MOST_EVENTS: usize = 100;
const HOUR: i64 = 3_600_000;

/// What can be watched, as the properties of a schema.
fn target_properties() -> Json {
    json!({
        "page": {"type": "string", "description": "A wiki page or board, by its id or space/path"},
        "sheet": {"type": "string", "description": "A CalcGrid sheet, by its definitionId"},
        "path": {"type": "string", "description": "A screen you can open, with its parameters: what it shows is watched"},
        "entity": {"type": "string", "description":
            "With id, one record: of those the screen at path shows, or by itself if your user may watch all data"},
        "id": {"type": "string", "description": "The record's id"},
        "own": {"type": "boolean", "description":
            "Also tell changes made over your own connection, which other agents on your machine may share"}
    })
}

/// Whether the caller may watch: it is on, the server's agent may, and they are no remote chat member, who reads what its
/// turns are about alone.
pub(super) fn offered(ctx: &Ctx<'_>) -> bool {
    agent_watch::enabled(&ctx.facade) && !ctx.remote_member && ctx.policy.rule_as(TOOL, Classification::Read).offered
}

/// `watch` as listed.
pub(super) fn listed() -> Listed {
    let mut properties = target_properties();
    if let Some(properties) = properties.as_object_mut() {
        for (name, property) in [
            (
                "action",
                json!({"type": "string", "enum": ["start", "wait", "list", "stop"], "description": "What to do"}),
            ),
            (
                "hours",
                json!({"type": "integer", "description": "start: how long, 24 without it"}),
            ),
            (
                "wake",
                json!({"type": "boolean", "description":
                "start: a change also wakes you, where an administrator set a wake endpoint for your connection: also while you \
                 are at work or wait, so another session of yours may then work on the same. It is refused where there is \
                 none, and with own"}),
            ),
            (
                "since",
                json!({"type": "string", "description":
                "wait: the position start or your last wait gave; several, with a space between, wait for any of them"}),
            ),
            (
                "seconds",
                json!({"type": "integer", "description": "wait: at most this long, 45 without it and 50 at most"}),
            ),
            (
                "watch",
                json!({"type": "string", "description": "stop: the watch's id"}),
            ),
        ] {
            properties.insert(name.to_string(), property);
        }
    }
    Listed {
        name: TOOL.to_string(),
        title: "Watch for changes".to_string(),
        description: "Be told when something changes: a wiki page or board (page), a sheet (sheet), a screen (path) or a record \
            (entity and id). start answers a position; wait with it as since answers when something changed after it, what and by \
            whom but never the content, and the next position. When a wait ends with nothing, wait again with the same since. Use it \
            to work with others on one document, or to follow a record."
            .to_string(),
        schema: json!({"type": "object", "additionalProperties": false, "required": ["action"], "properties": properties}),
        classification: Classification::Read,
        runs: Runs::Watch,
        lock_version: None,
        ui_resource: None,
    }
}

fn failed(error: &ToolError) -> Json {
    match error.clone().outcome() {
        ToolOutcome::Failed(text) => tool_result(&text, true),
        _ => tool_result(&error.instruction, true),
    }
}

fn place(ctx: &Ctx<'_>, connection: &Connection, args: &Json) -> Place {
    Place {
        factory: Arc::clone(ctx.factory),
        facade: ctx.facade.clone(),
        asker: Asker::Outside(connection.clone()),
        conversation_id: String::new(),
        agent_id: ctx.agent.agent_id.clone(),
        user_id: connection.user_id.clone(),
        own: args.get("own").and_then(Json::as_bool).unwrap_or(false),
    }
}

/// A call of `watch`.
pub(super) fn call(ctx: &Ctx<'_>, args: &Json) -> Called {
    let connection = ctx.caller.connection();
    let now = |answer: Result<Json, ToolError>| Called::Now(answer.unwrap_or_else(|error| failed(&error)));
    // asked again, as the list of tools is a kept one
    if !offered(ctx) {
        return now(Err(ToolError::new(
            "off",
            "Watching for changes is not open to you now.",
        )));
    }
    match text(args, "action").as_str() {
        "start" => now(start(ctx, &connection, args)),
        "wait" => match wait(ctx, connection, args) {
            Ok(called) => called,
            Err(error) => now(Err(error)),
        },
        "stop" => now(stop(&ctx.facade, &connection, &text(args, "watch"))),
        "list" => now(list(&ctx.facade, &connection)),
        _ => now(Err(ToolError::new(ARGUMENTS, "action is start, wait, list or stop."))),
    }
}

fn answer(text: &str, structured: Json) -> Json {
    let mut answer = tool_result(text, false);
    answer["structuredContent"] = structured;
    answer
}

/// Why no change wakes the agents of `connection` now, though a watch of theirs asks for that; none where one does.
fn not_woken(facade: &EntityFacade, connection: &Connection) -> Option<&'static str> {
    match endpoint::endpoint_of(facade, connection) {
        Ok(Ok(_)) => None,
        Ok(Err(why)) => Some(why),
        Err(error) => {
            tracing::warn!(
                "the wake endpoint of a connection of user {} was not read: {error}",
                connection.user_id
            );
            Some("Whether you have a wake endpoint could not be read.")
        }
    }
}

fn start(ctx: &Ctx<'_>, connection: &Connection, args: &Json) -> Result<Json, ToolError> {
    let hours = hours_of(args);
    let place = place(ctx, connection, args);
    let wake = args.get("wake").and_then(Json::as_bool);
    if wake == Some(true) {
        if place.own {
            return Err(ToolError::new(
                ARGUMENTS,
                "wake does not go with own: what you do when you are woken would wake you again.",
            ));
        }
        if let Err(why) = endpoint::endpoint_of(&ctx.facade, connection).map_err(|error| unread(&error))? {
            return Err(ToolError::new(
                "no_endpoint",
                format!("{why} It is not watched: start without wake, and wait for the changes."),
            ));
        }
    }
    let begun = begin(&place, args, wake, hours * HOUR)?;
    let position = Position::at(&begun.watch_id, begun.seq).to_string();
    // asked whether or not the call named it: a watch that goes on may have asked for it before its endpoint went
    let why = begun.wakes.then(|| not_woken(&ctx.facade, connection)).flatten();
    let woken = match (begun.wakes, why) {
        (false, _) => String::new(),
        (true, None) => {
            " A change also wakes you at the wake endpoint of your connection, at work or not, with the position to \
             wait with as since."
                .to_string()
        }
        (true, Some(why)) => format!(" It asks to wake you, but no change does now, so do not count on that. {why}"),
    };
    Ok(answer(
        &format!(
            "{} is {} as {} for {hours} hours. Position: {position}. Read it now if you have not, then call watch with action=wait and \
             since=\"{position}\" to be told of what changes after this.{woken}",
            begun.what,
            if begun.known { "still watched" } else { "watched" },
            begun.watch_id,
        ),
        json!({"watch": begun.watch_id, "position": position, "wake": begun.wakes && why.is_none()}),
    ))
}

fn wait(ctx: &Ctx<'_>, connection: Connection, args: &Json) -> Result<Called, ToolError> {
    let since = text(args, "since");
    let Some(position) = Position::parse(&since) else {
        return Err(ToolError::new(
            ARGUMENTS,
            "wait needs since: the position that start or your last wait gave.",
        ));
    };
    let seconds = args.get("seconds").and_then(Json::as_u64).unwrap_or(SECONDS);
    let seconds = seconds.min(SECONDS_MAX);
    let Some(waiting) = Waiting::begin(&connection.user_id) else {
        return Err(ToolError::new(
            TOO_MANY,
            "Too many waits are open, of your user's agents or on this server. Wait for several things in one call: give all \
             their positions in since.",
        ));
    };
    let (factory, facade) = (Arc::clone(ctx.factory), ctx.facade.clone());
    Ok(Called::Wait(Box::new(move |stop: crate::a2a::Stop<'_>| {
        let _waiting = waiting;
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let until = Instant::now() + Duration::from_secs(seconds);
        let came = outside::wait(&facade, &connection, &position, until, stop);
        match came.and_then(|(found, _)| news_of(&factory, &facade, &position, found)) {
            Ok(News { lines, next }) if lines.is_empty() => answer(
                &format!("Nothing changed in {seconds} s. Wait again with since=\"{next}\"."),
                json!({"changed": false, "position": next.to_string(), "changes": []}),
            ),
            Ok(News { lines, next }) => {
                let words: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
                let position = next.to_string();
                let on = match position.is_empty() {
                    true => "Nothing of it is watched any more.".to_string(),
                    false => format!("Position: {position}. Wait with it as since to go on."),
                };
                answer(
                    &format!(
                        "What you watch changed. This says only what and by whom: read it again before you build on it.\n{}\n{on}",
                        prompt::untrusted("watch", &words.join("\n"))
                    ),
                    json!({"changed": true, "position": position,
                        "changes": lines.iter().map(|line| unnamed(&line.parts)).collect::<Vec<_>>()}),
                )
            }
            Err(error) => failed(&unread(&error)),
        }
    })))
}

/// The parts of a line that are no words of others: a client may give these to its model in the place of the text, where
/// titles, headings and names are marked as untrusted.
fn unnamed(parts: &Json) -> Json {
    let mut kept = json!({});
    for name in ["watch", "times", "at", "fields", "gone", "ended"] {
        if let Some(part) = parts.get(name).filter(|part| !part.is_null()) {
            kept[name] = part.clone();
        }
    }
    kept
}

/// What came after a position, and the position after it.
struct News {
    lines: Vec<Line>,
    next: Position,
}

fn news_of(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    position: &Position,
    found: std::collections::BTreeMap<String, Option<WatchRow>>,
) -> Result<News, Error> {
    let (mut lines, mut next) = (Vec::new(), Position::default());
    for (watch_id, watch) in found {
        let told = position.0.get(&watch_id).copied().unwrap_or(0);
        let Some(watch) = watch else {
            lines.push(Line {
                text: format!("- {watch_id}: it is not watched any more. Watch it again if you still need it"),
                seq: told,
                ended: Some("gone"),
                parts: json!({"watch": watch_id, "ended": "gone"}),
            });
            continue;
        };
        if watch.ended.is_none() && watch.change_seq <= told {
            next.0.insert(watch_id, told);
            continue;
        }
        let (after, _) = after(&watch, told);
        for line in lines_of(factory, facade, &watch, &[&after])? {
            // one that has ended is not waited for again
            match line.ended {
                None => next.0.insert(watch_id.clone(), line.seq),
                Some(_) => next.0.remove(&watch_id),
            };
            lines.push(line);
        }
    }
    Ok(News { lines, next })
}

/// The changes of `watch` after the one numbered `told`, and whether some are too old to say more of than their number.
fn after(watch: &WatchRow, told: i64) -> (Vec<Told>, bool) {
    let after: Vec<Told> = watch.changes.iter().filter_map(|change| change.after(told)).collect();
    let old = after.iter().any(|change| change.old > 0);
    (after, old)
}

fn list(facade: &EntityFacade, connection: &Connection) -> Result<Json, ToolError> {
    let watches = quietly(|| outside::of_connection(facade, connection)).map_err(|error| unread(&error))?;
    let asks = watches.iter().any(|watch| watch.wake);
    let why = asks.then(|| not_woken(facade, connection)).flatten();
    let now = now_millis();
    let words: Vec<String> = watches
        .iter()
        .map(|watch| {
            format!(
                "{}: {}, {} h left{}, position {}",
                watch.watch_id,
                watch.target.plain(),
                ((watch.expires - now).max(0) + HOUR - 1) / HOUR,
                match (watch.wake, why) {
                    (false, _) => "",
                    (true, None) => ", wakes you",
                    (true, Some(_)) => ", asks to wake you",
                },
                Position::at(&watch.watch_id, watch.change_seq)
            )
        })
        .collect();
    let words = match words.is_empty() {
        true => "Your connection watches nothing.".to_string(),
        false => format!(
            "Watched over your connection, by you or by others who share it:\n{}{}",
            words.join("\n"),
            why.map(|why| format!("\nNo change wakes you now. {why}"))
                .unwrap_or_default()
        ),
    };
    let rows: Vec<Json> = watches
        .iter()
        .map(|watch| {
            json!({"watch": watch.watch_id, "what": watch.target.plain(), "expiresAt": watch.expires,
                "wake": watch.wake && why.is_none(),
                "position": Position::at(&watch.watch_id, watch.change_seq).to_string()})
        })
        .collect();
    Ok(answer(&words, json!({"watches": rows})))
}

fn stop(facade: &EntityFacade, connection: &Connection, watch_id: &str) -> Result<Json, ToolError> {
    let watches = quietly(|| outside::of_connection(facade, connection)).map_err(|error| unread(&error))?;
    if !watches.iter().any(|watch| watch.watch_id == watch_id) {
        return Err(ToolError::new(
            "no_watch",
            format!("Your connection has no watch \"{watch_id}\". watch action=list has them."),
        ));
    }
    end(facade, watch_id, EndReason::Stopped).map_err(|error| unread(&error))?;
    Ok(tool_result(
        &format!("{watch_id} is watched no more, by nobody of your connection."),
        false,
    ))
}

// ---- the Events extension ----

/// The error codes of the extension (SEP-3415).
const NOT_FOUND: i64 = -32023;
const FORBIDDEN: i64 = -32024;
const EXHAUSTED: i64 = -32025;

fn refused(error: &ToolError) -> McpError {
    let words = error.instruction.clone();
    match error.code.as_str() {
        ARGUMENTS => McpError::invalid_params(words),
        TOO_MANY => McpError::new(200, EXHAUSTED, words).data(json!({"limit": "watches"})),
        NOT_WATCHED | "not_permitted" => McpError::new(200, FORBIDDEN, words),
        _ => McpError::internal(words),
    }
}

/// `events/list`: the one event, of whatever its arguments name.
///
/// # Errors
///
/// A cursor this server did not make, the tarpit, or no MCP agent.
pub fn list_events(factory: &Arc<ExecutionContextFactory>, caller: &Caller, params: &Json) -> Result<Json, McpError> {
    if params
        .get("cursor")
        .and_then(Json::as_str)
        .is_some_and(|cursor| !cursor.is_empty())
    {
        return Err(McpError::invalid_params(
            "this server answers events/list in one page, so the cursor is not one it made",
        ));
    }
    count_hit("events/list")?;
    let ctx = Ctx::new(factory, caller)?;
    let events = if offered(&ctx) { vec![event_type()] } else { Vec::new() };
    Ok(json!({"resultType": "complete", "events": events}))
}

fn event_type() -> Json {
    let names = json!({"type": "array", "items": {"type": "string"}});
    json!({
        "name": CHANGED,
        "title": "Something changed",
        "description": "A wiki page or board, a sheet, a screen or a record changed: what and by whom, never the content. Name one \
            of page, sheet, path, or entity with id.",
        "delivery": ["poll"],
        "inputSchema": {"type": "object", "additionalProperties": false, "properties": target_properties()},
        "payloadSchema": {"type": "object", "properties": {
            "watch": {"type": "string", "description": "The watch's id"},
            "what": {"type": "string", "description": "What changed, by its title"},
            "text": {"type": "string", "description": "The change in words. Titles, headings and names are written by others"},
            "by": names, "times": {"type": "integer"}, "at": {"type": ["string", "null"]},
            "sections": names, "removedSections": {"type": "integer"}, "fields": names,
            "working": {"type": "array", "description": "Agents that now work on a section", "items": {"type": "object",
                "properties": {"who": {"type": "string"}, "section": {"type": "string"}}}},
            "gone": {"type": "boolean", "description": "It is not there any more"}}}
    })
}

/// `events/poll`: what came after the cursor. The first poll, with none, begins the watch and answers a cursor. A cursor whose
/// watch is not there any more begins another, `truncated`; one whose watch was stopped is refused.
///
/// # Errors
///
/// An unknown event, arguments that name nothing, what may not be watched, one watch too many, the tarpit.
pub fn poll_events(factory: &Arc<ExecutionContextFactory>, caller: &Caller, params: &Json) -> Result<Json, McpError> {
    count_hit("events/poll")?;
    let ctx = Ctx::new(factory, caller)?;
    let name = params.get("name").and_then(Json::as_str).unwrap_or_default();
    if name != CHANGED || !offered(&ctx) {
        return Err(McpError::new(200, NOT_FOUND, format!("Unknown event: {name}")).data(json!({"kind": "event"})));
    }
    let args = match params.get("arguments") {
        None | Some(Json::Null) => json!({}),
        Some(args @ Json::Object(_)) => args.clone(),
        Some(_) => return Err(McpError::invalid_params("arguments must be an object")),
    };
    let since = match params.get("cursor") {
        None | Some(Json::Null) => None,
        Some(cursor) => Some(
            cursor
                .as_str()
                .and_then(Position::parse)
                .filter(|position| position.0.len() == 1)
                .ok_or_else(|| McpError::invalid_params("the cursor is not one this server made"))?,
        ),
    };
    let number = |name: &str| params.get(name).and_then(Json::as_u64);
    let most = number("maxEvents").map_or(MOST_EVENTS, |most| usize::try_from(most).unwrap_or(MOST_EVENTS));
    let most = most.clamp(1, MOST_EVENTS);
    let oldest = number("maxAgeMs").map(|age| now_millis().saturating_sub(i64::try_from(age).unwrap_or(i64::MAX)));
    let connection = caller.connection();
    let result = |events: Vec<Json>, cursor: &Position, truncated: bool, more: bool| {
        json!({"resultType": "complete", "events": events, "cursor": cursor.to_string(), "truncated": truncated,
            "hasMore": more, "nextPollMs": NEXT_POLL_MS})
    };
    let place = place(&ctx, &connection, &args);
    let known = match &since {
        None => None,
        Some(since) => {
            let found = quietly(|| outside::named(&ctx.facade, &connection, since));
            let found = found.map_err(|error| refused(&unread(&error)))?;
            // one that is none is refused as the watch begins, with the limit
            let target = target_of(&ctx.facade, &args).ok();
            // of the same thing, as the cursor of another says nothing of this one
            let mut found = found.into_values().flatten();
            let watch = found.find(|watch| target.as_ref() == Some(&watch.target) && watch.own == place.own);
            // what someone stopped does not go on by itself
            if watch
                .as_ref()
                .is_some_and(|watch| watch.ended.as_deref() == Some(EndReason::Stopped.as_str()))
            {
                return Err(McpError::new(200, FORBIDDEN, "it was stopped"));
            }
            watch.filter(|watch| watch.ended.is_none())
        }
    };
    let (Some(since), Some(watch)) = (&since, known) else {
        let begun = begin(&place, &args, None, outside::POLLED).map_err(|error| refused(&error))?;
        return Ok(result(
            Vec::new(),
            &Position::at(&begun.watch_id, begun.seq),
            since.is_some(),
            false,
        ));
    };
    let failed = |error: Error| refused(&unread(&error));
    outside::polled(&ctx.facade, &watch).map_err(failed)?;
    let told = since.0.get(&watch.watch_id).copied().unwrap_or(0);
    let (all, old) = after(&watch, told);
    let young: Vec<&Told> = all
        .iter()
        .filter(|change| oldest.is_none_or(|oldest| change.at >= oldest))
        .collect();
    let truncated = old || young.len() < all.len();
    let taken = &young[..young.len().min(most)];
    if taken.is_empty() {
        return Ok(result(
            Vec::new(),
            &Position::at(&watch.watch_id, told.max(watch.change_seq)),
            truncated,
            false,
        ));
    }
    let groups: Vec<&[Told]> = taken.iter().map(|change| std::slice::from_ref(*change)).collect();
    let lines = lines_of(factory, &ctx.facade, &watch, &groups).map_err(failed)?;
    if lines.iter().any(|line| line.ended.is_some()) {
        return Err(McpError::new(
            200,
            FORBIDDEN,
            "it is not there any more, or your user may not see it",
        ));
    }
    let last = lines.last().map_or(told, |line| line.seq);
    let events = lines.into_iter().map(|line| {
        let mut data = line.parts;
        data["text"] = json!(line.text.trim_start_matches("- "));
        let at = data["at"].as_str().map(str::to_string);
        json!({"eventId": Position::at(&watch.watch_id, line.seq).to_string(), "name": CHANGED,
            "timestamp": at.unwrap_or_else(|| jiff::Timestamp::now().to_string()), "data": data})
    });
    let events: Vec<Json> = events.collect();
    let more = last < watch.change_seq;
    Ok(result(events, &Position::at(&watch.watch_id, last), truncated, more))
}
