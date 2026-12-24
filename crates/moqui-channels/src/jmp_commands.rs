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

//! JMP's account commands (plans/archive/JMP-Chat.md J7): the ad-hoc commands (XEP-0050) JMP's gateway offers a number,
//! asked and run over the server's federation from the number's JID (`moqui_core::comms::XmppLink::request`), for the
//! number's person in Settings, Chat (`JmpServices.list#Commands`, `run#Command`). A completed command whose result is
//! a SIP account (`reset sip account`: a username, a password and a server) becomes the number's JMP trunk
//! (`JmpServices.apply#SipAccount`).
//!
//! A federated number's (`sms-jmp`) go from the number's JID over federation; a number whose JID is on another server
//! (`sms-jmp-client`, J6) asks on its account's session (`jmp_client::request`, JMP-Chat2 JC1), on the node holding it.

use std::collections::BTreeMap;
use std::time::Duration;

use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::BridgeInfo;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};
use moqui_xmpp::commands::{self, Answer, Field, Form};
use moqui_xmpp::minidom::Element;

use crate::jmp::{Account, ADAPTER};

/// How a bridge's commands are asked: over federation from the number's JID, or on its client session.
enum Via {
    Federation(String),
    #[cfg_attr(not(feature = "jmp-client"), allow(dead_code))]
    Session(String),
}

pub(crate) fn register(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, list_jmp_commands)?;
    moqui_core::rust_service!(map, run_jmp_command)
}

/// How long the gateway may take to answer a command.
const ANSWER_WAIT: Duration = Duration::from_secs(20);

/// A map value of `pairs`, in their order.
fn map<const N: usize>(pairs: [(String, Value); N]) -> Value {
    Value::Map(pairs.into_iter().collect())
}

fn text(parameters: &BTreeMap<String, Value>, name: &str) -> String {
    parameters
        .get(name)
        .map(to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn refused(reason: &str) -> BTreeMap<String, Value> {
    BTreeMap::from([("reasonCode".to_string(), Value::string(reason))])
}

/// The JMP bridge `chatBridgeId` of the current user (its owner, while its number is routed to them) or of a
/// ChatBridgeAdmin, with its account and how its commands are asked; else the refusal's reason (a disabled bridge runs
/// none).
fn mine(facade: &EntityFacade, bridge_id: &str) -> Result<Result<(BridgeInfo, Account, Via), &'static str>, LibError> {
    let _authz =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
    let row = facade
        .find("moqui.chat.ChatBridge")?
        .eq("chatBridgeId", Value::string(bridge_id))
        .disable_authz()
        .one()?;
    let Some(row) = row else { return Ok(Err("notJmp")) };
    let owner = row.get("ownerUserId").map(to_plain_string).unwrap_or_default();
    let me = moqui_core::user::current_user_id()
        .map_err(|err| LibError::new(err.to_string()))?
        .unwrap_or_default();
    let admin = moqui_core::user::has_permission("ChatBridgeAdmin").unwrap_or(false);
    if me.is_empty() || (owner != me && !admin) {
        return Ok(Err("notMine"));
    }
    let Some((bridge, status)) = moqui_core::service::chat_bridge::bridge_row(facade, bridge_id)? else {
        return Ok(Err("notJmp"));
    };
    #[cfg(feature = "jmp-client")]
    let client = bridge.adapter_name == crate::jmp_client::ADAPTER;
    #[cfg(not(feature = "jmp-client"))]
    let client = false;
    if bridge.adapter_name != ADAPTER && !client {
        return Ok(Err("notJmp"));
    }
    let Ok(account) = Account::of(&bridge) else {
        return Ok(Err("notJmp"));
    };
    if !admin && !crate::jmp::routed_to(facade, &account.number, &me)? {
        return Ok(Err("notMine"));
    }
    if status == "CbsDisabled" {
        return Ok(Err("bridgeDisabled"));
    }
    if client {
        let id = bridge.chat_bridge_id.clone();
        return Ok(Ok((bridge, account, Via::Session(id))));
    }
    let domain = moqui_core::comms::xmpp_domain_by(&moqui_core::context::conf_env::setting).unwrap_or_default();
    if domain.is_empty() {
        return Ok(Err("federationOff"));
    }
    let ours = format!("{}@{}/moqui", account.number, domain.to_lowercase());
    Ok(Ok((bridge, account, Via::Federation(ours))))
}

impl Via {
    /// The iq's `from`: the number's JID over federation, none on a client's stream (its server sets it).
    fn from(&self) -> &str {
        match self {
            Via::Federation(ours) => ours,
            Via::Session(_) => "",
        }
    }
}

/// Ask by `via` and wait for the answer.
fn ask(via: &Via, iq: Element) -> Result<Element, &'static str> {
    let Via::Federation(_) = via else {
        #[cfg(feature = "jmp-client")]
        if let Via::Session(bridge_id) = via {
            return crate::jmp_client::request(bridge_id, iq, ANSWER_WAIT).map_err(|err| {
                tracing::info!("JMP commands: no answer on the account's session: {err}");
                if err.starts_with("notConnected") {
                    "notConnected"
                } else {
                    "noAnswer"
                }
            });
        }
        return Err("notJmp");
    };
    let link = moqui_core::comms::xmpp_link().ok_or("federationOff")?;
    let answer = link.request(&String::from(&iq), ANSWER_WAIT).map_err(|err| {
        tracing::info!("JMP commands: no answer: {err}");
        "noAnswer"
    })?;
    answer.parse::<Element>().map_err(|_| "noAnswer")
}

