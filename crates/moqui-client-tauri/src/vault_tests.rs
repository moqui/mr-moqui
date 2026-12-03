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

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use moqui_client::keys::FileKeyStore;
use moqui_client::vault::memory::{Key32, StoreMemoryKeys, KIND_OS};
use moqui_client::vault::server::{MemoryServer, Registered, ServerError};
use serde_json::{json, Value};
use tauri::http::{HeaderMap, HeaderValue};

use super::{duration_text, is_vault_screen, note_request, MemoryAsk, MemoryCall};
use crate::tests::{fixture, Fixture};

fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (name, value) in pairs {
        map.insert(*name, HeaderValue::from_static(value));
    }
    map
}

#[test]
fn only_the_vault_screens_are_vault_screens() {
    for path in [
        "/qapps/boss/Commons/Vault",
        "/qapps/boss/Commons/Vault/Item",
        "/qapps/boss/Commons/Settings/VaultKey",
        "/qapps/boss/Admin/Security/RecoveryKeys",
        "/qapps/system/Vaults/Lease",
        "/apps/system/Vaults",
    ] {
        assert!(is_vault_screen(path), "{path}");
    }
    for path in [
        "/qapps/boss/Commons/Calendar",
        "/qapps/boss/Commons/VaultNotes",
        "/Vault",
        "/rest/s1/vault/vaults",
        "/qapps/boss/Commons/Calendar/../Vault",
        "/qapps/boss/Commons/%56ault",
    ] {
        assert!(!is_vault_screen(path), "{path}");
    }
}

