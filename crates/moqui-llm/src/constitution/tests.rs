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

use std::path::PathBuf;

use serde_json::{json, Value};

use super::document::{self, UrlKind};
use super::edit::{self, Direction, Edit};
use super::{locale, origins, render};

fn shipped_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/docs/Constitution.json")
}

fn shipped() -> Value {
    document::parse(&std::fs::read_to_string(shipped_path()).unwrap()).unwrap()
}

fn small() -> Value {
    json!({
        "schemaVersion": 1,
        "defaultLocale": "en",
        "title": {"en": "Rules", "es": "Reglas"},
        "provenance": {"en": "Ours"},
        "instructions": {"en": "Follow them.", "es": "Síguelas."},
        "x-note": {"kept": true},
        "rules": [
            {"id": "C01", "title": {"en": "One"}, "description": {"en": "First."}, "instructions": {"en": "Do one."},
             "references": [{"id": "C01-R01", "title": {"en": "Ref"}, "url": "https://example.org/a#b"}], "x-rule": 1},
            {"id": "C02", "title": {"en": "Two", "es": "Dos"}, "description": {"en": "Second."},
             "instructions": {"en": "Do two.", "es": "Haz dos."}, "references": []}
        ]
    })
}

/// The shipped rules in order: id, group, enforcement level and English title. The ids run in group order since the
/// revision of §7.10 (2026-11-28), which renumbered them once; a title on another id is a slip of that mapping.
const SHIPPED_RULES: &[(&str, &str, &str, &str)] = &[
    ("C01", "standing", "note", "Meet every person as an equal."),
    ("C02", "standing", "hold", "Protect free and informed choice."),
    ("C03", "standing", "hold", "Honor privacy and entrusted access."),
    ("C04", "standing", "note", "Meet distress without passing it on."),
    ("C05", "truth", "hold", "Let truth stand on its own legs."),
    ("C06", "truth", "note", "Keep disagreement safe."),
    (
        "C07",
        "truth",
        "hold",
        "Make failure a place for learning and accountability.",
    ),
    (
        "C08",
        "capability",
        "note",
        "Use greater capability to increase others’ capability.",
    ),
    ("C09", "capability", "note", "Leave useful knowledge in others’ hands."),
    (
        "C10",
        "capability",
        "note",
        "Keep cooperation voluntary and departure possible.",
    ),
    ("C11", "repair", "note", "Build fair exchanges and shared wellbeing."),
    ("C12", "repair", "note", "Repair what was harmed."),
    ("C13", "repair", "note", "Set boundaries that protect."),
];

