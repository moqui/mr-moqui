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

//! `GET settings` and `POST settings` (plans: assist agent security granularity, phases 2 and 3): what the user turned
//! off for agents in Assist settings, the user's `moqui.agent.AgentUserWithhold` rows, and what there is to turn off.
//!
//! - **Tools**: the built-in tools an agent of the drawer is offered (before the user's set is left out) and the
//!   catalog's service and remote tools and the tools of the screens the agent and the user may run. A tool turned off
//!   leaves the tool list at the next conversation and is refused when called (`tool_off`); a catalog tool is refused from the next step.
//! - **Permissions** the user holds (`withhold::held_permissions`) and **authorizations** (artifact groups) the user is
//!   authorized through (`withhold::held_authorizations`). Turned off, they narrow every check of a drawer or terminal
//!   run ([`crate::run::narrow`]). `AgentUse` is locked, since turning it off would end Assist; a group the user's
//!   groups only deny is read-only, since a deny is never turned off.
//!
//! Only the caller's own rows are read and written. An id the user does not hold is refused (400) when it is turned off;
//! any of the user's rows may be turned back on, also one the user no longer holds.

use std::collections::BTreeSet;

use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::{Answer, Caller, DrawerError, Params};
use crate::conf::PromptVariant;
use crate::prompt::Surface;
use crate::run::{self, quietly, AgentDef};
use crate::tools::{self, catalog, Classification, ClientCaps, ToolPolicy};
use moqui_core::user::withhold::{self, Withheld, AWT_ARTIFACT_GROUP, AWT_PERMISSION, AWT_TOOL, WITHHOLD_ENTITY};

/// The permission that is never turned off: without it there is no Assist to narrow.
pub const LOCKED_PERMISSION: &str = "AgentUse";
/// Why [`LOCKED_PERMISSION`] is locked.
pub const LOCKED_WHY: &str = "Assist needs it: turning it off would end Assist";
/// The surfaces the settings narrow, as the dialog says.
pub const SURFACES: [Surface; 2] = [Surface::Drawer, Surface::Tui];
/// The most ids one call turns on or off.
const MAX_IDS: usize = 500;

/// What a settings call is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Tool,
    Permission,
    Authz,
}

impl Kind {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "tool" => Some(Self::Tool),
            "permission" => Some(Self::Permission),
            "authz" => Some(Self::Authz),
            _ => None,
        }
    }

    fn type_enum_id(self) -> &'static str {
        match self {
            Self::Tool => AWT_TOOL,
            Self::Permission => AWT_PERMISSION,
            Self::Authz => AWT_ARTIFACT_GROUP,
        }
    }
}

/// `settings`: the read on a GET, the change on a POST.
pub(super) fn settings(caller: &Caller, params: &Params) -> Answer {
    let post = moqui_core::web::current_request().is_some_and(|request| request.method.eq_ignore_ascii_case("POST"));
    if post {
        change(caller, params)
    } else {
        read(caller, params)
    }
}

/// `GET settings`: `surface` (`drawer`, the default, or `tui`) and `agentId` (that surface's default agent when not
/// given) choose whose tools are listed, with that surface's tools.
pub(super) fn read(caller: &Caller, params: &Params) -> Answer {
    let chosen = chosen_agent(caller, params)?;
    let withheld = withhold::load_withheld(&caller.user_id)?;
    answer(caller, &chosen, &withheld)
}

