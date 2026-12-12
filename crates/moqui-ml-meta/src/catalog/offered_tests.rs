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

use serde_json::json;

use super::*;

fn setting(value: Value) -> OfferedSetting {
    serde_json::from_value(value).expect("a setting")
}

#[test]
fn a_value_is_read_as_its_type_and_held_to_its_bounds() {
    let contexts = setting(json!({"name": "contexts", "type": "integer", "min": 1, "max": 16}));
    assert_eq!(contexts.read("4"), Ok(Some(json!(4))));
    // a whole number however written is kept as one
    assert_eq!(contexts.read("2.0"), Ok(Some(json!(2))));
    assert_eq!(contexts.read("2e0"), Ok(Some(json!(2))));
    assert!(contexts.read("2.0").unwrap().unwrap().is_i64());
    assert_eq!(contexts.read(" "), Ok(None));
    assert!(contexts.read("0").unwrap_err().contains("1 to 16"));
    assert!(contexts.read("2.5").unwrap_err().contains("1 to 16"));
    assert_eq!(contexts.read("many").unwrap_err(), "contexts \"many\" is not a number");
    let top_p = setting(json!({"name": "top_p", "type": "number", "min": 0, "max": 1}));
    assert_eq!(top_p.read("0.95"), Ok(Some(json!(0.95))));
    assert!(top_p.read("1.5").is_err());
    let kv = setting(json!({"name": "kv_cache", "type": "choice", "choices": ["auto", "f32", "f16", "fp8"]}));
    assert_eq!(kv.read("fp8"), Ok(Some(json!("fp8"))));
    let refused = kv.read("bf16").unwrap_err();
    assert_eq!(refused, "kv_cache \"bf16\" is not one of auto, f32, f16 or fp8");
    let thinking = setting(json!({"name": "enable_thinking", "type": "boolean"}));
    assert_eq!(thinking.read("yes"), Ok(Some(json!(true))));
    assert_eq!(thinking.read("false"), Ok(Some(json!(false))));
    assert!(thinking.read("maybe").is_err());
    assert_eq!(contexts.allowed_text(), "1 to 16");
    assert_eq!(thinking.allowed_text(), "true or false");
    let unbounded = setting(json!({"name": "seed", "type": "integer", "min": 0}));
    assert_eq!(unbounded.allowed_text(), "a whole number from 0");
}

#[test]
fn a_models_settings_are_checked_against_what_it_offers() {
    let offered = vec![
        setting(json!({"name": "contexts", "type": "integer", "min": 1, "max": 16})),
        setting(json!({"name": "kv_cache", "type": "choice", "choices": ["auto", "fp8"]})),
    ];
    let settings = json!({"contexts": 32, "kv_cache": "auto", "own": "anything", "max_tokens": 4096});
    let problems = check_settings(&offered, settings.as_object().unwrap());
    assert_eq!(problems, vec!["contexts 32 is not 1 to 16".to_string()]);
    // a JSON null is the setting cleared
    let cleared = json!({"contexts": null, "kv_cache": "fp8"});
    assert!(check_settings(&offered, cleared.as_object().unwrap()).is_empty());
}

#[test]
fn what_is_offered_is_checked_as_written() {
    let check = |value: Value| check_offered(&[setting(value)], &json!({}));
    assert!(check(json!({"name": "a-b", "type": "integer"}))
        .unwrap_err()
        .contains("letters"));
    assert!(check(json!({"name": "x", "type": "choice"}))
        .unwrap_err()
        .contains("needs its choices"));
    assert!(check(json!({"name": "x", "type": "integer", "choices": ["a"]}))
        .unwrap_err()
        .contains("for a choice"));
    assert!(check(json!({"name": "x", "type": "boolean", "min": 0}))
        .unwrap_err()
        .contains("for a number"));
    assert!(check(json!({"name": "x", "type": "number", "min": 2, "max": 1}))
        .unwrap_err()
        .contains("more than"));
    let twice = [
        setting(json!({"name": "x", "type": "boolean"})),
        setting(json!({"name": "x", "type": "boolean"})),
    ];
    assert!(check_offered(&twice, &json!({})).unwrap_err().contains("twice"));
    // the entry's own value must be one the setting allows
    let own = check_offered(
        &[setting(json!({"name": "contexts", "type": "integer", "min": 1}))],
        &json!({"contexts": 0}),
    );
    assert!(own.unwrap_err().contains("its own settings"));
    // an unknown field is a mistake in the catalog
    assert!(serde_json::from_value::<OfferedSetting>(json!({"name": "x", "type": "boolean", "default": 1})).is_err());
}

#[test]
fn a_thread_count_is_held_to_this_machines_cpus() {
    let threads =
        setting(json!({"name": "decode_threads", "type": "integer", "min": 0, "max": 1024, "max_of": "cpus"}));
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    assert_eq!(threads.max_here(), Some(cpus as f64));
    assert_eq!(threads.read(&cpus.to_string()), Ok(Some(json!(cpus))));
    assert_eq!(
        threads.read(&(cpus + 1).to_string()).unwrap_err(),
        format!("decode_threads {} is not 0 to {cpus}", cpus + 1)
    );
    // a value already kept (a catalog's, a row written on a larger machine) is held to `max` alone: the script holds
    // it to this machine at its load
    assert_eq!(threads.check_value(&json!(1024)), Ok(()));
    assert!(threads.check_value(&json!(1025)).is_err());
}
