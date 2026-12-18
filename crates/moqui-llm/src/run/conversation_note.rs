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

//! What a component tells the model of a conversation once, such as the instructions of the repositories its tools work
//! in (dev-aide): a note stored as the mode's are ([`super::mode_note`]), at the end of the history when a step finds the
//! conversation without it, so it is told in a conversation's first step and then stays in the history the prefix cache
//! holds. A compaction that summarizes it away has it told again at the next step, and so does a step whose note would be
//! of another variant (a model with a smaller window, told less). A component submits a
//! [`ConversationNote`] with [`submit_conversation_note!`](crate::submit_conversation_note); one that fails is logged
//! and left out, and the others go on.

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Map, Value as Json};

use super::mode_note::ROLE;
use super::{quietly, Holder, RunRow, MESSAGE};
use crate::text_of;
use crate::tools::ClientCaps;
use crate::window;

/// The metadata key that names the note a message is.
pub const NOTE: &str = "note";
/// The metadata key of the note's variant.
const VARIANT: &str = "variant";

/// What a note is asked for: the run that is about to call its model.
pub struct NoteAsk<'a> {
    pub factory: &'a Arc<ExecutionContextFactory>,
    pub facade: &'a EntityFacade,
    pub conversation_id: &'a str,
    pub user_id: &'a str,
    pub agent_id: &'a str,
    /// A worker's run has its manager's.
    pub parent_run_id: Option<&'a str>,
    pub caps: &'a ClientCaps,
    /// The context window of the model the step calls, in tokens, when it is known.
    pub context_window: Option<u32>,
}

/// A note that a component tells a conversation once.
pub trait ConversationNote: Send + Sync {
    /// Its name in the metadata of its message (`note`), by which it is told once.
    fn key(&self) -> &'static str;

