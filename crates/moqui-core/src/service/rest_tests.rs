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
use std::path::PathBuf;
use std::sync::Arc;

use moqui_lib::object::Value;

use super::{install, run};
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;

#[test]
fn basic_enum_types_returns_fixture_rows_and_a_service_runs() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(dir.join("service/moqui.rest.xml"), REST_XML).unwrap();
    let service_path = dir.join("service/echo.xml");
    std::fs::write(&service_path, SERVICE_XML).unwrap();
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    install(ctx.factory(), &[dir.join("service/moqui.rest.xml")]);
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&service_path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    insert_type(&facade, "DayOfWeek", "Day of Week");
    insert_type(&facade, "GeoType", "Geo Type");

    let listed = run(&["moqui", "basic", "enumTypes"], "get", &BTreeMap::new()).unwrap();
    assert_eq!(row_count(&listed), 2, "{listed:?}");
    assert_eq!(field(&listed, "DayOfWeek"), Some("Day of Week"));
    assert_eq!(field(&listed, "GeoType"), Some("Geo Type"));

    let one = run(&["moqui", "basic", "enumTypes", "GeoType"], "GET", &BTreeMap::new()).unwrap();
    let Value::Map(one_map) = one else {
        panic!("one result {one:?}");
    };
    assert_eq!(one_map.get("enumTypeId").and_then(Value::as_str), Some("GeoType"));
    assert_eq!(one_map.get("description").and_then(Value::as_str), Some("Geo Type"));

    let mut params = BTreeMap::new();
    params.insert("note".to_string(), Value::string("hello"));
    let echoed = run(&["moqui", "basic", "echo"], "post", &params).unwrap();
    let Value::Map(echoed_map) = echoed else {
        panic!("service result {echoed:?}");
    };
    assert_eq!(echoed_map.get("echoed").and_then(Value::as_str), Some("hello"));

    // The method comes from the request, so a parameter named _method changes nothing.
    let mut sneaky = BTreeMap::new();
    sneaky.insert("_method".to_string(), Value::string("post"));
    let err = run(&["moqui", "basic", "echo"], "get", &sneaky).unwrap_err();
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::MethodNotAllowed,
        "{err}"
    );
    let err = run(&["moqui", "basic", "nothing"], "get", &BTreeMap::new()).unwrap_err();
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::NotFound,
        "{err}"
    );
    // SEC-RTE-13: nobody signed in is not told the resources of the level; a signed-in caller is
    assert!(!err.to_string().contains("enumTypes"), "{err}");
    crate::user::session::set_user("U1", "ada");
    let err = run(&["moqui", "basic", "nothing"], "get", &BTreeMap::new()).unwrap_err();
    assert!(err.to_string().contains("enumTypes"), "{err}");
    crate::user::session::clear_login();
    let err = run(&["nope"], "get", &BTreeMap::new()).unwrap_err();
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::NotFound,
        "{err}"
    );
}

