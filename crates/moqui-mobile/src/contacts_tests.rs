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
use std::collections::VecDeque;

use moqui_client::account::Account;
use moqui_client::keys::FileKeyStore;

use super::*;

const HOME: &str = "https://moqui.example.com/dav/addressbooks/joe/";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-mobile-contacts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn keys(dir: &Path) -> Keys {
    Keys::new(Box::new(FileKeyStore::new(dir)), "file")
}

fn asked() -> Asked {
    Asked {
        account: Account {
            id: "moqui.example.com-abc123".to_string(),
            server: "https://moqui.example.com".to_string(),
            username: "joe".to_string(),
            ..Default::default()
        },
        key: "device-key".to_string(),
        comms_root: String::new(),
    }
}

/// The phone: whether the person allows the contacts and Android takes the account; what was asked of it.
#[derive(Default)]
struct FakePhone {
    allow: bool,
    refuse_account: bool,
    asks: RefCell<u32>,
    added: RefCell<Vec<(String, String, u32)>>,
    removed: RefCell<Vec<String>>,
}

impl Phone for FakePhone {
    fn ask(&self) -> bool {
        *self.asks.borrow_mut() += 1;
        self.allow
    }

    fn add_account(&self, account: &str, name: &str, period: u32) -> bool {
        self.added
            .borrow_mut()
            .push((account.to_string(), name.to_string(), period));
        !self.refuse_account
    }

    fn remove_account(&self, account: &str) {
        self.removed.borrow_mut().push(account.to_string());
    }
}

/// A post the server heard: its path and its form.
type Post = (String, Vec<(String, String)>);

/// The server: its answers in order, and the posts it heard.
#[derive(Default)]
struct FakeServer {
    answers: RefCell<VecDeque<(u16, Value)>>,
    posts: RefCell<Vec<Post>>,
}

impl FakeServer {
    fn answering(answers: Vec<(u16, Value)>) -> Self {
        Self {
            answers: RefCell::new(answers.into()),
            ..Default::default()
        }
    }
}

impl Poster for FakeServer {
    fn post(&self, _account: &Account, key: &str, path: &str, form: &[(&str, &str)]) -> Result<(u16, Value), String> {
        assert_eq!(key, "device-key", "the device key signs it");
        self.posts.borrow_mut().push((
            path.to_string(),
            form.iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        ));
        self.answers
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| "no answer".to_string())
    }
}

fn made(id: &str) -> Value {
    json!({"appPasswordId": id, "password": "ABCD-EFGH-IJKL-MNOP-QRST", "username": "joe", "addressBooksUrl": HOME})
}

#[test]
fn a_server_without_contact_books_is_offered_nothing_asked_nothing_and_sent_nothing() {
    let dir = temp("unavailable");
    let (phone, server) = (
        FakePhone {
            allow: true,
            ..Default::default()
        },
        FakeServer::default(),
    );
    for url in [None, Some(""), Some("  ")] {
        let enabled = enable(url, &keys(&dir), &asked(), 900, &phone, &server).unwrap();
        assert_eq!(enabled, Enabled::Unavailable);
    }
    assert_eq!(*phone.asks.borrow(), 0, "no permission asked");
    assert!(server.posts.borrow().is_empty(), "no password asked for");
    assert!(phone.added.borrow().is_empty());
    // the server says so itself (its contact books went since its config was read)
    let server = FakeServer::answering(vec![(200, json!({"reasonCode": "unavailable"}))]);
    let enabled = enable(Some(HOME), &keys(&dir), &asked(), 900, &phone, &server).unwrap();
    assert_eq!(enabled, Enabled::Unavailable);
    assert!(Credentials::load(&keys(&dir), &asked().account.id).is_none());
}