/// `POST settings`: `kind` (`tool`, `permission` or `authz`; `name` is [`change_name`]), `id` or `ids` (a list, or JSON
/// text of one), `on` (true removes the user's rows, false adds them), `surface` and `agentId` as for the read. Answers
/// the lists as the read does. Two changes at once both hold: a row another call made meanwhile is taken as made.
pub(super) fn change(caller: &Caller, params: &Params) -> Answer {
    match params.text("kind").as_deref() {
        Some("name") => return change_name(caller, params),
        Some("turns") => return change_turns(caller, params),
        Some("screens") => return change_screens(caller, params),
        _ => {}
    }
    let kind = params
        .text("kind")
        .as_deref()
        .and_then(Kind::parse)
        .ok_or_else(|| DrawerError::invalid("kind is tool, permission, authz, name, turns or screens"))?;
    let on = params
        .flag("on")
        .ok_or_else(|| DrawerError::invalid("on (true or false) is required"))?;
    let ids = ids_of(params)?;
    let chosen = chosen_agent(caller, params)?;
    if !on {
        let holdable = holdable(caller, kind, &chosen)?;
        for id in &ids {
            if kind == Kind::Permission && id == LOCKED_PERMISSION {
                return Err(DrawerError::invalid(format!(
                    "{LOCKED_PERMISSION} cannot be turned off: {LOCKED_WHY}"
                )));
            }
            if !holdable.contains(id) {
                return Err(DrawerError::invalid(match kind {
                    Kind::Tool => format!("{id} is not a tool this agent may use"),
                    Kind::Permission => format!("{id} is not a permission you hold"),
                    Kind::Authz => format!("{id} is not an authorization you can turn off"),
                }));
            }
        }
    }
    // a row is looked for in the transaction that writes it; a create that lost to another call's is tried once more,
    // when that call's row is there to see
    let written = write_rows(caller, kind, &ids, on);
    if let Err(error) = written {
        tracing::info!("the Assist settings of {} are written again: {error}", caller.user_id);
        write_rows(caller, kind, &ids, on)?;
    }
    let withheld = withhold::load_withheld(&caller.user_id)?;
    answer(caller, &chosen, &withheld)
}

/// `POST settings` with `kind` `name`: `value` is the user's name for Assist ([`crate::name::clean`]; 400 with the reason
/// when it is not one), and empty clears it. Answers as the read does.
fn change_name(caller: &Caller, params: &Params) -> Answer {
    let name = params
        .text("value")
        .map(|value| crate::name::clean(&value))
        .transpose()
        .map_err(DrawerError::invalid)?;
    moqui_core::user::set_preference(crate::name::PREFERENCE, name.as_deref())
        .map_err(|error| DrawerError::invalid(error.to_string()))?;
    read(caller, params)
}

/// `POST settings` with `kind` `turns`: `value` is the user's Turns allowed ([`crate::turns::clean`]: a whole number
/// above 0, at most `limits@user-max-steps`; 400 with the reason otherwise), and empty goes back to the agent's. Answers
/// as the read does.
fn change_turns(caller: &Caller, params: &Params) -> Answer {
    let llm = crate::facade(&caller.factory);
    let turns = crate::turns::clean(&params.text("value").unwrap_or_default(), &llm.conf().limits)
        .map_err(DrawerError::invalid)?;
    moqui_core::user::set_preference(
        crate::turns::PREFERENCE,
        turns.map(|turns| turns.to_string()).as_deref(),
    )
    .map_err(|error| DrawerError::invalid(error.to_string()))?;
    read(caller, params)
}

/// `POST settings` with `kind` `screens`: `value` is how Assist sees screens ([`crate::sees::clean`]: `text`, `page` or
/// `auto`; 400 otherwise), and empty goes back to text. Answers as the read does.
fn change_screens(caller: &Caller, params: &Params) -> Answer {
    let sees = crate::sees::clean(&params.text("value").unwrap_or_default()).map_err(DrawerError::invalid)?;
    moqui_core::user::set_preference(crate::sees::PREFERENCE, sees)
        .map_err(|error| DrawerError::invalid(error.to_string()))?;
    read(caller, params)
}

/// Add (off) or remove (on) the caller's rows of `kind` for `ids`, in one transaction.
fn write_rows(caller: &Caller, kind: Kind, ids: &[String], on: bool) -> Result<(), moqui_lib::error::Error> {
    let facade = &caller.facade;
    quietly(|| {
        run::in_tx(facade, || {
            for id in ids {
                let rows = || -> Result<_, moqui_lib::error::Error> {
                    Ok(facade
                        .find(WITHHOLD_ENTITY)?
                        .eq("userId", Value::string(&caller.user_id))
                        .eq("withholdTypeEnumId", Value::string(kind.type_enum_id()))
                        .eq("withholdId", Value::string(id))
                        .disable_authz())
                };
                if on {
                    rows()?.delete_all()?;
                } else if rows()?.one()?.is_none() {
                    let mut row = facade.make_value(WITHHOLD_ENTITY)?;
                    row.set("userId", Value::string(&caller.user_id));
                    row.set("withholdTypeEnumId", Value::string(kind.type_enum_id()));
                    row.set("withholdId", Value::string(id));
                    row.create(facade)?;
                }
            }
            Ok(())
        })
    })
}

