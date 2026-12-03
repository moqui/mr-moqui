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

//! The host's vault session (plans/Autofill-Tools.md §3.5): it reads the ciphertexts itself, keeps summaries and no
//! secret, opens one item's field when asked, finds sign-ins by site, and locks as a page's session does.

use std::path::PathBuf;

use serde_json::{json, Value};

use super::*;
use crate::vault::server::ServerError;

const ACCOUNT: &str = "example.com-0123456789ab";
const PASSWORD: &str = "a long vault password";
const SECRET: &str = "hunter2-but-longer";
const SEED: &str = "otpauth://totp/Bank:ada?secret=JBSWY3DPEHPK3PXP&issuer=Bank";

/// What a server keeps of one single-secret vault: its password wrap and its items' ciphertexts.
struct FakeRest {
    wrap: Value,
    rows: std::sync::Mutex<Vec<Value>>,
}

impl VaultRest for FakeRest {
    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError> {
        // a new item, as the server makes it
        if (method, path) == ("POST", "/vaults/v1/items") {
            let given = body.cloned().unwrap_or(Value::Null);
            moqui_lib::sync::lock(&self.rows).push(
                json!({ "vaultItemId": given["vaultItemId"], "keyVersion": given["keyVersion"],
                "revision": 1, "wrappedItemKey": given["wrappedItemKey"], "bodyCipher": given["bodyCipher"] }),
            );
            return Ok(json!({}));
        }
        // a new revision of an item, refused when it was not made from the one kept
        if let ("PUT", Some(id)) = (method, path.strip_prefix("/items/")) {
            let given = body.cloned().unwrap_or(Value::Null);
            let mut rows = moqui_lib::sync::lock(&self.rows);
            let row = rows
                .iter_mut()
                .find(|row| row["vaultItemId"] == json!(id))
                .ok_or(ServerError::Refused("no item".into()))?;
            if row["revision"] != given["expectedRevision"] {
                return Err(ServerError::Refused("a newer revision is kept".into()));
            }
            row["revision"] = json!(row["revision"].as_i64().unwrap_or(0) + 1);
            row["wrappedItemKey"] = given["wrappedItemKey"].clone();
            row["bodyCipher"] = given["bodyCipher"].clone();
            return Ok(json!({}));
        }
        match (method, path) {
            ("GET", "/vaults") => Ok(json!({ "vaultList": [
                { "vaultId": "v1", "vaultKindEnumId": "VkPersonal", "lockEnumId": "VlSingleSecret",
                  "secretKindEnumId": "VsPassword", "vaultName": "Home" },
                { "vaultId": "ops", "vaultKindEnumId": "VkOperational", "lockEnumId": "VlSharedKey" }
            ] })),
            ("GET", "/vaults/v1") => Ok(json!({ "vault": { "keyVersion": 1, "secretKindEnumId": "VsPassword" },
                                                "secretWrap": self.wrap })),
            ("GET", "/vaults/v1/items") => Ok(json!({ "itemList": *moqui_lib::sync::lock(&self.rows) })),
            _ => Err(ServerError::Refused(format!("no {method} {path} here"))),
        }
    }
}

