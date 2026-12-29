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

//! What an agent is told of the changes of what it watches: a note at the end of its conversation, before its next step
//! ([`tell`]) or as what starts a turn ([`super::wake`]). It says what changed, who changed it and when, and never a value or
//! a text, which the agent reads with its usual tools and under its user's rights. Headings and names are others' words, so it
//! is marked as untrusted. Whether the user may still see it is asked first; the note says so where they may not.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_core::service::call::{sync_checked, CallOptions};
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Map, Value as Json};

use super::target::{look, Look, Seen};
use super::{as_watcher, end, of_conversation, on_row, EndReason, Told, WatchRow, Who};
use crate::prompt;
use crate::run::{held, in_tx, mode_note, quietly, step, Hold, Holder, RunRow};

/// The metadata key of such a note, and of one that started its turn.
pub(crate) const NOTE: &str = "watch";
pub(crate) const WAKE: &str = "wake";
/// The sections and fields named of one watch.
const NAMED: usize = 12;

/// The metadata of a note of changes.
pub(crate) fn metadata(wakes: bool) -> Map<String, Json> {
    let mut metadata = Map::from_iter([(NOTE.to_string(), json!(true))]);
    if wakes {
        metadata.insert(WAKE.to_string(), json!(true));
    }
    metadata
}

/// Whether a note's stored metadata says that it started its turn.
pub(crate) fn wakes(metadata: &str) -> bool {
    serde_json::from_str::<Map<String, Json>>(metadata).is_ok_and(|metadata| metadata.contains_key(WAKE))
}

/// What was told, and up to which change of each watch.
pub(crate) struct Said {
    pub text: String,
    pub told: Vec<(String, i64)>,
}

/// Tell the agent of `run` what changed of what its conversation watches, while `holder` holds the run's lease. One that
/// could not be told is logged, and told at the next step.
pub(crate) fn tell(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    run: &RunRow,
    holder: &Holder,
) -> bool {
    let told = quietly(|| of_conversation(facade, &run.conversation_id)).and_then(|watches| {
        let news: Vec<WatchRow> = watches.into_iter().filter(WatchRow::has_news).collect();
        if news.is_empty() {
            return Ok(false);
        }
        let Some(said) = say(factory, facade, &news)? else {
            return Ok(false);
        };
        quietly(|| {
            in_tx(facade, || {
                held(facade, &run.run_id, holder, Hold::Lease)?;
                mode_note::store_parts(facade, run, &[step::Part::text(&said.text)], &metadata(false))?;
                mark_told(facade, &said.told)
            })
        })?;
        Ok(true)
    });
    told.unwrap_or_else(|error| {
        tracing::error!(
            "the changes conversation {} watches for were not told: {error}",
            run.conversation_id
        );
        false
    })
}

/// Mark what was told, in the transaction in place. What came to a watch meanwhile is told next.
pub(crate) fn mark_told(facade: &EntityFacade, told: &[(String, i64)]) -> Result<(), Error> {
    for (watch_id, seq) in told {
        on_row(facade, watch_id, |stored, present| {
            stored.set("toldSeq", Value::I64(*seq));
            let left: Vec<&Told> = present.changes.iter().filter(|change| change.seq > *seq).collect();
            let left = match left.is_empty() {
                true => Value::Null,
                false => Value::string(serde_json::to_string(&left).map_err(|error| Error::new(error.to_string()))?),
            };
            stored.set("changesJson", left);
            stored.update(facade)
        })?;
    }
    Ok(())
}

/// The words for the changes of `news`, watches of one conversation; none when there are none. One that cannot be looked at
/// now is told as changed and no more, so that it does not keep back the others.
///
/// # Errors
///
/// Returns an error when the end of one could not be stored.
pub(crate) fn say(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    news: &[WatchRow],
) -> Result<Option<Said>, Error> {
    let (mut lines, mut told) = (Vec::new(), Vec::new());
    for watch in news {
        for line in lines_of(factory, facade, watch, &[&watch.changes])? {
            told.push((watch.watch_id.clone(), line.seq));
            lines.push(line.text);
        }
    }
    if lines.is_empty() {
        return Ok(None);
    }
    let text = format!(
        "What you watch changed. This says only what and by whom: read it again before you build on it.\n{}",
        prompt::untrusted("watch", &lines.join("\n"))
    );
    Ok(Some(Said { text, told }))
}