/// `id`, else `ids`: at least one, at most [`MAX_IDS`], each trimmed and not empty.
fn ids_of(params: &Params) -> Result<Vec<String>, DrawerError> {
    let mut ids: Vec<String> = match params.text("id") {
        Some(id) => vec![id],
        None => match params.json("ids") {
            Some(Json::Array(items)) => items
                .iter()
                .map(|item| item.as_str().map(str::trim).map(str::to_string))
                .collect::<Option<Vec<String>>>()
                .ok_or_else(|| DrawerError::invalid("ids is a list of texts"))?,
            _ => return Err(DrawerError::invalid("id or ids is required")),
        },
    };
    ids.retain(|id| !id.is_empty());
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err(DrawerError::invalid("id or ids is required"));
    }
    if ids.len() > MAX_IDS {
        return Err(DrawerError::invalid(format!("at most {MAX_IDS} ids at once")));
    }
    Ok(ids)
}

/// Whose tools are listed, and on which surface.
struct Chosen {
    agent: Option<AgentDef>,
    surface: Surface,
}

/// The agent whose tools are listed: `agentId`, one of the agents serving `surface` (the drawer, or `tui` from the
/// terminal), else that surface's default (`assist`, else the first); none when no agent serves it.
fn chosen_agent(caller: &Caller, params: &Params) -> Result<Chosen, DrawerError> {
    let surface = match params.text("surface") {
        None => Surface::Drawer,
        Some(text) => Surface::parse(&text)
            .filter(|surface| SURFACES.contains(surface))
            .ok_or_else(|| DrawerError::invalid("surface is drawer or tui"))?,
    };
    let agents = super::read::surface_agents(&caller.facade, surface)?;
    let agent = match params.text("agentId") {
        Some(wanted) => Some(
            agents
                .into_iter()
                .map(|(agent, _)| agent)
                .find(|agent| agent.agent_id == wanted)
                .ok_or_else(|| DrawerError::not_found("agent", &wanted))?,
        ),
        None => agents
            .iter()
            .find(|(agent, _)| agent.agent_id == "assist")
            .or_else(|| agents.first())
            .map(|(agent, _)| agent.clone()),
    };
    Ok(Chosen { agent, surface })
}

/// The ids of `kind` the user may turn off now.
fn holdable(caller: &Caller, kind: Kind, chosen: &Chosen) -> Result<BTreeSet<String>, DrawerError> {
    Ok(match kind {
        Kind::Tool => tool_rows(caller, chosen)?.into_iter().map(|tool| tool.name).collect(),
        Kind::Permission => withhold::held_permissions(&caller.user_id)?
            .into_iter()
            .map(|held| held.id)
            .collect(),
        Kind::Authz => withhold::held_authorizations(&caller.user_id)?
            .into_iter()
            .filter(|held| !held.deny)
            .map(|held| held.artifact_group_id)
            .collect(),
    })
}

/// A tool the user may turn off for agents.
struct ToolRow {
    name: String,
    /// `builtin`, `service`, `remote` or `screen`.
    kind: &'static str,
    classification: &'static str,
    description: String,
}

