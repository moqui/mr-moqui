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
    rows: Vec<Value>,
}

impl VaultRest for FakeRest {
    fn send(&self, method: &str, path: &str, _body: Option<&Value>) -> Result<Value, ServerError> {
        match (method, path) {
            ("GET", "/vaults") => Ok(json!({ "vaultList": [
                { "vaultId": "v1", "vaultKindEnumId": "VkPersonal", "lockEnumId": "VlSingleSecret",
                  "secretKindEnumId": "VsPassword", "vaultName": "Home" },
                { "vaultId": "ops", "vaultKindEnumId": "VkOperational", "lockEnumId": "VlSharedKey" }
            ] })),
            ("GET", "/vaults/v1") => Ok(json!({ "vault": { "keyVersion": 1, "secretKindEnumId": "VsPassword" },
                                                "secretWrap": self.wrap })),
            ("GET", "/vaults/v1/items") => Ok(json!({ "itemList": self.rows })),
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
    FakeRest { wrap, rows }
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
    assert!(!bank.shared_key);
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
