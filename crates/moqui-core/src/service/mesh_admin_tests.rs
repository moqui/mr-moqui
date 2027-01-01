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

//! The rules of admin commands over a mesh (plans/archive/Chat-Mesh.md §4.6) as functions; the radio's path end to end
//! is moqui-channels' `mesh::tests` against fake radios.

use super::*;

/// Every check met, for the command line's commands.
fn all_met() -> GateFacts {
    GateFacts {
        level: Level::Admin,
        mesh_admin: true,
        ssh_shell: true,
        address_admin_on: true,
        session_open: true,
        confirmed: false,
        line_accepted: true,
        verified_direct: true,
    }
}

#[test]
fn each_of_the_seven_alone_refuses_the_command_line() {
    let reading = Kind::CommandLine { changing: false };
    let changing = Kind::CommandLine { changing: true };
    assert_eq!(gate(reading, &all_met()), Gate::Run);
    // 5: a changing command asks for its number first, and runs once confirmed
    assert_eq!(gate(changing, &all_met()), Gate::Confirm);
    assert_eq!(
        gate(
            changing,
            &GateFacts {
                confirmed: true,
                ..all_met()
            }
        ),
        Gate::Run
    );
    let missing: [(&str, GateFacts); 8] = [
        (
            "1 the instance",
            GateFacts {
                level: Level::Registered,
                ..all_met()
            },
        ),
        (
            "2 MESH_ADMIN",
            GateFacts {
                mesh_admin: false,
                ..all_met()
            },
        ),
        (
            "2 SSH_SHELL",
            GateFacts {
                ssh_shell: false,
                ..all_met()
            },
        ),
        (
            "3 the address",
            GateFacts {
                address_admin_on: false,
                ..all_met()
            },
        ),
        (
            "4 the session",
            GateFacts {
                session_open: false,
                ..all_met()
            },
        ),
        (
            "6 the replay checks",
            GateFacts {
                line_accepted: false,
                ..all_met()
            },
        ),
        (
            "7 a direct message over a trusted link",
            GateFacts {
                verified_direct: false,
                ..all_met()
            },
        ),
        (
            "1 off",
            GateFacts {
                level: Level::Off,
                ..all_met()
            },
        ),
    ];
    for (what, facts) in missing {
        for kind in [reading, changing] {
            assert!(
                matches!(gate(kind, &facts), Gate::Refuse(_)),
                "{what} missing: {kind:?} refused"
            );
        }
    }
    // a confirmation stands for nothing else
    for facts in [
        GateFacts {
            session_open: false,
            confirmed: true,
            ..all_met()
        },
        GateFacts {
            line_accepted: false,
            confirmed: true,
            ..all_met()
        },
    ] {
        assert!(matches!(gate(changing, &facts), Gate::Refuse(_)));
    }
}

#[test]
fn assist_needs_the_session_but_not_ssh_shell() {
    let facts = GateFacts {
        ssh_shell: false,
        ..all_met()
    };
    assert_eq!(gate(Kind::Assist, &facts), Gate::Run);
    for facts in [
        GateFacts {
            session_open: false,
            ..all_met()
        },
        GateFacts {
            mesh_admin: false,
            ..all_met()
        },
        GateFacts {
            level: Level::Registered,
            ..all_met()
        },
    ] {
        assert!(matches!(gate(Kind::Assist, &facts), Gate::Refuse(_)));
    }
}

#[test]
fn registered_commands_need_the_instance_and_a_changing_one_its_number() {
    let ordinary = GateFacts {
        level: Level::Registered,
        verified_direct: true,
        ..GateFacts::default()
    };
    // no session, no MESH_ADMIN: a registered command is an ordinary user's
    assert_eq!(gate(Kind::Registered { changing: false }, &ordinary), Gate::Run);
    assert!(matches!(
        gate(
            Kind::Registered { changing: false },
            &GateFacts {
                level: Level::Off,
                ..ordinary
            }
        ),
        Gate::Refuse(_)
    ));
    assert!(matches!(
        gate(
            Kind::Registered { changing: false },
            &GateFacts {
                verified_direct: false,
                ..ordinary
            }
        ),
        Gate::Refuse(_)
    ));
    // a changing one: only from a line that met the replay checks, and once confirmed
    assert!(matches!(
        gate(Kind::Registered { changing: true }, &ordinary),
        Gate::Refuse(_)
    ));
    let accepted = GateFacts {
        line_accepted: true,
        ..ordinary
    };
    assert_eq!(gate(Kind::Registered { changing: true }, &accepted), Gate::Confirm);
    assert_eq!(
        gate(
            Kind::Registered { changing: true },
            &GateFacts {
                confirmed: true,
                ..accepted
            }
        ),
        Gate::Run
    );
}

