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

//! The grammar over a small vocabulary of single bytes and longer pieces (the shapes a BPE vocabulary has): what it
//! allows, and output sampled at random under its mask always parses and fits the schema.

use std::sync::Arc;

use serde_json::{json, Value as Json};

use super::{Grammar, Spec, Vocab};

/// Printable ASCII and whitespace one byte each, longer pieces, a two-byte UTF-8 character in halves and whole, and a
/// special token (no bytes).
fn vocab() -> Arc<Vocab> {
    let mut tokens: Vec<Option<Box<[u8]>>> = Vec::new();
    for b in 0x20u8..0x7f {
        tokens.push(Some(vec![b].into()));
    }
    for piece in [
        "\n",
        "\t",
        "{\"",
        "\"}",
        "\": \"",
        "\", \"",
        "name",
        "\"name\"",
        "city",
        "unit",
        "celsius",
        "fahrenheit",
        "true",
        "false",
        "null",
        "12",
        "3.5",
        "-",
        "e+",
        "\\n",
        "\\u00e9",
        "\": ",
        ", ",
        "[\"",
        "\"]",
        "}}",
        "ab\"c",
        "Paris",
        " is",
        "<tool_call>",
        "\"arguments\"",
        "get_weather",
        "{\"name\": \"",
    ] {
        tokens.push(Some(piece.as_bytes().into()));
    }
    tokens.push(Some(vec![0xc3].into()));
    tokens.push(Some(vec![0xa9].into()));
    tokens.push(Some("é".as_bytes().into()));
    tokens.push(None);
    Arc::new(Vocab::new(tokens.into()))
}

fn id_of(vocab: &Vocab, text: &str) -> u32 {
    vocab
        .bytes
        .iter()
        .position(|b| b.as_deref() == Some(text.as_bytes()))
        .unwrap_or_else(|| panic!("no token {text:?}")) as u32
}

fn text_of(vocab: &Vocab, ids: &[u32]) -> String {
    let bytes: Vec<u8> = ids
        .iter()
        .flat_map(|&id| vocab.bytes[id as usize].as_deref().unwrap_or_default().to_vec())
        .collect();
    String::from_utf8(bytes).expect("UTF-8")
}

/// A little generator for the random walks.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// Output sampled at random under the mask until the value is complete (or `max` tokens): tokens that close or
/// separate are favoured so strings end.
fn walk(grammar: &mut Grammar, vocab: &Vocab, seed: u64, max: usize) -> (String, bool) {
    let mut rng = Lcg(seed);
    let favoured: Vec<u32> = ["\"", "}", "]", ",", ":", "1", "true", "\"}", "}}", "\"]", "12", "null"]
        .iter()
        .map(|t| id_of(vocab, t))
        .collect();
    let mut ids = Vec::new();
    for _ in 0..max {
        if grammar.done() {
            return (text_of(vocab, &ids), true);
        }
        let allowed = grammar.allowed();
        let ids_allowed: Vec<u32> = (0..allowed.len() as u32).filter(|&i| allowed[i as usize]).collect();
        assert!(!ids_allowed.is_empty(), "a dead end after {:?}", text_of(vocab, &ids));
        let good: Vec<u32> = ids_allowed.iter().copied().filter(|i| favoured.contains(i)).collect();
        let pick = if !good.is_empty() && rng.next(10) < 6 {
            good[rng.next(good.len())]
        } else {
            ids_allowed[rng.next(ids_allowed.len())]
        };
        assert!(grammar.accept(pick), "an allowed token was refused");
        ids.push(pick);
    }
    (text_of(vocab, &ids), grammar.done())
}

fn weather_schema() -> Json {
    json!({
        "type": "object",
        "properties": {
            "city": {"type": "string"},
            "unit": {"type": "string", "enum": ["celsius", "fahrenheit"]},
            "days": {"type": "integer"},
            "exact": {"type": "boolean"},
            "tags": {"type": "array", "items": {"type": "string"}, "maxItems": 3},
            "note": {"type": ["string", "null"]}
        },
        "required": ["city", "unit"]
    })
}

