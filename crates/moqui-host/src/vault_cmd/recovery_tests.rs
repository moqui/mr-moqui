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
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::super::client::VaultClient;
use super::super::remote::Remote;
use super::super::state::State;
use super::{remove_open, replace_open};

/// Whether `vault.rest.xml` declares `method` at `path` (under `/rest/s1/vault`).
fn declared(method: &str, path: &str) -> bool {
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/service/vault.rest.xml");
    let mut at = moqui_lib::node::MNode::parse_file(file).unwrap();
    for part in path.split('/').filter(|part| !part.is_empty()) {
        let named = at
            .children_named("resource")
            .into_iter()
            .find(|child| child.attribute_is("name", part));
        let Some(next) = named.or_else(|| at.children_named("id").into_iter().next()) else {
            return false;
        };
        at = next;
    }
    at.children_named("method")
        .iter()
        .any(|child| child.attribute_is("type", method))
}

/// What a client posted: each path and its body.
type Posted = Arc<Mutex<Vec<(String, Value)>>>;

/// A server of `answers` by path on this machine: a path `vault.rest.xml` does not declare is not found. Its base URL.
fn serve(answers: Value, posted: Posted) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap();
                    }
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let mut words = first.split_whitespace();
            let method = words.next().unwrap_or_default().to_ascii_lowercase();
            let asked = words.next().unwrap_or_default().trim_start_matches("/rest/s1/vault");
            let path = asked.split('?').next().unwrap_or_default();
            let (status, answer) = match declared(&method, path) {
                true if method == "post" => {
                    let body = serde_json::from_slice(&body).unwrap();
                    posted.lock().unwrap().push((path.to_string(), body));
                    ("200 OK", json!({}))
                }
                true => ("200 OK", answers[path].clone()),
                false => ("404 Not Found", json!({ "errors": format!("no {method} {path}") })),
            };
            let text = answer.to_string();
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            )
            .unwrap();
        }
    });
    base
}

/// A client with the personal key `pk-<user>` open, and the key's public halves.
fn person(user: &str) -> (VaultClient, Value) {
    let mut client = VaultClient::default();
    let made = client
        .call(
            "personal_make",
            json!({ "personal_key_id": format!("pk-{user}"), "user_id": user, "passphrase": "a long pass phrase" }),
        )
        .unwrap();
    (client, made["public"].clone())
}

/// `client`'s check of `user`'s key.
fn check(client: &mut VaultClient, user: &str, public: &Value) -> Value {
    let words = client.call("fingerprint", json!({ "public": public })).unwrap();
    client
        .call(
            "key_check_make",
            json!({ "checked_key_id": format!("pk-{user}"), "checked_user_id": user, "checked_public": public,
                    "fingerprint": words["fingerprint"], "checked_at": 1 }),
        )
        .unwrap()
}

/// `recovery replace` reads what it needs over the REST paths the server declares, and sends one rotation that leaves
/// the used recovery key out and lists the new one, every item key and wrap with it.
#[test]
fn a_used_recovery_key_is_replaced_over_the_rest_paths() {
    let (mut alice, alice_public) = person("alice");
    let (mut holder, holder_public) = person("h0");
    let (_, other_public) = person("h1");
    let checked = check(&mut holder, "h1", &other_public);
    let holders = json!([{ "user_id": "h0", "key_id": "pk-h0", "public": holder_public },
                         { "user_id": "h1", "key_id": "pk-h1", "public": other_public }]);
    let mut recovery_key = |id: &str, used: bool| {
        let made = holder
            .call(
                "recovery_make",
                json!({ "recovery_key_id": id, "k": 2, "holders": holders, "key_checks": [checked] }),
            )
            .unwrap();
        json!({ "recoveryKeyId": id, "record": made["record"], "makerPublic": holder_public, "used": used })
    };
    let (old, new) = (recovery_key("rk-old", true), recovery_key("rk-new", false));

    // Alice's vault lists the old one
    let checks = json!([check(&mut alice, "h0", &holder_public)]);
    let recovery = json!([{ "record": old["record"], "maker_public": holder_public }]);
    let mut call = |op: &str, args: Value| alice.call(op, args).unwrap();
    let listed = call(
        "recovery_member",
        json!({ "record": old["record"], "maker_public": holder_public, "key_checks": checks }),
    );
    let members =
        json!([{ "user_id": "alice", "role": "manage", "key_id": "pk-alice", "public": alice_public }, listed]);
    let entry = call(
        "key_version_first",
        json!({ "vault_id": "v", "members": members, "key_checks": checks, "recovery_keys": recovery }),
    );
    call("vault_key_new", json!({ "vault_id": "v", "key_version": 1 }));
    let wrap = call(
        "vault_key_wrap_member",
        json!({ "vault_id": "v", "key_version": 1, "member_user_id": "alice", "member_key_id": "pk-alice",
                "member_public": alice_public, "key_checks": checks }),
    );
    let sealed = call(
        "item_seal",
        json!({ "vault_id": "v", "item_id": "i", "key_version": 1, "revision": 1, "body": "{}" }),
    );
    // as a new run of the command: the vault key comes from the server's wrap
    call("vault_key_forget", json!({ "vault_id": "v", "key_version": 1 }));
    let answers = json!({
        "/recoveryKeys": { "recoveryKeyList": [old, new] },
        "/keyChecks": { "keyCheckList": checks },
        "/leaseKey": { "leaseKey": null },
        "/vaults/v": { "vault": { "keyVersion": 1, "revision": 7, "vaultKindEnumId": "VkPersonal", "headerCipher": "" },
                       "entries": [entry], "wraps": [wrap] },
        "/vaults/v/items": { "itemList": [{ "vaultItemId": "i", "revision": 1, "wrappedItemKey": sealed["wrapped_item_key"],
                                            "itemKeyWrapEnumId": "VwVault" }] },
    });
    let posted = Posted::default();
    let mut remote = Remote::new(&serve(answers, Arc::clone(&posted))).unwrap();
    replace_open(&mut remote, &mut alice, &State::default(), "v", "rk-new").unwrap();

    let posted = posted.lock().unwrap();
    let [(path, sent)] = posted.as_slice() else {
        panic!("one rotation: {posted:?}")
    };
    assert_eq!(path, "/vaults/v/removeMember");
    assert_eq!(
        (&sent["userId"], &sent["expectedRevision"]),
        (&json!("recovery:rk-old"), &json!(7))
    );
    let left: Vec<&str> = sent["entry"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|member| member["user_id"].as_str())
        .collect();
    assert_eq!(left, ["alice", "recovery:rk-new"]);
    assert_eq!(sent["entry"]["version"], json!(2));
    assert_eq!(sent["itemKeys"][0]["item_id"], json!("i"));
    assert_eq!(sent["memberWraps"].as_array().unwrap().len(), 2);
}

