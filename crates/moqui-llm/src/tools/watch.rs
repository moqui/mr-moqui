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

//! `watch`: an agent is told when a record, a page, a sheet or a screen changes (docs/ai/Assist.md "Watching for changes";
//! [`crate::agent_watch`] does the watching). What it tells comes by itself, before the next step of the conversation; `wait`
//! pauses the run until something comes, with no worker held, and `wake` starts a turn for it when the conversation has none.
//!
//! It is a read: all it writes is its own rows. A tool of the lazy catalog, as most agents need it now and then only.

use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{fence, EntityFacade};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::format::ToolError;
use super::schema::{object, Property};
use super::{AgentTool, Classification, ToolInput, ToolOutcome, ToolSpec};
use crate::agent_watch::target::{self, look, Look, Seen, Target};
use crate::agent_watch::{
    self, as_watcher, count_of, end, of_conversation, EndReason, Settings, WatchRow, TOOL, WATCH,
};
use crate::prompt::one_line;
use crate::run::context::TurnContext;
use crate::run::waits::{self, Ended, Why};
use crate::run::{in_tx, now_millis, quietly, stamp};

/// How long a wait lasts that names no time, and at most.
const MINUTES: i64 = 60;
const MINUTES_MAX: i64 = 1440;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

pub struct Watch(ToolSpec);

impl Default for Watch {
    fn default() -> Self {
        let mut schema = object(&[
            Property::required("action", "string", "What to do"),
            Property::optional("page", "string", "start: a wiki page or board, by its id or space/path"),
            Property::optional("sheet", "string", "start: a CalcGrid sheet, by its definitionId"),
            Property::optional("path", "string", "start: a screen you can open, with its parameters: what it shows is watched"),
            Property::optional(
                "entity",
                "string",
                "start: with id, one record: of those the screen at path shows, or by itself if your user may watch all data",
            ),
            Property::optional("id", "string", "start: the record's id"),
            Property::optional("hours", "integer", "start: how long, 24 without it"),
            Property::optional(
                "wake",
                "boolean",
                "start: a change also starts a turn when you are not at work. Only when the user asked for that",
            ),
            Property::optional("minutes", "integer", "wait: at most this long, 60 without it"),
            Property::optional("watch", "string", "stop: a watch's id; all of yours without it"),
        ]);
        schema["properties"]["action"]["enum"] = json!(["start", "wait", "list", "stop"]);
        let mut spec = ToolSpec::new(
            TOOL,
            "Be told when something changes: a wiki page or board, a sheet, a screen or a record. start answers at once, and what \
             changed (what and by whom, never the content) is told to you before your next step; your own changes are not told. \
             wait pauses until something changed. Use it to work with others on one document, or to follow a record.",
            schema,
            Classification::Read,
        );
        spec.title = "Watch for changes".to_string();
        spec.may_pause = true;
        spec.lazy = true;
        Self(spec)
    }
}

fn fails(code: &str, text: impl Into<String>) -> ToolOutcome {
    ToolError::new(code, text).outcome()
}

/// The same words and code whatever the reason, as an answer that tells a thing that is hidden from one that is not there
/// tells that it is there.
fn refused(why: &str) -> ToolOutcome {
    fails("not_watched", format!("It is not watched: {why}."))
}

fn unread(error: &Error) -> ToolOutcome {
    tracing::error!("the watches of a conversation could not be read or written: {error}");
    fails(
        "unavailable",
        "What is watched could not be read or written now. Try again.",
    )
}