fn dir(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("moqui-client-host-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    base
}

/// A vault made by another page of the account (a maker session), its key wrapped by the password and two items
/// sealed in it, as the server would keep them.
fn server(vaults: &Vaults) -> FakeRest {
    let maker = "maker";
    vaults
        .call(
            ACCOUNT,
            maker,
            "vault_key_new",
            json!({ "vault_id": "v1", "key_version": 1 }),
        )
        .unwrap();
    let wrap = vaults
        .call(
            ACCOUNT,
            maker,
            "vault_key_password_wrap",
            json!({ "vault_id": "v1", "key_version": 1, "password": PASSWORD }),
        )
        .unwrap();
    let bodies = [
        (
            "i-bank",
            json!({ "v": 1, "type": "login", "name": "Bank of Example",
                           "fields": { "username": "ada", "password": SECRET, "totp": SEED },
                           "uris": ["https://bank.example", { "uri": "https://old-bank.example", "match": "never" }] }),
        ),
        (
            "i-shop",
            json!({ "v": 1, "type": "login", "name": "Shop", "fields": { "username": "ada.s", "password": "p" },
                           "uris": [{ "uri": "https://shop.example/account/", "match": "prefix" }] }),
        ),
        (
            "i-card",
            json!({ "v": 1, "type": "contact", "name": "Ada", "fields": { "fullName": "Ada Lovelace" } }),
        ),
    ];
    let rows = bodies
        .iter()
        .map(|(id, body)| {
            let sealed = vaults
                .call(
                    ACCOUNT,
                    maker,
                    "item_seal",
                    json!({ "vault_id": "v1", "item_id": id, "key_version": 1, "body": body.to_string() }),
                )
                .unwrap();
            json!({ "vaultItemId": id, "keyVersion": 1, "revision": 1, "wrappedItemKey": sealed["wrapped_item_key"],
                    "bodyCipher": sealed["sealed_body"] })
        })
        .collect();
    vaults.lock_page(ACCOUNT, maker);
    FakeRest {
        wrap,
        rows: std::sync::Mutex::new(rows),
    }
}

#[test]
fn the_host_opens_a_vault_reads_its_items_and_keeps_no_secret() {
    let vaults = Vaults::new(&dir("open"));
    let rest = server(&vaults);
    let before = vaults.host_status(ACCOUNT);
    assert_eq!(before["open"], json!(false));
    assert!(vaults.host_items(ACCOUNT).is_empty());
    assert!(vaults
        .host_open_vault(ACCOUNT, &rest, "v1", "not the password")
        .is_err());
    let status = vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    assert_eq!(status["open"], json!(true));
    assert_eq!(status["items"], json!(3));
    // the operational vault is not the host's to read
    let listed: Vec<&str> = status["vaults"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["vaultId"].as_str().unwrap())
        .collect();
    assert_eq!(listed, ["v1"]);
    assert_eq!(status["vaults"][0]["opensWith"], json!("password"));
    let items = vaults.host_items(ACCOUNT);
    let all = serde_json::to_string(&items.iter().map(HostItem::to_json).collect::<Vec<_>>()).unwrap();
    assert!(!all.contains(SECRET) && !all.contains("JBSWY3DPEHPK3PXP"), "{all}");
    let bank = items.iter().find(|item| item.item_id == "i-bank").unwrap();
    assert_eq!(bank.shown["username"], json!("ada"));
    assert!(bank.has_code);
    assert!(!bank.shared);
    assert_eq!(bank.uris[1].mode, moqui_vault::fill::Match::Never);
    // one field opened when it is asked for
    assert_eq!(
        vaults.host_field(ACCOUNT, "v1", "i-bank", "password").unwrap().as_str(),
        SECRET
    );
    assert!(vaults.host_field(ACCOUNT, "v1", "i-bank", "pin").is_err());
    let code = vaults.host_code(ACCOUNT, "v1", "i-bank").unwrap();
    assert_eq!(code["code"].as_str().map(str::len), Some(6));
    assert_eq!(vaults.host_search(ACCOUNT, "LOVELACE").len(), 1);
    assert_eq!(vaults.host_search(ACCOUNT, "shop.example").len(), 1);
}

#[test]
fn sign_ins_are_found_by_the_frame_s_site() {
    let vaults = Vaults::new(&dir("match"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let names = |top: &str, frame: &str| -> Vec<String> {
        vaults
            .host_matches(ACCOUNT, top, frame)
            .into_iter()
            .map(|(item, candidate)| format!("{}@{}", item.item_id, candidate.uri))
            .collect()
    };
    assert_eq!(
        names("https://login.bank.example/", "https://login.bank.example/"),
        ["i-bank@https://bank.example"]
    );
    assert!(names("https://old-bank.example/", "https://old-bank.example/").is_empty());
    assert!(names("https://bank.example.evil.net/", "https://bank.example.evil.net/").is_empty());
    assert!(names("https://evil.net/", "https://bank.example/").is_empty());
    assert_eq!(
        names(
            "https://shop.example/account/login",
            "https://shop.example/account/login"
        ),
        ["i-shop@https://shop.example/account/"]
    );
    assert!(names("https://shop.example/cart", "https://shop.example/cart").is_empty());
}

/// The host's session is a page's in the locking: a lock of the account, of all, or of its label drops the keys and
/// the summaries together.
#[test]
fn the_host_s_session_locks_with_the_others() {
    let vaults = Vaults::new(&dir("lock"));
    let rest = server(&vaults);
    for lock in ["all", "account", "label"] {
        vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
        assert_eq!(vaults.host_items(ACCOUNT).len(), 3);
        match lock {
            "all" => vaults.lock_all(),
            "account" => vaults.lock(ACCOUNT),
            _ => vaults.lock_label(HOST_PAGE),
        }
        assert!(vaults.host_items(ACCOUNT).is_empty(), "{lock}");
        assert_eq!(vaults.host_status(ACCOUNT)["open"], json!(false), "{lock}");
        assert!(
            vaults.host_field(ACCOUNT, "v1", "i-bank", "password").is_err(),
            "{lock}"
        );
    }
}

#[test]
fn the_idle_time_locks_it_but_codes_do_not_keep_it_open() {
    let vaults = Vaults::new(&dir("idle"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let opened = super::super::now_ms();
    vaults.host_code(ACCOUNT, "v1", "i-bank").unwrap();
    vaults.sweep_at(opened + (DEFAULT_IDLE_MINUTES + 1) * 60_000);
    assert!(vaults.host_items(ACCOUNT).is_empty());
}

#[test]
fn an_answer_made_by_hand_reads_as_the_server_s() {
    assert_eq!(answer(200, "{\"a\":1}").unwrap(), json!({ "a": 1 }));
    assert_eq!(answer(401, ""), Err(ServerError::Revoked));
    assert_eq!(
        answer(403, "{\"errors\":\"No\"}"),
        Err(ServerError::Refused("No".to_string()))
    );
    assert_eq!(answer(500, "oops"), Err(ServerError::Refused("HTTP 500".to_string())));
}

/// A server that keeps what it was sent.
#[derive(Default)]
struct Recording(std::sync::Mutex<Vec<(String, String, Value)>>);

impl VaultRest for Recording {
    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError> {
        moqui_lib::sync::lock(&self.0).push((
            method.to_string(),
            path.to_string(),
            body.cloned().unwrap_or(Value::Null),
        ));
        Ok(json!({}))
    }
}

/// §3.4 and D8: a fill of an item of a vault others hold is sent with the item's own URI; one of a vault the user
/// holds alone sends nothing.
#[test]
fn a_use_is_sent_only_for_a_vault_others_hold() {
    let vaults = Vaults::new(&dir("use"));
    let server = Recording::default();
    let mut item = HostItem {
        vault_id: "v1".to_string(),
        item_id: "i/1".to_string(),
        item_type: "login".to_string(),
        name: "Bank".to_string(),
        uris: Vec::new(),
        shown: json!({}),
        has_code: false,
        shared: false,
    };
    assert_eq!(
        vaults.host_record_use(&server, &item, "VeItemFill", Some("https://bank.example")),
        Ok(false)
    );
    assert!(moqui_lib::sync::lock(&server.0).is_empty());
    item.shared = true;
    assert_eq!(
        vaults.host_record_use(&server, &item, "VeItemFill", Some("https://bank.example")),
        Ok(true)
    );
    let sent = moqui_lib::sync::lock(&server.0).clone();
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].0.as_str(), sent[0].1.as_str()), ("POST", "/items/i%2F1/use"));
    assert_eq!(
        sent[0].2,
        json!({ "useEnumId": "VeItemFill", "uri": "https://bank.example" })
    );
}

/// §3.4: no one-time fill where nothing matches; the user adds the site to the item, a new revision on the server,
/// and then it matches. An http site is added with the origin mode, the only one that fills there.
#[test]
fn a_site_added_to_an_item_is_a_new_revision_that_then_matches() {
    let vaults = Vaults::new(&dir("addsite"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    assert!(vaults
        .host_matches(ACCOUNT, "https://shop.example/", "https://shop.example/")
        .is_empty());
    vaults
        .host_add_uri(ACCOUNT, &rest, "v1", "i-shop", "https://shop.example")
        .unwrap();
    let found = vaults.host_matches(ACCOUNT, "https://shop.example/", "https://shop.example/");
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].0.item_id.as_str(), found[0].1.uri.as_str()),
        ("i-shop", "https://shop.example")
    );
    let revision = moqui_lib::sync::lock(&rest.rows)
        .iter()
        .find(|row| row["vaultItemId"] == json!("i-shop"))
        .map(|row| row["revision"].clone())
        .unwrap();
    assert_eq!(revision, json!(2));
    // the other fields are kept
    assert_eq!(
        vaults.host_field(ACCOUNT, "v1", "i-shop", "password").unwrap().as_str(),
        "p"
    );
    // an http device on the network: its origin
    vaults
        .host_add_uri(ACCOUNT, &rest, "v1", "i-shop", "http://192.168.1.1:8080")
        .unwrap();
    let router = vaults.host_matches(ACCOUNT, "http://192.168.1.1:8080/", "http://192.168.1.1:8080/");
    assert_eq!(router.len(), 1);
    assert!(router[0].1.insecure);
    let item = vaults.host_item(ACCOUNT, "v1", "i-shop").unwrap();
    assert_eq!(item.uris.last().unwrap().mode, moqui_vault::fill::Match::Origin);
}

/// §3.6: a generated password is long, has each class, and differs each time; a form's sign-in is saved as a new
/// item of an open vault, which then matches its site; a password changed is a new revision.
#[test]
fn a_sign_in_is_saved_from_a_form_and_its_password_changed() {
    for _ in 0..50 {
        let password = generate_password(20);
        assert_eq!(password.chars().count(), 20);
        for class in super::PASSWORD_CLASSES {
            assert!(password.chars().any(|c| class.contains(c)), "{}", password.as_str());
        }
        assert!(password.chars().all(|c| super::PASSWORD_CLASSES.concat().contains(c)));
    }
    assert_eq!(generate_password(4).chars().count(), 16, "at least 16");
    assert_ne!(generate_password(20).as_str(), generate_password(20).as_str());

    let vaults = Vaults::new(&dir("save"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let sign_in = NewLogin {
        name: "forum.example".to_string(),
        username: "ada".to_string(),
        password: generate_password(20),
        origin: "https://forum.example".to_string(),
    };
    let made = vaults.host_new_login(ACCOUNT, &rest, "v1", &sign_in).unwrap();
    let item_id = made["itemId"].as_str().unwrap().to_string();
    assert!(item_id.starts_with("i-") && item_id.len() == 26, "{item_id}");
    let found = vaults.host_matches(ACCOUNT, "https://forum.example/login", "https://forum.example/login");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0.item_id, item_id);
    assert_eq!(
        vaults.host_field(ACCOUNT, "v1", &item_id, "password").unwrap().as_str(),
        sign_in.password.as_str()
    );
    assert!(
        vaults.host_new_login(ACCOUNT, &rest, "nope", &sign_in).is_err(),
        "a vault not open here"
    );

    vaults
        .host_set_password(ACCOUNT, &rest, "v1", &item_id, "a new one")
        .unwrap();
    assert_eq!(
        vaults.host_field(ACCOUNT, "v1", &item_id, "password").unwrap().as_str(),
        "a new one"
    );
    assert_eq!(
        vaults.host_item(ACCOUNT, "v1", &item_id).unwrap().shown["username"],
        json!("ada")
    );
}