#[test]
fn a_refused_permission_makes_nothing() {
    let dir = temp("denied");
    let phone = FakePhone::default();
    let server = FakeServer::default();
    let enabled = enable(Some(HOME), &keys(&dir), &asked(), 900, &phone, &server).unwrap();
    assert_eq!(enabled, Enabled::PermissionDenied);
    assert!(server.posts.borrow().is_empty());
    assert!(phone.added.borrow().is_empty());
    assert!(Credentials::load(&keys(&dir), &asked().account.id).is_none());
}

#[test]
fn turning_it_on_keeps_the_password_makes_the_account_and_replaces_the_one_kept() {
    let dir = temp("on");
    let keys = keys(&dir);
    let phone = FakePhone {
        allow: true,
        ..Default::default()
    };
    // a sign-in not recent: the page re-authenticates and asks again; nothing kept meanwhile
    let server = FakeServer::answering(vec![(200, json!({"reasonCode": "reauthRequired"})), (200, made("P1"))]);
    assert_eq!(
        enable(Some(HOME), &keys, &asked(), PERIOD_UNPUSHED_S, &phone, &server).unwrap(),
        Enabled::ReauthRequired
    );
    assert!(Credentials::load(&keys, &asked().account.id).is_none());
    assert!(phone.added.borrow().is_empty());
    assert_eq!(
        enable(Some(HOME), &keys, &asked(), PERIOD_UNPUSHED_S, &phone, &server).unwrap(),
        Enabled::On
    );
    let kept = Credentials::load(&keys, &asked().account.id).expect("kept");
    assert_eq!(kept.app_password_id, "P1");
    assert_eq!(kept.address_books_url, HOME);
    assert_eq!(
        phone.added.borrow().as_slice(),
        &[(
            asked().account.id,
            "joe@moqui.example.com".to_string(),
            PERIOD_UNPUSHED_S
        )]
    );
    {
        let posts = server.posts.borrow();
        assert_eq!(posts.len(), 2);
        assert!(posts
            .iter()
            .all(|(path, form)| path == PASSWORD_PATH && form.is_empty()));
    }
    // on again (after the user revoked it on the server): the kept password is replaced
    let again = FakeServer::answering(vec![(200, made("P2"))]);
    assert_eq!(
        enable(Some(HOME), &keys, &asked(), PERIOD_PUSHED_S, &phone, &again).unwrap(),
        Enabled::On
    );
    assert_eq!(
        again.posts.borrow()[0].1,
        vec![("replaceAppPasswordId".to_string(), "P1".to_string())]
    );
    assert_eq!(
        Credentials::load(&keys, &asked().account.id).unwrap().app_password_id,
        "P2"
    );
}

#[test]
fn a_refusal_or_an_answer_without_a_password_keeps_nothing() {
    let dir = temp("refused");
    let keys = keys(&dir);
    let phone = FakePhone {
        allow: true,
        ..Default::default()
    };
    let server = FakeServer::answering(vec![
        (200, json!({"reasonCode": "refused", "reason": "Not for this account"})),
        (200, json!({"appPasswordId": "P1", "username": "joe"})),
        (403, json!({})),
    ]);
    assert_eq!(
        enable(Some(HOME), &keys, &asked(), 900, &phone, &server).unwrap(),
        Enabled::Refused("Not for this account".to_string())
    );
    assert!(enable(Some(HOME), &keys, &asked(), 900, &phone, &server).is_err());
    assert!(enable(Some(HOME), &keys, &asked(), 900, &phone, &server).is_err());
    assert!(Credentials::load(&keys, &asked().account.id).is_none());
    assert!(phone.added.borrow().is_empty());
}

#[test]
fn an_account_android_does_not_take_is_forgotten_and_its_password_revoked() {
    let dir = temp("not-taken");
    let keys = keys(&dir);
    let phone = FakePhone {
        allow: true,
        refuse_account: true,
        ..Default::default()
    };
    let server = FakeServer::answering(vec![(200, made("P1")), (200, json!({"revoked": true}))]);
    assert!(enable(Some(HOME), &keys, &asked(), 900, &phone, &server).is_err());
    assert!(Credentials::load(&keys, &asked().account.id).is_none());
    let posts = server.posts.borrow();
    assert_eq!(posts[1].0, REVOKE_PATH);
    assert_eq!(posts[1].1, vec![("appPasswordId".to_string(), "P1".to_string())]);
}