fn text(args: &Json, name: &str) -> String {
    args.get(name)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Where a call works: its run, its conversation and the database.
struct Place {
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
    run_id: String,
    conversation_id: String,
    agent_id: String,
    user_id: String,
}

fn place(ctx: &TurnContext<'_>) -> Result<Place, ToolOutcome> {
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()));
    let (Some(factory), Some(run)) = (factory, ctx.run) else {
        return Err(fails("unavailable", "watch works within a conversation."));
    };
    let Some(facade) = factory.entity() else {
        return Err(fails("unavailable", "The database is not available now."));
    };
    if !agent_watch::enabled(&facade) {
        return Err(fails("off", "Watching for changes is turned off on this server."));
    }
    Ok(Place {
        run_id: run.run_id.clone(),
        conversation_id: run.conversation_id.clone(),
        agent_id: ctx.agent.agent_id.clone(),
        user_id: ctx.user.user_id.clone(),
        facade,
        factory,
    })
}

impl AgentTool for Watch {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let named = ["page", "sheet", "path", "entity", "watch"]
            .iter()
            .map(|name| text(args, name))
            .find(|text| !text.is_empty());
        let id = Some(text(args, "id")).filter(|id| !id.is_empty());
        let parts: Vec<String> = [Some(text(args, "action")), named, id].into_iter().flatten().collect();
        Some(parts.join(" "))
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let place = match place(ctx) {
            Ok(place) => place,
            Err(outcome) => return outcome,
        };
        // its rows are the runtime's own record
        let _lifted = fence::lift();
        match text(&args, "action").as_str() {
            "start" => start(&place, &args),
            "wait" => wait(&place, &args),
            "stop" => stop(&place, &text(&args, "watch")),
            _ => list(&place),
        }
    }

    fn resume(&self, _ctx: &mut TurnContext<'_>, _args: Json, input: &ToolInput) -> ToolOutcome {
        let Some(ended) = Ended::of(input) else {
            return ToolOutcome::text(CAME);
        };
        ToolOutcome::text(match ended.why {
            Why::Message => "The user wrote, so the wait ended; what you watch is watched on. Answer the user, then wait again if you still need to.",
            Why::Time => "Nothing changed in that time. What you watch is watched on.",
            Why::Lost => "The wait ended: what you watched is not watched any more, as your user or an administrator ended it.",
            Why::Over => CAME,
        })
        .with_brief(format!("{} s", ended.seconds))
    }
}

/// What a wait answers when it is over: the change is told after it.
const CAME: &str = "Something you watch changed. What it is follows.";

/// What the arguments name, or why there is nothing to watch.
fn target_of(place: &Place, args: &Json) -> Result<Result<Target, ToolOutcome>, Error> {
    let (page, sheet, path) = (text(args, "page"), text(args, "sheet"), text(args, "path"));
    let (entity, id) = (text(args, "entity"), text(args, "id"));
    if entity.is_empty() != id.is_empty() {
        return Ok(Err(fails("arguments", "Name a record with both entity and id.")));
    }
    let named = [
        !page.is_empty(),
        !sheet.is_empty(),
        !path.is_empty() || !entity.is_empty(),
    ];
    if named.iter().filter(|named| **named).count() != 1 {
        return Ok(Err(fails(
            "arguments",
            "Name one thing to watch: page, sheet, path, or entity with id (and the path of a screen that shows it).",
        )));
    }
    if !page.is_empty() {
        return Ok(match target::find_page(&place.facade, &page)? {
            Some(page_id) => Ok(Target::Page { page_id }),
            None => Err(refused(target::NO_PAGE)),
        });
    }
    if !sheet.is_empty() {
        return Ok(Ok(Target::Sheet { definition_id: sheet }));
    }
    if path.is_empty() {
        return Ok(Ok(Target::Record { entity, id }));
    }
    Ok(Ok(Target::Screen {
        path: super::apps::app_path(&path),
        record: (!entity.is_empty()).then_some((entity, id)),
    }))
}