/// A REST path's frames are not artifact hits, but the service it calls is: its span is a child of the request's,
/// with no span for the path frames between them.
#[cfg(feature = "telemetry")]
#[test]
fn a_rest_service_is_a_span_of_the_request() {
    use crate::entity::document::Document;
    use crate::telemetry::{Exporter, SpanKind};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Memory(Mutex<Vec<Document>>);
    impl Exporter for Memory {
        fn export(&self, index: &str, documents: Vec<Document>) -> Result<usize, moqui_lib::error::Error> {
            let count = documents.len();
            if index == "otel_spans" {
                self.0.lock().unwrap().extend(documents);
            }
            Ok(count)
        }
    }
    let dir = std::env::temp_dir().join(format!("moqui-rest-telemetry-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(dir.join("service/moqui.rest.xml"), REST_XML).unwrap();
    std::fs::write(dir.join("service/echo.xml"), SERVICE_XML).unwrap();
    let facade = crate::testing::open();
    let ctx =
        ExecutionContextFactory::test_context_with_conf("<moqui-conf><telemetry sample-ratio=\"1\"/></moqui-conf>");
    install(ctx.factory(), &[dir.join("service/moqui.rest.xml")]);
    ctx.factory().set_entity(facade.clone());
    let telemetry = crate::telemetry::for_factory(ctx.factory());
    let memory = Arc::new(Memory::default());
    telemetry.set_exporter(memory.clone());
    let root_id;
    {
        let _entered = ctx.enter();
        // Registers the service file, as the first test does.
        let failures = crate::service::lint(&[dir.join("service/echo.xml")]).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
        let root = telemetry.start_span("POST", SpanKind::Server, None);
        root_id = root.context().unwrap().span_id;
        {
            let _trace = crate::telemetry::attach(root.context());
            let mut params = BTreeMap::new();
            params.insert("note".to_string(), Value::string("traced"));
            run(&["moqui", "basic", "echo"], "post", &params).unwrap();
        }
        root.finish();
    }
    telemetry.flush();
    let spans = memory.0.lock().unwrap();
    let named = |name: &str| {
        spans
            .iter()
            .find(|span| span.get("name").and_then(Value::as_str) == Some(name))
            .map(|span| {
                span.get("parent_span_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            })
    };
    assert_eq!(named("echo.ping#Rest"), Some(root_id.to_string()), "{spans:?}");
    for path in ["/moqui", "/moqui/basic", "/moqui/basic/echo"] {
        assert_eq!(named(path), None, "{path}: {spans:?}");
    }
    drop(spans);
    telemetry.shutdown();
}

/// As Java's `RestApi`: identity-admin entities are refused, a `UserAccount` write loses the password fields and the
/// identity fields (an ADMIN's too, [`an_admins_entity_write_of_an_account_takes_no_identity_field`]), secret-config
/// writes need ADMIN, and results never carry the password fields.
#[test]
fn entity_resources_keep_sensitive_entities_and_fields_out() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-sensitive-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(
        dir.join("service/sec.rest.xml"),
        r#"<resource name="sec" require-authentication="false">
                <resource name="keys"><method type="get"><entity name="moqui.security.UserLoginKey" operation="list"/></method></resource>
                <resource name="users">
                    <method type="get"><entity name="moqui.security.UserAccount" operation="list"/></method>
                    <method type="post"><entity name="moqui.security.UserAccount" operation="create"/></method>
                </resource>
                <resource name="servers"><method type="post"><entity name="moqui.basic.email.EmailServer" operation="create"/></method></resource>
            </resource>"#,
    )
    .unwrap();
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    install(ctx.factory(), &[dir.join("service/sec.rest.xml")]);
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    create(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", "U1"), ("username", "u1"), ("currentPassword", "hash")],
    );
    let unauthorized =
        |err: &crate::context::Error| crate::context::ErrorKind::of(err) == crate::context::ErrorKind::Unauthorized;

    let err = run(&["sec", "keys"], "get", &BTreeMap::new()).unwrap_err();
    assert!(unauthorized(&err), "{err}");

    let listed = run(&["sec", "users"], "get", &BTreeMap::new()).unwrap();
    let Value::List(rows) = &listed else {
        panic!("list {listed:?}")
    };
    let Value::Map(row) = &rows[0] else {
        panic!("row {listed:?}")
    };
    assert_eq!(row.get("userId").and_then(Value::as_str), Some("U1"));
    assert!(!row.contains_key("currentPassword"), "{row:?}");

    let mut params = BTreeMap::new();
    params.insert("userId".to_string(), Value::string("U2"));
    params.insert("username".to_string(), Value::string("u2"));
    params.insert("currentPassword".to_string(), Value::string("chosen"));
    run(&["sec", "users"], "post", &params).unwrap();
    let stored = facade
        .find("moqui.security.UserAccount")
        .unwrap()
        .eq("userId", Value::string("U2"))
        .one()
        .unwrap()
        .expect("created");
    assert!(stored.get("currentPassword").is_none_or(Value::is_null));
    assert!(
        stored.get("username").is_none_or(Value::is_null),
        "no identity field is taken"
    );

    let mut server = BTreeMap::new();
    server.insert("emailServerId".to_string(), Value::string("E1"));
    let err = run(&["sec", "servers"], "post", &server).unwrap_err();
    assert!(unauthorized(&err), "{err}");
}

/// A mail server a mail client account owns (`ownsEmailServer` Y) is changed through the account only: an ADMIN's
/// generic entity REST (`/rest/e1`) and Service REST entity update or delete of it is refused and leaves it as it was,
/// while a relay no account owns is still written.
#[test]
fn an_account_owned_email_server_is_not_written_by_generic_rest_even_by_admin() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-owned-server-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(
        dir.join("service/own.rest.xml"),
        r#"<resource name="own" require-authentication="false"><resource name="servers"><id name="emailServerId">
                <method type="patch"><entity name="moqui.basic.email.EmailServer" operation="update"/></method>
                <method type="delete"><entity name="moqui.basic.email.EmailServer" operation="delete"/></method>
            </id></resource></resource>"#,
    )
    .unwrap();
    let facade = crate::testing::open();
    facade.set_disable_fk_create(true);
    let ctx = ExecutionContextFactory::test_context();
    install(ctx.factory(), &[dir.join("service/own.rest.xml")]);
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    create(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", "OWNADMIN"), ("username", "ownadmin")],
    );
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userId", Value::string("OWNADMIN"));
    member.set("userGroupId", Value::string("ADMIN"));
    member.set(
        "fromDate",
        moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
    );
    member.create(&facade).unwrap();
    for id in ["OWNED", "RELAY"] {
        create(
            &facade,
            "moqui.basic.email.EmailServer",
            &[("emailServerId", id), ("storeHost", "imap.example.com")],
        );
    }
    create(
        &facade,
        "moqui.basic.email.EmailAccount",
        &[
            ("emailAccountId", "ACCT"),
            ("emailServerId", "OWNED"),
            ("ownsEmailServer", "Y"),
        ],
    );
    crate::user::internal_login_user("ownadmin").unwrap();
    assert!(crate::user::is_in_group("ADMIN").unwrap());
    let store_host = |id: &str| {
        facade
            .find("moqui.basic.email.EmailServer")
            .unwrap()
            .eq("emailServerId", Value::string(id))
            .use_cache(false)
            .one()
            .unwrap()
            .and_then(|row| row.get("storeHost").and_then(Value::as_str).map(str::to_string))
    };
    let unauthorized =
        |err: &crate::context::Error| crate::context::ErrorKind::of(err) == crate::context::ErrorKind::Unauthorized;
    let repoint = |id: &str| {
        BTreeMap::from([
            ("emailServerId".to_string(), Value::string(id)),
            ("storeHost".to_string(), Value::string("127.0.0.1")),
        ])
    };

    // /rest/e1
    for verb in ["patch", "delete"] {
        let err = facade
            .rest(verb, "moqui.basic.email.EmailServer", &repoint("OWNED"))
            .unwrap_err();
        assert_eq!(
            crate::context::ErrorKind::of(&err),
            crate::context::ErrorKind::Unauthorized,
            "{verb}: {err}"
        );
    }
    // Service REST entity resources
    let err = run(&["own", "servers", "OWNED"], "patch", &repoint("OWNED")).unwrap_err();
    assert!(unauthorized(&err), "{err}");
    let err = run(&["own", "servers", "OWNED"], "delete", &repoint("OWNED")).unwrap_err();
    assert!(unauthorized(&err), "{err}");
    assert_eq!(store_host("OWNED").as_deref(), Some("imap.example.com"));

    facade
        .rest("patch", "moqui.basic.email.EmailServer", &repoint("RELAY"))
        .unwrap();
    assert_eq!(store_host("RELAY").as_deref(), Some("127.0.0.1"));
    crate::user::logout().unwrap();
}

/// A `UserAccount` written through a Service REST entity resource takes none of its identity fields, an ADMIN's write
/// included (plans/archive/Security-Review-Medium.md SEC-ADM-81): the email address a reset is mailed to, the sign-in name, the
/// provider link and the disabled flag are changed only through `update#UserAccount`, whose rules (another account
/// holding more access than the caller, a recent sign-in) an entity update would pass by; so are the terminate date (a
/// cleared one reopens an ended account), the display-account mark and the password hint (SEC-ADM-89). The full name is
/// still taken.
#[test]
fn an_admins_entity_write_of_an_account_takes_no_identity_field() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-identity-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(
        dir.join("service/acct.rest.xml"),
        r#"<resource name="acct" require-authentication="false"><resource name="users">
                <method type="post"><entity name="moqui.security.UserAccount" operation="create"/></method>
                <id name="userId"><method type="patch"><entity name="moqui.security.UserAccount" operation="update"/></method></id>
            </resource></resource>"#,
    )
    .unwrap();
    let facade = crate::testing::open();
    facade.set_disable_fk_create(true);
    let ctx = ExecutionContextFactory::test_context();
    install(ctx.factory(), &[dir.join("service/acct.rest.xml")]);
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    create(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", "IDADMIN"), ("username", "idadmin")],
    );
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userId", Value::string("IDADMIN"));
    member.set("userGroupId", Value::string("ADMIN"));
    member.set(
        "fromDate",
        moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
    );
    member.create(&facade).unwrap();
    create(
        &facade,
        "moqui.security.UserAccount",
        &[
            ("userId", "IDTARGET"),
            ("username", "idtarget"),
            ("emailAddress", "target@example.com"),
            ("disabled", "N"),
            ("passwordHint", "the old hint"),
        ],
    );
    {
        let mut ended = facade.make_value("moqui.security.UserAccount").unwrap();
        ended.set("userId", Value::string("IDTARGET"));
        ended.set(
            "terminateDate",
            moqui_lib::object::basic_convert(&Value::I64(1_000_000), "Timestamp").value,
        );
        ended.update(&facade).unwrap();
    }
    crate::user::internal_login_user("idadmin").unwrap();
    assert!(crate::user::is_in_group("ADMIN").unwrap());
    let changes = BTreeMap::from([
        ("userId".to_string(), Value::string("IDTARGET")),
        ("userFullName".to_string(), Value::string("Target Renamed")),
        ("emailAddress".to_string(), Value::string("taker@example.net")),
        ("username".to_string(), Value::string("taken")),
        ("canonicalUsername".to_string(), Value::string("idadmin")),
        ("externalUserId".to_string(), Value::string("taker-subject")),
        ("disabled".to_string(), Value::string("Y")),
        ("terminateDate".to_string(), Value::string("")),
        ("displayAccount".to_string(), Value::string("Y")),
        ("passwordHint".to_string(), Value::string("taker's hint")),
    ]);
    run(&["acct", "users", "IDTARGET"], "patch", &changes).unwrap();
    let stored = facade
        .find("moqui.security.UserAccount")
        .unwrap()
        .eq("userId", Value::string("IDTARGET"))
        .use_cache(false)
        .one()
        .unwrap()
        .expect("the account");
    let text = |name: &str| stored.get(name).and_then(Value::as_str).map(str::to_string);
    assert_eq!(text("userFullName").as_deref(), Some("Target Renamed"));
    assert_eq!(text("emailAddress").as_deref(), Some("target@example.com"));
    assert_eq!(text("username").as_deref(), Some("idtarget"));
    // the form a sign-in finds the account by: never another's name (Sealed-Secrets §3.6)
    assert_ne!(text("canonicalUsername").as_deref(), Some("idadmin"));
    assert_eq!(text("externalUserId"), None);
    assert_eq!(text("disabled").as_deref(), Some("N"));
    assert!(
        stored.get("terminateDate").is_some_and(|value| !value.is_null()),
        "the account stays ended"
    );
    assert_eq!(text("displayAccount"), None);
    assert_eq!(text("passwordHint").as_deref(), Some("the old hint"));

    let made = BTreeMap::from([
        ("userId".to_string(), Value::string("IDMADE")),
        ("username".to_string(), Value::string("made")),
        ("externalUserId".to_string(), Value::string("made-subject")),
    ]);
    run(&["acct", "users"], "post", &made).unwrap();
    let made = facade
        .find("moqui.security.UserAccount")
        .unwrap()
        .eq("userId", Value::string("IDMADE"))
        .use_cache(false)
        .one()
        .unwrap()
        .expect("created");
    assert!(made.get("username").is_none_or(Value::is_null), "{made:?}");
    assert!(made.get("externalUserId").is_none_or(Value::is_null), "{made:?}");
    crate::user::logout().unwrap();
}

/// A declared entity resource answers an encrypted field only as `<field>IsSet` (plans/archive/Security-Review-Medium.md
/// SEC-DAT-03, SEC-MAIL-04: `email/servers` gave mailbox passwords and refresh tokens), takes no condition on it
/// (SEC-DAT-01), never reads without a limit (SEC-RTE-14), and does not write the entity audit log (SEC-RTE-03).
#[test]
fn entity_resources_answer_encrypted_fields_as_set_and_read_a_page_at_most() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-encrypted-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(
        dir.join("service/enc.rest.xml"),
        r#"<resource name="enc" require-authentication="false">
                <resource name="syncs"><method type="get"><entity name="moqui.entity.sync.EntitySync" operation="list"/></method>
                    <id name="entitySyncId"><method type="get"><entity name="moqui.entity.sync.EntitySync" operation="one"/></method></id></resource>
                <resource name="enums"><method type="get"><entity name="moqui.basic.Enumeration" operation="list"/></method></resource>
                <resource name="audit"><method type="post"><entity name="moqui.entity.EntityAuditLog" operation="create"/></method></resource>
                <resource name="custom"><id name="testId"><method type="get"><entity name="moqui.test.TestCustom" operation="one"/></method>
                    <method type="patch"><entity name="moqui.test.TestCustom" operation="update"/></method></id></resource>
            </resource>"#,
    )
    .unwrap();
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    install(ctx.factory(), &[dir.join("service/enc.rest.xml")]);
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    create(
        &facade,
        "moqui.entity.sync.EntitySync",
        &[
            ("entitySyncId", "S1"),
            ("targetUsername", "partner"),
            ("targetPassword", "sync-secret"),
        ],
    );
    create(&facade, "moqui.entity.sync.EntitySync", &[("entitySyncId", "S2")]);

    let listed = run(&["enc", "syncs"], "get", &BTreeMap::new()).unwrap();
    assert!(!format!("{listed:?}").contains("sync-secret"), "{listed:?}");
    let one = run(&["enc", "syncs", "S2"], "get", &BTreeMap::new()).unwrap();
    let Value::Map(one) = &one else { panic!("one {one:?}") };
    assert_eq!(one.get("targetPasswordIsSet"), Some(&Value::Bool(false)), "{one:?}");
    let one = run(&["enc", "syncs", "S1"], "get", &BTreeMap::new()).unwrap();
    let Value::Map(one) = &one else { panic!("one {one:?}") };
    assert_eq!(one.get("targetPasswordIsSet"), Some(&Value::Bool(true)), "{one:?}");
    assert!(!one.contains_key("targetPassword"), "{one:?}");
    let mut guess = BTreeMap::new();
    guess.insert("targetPassword".to_string(), Value::string("wrong"));
    let Value::List(rows) = run(&["enc", "syncs"], "get", &guess).unwrap() else {
        panic!("a list")
    };
    assert_eq!(rows.len(), 2, "no condition on an encrypted field");

    create(&facade, "moqui.basic.EnumerationType", &[("enumTypeId", "RT14")]);
    for index in 0..120 {
        create(
            &facade,
            "moqui.basic.Enumeration",
            &[("enumId", format!("RT14_{index}").as_str()), ("enumTypeId", "RT14")],
        );
    }
    let mut all = BTreeMap::new();
    all.insert("pageNoLimit".to_string(), Value::string("true"));
    all.insert("enumTypeId".to_string(), Value::string("RT14"));
    let Value::List(rows) = run(&["enc", "enums"], "get", &all).unwrap() else {
        panic!("a list")
    };
    assert_eq!(rows.len(), 100, "pageNoLimit is not taken from a request");

    let mut audit = BTreeMap::new();
    audit.insert(
        "changedEntityName".to_string(),
        Value::string("moqui.security.UserAccount"),
    );
    let err = run(&["enc", "audit"], "post", &audit).unwrap_err();
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::Unauthorized,
        "{err}"
    );

    // of a record's custom fields, the ones the user sees, and a write of no other; entity REST the same
    use crate::testing::json_fields::{limited_record, OPEN_VALUE, SHUT_VALUE, VIEWERS};
    limited_record(&facade);
    let path = ["enc", "custom", "LIMITED"];
    let read = || format!("{:?}", run(&path, "get", &BTreeMap::new()).unwrap());
    let record = |fields: Vec<(&str, Value)>| {
        let id = [("testId", Value::string("LIMITED"))];
        let all = id.into_iter().chain(fields);
        all.map(|(name, value)| (name.to_string(), value)).collect()
    };
    let entity = |verb: &str, fields| facade.rest(verb, "moqui.test.TestCustom", &record(fields));
    let guess = vec![("customFields.shut", Value::string("no value of it"))];
    for shown in [
        read(),
        format!("{:?}", entity("get", vec![]).unwrap()),
        format!("{:?}", entity("get", guess).unwrap()),
    ] {
        assert!(shown.contains(OPEN_VALUE) && !shown.contains(SHUT_VALUE), "{shown}");
    }
    let written = |key: &str| Value::Map([(key.into(), Value::string("written"))].into_iter().collect());
    let write = |key: &str| {
        let fields = BTreeMap::from([("customFields".to_string(), written(key))]);
        run(&path, "patch", &fields).unwrap_err().message().to_string()
    };
    assert_eq!(
        write("shut").replace("shut", "none"),
        write("none"),
        "a limited field is one that is not there"
    );
    let refused = entity("patch", vec![("customFields", written("shut"))]).unwrap_err();
    assert!(refused.to_string().contains("no custom field shut"), "{refused}");
    // one they may change is written (in a new record, as the database here has no merge)
    let made = |id: &str, key: &str| {
        let fields = [("testId", Value::string(id)), ("customFields", written(key))];
        let fields = fields.map(|(name, value)| (name.to_string(), value)).into();
        facade.rest("post", "moqui.test.TestCustom", &fields)
    };
    assert!(made("MADE", "shut").is_err());
    made("MADE", "open").unwrap();
    let stored = facade
        .find("moqui.test.TestCustom")
        .unwrap()
        .eq("testId", Value::string("MADE"));
    assert_eq!(
        stored.one().unwrap().unwrap().get("customFields"),
        Some(&written("open"))
    );
    // and as the Tools app shows a record
    crate::script::run_script(
        "const plain = ec.entity.find('moqui.test.TestCustom').condition('testId', 'LIMITED').one().getPlainValueMap(0);
         const shown = WebUtilities.genericRecord(plain);
         if (shown.customFields.open !== 'value-for-all' || shown.customFields.shut !== undefined || shown.testId !== 'LIMITED') {
             throw new Error(JSON.stringify(shown));
         }",
    )
    .unwrap();

    // a member of the field's group sees and changes it, and an administrator of the custom fields sees it
    let shows = |user: &str, sees: bool| {
        for shown in [read(), format!("{:?}", entity("get", vec![]).unwrap())] {
            assert_eq!(shown.contains(SHUT_VALUE), sees, "{user}: {shown}");
        }
    };
    for (user, sees, changes) in VIEWERS {
        let account = [("userId", user), ("username", user)];
        create(&facade, "moqui.security.UserAccount", &account);
        crate::user::session::set_user(user, user);
        shows(user, sees);
        assert_eq!(made(&format!("BY_{user}"), "shut").is_ok(), changes, "{user}");
    }
    // but not in a run or by a credential that the permission is withheld from
    assert_eq!(crate::user::current_user_id().unwrap().as_deref(), Some("admin"));
    let withheld = crate::user::withhold::Withheld {
        permissions: ["CUSTOM_FIELD_ADMIN".to_string()].into(),
        ..Default::default()
    };
    let narrowed = crate::user::withhold::scoped_withheld(Some(Arc::new(withheld)));
    shows("a narrowed administrator", false);
    drop(narrowed);

    // nor by a credential made for one purpose, which holds the permission and sees what the user's groups do, as does the
    // work of its request; a device's key is a whole one
    for (user, scope, sees) in [
        ("admin", None, true),
        ("admin", Some("tasks"), false),
        ("member", Some("tasks"), true),
        ("admin", None, true),
    ] {
        sign_in_by_key(user, scope);
        assert_eq!(
            crate::user::has_permission("CUSTOM_FIELD_ADMIN").unwrap(),
            user == "admin"
        );
        shows(&format!("{user} by a key of {scope:?}"), sees);
        crate::user::session::set_user(user, user);
        shows(&format!("{user} signed in again after a key of {scope:?}"), sees);
    }
}

