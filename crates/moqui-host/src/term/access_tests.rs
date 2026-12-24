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

use moqui_core::web::RequestVia;

use super::{is_loopback_host, Facts, Place};

fn facts(peer: &str, via: RequestVia, https: bool, headers: &[(&str, &str)]) -> Facts {
    let headers: BTreeMap<String, String> = headers
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    Facts::of(peer.parse().ok(), via, https, "", String::new(), |name| {
        headers.get(name).map(String::as_str)
    })
}

#[test]
fn a_loopback_page_of_the_servers_own_loopback_origin_is_local() {
    let local = facts(
        "127.0.0.1",
        RequestVia::Direct,
        false,
        &[("host", "localhost:8080"), ("origin", "http://localhost:8080")],
    );
    assert_eq!(local.place(), Place::Local);
    let six = facts(
        "::1",
        RequestVia::Direct,
        false,
        &[("host", "[::1]:8080"), ("origin", "http://[::1]:8080")],
    );
    assert_eq!(six.place(), Place::Local);
    let dev = facts(
        "127.0.0.1",
        RequestVia::Direct,
        false,
        &[("host", "app.localhost:8080"), ("origin", "http://app.localhost:8080")],
    );
    assert_eq!(dev.place(), Place::Local);
}

#[test]
fn a_proxy_a_tunnel_another_origin_or_the_edge_is_remote() {
    let remote = Place::Remote {
        secure: false,
        via_edge: false,
    };
    // a tunnel tool or a proxy on this machine: loopback, with another origin or a forwarding header
    let tunnel = facts(
        "127.0.0.1",
        RequestVia::Direct,
        false,
        &[("host", "dev.example.com"), ("origin", "http://dev.example.com")],
    );
    assert_eq!(tunnel.place(), remote);
    let proxied = facts(
        "127.0.0.1",
        RequestVia::Direct,
        false,
        &[
            ("host", "localhost:8080"),
            ("origin", "http://localhost:8080"),
            ("x-forwarded-for", "203.0.113.5"),
        ],
    );
    assert_eq!(proxied.place(), remote);
    // another port of this machine is another origin
    let other_port = facts(
        "127.0.0.1",
        RequestVia::Direct,
        false,
        &[("host", "localhost:8080"), ("origin", "http://localhost:3000")],
    );
    assert!(!other_port.own_origin());
    assert_eq!(other_port.place(), remote);
    // no Origin at all
    assert_eq!(
        facts("127.0.0.1", RequestVia::Direct, false, &[("host", "localhost:8080")]).place(),
        remote
    );
    // a LAN peer over HTTPS
    let lan = facts(
        "192.168.1.20",
        RequestVia::Direct,
        true,
        &[("host", "dev.lan"), ("origin", "https://dev.lan")],
    );
    assert_eq!(
        lan.place(),
        Place::Remote {
            secure: true,
            via_edge: false
        }
    );
    assert!(lan.own_origin());
    let edge = facts(
        "198.51.100.7",
        RequestVia::Edge,
        true,
        &[("host", "dev.example.com"), ("origin", "https://dev.example.com")],
    );
    assert_eq!(
        edge.place(),
        Place::Remote {
            secure: true,
            via_edge: true
        }
    );
}

#[test]
fn an_ssh_tunnel_from_the_edge_naming_loopback_is_remote() {
    let local: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    assert_eq!(Facts::over_ssh(local, false).place(), Place::Local);
    // the edge node names the client; loopback there is not this machine (SEC-CLU-01)
    assert_eq!(
        Facts::over_ssh(local, true).place(),
        Place::Remote {
            secure: true,
            via_edge: true
        }
    );
    let forwarded = facts(
        "127.0.0.1",
        RequestVia::Edge,
        false,
        &[("host", "localhost:8080"), ("origin", "http://localhost:8080")],
    );
    assert!(matches!(forwarded.place(), Place::Remote { via_edge: true, .. }));
}

#[test]
fn the_node_in_process_is_local() {
    let node = facts("127.0.0.1", RequestVia::InProcess, false, &[("host", "moqui.node")]);
    assert_eq!(node.place(), Place::Local);
}