/// What came of a watch.
pub(crate) struct Line {
    pub text: String,
    /// The last change of the watch it tells of.
    pub seq: i64,
    /// Why the watch is no more, when it is not.
    pub ended: Option<&'static str>,
    /// The same as fields, for a program: `watch`, `what`, `by`, `times`, `at`, `sections`, `fields`, `gone`. What it is
    /// called, by whom and which sections are the words of others.
    pub parts: Json,
}

/// What came of `watch`, looked at now as its user: a line for each of `groups`, some of its changes. One line alone for
/// one that ends with this look, and for one that cannot be looked at now, which is told as changed. The last line of one
/// that has ended is that it has.
///
/// # Errors
///
/// Returns an error when the end of the watch could not be stored.
pub(crate) fn lines_of(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    watch: &WatchRow,
    groups: &[&[Told]],
) -> Result<Vec<Line>, Error> {
    let over = |why: &str, seq: i64, ended: Option<&'static str>| {
        vec![Line {
            text: format!("- {}, {}: {why}", watch.watch_id, watch.target.plain()),
            seq,
            ended,
            parts: json!({"watch": watch.watch_id, "what": watch.target.plain(), "ended": ended}),
        }]
    };
    let looked = || {
        let lines = as_watcher(factory, facade, &watch.asker(), |who| {
            Ok::<_, Error>(match look(factory, facade, &watch.target, &watch.watch_id, who)? {
                Look::Refused(_) => None,
                Look::Seen(seen) => Some(
                    groups
                        .iter()
                        .map(|changes| line_of(watch, changes, &seen))
                        .collect::<Vec<Line>>(),
                ),
            })
        });
        lines.and_then(Option::transpose).map(Option::flatten)
    };
    let unknown = |error: &Error| {
        tracing::warn!(
            "agent watch {} is told as changed alone, as it was not looked at: {error}",
            watch.watch_id
        );
        over(
            "changed; it could not be looked at now to say by whom",
            watch.change_seq,
            None,
        )
    };
    let ended = |reason: &str, seq: i64| match reason {
        "expired" => over(
            "its time ran out. Watch it again if you still need it",
            seq,
            Some("expired"),
        ),
        "stopped" => over("it was stopped", seq, Some("stopped")),
        _ => over(
            "it ended, as it is not there any more or the user may not see it",
            seq,
            Some("refused"),
        ),
    };
    if let Some(reason) = watch.ended.as_deref() {
        // what came before its end is told first, where they may still see it
        let untold = matches!(reason, "expired" | "stopped") && groups.iter().any(|changes| !changes.is_empty());
        let mut lines = match untold.then(looked) {
            Some(Ok(lines)) => lines.unwrap_or_default(),
            Some(Err(error)) => unknown(&error),
            None => Vec::new(),
        };
        lines.extend(ended(reason, watch.change_seq));
        return Ok(lines);
    }
    match looked() {
        Ok(Some(lines)) => Ok(lines),
        Err(error) => Ok(unknown(&error)),
        Ok(None) => {
            end(facade, &watch.watch_id, EndReason::Refused)?;
            Ok(ended("refused", watch.change_seq + 1))
        }
    }
}

