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
//! The local agents a remote (`AgentRemoteA2a`, `AgentMcpServer`) or an API client (`LlmApiClient`) is for: a row each in a
//! join (so an agent's removal can see them), and an indicator on the owner for every agent. The admin services take and the
//! screens show them as one text, a comma list, `*` for every agent.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::text_of;

/// An owner of such a list: its entity and key, the join, and the indicator with the value that means every agent.
struct Owner {
    entity: &'static str,
    key: &'static str,
    join: &'static str,
    indicator: &'static str,
    every: Option<&'static str>,
}

const OWNERS: [Owner; 3] = [
    Owner {
        entity: crate::remote::REMOTE_A2A,
        key: "remoteId",
        join: "moqui.agent.AgentRemoteA2aAgent",
        indicator: "allAgents",
        every: Some("Y"),
    },
    Owner {
        entity: crate::remote::MCP_SERVER,
        key: "mcpServerId",
        join: "moqui.agent.AgentMcpServerAgent",
        indicator: "allAgents",
        every: Some("Y"),
    },
    // a client limits its user: without the indicator, every agent the user may use
    Owner {
        entity: crate::gateway::LLM_API_CLIENT,
        key: "llmApiClientId",
        join: "moqui.llm.LlmApiClientAgent",
        indicator: "limitAgents",
        every: None,
    },
];

fn owner_of(entity: &str) -> Option<&'static Owner> {
    OWNERS.iter().find(|owner| owner.entity == entity)
}

/// The agents `row` is for: `None` for every agent, else the ones named (none when no row names one).
///
/// # Errors
///
/// The join cannot be read. A caller that decides access refuses then.
pub fn of(facade: &EntityFacade, row: &EntityValue) -> Result<Option<Vec<String>>, Error> {
    let Some(owner) = owner_of(row.entity_name()) else {
        return Ok(Some(Vec::new()));
    };
    let flag = text_of(row, owner.indicator).filter(|flag| flag != "N");
    if flag.as_deref() == owner.every {
        return Ok(None);
    }
    let id = text_of(row, owner.key).unwrap_or_default();
    let rows = facade
        .find(owner.join)?
        .eq(owner.key, Value::string(&id))
        .order_by("agentId", false)
        .disable_authz()
        .list()?;
    Ok(Some(rows.iter().filter_map(|row| text_of(row, "agentId")).collect()))
}

/// Whether `agent_id` may use the remote of `row`: a list that cannot be read lets none, and is logged.
pub fn allows(facade: &EntityFacade, row: &EntityValue, agent_id: &str) -> bool {
    match of(facade, row) {
        Ok(agents) => agents.is_none_or(|agents| agents.iter().any(|agent| agent == agent_id)),
        Err(error) => {
            tracing::error!("the agents of a {} could not be read: {error}", row.entity_name());
            false
        }
    }
}

/// The text an administrator wrote, set on the owner's `row` before it is stored: the agents to [`store`] after. An empty
/// text is none for a remote and every agent for a client.
pub(crate) fn set_indicator(row: &mut EntityValue, text: Option<&str>) -> Vec<String> {
    let mut agents: Vec<String> = Vec::new();
    for name in text.unwrap_or_default().split(',').map(str::trim) {
        if !name.is_empty() && !agents.iter().any(|agent| agent == name) {
            agents.push(name.to_string());
        }
    }
    let every = agents.iter().any(|agent| agent == "*");
    if every {
        agents.clear();
    }
    if let Some(owner) = owner_of(row.entity_name()) {
        let flag = match owner.every {
            Some(_) => every,
            None => !every && !agents.is_empty(),
        };
        row.set(owner.indicator, Value::string(if flag { "Y" } else { "N" }));
    }
    agents
}

/// Make the join rows of the stored `row` the agents given.
///
/// # Errors
///
/// The rows cannot be read or written.
pub(crate) fn store(facade: &EntityFacade, row: &EntityValue, agents: &[String]) -> Result<(), Error> {
    let Some(owner) = owner_of(row.entity_name()) else {
        return Ok(());
    };
    let id = text_of(row, owner.key).unwrap_or_default();
    let stored = facade.find(owner.join)?.eq(owner.key, Value::string(&id)).list()?;
    for old in stored.iter() {
        if !agents
            .iter()
            .any(|agent| text_of(old, "agentId").as_deref() == Some(agent))
        {
            old.delete(facade)?;
        }
    }
    for agent in agents {
        if stored
            .iter()
            .any(|old| text_of(old, "agentId").as_deref() == Some(agent))
        {
            continue;
        }
        let mut made = facade.make_value(owner.join)?;
        made.set(owner.key, Value::string(&id));
        made.set("agentId", Value::string(agent));
        made.create(facade)?;
    }
    Ok(())
}