/// The tools of the chosen agent on its surface, by name: the built-in tools it is offered before the user's set is left out, and
/// the catalog's tools and those of the screens that it and the user may run, read as the user on a context of its own (the
/// request's frames and its disabled authorization would answer every check).
fn tool_rows(caller: &Caller, chosen: &Chosen) -> Result<Vec<ToolRow>, DrawerError> {
    let Some(agent) = &chosen.agent else {
        return Ok(Vec::new());
    };
    let facade = &caller.facade;
    let policy = quietly(|| ToolPolicy::load(facade, &agent.agent_id))?;
    let mut caps = ClientCaps::for_surface(chosen.surface);
    if crate::screen::installed() {
        caps = caps.with([tools::caps::SCREEN]);
    }
    let username = run::narrow::username_of(facade, &caller.user_id)?;
    let user_id = caller.user_id.clone();
    let rows = run::narrow::on_own_context(&caller.factory, &username, None, || {
        let role_groups = agent.role_groups();
        let own = tools::tasks::of_agent(facade, agent, &policy, false);
        let caps = if own.is_empty() {
            caps.clone()
        } else {
            caps.clone().with([tools::caps::WORKERS])
        };
        let mut rows: Vec<ToolRow> = tools::offered(&caps, PromptVariant::Standard, &policy, &role_groups, &own)
            .iter()
            .map(|offered| {
                let spec = offered.tool.spec();
                ToolRow {
                    name: spec.name.clone(),
                    kind: "builtin",
                    // a read tool that holds the writes it proposes for the user's approval (the screen tool's saves,
                    // run_tool's write services) is shown as such, not as a plain read; ask pauses only for a question, and the
                    // tools of workers for their end
                    classification: if spec.may_pause
                        && spec.name != "ask"
                        && !spec.needs.iter().any(|need| need == tools::caps::WORKERS)
                    {
                        "writes after approval"
                    } else {
                        spec.classification.as_str()
                    },
                    description: first_line(if spec.description.is_empty() {
                        &spec.title
                    } else {
                        &spec.description
                    }),
                }
            })
            .collect();
        let entries = catalog::Catalog::for_run(facade, &caps, &policy, &role_groups).with_remotes(
            facade,
            &agent.agent_id,
            &user_id,
            &policy,
        );
        for entry in entries
            .entries
            .iter()
            .filter(|entry| entry.allowed && entry.user_may_run())
        {
            let kind = if catalog::reserved(&entry.name) {
                "remote"
            } else if entry.service_name().is_some() {
                "service"
            } else {
                "builtin"
            };
            rows.push(ToolRow {
                name: entry.name.clone(),
                kind,
                classification: entry.classification.as_str(),
                description: first_line(if entry.description.is_empty() {
                    &entry.title
                } else {
                    &entry.description
                }),
            });
        }
        // those that a screen has for the agent, which it is told of where the user is on that screen
        for (tool, screen) in tools::discover::screen_tools(&caller.factory) {
            let class = if tool.read_only {
                Classification::Read
            } else {
                Classification::Write
            };
            if catalog::policy_refusal(&policy, &tool.name, class).is_some() {
                continue;
            }
            rows.push(ToolRow {
                name: tool.name,
                kind: "screen",
                classification: if tool.read_only {
                    class.as_str()
                } else {
                    "writes after approval"
                },
                description: first_line(&format!("{screen}: {}. {}", tool.title, tool.description)),
            });
        }
        rows.sort_by(|left, right| left.name.cmp(&right.name));
        rows.dedup_by(|later, earlier| later.name == earlier.name);
        rows
    })?;
    Ok(rows)
}

fn first_line(text: &str) -> String {
    tools::format::cut(text.lines().next().unwrap_or_default().trim(), 200)
}