/// `JmpServices.list#Commands`.
///
/// # Errors
///
/// Returns why the bridge could not be read.
pub fn list_jmp_commands(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let (_, account, via) = match mine(facade, &text(parameters, "chatBridgeId"))? {
        Ok(found) => found,
        Err(reason) => return Ok(refused(reason)),
    };
    let iq = commands::list(&moqui_xmpp::session::xml::random_id(), via.from(), &account.gateway);
    let answer = match ask(&via, iq) {
        Ok(answer) => answer,
        Err(reason) => return Ok(refused(reason)),
    };
    let list: Vec<Value> = commands::commands_of(&answer)
        .into_iter()
        .map(|command| {
            map([
                ("node".to_string(), Value::string(command.node)),
                ("name".to_string(), Value::string(command.name)),
            ])
        })
        .collect();
    Ok(BTreeMap::from([("commandList".to_string(), Value::List(list))]))
}

/// A field as the screen reads it.
fn field_value(field: &Field) -> Value {
    map([
        ("var".to_string(), Value::string(&field.var)),
        ("kind".to_string(), Value::string(&field.kind)),
        ("label".to_string(), Value::string(&field.label)),
        ("description".to_string(), Value::string(&field.description)),
        ("required".to_string(), Value::Bool(field.required)),
        (
            "optionList".to_string(),
            Value::List(
                field
                    .options
                    .iter()
                    .map(|(label, value)| {
                        map([
                            ("label".to_string(), Value::string(label)),
                            ("value".to_string(), Value::string(value)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "valueList".to_string(),
            Value::List(field.values.iter().map(Value::string).collect()),
        ),
        ("value".to_string(), Value::string(field.value())),
    ])
}

/// The SIP account a completed command's result names: (username, password, server), by its fields' vars or labels.
pub(crate) fn sip_account(form: &Form) -> Option<(String, String, String)> {
    let find = |names: &[&str]| {
        form.fields
            .iter()
            .find(|field| {
                let (var, label) = (field.var.to_lowercase(), field.label.to_lowercase());
                names.iter().any(|name| var.contains(name) || label.contains(name))
            })
            .map(|field| field.value().trim().to_string())
            .filter(|value| !value.is_empty())
    };
    Some((
        find(&["username", "user name", "login"])?,
        find(&["password"])?,
        find(&["server", "host", "proxy", "registrar", "domain"])?,
    ))
}

/// Whether the caller signed in or confirmed who they are in the last minutes (`require#RecentAuth`, which adds the
/// error the page answers by asking).
fn recent_auth() -> Result<bool, LibError> {
    let require = "org.moqui.sso.RecentAuthServices.require#RecentAuth";
    let out = moqui_core::service::call::sync(require, &BTreeMap::new())?;
    Ok(matches!(out.get("recent"), Some(Value::Bool(true))))
}

/// `JmpServices.run#Command`.
///
/// # Errors
///
/// Returns why the bridge could not be read.
pub fn run_jmp_command(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let bridge_id = text(parameters, "chatBridgeId");
    let (_, account, via) = match mine(facade, &bridge_id)? {
        Ok(found) => found,
        Err(reason) => return Ok(refused(reason)),
    };
    let node = text(parameters, "node");
    let action = match text(parameters, "action").as_str() {
        action @ ("next" | "prev" | "complete" | "cancel") => action.to_string(),
        _ => "execute".to_string(),
    };
    let session = text(parameters, "sessionId");
    // a command changes the number's account, which outlives a session left signed in: started only by one who signed in
    // just now
    if session.is_empty() && !recent_auth()? {
        return Ok(refused("reauthRequired"));
    }
    // the form submitted: each field the screen gave, values as given
    let form = match parameters.get("fieldMap") {
        Some(Value::Map(map)) if !map.is_empty() && action != "cancel" => {
            let fields: Vec<Field> = map
                .iter()
                .map(|(var, value)| Field {
                    var: var.clone(),
                    values: match value {
                        Value::List(values) => values.iter().map(to_plain_string).collect(),
                        value => vec![to_plain_string(value)],
                    },
                    ..Field::default()
                })
                .collect();
            Some(
                Form {
                    kind: "submit".to_string(),
                    fields,
                    ..Form::default()
                }
                .submit(&[]),
            )
        }
        _ => None,
    };
    let iq = commands::execute(
        &moqui_xmpp::session::xml::random_id(),
        via.from(),
        &account.gateway,
        &node,
        &action,
        &session,
        form,
    );
    let answer = match ask(&via, iq) {
        Ok(answer) => Answer::of(&answer),
        Err(reason) => return Ok(refused(reason)),
    };
    if let Some(error) = &answer.error {
        return Ok(refused(error));
    }
    let mut out = BTreeMap::from([
        ("status".to_string(), Value::string(&answer.status)),
        ("sessionId".to_string(), Value::string(&answer.session)),
        (
            "actionList".to_string(),
            Value::List(answer.actions.iter().map(Value::string).collect()),
        ),
        (
            "noteList".to_string(),
            Value::List(
                answer
                    .notes
                    .iter()
                    .map(|(kind, text)| {
                        map([
                            ("type".to_string(), Value::string(kind)),
                            ("text".to_string(), Value::string(text)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ]);
    if let Some(form) = &answer.form {
        out.insert("title".to_string(), Value::string(&form.title));
        out.insert(
            "instructionList".to_string(),
            Value::List(form.instructions.iter().map(Value::string).collect()),
        );
        out.insert(
            "fieldList".to_string(),
            Value::List(form.fields.iter().map(field_value).collect()),
        );
        // a SIP account in a completed command's result: the number's JMP trunk
        if answer.status == "completed" {
            if let Some((username, password, server)) = sip_account(form) {
                let applied = crate::call(
                    "org.moqui.chat.JmpServices.apply#SipAccount",
                    BTreeMap::from([
                        ("chatBridgeId".to_string(), Value::string(&bridge_id)),
                        ("username".to_string(), Value::string(username)),
                        ("password".to_string(), Value::string(password)),
                        ("server".to_string(), Value::string(server)),
                    ]),
                );
                match applied {
                    Ok(applied) => {
                        if let Some(trunk) = applied
                            .get("voiceTrunkId")
                            .filter(|trunk| !to_plain_string(trunk).is_empty())
                        {
                            out.insert("voiceTrunkId".to_string(), trunk.clone());
                        }
                    }
                    Err(err) => {
                        tracing::warn!("JMP commands: the SIP account was not kept as a trunk: {err}");
                        out.insert("trunkRefused".to_string(), Value::Bool(true));
                    }
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "jmp_commands_tests.rs"]
mod tests;
