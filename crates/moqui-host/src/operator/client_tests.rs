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

use super::{
    answer_lines, end_links_lines, end_links_request, listener_lines, listener_request, recovery_lines, surface_lines,
    write_private,
};

/// An exported file is its owner's alone, also over an earlier one that others could read, and nothing is left beside
/// it.
#[test]
fn an_exported_file_is_its_owners_alone_over_an_earlier_one_too() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-client-export").unwrap();
    let file = dir.join("bundle.json");
    let mode = || std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    write_private(&file, "first").unwrap();
    assert_eq!(
        (std::fs::read_to_string(&file).unwrap().as_str(), mode()),
        ("first\n", 0o600)
    );
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    write_private(&file, "second").unwrap();
    assert_eq!(
        (std::fs::read_to_string(&file).unwrap().as_str(), mode()),
        ("second\n", 0o600)
    );
    let link = dir.join("link.json");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert!(write_private(&link, "third")
        .unwrap_err()
        .to_string()
        .contains("name the file itself"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "second\n");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);

    // what a stopped export left goes with the next one; one that may be running, and other names, stay
    let left = |name: &str, hours: u64| {
        let made = dir.join(name);
        std::fs::create_dir(&made).unwrap();
        std::fs::write(made.join("new"), "half a bundle").unwrap();
        let at = std::time::SystemTime::now() - std::time::Duration::from_secs(hours * 3600);
        std::fs::File::open(&made).unwrap().set_modified(at).unwrap();
        made
    };
    let stopped = left(".moqui-export-0123456789abcdef", 1);
    let kept = [left(".moqui-export-0123456789abcde0", 0), left(".moqui-export-mine", 1)];
    std::os::unix::fs::symlink(&kept[1], dir.join(".moqui-export-0123456789abcde1")).unwrap();
    // a directory named by a link is looked at too
    let named = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-client-export").unwrap();
    std::os::unix::fs::symlink(&dir, named.join("backups")).unwrap();
    write_private(&named.join("backups/bundle.json"), "fourth").unwrap();
    assert!(!stopped.exists());
    assert!(kept.iter().all(|kept| kept.join("new").exists()));
    let _ = std::fs::remove_dir_all(named);
    let _ = std::fs::remove_dir_all(dir);
}

/// The commands that take a passphrase, a share or a vault's keys make no core dump, on Linux are closed to their
/// user's other processes, and say on standard error what they could not close: from their start, before they ask for
/// one.
#[test]
fn a_command_that_takes_a_passphrase_is_hardened_from_its_start() {
    const CHILD: &str = "MOQUI_TEST_HARDENED_COMMAND";
    if let Ok(command) = std::env::var(CHILD) {
        // refused for its usage, once it has started
        assert!(crate::dispatch([command.as_str()]).is_err());
        println!(
            "core {:?}",
            rustix::process::getrlimit(rustix::process::Resource::Core).current
        );
        #[cfg(target_os = "linux")]
        println!("{:?}", rustix::process::dumpable_behavior().unwrap());
        return;
    }
    let this = "operator::client::tests::a_command_that_takes_a_passphrase_is_hardened_from_its_start";
    for command in ["operator", "vault"] {
        for agents in [false, true] {
            // with a core limit above none, where the host allows one
            let mut child = std::process::Command::new("/bin/sh");
            child
                .args(["-c", "ulimit -S -c \"$(ulimit -H -c)\"; exec \"$0\" \"$@\""])
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", this, "--nocapture"])
                .env(CHILD, command)
                .env_remove(moqui_core::seal::memory::AGENT_RUN);
            if agents {
                child.env(moqui_core::seal::memory::AGENT_RUN, "1");
            }
            let out = child.output().unwrap();
            let (said, warned) = (
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
            );
            assert!(said.contains("core Some(0)"), "{command}: {said}{warned}");
            assert!(
                agents || !cfg!(target_os = "linux") || said.contains("NotDumpable"),
                "{command}: {said}"
            );
            assert_eq!(warned.contains("MOQUI_AGENT_RUN is set"), agents, "{command}: {warned}");
        }
    }
}