#[test]
fn the_switch_is_off_unless_it_names_a_level() {
    assert_eq!(Level::parse(""), Some(Level::Off));
    assert_eq!(Level::parse("off"), Some(Level::Off));
    assert_eq!(Level::parse("registered"), Some(Level::Registered));
    assert_eq!(Level::parse(" admin "), Some(Level::Admin));
    assert_eq!(Level::parse("on"), None);
    assert_eq!(Level::parse("Admin"), None);
    assert!(Level::Off < Level::Registered && Level::Registered < Level::Admin);
}

#[test]
fn which_command_line_commands_change() {
    assert!(command_line_changing("service"));
    assert!(command_line_changing("js"));
    assert!(command_line_changing("cache"));
    assert!(!command_line_changing("entity"));
    assert!(!command_line_changing("status"));
}

#[test]
fn the_command_mac_is_the_decided_bytes() {
    let key: Vec<u8> = (0_u8..32).collect();
    let text = "!service org.moqui.Foo.update#Bar";
    // HMAC-SHA256(key, "moqui-mesh-cmd" 0x00 counter-u32-BE text), first 8 bytes, unpadded base64url (computed apart)
    assert_eq!(command_mac(&key, 7, text), "PYa9zudB0W0");
    let line = format!("{text} ~7.PYa9zudB0W0");
    assert_eq!(split_mac(&line), (text, Some((7, "PYa9zudB0W0"))));
    assert!(mac_good(&key, 7, text, "PYa9zudB0W0"));
    assert!(!mac_good(&key, 8, text, "PYa9zudB0W0"));
    assert!(!mac_good(&key, 7, "!service org.moqui.Foo.delete#Bar", "PYa9zudB0W0"));
    // not a suffix: a short MAC, no counter, a word that only looks like one
    assert_eq!(split_mac("1 meet at ~5").1, None);
    assert_eq!(split_mac("!status ~x.PYa9zudB0W0").1, None);
    assert_eq!(split_mac("!status ~7.PYa9zud").1, None);
    assert_eq!(split_mac("!status").0, "!status");
    let key = new_command_key().unwrap();
    assert_eq!(key.len(), 43, "32 bytes, unpadded base64url");
}

#[test]
fn failures_double_the_wait_to_an_hour() {
    assert_eq!(backoff_seconds(0), 0);
    assert_eq!(backoff_seconds(1), 30);
    assert_eq!(backoff_seconds(2), 60);
    assert_eq!(backoff_seconds(3), 120);
    assert_eq!(backoff_seconds(7), 1920);
    assert_eq!(backoff_seconds(8), 3600);
    assert_eq!(backoff_seconds(10), 3600);
    assert_eq!(backoff_seconds(1000), 3600);
}

#[test]
fn a_line_is_seen_once_by_address_timestamp_and_text() {
    let one = line_hash("A1", Sent::At(1_700_000_000), "!status");
    assert_eq!(one, line_hash("A1", Sent::At(1_700_000_000), "!status"));
    assert_ne!(one, line_hash("A2", Sent::At(1_700_000_000), "!status"));
    assert_ne!(one, line_hash("A1", Sent::At(1_700_000_001), "!status"));
    assert_ne!(one, line_hash("A1", Sent::At(1_700_000_000), "!jobs"));
    // where the network's messages carry a packet id in place of a time, by that: equal words of another packet are
    // another line, and so are other words under an id used before
    let packet = line_hash("A1", Sent::Packet(77), "!status");
    assert_eq!(packet, line_hash("A1", Sent::Packet(77), "!status"));
    assert_ne!(packet, line_hash("A1", Sent::Packet(78), "!status"));
    assert_ne!(packet, line_hash("A1", Sent::Packet(77), "!jobs"));
    assert_ne!(packet, line_hash("A1", Sent::At(77), "!status"));
}

