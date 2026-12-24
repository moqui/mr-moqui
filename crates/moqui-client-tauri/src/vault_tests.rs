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

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Barrier, Mutex};
use std::time::{Duration, Instant};

use moqui_client::keys::FileKeyStore;
use moqui_client::vault::memory::{Key32, KeyError, MemoryKeys, StoreMemoryKeys, KIND_DEVICE_LOCK, KIND_OS};
use moqui_client::vault::server::{MemoryServer, Registered, ServerError};
use serde_json::{json, Value};
use tauri::http::{HeaderMap, HeaderValue};

use crate::scheme::MAIN_FRAME_HEADER;

use super::{
    account_text, duration_text, is_vault_screen, note_request, MemoryAsk, MemoryAsking, MemoryCall, DECLINE_PAUSE,
    NOT_CONFIRMED_ON_DEVICE,
};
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

/// What a browser asks a page for with, a window's and a frame's alike.
const DOCUMENT_ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

/// V5 review: a page may call the vault only while its document is a vault screen's and it has loaded no other screen
/// or frame since; a new document, or leaving the vault screens, locks its session.
#[test]
fn a_page_may_call_the_vault_only_from_a_vault_screens_document() {
    let Fixture { state, dir, .. } = fixture("vault-pages", false);
    let allowed = |label: &str| {
        moqui_lib::sync::lock(&state.vault_pages)
            .get(label)
            .is_some_and(Option::is_some)
    };
    let document = headers(&[(MAIN_FRAME_HEADER, "1"), ("accept", DOCUMENT_ACCEPT)]);
    let screen = headers(&[
        ("sec-fetch-dest", "empty"),
        ("accept", "text/html,application/javascript,*/*"),
    ]);
    let frame = headers(&[("accept", DOCUMENT_ACCEPT)]);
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
    // the right is the window's own document's to give: a vault screen shown in a frame of another page leaves that as
    // it is
    note_request(&state, "remote-3", "/qapps/boss/Commons/Calendar", &document);
    note_request(&state, "remote-3", "/qapps/boss/Commons/Vault", &frame);
    assert!(!allowed("remote-3"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A vault screen's page as WebrootVue loads it (a desktop run, 2026-12-03): the document, the header's components
/// (`/ssstatic/lib/*.qvue`, on every page), then each screen down its path by its component file, the app's root first
/// (`/apps/Commons.qvt`, `/apps/Commons/Vault.qvue`). Those are the vault page's own and leave it allowed; a screen
/// beside it, or a frame of an ancestor, still ends it.
#[test]
fn a_vault_screens_own_screen_loads_leave_it_allowed() {
    let Fixture { state, dir, .. } = fixture("vault-own-loads", false);
    let allowed = |label: &str| {
        moqui_lib::sync::lock(&state.vault_pages)
            .get(label)
            .is_some_and(Option::is_some)
    };
    let document = headers(&[(MAIN_FRAME_HEADER, "1"), ("accept", DOCUMENT_ACCEPT)]);
    let screen = headers(&[
        ("sec-fetch-dest", "empty"),
        ("accept", "text/html,application/javascript,*/*"),
    ]);
    let frame = headers(&[("accept", DOCUMENT_ACCEPT)]);

    assert!(is_vault_screen("/apps/Commons/Vault.qvue"));
    assert!(is_vault_screen("/apps/Commons/Settings/VaultKey.qvt"));
    assert!(!is_vault_screen("/apps/Commons.qvt"));
    assert!(!is_vault_screen("/apps/Commons/VaultNotes.qvue"));

    note_request(&state, "remote-1", "/qapps/Commons/Vault", &document);
    note_request(&state, "remote-1", "/ssstatic/lib/QuickSearch.qvue", &screen);
    note_request(&state, "remote-1", "/ssstatic/lib/MyAccountNav.qvue", &screen);
    note_request(&state, "remote-1", "/apps/Commons.qvt", &screen);
    note_request(&state, "remote-1", "/apps/Commons/Vault.qvue", &screen);
    note_request(&state, "remote-1", "/ssstatic/lib/ActiveOrgNav.qvue", &screen);
    assert!(
        allowed("remote-1"),
        "the header's components, the app's root and the vault's own component"
    );
    note_request(&state, "remote-1", "/apps/Commons/Vault/Item.qvue", &screen);
    assert!(allowed("remote-1"));
    // a screen beside the vault's ends it, and an ancestor's load does not bring it back
    note_request(&state, "remote-1", "/apps/Commons/Calendar.qvue", &screen);
    assert!(!allowed("remote-1"));
    note_request(&state, "remote-1", "/apps/Commons.qvt", &screen);
    assert!(!allowed("remote-1"));
    // an ancestor in a frame is another document
    note_request(&state, "remote-2", "/qapps/Commons/Vault", &document);
    note_request(&state, "remote-2", "/apps/Commons", &frame);
    assert!(!allowed("remote-2"));
    note_request(&state, "remote-4", "/qapps/Commons/Vault", &document);
    note_request(&state, "remote-4", "/ssstatic/lib/QuickSearch.qvue", &frame);
    assert!(!allowed("remote-4"), "any frame that is not a vault screen");
    // an ancestor of another vault page's path is not this page's
    note_request(&state, "remote-3", "/qapps/Commons/Settings/VaultKey", &document);
    note_request(&state, "remote-3", "/apps/Commons.qvt", &screen);
    note_request(&state, "remote-3", "/apps/Commons/Settings.qvt", &screen);
    assert!(allowed("remote-3"));
    note_request(&state, "remote-3", "/apps/Commons/Vault.qvue", &screen);
    assert!(allowed("remote-3"), "another vault screen loaded in");
    note_request(&state, "remote-3", "/apps/Admin.qvt", &screen);
    assert!(!allowed("remote-3"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server's live memories and their secrets; with a `gate`, a register waits at it twice (it has started, then it
/// may go on), as a slow round trip would.
#[derive(Default)]
struct FakeServer {
    live: Mutex<BTreeMap<String, [u8; 32]>>,
    gate: Option<Barrier>,
}

impl MemoryServer for FakeServer {
    fn register(&self, memory_id: &str, _key: &str, _device: &str, minutes: u32) -> Result<Registered, ServerError> {
        if let Some(gate) = &self.gate {
            gate.wait();
            gate.wait();
        }
        let secret = [7_u8; 32];
        moqui_lib::sync::lock(&self.live).insert(memory_id.to_string(), secret);
        Ok(Registered {
            until: moqui_client::vault::now_ms() + i64::from(minutes) * 60_000,
            secret: Key32::from_bytes(secret),
        })
    }

    fn check(&self, memory_id: &str) -> Result<Option<Key32>, ServerError> {
        Ok(moqui_lib::sync::lock(&self.live)
            .get(memory_id)
            .map(|bytes| Key32::from_bytes(*bytes)))
    }

    fn forget(&self, memory_id: &str) -> Result<(), ServerError> {
        moqui_lib::sync::lock(&self.live).remove(memory_id);
        Ok(())
    }
}

/// A client whose account (`john.doe` of `https://moqui.example`) has device memory keys, and a page of it with its
/// personal key open.
fn memory_fixture(name: &str, page: &str) -> Fixture {
    let fixture = fixture(name, true);
    let vault = fixture.state.core.vault();
    vault.set_memory_keys(Box::new(StoreMemoryKeys::new(
        Box::new(FileKeyStore::new(&fixture.dir.join("memory-keys"))),
        KIND_OS,
    )));
    vault
        .call(
            &fixture.account,
            page,
            "personal_make",
            json!({ "personal_key_id": "pk-john", "user_id": "EX_JOHN_DOE", "passphrase": "pass phrase" }),
        )
        .unwrap();
    assert!(vault.is_open(&fixture.account, page));
    fixture
}

/// V5 review: a server page's script can call `vault_memory` with any argument (the bridge's `gesture` flag was one it
/// could forge, and the command no longer takes one), so remembering the vault key on the device and opening it from
/// there go on only once the person says so in the app's own dialog, which names the account: declined, nothing is
/// registered, kept or opened; confirmed, they proceed. A call with nothing to ask about asks nothing, and a page that
/// left the vault screens while the dialog showed gets nothing.
#[test]
fn remembering_and_opening_the_key_from_the_device_need_the_persons_answer_in_the_apps_dialog() {
    let page = "remote-1";
    let Fixture {
        state,
        dir,
        account,
        host,
    } = memory_fixture("vault-memory-confirm", page);
    let vault = state.core.vault();
    let server = FakeServer::default();
    let answer = |yes: bool| *moqui_lib::sync::lock(&host.vault_answer) = yes;
    let asked = || -> Vec<MemoryAsk> {
        std::mem::take(&mut *moqui_lib::sync::lock(&host.vault_asked))
            .into_iter()
            .map(|(ask, who)| {
                assert_eq!(who, "\"john.doe\" on moqui.example");
                ask
            })
            .collect()
    };
    // the pause after a decline, which its own test checks, let go of here
    let pause_over = || moqui_lib::sync::lock(&state.vault_asking.declined).clear();
    let still = || true;
    let call = MemoryCall {
        core: &state.core,
        shell: state.shell.as_ref(),
        asking: &state.vault_asking,
        account: &account,
        page,
        still: &still,
    };
    let other = MemoryCall {
        page: "remote-2",
        ..call
    };

    // no key open on that page: refused with no dialog
    let refused = other.remember(10, "a test", &server).unwrap_err();
    assert!(refused.contains("Open your vault key first"), "{refused}");
    assert!(asked().is_empty());

    // declined: nothing registered or kept
    answer(false);
    let refused = call.remember(10, "a test", &server).unwrap_err();
    assert!(refused.contains("not confirmed"), "{refused}");
    assert_eq!(asked(), vec![MemoryAsk::Remember { minutes: 10 }]);
    assert!(moqui_lib::sync::lock(&server.live).is_empty());
    let until = vault.memory_state_at(&account, page, moqui_client::vault::now_ms())["until"].clone();
    assert_eq!(until, Value::Null);
    pause_over();

    // confirmed: remembered
    answer(true);
    let remembered = call.remember(10, "a test", &server).unwrap();
    assert!(remembered["until"].is_i64(), "{remembered}");
    assert_eq!(asked(), vec![MemoryAsk::Remember { minutes: 10 }]);
    assert_eq!(moqui_lib::sync::lock(&server.live).len(), 1);

    // the page locks; declined, the key stays shut, and the server is not asked
    vault.lock(&account);
    answer(false);
    let refused = call.restore(true, &server).unwrap_err();
    assert!(refused.contains("not confirmed"), "{refused}");
    assert_eq!(asked(), vec![MemoryAsk::Restore]);
    assert!(!vault.is_open(&account, page));
    pause_over();

    // confirmed, but the page left the vault screens while the dialog showed: nothing opens
    answer(true);
    let gone = || false;
    let left = MemoryCall { still: &gone, ..call };
    assert!(left.restore(true, &server).is_err());
    assert!(!vault.is_open(&account, page));
    pause_over();

    // another of the vault's dialogs showing: refused with no second dialog
    asked();
    state.vault_asking.showing.store(true, Ordering::SeqCst);
    assert!(call.restore(true, &server).is_err());
    assert!(asked().is_empty());
    state.vault_asking.showing.store(false, Ordering::SeqCst);

    // confirmed: opened
    let opened = call.restore(true, &server).unwrap();
    assert_eq!(opened["opened"], json!(true), "{opened}");
    assert_eq!(asked(), vec![MemoryAsk::Restore]);
    assert!(vault.is_open(&account, page));

    // nothing kept, or the account signed out: nothing to open, and nothing asked
    vault.lock(&account);
    vault.forget(&account);
    assert_eq!(call.restore(true, &server).unwrap()["reason"], json!("none"));
    assert_eq!(call.restore(false, &server).unwrap()["reason"], json!("none"));
    assert!(asked().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Review of the dialog: a restore that read nothing kept must not open, unasked, a memory another page's remember
/// records while it waits. Page 1's remember is confirmed and its register is under way (holding the account's memory
/// lock) when page 2 restores: page 2's restore waits for it, then asks the person before it opens anything.
#[test]
fn a_restore_while_another_page_remembers_asks_before_it_opens() {
    let Fixture {
        state,
        dir,
        account,
        host,
    } = memory_fixture("vault-memory-race", "remote-1");
    let vault = state.core.vault();
    let server = FakeServer {
        gate: Some(Barrier::new(2)),
        ..FakeServer::default()
    };
    *moqui_lib::sync::lock(&host.vault_answer) = true;
    let restored = std::thread::scope(|scope| {
        let remembering = scope.spawn(|| {
            let still = || true;
            MemoryCall {
                core: &state.core,
                shell: state.shell.as_ref(),
                asking: &state.vault_asking,
                account: &account,
                page: "remote-1",
                still: &still,
            }
            .remember(10, "a test", &server)
        });
        // the register has started: the remember was confirmed, and nothing is kept yet
        server.gate.as_ref().unwrap().wait();
        assert!(vault.memory_state_at(&account, "remote-2", moqui_client::vault::now_ms())["until"].is_null());
        *moqui_lib::sync::lock(&host.vault_answer) = false;
        let restoring = scope.spawn(|| {
            let still = || true;
            MemoryCall {
                core: &state.core,
                shell: state.shell.as_ref(),
                asking: &state.vault_asking,
                account: &account,
                page: "remote-2",
                still: &still,
            }
            .restore(true, &server)
        });
        // the restore is waiting on the account's memory lock before the register goes on
        std::thread::sleep(std::time::Duration::from_millis(200));
        server.gate.as_ref().unwrap().wait();
        assert!(remembering.join().unwrap().is_ok());
        restoring.join().unwrap()
    });
    let asks: Vec<MemoryAsk> = moqui_lib::sync::lock(&host.vault_asked)
        .iter()
        .map(|(ask, _)| *ask)
        .collect();
    assert_eq!(asks, vec![MemoryAsk::Remember { minutes: 10 }, MemoryAsk::Restore]);
    assert!(restored.is_err(), "{restored:?}");
    assert!(!vault.is_open(&account, "remote-2"), "never opened unasked");
    assert!(!vault.memory_state_at(&account, "remote-2", moqui_client::vault::now_ms())["until"].is_null());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Review of the dialog: after the person declines, the app asks nothing more about the account's device memory for
/// half a minute, from any page, so a page cannot put the dialog up again and again; then it asks again.
#[test]
fn after_a_decline_the_app_asks_again_only_after_a_pause() {
    let page = "remote-1";
    let Fixture {
        state,
        dir,
        account,
        host,
    } = memory_fixture("vault-memory-pause", page);
    let server = FakeServer::default();
    let still = || true;
    let call = MemoryCall {
        core: &state.core,
        shell: state.shell.as_ref(),
        asking: &state.vault_asking,
        account: &account,
        page,
        still: &still,
    };
    let asks = || std::mem::take(&mut *moqui_lib::sync::lock(&host.vault_asked)).len();

    assert!(call.remember(10, "a test", &server).is_err());
    assert_eq!(asks(), 1);
    // at once, and from another page of the account: refused with no dialog
    *moqui_lib::sync::lock(&host.vault_answer) = true;
    let refused = call.remember(10, "a test", &server).unwrap_err();
    assert!(refused.contains("a moment ago"), "{refused}");
    let other = MemoryCall {
        page: "remote-2",
        ..call
    };
    assert!(other.confirm(MemoryAsk::Restore).is_err());
    assert_eq!(asks(), 0);
    assert!(moqui_lib::sync::lock(&server.live).is_empty());

    // half a minute later it asks again
    let earlier = Instant::now()
        .checked_sub(DECLINE_PAUSE + Duration::from_millis(1))
        .unwrap();
    moqui_lib::sync::lock(&state.vault_asking.declined).insert(account.clone(), earlier);
    assert!(call.remember(10, "a test", &server).is_ok());
    assert_eq!(asks(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A dialog that fails (the host panics) is a no, and gives the dialog's turn back: the next call can ask.
#[test]
fn a_dialog_that_fails_is_a_no_and_gives_the_turn_back() {
    let page = "remote-1";
    let Fixture {
        state,
        dir,
        account,
        host,
    } = memory_fixture("vault-memory-panic", page);
    let server = FakeServer::default();
    let still = || true;
    let call = MemoryCall {
        core: &state.core,
        shell: state.shell.as_ref(),
        asking: &state.vault_asking,
        account: &account,
        page,
        still: &still,
    };
    *moqui_lib::sync::lock(&host.vault_answer) = true;
    *moqui_lib::sync::lock(&host.vault_panics) = true;
    assert!(call.remember(10, "a test", &server).is_err());
    assert!(
        !state.vault_asking.showing.load(Ordering::SeqCst),
        "the dialog's turn is given back"
    );
    assert!(moqui_lib::sync::lock(&server.live).is_empty());
    *moqui_lib::sync::lock(&host.vault_panics) = false;
    moqui_lib::sync::lock(&state.vault_asking.declined).clear();
    assert!(call.remember(10, "a test", &server).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An earlier dialog of the app still open (the desktop shows no second one) is not the person's decline: the page is
/// told to answer or close that dialog, no pause starts, and once it is closed the next call asks.
#[test]
fn a_dialog_still_open_is_not_a_decline() {
    let page = "remote-1";
    let Fixture {
        state,
        dir,
        account,
        host,
    } = memory_fixture("vault-memory-busy", page);
    let server = FakeServer::default();
    let still = || true;
    let call = MemoryCall {
        core: &state.core,
        shell: state.shell.as_ref(),
        asking: &state.vault_asking,
        account: &account,
        page,
        still: &still,
    };
    *moqui_lib::sync::lock(&host.vault_answer) = true;
    *moqui_lib::sync::lock(&host.vault_busy) = true;
    let refused = call.remember(10, "a test", &server).unwrap_err();
    assert!(refused.contains("still open: answer or close it first"), "{refused}");
    assert!(
        moqui_lib::sync::lock(&state.vault_asking.declined).is_empty(),
        "no pause"
    );
    assert!(!state.vault_asking.showing.load(Ordering::SeqCst));
    assert!(moqui_lib::sync::lock(&server.live).is_empty());
    *moqui_lib::sync::lock(&host.vault_busy) = false;
    assert!(call.remember(10, "a test", &server).is_ok());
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
    let asking = MemoryAsking::default();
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
    assert!(
        !asking.showing.load(Ordering::SeqCst),
        "the dialog's turn is given back"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The dialog names the account from the app's record: the server's username quoted, on one line of visible
/// characters and cut short, and the host of the address the person entered always in full, so no username can hide
/// it, reorder it or read as more of the dialog's sentence.
#[test]
fn the_dialog_names_the_account_plainly() {
    let host = "https://moqui.example";
    assert_eq!(account_text("john.doe", host), "\"john.doe\" on moqui.example");
    assert_eq!(account_text("", "https://moqui.example:8443/x"), "moqui.example");
    assert_eq!(account_text("José Núñez", host), "\"José Núñez\" on moqui.example");
    // format characters (bidi overrides, zero-width ones, tags, annotations) and blank letters show as `?`
    assert_eq!(
        account_text("evil\u{202e}eod.nhoj\n\u{200b}x", host),
        "\"evil?eod.nhoj ?x\" on moqui.example"
    );
    for blank in [
        '\u{3164}',
        '\u{2800}',
        '\u{ffa0}',
        '\u{115f}',
        '\u{e0041}',
        '\u{fff9}',
        '\u{1bca0}',
        '\u{1d173}',
    ] {
        let shown = account_text(&format!("a{blank}b"), host);
        assert_eq!(shown, "\"a?b\" on moqui.example", "{:x}", blank as u32);
    }
    // a username dressed as another account and padded with blanks cannot push the host out
    let spoof = format!("alice on bank.example{}", "\u{3164}".repeat(100));
    let shown = account_text(&spoof, host);
    assert!(shown.ends_with("…\" on moqui.example"), "{shown}");
    assert!(shown.starts_with("\"alice on bank.example?"), "{shown}");
    // a long username is cut, a quote in it cannot close the quoting, and the host stays whole
    let long = account_text(&"a".repeat(300), host);
    assert_eq!(long, format!("\"{}…\" on moqui.example", "a".repeat(39)));
    assert_eq!(account_text("a\"b", host), "\"a'b\" on moqui.example");
    let label = "h".repeat(50);
    let long_host = format!("{label}.{label}.{label}.{label}.example");
    let shown = account_text(&"u".repeat(300), &format!("https://{long_host}/"));
    assert!(shown.ends_with(&format!("\" on {long_host}")), "{shown}");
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

/// Memory keys as the phone's Keystore keeps them: each read needs the person's confirmation in the device's own prompt
/// (`KeyVault.openAuth`), which this one never gets (the prompt cancelled).
struct UnconfirmedKeys(Mutex<BTreeMap<String, [u8; 32]>>);

impl MemoryKeys for UnconfirmedKeys {
    fn kind(&self) -> &'static str {
        KIND_DEVICE_LOCK
    }
    fn put(&self, entry: &str, key: &Key32) -> Result<(), String> {
        moqui_lib::sync::lock(&self.0).insert(entry.to_string(), *key.as_bytes());
        Ok(())
    }
    fn take(&self, _entry: &str) -> Result<Option<Key32>, KeyError> {
        Err(KeyError::NeedsUnlock)
    }
    fn delete(&self, entry: &str) -> Result<(), String> {
        moqui_lib::sync::lock(&self.0).remove(entry);
        Ok(())
    }
}

/// The Android emulator, 2026-12-03: the BiometricPrompt of a restore cancelled, the page said "Unlock this device to
/// open your key from it" (the reason `unlock`), which is not what happened. A restore the device's prompt did not
/// confirm is refused saying so; the key stays shut and the memory is kept.
#[test]
fn a_restore_the_devices_prompt_did_not_confirm_says_so() {
    let page = "remote-1";
    let fixture = fixture("vault-memory-unconfirmed", true);
    let vault = fixture.state.core.vault();
    vault.set_memory_keys(Box::new(UnconfirmedKeys(Mutex::new(BTreeMap::new()))));
    vault
        .call(
            &fixture.account,
            page,
            "personal_make",
            json!({ "personal_key_id": "pk-john", "user_id": "EX_JOHN_DOE", "passphrase": "pass phrase" }),
        )
        .unwrap();
    *moqui_lib::sync::lock(&fixture.host.vault_answer) = true;
    let server = FakeServer::default();
    let still = || true;
    let call = MemoryCall {
        core: &fixture.state.core,
        shell: fixture.state.shell.as_ref(),
        asking: &fixture.state.vault_asking,
        account: &fixture.account,
        page,
        still: &still,
    };
    call.remember(10, "a test", &server).unwrap();
    vault.lock(&fixture.account);
    assert_eq!(call.restore(true, &server).unwrap_err(), NOT_CONFIRMED_ON_DEVICE);
    assert!(!vault.is_open(&fixture.account, page));
    let until = vault.memory_state_at(&fixture.account, page, moqui_client::vault::now_ms())["until"].clone();
    assert!(until.is_i64(), "the memory is kept: {until}");
    let _ = std::fs::remove_dir_all(&fixture.dir);
}
