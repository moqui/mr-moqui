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

use super::{answer_lines, listener_lines, listener_request, recovery_lines, surface_lines};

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