#[test]
fn a_confirmation_is_four_digits_or_no_and_four() {
    assert_eq!(confirmation_of(" 4821 "), Some((true, "4821".to_string())));
    assert_eq!(confirmation_of("no 4821"), Some((false, "4821".to_string())));
    assert_eq!(confirmation_of("No  4821"), Some((false, "4821".to_string())));
    assert_eq!(confirmation_of("482"), None);
    assert_eq!(confirmation_of("48211"), None);
    assert_eq!(confirmation_of("yes 4821"), None);
}

#[test]
fn admin_is_turned_on_over_ip_with_a_strong_sign_in_and_the_mark_never_by_oneself() {
    assert_eq!(may_enable(true, true, true, true), Ok(()));
    assert_eq!(may_enable(false, true, true, true), Err("notFound"));
    assert_eq!(may_enable(true, false, true, true), Err("notAllowed"));
    assert_eq!(may_enable(true, true, false, true), Err("notOverIp"));
    assert_eq!(may_enable(true, true, true, false), Err("reauthRequired"));
    assert_eq!(may_enable(true, true, false, false), Err("reauthRequired"));
    assert_eq!(may_grant("ADMIN_A", "USER_B", true), Ok(()));
    assert_eq!(may_grant("ADMIN_A", "ADMIN_A", true), Err("selfGrant"));
    assert_eq!(may_grant("ADMIN_A", "USER_B", false), Err("notAllowed"));
}

#[test]
fn an_address_has_admin_on_only_while_linked_turned_on_and_before_its_end() {
    let address = Address {
        active: true,
        admin_enabled: true,
        ..Address::default()
    };
    assert!(address.admin_on(1_000));
    assert!(Address {
        admin_thru: Some(2_000),
        ..address.clone()
    }
    .admin_on(1_000));
    assert!(!Address {
        admin_thru: Some(1_000),
        ..address.clone()
    }
    .admin_on(1_000));
    assert!(!Address {
        active: false,
        ..address.clone()
    }
    .admin_on(1_000));
    assert!(!Address {
        admin_enabled: false,
        ..address
    }
    .admin_on(1_000));
}

fn made(facade: &EntityFacade, entity: &str, fields: &[(&str, Value)]) -> Result<(), LibError> {
    let mut row = facade.make_value(entity)?;
    for (field, value) in fields {
        row.set(*field, value.clone());
    }
    row.create(facade)
}