/// Some changes of a watch in words, as its user may be told.
fn line_of(watch: &WatchRow, changes: &[Told], seen: &Seen) -> Line {
    let mut all = Told::default();
    for change in changes {
        all.join(change.clone());
    }
    let what = prompt::one_line(&seen.title, 200);
    let mut line = format!("- {}, {what}: ", watch.watch_id);
    line.push_str(match (seen.mark.gone, all.times) {
        (true, _) => "deleted",
        (false, 0 | 1) => "changed",
        (false, _) => "changed ",
    });
    if !seen.mark.gone && all.times > 1 {
        line.push_str(&format!("{} times", all.times));
    }
    let who = names(&all.who);
    if !who.is_empty() {
        line.push_str(&format!(" by {}", who.join(", ")));
    }
    let at = jiff::Timestamp::from_millisecond(all.at).ok().filter(|_| all.at > 0);
    if let Some(at) = at {
        line.push_str(&format!(", last at {}", at.strftime("%Y-%m-%d %H:%M:%S UTC")));
    }
    let named = |names: &[String]| {
        let more = names.len().saturating_sub(NAMED);
        let mut text = names[more..].join(", ");
        if more > 0 {
            text.push_str(&format!(" and {more} more"));
        }
        text
    };
    // a heading that is not there any more was changed too, or its section is gone
    let headings = all.sections.iter().filter_map(|hash| seen.headings.get(hash));
    let headings: Vec<String> = headings.map(|heading| prompt::one_line(heading, 120)).collect();
    let sections = if seen.mark.sections.len() > 1 {
        headings
    } else {
        Vec::new()
    };
    if !sections.is_empty() {
        let quoted: Vec<String> = sections
            .iter()
            .map(|heading| match heading.as_str() {
                "" => "the text before the first heading".to_string(),
                heading => format!("\"{heading}\""),
            })
            .collect();
        line.push_str(&format!(". Sections: {}", named(&quoted)));
    }
    let takers = all.taken.iter().filter_map(|hash| seen.takers.get(hash));
    let taken: Vec<(String, String)> = takers
        .map(|(who, section)| {
            (
                names(std::slice::from_ref(who)).join(""),
                prompt::one_line(section, 120),
            )
        })
        .collect();
    if !taken.is_empty() {
        let each: Vec<String> = taken
            .iter()
            .map(|(who, section)| format!("{who} on \"{section}\""))
            .collect();
        line.push_str(&format!(". At work on a section now: {}", named(&each)));
    }
    if all.removed > 0 {
        line.push_str(&format!(". Removed or renamed sections: {}", all.removed));
    }
    if !all.fields.is_empty() {
        line.push_str(&format!(". Fields: {}", named(&all.fields)));
    }
    if all.old > 0 {
        line.push_str(&format!(". Of the first {} of them no more is known", all.old));
    }
    Line {
        text: line,
        // one that was told with no change of its own is told of all there is
        seq: if all.seq > 0 { all.seq } else { watch.change_seq },
        ended: None,
        parts: json!({"watch": watch.watch_id, "what": what, "by": who, "times": all.times.max(1),
            "at": at.map(|at| at.to_string()), "sections": sections,
            "working": taken.iter().map(|(who, section)| json!({"who": who, "section": section})).collect::<Vec<_>>(), "removedSections": all.removed, "fields": all.fields,
            "gone": seen.mark.gone}),
    }
}

/// Those who changed it, as the current user is told what others are called.
fn names(who: &[Who]) -> Vec<String> {
    let ids: Vec<Value> = who
        .iter()
        .filter_map(|who| who.user.as_ref())
        .map(Value::string)
        .collect();
    let known = if ids.is_empty() {
        None
    } else {
        let parameters = BTreeMap::from([("userIdList".to_string(), Value::List(ids))]);
        let options = CallOptions {
            disable_authz: true,
            ..CallOptions::default()
        };
        match sync_checked("org.moqui.ui.WatchServices.get#UserNames", &parameters, &options) {
            Ok(mut out) => out.remove("nameMap"),
            Err(error) => {
                tracing::error!("the names of those who changed what an agent watches were not read: {error}");
                None
            }
        }
    };
    let name = |user_id: &str| {
        let name = match &known {
            Some(Value::Map(names)) => names.get(user_id).filter(|name| !name.is_null()).map(to_plain_string),
            _ => None,
        };
        name.map(|name| prompt::one_line(&name, 100))
            .unwrap_or_else(|| "another user".to_string())
    };
    who.iter()
        .map(|who| match (&who.agent, &who.user) {
            (Some(agent), Some(user)) => format!("the agent {agent} for {}", name(user)),
            (Some(agent), None) => format!("the agent {agent}"),
            (None, Some(user)) => name(user),
            (None, None) => "the server".to_string(),
        })
        .collect()
}
