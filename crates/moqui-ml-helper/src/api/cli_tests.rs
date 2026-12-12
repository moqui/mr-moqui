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

use super::{parse, setup, Args};
use crate::api::config;
use crate::api::Keys;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| arg.to_string()).collect()
}

#[test]
fn the_arguments_are_read_with_or_without_an_equals_sign() {
    let parsed = parse(&args(&[
        "--listen=127.0.0.1:0",
        "--config",
        "c.json",
        "--keys",
        "k",
        "--model",
        "a",
        "--model=b",
        "--models",
        "/srv/models",
    ]))
    .unwrap();
    assert_eq!(parsed.listen.as_deref(), Some("127.0.0.1:0"));
    assert_eq!(parsed.flags.config.as_deref(), Some(std::path::Path::new("c.json")));
    assert_eq!(parsed.flags.model, ["a", "b"]);
    assert_eq!(
        parsed.flags.models.as_deref(),
        Some(std::path::Path::new("/srv/models"))
    );
    assert!(!parsed.allow_unconfined);
    assert!(parse(&args(&["--allow-unconfined"])).unwrap().allow_unconfined);
    assert!(parse(&args(&["--listen"])).is_err());
    assert!(parse(&args(&["--port", "80"])).is_err());
}

#[test]
fn a_listener_off_loopback_needs_keys() {
    let scratch = crate::api::tests::Scratch(crate::serve::tests::scratch("api-cli"));
    let dir = scratch.0.clone();
    let spec = crate::serve::tests::spec(&dir, "chat", moqui_ml_proto::types::Mode::Chat, "({})");
    let settings = serde_json::json!({
        "configure": moqui_ml_proto::message::Configure::of(moqui_ml_proto::types::EngineConfig::default()),
        "models": [spec],
    });
    let file = dir.join("settings.json");
    std::fs::write(&file, settings.to_string()).unwrap();
    let keys = dir.join("keys");
    std::fs::write(&keys, "# the server\n0123456789abcdef0123\n").unwrap();
    let open = Args {
        listen: Some("0.0.0.0:0".to_string()),
        flags: crate::standalone::Flags {
            config: Some(file.clone()),
            ..crate::standalone::Flags::default()
        },
        ..Args::default()
    };
    let refused = setup(&open).err().unwrap();
    assert!(refused.contains("--keys is required"), "{refused}");
    // off loopback it serves only confined, unless told otherwise
    let keyed = Args {
        keys: Some(keys),
        ..open
    };
    assert!(setup(&keyed).unwrap().strict);
    assert!(
        !setup(&Args {
            allow_unconfined: true,
            ..keyed
        })
        .unwrap()
        .strict
    );
    let loopback = Args {
        listen: Some("127.0.0.1:0".to_string()),
        flags: crate::standalone::Flags {
            config: Some(file),
            ..crate::standalone::Flags::default()
        },
        ..Args::default()
    };
    assert!(!setup(&loopback).unwrap().strict, "on loopback it warns and serves");
    assert!(setup(&Args {
        tls_cert: Some(dir.join("cert.pem")),
        ..loopback
    })
    .is_err());
}

#[test]
fn keys_are_held_hashed_and_found_by_number() {
    let keys = Keys::parse("\u{feff}0123456789abcdef\n# comment\n  fedcba9876543210  \n").unwrap();
    assert_eq!(keys.find("fedcba9876543210"), Some(2));
    assert_eq!(keys.find("0123456789abcdef"), Some(1));
    assert_eq!(keys.find("0123456789abcdeF"), None);
    assert!(Keys::parse("short\n").unwrap_err().contains("line 1"));
    assert!(Keys::parse("# none\n").is_err());
    assert!(!format!("{keys:?}").contains("0123"));
}

#[test]
fn the_settings_offer_each_model_once() {
    let scratch = crate::api::tests::Scratch(crate::serve::tests::scratch("api-config"));
    let dir = scratch.0.clone();
    let chat = crate::serve::tests::spec(&dir, "chat", moqui_ml_proto::types::Mode::Chat, "({})");
    let vad = crate::serve::tests::spec(&dir, "vad", moqui_ml_proto::types::Mode::Vad, "({})");
    let configure = moqui_ml_proto::message::Configure::of(moqui_ml_proto::types::EngineConfig::default());
    let text = |models: serde_json::Value| serde_json::json!({"configure": configure, "models": models}).to_string();
    let read = config::parse(&text(serde_json::json!([chat, vad]))).unwrap();
    assert_eq!(read.models.len(), 1, "a voice activity model is not served");
    assert!(read.model_paths().contains(&chat.script));
    assert!(config::parse(&text(serde_json::json!([chat, chat])))
        .unwrap_err()
        .contains("twice"));
    assert!(config::parse(&text(serde_json::json!([]))).is_err());
    assert!(config::parse("{\"models\": [], \"other\": 1}")
        .unwrap_err()
        .contains("other"));
    // a chat model's options at each reasoning level; one of another model or level is refused
    let with = |reasoning: serde_json::Value| {
        serde_json::json!({"configure": configure, "models": [chat], "reasoning": reasoning}).to_string()
    };
    let read = config::parse(&with(
        serde_json::json!({"chat": {"high": {"reasoning_effort": "high"}}}),
    ))
    .unwrap();
    assert_eq!(read.reasoning["chat"]["high"]["reasoning_effort"], "high");
    assert!(config::parse(&with(serde_json::json!({"other": {"high": {}}})))
        .unwrap_err()
        .contains("not a chat model offered"));
    assert!(config::parse(&with(serde_json::json!({"chat": {"xhigh": {}}})))
        .unwrap_err()
        .contains("xhigh"));
}