/// Sign `user` in by a new key of theirs: one for `scope` alone, or a device's.
fn sign_in_by_key(user: &str, scope: Option<&str>) {
    crate::user::session::forget_narrowed_callers();
    crate::user::session::clear_login();
    crate::user::session::set_user(user, user);
    let key = match scope {
        Some(scope) => crate::user::get_scoped_key(scope, "a client"),
        None => crate::user::get_device_key("a laptop"),
    };
    crate::user::login_user_key_for(&key.unwrap(), scope.unwrap_or_default()).unwrap();
}

#[test]
fn service_metadata_resolves_named_resources_ids_and_extra_paths_without_executing() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-metadata-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("api.rest.xml");
    std::fs::write(&path, r#"<resource name="api"><resource name="items">
            <resource name="named"><method type="get"><service name="literal#Named"/></method></resource>
            <id name="itemId"><resource name="detail"><method type="post"><service name="literal#Detail"/></method></resource></id>
            <method type="get"><entity name="moqui.basic.Enumeration" operation="list"/></method>
            </resource><resource name="browse"><id name="path" allow-extra-path="true">
            <method type="get"><service name="literal#Browse"/></method></id></resource></resource>"#).unwrap();
    let context = ExecutionContextFactory::test_context();
    install(context.factory(), &[path]);
    let _entered = context.enter();
    for (path, method, expected, parameters) in [
        ("api/items/named", "GET", "literal#Named", vec![]),
        (
            "/api/items/123/detail/",
            "post",
            "literal#Detail",
            vec![Value::string("itemId")],
        ),
        ("api/browse", "get", "literal#Browse", vec![Value::string("path")]),
        ("api/browse/a/b", "get", "literal#Browse", vec![Value::string("path")]),
    ] {
        let Value::Map(result) = super::resolve_service(path, method).unwrap() else {
            panic!("map");
        };
        assert_eq!(result["serviceName"].as_str(), Some(expected));
        assert_eq!(result["pathParameters"], Value::List(parameters));
        assert_eq!(result["method"], Value::string(method.to_ascii_lowercase()));
        assert_eq!(
            result["path"],
            Value::string(format!("/rest/s1/{}", path.trim_matches('/')))
        );
    }
    for path in ["", "missing", "api/items", "api/items/123", "api/items/named/missing"] {
        assert!(super::resolve_service(path, "get").is_err(), "{path}");
    }
    assert!(super::resolve_service("api/items/named", "post").is_err());
    assert!(crate::script::eval_condition(
        r#"ec.service.restApi.resolveService("api/items/123/detail", "post").pathParameters[0] === "itemId""#,
    )
    .unwrap());
}

