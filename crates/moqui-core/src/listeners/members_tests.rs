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

use std::time::Duration;

use super::*;
use crate::listeners::{install, Applied, Cause, ListenerControl, Outcome, ReconcileRequest};

/// HTTPS on, SSH on at 127.0.0.1, gRPC off: what the changes here start from.
const CONF: &str = r#"<moqui-conf>
    <webapp-list><webapp name="webroot" http-listen-enabled="false" http-listen-port="8080" https-listen-enabled="true"
        https-listen-port="8443" grpc-listen-enabled="false" grpc-listen-port="4317" http-bind="" trusted-proxies=""/>
    </webapp-list>
    <ssh-server enabled="true" port="2222" host="127.0.0.1" access="open"/>
</moqui-conf>"#;

/// The cluster key a test signs with, and another cluster's.
const KEY: [u8; 32] = [3; 32];
const OTHER_KEY: [u8; 32] = [4; 32];
/// A clock reading the tests' messages are made at.
const NOW: i64 = 1_800_000_000_000;

fn user() -> Actor {
    Actor::User {
        username: "admin".to_string(),
        user_id: Some("ADMIN_USER".to_string()),
        origin: None,
    }
}

/// The message of a change of `listener` that writes `settings`, made on member `M1` by admin at [`NOW`], unsigned.
fn message(listener: &str, service: Option<&str>, settings: &[(&'static str, String)]) -> MemberChange {
    MemberChange {
        change_id: "c-1".to_string(),
        from: "M1".to_string(),
        issued_at: NOW,
        user: "admin".to_string(),
        listener: listener.to_string(),
        service: service.map(str::to_string),
        settings: settings
            .iter()
            .map(|(selector, value)| ((*selector).to_string(), value.clone()))
            .collect(),
        reason: "incident 12".to_string(),
        persist: true,
        end_now: false,
        confirm_public_http: true,
        confirm_dependents: false,
        signature: String::new(),
    }
}

/// [`message`] signed with [`KEY`].
fn signed(listener: &str, service: Option<&str>, settings: &[(&'static str, String)]) -> MemberChange {
    let mut message = message(listener, service, settings);
    message.sign(&KEY);
    message
}

/// Every change a person can make of a listener: on with a port, an address and its own settings where it has them,
/// and off with a reason; and every carried service turned on and off.
fn every_change() -> Vec<Change> {
    let mut changes = Vec::new();
    for entry in &SWITCHES {
        let on = Change {
            port: entry.port().map(|_| "2601".to_string()),
            host: host_selector(entry.name).map(|_| "127.0.0.1".to_string()),
            settings: OWN_SETTINGS
                .iter()
                .filter(|own| own.listener == entry.name)
                .map(|own| (own.name.to_string(), own.values[1].to_string()))
                .collect(),
            ..Change::new(entry.name, true)
        };
        let off = Change {
            reason: "incident 12".to_string(),
            ..Change::new(entry.name, false)
        };
        changes.extend([on, off]);
    }
    for service in &SUB_SERVICES {
        let listener = service.listeners[0];
        changes.push(Change {
            service: Some(service.name.to_string()),
            ..Change::new(listener, true)
        });
        changes.push(Change {
            service: Some(service.name.to_string()),
            reason: "incident 12".to_string(),
            ..Change::new(listener, false)
        });
    }
    changes
}

/// A change for every member travels as the selectors and values it writes, signed: the message reads back as it was
/// written with its signature good, and a receiving member takes it back to the same change, which writes the same
/// settings in the same order, for every listener (switch, port, address, SSH's access) and every carried service, on
/// and off; never with `confirmLockout`, which does not travel.
#[test]
fn a_change_for_all_members_travels_signed_as_its_settings_and_comes_back_the_same_change() {
    for change in every_change() {
        let settings = written(&change).unwrap_or_else(|refusal| panic!("{change:?}: {}", refusal.message));
        let sent = signed(&change.name, change.service.as_deref(), &settings);
        let read = MemberChange::from_json(&sent.to_json()).unwrap();
        assert_eq!(read, sent);
        assert!(read.signed_by(&KEY), "{change:?}");
        assert_eq!(read.asked_on(), Some(change.enabled), "{change:?}");
        let back = read.to_change().unwrap_or_else(|err| panic!("{change:?}: {err}"));
        assert_eq!(back.name, change.name);
        assert_eq!(back.enabled, change.enabled);
        assert_eq!(back.service, change.service);
        assert_eq!(
            (
                back.persist,
                back.confirm_public_http,
                back.end_now,
                back.confirm_lockout
            ),
            (true, true, false, false)
        );
        assert_eq!(back.reason, "incident 12");
        assert!(!back.all_members, "a received change is not published again");
        let again = written(&back).unwrap();
        assert_eq!(again, settings, "{change:?}");
    }
}

/// The signature binds every field to the cluster's key: a message changed in any field after it was signed (its id,
/// the member it came from, its time, its settings, a flag), one signed with another key, and one unsigned are not
/// this cluster's.
#[test]
fn the_signature_binds_the_change_its_id_its_member_and_its_time_to_the_cluster_key() {
    let settings = written(&Change::new("SSH", true)).unwrap();
    let good = signed("SSH", None, &settings);
    assert!(good.signed_by(&KEY));
    assert!(!good.signed_by(&OTHER_KEY));
    assert!(!message("SSH", None, &settings).signed_by(&KEY), "unsigned");
    let changed: [fn(&mut MemberChange); 7] = [
        |message| message.change_id = "c-2".to_string(),
        |message| message.from = "M2".to_string(),
        |message| message.issued_at += 1,
        |message| message.settings[0].1 = "false".to_string(),
        |message| message.reason.push('!'),
        |message| message.confirm_dependents = true,
        |message| message.service = Some(String::new()),
    ];
    for change in changed {
        let mut forged = good.clone();
        change(&mut forged);
        assert!(!forged.signed_by(&KEY), "{forged:?}");
    }
    let mut garbled = good.clone();
    garbled.signature = "zz".repeat(32);
    assert!(!garbled.signed_by(&KEY));
}

/// What a member takes, before its worker: a body in shape, signed by this cluster's key, made within the last two
/// minutes (and not more than one ahead), not made here and not applied already; seen ids are only read here (the
/// worker marks one once its sender's membership is checked).
#[test]
fn a_member_queues_only_a_recent_change_signed_by_its_cluster_that_it_did_not_make_or_apply() {
    let settings = written(&Change::new("SSH", true)).unwrap();
    let body = signed("SSH", None, &settings).to_json();
    let seen = Seen::default();
    let refused = |received: Received, what: &str| match received {
        Received::Refuse(why) => assert!(why.contains(what), "{why}"),
        other => panic!("{other:?}"),
    };
    assert!(
        matches!(decide(&body, "M2", Some(&KEY), NOW, &seen), Received::Queue(change) if change.change_id == "c-1")
    );
    assert!(!seen.contains("c-1"), "queueing marks nothing");
    assert_eq!(decide(&body, "M1", Some(&KEY), NOW, &seen), Received::Skip("made here"));
    refused(decide(&body, "M2", Some(&OTHER_KEY), NOW, &seen), "not this cluster's");
    refused(decide(&body, "M2", None, NOW, &seen), "no cluster key");
    let unsigned = message("SSH", None, &settings).to_json();
    refused(decide(&unsigned, "M2", Some(&KEY), NOW, &seen), "signature is missing");
    refused(decide(&body, "M2", Some(&KEY), NOW + MAX_AGE_MS + 1, &seen), "outside");
    refused(
        decide(&body, "M2", Some(&KEY), NOW - MAX_AHEAD_MS - 1, &seen),
        "outside",
    );
    assert!(matches!(
        decide(&body, "M2", Some(&KEY), NOW + MAX_AGE_MS, &seen),
        Received::Queue(_)
    ));
    refused(
        decide(&json!({"changeId": "c-2"}), "M2", Some(&KEY), NOW, &seen),
        "issuedAt",
    );
    assert!(seen.first("c-1"));
    assert_eq!(
        decide(&body, "M2", Some(&KEY), NOW, &seen),
        Received::Skip("applied already")
    );
}

/// A member's worker takes the changes in the order they came, one worker at a time, and at most [`INBOX_MAX`] wait:
/// one more is dropped.
#[test]
fn the_inbox_keeps_the_order_and_drops_past_its_bound() {
    let settings = written(&Change::new("SSH", true)).unwrap();
    let inbox = Inbox::default();
    let numbered = |n: usize| MemberChange {
        change_id: format!("c-{n}"),
        ..message("SSH", None, &settings)
    };
    assert_eq!(inbox.push(numbered(0)), Pushed::Start);
    for n in 1..INBOX_MAX {
        assert_eq!(inbox.push(numbered(n)), Pushed::Waits);
    }
    assert_eq!(inbox.push(numbered(INBOX_MAX)), Pushed::Full);
    for n in 0..INBOX_MAX {
        assert_eq!(inbox.next().map(|change| change.change_id), Some(format!("c-{n}")));
    }
    assert_eq!(inbox.next(), None, "the worker's turn is over");
    assert_eq!(
        inbox.push(numbered(0)),
        Pushed::Start,
        "the next change starts one again"
    );
}

/// No setting a change writes is a secret (switches, ports, addresses, SSH's access and the services' switches), so a
/// cluster message never carries one; and were one ever named, `allMembers` refuses it, naming the setting.
#[test]
fn no_change_carries_a_secret_and_one_that_did_would_be_refused() {
    for change in every_change() {
        for (selector, _) in written(&change).unwrap() {
            assert!(!conf_env::selector_secret(selector), "{selector} is a secret");
        }
    }
    let secret = [("entity-facade@crypt-pass", "x".to_string())];
    let refusal = refused_for_all("SSH", &secret, false).unwrap();
    assert_eq!(refusal.kind, RefusalKind::Invalid);
    assert!(
        refusal
            .message
            .contains("allMembers carries no secret, and entity-facade@crypt-pass is one"),
        "{}",
        refusal.message
    );
}

/// An address goes to every member only when it is none, every address or loopback: any other is one machine's own,
/// which every other member would keep and fail to bind, and boot with at its next start.
#[test]
fn all_members_takes_no_address_of_one_machine() {
    let moved = |name: &str, host: &str| {
        written(&Change {
            host: Some(host.to_string()),
            ..Change::new(name, true)
        })
        .unwrap()
    };
    for (name, host) in [
        ("HTTPS", "10.0.0.5"),
        ("HTTP", "192.0.2.7"),
        ("gRPC", "2001:db8::1"),
        ("SSH", "10.1.2.3"),
        ("SSH", "ssh.example.com"),
        ("SMTP", "mail.example.com"),
    ] {
        let refusal = refused_for_all(name, &moved(name, host), false).unwrap_or_else(|| panic!("{name} {host}"));
        assert!(
            refusal
                .message
                .starts_with("allMembers takes no address of one machine")
                && refusal.message.contains(host),
            "{}",
            refusal.message
        );
    }
    for (name, host) in [
        ("HTTPS", ""),
        ("HTTPS", "0.0.0.0"),
        ("HTTP", "::"),
        ("gRPC", "127.0.0.1"),
        ("SSH", "localhost"),
        ("SMTP", "::1"),
    ] {
        assert_eq!(
            refused_for_all(name, &moved(name, host), false),
            None,
            "{name} {host:?}"
        );
    }
}

/// `allMembers` is refused from the operator socket (this server's own way back) and for the cluster listener, before
/// the change is checked; and for SSH turned off or moved while the members reach each other over SSH, the cluster
/// listener in effect, while SSH turned on, its access set or a service carried on it still goes to every member.
#[test]
fn all_members_is_refused_for_the_cluster_listener_and_from_the_operator_socket() {
    let cluster = refused_before("cluster", &user()).unwrap();
    assert!(
        cluster
            .message
            .starts_with("allMembers is refused for the cluster listener"),
        "{}",
        cluster.message
    );
    let operator = refused_before("SSH", &Actor::Operator { uid: 7 }).unwrap();
    assert!(
        operator.message.contains("not taken from the operator socket"),
        "{}",
        operator.message
    );
    assert_eq!(refused_before("SSH", &user()), None);

    let off = written(&Change {
        reason: "incident".to_string(),
        ..Change::new("SSH", false)
    })
    .unwrap();
    let refusal = refused_for_all("SSH", &off, true).unwrap();
    assert!(
        refusal.message.contains("while the cluster's transport is SSH"),
        "{}",
        refusal.message
    );
    assert_eq!(refused_for_all("SSH", &off, false), None);
    let moved = written(&Change {
        port: Some("2223".to_string()),
        ..Change::new("SSH", true)
    })
    .unwrap();
    assert!(refused_for_all("SSH", &moved, true).is_some());
    let on = written(&Change {
        settings: BTreeMap::from([("access".to_string(), "key".to_string())]),
        ..Change::new("SSH", true)
    })
    .unwrap();
    assert_eq!(refused_for_all("SSH", &on, true), None);
    // a service carried on SSH turned off is not the cluster's channel
    let sftp = written(&Change {
        service: Some("sftp".to_string()),
        reason: "incident".to_string(),
        ..Change::new("SSH", false)
    })
    .unwrap();
    assert_eq!(refused_for_all("SSH", &sftp, true), None);
    let https = written(&Change {
        reason: "incident".to_string(),
        ..Change::new("HTTPS", false)
    })
    .unwrap();
    assert_eq!(refused_for_all("HTTPS", &https, true), None);

    // through a change: refused and audited, nothing kept
    let ec = ExecutionContextFactory::test_context_with_conf(CONF);
    let for_all = |name: &str| Change {
        all_members: true,
        persist: false,
        ..Change::new(name, true)
    };
    let refused = super::super::change(ec.factory(), &for_all("Cluster"), &user()).unwrap_err();
    assert_eq!(refused.kind, RefusalKind::Invalid);
    assert!(refused.message.contains("cluster listener"), "{}", refused.message);
    let refused = super::super::change(ec.factory(), &for_all("gRPC"), &Actor::Operator { uid: 7 }).unwrap_err();
    assert!(refused.message.contains("operator socket"), "{}", refused.message);
    assert_eq!(
        ec.factory()
            .conf_value("webapp-list/webapp[webroot]@grpc-listen-enabled")
            .map(|found| found.value)
            .as_deref(),
        Some("false")
    );
}

/// A message is read only in its shape and within its bounds, with no control character in what goes on the audit
/// log, and a receiving member takes back to a change only the settings a change of that listener writes, each once,
/// with its switch.
#[test]
fn a_message_out_of_shape_or_naming_another_setting_is_refused() {
    let settings = written(&Change::new("SSH", true)).unwrap();
    let good = signed("SSH", None, &settings).to_json();
    let without = |name: &str| {
        let mut body = good.clone();
        body.as_object_mut().unwrap().remove(name);
        MemberChange::from_json(&body).unwrap_err()
    };
    assert_eq!(without("changeId"), "changeId is missing");
    assert_eq!(without("from"), "from is missing");
    assert_eq!(without("user"), "user is missing");
    assert_eq!(without("settings"), "settings is not a list");
    assert!(without("issuedAt").contains("issuedAt"));
    let with = |name: &str, value: Json| {
        let mut body = good.clone();
        body[name] = value;
        MemberChange::from_json(&body)
    };
    assert!(with("changeId", json!("a b")).unwrap_err().contains("letters, digits"));
    assert!(with("settings", json!([])).unwrap_err().contains("1 to 8"));
    assert!(with("reason", json!("x".repeat(501)))
        .unwrap_err()
        .contains("longer than 500"));
    assert!(with("endNow", json!("yes")).unwrap_err().contains("not true or false"));
    assert!(with("settings", json!([{"selector": "ssh-server@enabled"}]))
        .unwrap_err()
        .contains("value is not text"));
    // a line break or a terminal escape in what the audit log names is refused, field by field
    for name in ["user", "from", "listener", "service", "reason"] {
        for bad in ["admin\nListener HTTPS changed by root", "a\u{1b}[2Jb"] {
            let refused = with(name, json!(bad)).unwrap_err();
            assert_eq!(refused, format!("{name} holds a control character"));
        }
    }
    assert!(with(
        "settings",
        json!([{"selector": "ssh-server@enabled", "value": "true\n"}])
    )
    .unwrap_err()
    .contains("no control character"));
    // a flag left out is false, persist true
    let mut body = good.clone();
    for name in ["persist", "endNow", "confirmPublicHttp"] {
        body.as_object_mut().unwrap().remove(name);
    }
    let read = MemberChange::from_json(&body).unwrap();
    assert!(read.persist && !read.end_now && !read.confirm_public_http);

    let named = |listener: &str, service: Option<&str>, settings: &[(&'static str, &str)]| {
        let settings: Vec<(&'static str, String)> = settings
            .iter()
            .map(|(selector, value)| (*selector, (*value).to_string()))
            .collect();
        message(listener, service, &settings).to_change().unwrap_err()
    };
    assert!(named("FTP", None, &[("ssh-server@enabled", "true")]).contains("no listener here is named \"FTP\""));
    assert!(named(
        "SSH",
        None,
        &[("ssh-server@enabled", "true"), ("entity-facade@crypt-pass", "x")]
    )
    .contains("entity-facade@crypt-pass is not a setting a change of SSH writes"));
    assert!(named("SSH", None, &[("ssh-server@enabled", "yes")]).contains("written true or false"));
    assert!(named("SSH", None, &[("ssh-server@port", "2223")]).contains("does not name SSH's switch"));
    assert!(named(
        "SSH",
        None,
        &[("ssh-server@enabled", "true"), ("ssh-server@enabled", "false")]
    )
    .contains("named twice"));
    assert!(named("HTTPS", Some("sftp"), &[("ssh-server@sftp-enabled", "false")])
        .contains("HTTPS carries no service \"sftp\""));
    assert!(
        named("HTTPS", Some("dav"), &[("ssh-server@enabled", "false")]).contains("is not the switch of HTTPS's dav")
    );
}

/// A member applies each change once, by its id; ids age out past the newest 256.
#[test]
fn each_change_id_is_kept_once_and_ages_out() {
    let seen = Seen::default();
    assert!(!seen.contains("old"));
    assert!(seen.first("old"));
    assert!(seen.contains("old"));
    assert!(!seen.first("old"));
    for n in 0..SEEN_KEPT {
        assert!(seen.first(&format!("id-{n}")));
    }
    assert!(!seen.contains("old"));
    assert!(seen.first("old"), "aged out past the newest {SEEN_KEPT}");
}

fn row(name: &str, state: State, address: Option<&str>) -> ListenerInfo {
    ListenerInfo {
        name: name.to_string(),
        state,
        since: Some(jiff::Timestamp::now()),
        cause: Some("boot".to_string()),
        address: address.map(str::to_string),
        live: true,
        pending: None,
        last_error: None,
        connections: Some(3),
        dependents: Vec::new(),
        selectors: Vec::new(),
    }
}

/// The summary names each switched listener that is not off, in the startup report's order whatever the rows' order,
/// with its port while it is bound: compact, and stable, as it ignores the time, cause, detail and connections; the
/// cluster port and what the build leaves out are not named; with every one off it says so; it is never longer than
/// the row's field.
#[test]
fn the_summary_names_each_listener_not_off_with_its_port_in_a_stable_order() {
    let rows = vec![
        row("SSH", State::on("tcp 127.0.0.1:2222"), Some("127.0.0.1:2222")),
        row("Cluster", State::on("tls 0.0.0.0:8444"), Some("0.0.0.0:8444")),
        row("HTTP", State::off("its switch is false"), None),
        row("TURN", State::NotBuilt, None),
        row("XMPP", State::Skipped("5222 busy".to_string()), None),
        row("SMTP", State::failed("2525 in use"), Some("127.0.0.1:2525")),
        row("HTTPS", State::on("tls [::]:8443"), Some("[::]:8443")),
    ];
    let summary = summary_of(&rows, &[]);
    assert_eq!(summary, "HTTPS on 8443; SSH on 2222; SMTP failed; XMPP skipped");
    let mut later = rows.clone();
    later.reverse();
    for row in &mut later {
        row.since = Some(jiff::Timestamp::now());
        row.cause = Some("request by admin".to_string());
        row.connections = Some(40);
    }
    later[0].state = State::on("tcp 127.0.0.1:2222 (another detail)");
    assert_eq!(
        summary_of(&later, &[]),
        summary,
        "only a state or a bound port changes it"
    );
    let off: Vec<ListenerInfo> = SWITCHES
        .iter()
        .map(|entry| row(entry.name, State::off("its switch is false"), None))
        .collect();
    assert_eq!(summary_of(&off, &[]), NONE_ON);
    assert_eq!(summary_of(&[], &[]), NONE_ON);
    let every: Vec<ListenerInfo> = SWITCHES
        .iter()
        .map(|entry| row(entry.name, State::on("tcp"), Some("[2001:db8::1]:65535")))
        .collect();
    let long = summary_of(&every, &[]);
    assert!(long.chars().count() <= SUMMARY_MAX, "{long}");
    assert!(
        long.starts_with("HTTP on 65535; HTTPS on 65535; gRPC on 65535"),
        "{long}"
    );
}

/// After the listeners come the carried services not as shipped, in the services' order whatever the order given, `+`
/// for one turned on and `-` for one turned off; with every listener off [`NONE_ON`] stays a part of its own; and the
/// one cap holds over both parts.
#[test]
fn the_summary_names_the_carried_services_not_as_shipped_after_the_listeners() {
    let rows = vec![
        row("HTTPS", State::on("tls [::]:8443"), Some("[::]:8443")),
        row("SSH", State::on("tcp 127.0.0.1:2222"), Some("127.0.0.1:2222")),
    ];
    assert_eq!(
        summary_of(&rows, &[("mcp", true), ("sftp", false)]),
        "HTTPS on 8443; SSH on 2222; -sftp; +mcp"
    );
    let off: Vec<ListenerInfo> = SWITCHES
        .iter()
        .map(|entry| row(entry.name, State::off("its switch is false"), None))
        .collect();
    assert_eq!(summary_of(&off, &[("dav", false)]), "none on; -dav");
    let every: Vec<ListenerInfo> = SWITCHES
        .iter()
        .map(|entry| row(entry.name, State::on("tcp"), Some("[2001:db8::1]:65535")))
        .collect();
    let services: Vec<(&str, bool)> = SUB_SERVICES.iter().map(|service| (service.name, true)).collect();
    let long = summary_of(&every, &services);
    assert_eq!(long.chars().count(), SUMMARY_MAX, "{long}");
    assert!(long.ends_with('…'), "{long}");
    assert!(long.starts_with("HTTP on 65535;"), "{long}");
    assert!(long.contains("; +tui; +sftp"), "{long}");
}

/// A registry that answers the rows it is given and keeps the passes it was asked for.
#[derive(Default)]
struct Rows(Mutex<Vec<ListenerInfo>>, Mutex<Vec<String>>);

impl ListenerControl for Rows {
    fn listeners(&self) -> Vec<ListenerInfo> {
        lock(&self.0).clone()
    }

    fn reconcile(&self, request: ReconcileRequest, _wait: Duration) -> Result<Vec<Outcome>, String> {
        lock(&self.1).push(request.cause.to_string());
        Ok(Vec::new())
    }

    fn reconcile_later(&self, request: ReconcileRequest, _delay: Duration) {
        lock(&self.1).push(format!("later {}", request.cause));
    }

    fn check_port(&self, _name: &str, _host: Option<&str>, _port: u16) -> Result<(), String> {
        Ok(())
    }
}

/// A factory's summary is its registry's snapshot summed up; none without a registry (no listeners in this process).
#[test]
fn a_members_summary_comes_from_its_registrys_snapshot() {
    let ec = ExecutionContextFactory::test_context_with_conf(CONF);
    assert_eq!(summary(ec.factory()), None);
    let rows = Arc::new(Rows::default());
    *lock(&rows.0) = vec![row("SSH", State::on("tcp"), Some("127.0.0.1:2222"))];
    install(ec.factory(), Arc::clone(&rows) as Arc<dyn ListenerControl>);
    assert_eq!(summary(ec.factory()).as_deref(), Some("SSH on 2222"));
}

/// A member's summary names each carried service its host built whose own switch is not as shipped: SFTP turned off,
/// MCP turned on (by its own switch, though the LLM facade it is under is off); DAV at its default, and a service the
/// host did not build (git over HTTP, off here), are not named.
#[test]
fn a_members_summary_names_the_services_its_host_built_that_are_not_as_shipped() {
    let ec = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf>
            <ssh-server enabled="true" port="2222" host="127.0.0.1" sftp-enabled="false"/>
            <llm-facade enabled="false"><mcp server-enabled="true"/></llm-facade>
            <git-server http-enabled="false"/>
        </moqui-conf>"#,
    );
    let rows = Arc::new(Rows::default());
    *lock(&rows.0) = vec![row("SSH", State::on("tcp"), Some("127.0.0.1:2222"))];
    install(ec.factory(), Arc::clone(&rows) as Arc<dyn ListenerControl>);
    assert_eq!(
        summary(ec.factory()).as_deref(),
        Some("SSH on 2222"),
        "no host said what it built"
    );
    crate::listeners::carried::set_built(ec.factory(), vec!["mcp", "dav", "sftp"]);
    assert_eq!(summary(ec.factory()).as_deref(), Some("SSH on 2222; -sftp; +mcp"));
}

/// A server whose cluster never started (no member row) counts no other members: none, not 0.
#[test]
fn a_server_whose_cluster_never_started_counts_no_other_members() {
    let ec = ExecutionContextFactory::test_context_with_conf(CONF);
    assert_eq!(other_members(ec.factory()), None);
}

/// gRPC's switch put back as the conf has it, and its process property cleared, however the test ends.
struct PutBack<'a>(&'a ExecutionContextFactory);

impl Drop for PutBack<'_> {
    fn drop(&mut self) {
        let _ = crate::context::conf_reload::set_many(
            self.0,
            &[("webapp-list/webapp[webroot]@grpc-listen-enabled", None)],
            false,
        );
    }
}

/// On a server in no cluster (no member row) a change for every member applies here, and the answer says it went to
/// no other member and why; it is audited and applied as any change. gRPC, whose switch no other test here writes.
#[test]
fn a_change_for_all_members_on_a_server_in_no_cluster_applies_here_and_says_so() {
    let ec = ExecutionContextFactory::test_context_with_conf(CONF);
    let _put_back = PutBack(ec.factory());
    let rows = Arc::new(Rows::default());
    install(ec.factory(), Arc::clone(&rows) as Arc<dyn ListenerControl>);
    let change = Change {
        all_members: true,
        persist: false,
        ..Change::new("gRPC", true)
    };
    let answer = super::super::change(ec.factory(), &change, &user()).unwrap();
    let published = answer.published.clone().unwrap();
    assert_eq!(published.members, Some(0));
    assert!(
        published
            .problem
            .as_deref()
            .unwrap()
            .contains("has not joined a cluster"),
        "{published:?}"
    );
    assert_eq!(answer.applied, Applied::Now(Vec::new()));
    let json = answer.to_json();
    assert_eq!(json["publishedTo"], 0);
    assert_eq!(json["changeId"], Json::Null);
    assert!(
        answer
            .notes
            .iter()
            .any(|note| note.starts_with("Not published to the cluster: this server has not joined a cluster")),
        "{:?}",
        answer.notes
    );
    assert_eq!(
        *lock(&rows.1),
        [Cause::Request {
            user: "admin".to_string(),
            reason: String::new(),
            selectors: Vec::new(),
        }
        .to_string()]
    );
    assert_eq!(
        ec.factory()
            .conf_value("webapp-list/webapp[webroot]@grpc-listen-enabled")
            .map(|found| found.value)
            .as_deref(),
        Some("true")
    );
}

/// The answer's note for a change published to the cluster: its id, to how many members (not whether they applied it),
/// where each one's listeners are seen; for a member the cluster knows no other of, that none got it; and where
/// `confirmLockout` was given, that it holds here alone.
#[test]
fn a_published_change_says_to_how_many_members_it_went() {
    let published = Published {
        change_id: "c-9".to_string(),
        members: Some(2),
        problem: None,
        lockout_here_only: false,
    };
    let note = published.note();
    assert!(
        note.starts_with("Published to the cluster (change c-9) for the 2 other members"),
        "{note}"
    );
    assert!(note.contains("System Home's members table"), "{note}");
    assert!(!note.contains("confirmLockout"), "{note}");
    let one = Published {
        members: Some(1),
        ..published.clone()
    };
    assert!(one.note().contains("the 1 other member the cluster knows of"));
    let alone = Published {
        members: Some(0),
        ..published.clone()
    };
    assert!(
        alone.note().contains("for no other member the cluster knows of now"),
        "{}",
        alone.note()
    );
    let uncounted = Published {
        members: None,
        ..published.clone()
    };
    assert!(uncounted.note().contains("could not be read to count them"));
    let lockout = Published {
        lockout_here_only: true,
        ..published
    };
    assert!(
        lockout.note().contains(
            "confirmLockout applies to this server alone: each other member refuses a change that would leave it no way \
             in over the network, so locking out every member takes a change on each"
        ),
        "{}",
        lockout.note()
    );
}
