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

//! Admin commands over a mesh (plans/archive/Chat-Mesh.md §4.6, CM6) from Ann's fake radio, alice's registered address,
//! through the adapter, the node's handler and moqui-core's `mesh_admin`: the unlock (a single-use code, or the trusted
//! mark), a read-only command run at once and a changing one only once confirmed, the replay checks, the app's command
//! MAC, `lock all`, the doubling wait and the notice at ten failures, and `where`. The command line's commands run
//! through a stand-in for the host's hook (moqui-host's own, with its gates, is `command::chat`); the gate's seven
//! checks one at a time are moqui-core's `mesh_admin` tests. Not a radio: the plan's CM6 exit check with a handheld
//! stays open.

use base64::Engine as _;
use moqui_core::service::chat_command::{CommandLineAnswer, CommandLineCall};
use moqui_core::service::mesh_admin;

use super::*;

/// A stand-in for the host's runner of the command line's commands: open to a holder of `SSH_SHELL`, `js` from a bridge
/// only inside an admin session (the host's rule), and the line it ran as its answer.
fn command_line(_factory: &ExecutionContextFactory, call: &CommandLineCall<'_>) -> CommandLineAnswer {
    if !moqui_core::user::has_permission("SSH_SHELL").unwrap_or(false) {
        return CommandLineAnswer::NotAvailable;
    }
    if call.line.starts_with("js") && call.chat_bridge_id.is_some() && !call.admin_session {
        return CommandLineAnswer::NotAvailable;
    }
    if call.line == "js escalate" {
        return CommandLineAnswer::Done {
            text: escalate(),
            ok: true,
        };
    }
    CommandLineAnswer::Done {
        text: if call.line.is_empty() {
            String::new()
        } else if call.line.contains("Long") {
            (1..=1_000).map(|n| format!("line {n}\n")).collect()
        } else {
            format!("ran {}", call.line)
        },
        ok: true,
    }
}

/// What a script in an unlocked session could try, as `js` lets it (authorization disabled first): give its user the
/// trusted mark, reset its address's count of failures, join a group, and change the conf. Each is refused
/// under the mesh mark (plans/archive/Chat-Mesh.md §4.6 "Not offered"); a write of an ordinary entity still goes. The
/// answer counts them.
fn escalate() -> String {
    let marked = mesh_admin::mesh_origin().is_some();
    let facade = ExecutionContext::with_current(|ec| ec.factory().entity())
        .flatten()
        .expect("a facade");
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    let mut refused = 0;
    let mut tried = |result: Result<(), String>| {
        if result.is_err() {
            refused += 1;
        }
    };
    tried((|| {
        let mut trust = facade
            .make_value("moqui.chat.MeshAdminTrust")
            .map_err(|e| e.to_string())?;
        trust.set("meshAdminTrustId", text("SELF"));
        trust.set("userId", text(&user));
        trust.set("grantedByUserId", text(&user));
        trust.create(&facade).map_err(|e| e.to_string())
    })());
    tried(
        facade
            .find("moqui.chat.ChatAddress")
            .and_then(|find| {
                find.eq("userId", text(&user)).update_all(vec![
                    ("adminEnabled".to_string(), text("Y")),
                    ("failureCount".to_string(), Value::I64(-1_000)),
                ])
            })
            .map(|_| ())
            .map_err(|e| e.to_string()),
    );
    tried((|| {
        let mut member = facade
            .make_value("moqui.security.UserGroupMember")
            .map_err(|e| e.to_string())?;
        member.set("userGroupId", text("ADMIN_ADV"));
        member.set("userId", text(&user));
        member.set("fromDate", Value::I64(0));
        member.create(&facade).map_err(|e| e.to_string())
    })());
    let conf = ExecutionContext::with_current(|ec| {
        ec.factory()
            .set_conf_value("chat/mesh@admin-session-minutes", Some("600"), false)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .unwrap_or(Ok(()));
    tried(conf);
    let ordinary = facade
        .make_value("moqui.test.TestEntity")
        .and_then(|mut row| {
            row.set("testId", text("MeshSpecRow"));
            row.set("testMedium", text("an ordinary write"));
            row.create(&facade)
        })
        .is_ok();
    format!("marked {marked}; refused {refused} of 4; ordinary {ordinary}")
}

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        chat_command_line: Some(command_line),
        ..moqui_core::extension::Extension::EMPTY
    }
}

