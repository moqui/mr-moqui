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

//! The command line's commands for chat commands (plans/Chat-Mesh.md §4.5, docs/tools/Chat-Commands.md): moqui-core's
//! chat handler (`moqui_core::service::chat_command`) hands a line of a user's room with the node here, through this
//! crate's `Extension::chat_command_line`, in a context logged in as the user. The prompt's gates hold
//! ([`access::check_chat`]: the dev tools, `terminal@command-line`, `SSH_SHELL`), and the prompt's commands run as they
//! do at the prompt ([`shell::run_here`]), with the prompt's audit row of kind `chat`. Only `service`, `entity`, `js`,
//! `cache` and `status` are offered: no shell, session or program, and no multi-line `js` block.
//!
//! The prompt's place rule (this machine, or `terminal@remote` with HTTPS and a recent sign-in) is [`place`], asked by
//! `queue#NodeLine` when the message is sent, in the sender's request; with no HTTP request (an XMPP app password, an API
//! key, a scheduled send) it is closed.
//!
//! A chat answer is kept, synced and shown in the room. What is checked, from any origin: an `entity` find of an entity
//! with an encrypted field is refused before it runs, and a JSON answer (of `service`, `entity` or `js`) with a field
//! that names a secret or is an encrypted field of some entity (`configJson`) is withheld after it
//! ([`json_shows_sealed`]); the command's one audit row says so. That is all: a plain value `js` gives (a string, a
//! number) is not filtered for a local session, whose answer is private (no snippet, push text or search document). `js`
//! from a bridge (which the handler passes only inside an unlocked admin session, CM6) is refused outright, since its
//! answer cannot be checked.

use moqui_core::context::ExecutionContextFactory;
use moqui_core::service::chat_command::{CommandLineAnswer, CommandLineCall, COMMAND_LINE};

use super::shell;
use crate::term::access;

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        chat_command_line: Some(run_line),
        chat_command_place: Some(place),
        ..moqui_core::extension::Extension::EMPTY
    }
}

/// The `moqui>` prompt's own check of the current request, as a command line session's open asks it
/// ([`access::check`]): false with no HTTP request in place.
fn place(factory: &ExecutionContextFactory) -> bool {
    if moqui_core::web::current_request().is_none() {
        return false;
    }
    let permitted = |permission: &str| moqui_core::user::has_permission(permission).unwrap_or(false);
    let recent = |millis: i64| moqui_core::user::recent_auth(millis);
    access::check(
        access::Switches::of(factory),
        crate::term::session::Kind::Command,
        &access::Facts::of_current_request(),
        &permitted,
        &recent,
    )
    .is_ok()
}

/// The hook: one line, one answer; an empty line asks whether the command line is open to the user.
fn run_line(factory: &ExecutionContextFactory, call: &CommandLineCall<'_>) -> CommandLineAnswer {
    let permitted = |permission: &str| moqui_core::user::has_permission(permission).unwrap_or(false);
    if access::check_chat(access::Switches::of(factory), &permitted).is_err() {
        return CommandLineAnswer::NotAvailable;
    }
    let (command, rest) = shell::split(call.line);
    if command.is_empty() {
        return CommandLineAnswer::Done {
            text: String::new(),
            ok: true,
        };
    }
    if !COMMAND_LINE.contains(&command) {
        return CommandLineAnswer::NotAvailable;
    }
    let bridged = call.chat_bridge_id.is_some();
    // a plain value cannot be checked by its field names: no js for a bridge (the rule CM6 builds on)
    if bridged && command == "js" {
        return CommandLineAnswer::NotAvailable;
    }
    let from = match call.chat_bridge_id {
        Some(bridge) => format!("chat bridge {bridge}"),
        None => "chat".to_string(),
    };
    let label = format!("chat room {}", call.chat_room_id);
    let audit = shell::Audit {
        kind: "chat",
        from: &from,
        label: Some(&label),
        remote: bridged,
    };
    if command == "entity" && entity_has_sealed(factory, rest) {
        shell::record_line(call.username, &audit, command, rest, 2, Some("an encrypted field"));
        return CommandLineAnswer::Withheld;
    }
    let ran = shell::execute_as(factory, call.username, command, rest);
    let status = ran.as_ref().map_or(1, |outcome| outcome.status);
    match ran {
        Ok(outcome) if answer_shows_sealed(&outcome.text, &encrypted_field_names(factory)) => {
            shell::record_line(
                call.username,
                &audit,
                command,
                rest,
                2,
                Some("a sealed value in its answer"),
            );
            CommandLineAnswer::Withheld
        }
        Ok(outcome) => {
            if command != "status" {
                shell::record_line(call.username, &audit, command, rest, status, None);
            }
            CommandLineAnswer::Done {
                text: outcome.text,
                ok: outcome.status == 0,
            }
        }
        Err(error) => {
            shell::record_line(call.username, &audit, command, rest, status, None);
            CommandLineAnswer::Done {
                text: format!("error: {}", error.message()),
                ok: false,
            }
        }
    }
}