#[test]
fn a_login_is_required_unless_the_resource_waives_it() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-auth-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(
        dir.join("service/secure.rest.xml"),
        r#"<resource name="secure"><resource name="items">
                <method type="get"><entity name="moqui.basic.EnumerationType" operation="list"/></method>
            </resource></resource>"#,
    )
    .unwrap();
    std::fs::write(dir.join("service/broken.rest.xml"), "<resource name=").unwrap();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(crate::testing::open());
    // A broken file beside it does not stop the good one from being served.
    let mut loaded = BTreeMap::new();
    super::load_dir(&mut loaded, &dir.join("service"));
    assert_eq!(loaded.keys().collect::<Vec<_>>(), ["secure"]);
    install(ctx.factory(), &[dir.join("service/secure.rest.xml")]);
    let _entered = ctx.enter();
    let err = run(&["secure", "items"], "get", &BTreeMap::new()).unwrap_err();
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::AuthenticationRequired,
        "{err}"
    );
}

/// The `AT_REST_PATH` frames: an ALWAYS grant on the root path flows to the service, a user without one is
/// refused at the path, and a service that needs no login is still behind the path's authorization.
#[test]
fn rest_path_authz_gates_and_inherits() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-path-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(
        dir.join("service/moqui.rest.xml"),
        r#"<resource name="moqui"><resource name="basic">
                <resource name="echo"><method type="post"><service name="gate.ping#Rest"/></method></resource>
                <resource name="secured"><method type="post"><service name="gate.secure#Rest"/></method></resource>
            </resource></resource>"#,
    )
    .unwrap();
    let service_path = dir.join("service/gate.xml");
    std::fs::write(
        &service_path,
        r#"<services>
                <service verb="ping" noun="Rest" authenticate="false">
                    <out-parameters><parameter name="echoed"/></out-parameters>
                    <actions><script>echoed = "anonymous";</script></actions>
                </service>
                <service verb="secure" noun="Rest">
                    <out-parameters><parameter name="echoed"/></out-parameters>
                    <actions><script>echoed = "secured";</script></actions>
                </service>
            </services>"#,
    )
    .unwrap();
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><artifact-execution-facade>
                <artifact-execution type="AT_REST_PATH" authz-enabled="true"/>
                <artifact-execution type="AT_SERVICE" authz-enabled="true"/>
                <artifact-execution type="AT_ENTITY" authz-enabled="true"/>
            </artifact-execution-facade></moqui-conf>"#,
    );
    install(ctx.factory(), &[dir.join("service/moqui.rest.xml")]);
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    {
        let _authz = ctx.disable_authz();
        let failures = crate::service::lint(std::slice::from_ref(&service_path)).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
        for (user, group) in [("pathadmin", Some("ADMIN")), ("pathplain", None)] {
            create(
                &facade,
                "moqui.security.UserAccount",
                &[("userId", user), ("username", user)],
            );
            if let Some(group) = group {
                let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
                member.set("userId", Value::string(user));
                member.set("userGroupId", Value::string(group));
                member.set(
                    "fromDate",
                    moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
                );
                member.create(&facade).unwrap();
            }
        }
        create(
            &facade,
            "moqui.security.ArtifactGroup",
            &[("artifactGroupId", "MOQUI_API")],
        );
        create(
            &facade,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "MOQUI_API"),
                ("artifactName", "/moqui"),
                ("artifactTypeEnumId", "AT_REST_PATH"),
                ("nameIsPattern", "N"),
                ("inheritAuthz", "Y"),
            ],
        );
        create(
            &facade,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", "MOQUI_API_ADMIN"),
                ("userGroupId", "ADMIN"),
                ("artifactGroupId", "MOQUI_API"),
                ("authzTypeEnumId", "AUTHZT_ALWAYS"),
                ("authzActionEnumId", "AUTHZA_ALL"),
            ],
        );
    }
    let echoed = |value: Value| match value {
        Value::Map(map) => map.get("echoed").and_then(Value::as_str).unwrap_or("").to_string(),
        other => panic!("service result {other:?}"),
    };
    let kind = |err: &crate::context::Error| crate::context::ErrorKind::of(err);
    let none = BTreeMap::new();

    // No one logged in: the path asks for a login, also for the service that needs none.
    let err = run(&["moqui", "basic", "echo"], "post", &none).unwrap_err();
    assert_eq!(kind(&err), crate::context::ErrorKind::AuthenticationRequired, "{err}");

    // ADMIN has no grant on the service itself; the ALWAYS grant on /moqui is inherited.
    crate::user::internal_login_user("pathadmin").unwrap();
    let result = run(&["moqui", "basic", "secured"], "post", &none).unwrap();
    assert_eq!(echoed(result), "secured");
    let result = run(&["moqui", "basic", "echo"], "post", &none).unwrap();
    assert_eq!(echoed(result), "anonymous");
    crate::user::logout().unwrap();

    // A user outside ADMIN is refused at the path, before the service.
    crate::user::internal_login_user("pathplain").unwrap();
    for leaf in ["secured", "echo"] {
        let err = run(&["moqui", "basic", leaf], "post", &none).unwrap_err();
        assert_eq!(kind(&err), crate::context::ErrorKind::Unauthorized, "{leaf}: {err}");
        assert!(err.message().contains("AT_REST_PATH"), "{leaf}: {err}");
    }
    crate::user::logout().unwrap();
}