/// Whether `value` fits [`weather_schema`].
fn fits_weather(value: &Json) -> Result<(), String> {
    let o = value.as_object().ok_or("not an object")?;
    for key in o.keys() {
        if !["city", "unit", "days", "exact", "tags", "note"].contains(&key.as_str()) {
            return Err(format!("unknown key {key}"));
        }
    }
    o.get("city").and_then(Json::as_str).ok_or("no city")?;
    let unit = o.get("unit").and_then(Json::as_str).ok_or("no unit")?;
    if unit != "celsius" && unit != "fahrenheit" {
        return Err(format!("unit {unit}"));
    }
    if let Some(days) = o.get("days") {
        if !days.is_i64() && !days.is_u64() {
            return Err(format!("days {days}"));
        }
    }
    if let Some(exact) = o.get("exact") {
        exact.as_bool().ok_or("exact")?;
    }
    if let Some(tags) = o.get("tags") {
        let tags = tags.as_array().ok_or("tags")?;
        if tags.len() > 3 || !tags.iter().all(Json::is_string) {
            return Err(format!("tags {tags:?}"));
        }
    }
    if let Some(note) = o.get("note") {
        if !note.is_null() && !note.is_string() {
            return Err(format!("note {note}"));
        }
    }
    Ok(())
}

#[test]
fn a_schema_allows_only_what_can_continue_it() {
    let vocab = vocab();
    let mut g = Grammar::new(&Spec::Schema(weather_schema()), Arc::clone(&vocab));
    let allowed = g.allowed();
    let open: Vec<String> = (0..allowed.len() as u32)
        .filter(|&i| allowed[i as usize])
        .map(|i| text_of(&vocab, &[i]))
        .collect();
    // an object opens, after at most a little whitespace; nothing else, and never the special token
    assert!(
        open.iter()
            .all(|t| t.trim_start().starts_with('{') || t.trim().is_empty()),
        "{open:?}"
    );
    assert!(open.contains(&"{\"".to_string()) && !open.contains(&"\"name\"".to_string()));
    assert!(!allowed[allowed.len() - 1], "a special token passed");
    for text in ["{\"", "city", "\": \"", "Paris", "\", \"", "unit", "\": \"", "celsius"] {
        assert!(g.accept(id_of(&vocab, text)), "{text} refused");
    }
    assert!(!g.done());
    // the enum's value ends at its quote; an unknown key and a repeated one are refused
    assert!(!g.allows_bytes(b"x"));
    assert!(g.accept(id_of(&vocab, "\"")));
    assert!(!g.allows_bytes(b", \"city\""));
    assert!(!g.allows_bytes(b", \"name\""));
    assert!(g.allows_bytes(b", \"days\": 12}"));
    assert!(!g.allows_bytes(b", \"days\": 3.5}"), "an integer took a fraction");
    assert!(g.allows_bytes(b", \"exact\": true}"));
    assert!(g.allows_bytes(b", \"note\": null}"));
    assert!(g.allows_bytes(b", \"tags\": [\"a\", \"b\\u00e9\"]}"));
    assert!(
        !g.allows_bytes(b", \"tags\": [\"a\", \"b\", \"c\", \"d\"]}"),
        "past maxItems"
    );
    assert!(g.accept_bytes(b"}"));
    assert!(g.done());
    // only a little whitespace after
    assert!(g.allows_bytes(b"\n"));
    assert!(!g.allows_bytes(b"\n          \n\n"));
    assert!(!g.allows_bytes(b","));
}

#[test]
fn a_required_property_must_come_before_the_close() {
    let vocab = vocab();
    let mut g = Grammar::new(&Spec::Schema(weather_schema()), vocab);
    assert!(!g.allows_bytes(b"{}"));
    assert!(!g.allows_bytes(b"{\"city\": \"Paris\"}"));
    assert!(g.accept_bytes(b"{\"city\": \"a\\\"b\", \"unit\": \"fahrenheit\"}"));
    assert!(g.done());
}

#[test]
fn output_sampled_under_the_mask_parses_and_fits_the_schema() {
    let vocab = vocab();
    let mut finished = 0;
    for seed in 0..40u64 {
        let mut g = Grammar::new(&Spec::Schema(weather_schema()), Arc::clone(&vocab));
        let (text, done) = walk(&mut g, &vocab, seed, 400);
        if !done {
            continue;
        }
        finished += 1;
        let value: Json = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text:?} does not parse: {e}"));
        fits_weather(&value).unwrap_or_else(|e| panic!("{text:?}: {e}"));
    }
    assert!(finished >= 30, "only {finished} of 40 walks finished");
}