/// alice's single-use code.
const CODE: &str = "24681357";
const ADDRESS: &str = "moqui.chat.ChatAddress";

/// An admin bed: `chat/mesh@admin-commands` admin, alice with CHAT_COMMAND, MESH_ADMIN and SSH_SHELL, Ann's radio her
/// address with admin turned on (as `enable#AddressAdmin` does over IP), a single-use code of hers, the registered
/// commands `status` and `restart` (changing), and the notice topics.
fn admin_bed() -> Bed {
    let bed = bed_at("admin");
    {
        let _entered = bed.ctx.enter();
        for permission in ["CHAT_COMMAND", "MESH_ADMIN", "SSH_SHELL"] {
            bed.grant(permission);
        }
        row(
            &bed.facade,
            "moqui.chat.ChatCommand",
            &[
                ("verb", text("status")),
                ("serviceName", text("org.moqui.chat.ChatCommandServices.run#Status")),
                ("requiredPermission", text("CHAT_COMMAND")),
                ("description", text("the server")),
                ("sequenceNum", Value::I64(2)),
            ],
        );
        row(
            &bed.facade,
            "moqui.chat.ChatCommand",
            &[
                ("verb", text("restart")),
                ("serviceName", text("org.moqui.chat.ChatCommandServices.run#Status")),
                ("requiredPermission", text("CHAT_COMMAND")),
                ("description", text("a changing command")),
                ("changing", text("Y")),
                ("sequenceNum", Value::I64(1)),
            ],
        );
        row(
            &bed.facade,
            "moqui.security.UserAuthcFactor",
            &[
                ("factorId", text("F1")),
                ("userId", text("alice")),
                ("factorTypeEnumId", text("UafSingleUse")),
                ("factorOption", text(&moqui_core::user::single_use_hash(CODE).unwrap())),
                ("fromDate", Value::I64(0)),
            ],
        );
        for topic in ["MeshAdminUnlock", "MeshAdminFailures"] {
            row(
                &bed.facade,
                "moqui.security.user.NotificationTopic",
                &[
                    ("topic", text(topic)),
                    ("persistOnSend", text("Y")),
                    ("receiveNotifications", text("Y")),
                ],
            );
        }
        bed.link();
        bed.set_address(&[("adminEnabled", text("Y"))]);
    }
    bed
}

impl Bed {
    fn address_id(&self) -> String {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find(ADDRESS)
            .unwrap()
            .eq("externalKey", text(&key_of(&self.ann).to_hex()))
            .one()
            .unwrap()
            .and_then(|row| row.get("chatAddressId").map(to_plain_string))
            .expect("Ann's radio is an address")
    }

    fn set_address(&self, fields: &[(&str, Value)]) {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find(ADDRESS)
            .unwrap()
            .eq("chatAddressId", text(&self.address_id()))
            .update_all(
                fields
                    .iter()
                    .map(|(name, value)| ((*name).to_string(), value.clone()))
                    .collect::<Vec<_>>(),
            )
            .unwrap();
    }

    fn address_field(&self, field: &str) -> String {
        self.field(ADDRESS, "chatAddressId", &self.address_id(), field)
    }

    /// The wait after failures, over (as if its time passed).
    fn waited(&self) {
        self.set_address(&[("nextAttemptDate", Value::Null)]);
    }

    /// Ann's radio sends `line` with the sender timestamp `stamp`.
    fn say_at(&self, stamp: u32, line: &str) {
        let before = self.directs();
        self.hq.queue_direct_from(&self.ann.public_key(), stamp, line);
        let until = Instant::now() + WAIT;
        while self.directs() == before {
            assert!(Instant::now() < until, "HQ heard {line:?}");
            self.step();
        }
    }

    /// The room with the node, followed as tag 0, once a command opened it.
    fn node_room_if_any(&self) -> Option<String> {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.MeshFollow")
            .unwrap()
            .eq("tagNum", Value::I64(0))
            .one()
            .unwrap()
            .and_then(|row| row.get("chatRoomId").map(to_plain_string))
    }

    fn node_room(&self) -> String {
        self.node_room_if_any().expect("the room with the node, followed as 0")
    }

