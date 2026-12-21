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

use super::{address, key_name, model_id, valid_id};

#[test]
fn pairing_does_not_send_credentials_to_an_insecure_or_different_origin() {
    assert_eq!(address("http://[::1]:8321/").unwrap(), "http://[::1]:8321");
    assert_eq!(
        address("https://office.example:443/").unwrap(),
        "https://office.example"
    );
    for value in [
        "http://192.168.4.2",
        "http://127.0.0.1.evil.example",
        "https://user:pass@host",
        "https://host?x=1",
        "https://host/foo",
        "file:///keys",
    ] {
        assert!(address(value).is_err(), "{value}");
    }
    let k = key_name("gpu", "https://a", "inference");
    assert_ne!(k, key_name("gpu", "https://b", "inference"));
    assert_ne!(k, key_name("gpu", "https://a", "admin"));
}

#[test]
fn helper_and_discovered_model_names_are_bounded() {
    assert!(valid_id("gpu-2"));
    for invalid in ["local", "x/y", "", ".", "BIG", &"a".repeat(33)] {
        assert!(!valid_id(invalid));
    }
    assert_eq!(model_id("muse-glimmer"), "mh-muse-glimmer");
    let prefix = "q".repeat(40);
    assert_ne!(model_id(&prefix), model_id(&format!("{prefix}a")));
    assert!(model_id(&prefix).len() <= 40);
}

#[test]
fn discovery_preserves_local_overrides_and_retires_only_one_copy() {
    use super::{discover, HELPER, MEMBER, MODEL};
    use moqui_lib::object::Value;
    use serde_json::json;
    let f = moqui_core::testing::open();
    let status =
        json!({"models":[{"id":"chat","mode":"chat","contextLength":4096,"agent":{"max_output":1024,"tier":"fast"}}]});
    for id in ["office", "spare"] {
        let mut helper = f.make_value(HELPER).unwrap();
        helper.set("helperId", Value::string(id));
        helper.create(&f).unwrap();
        discover(&f, id, &status).unwrap();
    }
    let get = |name: &str| f.find(name).unwrap().eq("modelId", Value::string("mh-chat"));
    let member = |id: &str| get(MEMBER).eq("helperId", Value::string(id)).one().unwrap().unwrap();
    let mut model = get(MODEL).one().unwrap().unwrap();
    assert_eq!(crate::int_of(&model, "maxOutput"), Some(1024));
    model.set("maxOutput", Value::I64(500));
    model.update(&f).unwrap();
    let mut spare = member("spare");
    spare.set("priority", Value::I64(7));
    spare.update(&f).unwrap();
    discover(&f, "spare", &status).unwrap();
    discover(&f, "office", &json!({"models":[]})).unwrap();
    assert_eq!(
        crate::int_of(&get(MODEL).one().unwrap().unwrap(), "maxOutput"),
        Some(500)
    );
    assert_eq!(crate::int_of(&member("spare"), "priority"), Some(7));
    assert_eq!(crate::flag_of(&member("spare"), "available"), Some(true));
    assert_eq!(crate::flag_of(&member("office"), "available"), Some(false));
}
