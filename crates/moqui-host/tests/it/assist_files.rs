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

//! Plain Assist meeting a workspace file on a dev instance: an exposed file service's large answer read on by lines
//! with no second artifact, `discover` naming Dev Assist for the development tools it has not, and the Workspace's tree
//! and editor worked by name through the real screen session; then the same file read by Dev Assist's `source`.

use std::time::Duration;

use moqui_lib::object::Value;
use moqui_llm::provider::fake::{self, Reply, Step};
use moqui_llm::run::state::RunState;
use serde_json::{json, Value as Json};

const ENDPOINT: &str = "assist-files-fake";

/// A file of the framework component over the default result cap, with its last lines.
const FILE: &str = "entity/LlmEntities.xml";

fn tool(id: &str, name: &str, arguments: &Json) -> Reply {
    Reply::steps(vec![
        Step::Tool {
            id: id.to_string(),
            name: name.to_string(),
            arguments: arguments.to_string(),
            pieces: 1,
        },
        Step::Finish("tool_calls".to_string()),
    ])
}

struct Talk<'a> {
    factory: &'a std::sync::Arc<moqui_core::context::ExecutionContextFactory>,
    agent: &'a str,
    conversation: Option<String>,
}

impl Talk<'_> {
    /// A turn of the conversation in which the model makes `calls`, and what it read of each.
    fn turn(&mut self, calls: &[(&str, Json)]) -> Vec<String> {
        let mut replies: Vec<Reply> = calls
            .iter()
            .enumerate()
            .map(|(at, (name, arguments))| tool(&format!("c{at}"), name, arguments))
            .collect();
        replies.push(Reply::text("Done."));
        fake::clear(ENDPOINT);
        fake::script(ENDPOINT, replies);
        let started = moqui_llm::run::start_run(
            self.factory,
            &moqui_llm::run::StartRequest {
                user_id: "EX_JOHN_DOE".to_string(),
                agent_id: self.agent.to_string(),
                conversation_id: self.conversation.clone(),
                text: "Read the file".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        self.conversation = Some(started.conversation_id.clone());
        let state = moqui_llm::run::wait_for(self.factory, &started.run_id, Duration::from_secs(30)).unwrap();
        assert_eq!(state, RunState::Completed);
        let sent = fake::requests(ENDPOINT);
        let results: Vec<String> = sent
            .last()
            .and_then(|sent| sent["messages"].as_array())
            .into_iter()
            .flatten()
            .filter(|message| message["role"] == "tool")
            .map(|message| message["text"].as_str().unwrap_or_default().to_string())
            .collect();
        results[results.len() - calls.len()..].to_vec()
    }
}

#[test]
fn assist_reads_a_large_file_and_is_told_which_agent_reads_files() {
    if !crate::common::own_process() {
        return;
    }
    let agent = include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideAgentData.xml");
    let agent =
        &agent[agent.find("<moqui.agent.AgentDefinition").unwrap()..agent.rfind("</entity-facade-xml>").unwrap()];
    let data = include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideSecurityData.xml").replace(
        "</entity-facade-xml>",
        &format!(
            r#"{agent}    <moqui.llm.LlmEndpoint endpointId="{ENDPOINT}" protocol="fake" isLocal="Y"/>
    <moqui.llm.LlmModel modelId="{ENDPOINT}" endpointId="{ENDPOINT}" providerModel="fake-1" contextWindow="200000"/>
    <moqui.llm.LlmFeatureBinding featureId="assist" modelId="{ENDPOINT}" reasoningLevel="none"/>
    <moqui.agent.AgentToolExposure toolName="devaide_get_file" serviceName="org.moqui.devaide.WorkspaceServices.get#File"/>
</entity-facade-xml>"#
        ),
    );
    let dev_aide = std::fs::canonicalize(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/dev/dev-aide"
    ))
    .unwrap();
    let gate = crate::common::start_with_conf_files_and_links(
        "assist-files",
        Some(&data),
        "",
        &[("moqui_conf__instance__purpose", "dev")],
        &[],
        &[(dev_aide.to_str().unwrap(), "components/dev/dev-aide")],
    );
    let factory = std::sync::Arc::clone(gate.server.factory());
    let context = factory.new_context();
    let _entered = context.enter();

    // Dev Assist: the roots, a file's first lines within the cap, and a folder searched
    let mut dev = Talk {
        factory: &factory,
        agent: "dev",
        conversation: None,
    };
    let listed = dev.turn(&[
        ("source", json!({})),
        ("source", json!({"file": format!("component://framework/{FILE}")})),
        (
            "source",
            json!({"file": "component://framework/entity", "grep": "entity-name=\"LlmQuota\""}),
        ),
    ]);
    let listed: Vec<Json> = listed
        .iter()
        .map(|result| serde_json::from_str(result).unwrap_or_else(|_| panic!("{result}")))
        .collect();
    let root = listed[0]["roots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|root| root["components"].as_array().unwrap().contains(&json!("framework")))
        .unwrap()["file"]
        .as_str()
        .unwrap()
        .trim_end_matches(':')
        .to_string();
    assert!(
        listed[1]["more"].as_str().unwrap().contains("ask again with from="),
        "{}",
        listed[1]
    );
    assert_eq!(listed[2]["matches"], 1, "{}", listed[2]);
    let path = listed[2]["text"].as_str().unwrap().split(':').next().unwrap();

    // Assist: the file through the exposed service, and who has the tools for files
    let mut assist = Talk {
        factory: &factory,
        agent: "assist",
        conversation: None,
    };
    let read = assist.turn(&[
        (
            "run_tool",
            json!({"name": "devaide_get_file", "parameters": {"rootId": root, "path": path}}),
        ),
        ("discover", json!({"what": "services", "text": "read file workspace"})),
        ("discover", json!({})),
    ]);
    assert!(
        read[0].contains("\n    <entity entity-name=\"LlmEndpoint\""),
        "{}",
        read[0]
    );
    let footer = read[0].lines().last().unwrap().to_string();
    let artifact = footer.split_whitespace().nth(1).unwrap().to_string();
    let next_offset = |line: &str| -> Option<usize> {
        let (_, rest) = line.rsplit_once("offset=")?;
        rest.split(|ch: char| !ch.is_ascii_digit()).next()?.parse().ok()
    };
    assert!(
        read[1].contains("[agent] source — Read a workspace file") && read[1].contains("Dev Assist has it"),
        "{}",
        read[1]
    );
    assert!(
        read[2].contains("Workspace files and code: Dev Assist has the tools"),
        "{}",
        read[2]
    );

    // read on to the end of the file, by the offset each page gives
    let mut offset = next_offset(&footer);
    let mut pages = 0;
    let mut last = String::new();
    while let Some(next) = offset {
        last = assist
            .turn(&[("data", json!({"artifact": artifact, "offset": next}))])
            .remove(0);
        assert!(
            last.starts_with(&format!("artifact {artifact} lines (showing ")),
            "{last}"
        );
        offset = last
            .lines()
            .last()
            .filter(|line| line.starts_with("more: "))
            .and_then(next_offset);
        pages += 1;
        assert!(pages < 20, "the pages go on");
    }
    assert!(
        pages > 1 && last.contains("\n</entities>\n(end of result.text)"),
        "{last}"
    );
    let spilled = factory
        .entity()
        .unwrap()
        .find("moqui.agent.AgentToolCall")
        .unwrap()
        .disable_authz()
        .list()
        .unwrap()
        .values()
        .iter()
        .filter(|call| !matches!(call.get("spillLocation"), None | Some(Value::Null)))
        .count();
    assert_eq!(spilled, 1, "reading the artifact stored no other");

    // the Workspace's tree and editor by name: a path through its closed folder, text below the fold, and a page on
    let screens = assist.turn(&[
        (
            "screen",
            json!({"go": format!("/apps/dev/Workspace?rootId={root}"), "elements": true}),
        ),
        ("screen", json!({"do": "docs/Build-Test.md"})),
        ("screen", json!({"find": "## Validation"})),
        ("screen", json!({"key": "PageDown"})),
    ]);
    assert!(
        screens[0]
            .lines()
            .any(|line| line.trim_start().starts_with('▸') && line.ends_with("(docs)")),
        "{}",
        screens[0]
    );
    assert!(screens[1].contains("path=docs/Build-Test.md"), "{}", screens[1]);
    assert!(
        screens[2].contains("[[## Validation") || screens[2].contains("[[## validation"),
        "{}",
        screens[2]
    );
    assert!(!screens[3].contains("## Validation\n"), "{}", screens[3]);
    assert!(
        screens[3].contains("component WorkspaceTui/WorkspaceEditor"),
        "{}",
        screens[3]
    );
}