/// What waits to be taken is shown with its generations, its date and a removal as one, and what to do about a secret
/// that had leaked; with nothing that waits, nothing is asked.
#[test]
fn a_secret_accept_lists_what_waits_before_it_asks() {
    assert!(super::accept_agreed(&json!([]), false));
    let waiting = json!([
        {"name": "ops-token", "held": 1, "recorded": 3, "written": "2026-12-01 08:00 UTC", "removed": false},
        {"name": "old-token", "held": 2, "recorded": 4, "removed": true},
    ]);
    assert!(super::accept_agreed(&waiting, true));
    let lines = super::waiting_lines(&waiting);
    assert_eq!(lines.len(), 4);
    assert_eq!(
        lines[1],
        "  ops-token  generation 1 of 2026-12-01 08:00 UTC, seal.json names 3"
    );
    assert!(
        lines[2].contains("generation 2, seal.json names 4: a removal"),
        "{}",
        lines[2]
    );
    assert!(lines[3].contains("leaked") && lines[3].contains("secret put NAME"));
}

#[test]
fn a_listener_command_names_its_state_and_its_options() {
    let off = listener_request("HTTPS", "off", &["--now", "--reason", "incident 12", "--no-persist"]).unwrap();
    assert_eq!(
        off,
        json!({"command": "listener", "name": "HTTPS", "enabled": false, "now": true, "reason": "incident 12",
            "persist": false})
    );
    let moved = listener_request(
        "SSH",
        "on",
        &[
            "--port",
            "2223",
            "--host",
            "0.0.0.0",
            "--access",
            "key",
            "--confirm-dependents",
            "--confirm-public-http",
        ],
    )
    .unwrap();
    assert_eq!(
        moved,
        json!({"command": "listener", "name": "SSH", "enabled": true, "port": "2223", "host": "0.0.0.0",
            "access": "key", "confirm_dependents": true, "confirm_public_http": true})
    );
    assert!(listener_request("SSH", "maybe", &[]).is_err(), "on or off");
    assert!(listener_request("SSH", "on", &["--port"]).is_err(), "a value missing");
    assert!(
        listener_request("SSH", "on", &["--confirm-lockout"]).is_err(),
        "no lockout guard to confirm"
    );
    // a service carried on the listener, switched in its place, and what turns it on: the request's own fields, not
    // value, which is a secret's
    let service = listener_request(
        "HTTPS",
        "on",
        &["--service", "agentws", "--service-value", "dev", "--no-persist"],
    )
    .unwrap();
    assert_eq!(
        service,
        json!({"command": "listener", "name": "HTTPS", "enabled": true, "service": "agentws", "service_value": "dev",
            "persist": false})
    );
    let off = listener_request("HTTPS", "off", &["--service", "dav", "--reason", "incident 12"]).unwrap();
    assert_eq!(
        off,
        json!({"command": "listener", "name": "HTTPS", "enabled": false, "service": "dav", "reason": "incident 12"})
    );
    assert!(
        listener_request("HTTPS", "off", &["--service"]).is_err(),
        "a service named"
    );
    // a blank service would read as none and switch the whole listener: refused
    for blank in ["", " "] {
        let refused = listener_request("HTTPS", "off", &["--service", blank, "--reason", "x"]).unwrap_err();
        assert_eq!(refused.to_string(), "name the service: --service NAME");
    }
}

#[test]
fn the_listeners_and_an_answer_print_a_line_each_and_what_else_they_say() {
    let rows = json!([
        {"name": "HTTPS", "state": "on", "address": "0.0.0.0:8443", "detail": "tcp 0.0.0.0:8443 TLS",
            "since": "2026-11-27T10:00:00Z", "cause": "boot", "connections": 3, "pending": null, "lastError": null},
        {"name": "SSH", "state": "off", "address": null, "detail": "ssh-server@enabled is false",
            "cause": "request by operator socket (uid 0): incident", "lastError": "2222 in use\u{1b}[2J",
            "subServiceList": [{"name": "sftp", "on": false, "switchOn": false, "under": null, "underOn": null,
                "built": true}]},
        {"name": "gRPC", "state": "off", "subServiceList": []},
    ]);
    // HTTPS's services: on; off; on by its own switch but under a switch that is off; not in this build; and one that
    // no host said it built (no listeners in the process), with a name that must not drive the terminal
    let mut rows = rows;
    rows[0]["subServiceList"] = json!([
        {"name": "dav", "on": true, "switchOn": true, "under": null, "underOn": null, "built": true},
        {"name": "ci-runner", "on": false, "switchOn": false, "under": null, "underOn": null, "built": true},
        {"name": "mcp", "on": false, "switchOn": true, "under": "llm-facade@enabled", "underOn": false, "built": true},
        {"name": "termws", "on": false, "switchOn": true, "under": null, "underOn": null, "built": false},
        {"name": "notws\u{1b}[2J", "on": true, "switchOn": true, "under": null, "underOn": null, "built": null},
    ]);
    assert_eq!(
        listener_lines(&rows),
        [
            "HTTPS        on           0.0.0.0:8443",
            "    tcp 0.0.0.0:8443 TLS",
            "    since 2026-11-27T10:00:00Z",
            "    by boot",
            "    connections 3",
            "    service dav on",
            "    service ci-runner off",
            "    service mcp off (off while llm-facade@enabled is off)",
            "    service termws off (not in this build)",
            "    service notws?[2J on",
            "SSH          off",
            "    ssh-server@enabled is false",
            "    by request by operator socket (uid 0): incident",
            "    last error: 2222 in use?[2J",
            "    service sftp off",
            "gRPC         off",
        ]
    );
    let answer = json!({
        "message": "HTTP set off; stopped",
        "settingList": [{"selector": "webapp-list/webapp[webroot]@http-listen-enabled", "value": "false",
            "note": "kept in runtime/.env; it applies now"}],
        "outcomeList": [{"name": "HTTP", "action": "stopped", "detail": ""}],
        "noteList": ["No way in over the network is left. The ways back: ..."],
    });
    assert_eq!(
        answer_lines(&answer),
        [
            "HTTP set off; stopped",
            "  webapp-list/webapp[webroot]@http-listen-enabled = false: kept in runtime/.env; it applies now",
            "  HTTP stopped",
            "  No way in over the network is left. The ways back: ...",
        ]
    );
}