#[test]
fn a_tool_call_names_one_of_the_tools_and_holds_its_arguments() {
    let vocab = vocab();
    let tools = vec![
        ("get_weather".to_string(), weather_schema()),
        ("noop".to_string(), Json::Null),
        (
            "count".to_string(),
            json!({"type": "object", "properties": {"n": {"type": "number"}}, "required": ["n"]}),
        ),
    ];
    let spec = Spec::Tools {
        tools,
        name_key: "name".to_string(),
        args_key: "arguments".to_string(),
    };
    let mut g = Grammar::new(&spec, Arc::clone(&vocab));
    assert!(g.accept(id_of(&vocab, "\n")));
    assert!(g.accept(id_of(&vocab, "{\"name\": \"")));
    assert!(!g.allows_bytes(b"other\""));
    assert!(g.accept(id_of(&vocab, "get_weather")));
    assert!(
        !g.allows_bytes(b"\", \"parameters\""),
        "the arguments' key is the family's own"
    );
    assert!(g.accept_bytes(b"\", \"arguments\": {\"city\": \"Paris\", \"unit\": \"celsius\"}}"));
    assert!(g.done());

    let mut g = Grammar::new(&spec, Arc::clone(&vocab));
    assert!(g.accept_bytes(b"{\"name\": \"count\", \"arguments\": {\"n\": -1.5e+3}}"));
    assert!(g.done());
    let mut g = Grammar::new(&spec, Arc::clone(&vocab));
    assert!(!g.allows_bytes(b"{\"name\": \"count\", \"arguments\": {\"n\": \"x\"}}"));
    assert!(g.accept_bytes(b"{\"name\": \"noop\", \"arguments\": {\"anything\": [1, {\"x\": null}]}}"));

    let mut finished = 0;
    for seed in 0..30u64 {
        let mut g = Grammar::new(&spec, Arc::clone(&vocab));
        let (text, done) = walk(&mut g, &vocab, seed, 400);
        if !done {
            continue;
        }
        finished += 1;
        let call: Json = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
        let name = call["name"].as_str().expect("a name");
        assert!(call["arguments"].is_object(), "{text}");
        match name {
            "get_weather" => fits_weather(&call["arguments"]).unwrap_or_else(|e| panic!("{text:?}: {e}")),
            "count" => assert!(call["arguments"]["n"].is_number(), "{text}"),
            "noop" => {}
            other => panic!("tool {other}"),
        }
    }
    assert!(finished >= 20, "only {finished} of 30 walks finished");
}

#[test]
fn a_utf8_character_in_parts_passes_inside_a_string_only() {
    let vocab = vocab();
    let mut g = Grammar::new(&Spec::Schema(json!({"type": "string"})), Arc::clone(&vocab));
    assert!(!g.allows_bytes(&[0xc3]));
    assert!(g.accept(id_of(&vocab, "\"")));
    let allowed = g.allowed();
    assert!(allowed[id_of(&vocab, "é") as usize] && allowed[id_of(&vocab, "\\u00e9") as usize]);
    // a quote ends the string, and nothing may follow the value
    assert!(!allowed[id_of(&vocab, "ab\"c") as usize] && allowed[id_of(&vocab, "\"") as usize]);
    assert!(
        !allowed[id_of(&vocab, "\t") as usize],
        "a raw control byte inside a string"
    );
    assert!(g.accept_bytes(&[0xc3]) && g.accept_bytes(&[0xa9]));
    assert!(g.accept_bytes(b"\""));
    assert!(g.done());
}

#[test]
fn any_of_and_enums_of_other_values() {
    let vocab = vocab();
    let schema = json!({"anyOf": [{"type": "integer"}, {"enum": [1.5, "x", true]}, {"type": "array", "items": {"type": "number"}}]});
    for (text, ok) in [
        ("12", true),
        ("1.5", true),
        ("\"x\"", true),
        ("true", true),
        ("[1, 2.5]", true),
        ("false", false),
        ("\"y\"", false),
        ("[\"a\"]", false),
    ] {
        let mut g = Grammar::new(&Spec::Schema(schema.clone()), Arc::clone(&vocab));
        let accepted = g.accept_bytes(text.as_bytes()) && g.done();
        assert_eq!(accepted, ok, "{text}");
    }
}
