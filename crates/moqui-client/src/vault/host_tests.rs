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

//! The host's vault session (plans/archive/Autofill-Tools.md §3.5): it reads the ciphertexts itself, keeps summaries and no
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
    /// The personal vault's header (its name), sealed by its key: the server keeps no vaultName for one.
    header: Value,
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
                  "secretKindEnumId": "VsPassword", "keyVersion": 1, "headerCipher": self.header },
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
    let header = vaults
        .call(
            ACCOUNT,
            maker,
            "header_seal",
            json!({ "vault_id": "v1", "key_version": 1, "header": json!({ "name": "Home" }).to_string() }),
        )
        .unwrap()["header_cipher"]
        .clone();
    vaults.lock_page(ACCOUNT, maker);
    FakeRest {
        wrap,
        header,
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
    // the operational vault, where the user has no reveal role, is not the host's to read
    let listed: Vec<&str> = status["vaults"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["vaultId"].as_str().unwrap())
        .collect();
    assert_eq!(listed, ["v1"]);
    assert_eq!(status["vaults"][0]["opensWith"], json!("password"));
    // its name opened from its sealed header (a personal vault has no vaultName on the server)
    assert_eq!(status["vaults"][0]["name"], json!("Home"));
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

/// An item another page (or device) made after the host read the vault is not held until the host reads it again:
/// [`Vaults::host_refresh`] reads it past the age it is given, with no secret asked, and not before.
#[test]
fn the_host_reads_its_vaults_again_past_an_age() {
    let vaults = Vaults::new(&dir("refresh"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    assert_eq!(vaults.host_items(ACCOUNT).len(), 3);
    // another page of the account opens the vault and adds a sign-in, as the server keeps it
    let other = "other";
    vaults
        .call(
            ACCOUNT,
            other,
            "vault_key_password_open",
            json!({ "vault_id": "v1", "key_version": 1, "wrap": rest.wrap, "password": PASSWORD }),
        )
        .unwrap();
    let body = json!({ "v": 1, "type": "login", "name": "Later", "fields": { "username": "ada.l", "password": "p2" },
                       "uris": ["https://later.example"] });
    let sealed = vaults
        .call(
            ACCOUNT,
            other,
            "item_seal",
            json!({ "vault_id": "v1", "item_id": "i-later", "key_version": 1, "body": body.to_string() }),
        )
        .unwrap();
    moqui_lib::sync::lock(&rest.rows).push(json!({ "vaultItemId": "i-later", "keyVersion": 1, "revision": 1,
        "wrappedItemKey": sealed["wrapped_item_key"], "bodyCipher": sealed["sealed_body"] }));
    vaults.lock_page(ACCOUNT, other);
    // fresh: not read again
    assert_eq!(vaults.host_refresh(ACCOUNT, &rest, 60_000), Ok(false));
    assert_eq!(vaults.host_items(ACCOUNT).len(), 3);
    // past its age: read again, the new sign-in held, the vault still open
    assert_eq!(vaults.host_refresh(ACCOUNT, &rest, 0), Ok(true));
    let items = vaults.host_items(ACCOUNT);
    assert_eq!(items.len(), 4);
    assert!(items.iter().any(|item| item.item_id == "i-later"));
    assert_eq!(vaults.host_status(ACCOUNT)["vaults"][0]["open"], json!(true));
    // locked: nothing to read
    vaults.lock_page(ACCOUNT, HOST_PAGE);
    assert_eq!(vaults.host_refresh(ACCOUNT, &rest, 0), Ok(false));
}

/// The fake server, with what a test wants of one moment: a lock of every session while the items are read (another
/// page or the OS locking during a refresh), the device key refused (401), or the vault no longer listed.
struct Moment<'a> {
    rest: &'a FakeRest,
    vaults: &'a Vaults,
    lock_on_items: bool,
    revoked: bool,
    unlisted: bool,
    /// While this load's items are read (a slow server), a sign-in is added and another load reads and stores the
    /// list; this one then gets the list as it was when it asked.
    newer_load: std::sync::atomic::AtomicBool,
}

impl VaultRest for Moment<'_> {
    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError> {
        if self.revoked {
            return Err(ServerError::Revoked);
        }
        if self.unlisted && (method, path) == ("GET", "/vaults") {
            return Ok(json!({ "vaultList": [] }));
        }
        if self.lock_on_items && (method, path) == ("GET", "/vaults/v1/items") {
            self.vaults.lock_all();
        }
        if (method, path) == ("GET", "/vaults/v1/items")
            && self.newer_load.swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            let before = self.rest.send(method, path, body);
            add_item(self.vaults, self.rest, "i-newer");
            self.vaults.host_load(ACCOUNT, self.rest).unwrap();
            return before;
        }
        self.rest.send(method, path, body)
    }
}