/// Discovery's walk: every operation with its path, method and what it runs; and whether the user may call one,
/// decided by the same path frames a call pushes, naming the frame that refuses, with no call run.
#[test]
fn rest_operations_list_every_method_and_operation_permitted_asks_the_path_frames() {
    use crate::screen::{PathDecision, PathRefusal};
    let dir = std::env::temp_dir().join(format!("moqui-rest-ops-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(
        dir.join("service/moqui.rest.xml"),
        r#"<resource name="moqui"><resource name="basic" description="Basic things">
                <resource name="echo"><method type="post"><service name="gate.ping#Rest"/></method></resource>
                <resource name="enumTypes" require-authentication="anonymous-view">
                    <method type="get"><entity name="moqui.basic.EnumerationType" operation="list"/></method>
                    <id name="enumTypeId">
                        <method type="put"><entity name="moqui.basic.EnumerationType" operation="update"/></method>
                    </id>
                </resource>
                <resource name="files">
                    <id name="filePath" allow-extra-path="true">
                        <method type="get"><service name="gate.ping#Rest"/></method>
                    </id>
                </resource>
            </resource></resource>"#,
    )
    .unwrap();
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><artifact-execution-facade>
                <artifact-execution type="AT_REST_PATH" authz-enabled="true"/>
            </artifact-execution-facade></moqui-conf>"#,
    );
    install(ctx.factory(), &[dir.join("service/moqui.rest.xml")]);
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    {
        let _authz = ctx.disable_authz();
        for (user, group) in [("opsadmin", Some("ADMIN")), ("opsplain", None)] {
            create(
                &facade,
                "moqui.security.UserAccount",
                &[("userId", user), ("username", user)],
            );
            if let Some(group) = group {
                let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
                member.set("userId", Value::string(user));
                member.set("userGroupId", Value::string(group));
                member.set(
                    "fromDate",
                    moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
                );
                member.create(&facade).unwrap();
            }
        }
        create(
            &facade,
            "moqui.security.ArtifactGroup",
            &[("artifactGroupId", "OPS_API")],
        );
        create(
            &facade,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "OPS_API"),
                ("artifactName", "/moqui"),
                ("artifactTypeEnumId", "AT_REST_PATH"),
                ("nameIsPattern", "N"),
                ("inheritAuthz", "Y"),
            ],
        );
        create(
            &facade,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", "OPS_API_ADMIN"),
                ("userGroupId", "ADMIN"),
                ("artifactGroupId", "OPS_API"),
                ("authzTypeEnumId", "AUTHZT_ALWAYS"),
                ("authzActionEnumId", "AUTHZA_ALL"),
            ],
        );
    }
    let operations = super::rest_operations().unwrap();
    let listed: Vec<(&str, &str, &str)> = operations
        .iter()
        .map(|op| (op.path.as_str(), op.method.as_str(), op.runs.name()))
        .collect();
    assert_eq!(
        listed,
        [
            ("/moqui/basic/echo", "post", "gate.ping#Rest"),
            ("/moqui/basic/enumTypes", "get", "moqui.basic.EnumerationType"),
            (
                "/moqui/basic/enumTypes/{enumTypeId}",
                "put",
                "moqui.basic.EnumerationType"
            ),
            ("/moqui/basic/files/{filePath}", "get", "gate.ping#Rest"),
        ]
    );
    assert_eq!(operations[1].description, "", "a resource's own description");
    assert_eq!(operations[0].runs.service_name().as_deref(), Some("gate.ping#Rest"));
    assert_eq!(
        operations[1].runs.service_name(),
        None,
        "an entity read runs no service"
    );
    assert_eq!(
        operations[2].runs.service_name().as_deref(),
        Some("update#moqui.basic.EnumerationType")
    );
    assert_eq!(operations[1].require_authentication, "anonymous-view");

    let refused = |path: &str, action: &str| {
        PathDecision::Refused(PathRefusal {
            artifact_type: "AT_REST_PATH".to_string(),
            name: path.to_string(),
            action: action.to_string(),
            denied_by_record: false,
        })
    };
    // nobody signed in: the path wants a login
    assert_eq!(
        super::operation_decision("/moqui/basic/echo", "post").unwrap(),
        refused("/moqui/basic/echo", "create")
    );
    crate::user::internal_login_user("opsadmin").unwrap();
    assert!(super::operation_permitted("/moqui/basic/echo", "POST").unwrap());
    assert!(super::operation_permitted("/moqui/basic/enumTypes/{enumTypeId}", "put").unwrap());
    assert!(
        super::operation_permitted("/moqui/basic/enumTypes/AnyType", "put").unwrap(),
        "an id's value"
    );
    assert!(
        super::operation_permitted("/moqui/basic/files/a/b.txt", "get").unwrap(),
        "an id that takes the extra path"
    );
    crate::user::logout().unwrap();
    crate::user::internal_login_user("opsplain").unwrap();
    assert_eq!(
        super::operation_decision("/moqui/basic/echo", "post").unwrap(),
        refused("/moqui/basic/echo", "create")
    );
    // anonymous-view needs no grant of its own, for a user with none as for nobody
    assert!(super::operation_permitted("/moqui/basic/enumTypes", "get").unwrap());
    // the extra path is the id's, which is checked as the last frame; with none, the resource with no such method is
    // the last frame too, and refuses first, as a call's does
    assert_eq!(
        super::operation_decision("/moqui/basic/files/a/b.txt", "get").unwrap(),
        refused("/moqui/basic/files/{filePath}", "view")
    );
    assert_eq!(
        super::operation_decision("/moqui/basic/files", "get").unwrap(),
        refused("/moqui/basic/files", "view")
    );
    let kind = |err: crate::context::Error| crate::context::ErrorKind::of(&err);
    assert_eq!(
        kind(super::operation_decision("/moqui/basic/echo", "get").unwrap_err()),
        crate::context::ErrorKind::MethodNotAllowed
    );
    assert_eq!(
        kind(super::operation_decision("/moqui/nothing", "get").unwrap_err()),
        crate::context::ErrorKind::NotFound
    );
    let stack = crate::context::ExecutionContext::with_current(|ec| ec.artifact_stack_frames().len());
    assert_eq!(stack, Some(0), "the check's frames are popped");
    crate::user::logout().unwrap();
}