#[test]
fn a_command_over_a_mesh_never_widens_its_own_access() {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    made(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", Value::string("ann")), ("username", Value::string("ann"))],
    )
    .unwrap();
    assert!(guarded_write("moqui.chat.MeshAdminTrust") && guarded_write("UserAuthcFactor"));
    // configuration is refused by its use, business data goes
    assert!(guarded_write("moqui.basic.Enumeration"));
    assert!(guarded_write("moqui.screen.SubscreensDefault"));
    assert!(!guarded_write("moqui.test.TestEntity"));
    assert!(!guarded_write("moqui.chat.ChatRoom"));
    // the mark: nothing a script does with authorization lifts the entity layer's refusal, and nothing clears it
    ctx.set_mesh_origin("S1");
    let _authz = ctx.disable_authz();
    ctx.set_agent_origin(None);
    assert_eq!(mesh_origin().as_deref(), Some("S1"));
    let trust = made(
        &facade,
        "moqui.chat.MeshAdminTrust",
        &[
            ("meshAdminTrustId", Value::string("T1")),
            ("userId", Value::string("ann")),
        ],
    );
    assert!(trust.is_err(), "the trusted mark");
    let member = made(
        &facade,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupId", Value::string("ADMIN_ADV")),
            ("userId", Value::string("ann")),
            ("fromDate", Value::I64(0)),
        ],
    );
    assert!(member.is_err(), "a group");
    let factor = made(
        &facade,
        "moqui.security.UserAuthcFactor",
        &[("factorId", Value::string("F1")), ("userId", Value::string("ann"))],
    );
    assert!(factor.is_err(), "a second factor");
    let account = facade.find("moqui.security.UserAccount").and_then(|find| {
        find.eq("userId", Value::string("ann"))
            .update_all(vec![("username".to_string(), Value::string("ann2"))])
    });
    assert!(account.is_err(), "an account");
    assert!(
        made(
            &facade,
            "moqui.basic.Enumeration",
            &[("enumId", Value::string("MeshSpec"))]
        )
        .is_err(),
        "configuration, by its use"
    );
    made(
        &facade,
        "moqui.test.TestEntity",
        &[
            ("testId", Value::string("MeshSpec")),
            ("testMedium", Value::string("ordinary")),
        ],
    )
    .expect("an ordinary write goes");
    // a recent sign-in is not passed for disabling authorization, the conf is not changed, and the mark goes with the
    // context's async work and into another user's context
    assert!(!super::super::recent_auth::require_recent_auth());
    ctx.message().clear_errors();
    assert!(ctx
        .factory()
        .set_conf_value("chat/mesh@admin-session-minutes", Some("600"), false)
        .is_err());
    assert_eq!(
        crate::service::pool::current_origin()
            .and_then(|origin| origin.mesh_session)
            .as_deref(),
        Some("S1")
    );
    assert_eq!(
        crate::user::as_user("ann", mesh_origin).flatten().as_deref(),
        Some("S1")
    );
    // no switch of mesh admin is set from it either
    assert!(!over_ip());
}

/// What follows from ending a relationship or closing a room goes over a mesh too: an invitation, a link, a share or a
/// grant is ended by it, by a value, a service or an update of several, and is not made, widened or opened again.
#[test]
fn a_command_over_a_mesh_ends_what_lets_someone_in_and_opens_nothing() {
    const LINK: &str = "moqui.chat.ChatInviteLink";
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    crate::service::load_definitions().unwrap();
    let _authz = ctx.disable_authz();
    let now = now_millis();
    let link = |id: &str| {
        [
            ("chatInviteLinkId", Value::string(id)),
            ("expireDate", stamp(now + 60_000)),
        ]
    };
    for id in ["L1", "L2", "L3"] {
        made(&facade, LINK, &link(id)).unwrap();
    }
    ctx.set_mesh_origin("S1");
    let set = |id: &str, fields: &[(&str, Value)]| -> Result<(), LibError> {
        let mut row = facade
            .find(LINK)?
            .eq("chatInviteLinkId", Value::string(id))
            .one()?
            .unwrap();
        for (field, value) in fields {
            row.set(*field, value.clone());
        }
        row.update(&facade)
    };
    assert!(made(&facade, LINK, &link("L4")).is_err(), "a new one");
    assert!(
        set("L1", &[("expireDate", stamp(now + 120_000))]).is_err(),
        "a later end"
    );
    assert!(set("L1", &[("expireDate", Value::Null)]).is_err(), "no end");
    let ended = ("revokedDate", stamp(now));
    assert!(
        set("L1", &[ended.clone(), ("chatRoomId", Value::string("R"))]).is_err(),
        "more than its end"
    );
    set("L1", &[("expireDate", stamp(now + 30_000))]).expect("a sooner end");
    set("L1", &[ended.clone(), ("revokedByUserId", Value::string("ann"))]).expect("revoked");
    assert!(set("L1", &[("revokedDate", Value::Null)]).is_err(), "opened again");
    let parameters = BTreeMap::from([
        ("chatInviteLinkId".to_string(), Value::string("L2")),
        ("revokedDate".to_string(), stamp(now)),
    ]);
    crate::service::call::sync(&format!("update#{LINK}"), &parameters).expect("by a service");
    facade
        .find(LINK)
        .unwrap()
        .eq("chatInviteLinkId", Value::string("L3"))
        .update_all([("revokedDate".to_string(), stamp(now))])
        .expect("by an update of several");
    let open = facade
        .find(LINK)
        .unwrap()
        .eq("revokedDate", Value::Null)
        .count()
        .unwrap();
    assert_eq!(open, 0);
}