fn moment<'a>(rest: &'a FakeRest, vaults: &'a Vaults) -> Moment<'a> {
    Moment {
        rest,
        vaults,
        lock_on_items: false,
        revoked: false,
        unlisted: false,
        newer_load: std::sync::atomic::AtomicBool::new(false),
    }
}

/// A sign-in `item_id` sealed in v1 by another page of the account and kept by the server.
fn add_item(vaults: &Vaults, rest: &FakeRest, item_id: &str) {
    let other = "adder";
    vaults
        .call(
            ACCOUNT,
            other,
            "vault_key_password_open",
            json!({ "vault_id": "v1", "key_version": 1, "wrap": rest.wrap, "password": PASSWORD }),
        )
        .unwrap();
    let body = json!({ "v": 1, "type": "login", "name": item_id, "fields": { "username": "ada", "password": "p" },
                       "uris": ["https://added.example"] });
    let sealed = vaults
        .call(
            ACCOUNT,
            other,
            "item_seal",
            json!({ "vault_id": "v1", "item_id": item_id, "key_version": 1, "body": body.to_string() }),
        )
        .unwrap();
    moqui_lib::sync::lock(&rest.rows).push(json!({ "vaultItemId": item_id, "keyVersion": 1, "revision": 1,
        "wrappedItemKey": sealed["wrapped_item_key"], "bodyCipher": sealed["sealed_body"] }));
    // the adder's session goes with no lock counted: the host's loads here are not to be refused for it
    moqui_lib::sync::lock(&vaults.open).remove(&slot(ACCOUNT, other));
}