#[test]
fn loopback_names() {
    for host in [
        "localhost",
        "LOCALHOST",
        "x.localhost",
        "127.0.0.1",
        "127.1.2.3",
        "[::1]",
        "::1",
    ] {
        assert!(is_loopback_host(host), "{host}");
    }
    for host in ["localhost.example.com", "10.0.0.1", "example.com", "0.0.0.0"] {
        assert!(!is_loopback_host(host), "{host}");
    }
}

use super::{check, offered, Refusal, Switches};
use crate::term::session::Kind;

const ON: Switches = Switches {
    command: true,
    host: true,
    thread: true,
    remote: false,
    reauth_millis: 3_600_000,
};

fn local() -> Facts {
    facts(
        "127.0.0.1",
        RequestVia::Direct,
        false,
        &[("host", "localhost:8080"), ("origin", "http://localhost:8080")],
    )
}

#[test]
fn the_command_line_needs_its_switch_and_its_permission() {
    let all = |_: &str| true;
    let none = |_: &str| false;
    let shell_only = |permission: &str| permission == "SSH_SHELL";
    let recent = |_: i64| true;
    assert_eq!(
        check(ON, Kind::Apps, &local(), &none, &recent),
        Ok(()),
        "the apps need nothing"
    );
    assert_eq!(check(ON, Kind::Command, &local(), &all, &recent), Ok(()));
    assert_eq!(
        check(ON, Kind::Command, &local(), &none, &recent),
        Err(Refusal::NotAvailable)
    );
    let off = Switches { command: false, ..ON };
    assert_eq!(
        check(off, Kind::Command, &local(), &all, &recent),
        Err(Refusal::NotAvailable),
        "not a dev instance"
    );
    assert_eq!(
        check(ON, Kind::Host, &local(), &shell_only, &recent),
        Err(Refusal::NotAvailable),
        "SSH_SHELL alone"
    );
    assert_eq!(offered(ON, &local(), &shell_only), vec![Kind::Apps, Kind::Command]);
    assert_eq!(
        offered(off, &local(), &all),
        if cfg!(all(feature = "devtools", unix)) {
            vec![Kind::Apps, Kind::Host]
        } else {
            vec![Kind::Apps]
        }
    );
}

#[test]
fn another_origin_is_refused_whatever_allow_origins_says() {
    let all = |_: &str| true;
    let recent = |_: i64| true;
    let other = facts(
        "127.0.0.1",
        RequestVia::Direct,
        false,
        &[("host", "localhost:8080"), ("origin", "http://localhost:3000")],
    );
    assert_eq!(
        check(ON, Kind::Command, &other, &all, &recent),
        Err(Refusal::NotAvailable)
    );
    let none = facts("127.0.0.1", RequestVia::Direct, false, &[("host", "localhost:8080")]);
    assert_eq!(
        check(ON, Kind::Command, &none, &all, &recent),
        Err(Refusal::NotAvailable),
        "no Origin"
    );
    let node = facts("127.0.0.1", RequestVia::InProcess, false, &[("host", "moqui.node")]);
    assert_eq!(
        check(ON, Kind::Command, &node, &all, &recent),
        Ok(()),
        "the node in process"
    );
}

#[test]
fn from_elsewhere_it_takes_remote_https_and_a_recent_sign_in() {
    let all = |_: &str| true;
    let recent = |_: i64| true;
    let stale = |_: i64| false;
    let lan_http = facts(
        "192.168.1.20",
        RequestVia::Direct,
        false,
        &[("host", "dev.lan:8080"), ("origin", "http://dev.lan:8080")],
    );
    let lan_https = facts(
        "192.168.1.20",
        RequestVia::Direct,
        true,
        &[("host", "dev.lan"), ("origin", "https://dev.lan")],
    );
    assert_eq!(
        check(ON, Kind::Command, &lan_https, &all, &recent),
        Err(Refusal::NotAvailable),
        "remote is off"
    );
    let remote = Switches { remote: true, ..ON };
    assert_eq!(
        check(remote, Kind::Command, &lan_http, &all, &recent),
        Err(Refusal::NotAvailable),
        "plain http"
    );
    assert_eq!(
        check(remote, Kind::Command, &lan_https, &all, &stale),
        Err(Refusal::ReauthRequired)
    );
    assert_eq!(check(remote, Kind::Command, &lan_https, &all, &recent), Ok(()));
    // a stale sign-in does not hide the kind; opening it asks
    assert!(offered(remote, &lan_https, &all).contains(&Kind::Command));
}