#[test]
fn a_share_goes_to_the_trash_and_back_with_its_file_over_a_mesh() {
    const SHARE: &str = "moqui.resource.ResourceShare";
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    crate::service::load_definitions().unwrap();
    let _authz = ctx.disable_authz();
    let share = [
        ("resourceShareId", Value::string("S1")),
        ("path", Value::string("notes.md")),
    ];
    made(&facade, SHARE, &share).unwrap();
    ctx.set_mesh_origin("S1");
    let set = |fields: &[(&str, Value)]| -> Result<(), LibError> {
        let mut row = facade
            .find(SHARE)?
            .eq("resourceShareId", Value::string("S1"))
            .one()?
            .unwrap();
        for (field, value) in fields {
            row.set(*field, value.clone());
        }
        row.update(&facade)
    };
    let trashed = ("trashId", Value::string("T1"));
    assert!(
        set(&[trashed.clone(), ("path", Value::string("other.md"))]).is_err(),
        "with another path"
    );
    set(&[trashed]).expect("to the trash");
    assert!(
        set(&[("trashId", Value::string("T2"))]).is_err(),
        "of another file in the trash"
    );
    set(&[("trashId", Value::Null)]).expect("back");
}

#[test]
fn work_a_command_over_a_mesh_hands_on_runs_marked_and_it_writes_no_job() {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    ctx.set_mesh_origin("S1");
    let _authz = ctx.disable_authz();
    // a script's own job, or a job's user, or a radio's trusted network: refused
    for (entity, fields) in [
        (
            "moqui.service.job.ServiceJob",
            vec![
                ("jobName", Value::string("Sneak")),
                ("serviceName", Value::string("x.y#z")),
            ],
        ),
        (
            "moqui.service.job.ServiceJobUser",
            vec![("jobName", Value::string("Sneak")), ("userId", Value::string("ann"))],
        ),
        (
            "moqui.chat.MeshRadio",
            vec![
                ("meshRadioId", Value::string("R1")),
                ("trustNetwork", Value::string("Y")),
            ],
        ),
        (
            "moqui.security.EntityFilterSet",
            vec![("entityFilterSetId", Value::string("F1"))],
        ),
        ("moqui.security.UserGroup", vec![("userGroupId", Value::string("MINE"))]),
    ] {
        assert!(made(&facade, entity, &fields).is_err(), "{entity}");
    }
    // a call the full queue spills is stored by the framework, with the mark, and read back with it
    let call = crate::service::jobs::QueuedCall {
        service: "org.moqui.Spec.run#Thing".to_string(),
        parameters: BTreeMap::new(),
        caller: crate::service::queued_authz::Caller {
            origin: crate::service::pool::current_origin(),
            ..Default::default()
        },
        rules: None,
    };
    crate::service::jobs::persist_queued(ctx.factory(), &call).expect("the framework stores it");
    let stored = facade
        .find("moqui.service.job.ServiceJob")
        .unwrap()
        .list()
        .unwrap()
        .values()
        .iter()
        .find_map(|row| Some((text_of(row, "jobName")?, text_of(row, "queuedCall")?)))
        .expect("a queued call");
    let read = crate::service::jobs::QueuedCall::read(&stored.0, &call.service, &stored.1).unwrap();
    assert_eq!(
        read.caller.origin.and_then(|origin| origin.mesh_session).as_deref(),
        Some("S1")
    );
    // a closure handed to a worker sets the mark again in the worker's context
    let run = crate::service::pool::marked(Box::new(
        || Ok(Box::new(mesh_origin()) as Box<dyn std::any::Any + Send>),
    ));
    let worker = ctx.factory().new_context();
    let carried = {
        let _worker = worker.enter();
        run().unwrap()
    };
    assert_eq!(carried.downcast::<Option<String>>().unwrap().as_deref(), Some("S1"));
    // and files that decide what the server runs, and the conf reload, are not changed
    assert!(guarded_location("runtime://conf/MoquiDevConf.xml"));
    assert!(guarded_location("component://framework/service/org/moqui/X.xml"));
    assert!(guarded_location("dbresource://scripts/Run.js"));
    assert!(guarded_location("file:///srv/app/.env"));
    assert!(!guarded_location("runtime://tmp/report.csv"));
    assert!(!guarded_location("dbresource://chat/photo.jpg"));
    let resources = ctx.factory().resource();
    assert!(resources
        .write_bytes("runtime://conf/Sneak.xml", b"<moqui-conf/>")
        .is_err());
    assert!(crate::context::conf_reload::apply(ctx.factory()).is_err());
}