    /// Its text for the run `ask` describes; `None` when it has nothing to tell there, which is asked again at the next
    /// step.
    ///
    /// # Errors
    ///
    /// Returns an error when it cannot be made; the note is then left out of this step.
    fn text(&self, ask: &NoteAsk<'_>) -> Result<Option<String>, Error>;

    /// Which of its texts the step would tell, cheaply: a note told as another variant is told again. One variant by
    /// default.
    fn variant(&self, _ask: &NoteAsk<'_>) -> String {
        String::new()
    }
}

/// A note submitted with [`submit_conversation_note!`](crate::submit_conversation_note).
pub struct ConversationNoteRegistration {
    pub note: &'static dyn ConversationNote,
}

inventory::collect!(ConversationNoteRegistration);

/// Register a note (a static [`ConversationNote`]) from a linked crate.
#[macro_export]
macro_rules! submit_conversation_note {
    ($note:expr) => {
        $crate::tools::submit! {
            $crate::run::conversation_note::ConversationNoteRegistration { note: $note }
        }
    };
}

/// The key and variant of each note the conversation's active messages have, the newest first.
fn told(facade: &EntityFacade, conversation_id: &str) -> Result<Vec<(String, String)>, Error> {
    let rows = facade
        .find(MESSAGE)?
        .condition(window::active_messages(conversation_id, None))
        .eq("role", Value::string(ROLE))
        .select_field("messageSeq")
        .select_field("metadataJson")
        .order_by("messageSeq", true)
        .disable_authz()
        .list()?;
    Ok(rows
        .values()
        .iter()
        .filter_map(|row| text_of(row, "metadataJson"))
        .filter_map(|text| serde_json::from_str::<Map<String, Json>>(&text).ok())
        .filter_map(|metadata| {
            let key = metadata.get(NOTE).and_then(Json::as_str)?.to_string();
            let variant = metadata
                .get(VARIANT)
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string();
            Some((key, variant))
        })
        .collect())
}

/// Tell the conversation of `run` each registered note it does not have as the variant the step would tell, while
/// `holder` holds the run's lease. Out: whether one was told. A note that cannot be made, read or stored is logged and
/// left out of this step: the step goes on without it.
pub(crate) fn tell(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    run: &RunRow,
    holder: &Holder,
    context_window: Option<u32>,
) -> bool {
    let mut notes = inventory::iter::<ConversationNoteRegistration>.into_iter().peekable();
    if notes.peek().is_none() {
        return false;
    }
    let told = match quietly(|| told(facade, &run.conversation_id)) {
        Ok(told) => told,
        Err(error) => {
            tracing::error!(
                "the notes of conversation {} were not read, so none is told: {error}",
                run.conversation_id
            );
            return false;
        }
    };
    let ask = NoteAsk {
        factory,
        facade,
        conversation_id: &run.conversation_id,
        user_id: &run.user_id,
        agent_id: &run.agent_id,
        parent_run_id: run.parent_run_id.as_deref(),
        caps: &run.caps,
        context_window,
    };
    let mut any = false;
    for registered in notes {
        let key = registered.note.key();
        let variant = registered.note.variant(&ask);
        // the newest of its notes says what was told
        if told
            .iter()
            .find(|(known, _)| known == key)
            .is_some_and(|(_, was)| *was == variant)
        {
            continue;
        }
        let text = match registered.note.text(&ask) {
            Ok(Some(text)) if !text.trim().is_empty() => text,
            Ok(_) => continue,
            Err(error) => {
                tracing::error!(
                    "the note {key} of conversation {} was not made: {error}",
                    run.conversation_id
                );
                continue;
            }
        };
        let mut metadata = Map::from_iter([(NOTE.to_string(), json!(key))]);
        if !variant.is_empty() {
            metadata.insert(VARIANT.to_string(), json!(variant));
        }
        match super::mode_note::store_held(facade, run, holder, &text, &metadata) {
            Ok(_) => any = true,
            Err(error) => {
                tracing::error!(
                    "the note {key} of conversation {} was not stored: {error}",
                    run.conversation_id
                );
            }
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::model::tests::{asked, bed, ended, row, rows, USER};
    use super::super::tasks::tests::calls;
    use super::super::{start_run, RunState, StartRequest, MESSAGE};
    use super::{ConversationNote, NoteAsk, NOTE};
    use crate::provider::fake;

    /// A component's note, for the agent `noted` alone.
    struct Noted;

    impl ConversationNote for Noted {
        fn key(&self) -> &'static str {
            "testNote"
        }

        fn text(&self, ask: &NoteAsk<'_>) -> Result<Option<String>, moqui_lib::error::Error> {
            Ok((ask.agent_id == "noted").then(|| format!("Told once, in a window of {:?}", ask.context_window)))
        }
    }

    crate::submit_conversation_note!(&Noted);

    /// The variant of the agent `varied`'s note, as the test sets it.
    static VARIANT: std::sync::Mutex<&str> = std::sync::Mutex::new("wide");

    /// A note of two variants, for the agent `varied` alone.
    struct Varied;

    impl ConversationNote for Varied {
        fn key(&self) -> &'static str {
            "testVaried"
        }

        fn text(&self, ask: &NoteAsk<'_>) -> Result<Option<String>, moqui_lib::error::Error> {
            Ok((ask.agent_id == "varied").then(|| format!("Told as {}", self.variant(ask))))
        }

        fn variant(&self, _ask: &NoteAsk<'_>) -> String {
            (*moqui_lib::sync::lock(&VARIANT)).to_string()
        }
    }

    crate::submit_conversation_note!(&Varied);

    /// A component's note is told in a conversation's first step, with the model's window, stored once, and is in each
    /// later request at the same place.
    #[test]
    fn a_components_note_is_told_once_and_stays_in_the_history() {
        let bed = bed("noted", r#"<bind feature="noted" model="noted-a"/>"#);
        let _entered = bed.ctx.enter();
        row(
            &bed.facade,
            "moqui.agent.AgentDefinition",
            &[
                ("agentId", "noted"),
                ("agentName", "noted"),
                ("featureId", "noted"),
                ("surfaces", "drawer"),
            ],
        );
        fake::script(
            "noted-a",
            vec![
                calls(&[("dates", json!({}))]),
                calls(&[("dates", json!({}))]),
                fake::Reply::text("Done"),
            ],
        );
        let request = StartRequest {
            user_id: USER.to_string(),
            agent_id: "noted".to_string(),
            text: "Look".to_string(),
            ..StartRequest::default()
        };
        let run_id = start_run(&bed.factory, &request).unwrap().run_id;
        assert_eq!(ended(&bed, &run_id), RunState::Completed);
        assert_eq!(asked("noted-a"), 3);
        for sent in fake::requests("noted-a") {
            let sent = sent.to_string();
            assert_eq!(
                sent.matches("Told once, in a window of Some(32768)").count(),
                1,
                "{sent}"
            );
        }
        let run = super::super::load_run(&bed.facade, &run_id).unwrap().unwrap();
        let notes = rows(&bed, MESSAGE, "conversationId", &run.conversation_id)
            .iter()
            .filter(|row| {
                crate::text_of(row, "metadataJson")
                    .is_some_and(|text| text.contains(&format!("\"{NOTE}\":\"testNote\"")))
            })
            .count();
        assert_eq!(notes, 1);
    }

    /// A later turn whose note would be of another variant (another model's window) is told that one, after the first.
    #[test]
    fn a_note_of_another_variant_is_told_again() {
        let bed = bed("varied", r#"<bind feature="varied" model="varied-a"/>"#);
        let _entered = bed.ctx.enter();
        row(
            &bed.facade,
            "moqui.agent.AgentDefinition",
            &[
                ("agentId", "varied"),
                ("agentName", "varied"),
                ("featureId", "varied"),
                ("surfaces", "drawer"),
            ],
        );
        fake::script(
            "varied-a",
            vec![
                fake::Reply::text("One"),
                fake::Reply::text("Two"),
                fake::Reply::text("Three"),
            ],
        );
        let turn = |conversation_id: Option<String>| {
            let request = StartRequest {
                user_id: USER.to_string(),
                agent_id: "varied".to_string(),
                conversation_id,
                text: "Look".to_string(),
                ..StartRequest::default()
            };
            let run_id = start_run(&bed.factory, &request).unwrap().run_id;
            assert_eq!(ended(&bed, &run_id), RunState::Completed);
            super::super::load_run(&bed.facade, &run_id)
                .unwrap()
                .unwrap()
                .conversation_id
        };
        *moqui_lib::sync::lock(&VARIANT) = "wide";
        let conversation = turn(None);
        turn(Some(conversation.clone()));
        *moqui_lib::sync::lock(&VARIANT) = "small";
        turn(Some(conversation));
        let sent: Vec<String> = fake::requests("varied-a").iter().map(|sent| sent.to_string()).collect();
        assert_eq!(
            sent[1].matches("Told as wide").count(),
            1,
            "the same variant once: {}",
            sent[1]
        );
        assert!(
            sent[2].contains("Told as wide") && sent[2].contains("Told as small"),
            "{}",
            sent[2]
        );
    }
}