#[test]
fn a_listing_with_no_origin_is_taken_as_its_own() {
    let get = facts("127.0.0.1", RequestVia::Direct, false, &[("host", "localhost:8080")]);
    assert_eq!(get.clone().listing().place(), Place::Local);
    let six = facts("::1", RequestVia::Direct, false, &[("host", "[::1]:8080")]);
    assert_eq!(six.listing().place(), Place::Local);
    assert_ne!(get.place(), Place::Local, "opening carries its origin");
}

/// The Desktop app as a client of a server on its own machine: its requests come from loopback with a device key and no
/// origin, so they are not local, and the listing offers what opening allows (it offered the command line, then
/// refused it).
#[test]
fn a_device_keys_listing_offers_what_it_may_open() {
    let all = |_: &str| true;
    let app = facts(
        "127.0.0.1",
        RequestVia::Direct,
        false,
        &[("host", "localhost:8091"), ("login_key", "k")],
    );
    let listed = app.clone().listing();
    assert_ne!(listed.place(), Place::Local);
    assert_eq!(offered(ON, &listed, &all), vec![Kind::Apps]);
    assert_eq!(
        check(ON, Kind::Command, &app, &all, &|_| true),
        Err(Refusal::NotAvailable)
    );
}

#[test]
fn a_device_key_with_no_origin_is_taken_and_its_place_is_its_peers() {
    let all = |_: &str| true;
    let recent = |_: i64| true;
    let app = facts(
        "198.51.100.4",
        RequestVia::Direct,
        true,
        &[("host", "dev.example.com"), ("login_key", "k")],
    );
    assert_eq!(
        app.place(),
        Place::Remote {
            secure: true,
            via_edge: false
        }
    );
    let remote = Switches { remote: true, ..ON };
    assert_eq!(check(remote, Kind::Command, &app, &all, &recent), Ok(()));
    assert_eq!(
        check(remote, Kind::Command, &app, &all, &|_| false),
        Err(Refusal::ReauthRequired)
    );
    // a key with another site's Origin is still refused
    let other = facts(
        "198.51.100.4",
        RequestVia::Direct,
        true,
        &[
            ("host", "dev.example.com"),
            ("login_key", "k"),
            ("origin", "https://evil.example"),
        ],
    );
    assert_eq!(
        check(remote, Kind::Command, &other, &all, &recent),
        Err(Refusal::NotAvailable)
    );
}

/// SEC-FIL-65: a terminal switch is on for `true`, on a dev instance only for `dev` or nothing, and off for `false` and
/// for any other value, so a typo never opens the command line or host sessions.
#[test]
fn a_switch_is_on_only_for_true_or_dev_on_a_dev_instance() {
    for dev_instance in [false, true] {
        assert_eq!(super::switch_on(None, dev_instance), dev_instance);
        assert_eq!(super::switch_on(Some("dev"), dev_instance), dev_instance);
        assert!(super::switch_on(Some("true"), dev_instance));
        assert!(!super::switch_on(Some("false"), dev_instance));
        for typo in ["ture", "yes", "on", "TRUE", "1", ""] {
            assert!(!super::switch_on(Some(typo), dev_instance), "{typo}");
        }
    }
}

/// A chat command's line (plans/archive/Chat-Mesh.md §4.5) meets the prompt's own gates: the switch and `SSH_SHELL`,
/// with no place to check.
#[test]
#[cfg(feature = "devtools")]
fn a_chat_line_needs_the_command_line_switch_and_ssh_shell() {
    let switches = super::Switches {
        command: true,
        host: false,
        thread: false,
        remote: false,
        reauth_millis: 3_600_000,
    };
    let shell = |permission: &str| permission == super::COMMAND_PERMISSION;
    let none = |_: &str| false;
    assert_eq!(super::check_chat(switches, &shell), Ok(()));
    assert_eq!(super::check_chat(switches, &none), Err(super::Refusal::NotAvailable));
    let off = super::Switches {
        command: false,
        ..switches
    };
    assert_eq!(super::check_chat(off, &shell), Err(super::Refusal::NotAvailable));
}