#[test]
fn turning_it_off_revokes_forgets_and_removes_and_a_sign_out_sends_nothing() {
    let dir = temp("off");
    let keys = keys(&dir);
    let phone = FakePhone::default();
    let id = asked().account.id;
    credentials_of(&made("P1")).unwrap().save(&keys, &id).unwrap();
    // the server cannot be reached: the rest goes on
    let server = FakeServer::default();
    disable(&keys, &id, Some(&asked()), &phone, &server);
    assert_eq!(server.posts.borrow()[0].0, REVOKE_PATH);
    assert!(Credentials::load(&keys, &id).is_none());
    assert_eq!(phone.removed.borrow().as_slice(), std::slice::from_ref(&id));

    credentials_of(&made("P2")).unwrap().save(&keys, &id).unwrap();
    forget(&keys, &id, &phone);
    assert!(Credentials::load(&keys, &id).is_none());
    assert_eq!(phone.removed.borrow().len(), 2);
}

#[test]
fn the_state_is_on_only_with_the_password_and_the_android_account() {
    let synced = json!({"exists": true, "lastSync": 1_700_000_000_000_i64, "error": null, "notSynced": 2});
    assert_eq!(
        state_of(true, true, &synced),
        json!({"available": true, "on": true, "lastSync": 1_700_000_000_000_i64, "error": null, "message": null,
            "notSynced": 2})
    );
    let revoked = json!({"exists": true, "lastSync": 5, "error": "unauthorized"});
    assert_eq!(state_of(true, true, &revoked)["error"], "unauthorized");
    // the account removed in Android's settings, or no password kept: off, and nothing of an old sync said
    for (kept, native) in [(true, json!({"exists": false, "lastSync": 5})), (false, synced.clone())] {
        let state = state_of(true, kept, &native);
        assert_eq!(state["on"], false, "{native}");
        assert_eq!(state["lastSync"], Value::Null);
        assert_eq!(state["notSynced"], 0);
    }
    assert_eq!(state_of(false, false, &Value::Null)["available"], false);
}

#[test]
fn the_offer_comes_once_per_sign_in_and_only_where_it_can_be_turned_on() {
    let dir = temp("offer");
    let off = json!({"available": true, "on": false});
    assert!(
        !offer(&dir, "a", &json!({"available": false, "on": false})),
        "no contact books"
    );
    assert!(!offer(&dir, "a", &json!({"available": true, "on": true})), "already on");
    assert!(offer(&dir, "a", &off));
    assert!(!offer(&dir, "a", &off), "once");
    assert!(offer(&dir, "b", &off), "another account's own");
    forget_offer(&dir, "a");
    assert!(offer(&dir, "a", &off), "again after a sign-out");
}

#[test]
fn the_android_account_is_named_by_user_and_host_and_syncs_hourly_with_push() {
    assert_eq!(
        account_name("joe", "https://moqui.example.com"),
        "joe@moqui.example.com"
    );
    assert_eq!(
        account_name("joe", "https://moqui.example.com:8443/base"),
        "joe@moqui.example.com:8443"
    );
    assert_eq!(period(true), 3600);
    assert_eq!(period(false), 900);
    let answer = with_period(r#"{"plan":{"clean":[]}}"#, true);
    let json: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(json["period"], 3600);
    assert!(json["plan"].is_object());
    let broken: Value = serde_json::from_str(&with_period("not json", false)).unwrap();
    assert_eq!(broken["error"], "failed");
    assert_eq!(broken["period"], 900);
}
