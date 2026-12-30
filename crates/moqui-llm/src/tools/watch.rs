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
//! An agent of another program has it from the MCP server in another form (`mcp/watch.rs`), which begins a watch with
//! [`begin`] too.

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
    self, as_watcher, count_of, end, of_conversation, outside, wake, Asker, EndReason, Settings, WatchRow, TOOL, WATCH,
};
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

/// The code of a refusal: the same with the same words whatever the reason, as an answer that tells a thing that is hidden
/// from one that is not there tells that it is there.
pub(crate) const NOT_WATCHED: &str = "not_watched";
/// The code of arguments that name nothing, or more than one thing.
pub(crate) const ARGUMENTS: &str = "arguments";
/// The code of one watch too many.
pub(crate) const TOO_MANY: &str = "too_many";

fn refused(why: &str) -> ToolError {
    ToolError::new(NOT_WATCHED, format!("It is not watched: {why}."))
}

pub(crate) fn unread(error: &Error) -> ToolError {
    tracing::error!("the watches of an agent could not be read or written: {error}");
    ToolError::new(
        "unavailable",
        "What is watched could not be read or written now. Try again.",
    )
}

pub(crate) fn text(args: &Json, name: &str) -> String {
    args.get(name)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Where a call works: who asks, in which conversation, and the database.
pub(crate) struct Place {
    pub factory: Arc<ExecutionContextFactory>,
    pub facade: EntityFacade,
    pub asker: Asker,
    /// Empty for an agent outside.
    pub conversation_id: String,
    pub agent_id: String,
    pub user_id: String,
    /// What is done over the connection of an agent outside is told too.
    pub own: bool,
}

impl Place {
    /// What the asker watches.
    fn watches(&self) -> Result<Vec<WatchRow>, Error> {
        quietly(|| match &self.asker {
            Asker::Run(_) => of_conversation(&self.facade, &self.conversation_id),
            Asker::Outside(connection) => outside::of_connection(&self.facade, connection),
        })
    }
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
        asker: Asker::Run(run.run_id.clone()),
        own: false,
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
pub(crate) fn target_of(facade: &EntityFacade, args: &Json) -> Result<Target, ToolError> {
    let (page, sheet, path) = (text(args, "page"), text(args, "sheet"), text(args, "path"));
    let (entity, id) = (text(args, "entity"), text(args, "id"));
    if entity.is_empty() != id.is_empty() {
        return Err(ToolError::new(ARGUMENTS, "Name a record with both entity and id."));
    }
    let named = [
        !page.is_empty(),
        !sheet.is_empty(),
        !path.is_empty() || !entity.is_empty(),
    ];
    if named.iter().filter(|named| **named).count() != 1 {
        return Err(ToolError::new(
            ARGUMENTS,
            "Name one thing to watch: page, sheet, path, or entity with id (and the path of a screen that shows it).",
        ));
    }
    if !page.is_empty() {
        return match target::find_page(facade, &page).map_err(|error| unread(&error))? {
            Some(page_id) => Ok(Target::Page { page_id }),
            None => Err(refused(target::NO_PAGE)),
        };
    }
    if !sheet.is_empty() {
        return Ok(Target::Sheet { definition_id: sheet });
    }
    if path.is_empty() {
        return Ok(Target::Record { entity, id });
    }
    Ok(Target::Screen {
        path: super::apps::app_path(&path),
        record: (!entity.is_empty()).then_some((entity, id)),
    })
}

/// A watch that began, or goes on.
pub(crate) struct Begun {
    pub watch_id: String,
    /// What it is of, by its ids: a title is the word of others.
    pub what: String,
    /// The asker watched it already.
    pub known: bool,
    /// Its last change when it was looked at.
    pub seq: i64,
    /// A change wakes the asker: it asked for that now, or when the watch began.
    pub wakes: bool,
}

fn start(place: &Place, args: &Json) -> ToolOutcome {
    let wakes = args.get("wake").and_then(Json::as_bool).unwrap_or(false);
    let hours = hours_of(args);
    let begun = match begin(place, args, Some(wakes), hours * HOUR) {
        Ok(begun) => begun,
        Err(error) => return error.outcome(),
    };
    let again = if begun.known { "still watched" } else { "watched" };
    let woken = match wakes.then(|| no_turn(place)) {
        None => String::new(),
        Some(None) => " A change starts a turn when you are not at work.".to_string(),
        Some(Some(why)) => format!(" {why}"),
    };
    ToolOutcome::text(format!(
        "{} is {again} as {} for {hours} hours. A change is told to you before your next step.{woken} Read it now if you have \
         not: only what changes from here on is told.",
        begun.what, begun.watch_id
    ))
    .with_brief(begun.watch_id)
}

/// What an agent that asks for a turn at a change is told where none comes, or where that is not known; none where one may.
fn no_turn(place: &Place) -> Option<&'static str> {
    match wake::may_wake(&place.facade, &place.conversation_id) {
        Ok(true) => None,
        Ok(false) => Some(
            "No change starts a turn of this conversation, so do not say that one will: what changes when you are not at work is \
             told to you at the next turn.",
        ),
        Err(error) => {
            tracing::warn!(
                "whether a change may start a turn of conversation {} was not read: {error}",
                place.conversation_id
            );
            Some("It is not known now whether a change starts a turn when you are not at work.")
        }
    }
}

/// The hours a watch is asked for.
pub(crate) fn hours_of(args: &Json) -> i64 {
    let settings = Settings::now();
    let hours = args.get("hours").and_then(Json::as_i64).unwrap_or(settings.hours);
    hours.clamp(1, settings.max_hours)
}

/// Watch what `args` name (`page`, `sheet`, `path`, `entity` with `id`) for `lasts` milliseconds, as the asker of `place`.
/// `wakes` says whether a change wakes the asker; none leaves that as it is, off for a new watch.
///
/// # Errors
///
/// Why it is not watched: [`ARGUMENTS`], [`TOO_MANY`], [`NOT_WATCHED`], or that it could not be read.
pub(crate) fn begin(place: &Place, args: &Json, wakes: Option<bool>, lasts: i64) -> Result<Begun, ToolError> {
    let failed = |error: Error| unread(&error);
    let target = target_of(&place.facade, args);
    if let Err(error) = &target {
        if error.code == ARGUMENTS {
            return Err(error.clone());
        }
    }
    let known = place.watches().map_err(failed)?.into_iter().find(|watch| {
        let same = target.as_ref().is_ok_and(|target| watch.target == *target);
        same && watch.ended.is_none() && watch.own == place.own
    });
    if known.is_none() {
        // before it is said that there is no such page, as the two together would tell a hidden one from none
        let count = quietly(|| count_of(&place.facade, &place.user_id)).map_err(failed)?;
        if usize::try_from(count).unwrap_or(0) >= Settings::now().max_per_user {
            return Err(ToolError::new(
                TOO_MANY,
                format!(
                    "Your user's agents watch {count} things, as many as may be. Stop some (watch action=stop), or watch a screen \
                     that shows several."
                ),
            ));
        }
    }
    let target = target?;
    let watch_id = match &known {
        Some(known) => known.watch_id.clone(),
        None => new_id(&place.facade).map_err(failed)?,
    };
    // twice for a screen: one that is another each time says nothing by being another
    let looked = as_watcher(&place.factory, &place.facade, &place.asker, |who| {
        let once = || look(&place.factory, &place.facade, &target, &watch_id, who);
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
    let mut seen = match looked {
        Ok(Some(Ok(Look::Seen(seen)))) => seen,
        Ok(Some(Ok(Look::Refused(why)))) => return Err(refused(&why)),
        Ok(None) => {
            return Err(ToolError::new(
                "not_permitted",
                "Your user may not have agents watch now.",
            ))
        }
        Ok(Some(Err(error))) | Err(error) => {
            tracing::warn!(
                "what agent {} asks to watch for user {} could not be looked at: {error}",
                place.agent_id,
                place.user_id
            );
            return Err(ToolError::new(
                "unavailable",
                "It could not be read now, so it is not watched. Try again.",
            ));
        }
    };
    let mut expires = now_millis() + lasts;
    if let (Asker::Outside(_), Some(known)) = (&place.asker, &known) {
        // another agent of the connection may have asked for longer
        expires = expires.max(known.expires);
    }
    keep(place, &target, &watch_id, known.as_ref(), &seen, (expires, wakes)).map_err(failed)?;
    let watches = place.facade.watches();
    watches.stand(&watch_id, seen.records.clone(), Some(seen.since));
    watches.stand_lists(&watch_id, std::mem::take(&mut seen.lists), seen.since);
    Ok(Begun {
        watch_id,
        what: target.plain(),
        known: known.is_some(),
        wakes: wakes.unwrap_or(known.as_ref().is_some_and(|known| known.wake)),
        seq: known.map_or(0, |known| known.change_seq),
    })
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
    known: Option<&WatchRow>,
    seen: &Seen,
    (expires, wakes): (i64, Option<bool>),
) -> Result<(), Error> {
    let facade = &place.facade;
    quietly(|| {
        in_tx(facade, || {
            let mut row = facade.make_value(WATCH)?;
            row.set("agentWatchId", Value::string(watch_id));
            row.set("expireDate", stamp(expires));
            if known.is_none() || wakes.is_some() {
                row.set("wake", Value::string(if wakes == Some(true) { "Y" } else { "N" }));
            }
            match &place.asker {
                // the run that asks now is the one whose rights it has
                Asker::Run(run_id) => {
                    row.set("agentRunId", Value::string(run_id));
                    row.set("conversationId", Value::string(&place.conversation_id));
                }
                Asker::Outside(connection) => {
                    row.set("callerId", Value::string(&connection.id));
                    row.set("tellOwn", Value::string(if place.own { "Y" } else { "N" }));
                    row.set(
                        "narrowScope",
                        connection.scope.as_ref().map_or(Value::Null, Value::string),
                    );
                }
            }
            if let Some(known) = known {
                if wakes == Some(true) && !known.wake {
                    // what came before it asked to be woken is no reason to wake it
                    row.set("wakeSeq", Value::I64(known.change_seq));
                }
                return row.update(facade);
            }
            let now = now_millis();
            for (name, value) in [("userId", &place.user_id), ("agentId", &place.agent_id)] {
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
            row.set("wakeSeq", Value::I64(0));
            row.create(facade)
        })
    })
}

fn wait(place: &Place, args: &Json) -> ToolOutcome {
    let watches = match place.watches() {
        Ok(watches) => watches,
        Err(error) => return unread(&error).outcome(),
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

pub(crate) fn list(place: &Place) -> ToolOutcome {
    let watches = match place.watches() {
        Ok(watches) => watches,
        Err(error) => return unread(&error).outcome(),
    };
    if watches.is_empty() {
        return ToolOutcome::text("You watch nothing.");
    }
    // one that ended starts no turn
    let asks = |watch: &WatchRow| watch.wake && watch.ended.is_none();
    let why = watches.iter().any(asks).then(|| no_turn(place)).flatten();
    let now = now_millis();
    let lines = watches.iter().map(|watch| {
        let state = match (&watch.ended, watch.has_news()) {
            (Some(reason), _) => reason.clone(),
            (None, true) => "changed, told next".to_string(),
            (None, false) => "no change to tell".to_string(),
        };
        let left = ((watch.expires - now).max(0) + HOUR - 1) / HOUR;
        let wakes = match (asks(watch), why) {
            (false, _) => "",
            (true, None) => ", wakes you",
            (true, Some(_)) => ", asks to wake you",
        };
        format!(
            "{}: {}, {state}, {left} h left{wakes}",
            watch.watch_id,
            watch.target.plain()
        )
    });
    let lines: Vec<String> = lines.collect();
    let why = why.map(|why| format!("\n{why}")).unwrap_or_default();
    ToolOutcome::text(format!("{}{why}", lines.join("\n"))).with_brief(format!("{} watched", lines.len()))
}

fn stop(place: &Place, watch_id: &str) -> ToolOutcome {
    if watch_id.is_empty() {
        return match agent_watch::end_all(&place.facade, &place.conversation_id, EndReason::Stopped) {
            Ok(0) => ToolOutcome::text("You watched nothing."),
            Ok(count) => ToolOutcome::text(format!("Stopped: {count} watched no more.")),
            Err(error) => unread(&error).outcome(),
        };
    }
    match place.watches().map(|watches| {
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
            Err(error) => unread(&error).outcome(),
        },
        Err(error) => unread(&error).outcome(),
    }
}

crate::submit_tool!(Watch);