/// `remove` takes a person out of an operational vault in one rotation, who left with them, and sends what such a vault
/// needs: each item's label under the new key and a deposit key of the new version, with its private half wrapped.
#[test]
fn a_member_is_removed_from_an_operational_vault_over_the_rest_paths() {
    let (mut alice, alice_public) = person("alice");
    let people = ["bob", "carol", "dan"].map(|user| (user, person(user).1));
    let checks: Vec<Value> = people
        .iter()
        .map(|(user, public)| check(&mut alice, user, public))
        .collect();
    let mut members =
        vec![json!({ "user_id": "alice", "role": "manage", "key_id": "pk-alice", "public": alice_public })];
    members.extend(people.iter().map(|(user, public)| {
        json!({ "user_id": user, "role": "approve", "key_id": format!("pk-{user}"), "public": public })
    }));
    let mut call = |op: &str, args: Value| alice.call(op, args).unwrap();
    let entry = call(
        "key_version_first",
        json!({ "vault_id": "v", "members": members, "key_checks": checks }),
    );
    call("vault_key_new", json!({ "vault_id": "v", "key_version": 1 }));
    let wrap = call(
        "vault_key_wrap_member",
        json!({ "vault_id": "v", "key_version": 1, "member_user_id": "alice", "member_key_id": "pk-alice",
                "member_public": alice_public, "key_checks": checks }),
    );
    let label = json!({ "item_type": "login", "binding": "service/db", "name": "Database" });
    let sealed = call(
        "item_seal",
        json!({ "vault_id": "v", "item_id": "i", "key_version": 1, "revision": 1, "label": label, "body": "{}" }),
    );
    let deposit = call("deposit_key_new", json!({ "vault_id": "v", "key_version": 1 }));
    call("vault_key_forget", json!({ "vault_id": "v", "key_version": 1 }));
    let answers = json!({
        "/recoveryKeys": { "recoveryKeyList": [] },
        "/keyChecks": { "keyCheckList": checks },
        "/leaseKey": { "leaseKey": null },
        "/publicKey": { "hasKey": true, "userId": "bob" },
        "/vaults/v": { "vault": { "keyVersion": 1, "revision": 3, "vaultKindEnumId": "VkOperational" },
                       "entries": [entry], "wraps": [wrap], "leftUserIds": ["dan"],
                       "depositWrappedPrivate": deposit["wrapped_private"] },
        "/vaults/v/items": { "itemList": [{ "vaultItemId": "i", "revision": 1, "wrappedItemKey": sealed["wrapped_item_key"],
                                            "itemKeyWrapEnumId": "VwVault", "vaultItemTypeId": "login",
                                            "bindingKey": "service/db", "itemName": "Database" }] },
    });
    let posted = Posted::default();
    let mut remote = Remote::new(&serve(answers, Arc::clone(&posted))).unwrap();
    remove_open(&mut remote, &mut alice, &State::default(), "v", "bob.username").unwrap();

    let posted = posted.lock().unwrap();
    let [(path, sent)] = posted.as_slice() else {
        panic!("one rotation: {posted:?}")
    };
    assert_eq!(path, "/vaults/v/removeMember");
    assert_eq!((&sent["userId"], &sent["expectedRevision"]), (&json!("bob"), &json!(3)));
    let left: Vec<&str> = sent["entry"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|member| member["user_id"].as_str())
        .collect();
    assert_eq!(left, ["alice", "carol"]);
    assert!(
        sent["deposit"].is_object() && sent["depositWrappedPrivate"].is_string(),
        "{sent}"
    );
    assert_eq!(sent["memberWraps"].as_array().unwrap().len(), 2);
    // the item opens under the new key by the label it had
    let opened = alice.call(
        "item_open",
        json!({ "vault_id": "v", "item_id": "i", "key_version": 2, "revision": 1, "label": label,
                "wrapped_item_key": sent["itemKeys"][0]["wrapped_item_key"], "sealed_body": sealed["sealed_body"] }),
    );
    assert_eq!(opened.unwrap()["body"], json!("{}"));
}