    /// A line from Ann's radio at `stamp`, and what her radio heard: the adapter's own answer, or, for a line posted to
    /// the room with the node, the node's, once it ran the line and the answer went out.
    fn command_at(&self, stamp: u32, line: &str) -> Vec<String> {
        let posted = |bed: &Bed| bed.node_room_if_any().map_or(0, |room| bed.messages(&room).len());
        let before = posted(self);
        self.say_at(stamp, line);
        if posted(self) == before {
            return self.heard();
        }
        self.handle_node_line(&self.node_room());
        self.round(now() - self.started);
        self.heard()
    }

    /// alice's line in the room with the node, from a browser the command line is open to, and the node's answer there.
    fn line_from_the_browser(&self, line: &str) -> String {
        let room = self.node_room();
        login("alice");
        let sent = ok(
            &format!("{CHAT}.send#Message"),
            &[("chatRoomId", text(&room)), ("body", text(&format!("<p>{line}</p>")))],
        );
        let _authz = self.ctx.disable_authz();
        ok(
            "org.moqui.chat.ChatCommandServices.handle#NodeLine",
            &[
                ("chatRoomId", text(&room)),
                ("eventSeq", text(&out_text(&sent, "eventSeq"))),
                ("commandLinePlace", Value::Bool(true)),
            ],
        );
        let (sender, answer) = self.messages(&room).last().cloned().unwrap();
        assert_eq!(sender, "_NODE_");
        answer
    }

    /// The audit rows of `kind`, their command lines.
    fn audit_rows(&self, kind: &str) -> Vec<String> {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.terminal.TerminalSession")
            .unwrap()
            .eq("kind", text(kind))
            .list()
            .unwrap()
            .values()
            .iter()
            .filter_map(|row| row.get("commandLine").map(to_plain_string))
            .collect()
    }

    fn notices(&self, topic: &str) -> usize {
        self.count("moqui.security.user.NotificationMessage", &[("topic", text(topic))])
    }

    fn open_sessions(&self) -> usize {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.MeshAdminSession")
            .unwrap()
            .list()
            .unwrap()
            .values()
            .iter()
            .filter(|row| row.get("endedDate").is_none_or(Value::is_null))
            .count()
    }
}

/// The confirmation number in an answer `0 confirm 4821: ...`.
fn number_in(heard: &[String]) -> String {
    heard
        .iter()
        .find_map(|line| line.strip_prefix("0 confirm "))
        .and_then(|rest| rest.split(':').next())
        .unwrap_or_else(|| panic!("a confirmation: {heard:?}"))
        .to_string()
}

fn stamp_now() -> u32 {
    u32::try_from(now() / 1000).unwrap()
}

#[test]
fn an_unlocked_session_runs_a_read_at_once_and_a_change_once_confirmed() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    let refused = vec![format!("0 {REFUSED}")];
    // 4 alone missing: no session yet
    assert_eq!(bed.command_at(t, "!entity moqui.chat.ChatRoom"), refused);
    assert_eq!(bed.command_at(t + 1, &format!("unlock {CODE}")).len(), 1);
    assert!(bed
        .audit_rows("mesh-session")
        .iter()
        .any(|line| line == "unlock (code)"));
    assert_eq!(bed.open_sessions(), 1);
    // told to her devices and the administrators
    assert_eq!(bed.notices("MeshAdminUnlock"), 1);
    // a read runs at once
    assert_eq!(
        bed.command_at(t + 2, "!entity moqui.chat.ChatRoom"),
        vec!["0 ran entity moqui.chat.ChatRoom".to_string()]
    );
    // a change asks for its number, naming the command and its target, never its arguments' values
    let asked = bed.command_at(t + 3, "!service org.moqui.Foo.update#Bar {\"secret\": \"x\"}");
    let number = number_in(&asked);
    assert_eq!(
        asked,
        vec![format!("0 confirm {number}: service org.moqui.Foo.update#Bar ...")]
    );
    // the bare number from the same address runs it
    assert_eq!(
        bed.command_at(t + 4, &number),
        vec!["0 ran service org.moqui.Foo.update#Bar {\"secret\": \"x\"}".to_string()]
    );
    // a changing registered command too; no 1234 declines it
    let number = number_in(&bed.command_at(t + 5, "!restart"));
    assert_eq!(
        bed.command_at(t + 6, &format!("no {number}")),
        vec!["0 Not run.".to_string()]
    );
    // a wrong number is refused, a failure, and ends the session (any refusal does)
    let number = number_in(&bed.command_at(t + 7, "!cache clear"));
    let wrong = if number == "1000" { "1001" } else { "1000" };
    assert_eq!(bed.command_at(t + 8, wrong), refused);
    assert_eq!(bed.open_sessions(), 0);
    assert_eq!(bed.address_field("failureCount"), "1");
    bed.waited();
    assert_eq!(bed.command_at(t + 9, "!entity moqui.chat.ChatRoom"), refused);
    // the code was good once
    assert_eq!(
        bed.command_at(t + 10, &format!("unlock {CODE}")),
        vec![REFUSED.to_string()]
    );
    // the audit names commands and targets, never arguments
    let rows = bed.audit_rows("mesh-command");
    assert!(rows.iter().all(|line| !line.contains("secret")), "{rows:?}");
}

