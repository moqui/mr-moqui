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

/// Mark what was told, in the transaction in place. What came to a watch meanwhile is told next, with what it was told now.
pub(crate) fn mark_told(facade: &EntityFacade, told: &[(String, i64)]) -> Result<(), Error> {
    for (watch_id, seq) in told {
        on_row(facade, watch_id, |stored, present| {
            stored.set("toldSeq", Value::I64(*seq));
            if present.change_seq == *seq {
                stored.set("changesJson", Value::Null);
            }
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
        let over = |why: &str| format!("- {}, {}: {why}", watch.watch_id, watch.target.plain());
        let ended = |reason: &str| match reason {
            "expired" => over("its time ran out. Watch it again if you still need it"),
            _ => over("it ended, as it is not there any more or the user may not see it"),
        };
        let line = match watch.ended.as_deref() {
            Some(reason) => ended(reason),
            None => {
                let line = as_watcher(factory, facade, &watch.run_id, |run| {
                    let looked = look(
                        factory,
                        facade,
                        &watch.target,
                        &watch.watch_id,
                        (&run.agent_id, &run.run_id),
                    )?;
                    Ok::<_, Error>(match looked {
                        Look::Refused(_) => None,
                        Look::Seen(seen) => Some(line_of(watch, &seen)),
                    })
                });
                match line.and_then(Option::transpose) {
                    Ok(Some(Some(line))) => line,
                    Err(error) => {
                        tracing::warn!(
                            "agent watch {} is told as changed alone, as it was not looked at: {error}",
                            watch.watch_id
                        );
                        over("changed; it could not be looked at now to say by whom")
                    }
                    Ok(_) => {
                        end(facade, &watch.watch_id, EndReason::Refused)?;
                        told.push((watch.watch_id.clone(), watch.change_seq + 1));
                        lines.push(ended("refused"));
                        continue;
                    }
                }
            }
        };
        told.push((watch.watch_id.clone(), watch.change_seq));
        lines.push(line);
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

/// One watch and what came of it, as its user may be told.
fn line_of(watch: &WatchRow, seen: &Seen) -> String {
    let mut all = Told::default();
    for change in &watch.changes {
        all.join(change.clone());
    }
    let mut line = format!("- {}, {}: ", watch.watch_id, prompt::one_line(&seen.title, 200));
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
    if let Ok(at) = jiff::Timestamp::from_millisecond(all.at) {
        line.push_str(&format!(", last at {}", at.strftime("%Y-%m-%d %H:%M:%S UTC")));
    }
    let named = |names: Vec<String>| {
        let more = names.len().saturating_sub(NAMED);
        let mut text = names[..names.len() - more].join(", ");
        if more > 0 {
            text.push_str(&format!(" and {more} more"));
        }
        text
    };
    // a heading that is not there any more was changed too, or its section is gone
    let headings = all.sections.iter().filter_map(|hash| seen.headings.get(hash));
    let headings: Vec<String> = headings
        .map(|heading| match heading.as_str() {
            "" => "the text before the first heading".to_string(),
            heading => format!("\"{}\"", prompt::one_line(heading, 120)),
        })
        .collect();
    if !headings.is_empty() && seen.mark.sections.len() > 1 {
        line.push_str(&format!(". Sections: {}", named(headings)));
    }
    if all.removed > 0 {
        line.push_str(&format!(". Removed or renamed sections: {}", all.removed));
    }
    if !all.fields.is_empty() {
        line.push_str(&format!(". Fields: {}", named(all.fields)));
    }
    line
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