/// V5 review: a page may call the vault only while its document is a vault screen's and it has loaded no other screen
/// or frame since; a new document, or leaving the vault screens, locks its session.
#[test]
fn a_page_may_call_the_vault_only_from_a_vault_screens_document() {
    let Fixture { state, dir, .. } = fixture("vault-pages", false);
    let allowed = |label: &str| moqui_lib::sync::lock(&state.vault_pages).get(label).copied() == Some(true);
    let document = headers(&[("sec-fetch-dest", "document")]);
    let screen = headers(&[
        ("sec-fetch-dest", "empty"),
        ("accept", "text/html,application/javascript,*/*"),
    ]);
    let frame = headers(&[("sec-fetch-dest", "iframe")]);
    let data = headers(&[("sec-fetch-dest", "empty"), ("accept", "application/json")]);

    note_request(&state, "remote-1", "/qapps/boss/Commons/Calendar", &document);
    assert!(!allowed("remote-1"));
    note_request(&state, "remote-1", "/qapps/boss/Commons/Vault", &document);
    assert!(allowed("remote-1"));
    // its own data and its own sub-screens leave it allowed
    note_request(&state, "remote-1", "/rest/s1/vault/vaults", &data);
    note_request(&state, "remote-1", "/qapps/boss/Commons/Vault/Item", &screen);
    assert!(allowed("remote-1"));
    // another screen loaded into the page, or a frame of one, ends it until a new vault document
    note_request(&state, "remote-1", "/qapps/boss/Commons/Calendar", &screen);
    assert!(!allowed("remote-1"));
    note_request(&state, "remote-1", "/qapps/boss/Commons/Vault/Item", &screen);
    assert!(!allowed("remote-1"), "coming back by a screen load does not restore it");
    note_request(&state, "remote-1", "/qapps/boss/Commons/Vault", &document);
    assert!(allowed("remote-1"));
    note_request(&state, "remote-1", "/qapps/boss/Commons/Wiki", &frame);
    assert!(!allowed("remote-1"));
    // each page its own
    note_request(&state, "remote-2", "/qapps/system/Vaults/Lease", &document);
    assert!(allowed("remote-2"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server's live memories and their secrets.
#[derive(Default)]
struct FakeServer {
    live: RefCell<BTreeMap<String, [u8; 32]>>,
}

impl MemoryServer for FakeServer {
    fn register(&self, memory_id: &str, _key: &str, _device: &str, minutes: u32) -> Result<Registered, ServerError> {
        let secret = [7_u8; 32];
        self.live.borrow_mut().insert(memory_id.to_string(), secret);
        Ok(Registered {
            until: moqui_client::vault::now_ms() + i64::from(minutes) * 60_000,
            secret: Key32::from_bytes(secret),
        })
    }

    fn check(&self, memory_id: &str) -> Result<Option<Key32>, ServerError> {
        Ok(self.live.borrow().get(memory_id).map(|bytes| Key32::from_bytes(*bytes)))
    }

    fn forget(&self, memory_id: &str) -> Result<(), ServerError> {
        self.live.borrow_mut().remove(memory_id);
        Ok(())
    }
}

/// V5 review: a server page's script can call `vault_memory` with any argument (the bridge's `gesture` flag was one it
/// could forge, and the command no longer takes one), so remembering the vault key on the device and opening it from
/// there go on only once the person says so in the app's own dialog: declined, nothing is registered, kept or opened;
/// confirmed, they proceed. A call with nothing to ask about asks nothing, and a page that left the vault screens while
/// the dialog showed gets nothing.
#[test]
fn remembering_and_opening_the_key_from_the_device_need_the_persons_answer_in_the_apps_dialog() {
    let Fixture {
        state,
        dir,
        account,
        host,
    } = fixture("vault-memory-confirm", true);
    let page = "remote-1";
    let vault = state.core.vault();
    vault.set_memory_keys(Box::new(StoreMemoryKeys::new(
        Box::new(FileKeyStore::new(&dir.join("memory-keys"))),
        KIND_OS,
    )));
    let server = FakeServer::default();
    let answer = |yes: bool| *moqui_lib::sync::lock(&host.vault_answer) = yes;
    let asked = || std::mem::take(&mut *moqui_lib::sync::lock(&host.vault_asked));
    let still = || true;
    let call = MemoryCall {
        core: &state.core,
        shell: state.shell.as_ref(),
        asking: &state.vault_asking,
        account: &account,
        page,
        still: &still,
    };

    // no key open: refused with no dialog
    let refused = call.remember(10, "a test", &server).unwrap_err();
    assert!(refused.contains("Open your vault key first"), "{refused}");
    assert!(asked().is_empty());

    vault
        .call(
            &account,
            page,
            "personal_make",
            json!({ "personal_key_id": "pk-john", "user_id": "EX_JOHN_DOE", "passphrase": "pass phrase" }),
        )
        .unwrap();
    assert!(vault.is_open(&account, page));

    // declined: nothing registered or kept
    answer(false);
    let refused = call.remember(10, "a test", &server).unwrap_err();
    assert!(refused.contains("not confirmed"), "{refused}");
    assert_eq!(asked(), vec![MemoryAsk::Remember { minutes: 10 }]);
    assert!(server.live.borrow().is_empty());
    let until = vault.memory_state_at(&account, page, moqui_client::vault::now_ms())["until"].clone();
    assert_eq!(until, Value::Null);

    // confirmed: remembered
    answer(true);
    let remembered = call.remember(10, "a test", &server).unwrap();
    assert!(remembered["until"].is_i64(), "{remembered}");
    assert_eq!(asked(), vec![MemoryAsk::Remember { minutes: 10 }]);
    assert_eq!(server.live.borrow().len(), 1);

    // the page locks; declined, the key stays shut
    vault.lock(&account);
    answer(false);
    let refused = call.restore(true, &server).unwrap_err();
    assert!(refused.contains("not confirmed"), "{refused}");
    assert_eq!(asked(), vec![MemoryAsk::Restore]);
    assert!(!vault.is_open(&account, page));

    // confirmed, but the page left the vault screens while the dialog showed: nothing opens
    answer(true);
    let gone = || false;
    let left = MemoryCall { still: &gone, ..call };
    assert!(left.restore(true, &server).is_err());
    assert!(!vault.is_open(&account, page));

    // another of the vault's dialogs showing: refused with no second dialog
    asked();
    state.vault_asking.store(true, Ordering::SeqCst);
    assert!(call.restore(true, &server).is_err());
    assert!(asked().is_empty());
    state.vault_asking.store(false, Ordering::SeqCst);

    // confirmed: opened
    let opened = call.restore(true, &server).unwrap();
    assert_eq!(opened["opened"], json!(true), "{opened}");
    assert_eq!(asked(), vec![MemoryAsk::Restore]);
    assert!(vault.is_open(&account, page));

    // nothing kept: nothing to open, and nothing asked
    vault.lock(&account);
    vault.forget(&account);
    assert_eq!(call.restore(true, &server).unwrap()["reason"], json!("none"));
    assert!(asked().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A host that cannot ask the person (the trait's default) answers no: device memory is refused there.
#[test]
fn a_host_with_no_dialog_refuses_device_memory() {
    struct NoDialog;
    impl crate::ShellHost for NoDialog {
        fn show_shell(&self, _url: &tauri::Url) {}
        fn close_remotes(&self, _account: Option<&str>) {}
        fn open_remote(&self, _path: &str) -> Result<(), String> {
            Ok(())
        }
        fn open_external(&self, _url: &tauri::Url) {}
        fn device_name(&self) -> String {
            String::new()
        }
        fn sso_redirect(&self) -> &'static str {
            moqui_client::sso::DESKTOP_REDIRECT
        }
    }
    let Fixture {
        state, dir, account, ..
    } = fixture("vault-memory-no-dialog", true);
    let asking = AtomicBool::new(false);
    let still = || true;
    let call = MemoryCall {
        core: &state.core,
        shell: &NoDialog,
        asking: &asking,
        account: &account,
        page: "remote-1",
        still: &still,
    };
    assert!(call.confirm(MemoryAsk::Restore).is_err());
    assert!(call.confirm(MemoryAsk::Remember { minutes: 5 }).is_err());
    assert!(!asking.load(Ordering::SeqCst), "the dialog's turn is given back");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_dialog_says_the_time_in_hours_and_minutes() {
    assert_eq!(duration_text(1), "1 minute");
    assert_eq!(duration_text(15), "15 minutes");
    assert_eq!(duration_text(60), "1 hour");
    assert_eq!(duration_text(480), "8 hours");
    assert_eq!(duration_text(90), "1 hour 30 minutes");
    assert_eq!(duration_text(121), "2 hours 1 minute");
    assert_eq!(MemoryAsk::Remember { minutes: 90 }.action(), "remember");
    assert_eq!(MemoryAsk::Restore.minutes(), 0);
}
