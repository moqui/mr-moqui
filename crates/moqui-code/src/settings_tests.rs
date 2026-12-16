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

use super::{check, default_of, schema, store_of, Kind};
use serde_json::json;

#[test]
fn the_schema_parses_and_keeps_the_t3_defaults_with_the_moqui_changes() {
    assert!(schema().get("client").is_some_and(serde_json::Value::is_object));
    assert_eq!(default_of(Kind::Client, "sendShortcut"), json!("enter"));
    assert_eq!(default_of(Kind::Client, "notificationMode"), json!("off"));
    assert_eq!(
        default_of(Kind::Server, "defaultRuntimeMode"),
        json!("approval-required")
    );
    assert_eq!(default_of(Kind::Server, "branchNamePrefix"), json!("moqui"));
    assert_eq!(store_of("fontSizeCode"), Some("device"));
    assert_eq!(store_of("chatWidth"), Some("user"));
}

#[test]
fn values_are_checked_by_type_and_range() {
    assert!(check(Kind::Client, "chatWidth", &json!("wide")).is_ok());
    assert!(check(Kind::Client, "chatWidth", &json!("huge")).is_err());
    assert!(check(Kind::Client, "wordWrap", &json!("yes")).is_err());
    assert!(check(Kind::Client, "glassOpacity", &json!(101)).is_err());
    assert!(check(Kind::Client, "glassOpacity", &json!(50)).is_ok());
    assert!(check(Kind::Client, "browserCustomSearchUrl", &json!("x".repeat(2049))).is_err());
    assert!(check(Kind::Client, "favorites", &json!({})).is_err());
    assert!(check(Kind::Client, "noSuchSetting", &json!(1)).is_err());
    assert!(check(Kind::Policy, "limits.maxRuntimeMode", &json!("auto")).is_ok());
}

#[test]
fn no_setting_holds_a_credential() {
    // a server setting is plain text any AgentCodeUse holder reads; a credential is a secret source (07 section 1.1)
    let words = ["credential", "secret", "token", "password", "apikey"];
    for kind in ["client", "server", "policy"] {
        let names = schema().get(kind).and_then(serde_json::Value::as_object).expect(kind);
        for name in names.keys() {
            let lower = name.to_ascii_lowercase().replace(['.', '_', '-'], "");
            assert!(
                !words.iter().any(|word| lower.contains(word)),
                "{kind} setting {name} looks like a credential"
            );
        }
    }
}

/// An attribute of one element's text, its XML escapes undone.
fn attribute(element: &str, name: &str) -> Option<String> {
    // either quote, as an XML writer picks the one the value does not hold
    let (start, quote) = ['"', '\''].iter().find_map(|quote| {
        element
            .find(&format!(" {name}={quote}"))
            .map(|at| (at + name.len() + 3, *quote))
    })?;
    let end = start + element[start..].find(quote)?;
    Some(
        element[start..end]
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

#[test]
fn every_server_setting_and_policy_is_a_registered_instance_preference_with_the_schema_default() {
    // the InstanceSetting rows of the component's data (M4, #23) and the schema stay in step: each name registered once
    // under its prefix as a JSON preference only an AgentCodeAdmin changes, with the schema's default
    let data = include_str!("../../../runtime/components/base/agent-code/data/AgentCodeSettingsData.xml");
    let mut registered = std::collections::BTreeMap::new();
    for element in data.split("<moqui.server.InstanceSetting ").skip(1) {
        let element = format!(" {}", &element[..element.find("/>").expect("an element ends")]);
        let key = attribute(&element, "settingKey").expect("a key");
        registered.insert(key, element);
    }
    for (kind, prefix) in [
        (Kind::Server, super::SERVER_PREFIX),
        (Kind::Policy, super::POLICY_PREFIX),
    ] {
        let key = if kind == Kind::Server { "server" } else { "policy" };
        let names = schema().get(key).and_then(serde_json::Value::as_object).expect(key);
        for name in names.keys() {
            let element = registered
                .remove(&format!("{prefix}{name}"))
                .unwrap_or_else(|| panic!("{key} setting {name} has no InstanceSetting"));
            assert_eq!(
                attribute(&element, "valueTypeEnumId").as_deref(),
                Some("IsvJson"),
                "{name}"
            );
            assert_eq!(
                attribute(&element, "managePermission").as_deref(),
                Some("AgentCodeAdmin"),
                "{name}"
            );
            // a policy is written through Agent Code alone: disabled for the instance settings
            assert_eq!(
                attribute(&element, "disabled").as_deref() == Some("Y"),
                kind == Kind::Policy,
                "{name}"
            );
            let default = default_of(kind, name);
            let text = attribute(&element, "defaultValue").unwrap_or_default();
            if default.is_null() {
                assert_eq!(text, "", "{name}");
            } else {
                assert_eq!(
                    serde_json::from_str::<serde_json::Value>(&text).ok(),
                    Some(default),
                    "{name}"
                );
            }
        }
    }
    // the rest are the environment's own rows
    let rest: Vec<_> = registered.keys().cloned().collect();
    assert_eq!(rest, ["code.environment.id", "code.environment.label"]);
}

#[test]
fn a_policy_refused_on_read_fails_closed_to_its_most_restrictive_value() {
    // a malformed or out-of-schema policy row must not widen the ceiling to the default (full-access)
    assert_eq!(super::fail_closed("limits.maxRuntimeMode"), json!("read-only"));
    for text in ["\"wide\"", "not json", "42"] {
        assert_eq!(
            super::accepted(Kind::Policy, "limits.maxRuntimeMode", Some(text.into())),
            Some(json!("read-only")),
            "{text}"
        );
    }
    assert_eq!(
        super::accepted(Kind::Policy, "limits.maxRuntimeMode", Some("\"auto\"".into())),
        Some(json!("auto"))
    );
    // a server setting refused is passed over to its default
    assert_eq!(
        super::accepted(Kind::Server, "automaticGitFetchInterval", Some("\"wide\"".into())),
        None
    );
}