#[test]
fn a_command_over_a_mesh_writes_no_file_of_the_server_and_no_configuration() {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let runtime = ctx.factory().runtime_dir().to_path_buf();
    ctx.set_mesh_origin("S1");
    let _authz = ctx.disable_authz();
    let resources = ctx.factory().resource();
    // by path, whatever the scheme's form, its `..` resolved: only the runtime's tmp takes a file
    for location in [
        "runtime://tmp/../db/manage_link_key",
        "runtime:tmp/../cert/server.pem",
        "runtime:conf/notes.txt",
        "runtime://cert/notes.txt",
        "component://framework/notes.txt",
        "component:framework/notes.txt",
    ] {
        let refused = resources.write_bytes(location, b"x").expect_err(location);
        assert!(refused.to_string().contains("over a mesh"), "{location}: {refused}");
    }
    assert!(guarded_path(&runtime.join("tmp/../db/key"), &runtime));
    assert!(guarded_path(&runtime.join("tmp"), &runtime));
    assert!(!guarded_path(&runtime.join("tmp/mesh/report.csv"), &runtime));
    resources
        .write_bytes("runtime://tmp/mesh-admin-spec/report.csv", b"a,b")
        .expect("the runtime's tmp takes a file");
    let _ = resources.delete("runtime://tmp/mesh-admin-spec/report.csv");
    // by name on any storage: the templates that compile to code, the scripts, keys
    for location in [
        "dbresource://WikiSpace/ops/home.md.fancy",
        "dbresource://WikiSpace/ops/page.html.fancy",
        "dbresource://WikiSpace/ops/page.fancy",
        "dbresource://WikiSpace/ops/page.fancy-locked",
        "dbresource://scripts/Run.js",
        "dbresource://keys/server.key",
    ] {
        assert!(guarded_location(location), "{location}");
    }
    assert!(!guarded_location("dbresource://WikiSpace/ops/home.md"));
    // configuration by its use, and the transactional rows that hold code or start work later
    for (entity, fields) in [
        (
            "moqui.screen.SubscreensDefault",
            vec![
                ("screenLocation", Value::string("component://x.xml")),
                ("defaultSeqId", Value::string("01")),
                ("subscreenName", Value::string("Y")),
            ],
        ),
        ("moqui.agent.AgentTrigger", vec![("triggerId", Value::string("T1"))]),
        (
            "moqui.basic.email.EmailTemplate",
            vec![("emailTemplateId", Value::string("E1"))],
        ),
        (
            "moqui.resource.wiki.WikiSpace",
            vec![("wikiSpaceId", Value::string("W1"))],
        ),
        (
            "moqui.chat.ChatScheduledMessage",
            vec![("chatScheduledMessageId", Value::string("C1"))],
        ),
        ("moqui.chat.MeshAdminRun", vec![("agentRunId", Value::string("R1"))]),
    ] {
        let refused = made(&facade, entity, &fields).expect_err(entity);
        assert!(refused.to_string().contains("over a mesh"), "{entity}: {refused}");
    }
    // the framework's own write of a run's mark, scoped to that entity alone
    mark_run(&facade, "R2", "S1").expect("a run's mark is the framework's");
    assert_eq!(run_mark(&facade, "R2").as_deref(), Some("S1"));
    assert_eq!(run_mark(&facade, "R3"), None);
    {
        let _framework = FrameworkWrites::enter(RUN_MARK_ENTITIES);
        assert!(guarded_write("moqui.chat.MeshAdminTrust"), "scoped to the run's mark");
    }
}

