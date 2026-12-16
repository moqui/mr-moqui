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

//! A repeated Adjust (plans/archive/LLM-A2A-Assist2.md AS28): each canvas Adjust is kept in its user message's metadata as
//! `adjust {text, dialect, artifactId}`; when the same user asks for a similar change on another canvas, the request is
//! proposed as a lesson of theirs on the dialect's skill, which the agent loads each time it writes a canvas.

use std::collections::BTreeSet;

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::run::{self, in_tx};
use crate::text_of;

/// How alike two requests must be (the share of their words they have in common), and how many words at least.
const SIMILAR: f64 = 0.5;
const MIN_SHARED: usize = 2;
/// How many of the user's latest Adjusts are compared.
const LOOK_BACK: usize = 100;

/// The words of a request that say something: lower case, three letters or more, not a common word.
fn words(text: &str) -> BTreeSet<String> {
    const COMMON: &[&str] = &[
        "the", "and", "for", "with", "this", "that", "make", "please", "can", "you", "use", "show", "into", "from",
        "its", "are", "not", "but", "all",
    ];
    text.split(|ch: char| !ch.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|word| word.chars().count() >= 3 && !COMMON.contains(&word.as_str()))
        .collect()
}

/// Whether two Adjust requests ask for the same change: at least half their words in common, and two or more.
#[must_use]
pub(crate) fn similar(left: &str, right: &str) -> bool {
    let (left, right) = (words(left), words(right));
    let shared = left.intersection(&right).count();
    let all = left.union(&right).count();
    // the counts are small, so the conversion is exact
    #[allow(clippy::cast_precision_loss)]
    let share = if all == 0 { 0.0 } else { shared as f64 / all as f64 };
    shared >= MIN_SHARED && share >= SIMILAR
}

/// An earlier Adjust of `user_id`'s on another canvas than `artifact_id` that asks for what `request` does.
///
/// # Errors
///
/// The messages cannot be read.
pub(crate) fn earlier_like(
    facade: &EntityFacade,
    user_id: &str,
    artifact_id: &str,
    request: &str,
) -> Result<Option<String>, Error> {
    let rows = facade
        .find(run::MESSAGE)?
        .eq("userId", Value::string(user_id))
        .condition(moqui_db::sql::Condition::like(
            "metadataJson",
            Value::string("%\"adjust\":%"),
        ))
        .order_by("createdDate", true)
        .limit(i64::try_from(LOOK_BACK).unwrap_or(100))
        .disable_authz()
        .list()?;
    Ok(rows.values().iter().find_map(|row| {
        let metadata: Json = serde_json::from_str(&text_of(row, "metadataJson")?).ok()?;
        let adjust = metadata.get("adjust")?;
        let other = adjust.get("artifactId").and_then(Json::as_str)?;
        let text = adjust.get("text").and_then(Json::as_str)?;
        (other != artifact_id && similar(text, request)).then(|| text.to_string())
    }))
}

/// Keep an Adjust in the metadata of the user message its turn stored (by its client message id); a turn that was
/// queued behind an active run has no message yet and keeps none.
///
/// # Errors
///
/// The message cannot be read or written.
pub(crate) fn remember(
    facade: &EntityFacade,
    conversation_id: &str,
    client_message_id: &str,
    request: &str,
    dialect: &str,
    artifact_id: &str,
) -> Result<(), Error> {
    in_tx(facade, || {
        let Some(mut message) = facade
            .find(run::MESSAGE)?
            .eq("conversationId", Value::string(conversation_id))
            .eq("clientMessageId", Value::string(client_message_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(());
        };
        let mut metadata: Json = text_of(&message, "metadataJson")
            .and_then(|text| serde_json::from_str(&text).ok())
            .filter(Json::is_object)
            .unwrap_or_else(|| json!({}));
        metadata["adjust"] = json!({"text": request, "dialect": dialect, "artifactId": artifact_id});
        message.set("metadataJson", Value::string(metadata.to_string()));
        message.update(facade)
    })
}

/// The lesson a repeated Adjust proposes: the user's request, which the agent then reads when it writes a canvas.
#[must_use]
pub(crate) fn lesson_of(request: &str) -> String {
    let text = format!(
        "This user asked for this on more than one canvas; do it from the start: {}",
        crate::prompt::one_line(request, 240)
    );
    text.chars().take(crate::memory::LESSON_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_that_ask_for_the_same_change_are_similar_and_others_are_not() {
        assert!(similar(
            "Make it a line chart by month",
            "use a line chart grouped by month please"
        ));
        assert!(!similar("Make it a line chart", "add the customer name column"));
        assert!(!similar("chart", "chart"), "one shared word is not enough");
        assert!(lesson_of("show totals\nin bold").ends_with("do it from the start: show totals in bold"));
    }

    #[test]
    fn an_adjust_is_kept_on_its_message_and_found_from_another_canvas_only() {
        let facade = moqui_core::testing::open();
        let mut message = facade.make_value(run::MESSAGE).unwrap();
        for (name, value) in [
            ("agentMessageId", "ADJ_M1"),
            ("conversationId", "ADJ_C1"),
            ("userId", "EX_JOHN_DOE"),
            ("role", "user"),
            ("clientMessageId", "m-adjust-1"),
        ] {
            message.set(name, Value::string(value));
        }
        message.set("messageSeq", Value::I64(1));
        message.create(&facade).unwrap();
        remember(
            &facade,
            "ADJ_C1",
            "m-adjust-1",
            "Make it a line chart by month",
            "openui",
            "ART1",
        )
        .unwrap();
        remember(&facade, "ADJ_C1", "no-such-message", "ignored", "openui", "ART1").unwrap();
        assert_eq!(
            earlier_like(&facade, "EX_JOHN_DOE", "ART2", "a line chart by month")
                .unwrap()
                .as_deref(),
            Some("Make it a line chart by month")
        );
        assert!(
            earlier_like(&facade, "EX_JOHN_DOE", "ART1", "a line chart by month")
                .unwrap()
                .is_none(),
            "the same canvas"
        );
        assert!(earlier_like(&facade, "OTHER_USER", "ART2", "a line chart by month")
            .unwrap()
            .is_none());
    }
}