/// The node answers where it was asked: a line of the browser there alone, with its rest; a radio's own line on that radio,
/// and in the room as every message.
#[test]
fn an_answer_goes_where_its_line_came_from_and_so_does_its_rest() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    assert_eq!(bed.command_at(t, "!status").len(), 1);
    let answer = bed.line_from_the_browser("entity LongList");
    assert!(answer.starts_with("line 1\n"), "{answer}");
    bed.round(1_000);
    assert!(bed.heard().is_empty());
    let elsewhere = bed.command_at(t + 1, "!more");
    assert_eq!(elsewhere.len(), 1, "{elsewhere:?}");
    assert!(elsewhere[0].starts_with("0 Nothing more here"), "{elsewhere:?}");
    // the browser goes on with it
    let rest = bed.line_from_the_browser("more");
    assert!(rest.contains("line 460\n"), "{rest}");
    // the radio's own, in its session
    assert_eq!(bed.command_at(t + 2, &format!("unlock {CODE}")).len(), 1);
    assert!(bed.command_at(t + 3, "!entity LongList")[0].contains("line 1"));
    let rest = bed.command_at(t + 4, "!more");
    assert!(!rest[0].contains("Nothing more"), "{rest:?}");
    // and not once it is locked
    bed.say_at(t + 5, "lock");
    assert_eq!(bed.heard(), vec!["Locked.".to_string()]);
    assert!(bed.command_at(t + 6, "!more")[0].starts_with("0 Nothing more here"));
}