/// `moqui operator factor-recovery` prints who may approve each recovery, and a note's control characters as no command to
/// the terminal.
#[test]
fn the_recoveries_print_with_who_approves_them() {
    assert_eq!(recovery_lines(&json!([])), ["No recovery waits for an approval"]);
    let rows = json!([
        {"factorRecoveryId": "100", "username": "kim", "requestedBy": "lee", "verified": "In person",
            "note": "at the desk\u{1b}[2J", "approvers": []},
        {"factorRecoveryId": "101", "username": "sam", "requestedBy": "lee", "verified": "In person", "note": "n",
            "approvers": ["ana", "bo"]},
    ]);
    assert_eq!(
        recovery_lines(&rows),
        [
            "100: kim, asked for by lee",
            "    verified: In person: at the desk?[2J",
            "    no second administrator can approve it: factor-recovery approve ID does",
            "101: sam, asked for by lee",
            "    verified: In person: n",
            "    a second administrator approves it in Admin: ana, bo",
        ]
    );
}

/// `moqui operator surface` prints each section of the role report (plans/archive/Sealed-Secrets.md §3.9 item 6), "none" for an
/// empty one, and a part the server could not read.
#[test]
fn the_surface_report_prints_every_section() {
    let report = json!({
        "package": "lite",
        "features": ["http", "ssh"],
        "notBuilt": [],
        "listeners": [{"name": "HTTPS", "state": "on", "address": "0.0.0.0:8443"}],
        "integrations": [{"name": "Search", "state": "on", "detail": "postgres"}],
        "keyFiles": [{"path": "cert/shop.example.key", "what": "TLS private key (an operator's)"}],
        "envSecrets": [],
        "privilegedAccounts": [{"userGroupId": "ADMIN", "userId": "100", "username": "ann"}],
        "errors": ["privileged accounts: no database"],
    });
    assert_eq!(
        surface_lines(&report),
        [
            "Build: lite",
            "Features: http, ssh",
            "Not built: none",
            "",
            "Listeners:",
            "  HTTPS        on           0.0.0.0:8443",
            "",
            "Integrations:",
            "  Search               on       postgres",
            "",
            "Key files on disk (a secret belongs in the seal's store: moqui operator secret put):",
            "  cert/shop.example.key  TLS private key (an operator's)",
            "",
            "Secrets set in runtime/.env (names only):",
            "  none",
            "",
            "Accounts in privileged groups:",
            "  ADMIN                ann (100)",
            "Not read: privileged accounts: no database",
        ]
    );
}