/// The settings answer: `{agentId, surfaces, general, tools, permissions, authorizations, off}`.
fn answer(caller: &Caller, chosen: &Chosen, withheld: &Withheld) -> Answer {
    let llm = crate::facade(&caller.factory);
    let surfaces: Vec<&str> = SURFACES.iter().map(|surface| surface.as_str()).collect();
    let mut tools: Vec<Json> = tool_rows(caller, chosen)?
        .into_iter()
        .map(|tool| {
            json!({"name": tool.name, "kind": tool.kind, "classification": tool.classification,
                "description": tool.description, "on": !withheld.tools.contains(&tool.name)})
        })
        .collect();
    // a tool turned off that is not listed (another agent's, or one no longer offered) can still be turned back on
    for name in &withheld.tools {
        if !tools.iter().any(|tool| tool["name"].as_str() == Some(name)) {
            tools.push(json!({"name": name, "kind": "other", "classification": null,
                "description": "", "on": false, "why": "not offered to this agent now"}));
        }
    }
    let mut permissions: Vec<Json> = withhold::held_permissions(&caller.user_id)?
        .into_iter()
        .map(|held| {
            let mut row = json!({"id": held.id, "description": held.description,
                "bundle": held.bundle.as_ref().map(|bundle| json!({"userGroupId": bundle.user_group_id,
                    "appName": bundle.app_name, "description": bundle.description, "kind": bundle.kind_enum_id})),
                "groups": groups_json(&held.groups), "on": !withheld.permissions.contains(&held.id)});
            if held.id == LOCKED_PERMISSION {
                row["on"] = json!(true);
                row["locked"] = json!(true);
                row["why"] = json!(LOCKED_WHY);
            }
            row
        })
        .collect();
    for id in &withheld.permissions {
        if !permissions.iter().any(|row| row["id"].as_str() == Some(id)) {
            permissions.push(
                json!({"id": id, "description": "", "bundle": null, "groups": [], "on": false,
                "why": "you no longer hold it"}),
            );
        }
    }
    let mut authorizations: Vec<Json> = withhold::held_authorizations(&caller.user_id)?
        .into_iter()
        .map(|held| {
            let mut row = json!({"artifactGroupId": held.artifact_group_id, "description": held.description,
                "typesActions": held.types_actions.iter().map(|record| json!({"type": record.authz_type,
                    "action": record.action, "userGroupId": record.user_group_id})).collect::<Vec<_>>(),
                "groups": groups_json(&held.groups),
                "members": held.members.iter().map(|member| json!({"artifactType": member.artifact_type,
                    "artifactName": member.artifact_name, "pattern": member.name_is_pattern,
                    "inherit": member.inherit_authz})).collect::<Vec<_>>(),
                "on": held.deny || !withheld.artifact_groups.contains(&held.artifact_group_id)});
            if held.deny {
                row["deny"] = json!(true);
                row["why"] = json!("your groups are only denied it, and a deny is never turned off");
            }
            row
        })
        .collect();
    for id in &withheld.artifact_groups {
        if !authorizations
            .iter()
            .any(|row| row["artifactGroupId"].as_str() == Some(id))
        {
            authorizations.push(
                json!({"artifactGroupId": id, "description": "", "typesActions": [], "groups": [],
                "members": [], "on": false, "why": "you are no longer authorized through it"}),
            );
        }
    }
    let off = |rows: &[Json]| rows.iter().filter(|row| row["on"] == json!(false)).count();
    Ok(json!({
        "agentId": chosen.agent.as_ref().map(|agent| agent.agent_id.clone()),
        "surface": chosen.surface.as_str(),
        "surfaces": surfaces,
        "general": {
            "memory": {"preference": crate::memory::preference(&caller.user_id, llm.conf().assist.memory_default)},
            "canvasExternal": super::read::canvas_external(&caller.user_id),
            // the user's name for Assist (null when none) and the name without one
            "name": {"value": crate::name::user_name(&caller.user_id), "default": crate::name::DEFAULT_NAME},
            // the user's Turns allowed (null when none), the chosen agent's own, the choices and the most allowed (0 none)
            "turns": {
                "value": crate::turns::user_turns(&caller.user_id, &llm.conf().limits),
                "default": chosen.agent.as_ref().and_then(|agent| agent.max_steps).unwrap_or(llm.conf().limits.max_steps),
                "choices": crate::turns::CHOICES
                    .iter()
                    .filter(|turns| llm.conf().limits.user_max_steps == 0 || **turns <= llm.conf().limits.user_max_steps)
                    .collect::<Vec<_>>(),
                "ceiling": llm.conf().limits.user_max_steps,
            },
            // how Assist sees screens, for the drawer alone: the terminal client has no page of the browser's
            "screens": {"value": crate::sees::of(&caller.user_id), "choices": crate::sees::CHOICES},
            "surfaces": surfaces,
        },
        "off": {"tools": off(&tools), "permissions": off(&permissions), "authorizations": off(&authorizations)},
        "tools": tools,
        "permissions": permissions,
        "authorizations": authorizations,
    }))
}

fn groups_json(groups: &[withhold::GroupRef]) -> Json {
    groups
        .iter()
        .map(|group| json!({"userGroupId": group.user_group_id, "description": group.description}))
        .collect()
}