#[test]
fn a_line_seen_before_or_older_than_the_last_is_dropped_and_a_line_no_adapter_accepted_runs_nothing() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    assert_eq!(bed.command_at(t, &format!("unlock {CODE}")).len(), 1);
    assert_eq!(
        bed.command_at(t + 5, "!entity moqui.chat.ChatRoom"),
        vec!["0 ran entity moqui.chat.ChatRoom".to_string()]
    );
    // the same message again (its hash seen): dropped, no answer, nothing posted
    let posted = bed.messages(&bed.node_room()).len();
    bed.say_at(t + 5, "!entity moqui.chat.ChatRoom");
    assert!(bed.heard().is_empty());
    assert_eq!(bed.messages(&bed.node_room()).len(), posted);
    // the same second, another line: two messages in one second share a timestamp (CM0)
    assert_eq!(
        bed.command_at(t + 5, "!entity moqui.chat.ChatEvent"),
        vec!["0 ran entity moqui.chat.ChatEvent".to_string()]
    );
    // an earlier timestamp: dropped with no answer, audited; a replay is not the holder's failure, so it neither counts
    // nor ends the session (a recorded line sent again locks no one out)
    let posted = bed.messages(&bed.node_room()).len();
    bed.say_at(t + 4, "!entity moqui.chat.ChatMember");
    assert!(bed.heard().is_empty());
    assert_eq!(bed.messages(&bed.node_room()).len(), posted);
    assert_eq!(bed.open_sessions(), 1);
    assert!(matches!(bed.address_field("failureCount").as_str(), "" | "0"));
    assert!(bed
        .audit_rows("mesh-command")
        .iter()
        .any(|line| line == "dropped: an earlier sender timestamp"));
    // the unlock sent again, even past the day the seen lines are kept, is still seen (it is at the last timestamp)
    bed.say_at(t + 5, "lock");
    assert_eq!(bed.heard(), vec!["Locked.".to_string()]);
    {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.MeshAdminLine")
            .unwrap()
            .update_all(vec![("expireDate".to_string(), Value::I64(1))])
            .unwrap();
    }
    bed.say_at(t + 5, "lock");
    assert!(bed.heard().is_empty(), "the lock at the last timestamp is still seen");
    bed.say_at(t, &format!("unlock {CODE}"));
    assert!(bed.heard().is_empty(), "an older unlock is dropped, its code not tried");
    assert!(matches!(bed.address_field("failureCount").as_str(), "" | "0"));
    // a bridged line posted with no line the adapter accepted (any other bridge's way in) meets no replay check, even
    // inside a session
    row(
        &bed.facade,
        "moqui.chat.MeshAdminTrust",
        &[
            ("meshAdminTrustId", text("T1")),
            ("userId", text("alice")),
            ("grantedByUserId", text("bob")),
            ("reason", text("the site's only admin")),
            ("fromDate", Value::I64(0)),
        ],
    );
    assert_eq!(bed.command_at(t + 11, "unlock").len(), 1);
    assert_eq!(bed.open_sessions(), 1);
    let room = bed.node_room();
    let posted = {
        let _authz = bed.ctx.disable_authz();
        ok(
            &format!("{MESH}.post#Line"),
            &[
                ("chatBridgeId", text(BRIDGE)),
                ("externalKey", text(&key_of(&bed.ann).to_hex())),
                ("tagNum", Value::I64(0)),
                ("text", text("entity moqui.chat.ChatRoom")),
                ("externalEventId", text("dm:forged:1")),
            ],
        )
    };
    assert_eq!(out_text(&posted, "outcome"), "accepted");
    bed.handle_node_line(&room);
    let answer = bed.messages(&room).last().cloned().unwrap();
    assert_eq!(answer, ("_NODE_".to_string(), REFUSED.to_string()));
}

/// A line to the node whose room could not be opened for an error was not seen: the same one is taken when it comes again.
#[test]
fn a_line_whose_room_could_not_be_opened_may_come_again() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    let node_disabled = |disabled: &str| {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.security.UserAccount")
            .unwrap()
            .eq("userId", text("_NODE_"))
            .update_all(vec![("disabled".to_string(), text(disabled))])
            .unwrap();
    };
    let lines = || bed.count("moqui.chat.MeshAdminLine", &[]);
    node_disabled("Y");
    bed.say_at(t, "!status");
    assert_eq!(bed.heard(), vec!["That did not go: try again".to_string()]);
    let app_line = "0~0123456789 status";
    bed.say_at(t + 1, app_line);
    let answer = bed.heard();
    assert!(!answer.iter().any(|line| line.contains("notAllowed")), "{answer:?}");
    assert_eq!(lines(), 0);
    node_disabled("N");
    assert!(!bed.command_at(t, "!status").is_empty());
    assert!(!bed.command_at(t + 1, app_line).is_empty());
    assert_eq!(lines(), 2);
}

/// A line to the node of a user who may not have the room is refused, and the same one is not taken again.
#[test]
fn a_line_refused_the_room_was_seen() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    let holds_until = |thru_date: Value| {
        let _authz = bed.ctx.disable_authz();
        for group in ["G_CHAT_COMMAND", "G_SSH_SHELL"] {
            bed.facade
                .find("moqui.security.UserGroupMember")
                .unwrap()
                .eq("userId", text("alice"))
                .eq("userGroupId", text(group))
                .update_all(vec![("thruDate".to_string(), thru_date.clone())])
                .unwrap();
        }
    };
    let lines = [
        (t, "!status", REFUSED),
        (t + 1, "0~0123456789 status", "~0123456789 no notAllowed"),
    ];
    holds_until(Value::I64(1));
    for (stamp, line, refused) in lines {
        bed.say_at(stamp, line);
        assert_eq!(bed.heard(), vec![refused.to_string()], "{line}");
    }
    holds_until(Value::Null);
    bed.say_at(t + 1, lines[1].1);
    assert_eq!(bed.heard(), Vec::<String>::new(), "seen");
    assert_eq!(bed.count("moqui.chat.MeshAdminLine", &[]), 2);
    assert_eq!(bed.node_room_if_any(), None);
}