/// `end-links` asks for the links by default and adds a kind of key by its option; the reason is required.
#[test]
fn an_end_links_command_names_its_kinds_and_its_reason() {
    let links = [
        "sessions",
        "passDelegations",
        "shareLinks",
        "callLinks",
        "factorRecoveries",
        "issuedAccess",
        "portalLinks",
        "otherLinks",
        "mcpTokens",
    ];
    assert_eq!(
        end_links_request(&["--reason", "restored a backup"]).unwrap(),
        json!({"command": "end-links", "kinds": links, "dry_run": false, "reason": "restored a backup"})
    );
    let more = end_links_request(&["--dry-run", "--apps", "--jobs", "--jobs", "--reason", "copy"]).unwrap();
    let kinds: Vec<&str> = links
        .into_iter()
        .chain(["appPasswords", "fastTokens", "jobs"])
        .collect();
    assert_eq!(
        more,
        json!({"command": "end-links", "kinds": kinds, "dry_run": true, "reason": "copy"})
    );
    assert!(end_links_request(&["--dry-run"]).is_err(), "a reason");
    assert!(
        end_links_request(&["--reason", " "]).is_err(),
        "a reason that says something"
    );
    assert!(end_links_request(&["--reason"]).is_err(), "a value missing");
    assert!(
        end_links_request(&["--all", "--reason", "x"]).is_err(),
        "a known option"
    );
}

#[test]
fn an_emergency_rotation_says_which_sessions_it_did_not_end() {
    use super::sessions_not_ended;
    assert_eq!(sessions_not_ended(&json!({"ok": true})), None);
    assert_eq!(
        sessions_not_ended(&json!({"sessionsEnded": 4, "accountsNotEnded": 0})),
        None
    );
    let some = sessions_not_ended(&json!({"sessionsEnded": 4, "accountsNotEnded": 2})).unwrap();
    assert!(
        some.starts_with("The sessions of 2 account(s) were not all ended"),
        "{some}"
    );
    let none = sessions_not_ended(&json!({"sessionsNotEnded": true})).unwrap();
    assert!(none.contains("end-links") && none.contains("invitation"), "{none}");
}

#[test]
fn an_end_links_answer_prints_each_kind_what_failed_and_what_stays() {
    let answer = json!({"ok": true, "dryRun": false, "ended": {
        "revokedCounts": {"issuedAccess": 2, "sessions": 5, "jobs": 1},
        "failedKinds": ["issuedAccess", "portalLinks"],
        "pausedJobNames": ["clean_ArtifactData_daily"],
    }});
    let (lines, failed) = end_links_lines(&answer);
    assert_eq!(
        lines[..6],
        [
            "Ended:",
            "  Sessions: 5",
            "  Mailed passwords, codes and invitations: 2 (not all)",
            "  Service jobs (paused): 1",
            "Paused jobs, to resume after: clean_ArtifactData_daily",
            "Not ended by this command:",
        ]
    );
    // the options that were not given, each with its kinds; --jobs was
    assert_eq!(
        lines[6..10],
        [
            "  not asked for, add --keys: Login and device keys, and MCP grants; SSH keys; Monitor ingest keys; CI runner \
             and deployment tokens",
            "  not asked for, add --apps: App passwords; Fast sign-in tokens",
            "  not asked for, add --phones: Phones; Mesh radios; Shared devices",
            "  not asked for, add --agents: Agent triggers and runs",
        ]
    );
    assert!(lines[10].contains("passwords, second factors"));
    assert_eq!(
        failed,
        [
            "Mailed passwords, codes and invitations",
            "Links to one record (orders, invoices, quotes, cases)"
        ]
    );
    let counted = json!({"ok": true, "dryRun": true, "ended": {"revokedCounts": {"sessions": 0}, "failedKinds": []}});
    let (lines, failed) = end_links_lines(&counted);
    assert_eq!(lines[..2], ["Would end (no record was changed):", "  Sessions: 0"]);
    assert_eq!(lines[7], "  not asked for, add --jobs: Service jobs");
    assert!(failed.is_empty());
}

/// A request that a server refused, or that no server took, was not done; one whose connection ended before the answer
/// may have been.
#[test]
fn a_lost_answer_is_told_from_a_refusal() {
    use std::io::{BufRead as _, Write as _};
    let dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-ask").unwrap();
    let socket = dir.join("s");
    let ask = || super::Transport::Socket(socket.clone()).ask(json!({"command": "recovery-shares-keep"}));
    assert!(matches!(ask(), Err(super::Failed::Refused(_))));
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let server = std::thread::spawn(move || {
        for answer in ["{\"ok\": false, \"error\": \"not kept\"}\n", ""] {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            std::io::BufReader::new(&stream).read_line(&mut line).unwrap();
            (&stream).write_all(answer.as_bytes()).unwrap();
        }
    });
    let Err(super::Failed::Refused(err)) = ask() else {
        panic!("refused");
    };
    assert_eq!(err.to_string(), "not kept");
    assert!(matches!(ask(), Err(super::Failed::Unanswered(_))));
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