/// A refresh that waited on a slow server while a later load stored (a save, a passkey made) does not store over
/// it: the newer list, with the new sign-in, stays.
#[test]
fn an_older_load_does_not_store_over_a_newer_one() {
    let vaults = Vaults::new(&dir("refresh-newer"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let slow = moment(&rest, &vaults);
    slow.newer_load.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(vaults.host_refresh(ACCOUNT, &slow, 0), Ok(true));
    let items = vaults.host_items(ACCOUNT);
    assert_eq!(
        items.len(),
        4,
        "{:?}",
        items.iter().map(|item| item.item_id.clone()).collect::<Vec<_>>()
    );
    assert!(items.iter().any(|item| item.item_id == "i-newer"));
}

/// The sweep's wait far past its period on the monotonic clock (a paused process) locks every session at the next
/// guarded request, once: an unlock right after it stays open. A wait within the period does not lock.
#[test]
fn a_late_sweep_locks_the_sessions_once() {
    use std::sync::atomic::Ordering;
    let vaults = Vaults::new(&dir("sweep-late"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    // no sweep waiting: nothing to measure
    vaults.sweep_waiting_since.store(-1, Ordering::SeqCst);
    assert!(!vaults.lock_if_sweep_late_at(10 * 60_000));
    // a wait of 40 s: a late tick, not a pause
    vaults.sweep_waiting_since.store(1_000, Ordering::SeqCst);
    assert!(!vaults.lock_if_sweep_late_at(41_000));
    assert_eq!(vaults.host_status(ACCOUNT)["open"], json!(true));
    // a wait of five minutes: locked, and the mark gone
    assert!(vaults.lock_if_sweep_late_at(1_000 + 5 * 60_000));
    assert_eq!(vaults.host_status(ACCOUNT)["open"], json!(false));
    assert_eq!(vaults.sweep_waiting_since.load(Ordering::SeqCst), -1);
    // unlocked again at once: the next request does not lock it again
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    assert!(!vaults.lock_if_sweep_late_at(1_000 + 6 * 60_000));
    assert_eq!(vaults.host_status(ACCOUNT)["open"], json!(true));
    // the real clocks: a wait that just began is not late, whatever the wall clock says
    vaults
        .sweep_waiting_since
        .store(super::super::mono_ms(), Ordering::SeqCst);
    assert!(!vaults.lock_if_sweep_late());
}

/// A sleep found by the clocks ends no sooner than the wait's start plus the clocks' difference; a wall clock moved
/// back or one that kept pace is no sleep.
#[test]
fn a_sleep_s_end_comes_from_the_clocks() {
    use std::time::Duration;
    let start = 1_000_000;
    // the wall clock an hour on, the monotonic one 30 s: a sleep of 59.5 minutes, ended by start + that
    assert_eq!(
        super::super::sleep_ended_by(start, Some(Duration::from_secs(3_600)), Duration::from_secs(30)),
        Some(start + 3_570_000)
    );
    // no sleep: both clocks moved 30 s
    assert_eq!(
        super::super::sleep_ended_by(start, Some(Duration::from_secs(30)), Duration::from_secs(30)),
        None
    );
    // the wall clock set back: no sleep
    assert_eq!(super::super::sleep_ended_by(start, None, Duration::from_secs(30)), None);
}

/// A sleep the sweep found locks what was open through it, and not a session unlocked after the wake (in the half
/// minute before the sweep's wait ended).
#[test]
fn a_sleep_does_not_lock_a_session_opened_after_it() {
    let vaults = Vaults::new(&dir("sleep-cutoff"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let opened = moqui_lib::sync::lock(&vaults.open)[&slot(ACCOUNT, HOST_PAGE)].opened;
    // the sleep ended before the unlock: it stays
    assert!(!vaults.lock_opened_before(opened - 1_000));
    assert_eq!(vaults.host_status(ACCOUNT)["open"], json!(true));
    // a passive refresh is not an unlock: it does not move the session's opened time
    assert_eq!(vaults.host_refresh(ACCOUNT, &rest, 0), Ok(true));
    assert_eq!(
        moqui_lib::sync::lock(&vaults.open)[&slot(ACCOUNT, HOST_PAGE)].opened,
        opened
    );
    // the sleep ended after it was opened: it was open through it, and locks
    assert!(vaults.lock_opened_before(opened + 1));
    assert_eq!(vaults.host_status(ACCOUNT)["open"], json!(false));
}

/// A refresh that runs into a lock keeps nothing it read and makes no session anew: the host stays locked and
/// offers no item of the locked vault.
#[test]
fn a_refresh_that_meets_a_lock_leaves_the_session_locked() {
    let vaults = Vaults::new(&dir("refresh-lock"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let locking = Moment {
        lock_on_items: true,
        ..moment(&rest, &vaults)
    };
    assert!(vaults.host_refresh(ACCOUNT, &locking, 0).is_err());
    assert_eq!(vaults.host_status(ACCOUNT)["open"], json!(false));
    assert!(vaults.host_items(ACCOUNT).is_empty());
    assert!(!moqui_lib::sync::lock(&vaults.open).contains_key(&slot(ACCOUNT, HOST_PAGE)));
}

/// A refresh is not the person's use: the idle clock stays where it was, so it never keeps a session open.
#[test]
fn a_refresh_does_not_put_off_the_idle_lock() {
    let vaults = Vaults::new(&dir("refresh-idle"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let used = now_ms() - 5 * 60_000;
    moqui_lib::sync::lock(&vaults.open)
        .get_mut(&slot(ACCOUNT, HOST_PAGE))
        .unwrap()
        .used = used;
    assert_eq!(vaults.host_refresh(ACCOUNT, &rest, 0), Ok(true));
    assert_eq!(
        moqui_lib::sync::lock(&vaults.open)[&slot(ACCOUNT, HOST_PAGE)].used,
        used
    );
}

/// The device key refused at a refresh: every session of the account locks, nothing held is offered again.
#[test]
fn a_refresh_refused_for_the_device_key_locks_the_account() {
    let vaults = Vaults::new(&dir("refresh-revoked"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let revoked = Moment {
        revoked: true,
        ..moment(&rest, &vaults)
    };
    assert_eq!(
        vaults.host_refresh(ACCOUNT, &revoked, 0),
        Err(ServerError::Revoked.to_string())
    );
    assert_eq!(vaults.host_status(ACCOUNT)["open"], json!(false));
    assert!(vaults.host_items(ACCOUNT).is_empty());
}

/// A vault the list no longer names (the user no longer holds it) is not held, and its key is dropped.
#[test]
fn a_vault_no_longer_listed_goes_with_its_key() {
    let vaults = Vaults::new(&dir("refresh-unlisted"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let unlisted = Moment {
        unlisted: true,
        ..moment(&rest, &vaults)
    };
    assert_eq!(vaults.host_refresh(ACCOUNT, &unlisted, 0), Ok(true));
    assert!(vaults.host_items(ACCOUNT).is_empty());
    assert_eq!(vaults.host_status(ACCOUNT)["vaults"], json!([]));
    // the key is gone: an item of the vault no longer opens in the host's session
    let row = moqui_lib::sync::lock(&rest.rows)[0].clone();
    assert!(vaults
        .call(ACCOUNT, HOST_PAGE, "item_summary", item_args("v1", &row))
        .is_err());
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
        operational: false,
        revealed: false,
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

/// What a server keeps of an operational vault that Alice manages and the host's user (Bob) may reveal: its chain,
/// Bob's wrap of its key, and one login sealed with its clear columns, whose body only a reveal sends.
struct OpsRest {
    bob_made: Value,
    entry: Value,
    wrap: Value,
    bob_checks_alice: Value,
    row: Value,
    sent: std::sync::Mutex<Vec<(String, String)>>,
}

impl VaultRest for OpsRest {
    fn send(&self, method: &str, path: &str, _body: Option<&Value>) -> Result<Value, ServerError> {
        moqui_lib::sync::lock(&self.sent).push((method.to_string(), path.to_string()));
        let listed = || {
            let mut row = self.row.clone();
            row.as_object_mut().unwrap().remove("bodyCipher");
            row
        };
        match (method, path) {
            ("GET", "/personalKey/wrapped") => Ok(json!({ "personalKeyId": "pk-bob", "userId": "bob",
                "public": self.bob_made["public"], "passphraseWrap": self.bob_made["passphrase_wrap"] })),
            ("GET", "/vaults") => Ok(json!({ "vaultList": [
                { "vaultId": "ops", "vaultKindEnumId": "VkOperational", "lockEnumId": "VlSharedKey",
                  "roleEnumId": "VrReveal", "keyVersion": 1, "vaultName": "Demo" },
                { "vaultId": "ops2", "vaultKindEnumId": "VkOperational", "lockEnumId": "VlSharedKey",
                  "roleEnumId": "VrApprove", "keyVersion": 1, "vaultName": "Not to reveal" }
            ] })),
            ("GET", "/keyChecks") => Ok(json!({ "keyCheckList": [self.bob_checks_alice] })),
            ("GET", "/vaults/ops") => Ok(json!({ "vault": { "keyVersion": 1 }, "entries": [self.entry],
                "wraps": [self.wrap], "memberList": [{ "userId": "alice" }, { "userId": "bob" }] })),
            ("GET", "/vaults/ops/items") => Ok(json!({ "itemList": [listed()] })),
            ("POST", "/items/o-admin/reveal") => {
                let mut row = self.row.clone();
                row["vaultId"] = json!("ops");
                row["revealed"] = json!(true);
                Ok(row)
            }
            ("POST", "/items/o-admin/use") => Ok(json!({})),
            _ => Err(ServerError::Refused(format!("no {method} {path} here"))),
        }
    }
}

fn ops_server(vaults: &Vaults) -> OpsRest {
    let (alice, a) = ("alice-account", "alice");
    let (bob, b) = (ACCOUNT, "bob-maker");
    let make = |account: &str, page: &str, user: &str| {
        vaults
            .call(
                account,
                page,
                "personal_make",
                json!({ "personal_key_id": format!("pk-{user}"), "user_id": user, "passphrase": "pass phrase" }),
            )
            .unwrap()
    };
    let check = |account: &str, page: &str, user: &str, public: &Value| {
        let fingerprint = vaults
            .call(account, page, "fingerprint", json!({ "public": public }))
            .unwrap()["fingerprint"]
            .clone();
        vaults
            .call(
                account,
                page,
                "key_check_make",
                json!({ "checked_key_id": format!("pk-{user}"), "checked_user_id": user, "checked_public": public,
                        "fingerprint": fingerprint, "checked_at": 1 }),
            )
            .unwrap()
    };
    let alice_made = make(alice, a, "alice");
    let bob_made = make(bob, b, "bob");
    let alice_checks_bob = check(alice, a, "bob", &bob_made["public"]);
    let members = json!([
        { "user_id": "alice", "role": "manage", "key_id": "pk-alice", "public": alice_made["public"] },
        { "user_id": "bob", "role": "reveal", "key_id": "pk-bob", "public": bob_made["public"] },
    ]);
    let entry = vaults
        .call(
            alice,
            a,
            "key_version_first",
            json!({ "vault_id": "ops", "members": members, "key_checks": [alice_checks_bob] }),
        )
        .unwrap();
    vaults
        .call(
            alice,
            a,
            "vault_key_new",
            json!({ "vault_id": "ops", "key_version": 1 }),
        )
        .unwrap();
    let wrap = vaults
        .call(
            alice,
            a,
            "vault_key_wrap_member",
            json!({ "vault_id": "ops", "key_version": 1, "member_user_id": "bob", "member_key_id": "pk-bob",
                    "member_public": bob_made["public"], "key_checks": [alice_checks_bob] }),
        )
        .unwrap();
    let bob_checks_alice = check(bob, b, "alice", &alice_made["public"]);
    let label = json!({ "item_type": "login", "binding": "AppInstance:demo:admin", "name": "Demo admin" });
    let body = json!({ "v": 1, "type": "login", "name": "Demo admin",
                       "fields": { "username": "admin", "password": SECRET }, "uris": ["https://admin.demo.example"] });
    let sealed = vaults
        .call(
            alice,
            a,
            "item_seal",
            json!({ "vault_id": "ops", "item_id": "o-admin", "key_version": 1, "label": label,
                    "body": body.to_string() }),
        )
        .unwrap();
    vaults.lock_page(alice, a);
    vaults.lock_page(bob, b);
    OpsRest {
        bob_made,
        entry,
        wrap,
        bob_checks_alice,
        row: json!({ "vaultItemId": "o-admin", "keyVersion": 1, "revision": 1, "itemKeyWrapEnumId": "VwVaultKey",
                     "wrappedItemKey": sealed["wrapped_item_key"], "bodyCipher": sealed["sealed_body"],
                     "vaultItemTypeId": "login", "bindingKey": "AppInstance:demo:admin", "itemName": "Demo admin" }),
        sent: std::sync::Mutex::new(Vec::new()),
    }
}

/// AT4: an operational vault the user may reveal is listed by its items' clear columns, with no body and no match;
/// the user's pick reveals the item (recorded by the server), whose websites then decide the fill, and its value is
/// dropped again after the reveal's time. A vault the user may not reveal is not read.
#[test]
fn an_operational_item_is_listed_by_its_label_and_filled_only_after_a_reveal() {
    let vaults = Vaults::new(&dir("ops"));
    let rest = ops_server(&vaults);
    let status = vaults.host_open_personal(ACCOUNT, &rest, "pass phrase").unwrap();
    let listed: Vec<&str> = status["vaults"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["vaultId"].as_str().unwrap())
        .collect();
    assert_eq!(listed, ["ops"], "{status}");
    let item = vaults.host_item(ACCOUNT, "ops", "o-admin").unwrap();
    assert!(item.operational && !item.revealed && item.shared);
    assert_eq!((item.name.as_str(), item.item_type.as_str()), ("Demo admin", "login"));
    assert!(item.uris.is_empty());
    assert_eq!(vaults.host_search(ACCOUNT, "demo").len(), 1);
    let site = "https://admin.demo.example/login";
    assert!(
        vaults.host_matches(ACCOUNT, site, site).is_empty(),
        "no match before a reveal"
    );
    assert!(vaults.host_field(ACCOUNT, "ops", "o-admin", "password").is_err());
    assert!(
        !moqui_lib::sync::lock(&rest.sent)
            .iter()
            .any(|(_, path)| path.ends_with("/reveal")),
        "nothing revealed by listing"
    );

    let revealed = vaults.host_reveal(ACCOUNT, &rest, "ops", "o-admin").unwrap();
    assert!(revealed.revealed);
    assert_eq!(revealed.shown["username"], json!("admin"));
    let found = vaults.host_matches(ACCOUNT, site, site);
    assert_eq!(found.len(), 1);
    assert!(vaults
        .host_matches(ACCOUNT, "https://evil.example/", "https://evil.example/")
        .is_empty());
    assert_eq!(
        vaults
            .host_field(ACCOUNT, "ops", "o-admin", "password")
            .unwrap()
            .as_str(),
        SECRET
    );
    // a second use within the time reveals nothing new; the use is recorded, as for any vault others hold
    vaults.host_reveal(ACCOUNT, &rest, "ops", "o-admin").unwrap();
    assert_eq!(
        vaults.host_record_use(&rest, &found[0].0, "VeItemFill", Some(&found[0].1.uri)),
        Ok(true)
    );
    let reveals = moqui_lib::sync::lock(&rest.sent)
        .iter()
        .filter(|(_, path)| path.ends_with("/reveal"))
        .count();
    assert_eq!(reveals, 1);
    // never changed from here
    assert!(vaults
        .host_add_uri(ACCOUNT, &rest, "ops", "o-admin", "https://other.example")
        .is_err());
    assert!(vaults.host_reveal(ACCOUNT, &rest, "ops2", "o-admin").is_err());

    // past the reveal's time the body is dropped: back to the label, no match, no value
    vaults.expire_reveals_at(ACCOUNT, super::super::now_ms() + REVEAL_FOR_MS + 1);
    let item = vaults.host_item(ACCOUNT, "ops", "o-admin").unwrap();
    assert!(!item.revealed && item.uris.is_empty());
    assert!(vaults.host_field(ACCOUNT, "ops", "o-admin", "password").is_err());
}

/// §3.12: an Android app's request: a known browser's site gets that site's sign-in; an app gets the item it was
/// added to with its package and signature, and nothing by a site it claims.
#[test]
fn an_app_s_request_matches_by_a_browser_s_site_or_the_app_itself() {
    const CHROME: &str =
        "F0:FD:6C:5B:41:0F:25:CB:25:C3:B5:33:46:C8:97:2F:AE:30:F8:EE:74:11:DF:91:04:80:AD:6B:2D:60:DB:83";
    const SHOP_APP: &str = "aa11bb22cc33dd44ee55ff6600112233445566778899aabbccddeeff00112233";
    let vaults = Vaults::new(&dir("app"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let ids = |found: Vec<(HostItem, moqui_vault::fill::Candidate)>| -> Vec<String> {
        found.into_iter().map(|(item, _)| item.item_id).collect()
    };
    let chrome = vec![CHROME.to_string()];
    assert_eq!(
        ids(vaults.host_app_matches(ACCOUNT, "com.android.chrome", &chrome, Some("login.bank.example"), None)),
        ["i-bank"]
    );
    let shop = vec![SHOP_APP.to_string()];
    assert!(vaults
        .host_app_matches(ACCOUNT, "com.shop.app", &shop, Some("bank.example"), None)
        .is_empty());
    let uri = moqui_vault::fill::app::app_uri("com.shop.app", SHOP_APP).unwrap();
    vaults.host_add_uri(ACCOUNT, &rest, "v1", "i-shop", &uri).unwrap();
    assert_eq!(
        ids(vaults.host_app_matches(ACCOUNT, "com.shop.app", &shop, Some("bank.example"), None)),
        ["i-shop"]
    );
    assert!(
        vaults
            .host_app_matches(ACCOUNT, "com.shop.app", &chrome, None, None)
            .is_empty(),
        "another signer of the package"
    );
}

/// §3.13: a passkey made for a site is kept as an item of the vault, found again by its site and its credential id,
/// and signs for that site only; its key is in no summary.
#[test]
fn a_passkey_is_made_found_by_its_site_and_signs_for_it_alone() {
    let vaults = Vaults::new(&dir("passkey"));
    let rest = server(&vaults);
    vaults.host_open_vault(ACCOUNT, &rest, "v1", PASSWORD).unwrap();
    let user = PasskeyUser {
        handle: "dXNlci0x".to_string(),
        name: "ada".to_string(),
        display_name: "Ada".to_string(),
    };
    let made = vaults
        .host_passkey_create(ACCOUNT, &rest, "v1", "example.com", &user, true, None)
        .unwrap();
    assert!(made.get("sealed_body").is_none() && made.get("wrapped_item_key").is_none());
    let credential = made["credential_id"].as_str().unwrap().to_string();
    let found = vaults.host_passkeys(ACCOUNT, "example.com", &[]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].item_type, "passkey");
    assert!(found[0].shown.get("privateKey").is_none());
    assert_eq!(
        vaults
            .host_passkeys(ACCOUNT, "example.com", std::slice::from_ref(&credential))
            .len(),
        1
    );
    assert!(vaults
        .host_passkeys(ACCOUNT, "example.com", &["other".to_string()])
        .is_empty());
    assert!(vaults.host_passkeys(ACCOUNT, "evil.com", &[]).is_empty());
    let item_id = made["itemId"].as_str().unwrap();
    let hash = "11".repeat(32);
    let signed = vaults
        .host_passkey_assert(ACCOUNT, &rest, "v1", item_id, "example.com", &hash, true)
        .unwrap();
    assert_eq!(signed["credential_id"], json!(credential));
    // the user verified only as the caller says (the flags byte after the rp id's hash)
    let flags = |answer: &Value| {
        moqui_vault::passkey::from_base64url(answer["authenticator_data"].as_str().unwrap()).unwrap()[32]
    };
    assert_ne!(flags(&signed) & moqui_vault::passkey::FLAG_UV, 0);
    let unverified = vaults
        .host_passkey_assert(ACCOUNT, &rest, "v1", item_id, "example.com", &hash, false)
        .unwrap();
    assert_eq!(flags(&unverified) & moqui_vault::passkey::FLAG_UV, 0);
    assert_ne!(flags(&unverified) & moqui_vault::passkey::FLAG_UP, 0);
    assert_eq!(signed["user_handle"], json!("dXNlci0x"));
    assert!(vaults
        .host_passkey_assert(ACCOUNT, &rest, "v1", item_id, "evil.com", &hash, true)
        .is_err());
    assert!(vaults
        .host_passkey_create(ACCOUNT, &rest, "nope", "example.com", &user, true, None)
        .is_err());
}