#[test]
fn a_trusted_user_unlocks_without_a_code_and_lock_all_turns_admin_off() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    // no mark: unlock alone is refused (not a guess at a secret, so not counted)
    assert_eq!(bed.command_at(t, "unlock"), vec![REFUSED.to_string()]);
    assert!(matches!(bed.address_field("failureCount").as_str(), "" | "0"));
    row(
        &bed.facade,
        "moqui.chat.MeshAdminTrust",
        &[
            ("meshAdminTrustId", text("T1")),
            ("userId", text("alice")),
            ("grantedByUserId", text("bob")),
            ("reason", text("the site's only admin")),
            ("fromDate", Value::I64(0)),
        ],
    );
    assert!(bed.command_at(t + 1, "unlock")[0].starts_with("Unlocked for 10 min"));
    assert!(bed
        .audit_rows("mesh-session")
        .iter()
        .any(|line| line == "unlock (trusted)"));
    // a registered command, at the admin level too
    let status = bed.command_at(t + 2, "!status");
    assert!(status[0].starts_with("0 MR-Moqui"), "{status:?}");
    // lock all: sessions end, admin is off until turned on again over IP; a refusal after
    assert_eq!(
        bed.command_at(t + 3, "lock all"),
        vec!["Locked: admin is off for all your radios until you turn it on again in Settings.".to_string()]
    );
    assert_eq!(bed.open_sessions(), 0);
    assert_eq!(bed.address_field("adminEnabled"), "N");
    assert_eq!(bed.command_at(t + 4, "unlock"), vec![REFUSED.to_string()]);
    assert_eq!(
        bed.command_at(t + 5, "!entity moqui.chat.ChatRoom"),
        vec![format!("0 {REFUSED}")]
    );
}

#[test]
fn failures_double_the_wait_and_the_tenth_tells_the_administrators() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    let started = now();
    assert_eq!(bed.command_at(t, "unlock 11111111"), vec![REFUSED.to_string()]);
    assert_eq!(bed.address_field("failureCount"), "1");
    let wait = |bed: &Bed| {
        let _authz = bed.ctx.disable_authz();
        let row = bed
            .facade
            .find(ADDRESS)
            .unwrap()
            .eq("chatAddressId", text(&bed.address_id()))
            .one()
            .unwrap()
            .unwrap();
        moqui_core::user::value_millis(row.get("nextAttemptDate").unwrap()).unwrap() - started
    };
    let first = wait(&bed);
    assert!((29_000..=32_000).contains(&first), "{first}");
    // while it waits, even the right code is not read
    assert_eq!(
        bed.command_at(t + 1, &format!("unlock {CODE}")),
        vec![REFUSED.to_string()]
    );
    assert_eq!(bed.address_field("failureCount"), "1");
    bed.waited();
    assert_eq!(bed.command_at(t + 2, "unlock 22222222"), vec![REFUSED.to_string()]);
    let second = wait(&bed);
    assert!((59_000..=62_000).contains(&second), "{second}");
    // no lockout: at the tenth the administrators are told, and the wait stays at most an hour
    assert_eq!(bed.notices("MeshAdminFailures"), 0);
    bed.set_address(&[("failureCount", Value::I64(9)), ("nextAttemptDate", Value::Null)]);
    assert_eq!(bed.command_at(t + 3, "unlock 33333333"), vec![REFUSED.to_string()]);
    assert_eq!(bed.address_field("failureCount"), "10");
    assert_eq!(bed.notices("MeshAdminFailures"), 1);
    let tenth = wait(&bed);
    assert!((3_599_000..=3_602_000).contains(&tenth), "{tenth}");
    // the right code once the wait is over opens a session and starts the count again
    bed.waited();
    assert!(bed.command_at(t + 4, &format!("unlock {CODE}"))[0].starts_with("Unlocked"));
    assert_eq!(bed.address_field("failureCount"), "0");
}

