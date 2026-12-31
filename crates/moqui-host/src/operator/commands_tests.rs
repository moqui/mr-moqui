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

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use moqui_core::seal::{Keeper, SealConf};
use moqui_lib::sync::lock;

use super::*;

/// A keeper of a runtime no server of this process runs: `db/seal.json` under a scratch directory, not made.
fn keeper(label: &str) -> (Keeper, PathBuf) {
    let dir = std::env::temp_dir().join(format!("moqui-operator-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("db")).unwrap();
    let keeper = Keeper::open(&dir.join("db").join("seal.json"), SealConf::with_purpose("dev")).unwrap();
    (keeper, dir)
}

#[test]
fn a_listener_request_takes_its_fields_and_is_kept_unless_it_says_not() {
    let request = Request::parse(
        r#"{"command":"listener","name":"SSH","enabled":false,"reason":"incident 12","now":true,"port":"2223",
            "host":"0.0.0.0","access":"key","confirm_dependents":true}"#,
    )
    .unwrap();
    assert_eq!(request.name.as_deref(), Some("SSH"));
    assert_eq!(request.enabled, Some(false));
    assert_eq!(request.reason.as_deref(), Some("incident 12"));
    assert_eq!(
        (
            request.port.as_deref(),
            request.host.as_deref(),
            request.ssh_access.as_deref()
        ),
        (Some("2223"), Some("0.0.0.0"), Some("key"))
    );
    assert!(request.now && request.confirm_dependents && !request.confirm_public_http);
    assert!(request.persist, "kept in runtime/.env unless it says not");
    let unkept = Request::parse(r#"{"command":"listener","name":"HTTP","enabled":true,"persist":false}"#).unwrap();
    assert!(!unkept.persist && unkept.enabled == Some(true));
    assert_eq!((unkept.service, unkept.service_value), (None, None));
    // a service carried on the listener and the value that turns it on, apart from a secret's value
    let service = Request::parse(
        r#"{"command":"listener","name":"HTTPS","enabled":true,"service":"agentws","service_value":"dev"}"#,
    )
    .unwrap();
    assert_eq!(
        (service.service.as_deref(), service.service_value.as_deref()),
        (Some("agentws"), Some("dev"))
    );
    assert!(service.value.is_none());
}

/// The audit log's lines while `run` runs on this thread.
pub(in crate::operator) fn audited<T>(run: impl FnOnce() -> T) -> (T, Vec<String>) {
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<String>>>);
    struct Message(String);
    impl tracing::field::Visit for Message {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}");
            }
        }
    }
    impl tracing::Subscriber for Capture {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            metadata.target() == moqui_core::live_settings::AUDIT
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut message = Message(String::new());
            event.record(&mut message);
            lock(&self.0).push(message.0);
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }
    let capture = Capture::default();
    let result = tracing::subscriber::with_default(capture.clone(), run);
    let lines = lock(&capture.0).clone();
    (result, lines)
}

/// A process holds the last recovery shares it showed until they are kept, so the tests that make some take turns.
static SHOWING: Mutex<()> = Mutex::new(());