fn start(place: &Place, args: &Json) -> ToolOutcome {
    let target = match target_of(place, args) {
        Ok(Ok(target)) => target,
        Ok(Err(outcome)) => return outcome,
        Err(error) => return unread(&error),
    };
    let settings = Settings::now();
    let hours = args.get("hours").and_then(Json::as_i64).unwrap_or(settings.hours);
    let hours = hours.clamp(1, settings.max_hours);
    let wakes = args.get("wake").and_then(Json::as_bool).unwrap_or(false);
    let known = match quietly(|| of_conversation(&place.facade, &place.conversation_id)) {
        Ok(watches) => watches
            .into_iter()
            .find(|watch| watch.ended.is_none() && watch.target == target),
        Err(error) => return unread(&error),
    };
    if known.is_none() {
        match quietly(|| count_of(&place.facade, &place.user_id)) {
            Ok(count) if usize::try_from(count).unwrap_or(0) >= settings.max_per_user => {
                return fails(
                    "too_many",
                    format!(
                        "Your user's agents watch {count} things, as many as may be. Stop some (watch action=stop), or watch a screen \
                         that shows several."
                    ),
                )
            }
            Ok(_) => {}
            Err(error) => return unread(&error),
        }
    }
    let watch_id = match known
        .as_ref()
        .map_or_else(|| new_id(&place.facade), |known| Ok(known.watch_id.clone()))
    {
        Ok(watch_id) => watch_id,
        Err(error) => return unread(&error),
    };
    // twice for a screen: one that is another each time says nothing by being another
    let looked = as_watcher(&place.factory, &place.facade, &place.run_id, |run| {
        let once = || {
            look(
                &place.factory,
                &place.facade,
                &target,
                &watch_id,
                (&run.agent_id, &run.run_id),
            )
        };
        let first = once()?;
        let (Look::Seen(first), Target::Screen { .. }) = (&first, &target) else {
            return Ok(first);
        };
        let second = once()?;
        let restless = matches!(&second, Look::Seen(second) if target::restless(first, second));
        Ok::<_, Error>(match second {
            Look::Seen(mut second) => {
                second.mark.restless = restless;
                // from the first look on, as a change between the two is one
                second.since = first.since;
                Look::Seen(second)
            }
            refused @ Look::Refused(_) => refused,
        })
    });
    let seen = match looked {
        Ok(Some(Ok(Look::Seen(seen)))) => seen,
        Ok(Some(Ok(Look::Refused(why)))) => return refused(&why),
        Ok(None) => return fails("not_permitted", "Your user may not have agents watch now."),
        Ok(Some(Err(error))) | Err(error) => {
            tracing::warn!(
                "what run {} asks to watch could not be looked at: {error}",
                place.run_id
            );
            return fails(
                "unavailable",
                "It could not be read now, so it is not watched. Try again.",
            );
        }
    };
    let expires = now_millis() + hours * HOUR;
    if let Err(error) = keep(place, &target, &watch_id, known.is_some(), &seen, (expires, wakes)) {
        return unread(&error);
    }
    place
        .facade
        .watches()
        .stand(&watch_id, seen.records.clone(), Some(seen.since));
    let again = if known.is_some() { "still watched" } else { "watched" };
    let woken = if wakes {
        " A change starts a turn when you are not at work."
    } else {
        ""
    };
    ToolOutcome::text(format!(
        "{} is {again} as {watch_id} for {hours} hours. A change is told to you before your next step.{woken} Read it now if you \
         have not: only what changes from here on is told.",
        one_line(&seen.title, 200)
    ))
    .with_brief(watch_id)
}

fn new_id(facade: &EntityFacade) -> Result<String, Error> {
    quietly(|| {
        let mut row = facade.make_value(WATCH)?;
        row.set_sequenced_id_primary(facade)?;
        crate::text_of(&row, "agentWatchId").ok_or_else(|| Error::new("a watch got no id"))
    })
}