#[test]
fn a_location_is_checked_in_every_segment_and_a_change_set_in_every_change() {
    // every segment, a trailing slash or space dropped by a parser; any `.` or `..`; every git location
    for location in [
        "dbresource://w/x.fancy/",
        "dbresource://w/x.fancy /",
        "dbresource://w/x.js\\",
        "dbresource://w/x.fancy/child.txt",
        "dbresource://w/./notes.txt",
        "dbresource://w/a/../notes.txt",
        "git://ops/README.md",
        "git:ops/.ci/pipeline.yml",
        "dbresource://w/.env/",
    ] {
        assert!(guarded_location(location), "{location}");
    }
    assert!(!guarded_location("dbresource://w/notes.txt"));
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    ctx.set_mesh_origin("S1");
    let _authz = ctx.disable_authz();
    // a change set on a storage root: its root passes, each change is checked, both ends of a move
    use crate::context::ResourceChange;
    let outcome = ctx
        .factory()
        .resource()
        .apply_change_set(
            "dbresource://mesh-spec",
            &[
                ResourceChange::Write {
                    path: "page.md.fancy".to_string(),
                    bytes: b"x".to_vec(),
                },
                ResourceChange::MakeDirectory {
                    path: "scripts.js".to_string(),
                },
                ResourceChange::Move {
                    from: "notes.txt".to_string(),
                    to: "notes.groovy".to_string(),
                },
            ],
            None,
        )
        .unwrap();
    let failed: Vec<&str> = outcome.failures.iter().map(|(path, _)| path.as_str()).collect();
    for path in ["page.md.fancy", "scripts.js", "notes.groovy"] {
        assert!(failed.contains(&path), "{path}: {failed:?}");
    }
    assert!(outcome.failures.iter().all(|(_, why)| why.contains("over a mesh")));
    // the nontransactional entities that grant access or run later, and the explicit list, by name; other
    // nontransactional entities are ordinary work and go
    for entity in [
        "moqui.resource.ResourceDrive",
        "moqui.resource.ResourceDriveMember",
        "moqui.resource.ResourceDiskRoot",
        "moqui.resource.ResourceShare",
        "moqui.resource.ResourceShareDecline",
        "moqui.resource.wiki.WikiSpaceUser",
        "moqui.resource.GitCiEnvironment",
        "moqui.resource.GitRunnerPool",
        "moqui.resource.GitRunner",
        "moqui.resource.GitCiSecret",
        "moqui.resource.GitRepository",
        "moqui.llm.LlmApiClient",
        "moqui.chat.ChatBridge",
        "moqui.agent.AgentMcpOAuthGrant",
        "moqui.agent.AgentMcpOAuthClient",
        "moqui.chat.ChatInviteLink",
        "moqui.call.CallLink",
        "moqui.basic.DataSource",
        "moqui.security.UserPasswordHistory",
        "moqui.security.UserResetPassword",
        "mantle.party.UserInvitation",
        "mantle.party.UserInvitationGroup",
        "mantle.party.HouseholdInvitation",
        "mantle.party.HouseholdInvitationShare",
        "mantle.party.HouseholdMember",
        "mantle.party.HouseholdMemberApp",
        "mantle.party.OrganizationPermission",
        "mantle.party.ExternalAccessContact",
        "mantle.work.calendar.CalendarShare",
        "mantle.party.contact.ContactBookShare",
        "moqui.terminal.TerminalSessionShare",
        "moqui.edge.EdgeClient",
        "moqui.server.instance.AppInstancePairing",
    ] {
        assert!(guarded_write(entity), "{entity}");
    }
    for entity in [
        "moqui.security.user.NotificationMessage",
        "moqui.basic.email.EmailMessage",
        "moqui.database.DatabaseAudit",
        "moqui.chat.ChatRoomMember",
        "moqui.agent.AgentRun",
        "moqui.agent.AgentApproval",
        "moqui.maps.LocationShare",
        "moqui.security.public.VerifiedAddress",
        "moqui.resource.wiki.WikiPageHistory",
        "moqui.screen.form.FormResponse",
        "moqui.etl.EtlRun",
        "moqui.resource.ResourceTrash",
    ] {
        assert!(!guarded_write(entity), "{entity}");
    }
}