/// ASVS 8.3.2: an open command line or shell is asked about again while it is open. It goes on while its user holds the
/// kind's permission, and not once the permission or the account ends, or for a user who never held it.
#[test]
fn an_open_session_ends_with_the_permission_it_was_opened_by() {
    use moqui_lib::object::Value;
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><terminal command-line="true" host-sessions="true"/></moqui-conf>"#,
    );
    let facade = moqui_core::testing::open();
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    let write = |entity: &str, fields: &[(&str, Value)], update: bool| {
        let _authz = context.disable_authz();
        let mut row = facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(*name, value.clone());
        }
        if update {
            row.update(&facade).unwrap();
        } else {
            row.create(&facade).unwrap();
        }
    };
    let text = |value: &str| Value::string(value);
    let long_ago = moqui_core::user::stamp_value(1);
    let past = moqui_core::user::stamp_value(moqui_core::user::now_millis() - 1_000);
    for user in ["ada", "bob"] {
        let fields = [("userId", text(user)), ("username", text(user))];
        write("moqui.security.UserAccount", &fields, false);
    }
    let member = [
        ("userGroupMemberId", text("M1")),
        ("userGroupId", text("OPERATORS")),
        ("userId", text("ada")),
        ("fromDate", long_ago.clone()),
    ];
    write("moqui.security.UserGroupMember", &member, false);
    let grant = |id: &str, permission: &str, ended: bool| {
        let mut fields = vec![
            ("userGroupPermissionId", text(id)),
            ("userGroupId", text("OPERATORS")),
            ("userPermissionId", text(permission)),
            ("fromDate", long_ago.clone()),
        ];
        if ended {
            fields.push(("thruDate", past.clone()));
        }
        write("moqui.security.UserGroupPermission", &fields, ended);
    };
    grant("G1", super::HOST_PERMISSION, false);
    grant("G2", super::COMMAND_PERMISSION, false);
    let open = |kind: Kind, user: &str| super::still_open_to(context.factory(), kind, user).unwrap();
    let (host, command) = (super::built_with(Kind::Host), super::built_with(Kind::Command));
    assert_eq!(open(Kind::Host, "ada"), host);
    assert_eq!(open(Kind::Command, "ada"), command);
    assert!(!open(Kind::Host, "bob") && !open(Kind::Host, "nobody"));

    grant("G1", super::HOST_PERMISSION, true);
    assert!(!open(Kind::Host, "ada"), "its permission ended");
    assert_eq!(open(Kind::Command, "ada"), command, "the other's did not");

    let closed = [("userId", text("ada")), ("disabled", text("Y"))];
    write("moqui.security.UserAccount", &closed, true);
    assert!(!open(Kind::Command, "ada"), "the account was closed");
}

/// The command line, a host session and a thread terminal ask a browser and a device's node for the recent sign-in as they
/// are opened, on the server's own machine too; an SSH connection signed in for it, the Desktop app in process is its
/// user's program, and the apps terminal runs no code. (That they stay open afterwards: moqui-core
/// `service/recent_auth_tests.rs`.)
#[test]
fn what_runs_code_on_the_server_asks_for_a_recent_sign_in_as_it_is_opened() {
    use super::{check_opened, Kind, Refusal};
    let page = |via| {
        facts(
            "127.0.0.1",
            via,
            false,
            &[("host", "localhost:8080"), ("origin", "http://localhost:8080")],
        )
    };
    let local = page(RequestVia::Direct);
    let five_minutes = std::cell::Cell::new(0);
    let old = |millis: i64| {
        five_minutes.set(millis);
        false
    };
    let in_process = page(RequestVia::InProcess);
    let ssh = Facts {
        ssh: true,
        ..local.clone()
    };
    for kind in [Kind::Command, Kind::Host, Kind::Thread] {
        five_minutes.set(0);
        assert_eq!(
            check_opened(kind, &local, &old),
            Err(Refusal::ReauthRequired),
            "{kind:?}"
        );
        assert_eq!(five_minutes.get(), 300_000);
        assert_eq!(check_opened(kind, &local, &|_| true), Ok(()), "{kind:?}");
        assert_eq!(check_opened(kind, &in_process, &old), Ok(()), "{kind:?}");
        assert_eq!(check_opened(kind, &ssh, &old), Ok(()), "{kind:?}");
    }
    assert_eq!(check_opened(Kind::Apps, &local, &old), Ok(()));
}
