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

//! A person's thumbs on an agent's answer as a score (plans/archive/LLM-A2A-Assist2.md AS29): a 👍 or 👎 reaction on an
//! agent's reply in a chat room, by any member, and the drawer's Helpful and Not helpful, are one `AgentScore` per user
//! and run of the scorer `USER_FEEDBACK` (1 or 0, source `AgssReview`), which the Evals screens show beside the others.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::run::in_tx;

/// The seeded scorer of a person's thumbs (AgentEvalData.xml).
pub const SCORER: &str = "USER_FEEDBACK";
const SCORE: &str = "moqui.agent.AgentScore";

/// A rating as a reaction key gives it: 👍 is `up`, 👎 is `down` (with or without a skin tone or a variation
/// selector), anything else none.
#[must_use]
pub fn rating_of_key(key: &str) -> Option<&'static str> {
    let bare: String = key
        .chars()
        .filter(|ch| !matches!(*ch as u32, 0xFE0F | 0x1F3FB..=0x1F3FF))
        .collect();
    match bare.trim() {
        "\u{1F44D}" | "+1" => Some("up"),
        "\u{1F44E}" | "-1" => Some("down"),
        _ => None,
    }
}

fn score_of(rating: &str) -> Option<i64> {
    match rating {
        "up" => Some(1),
        "down" => Some(0),
        _ => None,
    }
}

/// Keep `user_id`'s rating of run `run_id`: `rating` (up or down) replaces theirs; with none, `removed` (the rating
/// taken back) removes theirs only when it is that one, and with neither theirs goes. `reason` is a note kept with it.
///
/// # Errors
///
/// The scores cannot be read or written.
pub fn record(
    facade: &EntityFacade,
    run_id: &str,
    user_id: &str,
    rating: Option<&str>,
    removed: Option<&str>,
    reason: Option<&str>,
) -> Result<(), Error> {
    if run_id.is_empty() || user_id.is_empty() {
        return Ok(());
    }
    in_tx(facade, || {
        let theirs = facade
            .find(SCORE)?
            .eq("scorerId", Value::string(SCORER))
            .eq("agentRunId", Value::string(run_id))
            .eq("scoredByUserId", Value::string(user_id))
            .for_update(true)
            .disable_authz()
            .list()?;
        let taken_back = removed.and_then(score_of);
        for row in theirs.values() {
            let score = crate::int_of(row, "score");
            let goes = rating.is_some() || taken_back.is_none() || score == taken_back;
            if goes {
                row.delete(facade)?;
            }
        }
        let Some(score) = rating.and_then(score_of) else {
            return Ok(());
        };
        let mut row = facade.make_value(SCORE)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("scorerId", Value::string(SCORER));
        row.set("sourceEnumId", Value::string("AgssReview"));
        row.set("agentRunId", Value::string(run_id));
        row.set("score", Value::I64(score));
        row.set("passed", Value::string(if score == 1 { "Y" } else { "N" }));
        if let Some(reason) = reason.filter(|reason| !reason.trim().is_empty()) {
            row.set("reason", Value::string(reason));
        }
        row.set("scoredByUserId", Value::string(user_id));
        row.set("scoredDate", moqui_core::user::now_value());
        row.create(facade)
    })
}

/// The run an agent's chat reply came from (its content's `assist.runId`), else none.
#[must_use]
pub fn run_of_reply(content_json: Option<&str>) -> Option<String> {
    let content: serde_json::Value = serde_json::from_str(content_json?).ok()?;
    content
        .get("assist")
        .and_then(|assist| assist.get("runId"))
        .and_then(serde_json::Value::as_str)
        .filter(|run_id| !run_id.is_empty())
        .map(str::to_string)
}

/// The ratings `user_id` gave run `run_id` (for tests and the Evals screens): their scores.
///
/// # Errors
///
/// The scores cannot be read.
pub fn scores_of(facade: &EntityFacade, run_id: &str, user_id: &str) -> Result<Vec<i64>, Error> {
    Ok(facade
        .find(SCORE)?
        .eq("scorerId", Value::string(SCORER))
        .eq("agentRunId", Value::string(run_id))
        .eq("scoredByUserId", Value::string(user_id))
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| crate::int_of(row, "score"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbs_are_one_score_per_user_and_run_and_taking_one_back_removes_only_it() {
        let facade = moqui_core::testing::open();
        assert_eq!(rating_of_key("\u{1F44D}\u{1F3FD}"), Some("up"));
        assert_eq!(rating_of_key("\u{1F44E}\u{FE0F}"), Some("down"));
        assert_eq!(rating_of_key("\u{1F389}"), None);
        record(&facade, "FB_R1", "ann", Some("up"), None, Some("good")).unwrap();
        assert_eq!(scores_of(&facade, "FB_R1", "ann").unwrap(), vec![1]);
        record(&facade, "FB_R1", "bob", Some("down"), None, None).unwrap();
        record(&facade, "FB_R1", "ann", Some("down"), None, None).unwrap();
        assert_eq!(
            scores_of(&facade, "FB_R1", "ann").unwrap(),
            vec![0],
            "a new rating replaces the user's own"
        );
        record(&facade, "FB_R1", "ann", None, Some("up"), None).unwrap();
        assert_eq!(
            scores_of(&facade, "FB_R1", "ann").unwrap(),
            vec![0],
            "taking back 👍 leaves 👎"
        );
        record(&facade, "FB_R1", "ann", None, Some("down"), None).unwrap();
        assert!(scores_of(&facade, "FB_R1", "ann").unwrap().is_empty());
        assert_eq!(
            scores_of(&facade, "FB_R1", "bob").unwrap(),
            vec![0],
            "another member's stays"
        );
        assert_eq!(
            run_of_reply(Some(r#"{"assist":{"kind":"reply","runId":"R9"}}"#)).as_deref(),
            Some("R9")
        );
        assert_eq!(run_of_reply(Some(r#"{"text":"hi"}"#)), None);
    }
}