/// Whether the entity an `entity` line names has a field it encrypts (`encrypt="true"`), whose value a chat answer never
/// carries. An unknown entity has none: its find fails as at the prompt.
fn entity_has_sealed(factory: &ExecutionContextFactory, rest: &str) -> bool {
    let (name, _) = shell::split(rest);
    let Some(facade) = factory.entity() else {
        return true;
    };
    facade
        .with_entity(name, |definition, _, _| {
            Ok(definition.fields.iter().any(|field| field.encrypt))
        })
        .unwrap_or(false)
}

/// The names of the fields any entity encrypts (`encrypt="true"`: `configJson`, ...): a field of that name in a service's
/// answer is taken as the sealed value it may be.
fn encrypted_field_names(factory: &ExecutionContextFactory) -> std::collections::HashSet<String> {
    let Some(facade) = factory.entity() else {
        return std::collections::HashSet::new();
    };
    facade.with_model(|model| {
        model
            .entities()
            .iter()
            .flat_map(|entity| entity.fields.iter())
            .filter(|field| field.encrypt)
            .map(|field| field.name.clone())
            .collect()
    })
}

/// Whether an answer (JSON, as the commands print values) has a sealed field ([`json_shows_sealed`]).
fn answer_shows_sealed(text: &str, encrypted: &std::collections::HashSet<String>) -> bool {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(value) => json_shows_sealed(&value, encrypted),
        Err(_) => false,
    }
}

/// Whether `value` has, at any depth, a field with a value that is not empty whose name names a secret
/// (`moqui_core::context::secret_parameter`: a password, a token, a key) or is one of `encrypted`.
pub(crate) fn json_shows_sealed(value: &serde_json::Value, encrypted: &std::collections::HashSet<String>) -> bool {
    match value {
        serde_json::Value::Object(map) => map.iter().any(|(key, value)| {
            let filled =
                !matches!(value, serde_json::Value::Null) && value.as_str().is_none_or(|text| !text.is_empty());
            let sealed = moqui_core::context::secret_parameter(key) || encrypted.contains(key);
            (filled && sealed) || json_shows_sealed(value, encrypted)
        }),
        serde_json::Value::Array(items) => items.iter().any(|item| json_shows_sealed(item, encrypted)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::json_shows_sealed;
    use serde_json::json;

    #[test]
    fn a_secret_or_encrypted_field_at_any_depth_is_sealed() {
        let encrypted: std::collections::HashSet<String> = ["configJson".to_string()].into();
        assert!(json_shows_sealed(&json!({"user": {"password": "x"}}), &encrypted));
        assert!(json_shows_sealed(&json!([{"name": "a"}, {"apiKey": "k"}]), &encrypted));
        assert!(json_shows_sealed(
            &json!({"bridgeList": [{"configJson": "{\"key\": 1}"}]}),
            &encrypted
        ));
        assert!(!json_shows_sealed(
            &json!({"user": {"password": null}, "name": "a"}),
            &encrypted
        ));
        assert!(!json_shows_sealed(
            &json!({"primaryKeyId": "1", "input_tokens": 5, "configJson": ""}),
            &encrypted
        ));
    }
}