#[test]
fn an_apps_address_needs_its_command_mac_with_a_counter_past_the_last() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let key: Vec<u8> = (100_u8..132).collect();
    bed.set_address(&[(
        "commandKey",
        text(&base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&key)),
    )]);
    let t = stamp_now();
    let signed =
        |counter: u32, line: &str| format!("{line} ~{counter}.{}", mesh_admin::command_mac(&key, counter, line));
    // missing
    assert_eq!(bed.command_at(t, "!status"), vec![REFUSED.to_string()]);
    bed.waited();
    // bad: another line's MAC
    let bad = format!("!status ~1.{}", mesh_admin::command_mac(&key, 1, "!jobs"));
    assert_eq!(bed.command_at(t + 1, &bad), vec![REFUSED.to_string()]);
    bed.waited();
    // good: the suffix is taken off before the line is posted and run
    let answer = bed.command_at(t + 2, &signed(1, "!status"));
    assert_eq!(answer.len(), 1);
    assert!(
        answer[0].starts_with("0 ") && !answer[0].contains(REFUSED),
        "{answer:?}"
    );
    assert_eq!(
        bed.messages(&bed.node_room())
            .iter()
            .filter(|(_, said)| said == "status")
            .count(),
        1
    );
    assert_eq!(bed.address_field("lastCounter"), "1");
    // a counter used before, under a good MAC: a replay, dropped with no answer and not counted
    assert!(bed.command_at(t + 3, &signed(1, "!help")).is_empty());
    assert!(matches!(bed.address_field("failureCount").as_str(), "2"));
    bed.waited();
    // the unlock carries it too, and the confirmation number
    assert!(bed.command_at(t + 4, &signed(2, &format!("unlock {CODE}")))[0].starts_with("Unlocked"));
    let number = number_in(&bed.command_at(t + 5, &signed(3, "!service org.moqui.Foo.update#Bar")));
    assert_eq!(
        bed.command_at(t + 6, &signed(4, &number)),
        vec!["0 ran service org.moqui.Foo.update#Bar".to_string()]
    );
}

#[test]
fn where_answers_the_local_addresses_the_lan_path_published() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    assert_eq!(
        bed.command_at(t, "where"),
        vec!["No local address is published here.".to_string()]
    );
    moqui_core::service::client_lan::publish(
        bed.ctx.factory(),
        "ab".repeat(32),
        Arc::new(|| vec!["192.168.7.2:8443".to_string(), "10.0.0.4:8443".to_string()]),
    );
    assert_eq!(
        bed.command_at(t + 1, "where"),
        vec!["Here: 192.168.7.2:8443, 10.0.0.4:8443".to_string()]
    );
    assert!(bed.audit_rows("mesh-command").iter().any(|line| line == "where"));
}

#[test]
fn a_session_never_widens_its_own_access() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    assert!(bed.command_at(t, &format!("unlock {CODE}"))[0].starts_with("Unlocked"));
    // the command runs under the mesh mark: the trusted mark, the address's end date and key, a group, the conf, all
    // refused whatever the script does with authorization; an ordinary write goes
    let number = number_in(&bed.command_at(t + 1, "!js escalate"));
    assert_eq!(
        bed.command_at(t + 2, &number),
        vec!["0 marked true; refused 4 of 4; ordinary true".to_string()]
    );
    assert_eq!(bed.count("moqui.chat.MeshAdminTrust", &[("userId", text("alice"))]), 0);
    assert_eq!(
        bed.count("moqui.security.UserGroupMember", &[("userGroupId", text("ADMIN_ADV"))]),
        0
    );
    // nor do the mesh admin services, over the mesh or with no request (each needs a signed-in request over IP)
    let refused = |name: &str, parameters: &[(&str, Value)]| {
        let out = call(&format!("org.moqui.chat.MeshAdminServices.{name}"), parameters);
        errors();
        out_text(&out, "reasonCode")
    };
    login("alice");
    let address = bed.address_id();
    assert_eq!(
        refused("disable#AddressAdmin", &[("chatAddressId", text(&address))]),
        "notOverIp"
    );
    assert_eq!(
        refused("create#CommandKey", &[("chatAddressId", text(&address))]),
        "notOverIp"
    );
    assert_eq!(refused("end#AdminTrust", &[("userId", text("bob"))]), "notAllowed");
}