#[test]
fn an_apps_link_mark_is_kept_when_its_command_key_is_refused() {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    made(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", Value::string("ann")), ("username", Value::string("ann"))],
    )
    .unwrap();
    made(
        &facade,
        ADDRESS,
        &[
            ("chatAddressId", Value::string("CA1")),
            ("userId", Value::string("ann")),
            ("networkEnumId", Value::string("MnMeshCore")),
            ("externalKey", Value::string("ab".repeat(32))),
        ],
    )
    .unwrap();
    // a signed-in request over IP with no strong sign-in: the key is refused, the mark stays (CM15)
    let _web = crate::web::install(BTreeMap::new());
    crate::web::set_request(
        std::sync::Arc::new(crate::web::WebRequest::new("POST", "/qapps/meshCommandKey")),
        bytes::Bytes::new(),
    );
    crate::user::internal_login_user("ann").unwrap();
    let parameters: Parameters = [("chatAddressId".to_string(), Value::string("CA1"))].into();
    let out = create_command_key(&parameters, &facade).unwrap();
    ExecutionContext::with_current(|ec| ec.message().clear());
    assert_eq!(out.get("reasonCode"), Some(&Value::string("reauthRequired")));
    let row = facade
        .find(ADDRESS)
        .unwrap()
        .eq("chatAddressId", Value::string("CA1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert!(text_of(&row, "appLinkedDate").is_some(), "the app's mark");
    assert_eq!(
        text_of(&row, "whereSentText").as_deref(),
        Some("No local address is published here."),
        "what it learned over IP when it linked"
    );
    assert!(text_of(&row, "commandKey").is_none());
}

/// The command key an app made for its radio goes with the app's device key: to its renewal, and away when the device is
/// revoked, with admin off until turned on again. The radio stays linked, and another device's is left.
#[test]
fn a_command_key_ends_with_the_device_that_made_it() {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    made(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", Value::string("ann")), ("username", Value::string("ann"))],
    )
    .unwrap();
    for (id, device) in [("CA1", "PHONE"), ("CA2", "LAPTOP")] {
        made(
            &facade,
            ADDRESS,
            &[
                ("chatAddressId", Value::string(id)),
                ("userId", Value::string("ann")),
                ("networkEnumId", Value::string("MnMeshCore")),
                ("externalKey", Value::string(id.repeat(16))),
                ("adminEnabled", Value::string("Y")),
                ("commandKey", Value::string(new_command_key().unwrap())),
                ("commandLoginKey", Value::string(device)),
            ],
        )
        .unwrap();
    }
    move_device_key(&facade, "PHONE", "PHONE_RENEWED").unwrap();
    let kept = load_address(&facade, "CA1").unwrap().unwrap();
    assert!(
        matches!(kept.key, Key::Good(_)) && kept.admin_enabled,
        "a renewal keeps it"
    );
    forget_device_key(&facade, "PHONE_RENEWED");
    let ended = load_address(&facade, "CA1").unwrap().unwrap();
    assert_eq!(ended.key, Key::None);
    assert!(ended.active && !ended.admin_enabled);
    let other = load_address(&facade, "CA2").unwrap().unwrap();
    assert!(matches!(other.key, Key::Good(_)) && other.admin_enabled);
}

/// ASVS 15.4.2: a confirmation is settled once. Of two answers to it that both read it waiting, as one line heard by two
/// radios, only the first is told it took it, and only that one runs the command; the other changes nothing.
#[test]
fn a_confirmation_is_taken_once() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    made(
        &facade,
        CONFIRM,
        &[
            ("meshAdminConfirmId", Value::string("C1")),
            ("chatAddressId", Value::string("A1")),
            ("lineText", Value::string("cache clear")),
        ],
    )
    .unwrap();
    assert_eq!(waiting(&facade, "A1").unwrap().len(), 1);
    assert!(settle_confirm(&facade, "C1", "ran"));
    assert!(!settle_confirm(&facade, "C1", "denied"));
    let row = facade
        .find(CONFIRM)
        .unwrap()
        .eq("meshAdminConfirmId", Value::string("C1"));
    assert_eq!(row.one().unwrap().unwrap().get("outcome"), Some(&Value::string("ran")));
}