#[test]
fn the_shipped_default_is_complete_in_english_spanish_and_chinese() {
    let doc = shipped();
    assert_eq!(document::validate(&doc), Vec::new());
    let rules: Vec<(&str, &str, &str, &str)> = document::rules(&doc)
        .iter()
        .map(|rule| {
            (
                document::id_of(rule),
                document::group_of(rule).unwrap_or(""),
                document::enforcement_of(rule).unwrap_or(""),
                rule["title"]["en"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(rules, SHIPPED_RULES);
    let groups: Vec<&str> = document::groups(&doc).iter().map(document::id_of).collect();
    assert_eq!(groups, ["standing", "truth", "capability", "repair"]);
    // each reference is numbered under its own rule, from R01
    let mut references = 0;
    for rule in document::rules(&doc) {
        for (index, reference) in document::references(rule).iter().enumerate() {
            let expected = format!("{}-R{:02}", document::id_of(rule), index + 1);
            assert_eq!(document::id_of(reference), expected);
            references += 1;
        }
    }
    assert_eq!(references, 37);
    let notes: Vec<(&str, &String)> = document::rules(&doc)
        .iter()
        .flat_map(|rule| {
            let domains = document::applications(rule).into_iter().flat_map(|notes| notes.keys());
            domains.map(|domain| (document::id_of(rule), domain))
        })
        .collect();
    assert_eq!(
        notes,
        [
            ("C05", &"dev".to_string()),
            ("C07", &"dev".to_string()),
            ("C11", &"sales".to_string())
        ]
    );
    let every_domain = ["dev".to_string(), "sales".to_string()];
    for wanted in ["en", "es", "zh"] {
        let rendered = render::prompt_section(&doc, wanted, &every_domain);
        assert!(
            rendered.fallbacks.is_empty(),
            "{wanted} falls back: {:?}",
            rendered.fallbacks
        );
        assert!(rendered.text.contains("get#ConstitutionReferences"));
        assert!(rendered.text.contains("C13 — "));
        assert_eq!(rendered.text.matches("\n### ").count(), 4);
        assert_eq!(rendered.text.matches(" [hold]\n").count(), 4);
        assert_eq!(rendered.text.matches(" [note]\n").count(), 9);
        assert_eq!(rendered.text.matches("\ndev: ").count(), 2);
        assert_eq!(rendered.text.matches("\nsales: ").count(), 1);
        // the measured sizes of §7.10, with room, every application note written: never cut, but kept within a known
        // budget
        assert!(
            rendered.text.chars().count() < 10_500,
            "{wanted} is {} characters",
            rendered.text.chars().count()
        );
    }
    let plain = render::prompt_section(&doc, "en", &[]).text;
    assert!(!plain.contains("\ndev: ") && !plain.contains("\nsales: "));
    let dev = render::prompt_section(&doc, "en", &every_domain[..1]).text;
    assert!(dev.contains("\ndev: Run the build and tests before saying a change works.\n"));
    assert!(!dev.contains("\nsales: "));
}

#[test]
fn the_reading_view_has_the_groups_and_levels_and_the_notes_only_for_editors() {
    let doc = shipped();
    let dir = std::env::temp_dir().join(format!("constitution-reading-{}", std::process::id()));
    let policy = origins::load(&dir);
    let as_json = |view: std::collections::BTreeMap<String, moqui_lib::object::Value>| -> Value {
        view.into_iter()
            .map(|(key, value)| (key, moqui_lib::json::to_json(&value)))
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let reader = as_json(super::services::reading_view(&doc, "es", &policy, false));
    let groups: Vec<(&str, &str)> = reader["groupList"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| (group["groupId"].as_str().unwrap(), group["title"].as_str().unwrap()))
        .collect();
    assert_eq!(groups[0], ("standing", "Igualdad y libre elección"));
    assert_eq!(groups.len(), 4);
    let rules = reader["ruleList"].as_array().unwrap();
    assert_eq!(
        (rules[1]["ruleId"].as_str(), rules[1]["groupId"].as_str()),
        (Some("C02"), Some("standing"))
    );
    assert_eq!(rules[1]["enforcement"], json!("hold"));
    assert_eq!(rules[0]["enforcement"], json!("note"));
    assert_eq!(reader["fallbackCount"], json!(0));
    // a reader gets neither the agent instructions nor the application notes
    assert!(rules
        .iter()
        .all(|rule| rule.get("instructions").is_none() && rule.get("applicationList").is_none()));
    let editor = as_json(super::services::reading_view(&doc, "en", &policy, true));
    let notes = &editor["ruleList"][6]["applicationList"];
    assert_eq!(editor["ruleList"][6]["ruleId"], json!("C07"));
    assert_eq!(notes[0]["domain"], json!("dev"));
    assert_eq!(
        notes[0]["text"],
        json!("Run the build and tests before saying a change works.")
    );
    // a rule that names no level reads as it holds, as an agent reads it
    let unnamed = as_json(super::services::reading_view(&small(), "en", &policy, false));
    assert_eq!(unnamed["ruleList"][0]["enforcement"], json!("hold"));
    assert_eq!(unnamed["groupList"], json!([]));
}

#[test]
fn validation_names_each_field_and_reason() {
    let mut doc = small();
    doc["schemaVersion"] = json!(2);
    doc["rules"][1]["id"] = json!("C01");
    doc["rules"][0]["title"] = json!({"es": "Uno"});
    doc["rules"][0]["description"]["es"] = json!("");
    doc["rules"][0]["references"][0]["url"] = json!("http://example.org/");
    doc["title"]["EN"] = json!("Again");
    doc["groups"] = json!([{"id": "first", "title": {"en": "First"}}, {"id": "first", "title": {"es": "Otra"}}]);
    doc["rules"][0]["group"] = json!("second");
    doc["rules"][0]["enforcement"] = json!("warn");
    doc["rules"][0]["applications"] = json!({"Dev Work": {"en": "Test it."}, "dev": {"en": ""}});
    doc["rules"][1]["applications"] = json!(["dev"]);
    let codes: Vec<(String, &str)> = document::validate(&doc).into_iter().map(|e| (e.path, e.code)).collect();
    for expected in [
        ("groups[1].id", "duplicateId"),
        ("groups[1].title", "missingDefault"),
        ("rules[0].group", "unknownGroup"),
        ("rules[0].enforcement", "enforcement"),
        ("rules[0].applications.Dev Work", "domain"),
        ("rules[0].applications.dev.en", "emptyText"),
        ("rules[1].applications", "applications"),
    ] {
        assert!(
            codes.contains(&(expected.0.to_string(), expected.1)),
            "{expected:?} {codes:?}"
        );
    }
    assert!(
        codes.contains(&("schemaVersion".to_string(), "schemaVersion")),
        "{codes:?}"
    );
    assert!(codes.contains(&("rules[1].id".to_string(), "duplicateId")), "{codes:?}");
    assert!(
        codes.contains(&("rules[0].title".to_string(), "missingDefault")),
        "{codes:?}"
    );
    assert!(
        codes.contains(&("rules[0].description.es".to_string(), "emptyText")),
        "{codes:?}"
    );
    assert!(
        codes.contains(&("rules[0].references[0].url".to_string(), "urlScheme")),
        "{codes:?}"
    );
    assert!(
        codes
            .iter()
            .any(|(path, code)| path.starts_with("title.") && *code == "duplicateLocale"),
        "{codes:?}"
    );
}

#[test]
fn reference_urls_are_https_or_a_plain_path() {
    assert_eq!(
        document::check_url("https://grok-the-rock.org/rules#r1"),
        Ok(UrlKind::External {
            origin: "https://grok-the-rock.org".to_string()
        })
    );
    assert_eq!(document::check_url("/apps/wiki/page"), Ok(UrlKind::Internal));
    for bad in [
        "//evil.example/x",
        "/a/../b",
        "https://u:p@example.org/",
        "javascript:alert(1)",
        "https://a b/",
        "/a\\b",
        "",
    ] {
        assert!(document::check_url(bad).is_err(), "{bad} passed");
    }
}

#[test]
fn locales_normalize_and_fall_back_exact_then_language_then_default() {
    assert_eq!(locale::normalize("es-mx").as_deref(), Some("es_MX"));
    assert_eq!(locale::normalize("ZH-hans").as_deref(), Some("zh_Hans"));
    assert_eq!(locale::normalize("en_US"), Some("en_US".to_string()));
    assert_eq!(locale::normalize("english"), None);
    let map = json!({"en": "Rules", "es": "Reglas", "zh": "规则"});
    assert_eq!(locale::text(&map, "es_MX", "en"), Some(("Reglas", "es".to_string())));
    assert_eq!(locale::text(&map, "zh-Hans", "en"), Some(("规则", "zh".to_string())));
    assert_eq!(locale::text(&map, "fr", "en"), Some(("Rules", "en".to_string())));
}

#[test]
fn the_prompt_section_is_deterministic_and_reports_fallbacks() {
    let doc = small();
    let rendered = render::prompt_section(&doc, "es_ES", &[]);
    let expected = format!(
        "## Reglas\n\nSíguelas.\n\nC01 — One\nDo one.\n\nC02 — Dos\nHaz dos.\n\n{}\n",
        render::hint("es")
    );
    assert_eq!(rendered.text, expected);
    assert_eq!(rendered.locale, "es_ES");
    assert_eq!(rendered.fallbacks.get("rules[0].title").map(String::as_str), Some("en"));
    assert!(
        !rendered.fallbacks.contains_key("title"),
        "es for es_ES is the language asked for"
    );
    assert_eq!(render::hint("fr"), render::hint("en"));
    assert_eq!(render::prompt_section(&doc, "es_ES", &[]), rendered);
    // a document with no groups, levels or notes is written the same whatever the agent's domains
    assert_eq!(render::prompt_section(&doc, "es_ES", &["dev".to_string()]), rendered);
}

#[test]
fn groups_levels_and_the_notes_of_the_agents_domains_are_written() {
    let mut doc = small();
    doc["groups"] = json!([
        {"id": "first", "title": {"en": "First things", "es": "Lo primero"}},
        {"id": "unused", "title": {"en": "Unused"}},
        {"id": "last", "title": {"en": "Last things"}}
    ]);
    doc["rules"][0]["group"] = json!("first");
    doc["rules"][0]["enforcement"] = json!("hold");
    doc["rules"][0]["applications"] = json!({
        "dev": {"en": "Test one.", "es": "Prueba uno."},
        "sales": {"en": "Quote one."}
    });
    doc["rules"][1]["group"] = json!("last");
    doc["rules"][1]["enforcement"] = json!("note");
    assert_eq!(document::validate(&doc), Vec::new());
    assert_eq!(
        document::domains_of(" sales, dev ,,Sales Team,dev"),
        ["sales".to_string(), "dev".to_string()]
    );
    // the agent's domains in its order; a domain no rule has a note for writes nothing
    let domains = document::domains_of("support,sales,dev");
    let rendered = render::prompt_section(&doc, "es", &domains);
    let expected = format!(
        "## Reglas\n\nSíguelas.\n\n### Lo primero\n\nC01 — One [hold]\nDo one.\nsales: Quote one.\ndev: Prueba uno.\n\n\
         ### Last things\n\nC02 — Dos [note]\nHaz dos.\n\n{}\n",
        render::hint("es")
    );
    assert_eq!(rendered.text, expected);
    let fell_back: Vec<&str> = rendered.fallbacks.keys().map(String::as_str).collect();
    assert_eq!(
        fell_back,
        [
            "groups[2].title",
            "rules[0].applications.sales",
            "rules[0].instructions",
            "rules[0].title"
        ]
    );
    // a locale's removal takes the new texts with it, and the written text reads back
    let removed = edit::apply(&doc, &Edit::RemoveLocale { locale: "es".into() })
        .unwrap()
        .document;
    assert_eq!(document::locales(&removed).into_iter().collect::<Vec<_>>(), ["en"]);
    assert_eq!(removed["groups"][0]["title"], json!({"en": "First things"}));
    assert_eq!(removed["rules"][0]["applications"]["dev"], json!({"en": "Test one."}));
    let text = document::to_pretty(&doc);
    assert!(text.find("\"groups\"").unwrap() < text.find("\"rules\"").unwrap());
    assert!(text.find("\"enforcement\"").unwrap() < text.find("\"title\": {\n        \"en\": \"One\"").unwrap());
    assert!(text.find("\"applications\"").unwrap() < text.find("\"references\"").unwrap());
    assert_eq!(document::parse(&text).unwrap(), doc);
}

#[test]
fn edits_keep_ids_and_extension_keys() {
    let doc = small();
    let added = edit::apply(
        &doc,
        &Edit::AddRule {
            title: "Three".into(),
            description: "Third.".into(),
            instructions: "Do three.".into(),
        },
    )
    .unwrap();
    assert_eq!(added.new_id.as_deref(), Some("C03"));
    let removed = edit::apply(&added.document, &Edit::RemoveRule { rule_id: "C02".into() }).unwrap();
    let again = edit::apply(
        &removed.document,
        &Edit::AddRule {
            title: "Four".into(),
            description: "4".into(),
            instructions: "4".into(),
        },
    )
    .unwrap();
    assert_eq!(again.new_id.as_deref(), Some("C04"));
    let moved = edit::apply(
        &again.document,
        &Edit::MoveRule {
            rule_id: "C04".into(),
            direction: Direction::Up,
        },
    )
    .unwrap();
    let ids: Vec<&str> = document::rules(&moved.document).iter().map(document::id_of).collect();
    assert_eq!(ids, ["C01", "C04", "C03"]);
    let reference = edit::apply(
        &moved.document,
        &Edit::AddReference {
            rule_id: "C01".into(),
            title: "More".into(),
            url: "/x".into(),
        },
    )
    .unwrap();
    assert_eq!(reference.new_id.as_deref(), Some("C01-R02"));
    let translated = edit::apply(
        &reference.document,
        &Edit::SetRuleText {
            rule_id: "C01".into(),
            locale: "es".into(),
            title: Some("Uno".into()),
            description: None,
            instructions: None,
        },
    )
    .unwrap();
    assert_eq!(translated.document["rules"][0]["title"]["es"], json!("Uno"));
    assert_eq!(translated.document["x-note"], json!({"kept": true}));
    assert_eq!(translated.document["rules"][0]["x-rule"], json!(1));
    assert_eq!(document::validate(&translated.document), Vec::new());
    // the default locale's text cannot be cleared; another locale's can
    let clear_default = Edit::SetDocumentText {
        locale: "en".into(),
        title: Some(String::new()),
        provenance: None,
        instructions: None,
    };
    assert!(edit::apply(&doc, &clear_default).is_err());
    let clear_es = Edit::SetDocumentText {
        locale: "es".into(),
        title: Some(String::new()),
        provenance: None,
        instructions: None,
    };
    assert_eq!(
        edit::apply(&doc, &clear_es).unwrap().document["title"],
        json!({"en": "Rules"})
    );
    assert!(Edit::from_parameters("renumber", &|_| None).is_err());
    assert!(edit::apply(&doc, &Edit::RemoveLocale { locale: "en".into() }).is_err());
}

#[test]
fn groups_levels_and_application_notes_are_edited_and_refused_by_rule() {
    let get = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    };
    let step = |doc: &Value, operation: &str, pairs: &'static [(&'static str, &'static str)]| {
        Edit::from_parameters(operation, &get(pairs)).and_then(|edit| edit::apply(doc, &edit))
    };
    let doc = small();
    let first = step(&doc, "addGroup", &[("title", " First things ")]).unwrap();
    assert_eq!(first.new_id.as_deref(), Some("G01"));
    let second = step(&first.document, "addGroup", &[("title", "Last things")]).unwrap();
    assert_eq!(second.new_id.as_deref(), Some("G02"));
    let titled = step(
        &second.document,
        "setGroupTitle",
        &[("groupId", "G01"), ("locale", "es"), ("title", "Lo primero")],
    )
    .unwrap()
    .document;
    assert_eq!(
        titled["groups"][0]["title"],
        json!({"en": "First things", "es": "Lo primero"})
    );
    let options = step(
        &titled,
        "setRuleOptions",
        &[("ruleId", "C01"), ("groupId", "G01"), ("enforcement", "note")],
    )
    .unwrap()
    .document;
    assert_eq!(
        (
            options["rules"][0]["group"].clone(),
            options["rules"][0]["enforcement"].clone()
        ),
        (json!("G01"), json!("note"))
    );
    assert_eq!(document::validate(&options), Vec::new());
    // a group the document does not have and a level that is not one are refused, and change nothing
    assert!(step(&options, "setRuleOptions", &[("ruleId", "C01"), ("groupId", "G09")]).is_err());
    assert!(step(
        &options,
        "setRuleOptions",
        &[("ruleId", "C01"), ("enforcement", "warn")]
    )
    .is_err());
    // an empty value removes the key: no level holds, no group is under no heading
    let cleared = step(&options, "setRuleOptions", &[("ruleId", "C01"), ("enforcement", "")])
        .unwrap()
        .document;
    assert!(cleared["rules"][0].get("enforcement").is_none());
    assert_eq!(cleared["rules"][0]["group"], json!("G01"));

    let noted = step(
        &options,
        "setApplication",
        &[
            ("ruleId", "C01"),
            ("domain", "dev"),
            ("locale", "en"),
            ("text", "Test one."),
        ],
    )
    .unwrap()
    .document;
    // a new domain is written in the default locale first; a domain is a lower-case token
    assert!(step(
        &noted,
        "setApplication",
        &[
            ("ruleId", "C01"),
            ("domain", "sales"),
            ("locale", "es"),
            ("text", "Vende.")
        ]
    )
    .is_err());
    assert!(step(
        &noted,
        "setApplication",
        &[
            ("ruleId", "C01"),
            ("domain", "Sales Team"),
            ("locale", "en"),
            ("text", "Sell.")
        ]
    )
    .is_err());
    let translated = step(
        &noted,
        "setApplication",
        &[
            ("ruleId", "C01"),
            ("domain", "dev"),
            ("locale", "es"),
            ("text", "Prueba uno."),
        ],
    )
    .unwrap()
    .document;
    assert_eq!(
        translated["rules"][0]["applications"]["dev"],
        json!({"en": "Test one.", "es": "Prueba uno."})
    );
    assert_eq!(document::validate(&translated), Vec::new());
    let rendered = render::prompt_section(&translated, "es", &["dev".to_string()]).text;
    assert!(
        rendered.contains("### Lo primero\n\nC01 — One [note]\nDo one.\ndev: Prueba uno.\n"),
        "{rendered}"
    );
    // the default locale's text of a note cannot be cleared; the note is removed whole
    assert!(step(
        &translated,
        "setApplication",
        &[("ruleId", "C01"), ("domain", "dev"), ("locale", "en"), ("text", "")]
    )
    .is_err());
    let unnoted = step(
        &translated,
        "removeApplication",
        &[("ruleId", "C01"), ("domain", "dev")],
    )
    .unwrap()
    .document;
    assert!(unnoted["rules"][0].get("applications").is_none());
    assert!(step(&unnoted, "removeApplication", &[("ruleId", "C01"), ("domain", "dev")]).is_err());

    let moved = step(&translated, "moveGroup", &[("groupId", "G02"), ("direction", "up")])
        .unwrap()
        .document;
    let order: Vec<&str> = document::groups(&moved).iter().map(document::id_of).collect();
    assert_eq!(order, ["G02", "G01"]);
    // removing a group leaves its rules under no group, and the last group takes the list with it
    let removed = step(&moved, "removeGroup", &[("groupId", "G01")]).unwrap().document;
    assert!(removed["rules"][0].get("group").is_none());
    assert_eq!(document::validate(&removed), Vec::new());
    let none = step(&removed, "removeGroup", &[("groupId", "G02")]).unwrap().document;
    assert!(none.get("groups").is_none());
    // the next group's id is never one in use, after a removal too
    let again = step(&removed, "addGroup", &[("title", "Again")]).unwrap();
    assert_eq!(again.new_id.as_deref(), Some("G03"));
    assert!(step(&removed, "removeGroup", &[("groupId", "G01")]).is_err());
}

#[test]
fn the_hash_ignores_key_order_and_the_written_text_reads_back() {
    let doc = small();
    let reordered: Value = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(document::hash(&doc), document::hash(&reordered));
    let text = document::to_pretty(&doc);
    assert!(text.find("\"schemaVersion\"").unwrap() < text.find("\"rules\"").unwrap());
    assert!(text.find("\"id\": \"C01\"").unwrap() < text.find("\"title\": {\n        \"en\": \"One\"").unwrap());
    assert_eq!(document::parse(&text).unwrap(), doc);
    let shipped = shipped();
    assert_eq!(document::parse(&document::to_pretty(&shipped)).unwrap(), shipped);
}

#[test]
fn trusted_origins_are_exact_https_origins() {
    assert_eq!(
        origins::normalize_origin("https://Grok-The-Rock.org/").as_deref(),
        Ok("https://grok-the-rock.org")
    );
    for bad in [
        "http://example.org",
        "https://*.example.org",
        "https://example.org:8443",
        "https://example.org/path",
        "https://u@example.org",
    ] {
        assert!(origins::normalize_origin(bad).is_err(), "{bad} passed");
    }
    let dir = std::env::temp_dir().join(format!("constitution-origins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let policy = origins::load(&dir);
    assert!(!policy.customized && policy.allows("https://grok-the-rock.org"));
    assert!(origins::store(&dir, &["https://example.org".to_string()], "stale").is_err());
    let stored = origins::store(&dir, &["https://example.org/".to_string()], &policy.revision).unwrap();
    assert_eq!(origins::load(&dir), stored);
    assert!(stored.allows("https://example.org") && !stored.allows("https://grok-the-rock.org"));
    std::fs::write(origins::path(&dir), "{\"origins\": [\"http://bad\"]}").unwrap();
    let broken = origins::load(&dir);
    assert!(broken.origins.is_empty() && broken.problem.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_small_models_section_lists_the_rules_and_the_rule_tool_reads_one_whole() {
    let doc = shipped();
    let full = render::prompt_section(&doc, "en", &[]).text;
    let compact = render::compact_section(&doc, "en");
    assert!(
        compact.chars().count() * 2 < full.chars().count(),
        "compact {} of {}",
        compact.chars().count(),
        full.chars().count()
    );
    assert!(compact.contains("run_tool rule"), "{compact}");
    for rule in document::rules(&doc) {
        let id = document::id_of(rule);
        assert!(compact.contains(&format!("\n{id} — ")), "{id} is listed");
        let text = render::rule_text(&doc, "en", &["dev".to_string()], id).unwrap();
        assert!(
            text.starts_with(&format!("{id} — ")) && full.contains(text.lines().nth(1).unwrap()),
            "{text}"
        );
    }
    let with_note = render::rule_text(&doc, "en", &["dev".to_string()], "c01").unwrap();
    assert!(
        with_note.starts_with("C01 — "),
        "ids are matched without case: {with_note}"
    );
    assert!(render::rule_text(&doc, "en", &[], "C999").is_none());
}