/// Each command that changes the seal or a secret, or gives them out, is on the audit log with the peer's uid and how
/// it ended, and with no passphrase, share or value; one that reads is not.
#[test]
fn a_command_that_changes_or_exports_is_recorded_with_its_uid_and_outcome() {
    moqui_core::seal::methods::passphrase::set_cost_for_tests(moqui_vault::kdf::Argon2Params::FLOOR);
    let _showing = lock(&SHOWING);
    let (keeper, dir) = keeper("recorded");
    let ((), lines) = audited(|| {
        let ran = |uid: u32, request: serde_json::Value| run(&keeper, Access::All, uid, &request.to_string());
        let made = ran(
            7,
            json!({"command": "init", "method": "passphrase", "passphrase": "the first passphrase"}),
        );
        assert_eq!(made["ok"], true, "{made}");
        ran(0, json!({"command": "status"}));
        ran(0, json!({"command": "export-seal"}));
        let renew = json!({"command": "recovery-shares"});
        assert_eq!(
            ran(8, renew)["ok"],
            false,
            "an operator who is not root, and gives nothing"
        );
        let renew = json!({"command": "recovery-shares", "current_passphrase": "the first passphrase"});
        let shown = ran(8, renew);
        assert_eq!(shown["recovery_shares"].as_array().unwrap().len(), 5);
        let keep = json!({"command": "recovery-shares-keep", "name": shown["keep"]});
        // only by the one who was shown them, and once
        for (uid, kept) in [(9, false), (8, true), (8, false)] {
            assert_eq!(ran(uid, keep.clone())["ok"], kept);
        }
        ran(8, json!({"command": "seal"}));
        ran(8, json!({"command": "unseal", "passphrase": "another passphrase"}));
        ran(
            8,
            json!({"command": "secret-put", "name": "ops-token", "value": "the token's value"}),
        );
        for (command, name) in [
            ("secret-put", "ops-token=the-value"),
            ("secret-rm", "the value"),
            ("rotate", "x"),
        ] {
            let refused = ran(8, json!({"command": command, "name": name, "value": "x"}));
            assert!(
                refused["ok"] == false && !refused.to_string().contains("the-value"),
                "{refused}"
            );
        }
        ran(8, json!({"command": "rekey", "method": "another"}));
        run(&keeper, Access::Status, 9, r#"{"command":"export-seal"}"#);
        ran(8, json!({"command": "rotate", "name": "all", "emergency": true}));
        ran(8, json!({"command": "retire", "name": "field.1"}));
        run(&keeper, Access::Status, 9, r#"{"command":"rotate","name":"field"}"#);
    });
    assert_eq!(
        lines,
        [
            r#"Operator command "init --method passphrase" by uid 7: done"#,
            r#"Operator command "export-seal" by uid 0: done"#,
            r#"Operator command "recovery-shares" by uid 8: failed"#,
            r#"Operator command "recovery-shares" by uid 8: a new set shown, not kept yet"#,
            r#"Operator command "recovery-shares-keep" by uid 9: failed"#,
            r#"Operator command "recovery-shares-keep" by uid 8: done"#,
            r#"Operator command "recovery-shares-keep" by uid 8: failed"#,
            r#"Operator command "seal" by uid 8: asked"#,
            r#"Operator command "seal" by uid 8: done"#,
            r#"Operator command "unseal" by uid 8: failed"#,
            r#"Operator command "secret put ops-token" by uid 8: failed"#,
            r#"Operator command "secret put (a name that is not taken)" by uid 8: failed"#,
            r#"Operator command "secret rm (a name that is not taken)" by uid 8: failed"#,
            r#"Operator command "rotate (a name that is not taken)" by uid 8: failed"#,
            r#"Operator command "rekey --method (a name that is not taken)" by uid 8: failed"#,
            r#"Operator command "export-seal" by uid 9: refused, this user may run only status"#,
            r#"Operator command "rotate all --emergency" by uid 8: failed: this server does not serve yet"#,
            r#"Operator command "retire field.1" by uid 8: failed: this server does not serve yet"#,
            r#"Operator command "rotate field" by uid 9: refused, this user may run only status"#,
        ]
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// An instance that is paired with a manager makes no recovery shares of its own, whoever asks: its manager gives them
/// to the holders. One that has yet to pair makes them.
#[cfg(feature = "manage")]
#[test]
fn a_managed_instance_leaves_its_recovery_shares_to_its_manager() {
    moqui_core::seal::methods::passphrase::set_cost_for_tests(moqui_vault::kdf::Argon2Params::FLOOR);
    let _showing = lock(&SHOWING);
    let (keeper, dir) = keeper("managed-shares");
    let ran = |request: serde_json::Value| run(&keeper, Access::All, 0, &request.to_string());
    ran(json!({"command": "init", "method": "passphrase", "passphrase": "the first passphrase"}));
    let ask = |instance: &str| {
        let state = json!({"url": "https://manager.example:8443", "appInstanceId": instance});
        std::fs::write(dir.join("db/manage_link.json"), state.to_string()).unwrap();
        ran(json!({"command": "recovery-shares", "current_passphrase": "the first passphrase"}))
    };
    assert_eq!(ask("")["recovery_shares"].as_array().unwrap().len(), 5);
    let refused = ask("prod-1");
    let error = refused["error"].as_str().unwrap();
    assert!(
        error.contains("https://manager.example:8443") && error.contains("recovery group"),
        "{error}"
    );
    // a set that went to the holders is what `init --take-shares` names, once none is held
    let taken = || ran(json!({"command": "init", "take_shares": true}))["error"].to_string();
    assert!(!taken().contains("the holders"));
    let set = json!({"setId": "s", "threshold": 3, "shares": [], "refused": false});
    let state = json!({"url": "https://manager.example:8443", "appInstanceId": "prod-1", "shareSet": set});
    std::fs::write(dir.join("db/manage_link.json"), state.to_string()).unwrap();
    assert!(taken().contains("the holders"), "{}", taken());
    let _ = std::fs::remove_dir_all(dir);
}

/// A share that opens nothing yet is recorded as taken, and the last one as the unseal it is.
#[test]
fn a_share_entered_is_recorded_as_taken_until_the_last_one_unseals() {
    let (keeper, dir) = keeper("share");
    let ran = |request: serde_json::Value| run(&keeper, Access::All, 7, &request.to_string());
    let made = ran(json!({"command": "init", "method": "shamir"}));
    let shares = made["method_shares"].as_array().unwrap().clone();
    let ((), lines) = audited(|| {
        ran(json!({"command": "seal"}));
        for share in &shares[..3] {
            assert_eq!(ran(json!({"command": "unseal", "share": share}))["ok"], true);
        }
    });
    assert_eq!(
        lines[2..],
        [
            r#"Operator command "unseal" by uid 7: a share taken, 1 of 3, not unsealed yet"#,
            r#"Operator command "unseal" by uid 7: a share taken, 2 of 3, not unsealed yet"#,
            r#"Operator command "unseal" by uid 7: done"#,
        ]
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// `listeners` and `listener` are the operator's (root and the operator group), and act on the server this runtime
/// runs once it serves; a refused `listener` is on the audit log with the peer's uid. A request missing its listener is
/// refused as invalid before the server is asked for.
#[test]
fn the_listener_commands_are_the_operators_and_need_a_serving_server() {
    let (keeper, dir) = keeper("listeners");
    let (_, lines) = audited(|| {
        for line in [
            r#"{"command":"listeners"}"#,
            r#"{"command":"surface"}"#,
            r#"{"command":"end-links","kinds":["sessions"],"dry_run":true,"reason":"a restore"}"#,
            r#"{"command":"factor-recovery"}"#,
            r#"{"command":"factor-recovery","name":"100"}"#,
            r#"{"command":"factor-recovery-start","name":"ada","method":"in-person","reason":"At the desk"}"#,
            r#"{"command":"listener","name":"HTTP","enabled":true,"reason":"setup"}"#,
        ] {
            let own_user = run(&keeper, Access::Status, 1000, line);
            assert_eq!(own_user["ok"], false);
            assert!(
                own_user["error"].as_str().unwrap().contains("only status"),
                "{own_user}"
            );
            let operator = run(&keeper, Access::All, 0, line);
            assert_eq!(operator["ok"], false);
            assert!(
                operator["error"].as_str().unwrap().contains("unsealed, as the conf"),
                "{operator}"
            );
        }
        let unnamed = run(&keeper, Access::All, 0, r#"{"command":"listener","enabled":false}"#);
        assert_eq!(unnamed["ok"], false);
        // a service's change refused is audited under the service, as the listener services audit it
        let service = run(
            &keeper,
            Access::All,
            0,
            r#"{"command":"listener","name":"HTTPS","service":"dav","enabled":false,"reason":"incident 12"}"#,
        );
        assert_eq!(service["ok"], false);
    });
    assert_eq!(
        lines,
        [
            "Listener \"HTTP\" change to on by operator socket (uid 1000) refused (statusOnly); reason: \"setup\"",
            "Listener \"HTTP\" change to on by operator socket (uid 0) refused (notServing); reason: \"setup\"",
            "Listener \"\" change to off by operator socket (uid 0) refused (invalid); reason: \"\"",
            "Listener \"HTTPS's dav\" change to off by operator socket (uid 0) refused (notServing); reason: \"incident 12\"",
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `service` that is present but blank is refused as invalid, whatever the server: it would read as none and switch
/// the whole listener, with no lockout guard on the socket. A service named with no listener is audited as such.
#[test]
fn a_blank_service_is_refused_and_a_service_with_no_listener_audited_as_such() {
    let (keeper, dir) = keeper("blank-service");
    let (answers, lines) = audited(|| {
        [
            r#"{"command":"listener","name":"HTTPS","service":"","enabled":false,"reason":"x"}"#,
            r#"{"command":"listener","name":"HTTPS","service":"  ","enabled":false,"reason":"x"}"#,
            r#"{"command":"listener","service":"dav","enabled":false,"reason":"x"}"#,
        ]
        .map(|line| run(&keeper, Access::All, 0, line))
    });
    for answer in &answers[..2] {
        assert_eq!(answer["ok"], false);
        assert_eq!(answer["error"], "name the service: --service NAME", "{answer}");
    }
    assert!(
        answers[2]["error"].as_str().unwrap().contains("name the listener"),
        "{}",
        answers[2]
    );
    assert_eq!(
        lines,
        [
            "Listener \"HTTPS\" change to off by operator socket (uid 0) refused (invalid); reason: \"x\"",
            "Listener \"HTTPS\" change to off by operator socket (uid 0) refused (invalid); reason: \"x\"",
            "Listener \"(no listener)'s dav\" change to off by operator socket (uid 0) refused (invalid); reason: \"x\"",
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `keyring-reset` is the operator's alone, names its purpose, and needs `--accept`, since it leaves the values under
/// the lost keys unreadable; with all of those it asks a serving server (plans/archive/Sealed-Secrets.md §3.2).
#[test]
fn a_keyring_reset_needs_the_operator_a_purpose_and_accept() {
    let (keeper, dir) = keeper("keyring-reset");
    let own_user = run(
        &keeper,
        Access::Status,
        1000,
        r#"{"command":"keyring-reset","name":"field","force":true}"#,
    );
    assert_eq!(own_user["ok"], false);
    assert!(own_user["error"].as_str().unwrap().contains("only status"));
    let unnamed = run(&keeper, Access::All, 0, r#"{"command":"keyring-reset","force":true}"#);
    assert!(unnamed["error"].as_str().unwrap().contains("name the purpose"));
    let unaccepted = run(&keeper, Access::All, 0, r#"{"command":"keyring-reset","name":"field"}"#);
    assert!(unaccepted["error"].as_str().unwrap().contains("--accept"));
    let not_serving = run(
        &keeper,
        Access::All,
        0,
        r#"{"command":"keyring-reset","name":"field","force":true}"#,
    );
    assert!(not_serving["error"].as_str().unwrap().contains("does not serve"));
    let _ = std::fs::remove_dir_all(dir);
}

/// `retire` destroys a key, so it is the operator's alone and names the version.
#[test]
fn a_key_is_retired_by_the_operator_and_by_its_id() {
    let (keeper, dir) = keeper("retire");
    let named = r#"{"command":"retire","name":"field.1"}"#;
    let own_user = run(&keeper, Access::Status, 1000, named);
    assert!(own_user["error"].as_str().unwrap().contains("only status"));
    let unnamed = run(&keeper, Access::All, 0, r#"{"command":"retire"}"#);
    assert!(unnamed["error"].as_str().unwrap().contains("name the replaced key"));
    let not_serving = run(&keeper, Access::All, 0, named);
    assert!(not_serving["error"].as_str().unwrap().contains("does not serve"));
    let _ = std::fs::remove_dir_all(dir);
}

/// Rolling the SSH host key is an operator's command, on a serving server; a host key's fingerprint is that of the key
/// the SSH server would offer for it, so the one `next` shows is the one clients see after the switch.
#[test]
fn an_ssh_host_key_roll_needs_the_operator_and_shows_the_offered_fingerprint() {
    let (keeper, dir) = keeper("ssh-host-key");
    let own_user = run(
        &keeper,
        Access::Status,
        1000,
        r#"{"command":"ssh-host-key","name":"next"}"#,
    );
    assert!(own_user["error"].as_str().unwrap().contains("only status"));
    let not_serving = run(&keeper, Access::All, 0, r#"{"command":"ssh-host-key","name":"next"}"#);
    assert!(not_serving["error"].as_str().unwrap().contains("does not serve"));
    #[cfg(feature = "ssh")]
    {
        let seed = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
        let offered = crate::ssh::server::host_key(seed)
            .unwrap()
            .public_key()
            .fingerprint(russh::keys::HashAlg::Sha256)
            .to_string();
        assert_eq!(ssh_fingerprint(seed).unwrap(), offered);
        assert!(offered.starts_with("SHA256:"), "{offered}");
        assert!(ssh_fingerprint("not a key").is_err());
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The SSH host key the listener serves comes from the conf files or the environment before the seal's store, so a
/// roll in the store is refused while they give it: the refusal names the setting and its environment variable. A
/// key left at the conf's CHANGEME is the store's to roll.
#[test]
fn an_ssh_host_key_given_by_the_conf_is_not_rolled_in_the_store() {
    let given = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><ssh-server host-key="AAAA-given-by-the-conf"/></moqui-conf>"#,
    );
    assert_eq!(
        conf_given(given.factory(), SSH_HOST_KEY).as_deref().map(String::as_str),
        Some("AAAA-given-by-the-conf")
    );
    assert!(conf_given(given.factory(), SSH_HOST_KEY_NEXT).is_none());
    let left = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><ssh-server host-key="CHANGEME"/></moqui-conf>"#,
    );
    assert!(conf_given(left.factory(), SSH_HOST_KEY).is_none());
    let refusal = conf_given_refusal(SSH_HOST_KEY).to_string();
    assert!(
        refusal.contains("ssh-server@host-key") && refusal.contains("moqui_conf__ssh_server__host_key"),
        "{refusal}"
    );
}

/// `rekey` is authorized by what the request names: the dev seal by `dev` (a new root key, and its recovery shares in
/// the answer), then that passphrase seal by its current passphrase, and by its recovery shares.
#[test]
fn a_rekey_is_authorized_by_the_dev_seal_the_current_passphrase_or_the_recovery_shares() {
    moqui_core::seal::methods::passphrase::set_cost_for_tests(moqui_vault::kdf::Argon2Params::FLOOR);
    let (keeper, dir) = keeper("rekey");
    keeper.start(moqui_core::seal::Mode::Operator).unwrap();
    let dev_root = keeper.status().root_id;
    let off_dev = run(
        &keeper,
        Access::All,
        0,
        r#"{"command":"rekey","method":"passphrase","auth":"dev","passphrase":"the first passphrase"}"#,
    );
    assert_eq!(off_dev["ok"], true, "{off_dev}");
    let shares: Vec<String> = off_dev["recovery_shares"]
        .as_array()
        .unwrap()
        .iter()
        .map(|share| share.as_str().unwrap().to_string())
        .collect();
    assert_eq!(shares.len(), 5);
    assert_ne!(keeper.status().root_id, dev_root);
    assert_eq!(off_dev["status"]["method"], "passphrase");

    let unnamed = run(
        &keeper,
        Access::All,
        0,
        r#"{"command":"rekey","method":"passphrase","auth":"tpm"}"#,
    );
    assert!(unnamed["error"].as_str().unwrap().contains("not tpm"), "{unnamed}");
    let by_passphrase = run(
        &keeper,
        Access::All,
        0,
        r#"{"command":"rekey","method":"passphrase","auth":"passphrase","current_passphrase":"the first passphrase","passphrase":"the second passphrase"}"#,
    );
    assert_eq!(by_passphrase["ok"], true, "{by_passphrase}");
    assert!(by_passphrase["recovery_shares"].as_array().unwrap().is_empty());
    let by_shares = run(
        &keeper,
        Access::All,
        0,
        &json!({"command": "rekey", "method": "shamir", "shares": &shares[..3]}).to_string(),
    );
    assert_eq!(by_shares["ok"], true, "{by_shares}");
    assert_eq!(by_shares["method_shares"].as_array().unwrap().len(), 5);
    let own_user = run(
        &keeper,
        Access::Status,
        1000,
        r#"{"command":"rekey","method":"dev","auth":"dev"}"#,
    );
    assert!(own_user["error"].as_str().unwrap().contains("only status"));
    let _ = std::fs::remove_dir_all(dir);
}