/// As Java's `RestResult` and `nestedRemoveNullsFromResultMap`: a service's out-parameters lose the `UserAccount`
/// password fields at any depth, the null out-parameters, and the null fields one map down.
#[test]
fn service_results_lose_user_account_secrets_and_nulls() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-secrets-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(
        dir.join("service/acct.rest.xml"),
        r#"<resource name="acct" require-authentication="false">
                <resource name="accounts"><method type="get"><service name="acct.get#Accounts"/></method></resource>
            </resource>"#,
    )
    .unwrap();
    let service_path = dir.join("service/acct.xml");
    std::fs::write(
        &service_path,
        r#"<services>
                <service verb="get" noun="Accounts" authenticate="false">
                    <in-parameters><parameter name="selected" type="Object" allow-html="any"/></in-parameters>
                    <out-parameters>
                        <parameter name="account" type="Map"/>
                        <parameter name="accounts" type="List"/>
                        <parameter name="nested" type="Map"/>
                        <parameter name="nothing"/>
                        <parameter name="record" type="Map"/>
                        <parameter name="records" type="List"/>
                        <parameter name="keyed" type="List"/>
                        <parameter name="viewed" type="List"/>
                        <parameter name="user" type="Map"/>
                        <parameter name="secret" type="Map"/>
                        <parameter name="secrets" type="Map"/>
                        <parameter name="made" type="Map"/>
                        <parameter name="length" type="Integer"/>
                    </out-parameters>
                    <actions><script>
                        account = {userId: "U1", currentPassword: "hash", passwordSalt: "salt", note: null};
                        record = ec.entity.find("moqui.test.TestCustom").condition("testId", "LIMITED").one();
                        records = ec.entity.find("moqui.test.TestCustom").list();
                        keyed = [selected];
                        viewed = [ec.entity.makeValue("moqui.test.TestCustomView").set("testId", "LIMITED").set("severity", record.customFields.shut)];
                        secret = ec.entity.find("moqui.test.TestSecret").condition("fooId", "S1").one();
                        secrets = {rows: ec.entity.find("moqui.test.FooAndSecret").list()};
                        made = ec.entity.makeValue("moqui.test.TestSecret");
                        made.secretText = "value-made";
                        length = secret.secretText.length;
                        user = ec.entity.find("moqui.security.UserAccount").condition("userId", "U4").one();
                        accounts = [{userId: "U2", resetPassword: "reset", passwordHashType: "SHA", note: null}];
                        nested = {party: {users: [{userId: "U3", passwordBase64: "b64", customFields: {shut: "value-for-few"}}], kept: null}, gone: null};
                        nothing = null;
                    </script></actions>
                </service>
            </services>"#,
    )
    .unwrap();
    let ctx = ExecutionContextFactory::test_context();
    install(ctx.factory(), &[dir.join("service/acct.rest.xml")]);
    let facade = crate::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    crate::testing::json_fields::limited_record(&facade);
    let limited = crate::testing::json_fields::SHUT_VALUE;
    facade.set_crypt(
        crate::entity::crypto::CryptConfig {
            pass: "MoquiDefaultPassword:CHANGEME".to_string(),
            salt: "20201202".to_string(),
            iterations: 10,
            algorithm: "PBEWithHmacSHA256AndAES_128".to_string(),
        },
        Vec::new(),
    );
    create(&facade, "moqui.test.Foo", &[("fooId", "S1"), ("fooText", "seen")]);
    create(
        &facade,
        "moqui.test.TestSecret",
        &[("fooId", "S1"), ("secretText", "value-kept")],
    );
    let user = [("userId", "U4"), ("username", "u4"), ("currentPassword", "kept-hash")];
    create(&facade, "moqui.security.UserAccount", &user);
    let failures = crate::service::lint(std::slice::from_ref(&service_path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");

    let result_for = |user: &str| {
        // a record as a find that selects the key gives it, which the database here has no SQL for
        let mut selected = facade.make_value("moqui.test.TestCustom").unwrap();
        selected.set("testId", Value::string("LIMITED"));
        selected.set("customFields.shut", Value::string(limited));
        let selected = crate::script::host::entities::value_of(selected);
        crate::user::session::set_user(user, user);
        let parameters = BTreeMap::from([("selected".to_string(), selected)]);
        let result = run(&["acct", "accounts"], "get", &parameters).unwrap();
        crate::user::session::reset_session();
        assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
        result
    };
    // a custom field that a find selected by its key, or a view has an alias of, is answered to who sees it alone
    let unseen = moqui_lib::json::to_json(&result_for("outsider"));
    assert!(!unseen.to_string().contains(limited), "{unseen}");
    let result = result_for("admin");
    let answered = moqui_lib::json::to_json(&result);
    // the view's alias is of a key that no definition names, which who administers the custom fields sees
    for (list, name) in [("keyed", "customFields.shut"), ("viewed", "severity")] {
        assert_eq!(unseen[list], serde_json::json!([{"testId": "LIMITED"}]), "{unseen}");
        assert_eq!(answered[list][0][name], limited, "{answered}");
    }

    // an entity value is answered as its fields: no password hash, and none of the custom fields, as some may be limited to
    // groups, for an administrator of them too
    assert_eq!(answered["user"]["username"], "u4", "{answered}");
    assert!(!answered.to_string().contains("kept-hash"), "{answered}");
    for record in [&answered["record"], &answered["records"][0]] {
        assert_eq!(record["testId"], "LIMITED", "{answered}");
        assert!(!record.to_string().contains(limited), "{answered}");
    }
    // of an encrypted field, a view's alias of one and one only set, whether it is set, as entity REST; the script read it
    assert_eq!(answered["secret"]["fooId"], "S1", "{answered}");
    assert_eq!(answered["secrets"]["rows"][0]["fooText"], "seen", "{answered}");
    for record in [&answered["secret"], &answered["secrets"]["rows"][0], &answered["made"]] {
        assert_eq!(record["secretTextIsSet"], true, "{answered}");
        assert!(record.get("secretText").is_none(), "{answered}");
    }
    assert_eq!(answered["length"], 10, "{answered}");
    let Value::Map(result) = &result else {
        panic!("service result {result:?}")
    };
    assert!(!result.contains_key("nothing"), "{result:?}");
    let Some(Value::Map(account)) = result.get("account") else {
        panic!("account {result:?}")
    };
    assert_eq!(account.keys().collect::<Vec<_>>(), ["userId"], "{account:?}");
    let Some(Value::List(accounts)) = result.get("accounts") else {
        panic!("accounts {result:?}")
    };
    let Value::Map(listed) = &accounts[0] else {
        panic!("listed {accounts:?}")
    };
    assert_eq!(listed.keys().collect::<Vec<_>>(), ["userId"], "{listed:?}");
    let Some(Value::Map(nested)) = result.get("nested") else {
        panic!("nested {result:?}")
    };
    assert!(!nested.contains_key("gone"), "{nested:?}");
    let Some(Value::Map(party)) = nested.get("party") else {
        panic!("party {nested:?}")
    };
    // Only one map down, as Java: a null deeper in stays.
    assert_eq!(party.get("kept"), Some(&Value::Null), "{party:?}");
    let Some(Value::List(users)) = party.get("users") else {
        panic!("users {party:?}")
    };
    let Value::Map(user) = &users[0] else {
        panic!("user {users:?}")
    };
    assert_eq!(user.keys().collect::<Vec<_>>(), ["userId"], "{user:?}");
}

/// As Java's `PathNode`: `description` is an attribute, `childPaths` counts the resources and ids under a node, an
/// empty `require-authentication` inherits, a method is keyed by `type` as written, and a method that does not load
/// is left out of a file that is otherwise served.
#[test]
fn rest_files_read_as_java_reads_them() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-read-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(
        dir.join("service/read.rest.xml"),
        r#"<resource name="read" displayName="Read API" description="Reads things" require-authentication="false">
                <resource name="types" require-authentication="">
                    <method type="get"><entity name="moqui.basic.EnumerationType" operation="list"/></method>
                    <method type="post"><other name="nothing"/></method>
                    <method><entity name="moqui.basic.EnumerationType" operation="list"/></method>
                    <id name="enumTypeId"><resource name="detail"/></id>
                </resource>
                <resource name="shout"><method type="GET"><entity name="moqui.basic.EnumerationType" operation="list"/></method></resource>
            </resource>"#,
    )
    .unwrap();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(crate::testing::open());
    let mut loaded = BTreeMap::new();
    super::load_dir(&mut loaded, &dir.join("service"));
    let Value::Map(info) = super::resource_info(&loaded["read"], true) else {
        panic!("info")
    };
    assert_eq!(info["description"], Value::string("Reads things"));
    assert_eq!(info["displayName"], Value::string("Read API"));
    assert_eq!(info["childPaths"], Value::I64(4), "types, its id and detail, and shout");
    assert_eq!(info["childMethods"], Value::I64(2), "{info:?}");
    install(ctx.factory(), &[dir.join("service/read.rest.xml")]);
    let _entered = ctx.enter();
    let kind = |err: &crate::context::Error| crate::context::ErrorKind::of(err);
    // No login: the empty value took the root's `false`.
    assert!(run(&["read", "types"], "get", &BTreeMap::new()).is_ok());
    let err = run(&["read", "types"], "post", &BTreeMap::new()).unwrap_err();
    assert_eq!(kind(&err), crate::context::ErrorKind::MethodNotAllowed, "{err}");
    // The request's method is lower case, so `type="GET"` is never matched.
    let err = run(&["read", "shout"], "GET", &BTreeMap::new()).unwrap_err();
    assert_eq!(kind(&err), crate::context::ErrorKind::MethodNotAllowed, "{err}");
}