/// Write the row of a watch, or that it lasts longer.
fn keep(
    place: &Place,
    target: &Target,
    watch_id: &str,
    known: bool,
    seen: &Seen,
    (expires, wakes): (i64, bool),
) -> Result<(), Error> {
    let facade = &place.facade;
    quietly(|| {
        in_tx(facade, || {
            let mut row = facade.make_value(WATCH)?;
            row.set("agentWatchId", Value::string(watch_id));
            row.set("expireDate", stamp(expires));
            row.set("wake", Value::string(if wakes { "Y" } else { "N" }));
            // the run that asks now is the one whose rights it has
            row.set("agentRunId", Value::string(&place.run_id));
            if known {
                return row.update(facade);
            }
            let now = now_millis();
            for (name, value) in [
                ("userId", &place.user_id),
                ("conversationId", &place.conversation_id),
                ("agentId", &place.agent_id),
            ] {
                row.set(name, Value::string(value));
            }
            for (name, value) in target.fields() {
                row.set(name, Value::string(value));
            }
            let mark = serde_json::to_string(&seen.mark).map_err(|error| Error::new(error.to_string()))?;
            row.set("markText", Value::string(mark));
            for name in ["fromDate", "markDate", "checkedDate"] {
                row.set(name, stamp(now));
            }
            row.set("changeSeq", Value::I64(0));
            row.set("toldSeq", Value::I64(0));
            row.create(facade)
        })
    })
}

fn wait(place: &Place, args: &Json) -> ToolOutcome {
    let watches = match quietly(|| of_conversation(&place.facade, &place.conversation_id)) {
        Ok(watches) => watches,
        Err(error) => return unread(&error),
    };
    if watches.iter().any(WatchRow::has_news) {
        return ToolOutcome::text(CAME);
    }
    if watches.is_empty() {
        return fails(
            "nothing_watched",
            "You watch nothing yet, so nothing would come: watch action=start first.",
        );
    }
    let minutes = args.get("minutes").and_then(Json::as_i64).unwrap_or(MINUTES);
    let minutes = minutes.clamp(1, MINUTES_MAX);
    ToolOutcome::Pause(waits::for_watch(now_millis() + minutes * MINUTE))
}

fn list(place: &Place) -> ToolOutcome {
    let watches = match quietly(|| of_conversation(&place.facade, &place.conversation_id)) {
        Ok(watches) => watches,
        Err(error) => return unread(&error),
    };
    if watches.is_empty() {
        return ToolOutcome::text("You watch nothing.");
    }
    let now = now_millis();
    let lines = watches.iter().map(|watch| {
        let state = match (&watch.ended, watch.has_news()) {
            (Some(reason), _) => reason.clone(),
            (None, true) => "changed, told next".to_string(),
            (None, false) => "no change to tell".to_string(),
        };
        let left = ((watch.expires - now).max(0) + HOUR - 1) / HOUR;
        let wakes = if watch.wake { ", wakes you" } else { "" };
        format!(
            "{}: {}, {state}, {left} h left{wakes}",
            watch.watch_id,
            watch.target.plain()
        )
    });
    let lines: Vec<String> = lines.collect();
    ToolOutcome::text(lines.join("\n")).with_brief(format!("{} watched", lines.len()))
}

fn stop(place: &Place, watch_id: &str) -> ToolOutcome {
    if watch_id.is_empty() {
        return match agent_watch::end_all(&place.facade, &place.conversation_id, EndReason::Stopped) {
            Ok(0) => ToolOutcome::text("You watched nothing."),
            Ok(count) => ToolOutcome::text(format!("Stopped: {count} watched no more.")),
            Err(error) => unread(&error),
        };
    }
    let own = quietly(|| of_conversation(&place.facade, &place.conversation_id));
    match own.map(|watches| {
        watches
            .iter()
            .any(|watch| watch.watch_id == watch_id && watch.ended.is_none())
    }) {
        Ok(false) => fails(
            "no_watch",
            format!("You have no watch {watch_id}. watch action=list has yours."),
        ),
        Ok(true) => match end(&place.facade, watch_id, EndReason::Stopped) {
            Ok(_) => ToolOutcome::text(format!("{watch_id} is watched no more.")),
            Err(error) => unread(&error),
        },
        Err(error) => unread(&error),
    }
}

crate::submit_tool!(Watch);