#[test]
fn unlock_lock_and_where_need_a_trusted_link() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    // a TCP radio on another host whose network no administrator trusts: anyone there could post as the address
    bed.set_radio(&[("tcpHost", text("192.168.7.40"))]);
    assert_eq!(bed.command_at(t, &format!("unlock {CODE}")), vec![REFUSED.to_string()]);
    assert_eq!(bed.command_at(t + 1, "where"), vec![REFUSED.to_string()]);
    assert!(bed.command_at(t + 2, "lock all").is_empty(), "lock is dropped silently");
    assert_eq!(bed.address_field("adminEnabled"), "Y");
    assert!(matches!(bed.address_field("failureCount").as_str(), "" | "0"));
    // trusted again: the code (not tried above) opens a session
    bed.set_radio(&[("tcpHost", text("127.0.0.1"))]);
    assert!(bed.command_at(t + 3, &format!("unlock {CODE}"))[0].starts_with("Unlocked"));
}

#[test]
fn a_command_key_that_does_not_read_refuses_every_line() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    bed.set_address(&[("commandKey", text("not a key"))]);
    let t = stamp_now();
    assert_eq!(bed.command_at(t, "!status"), vec![REFUSED.to_string()]);
    assert_eq!(
        bed.command_at(t + 1, &format!("unlock {CODE}")),
        vec![REFUSED.to_string()]
    );
    assert_eq!(bed.open_sessions(), 0);
}

#[test]
fn a_radio_whose_clock_is_ahead_is_told_and_does_not_lock_itself_out() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let t = stamp_now();
    let ahead = t + u32::try_from(mesh_admin::CLOCK_SKEW_SECONDS).unwrap() + 60;
    assert_eq!(
        bed.command_at(ahead, "!status"),
        vec![mesh_admin::CLOCK_AHEAD.to_string()]
    );
    // a lock is taken whatever the clock, since it only takes access away
    assert_eq!(bed.command_at(ahead, "lock"), vec!["Locked.".to_string()]);
    // nothing was kept as the last timestamp: once set right, its lines go
    assert!(matches!(bed.address_field("lastSenderStamp").as_str(), "" | "0"));
    let status = bed.command_at(t, "!status");
    assert!(status[0].starts_with("0 MR-Moqui"), "{status:?}");
}

#[test]
fn a_code_never_reaches_a_room() {
    assert_eq!(parse("unlock 1234 5678"), Line::Unlock(Some("12345678".to_string())));
    assert_eq!(parse("0 unlock 123456"), Line::Unlock(Some("123456".to_string())));
    assert_eq!(parse("2 unlock 12 34 56"), Line::Unlock(Some("123456".to_string())));
    assert_eq!(parse("!unlock 123456"), Line::Unlock(Some("123456".to_string())));
    assert_eq!(parse("UNLOCK"), Line::Unlock(None));
    assert_eq!(parse("Unlock, 123456"), Line::Unlock(Some("123456".to_string())));
    assert_eq!(parse("unlock: 12 34"), Line::Unlock(Some("1234".to_string())));
    assert!(matches!(parse("to bob unlock 123456"), Line::Invalid(_)));
    assert_eq!(parse("lock the gate"), Line::Bare("lock the gate".to_string()));
    assert_eq!(parse("where is everyone"), Line::Bare("where is everyone".to_string()));
}

#[test]
fn an_apps_command_line_in_its_own_form_carries_the_mac_over_its_reference_and_text() {
    let bed = admin_bed();
    let _entered = bed.ctx.enter();
    let key: Vec<u8> = (7_u8..39).collect();
    bed.set_address(&[(
        "commandKey",
        text(&base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&key)),
    )]);
    let t = stamp_now();
    let signed =
        |counter: u32, line: &str| format!("{line} ~{counter}.{}", mesh_admin::command_mac(&key, counter, line));
    // with no MAC: refused, nothing posted to the node
    assert_eq!(bed.command_at(t, "0~0123456789 status"), vec![REFUSED.to_string()]);
    bed.waited();
    // with it: acknowledged with the event's number and tag 0, and the node's answer follows
    let answer = bed.command_at(t + 1, &signed(1, "0~0123456789 status"));
    assert_eq!(answer.len(), 2, "{answer:?}");
    assert!(
        answer[0].starts_with("~0123456789 ") && answer[0].ends_with(" 0"),
        "{answer:?}"
    );
    assert!(
        answer[1].starts_with("0 ") && !answer[1].contains(REFUSED),
        "{answer:?}"
    );
    assert_eq!(
        bed.messages(&bed.node_room())
            .iter()
            .filter(|(_, said)| said == "status")
            .count(),
        1,
        "posted without its suffix"
    );
}