/// The OpenAPI of a service method: its path parameter, its other in-parameters as the query of a `get` or the
/// JSON body of a `post`, its out-parameters as the response, and the `enum` of a parameter on an `Enumeration`
/// field, as Java's Swagger.
#[test]
fn openapi_lists_service_parameters_with_their_descriptions_and_enumeration_ids() {
    let dir = std::env::temp_dir().join(format!("moqui-rest-openapi-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(dir.join("service")).unwrap();
    std::fs::write(
        dir.join("service/feeds.rest.xml"),
        r#"<resource name="feeds"><id name="dataFeedId">
                <method type="get"><service name="feeds.get#Feed"/></method>
                <method type="post"><service name="feeds.get#Feed"/></method>
            </id></resource>"#,
    )
    .unwrap();
    let service_path = dir.join("service/feeds.xml");
    std::fs::write(
        &service_path,
        r#"<services>
                <service verb="get" noun="Feed" authenticate="false">
                    <in-parameters>
                        <parameter name="dataFeedId" required="true"><description> The feed </description></parameter>
                        <parameter name="dataFeedTypeEnumId" entity-name="moqui.entity.feed.DataFeed" field-name="dataFeedTypeEnumId"/>
                        <parameter name="count" type="Integer" default-value="10"><description>How many</description></parameter>
                        <parameter name="options" type="Map"/>
                    </in-parameters>
                    <out-parameters><parameter name="feed" type="Map"/></out-parameters>
                    <actions><script>feed = {};</script></actions>
                </service>
            </services>"#,
    )
    .unwrap();
    let facade = crate::testing::open();
    for (id, sequence) in [("DTFDTP_MAN_PULL", 2), ("DTFDTP_RT_PUSH", 1)] {
        let mut row = facade.make_value("moqui.basic.Enumeration").unwrap();
        row.set("enumId", Value::string(id));
        row.set("enumTypeId", Value::string("DataFeedType"));
        row.set("sequenceNum", Value::I64(sequence));
        row.create(&facade).unwrap();
    }
    let ctx = ExecutionContextFactory::test_context();
    install(ctx.factory(), &[dir.join("service/feeds.rest.xml")]);
    ctx.factory().set_entity(facade);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&service_path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");

    let doc = super::openapi_document(&["feeds".to_string()]).unwrap();
    let at = |value: &Value, path: &[&str]| -> Value {
        path.iter().fold(value.clone(), |current, key| match current {
            Value::Map(map) => map.get(*key).cloned().unwrap_or_else(|| panic!("no {key} in {map:?}")),
            other => panic!("not a map at {key}: {other:?}"),
        })
    };
    let ids = Value::List(vec![Value::string("DTFDTP_RT_PUSH"), Value::string("DTFDTP_MAN_PULL")]);
    let get = at(&doc, &["paths", "/feeds/{dataFeedId}", "get"]);
    let Value::List(parameters) = at(&get, &["parameters"]) else {
        panic!("parameters {get:?}")
    };
    let named = |name: &str| {
        parameters
            .iter()
            .find(|item| matches!(item, Value::Map(map) if map["name"] == Value::string(name)))
            .cloned()
    };
    let path = named("dataFeedId").expect("path parameter");
    assert_eq!(at(&path, &["in"]), Value::string("path"));
    assert_eq!(at(&path, &["required"]), Value::Bool(true));
    assert_eq!(at(&path, &["schema", "description"]), Value::string("The feed"));
    let feed_type = named("dataFeedTypeEnumId").expect("query parameter");
    assert_eq!(at(&feed_type, &["in"]), Value::string("query"));
    assert_eq!(at(&feed_type, &["schema", "enum"]), ids);
    let count = named("count").expect("count");
    assert_eq!(at(&count, &["schema", "type"]), Value::string("integer"));
    assert_eq!(at(&count, &["schema", "format"]), Value::string("int32"));
    assert_eq!(at(&count, &["schema", "default"]), Value::string("10"));
    assert_eq!(at(&count, &["schema", "description"]), Value::string("How many"));
    assert!(
        !matches!(at(&feed_type, &["schema"]), Value::Map(map) if map.contains_key("description")),
        "no description, none in the schema"
    );
    assert!(named("options").is_none(), "an object is no query parameter");
    assert_eq!(
        at(
            &get,
            &[
                "responses",
                "200",
                "content",
                "application/json",
                "schema",
                "properties",
                "feed",
                "type"
            ]
        ),
        Value::string("object")
    );

    let post = at(&doc, &["paths", "/feeds/{dataFeedId}", "post"]);
    let body = at(&post, &["requestBody", "content", "application/json", "schema"]);
    assert_eq!(at(&body, &["properties", "dataFeedTypeEnumId", "enum"]), ids);
    assert_eq!(
        at(&body, &["properties", "count", "description"]),
        Value::string("How many")
    );
    assert_eq!(at(&body, &["required"]), Value::List(vec![Value::string("dataFeedId")]));
}

fn create(facade: &EntityFacade, entity: &str, pairs: &[(&str, &str)]) {
    let mut row = facade.make_value(entity).unwrap();
    for (name, value) in pairs {
        row.set(*name, Value::string(*value));
    }
    row.create(facade).unwrap();
}

fn insert_type(facade: &EntityFacade, id: &str, description: &str) {
    let mut row = facade.make_value("moqui.basic.EnumerationType").unwrap();
    row.set("enumTypeId", Value::string(id));
    row.set("description", Value::string(description));
    row.create(facade).unwrap();
}

fn row_count(value: &Value) -> usize {
    let Value::List(items) = value else {
        panic!("list result {value:?}");
    };
    items.len()
}

fn field<'a>(value: &'a Value, id: &str) -> Option<&'a str> {
    let Value::List(items) = value else {
        return None;
    };
    items.iter().find_map(|item| {
        let Value::Map(row) = item else {
            return None;
        };
        let found = row.get("enumTypeId").and_then(Value::as_str)?;
        if found == id {
            row.get("description").and_then(Value::as_str)
        } else {
            None
        }
    })
}

struct DirGuard(PathBuf);
impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const REST_XML: &str = r#"<resource name="moqui" require-authentication="false">
        <resource name="basic">
            <resource name="enumTypes">
                <method type="get"><entity name="moqui.basic.EnumerationType" operation="list"/></method>
                <id name="enumTypeId">
                    <method type="get"><entity name="moqui.basic.EnumerationType" operation="one"/></method>
                </id>
            </resource>
            <resource name="echo">
                <method type="post"><service name="echo.ping#Rest"/></method>
            </resource>
        </resource>
    </resource>"#;

const SERVICE_XML: &str = r#"<services>
        <service verb="ping" noun="Rest" authenticate="false">
            <in-parameters><parameter name="note"/></in-parameters>
            <out-parameters><parameter name="echoed"/></out-parameters>
            <actions><script>echoed = note;</script></actions>
        </service>
    </services>"#;
