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
    assert_eq!(ok("startPath", "/apps/dev"), Some("/apps/dev".to_string()));
    assert_eq!(
        ok("instructionsLocation", "component://dev-aide/prompt/dev.md"),
        Some("component://dev-aide/prompt/dev.md".to_string())
    );
    assert_eq!(ok("a2aSkillsJson", "[]"), Some("[]".to_string()));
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
