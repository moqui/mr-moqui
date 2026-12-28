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

use super::{is_agent_id, normalized, FIELDS};

fn ok(field: &str, text: &str) -> Option<String> {
    normalized(field, text).unwrap_or_else(|problem| panic!("{field} {text:?}: {problem}"))
}

#[test]
fn each_field_is_stored_as_the_runtime_reads_it() {
    assert_eq!(
        ok("surfaces", " Drawer, chat ,drawer,AgsfJob"),
        Some("drawer,chat,job".to_string())
    );
    assert_eq!(ok("tier", "balanced"), Some("balanced".to_string()));
    assert_eq!(
        ok("constitutionDomains", "dev, sales,dev"),
        Some("dev,sales".to_string())
    );
    assert_eq!(ok("canvasDialects", "openui"), Some("openui".to_string()));
    assert_eq!(ok("maxSteps", "12"), Some("12".to_string()));
    assert_eq!(ok("maxCost", "2.50"), Some("2.50".to_string()));
    // a number as the agent form shows it, grouped in the user's locale, is read back as the number
    assert_eq!(ok("maxRunSeconds", "3,600"), Some("3600".to_string()));
    assert_eq!(ok("maxCost", "1,250.50"), Some("1250.5".to_string()));
    assert_eq!(ok("startPath", "/apps/dev"), Some("/apps/dev".to_string()));
    assert_eq!(
        ok("instructionsLocation", "component://dev-aide/prompt/dev.md"),
        Some("component://dev-aide/prompt/dev.md".to_string())
    );
    assert_eq!(ok("modes", "manual, Plan"), Some("manual,plan".to_string()));
    assert_eq!(
        ok("planInstructionsLocation", "component://framework/prompt/plan.md"),
        Some("component://framework/prompt/plan.md".to_string())
    );
    assert_eq!(ok("a2aSkillsJson", "[]"), Some("[]".to_string()));
    assert_eq!(ok("isListed", "N"), Some("N".to_string()));
    assert_eq!(
        ok("screenPaths", "/qapps/Warehouse/, /apps/Shipping,/apps/Warehouse"),
        Some("/apps/Warehouse,/apps/Shipping".to_string())
    );
    // an empty text is the field's default
    assert_eq!(ok("surfaces", "  "), None);
    assert_eq!(ok("instructions", "Be brief."), Some("Be brief.".to_string()));
}

#[test]
fn a_value_the_runtime_would_not_read_is_refused_naming_it() {
    for (field, text, says) in [
        ("surfaces", "drawer,email", "email is not a surface"),
        ("tier", "huge", "huge is not a tier"),
        ("reasoningLevel", "deep", "deep is not a reasoning level"),
        ("canvasDialects", "openui,flash", "flash is not a canvas dialect"),
        ("constitutionDomains", "dev,Sales Team", "Sales Team is not a domain"),
        ("maxSteps", "0", "above 0"),
        ("maxTokens", "-5", "above 0"),
        ("maxCost", "free", "an amount"),
        ("localOnly", "yes", "Y or N"),
        ("isListed", "no", "Y or N"),
        ("screenPaths", "/", "paths of screens"),
        ("screenPaths", "/apps/Warehouse,apps/x", "not apps/x"),
        ("screenPaths", "/apps/../x", "paths of screens"),
        ("startPath", "apps", "a path on this server"),
        ("startPath", "//evil.example/x", "a path on this server"),
        ("startPath", "/apps/../x", "a path on this server"),
        // read into the prompt: never a file, a database resource or a path out of the component
        (
            "instructionsLocation",
            "file:///etc/passwd",
            "component's Markdown file",
        ),
        (
            "instructionsLocation",
            "dbresource://notes/secret.md",
            "component's Markdown file",
        ),
        (
            "instructionsLocation",
            "component://tools/../../conf/MoquiDevConf.xml",
            "component's Markdown file",
        ),
        (
            "instructionsLocation",
            "component://tools/MoquiConf.xml",
            "component's Markdown file",
        ),
        (
            "planInstructionsLocation",
            "file:///etc/passwd",
            "component's Markdown file",
        ),
        ("modes", "manual,yolo", "yolo is not a mode"),
        ("a2aSkillsJson", "{\"id\": 1}", "JSON list"),
        ("a2aSkillsJson", "[", "not JSON"),
        ("runAsUserId", "a b", "an id"),
    ] {
        match normalized(field, text) {
            Err(problem) => assert!(problem.contains(says), "{field} {text:?}: {problem}"),
            Ok(value) => panic!("{field} {text:?} passed as {value:?}"),
        }
    }
}

#[test]
fn a_new_agent_has_a_plain_id_and_the_editor_sets_neither_its_key_nor_the_seed_mark() {
    assert!(is_agent_id("sales-assist") && is_agent_id("Dev_2"));
    for bad in ["", "2nd", "a b", "x.y", "über", &"a".repeat(61)] {
        assert!(!is_agent_id(bad), "{bad}");
    }
    assert!(!FIELDS.contains(&"agentId") && !FIELDS.contains(&"isSystem"));
}

#[test]
fn an_agent_that_reads_what_others_wrote_is_named_with_why_and_a_plain_one_is_not() {
    use moqui_lib::object::Value;
    let facade = moqui_core::testing::open();
    let make = |entity: &str, fields: &[(&str, &str)]| {
        let mut row = facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(*name, Value::string(*value));
        }
        row.create(&facade).unwrap();
        row
    };
    let plain = make(
        "moqui.agent.AgentDefinition",
        &[("agentId", "UT_PLAIN"), ("canvasDialects", "vue-sfc")],
    );
    assert!(super::untrusted_sources(&facade, &plain).unwrap().is_empty());
    let member = make(
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "UT_MEMBER"),
            ("chatUserId", "EX_JOHN_DOE"),
            ("exposeMcp", "Y"),
        ],
    );
    let sources = super::untrusted_sources(&facade, &member).unwrap();
    assert_eq!(sources, vec!["it answers MCP clients", "it is a chat member"]);
    make("moqui.agent.AgentRemoteA2a", &[("remoteId", "UT_REMOTE")]);
    for agent in ["OTHER", "UT_PLAIN"] {
        make(
            "moqui.agent.AgentRemoteA2aAgent",
            &[("remoteId", "UT_REMOTE"), ("agentId", agent)],
        );
    }
    make(
        "moqui.agent.AgentTrigger",
        &[
            ("triggerId", "UT_TRIG"),
            ("agentId", "UT_PLAIN"),
            ("triggerTypeEnumId", "AgttDocument"),
        ],
    );
    let sources = super::untrusted_sources(&facade, &plain).unwrap();
    assert_eq!(
        sources,
        vec!["it delegates to remote A2A agents", "a document trigger starts it"]
    );
    make(
        "moqui.agent.AgentMcpServer",
        &[("mcpServerId", "UT_MCP"), ("allAgents", "Y")],
    );
    assert!(super::untrusted_sources(&facade, &member)
        .unwrap()
        .contains(&"it calls remote MCP servers".to_string()));
}
