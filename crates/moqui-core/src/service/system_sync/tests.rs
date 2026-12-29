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

//! System messages on the in-memory database, with real service workers for the async sends and consumes. The
//! round trip over HTTP (`/rest/sm`) and entity sync, which reads a view entity, are `moqui-host/tests/system_sync.rs`.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use moqui_lib::object::{to_plain_string, Value};

use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;
use crate::service::ServicePools;
use crate::transaction::TransactionAttribute;

const MESSAGE: &str = "moqui.service.message.SystemMessage";

/// A consume service that leaves a row behind, a send service that fails, and an ack producer that makes an outgoing
/// message of the acknowledged one's type.
const FIXTURE: &str = r#"<services>
    <service verb="produce" noun="SmsgTestAck">
        <implements service="org.moqui.impl.SystemMessageServices.produce#AckSystemMessage"/>
        <actions>
            <entity-find-one entity-name="moqui.service.message.SystemMessage" value-field="origMessage"/>
            <service-call name="create#moqui.service.message.SystemMessage" out-map="created"
                    in-map="{systemMessageTypeId:origMessage.get('systemMessageTypeId'), statusId:'SmsgProduced', isOutgoing:'Y', messageText:'ack'}"/>
            <set field="systemMessageId" from="created.systemMessageId"/>
        </actions>
    </service>
    <service verb="consume" noun="SmsgTestNote">
        <implements service="org.moqui.impl.SystemMessageServices.consume#SystemMessage"/>
        <actions>
            <entity-find-one entity-name="moqui.service.message.SystemMessage" value-field="systemMessage"/>
            <service-call name="create#moqui.test.TestEntity"
                    in-map="{testId:systemMessageId, testMedium:systemMessage.get('messageText')}"/>
        </actions>
    </service>
    <service verb="receive" noun="SmsgTestFail">
        <implements service="org.moqui.impl.SystemMessageServices.receive#SystemMessage"/>
        <actions><return error="true" message="Test receive failed"/></actions>
    </service>
    <service verb="send" noun="SmsgTestFail">
        <implements service="org.moqui.impl.SystemMessageServices.send#SystemMessage"/>
        <actions><return error="true" message="Test send of ${systemMessageId} failed"/></actions>
    </service>
</services>"#;

struct Setup {
    facade: EntityFacade,
    context: ExecutionContext,
    fixture: PathBuf,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.fixture);
    }
}

/// A factory on the in-memory database with two service workers, the system message services, and the fixture.
fn setup(label: &str) -> Setup {
    let facade = crate::testing::open();
    let context =
        ExecutionContextFactory::test_context_in("", ServicePools::bounded(2, 16), crate::context::framework_dir());
    context.factory().set_entity(facade.clone());
    crate::testing::seed_status_flows(&facade);
    let fixture = std::env::temp_dir().join(format!("moqui-smsg-{label}-{}.xml", std::process::id()));
    std::fs::write(&fixture, FIXTURE).unwrap();
    Setup {
        facade,
        context,
        fixture,
    }
}

fn install(setup: &Setup) {
    let services = crate::context::framework_dir().join("service/org/moqui/impl/SystemMessageServices.xml");
    let failures = crate::service::lint(&[services, setup.fixture.clone()]).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}

fn seed(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut row = facade.make_value(entity).expect("make");
    for (name, value) in fields {
        row.set(*name, Value::string(*value));
    }
    row.create(facade).expect("create");
}

fn params(pairs: &[(&str, &str)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), Value::string(*value)))
        .collect()
}

fn message_field(facade: &EntityFacade, id: &str, field: &str) -> String {
    let row = facade
        .find(MESSAGE)
        .unwrap()
        .eq("systemMessageId", Value::string(id))
        .one()
        .unwrap();
    row.and_then(|row| row.get(field).map(to_plain_string))
        .unwrap_or_default()
}

/// Poll until `done`, for the work the service workers do.
fn wait_until(mut done: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(10) {
        if done() {
            return true;
        }
        thread::sleep(Duration::from_millis(25));
    }
    false
}

fn errors(context: &ExecutionContext) -> String {
    context.message().errors().join("\n")
}

/// A sync partner is not an admin: `get#EntitySyncData` gives no restricted entity and no password field, and
/// `put#EntitySyncData` takes no `UserAccount` password (plans/archive/Security-Review-Low.md SEC-DAT-08).
#[test]
fn entity_sync_data_keeps_login_keys_and_password_hashes_from_a_partner() {
    let setup = setup("entity-sync");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    let facade = &setup.facade;
    seed(
        facade,
        "moqui.security.UserAccount",
        &[("userId", "U1"), ("username", "u1"), ("currentPassword", "stored-hash")],
    );
    seed(
        facade,
        "moqui.security.UserLoginKey",
        &[("loginKey", "key-hash"), ("userId", "U1")],
    );
    let include = |name: &str| Value::Map([("entityName".to_string(), Value::string(name))].into_iter().collect());
    let mut parameters = params(&[("delayBufferMillis", "-60000")]);
    parameters.insert(
        "entityIncludeList".to_string(),
        Value::List(vec![
            include("moqui.security.UserAccount"),
            include("moqui.security.UserLoginKey"),
        ]),
    );
    let out = super::entity_sync::get_data(&parameters, facade).unwrap();
    let data = out.get("entityData").map(to_plain_string).unwrap_or_default();
    assert!(data.contains("u1"), "{data}");
    assert!(!data.contains("stored-hash") && !data.contains("key-hash"), "{data}");

    let put = params(&[(
        "entityData",
        r#"<entity-facade-xml><moqui.security.UserAccount userId="U9" username="u9" currentPassword="chosen"/></entity-facade-xml>"#,
    )]);
    let err = super::entity_sync::put_data(&put, facade).unwrap_err();
    assert!(err.to_string().contains("password"), "{err}");
    // nor a service job, which runs with authorization off
    let job = params(&[(
        "entityData",
        r#"<entity-facade-xml><moqui.service.job.ServiceJob jobName="SyncPlanted" serviceName="org.moqui.impl.BasicServices.noop#Service"/></entity-facade-xml>"#,
    )]);
    let err = super::entity_sync::put_data(&job, facade).unwrap_err();
    assert!(err.to_string().contains("moqui.service.job.ServiceJob"), "{err}");
}

/// A sync that names, by a pattern say, entities only their own services write brings the others: the source leaves those
/// out, and an account that is on the replica keeps its sign-in fields there while its other fields follow.
#[test]
fn an_entity_sync_brings_what_a_replica_takes_and_leaves_out_the_rest() {
    let setup = setup("entity-sync-kept");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    let facade = &setup.facade;
    seed(
        facade,
        "moqui.basic.EnumerationType",
        &[("enumTypeId", "SyncKind"), ("description", "Kinds")],
    );
    seed(
        facade,
        "moqui.resource.ResourceDrive",
        &[("driveId", "SYNC_DRIVE"), ("driveName", "Shared")],
    );
    seed(
        facade,
        "moqui.security.EntityFilterSet",
        &[("entityFilterSetId", "SYNC_FILTERS"), ("description", "Own records")],
    );
    seed(
        facade,
        "moqui.service.ServiceRegister",
        &[("serviceRegisterId", "SYNC_REGISTER"), ("description", "Prices")],
    );
    seed(
        facade,
        "moqui.security.UserAccount",
        &[
            ("userId", "SYNC_U"),
            ("username", "sync.u"),
            ("userFullName", "Before"),
            ("hasLoggedOut", "N"),
        ],
    );
    let include = |name: &str| Value::Map([("entityName".to_string(), Value::string(name))].into_iter().collect());
    let mut parameters = params(&[("delayBufferMillis", "-60000")]);
    parameters.insert(
        "entityIncludeList".to_string(),
        Value::List(vec![
            include("moqui.basic.EnumerationType"),
            include("moqui.resource.ResourceDrive"),
            include("moqui.security.EntityFilterSet"),
            include("moqui.service.ServiceRegister"),
            include("moqui.security.UserAccount"),
        ]),
    );
    let out = super::entity_sync::get_data(&parameters, facade).unwrap();
    let data = out.get("entityData").map(to_plain_string).unwrap_or_default();
    assert!(data.contains("SyncKind") && data.contains("sync.u"), "{data}");
    for own in ["SYNC_DRIVE", "SYNC_FILTERS", "SYNC_REGISTER"] {
        assert!(!data.contains(own), "{data}");
    }

    // the source as it is a day later: the person signed out there and has another name
    let later = data
        .replace("\"Kinds\"", "\"Kinds of things\"")
        .replace("\"Before\"", "\"After\"")
        .replace("hasLoggedOut=\"N\"", "hasLoggedOut=\"Y\"");
    assert!(later.contains("hasLoggedOut=\"Y\""), "{later}");
    super::entity_sync::put_data(&params(&[("entityData", &later)]), facade).unwrap();
    let field = |entity: &str, key: &str, id: &str, name: &str| {
        let row = facade.find(entity).unwrap().eq(key, Value::string(id)).one().unwrap();
        row.and_then(|row| row.get(name).map(to_plain_string))
            .unwrap_or_default()
    };
    assert_eq!(
        field("moqui.basic.EnumerationType", "enumTypeId", "SyncKind", "description"),
        "Kinds of things"
    );
    assert_eq!(
        field("moqui.security.UserAccount", "userId", "SYNC_U", "userFullName"),
        "After"
    );
    assert_eq!(
        field("moqui.security.UserAccount", "userId", "SYNC_U", "hasLoggedOut"),
        "N"
    );
}

/// A record that names an account comes before the account's own, in the same sync or an earlier one: the account is whole
/// once its record is there, and from then on keeps its sign-in fields.
#[test]
fn an_account_another_record_names_first_arrives_whole() {
    let setup = setup("entity-sync-named-first");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    let facade = &setup.facade;
    let put = |body: &str| {
        let data = format!("<entity-facade-xml>{body}</entity-facade-xml>");
        super::entity_sync::put_data(&params(&[("entityData", &data), ("dummyFks", "true")]), facade).unwrap();
    };
    let field = |id: &str, name: &str| {
        let row = facade
            .find("moqui.security.UserAccount")
            .unwrap()
            .eq("userId", Value::string(id))
            .one()
            .unwrap();
        row.and_then(|row| row.get(name).map(to_plain_string))
            .unwrap_or_default()
    };
    let message = |id: &str| {
        format!(r#"<moqui.basic.email.EmailMessage emailMessageId="SYNC_{id}" subject="Hello" toUserId="SYNC_{id}"/>"#)
    };
    let account = |id: &str, name: &str| {
        format!(
            r#"<moqui.security.UserAccount userId="SYNC_{id}" username="{name}" emailAddress="{name}@spec.invalid"
                userFullName="{name} spec"/>"#
        )
    };
    put(&format!("{}{}", message("FIRST"), account("FIRST", "first")));
    put(&message("LATER"));
    assert_eq!(field("SYNC_LATER", "username"), "");
    put(&account("LATER", "later"));
    for (id, name) in [("SYNC_FIRST", "first"), ("SYNC_LATER", "later")] {
        assert_eq!(field(id, "username"), name);
        assert_eq!(field(id, "emailAddress"), format!("{name}@spec.invalid"));
        assert_eq!(field(id, "userFullName"), format!("{name} spec"));
    }
    put(&account("FIRST", "other"));
    assert_eq!(field("SYNC_FIRST", "username"), "first");
    assert_eq!(field("SYNC_FIRST", "userFullName"), "other spec");
}

/// A partner's replica holds an encrypted field as the text it is stored as, also when the read joins a transaction whose
/// cache is on (a sync that a service of XML actions runs), where a find answers with rows already opened: those were
/// left out, so the partner's copy lost the value.
#[test]
fn entity_sync_data_carries_encrypted_fields_as_stored_in_a_cache_transaction() {
    let setup = setup("entity-sync-sealed");
    setup.facade.set_crypt(
        crate::entity::crypto::CryptConfig {
            pass: "entity-sync-pass".to_string(),
            salt: "20201202".to_string(),
            iterations: 10,
            algorithm: "PBEWithHmacSHA256AndAES_128".to_string(),
        },
        Vec::new(),
    );
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    let facade = &setup.facade;
    seed(
        facade,
        "moqui.maps.MapProvider",
        &[("providerId", "SY1"), ("apiKey", "the plain key")],
    );
    let include: BTreeMap<String, Value> = [
        ("entityName".to_string(), Value::string("moqui.maps.MapProvider")),
        ("dependents".to_string(), Value::string("Y")),
    ]
    .into();
    let mut parameters = params(&[("delayBufferMillis", "-60000")]);
    parameters.insert(
        "entityIncludeList".to_string(),
        Value::List(vec![Value::Map(include.into_iter().collect())]),
    );
    let read = |attribute| {
        facade
            .transactions_for("moqui.maps.MapProvider")
            .unwrap()
            .run(attribute, None, || super::entity_sync::get_data(&parameters, facade))
            .unwrap()
            .get("entityData")
            .map(to_plain_string)
            .unwrap_or_default()
    };
    for attribute in [TransactionAttribute::UseOrBegin, TransactionAttribute::Cache] {
        let data = read(attribute);
        assert!(
            data.contains("apiKey=\"v2:") && !data.contains("the plain key"),
            "{data}"
        );
    }
}

const SPLIT: i64 = 60_000;

/// A `moqui.test.TestEntity` row whose `lastUpdatedStamp` is `millis`: a create keeps a given stamp.
fn stamped(facade: &EntityFacade, id: &str, millis: i64) {
    let mut row = facade.make_value("moqui.test.TestEntity").expect("make");
    row.set("testId", Value::string(id));
    row.set("lastUpdatedStamp", super::stamp(millis));
    row.create(facade).expect("create");
}

/// One `get#EntitySyncData` of the test entity in 60-second splits after `last` (none for a first run), with `delay`
/// and `threshold`: the ids it read, in order, and the `inclusiveThruTime` it answered.
fn sync_window(facade: &EntityFacade, last: Option<i64>, delay: i64, threshold: i64) -> (Vec<String>, i64) {
    let mut parameters = params(&[]);
    for (name, value) in [
        ("syncSplitMillis", Value::I64(SPLIT)),
        ("delayBufferMillis", Value::I64(delay)),
        ("recordThreshold", Value::I64(threshold)),
    ] {
        parameters.insert(name.to_string(), value);
    }
    if let Some(last) = last {
        parameters.insert("lastSuccessfulSyncTime".to_string(), super::stamp(last));
    }
    let include = Value::Map(
        [("entityName".to_string(), Value::string("moqui.test.TestEntity"))]
            .into_iter()
            .collect(),
    );
    parameters.insert("entityIncludeList".to_string(), Value::List(vec![include]));
    let out = super::entity_sync::get_data(&parameters, facade).unwrap();
    let data = out.get("entityData").map(to_plain_string).unwrap_or_default();
    let ids: Vec<String> = data
        .split("testId=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next().map(str::to_string))
        .collect();
    let count = out.get("recordCount").map(to_plain_string).unwrap_or_default();
    assert_eq!(count, ids.len().to_string(), "{data}");
    let thru = super::millis_of(out.get("inclusiveThruTime")).expect("inclusiveThruTime");
    (ids, thru)
}

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

/// `get#EntitySyncData` answers the end of the last split it read, never the split after it, so a run stores no
/// lastSuccessfulSyncTime past a record it did not send: with no split old enough it reads none and answers where it
/// started, a record at either end of a split goes once (one at the last success time does not), the threshold leaves
/// the next split for the next run, and a first run reads up to the buffer (plans/ui-review-system-ai-integrations.md
/// AI-UI-004).
#[test]
fn entity_sync_data_answers_the_end_of_the_last_split_it_read() {
    let setup = setup("entity-sync-splits");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    let facade = &setup.facade;
    let now = super::now_millis();

    // the split after the last success is still inside the buffer: nothing read, the end where it started
    let early = now - 30_000;
    stamped(facade, "EARLY", early + 10_000);
    assert_eq!(sync_window(facade, Some(early), 0, 1000), (ids(&[]), early));
    // once that split is old enough (a buffer of -60 s here, for the minute to pass) the record goes, the end at the
    // split's boundary
    assert_eq!(
        sync_window(facade, Some(early), -60_000, 1000),
        (ids(&["EARLY"]), early + SPLIT)
    );

    // one whole split old enough: a record just after its start and one at its end go, once, and one at its start, the
    // last success time, went with the run before
    let last = now - 400_000;
    stamped(facade, "AT_LAST", last);
    stamped(facade, "FIRST", last + 1);
    stamped(facade, "EDGE", last + SPLIT);
    stamped(facade, "NEXT", last + SPLIT + 1);
    let one_split = 400_000 - SPLIT - 30_000;
    let (read, thru) = sync_window(facade, Some(last), one_split, 1000);
    assert_eq!((read, thru), (ids(&["FIRST", "EDGE"]), last + SPLIT));
    assert_eq!(sync_window(facade, Some(thru), one_split, 1000), (ids(&[]), thru));

    // a threshold of one stops after the first split with a record; the next run reads the split after it, then on
    // through the empty splits to the last one old enough
    let (read, thru) = sync_window(facade, Some(last), 0, 1);
    assert_eq!((read, thru), (ids(&["FIRST", "EDGE"]), last + SPLIT));
    let (read, thru) = sync_window(facade, Some(thru), 0, 1);
    assert_eq!((read, thru), (ids(&["NEXT"]), last + 2 * SPLIT));
    assert_eq!(sync_window(facade, Some(thru), 0, 1), (ids(&[]), last + 6 * SPLIT));

    // a first run reads everything up to now less the buffer, and answers that, never past it
    let (mut read, thru) = sync_window(facade, None, 30_000, 1000);
    read.sort();
    assert_eq!(read, ids(&["AT_LAST", "EDGE", "FIRST", "NEXT"]));
    assert!(thru >= now - 30_000 && thru <= super::now_millis() - 30_000, "{thru}");
}

/// A run follows itself only after it moved lastSuccessfulSyncTime and while the next whole split is past the buffer
/// (AI-UI-004): a run that answered the same end (a failure, or a pull from a remote whose clock is behind) or whose
/// next split is not old enough would read nothing, again and again.
#[test]
fn an_entity_sync_run_follows_itself_only_when_it_moved_and_a_split_is_due() {
    use super::entity_sync::{follow_up, split_due};
    assert!(split_due(1_000, SPLIT, 1, 1_000 + SPLIT + 1));
    assert!(!split_due(1_000, SPLIT, 1, 1_000 + SPLIT));
    assert!(!split_due(1_000, SPLIT, 300_000, 1_000 + SPLIT + 299_999));

    let now = 10 * SPLIT;
    // moved and the next split due
    assert!(follow_up(Some(SPLIT), Some(2 * SPLIT), SPLIT, 1, now));
    assert!(follow_up(None, Some(2 * SPLIT), SPLIT, 1, now));
    // the same end, or none
    assert!(!follow_up(Some(2 * SPLIT), Some(2 * SPLIT), SPLIT, 1, now));
    assert!(!follow_up(Some(2 * SPLIT), None, SPLIT, 1, now));
    // moved, but the next split is still inside the buffer
    assert!(!follow_up(Some(SPLIT), Some(now - SPLIT / 2), SPLIT, 1, now));
}

/// A run waits for a whole split older than the buffer, writing no History row before then and saying when the next
/// split is ready (AI-UI-004).
#[test]
fn an_entity_sync_run_waits_for_a_whole_split_past_the_buffer() {
    let setup = setup("entity-sync-run");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    let facade = &setup.facade;

    let history = |id: &str| {
        facade
            .find("moqui.entity.sync.EntitySyncHistory")
            .unwrap()
            .eq("entitySyncId", Value::string(id))
            .list()
            .unwrap()
            .iter()
            .map(|row| super::millis_of(row.get("inclusiveThruTime")).unwrap_or_default())
            .collect::<Vec<i64>>()
    };
    let run = |id: &str, last: i64| {
        let mut row = facade.make_value("moqui.entity.sync.EntitySync").expect("make");
        for (name, value) in [
            ("entitySyncId", Value::string(id)),
            ("statusId", Value::string("EsNotStarted")),
            ("forPull", Value::string("N")),
            ("syncSplitMillis", Value::I64(SPLIT)),
            ("delayBufferMillis", Value::I64(1)),
            ("lastSuccessfulSyncTime", super::stamp(last)),
        ] {
            row.set(name, value);
        }
        row.create(facade).expect("create");
        super::call_service(super::RUN_SYNC, params(&[("entitySyncId", id)]));
        assert_eq!(errors(&setup.context), "");
    };
    let status = |id: &str| {
        let row = facade
            .find("moqui.entity.sync.EntitySync")
            .unwrap()
            .eq("entitySyncId", Value::string(id))
            .one()
            .unwrap()
            .expect("the EntitySync");
        row.get("statusId").map(to_plain_string).unwrap_or_default()
    };

    // half a split since the last success: not run, no History row, a message saying why
    let now = super::now_millis();
    run("ES_EARLY", now - SPLIT / 2);
    assert_eq!(status("ES_EARLY"), "EsNotStarted");
    assert!(history("ES_EARLY").is_empty());
    let told = setup.context.message().messages().join("\n");
    assert!(told.contains("EntitySync ES_EARLY not run: the next split"), "{told}");
    setup.context.message().clear();

    // a split and a half: the one split read, the end at its boundary
    let last = now - SPLIT * 3 / 2;
    run("ES_ONE", last);
    assert_eq!(status("ES_ONE"), "EsComplete");
    assert_eq!(history("ES_ONE"), vec![last + SPLIT]);
}

#[test]
fn a_queued_message_is_sent_received_and_consumed_by_the_direct_local_sender() {
    let setup = setup("direct");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install(&setup);
    let facade = &setup.facade;
    seed(
        facade,
        "moqui.service.message.SystemMessageType",
        &[
            ("systemMessageTypeId", "SmsgTestDirect"),
            (
                "sendServiceName",
                "org.moqui.impl.SystemMessageServices.send#SystemMessageDirectLocal",
            ),
            ("consumeServiceName", "consume#SmsgTestNote"),
        ],
    );
    seed(
        facade,
        "moqui.service.message.SystemMessageRemote",
        &[
            ("systemMessageRemoteId", "SmsgTestSelf"),
            ("description", "This system"),
        ],
    );

    let out = crate::service::sync(
        "org.moqui.impl.SystemMessageServices.queue#SystemMessage",
        &params(&[
            ("systemMessageTypeId", "SmsgTestDirect"),
            ("systemMessageRemoteId", "SmsgTestSelf"),
            ("messageText", "hello there"),
        ]),
    )
    .unwrap();
    assert_eq!(errors(&setup.context), "");
    let sent_id = out.get("systemMessageId").map(to_plain_string).expect("queued id");
    assert_eq!(message_field(facade, &sent_id, "isOutgoing"), "Y");

    // The send runs on a worker: SmsgProduced, SmsgSending, then SmsgSent with the received message as the remote ID.
    assert!(
        wait_until(|| message_field(facade, &sent_id, "statusId") == "SmsgSent"),
        "status {}",
        message_field(facade, &sent_id, "statusId")
    );
    let received_id = message_field(facade, &sent_id, "remoteMessageId");
    assert!(!received_id.is_empty());
    assert_ne!(received_id, sent_id);
    assert_eq!(message_field(facade, &received_id, "isOutgoing"), "N");
    assert_eq!(message_field(facade, &received_id, "remoteMessageId"), sent_id);
    assert_eq!(message_field(facade, &received_id, "messageText"), "hello there");

    // The receive started the consume on a worker, which ran the type's consume service.
    assert!(
        wait_until(|| message_field(facade, &received_id, "statusId") == "SmsgConsumed"),
        "status {}",
        message_field(facade, &received_id, "statusId")
    );
    let note = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string(&received_id))
        .one()
        .unwrap()
        .expect("the consume service row");
    assert_eq!(
        note.get("testMedium").map(to_plain_string).as_deref(),
        Some("hello there")
    );
}

#[test]
fn a_failed_send_puts_the_status_back_and_records_the_error() {
    let setup = setup("fail");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install(&setup);
    let facade = &setup.facade;
    seed(
        facade,
        "moqui.service.message.SystemMessageType",
        &[
            ("systemMessageTypeId", "SmsgTestFailing"),
            ("sendServiceName", "send#SmsgTestFail"),
        ],
    );
    seed(
        facade,
        MESSAGE,
        &[
            ("systemMessageId", "SMF1"),
            ("systemMessageTypeId", "SmsgTestFailing"),
            ("statusId", "SmsgProduced"),
            ("isOutgoing", "Y"),
            ("messageText", "not going anywhere"),
        ],
    );

    let failed_at = super::now_millis();
    setup.context.set_effective_time(Some(failed_at));
    crate::service::sync(
        "org.moqui.impl.SystemMessageServices.send#ProducedSystemMessage",
        &params(&[("systemMessageId", "SMF1")]),
    )
    .unwrap();
    // The send service's error was recorded and cleared, so this call itself did not fail.
    assert_eq!(errors(&setup.context), "");
    assert_eq!(message_field(facade, "SMF1", "statusId"), "SmsgProduced");
    assert_eq!(message_field(facade, "SMF1", "failCount"), "1");
    assert!(!message_field(facade, "SMF1", "lastAttemptDate").is_empty());
    let recorded = facade
        .find("moqui.service.message.SystemMessageError")
        .unwrap()
        .eq("systemMessageId", Value::string("SMF1"))
        .list()
        .unwrap();
    assert_eq!(recorded.len(), 1);
    let row = recorded.get(0).unwrap();
    assert_eq!(
        row.get("attemptedStatusId").map(to_plain_string).as_deref(),
        Some("SmsgSent")
    );
    let text = row.get("errorText").map(to_plain_string).unwrap_or_default();
    assert!(text.contains("Test send of SMF1 failed"), "{text}");

    // A second failure of the same message at the very same instant has its own id.
    crate::service::sync(
        "org.moqui.impl.SystemMessageServices.send#ProducedSystemMessage",
        &params(&[("systemMessageId", "SMF1")]),
    )
    .unwrap();
    assert_eq!(message_field(facade, "SMF1", "failCount"), "2");
    assert_eq!(message_field(facade, "SMF1", "statusId"), "SmsgProduced");
    setup.context.set_effective_time(None);
    let failures = facade
        .find("moqui.service.message.SystemMessageError")
        .unwrap()
        .eq("systemMessageId", Value::string("SMF1"))
        .eq("errorDate", super::stamp(failed_at))
        .list()
        .unwrap();
    assert_eq!(failures.len(), 2);
    let ids: Vec<_> = failures
        .iter()
        .map(|r| r.get("systemMessageErrorId").and_then(Value::as_str).unwrap())
        .collect();
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn reset_puts_a_message_in_error_back_to_produced_or_received() {
    let setup = setup("reset");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install(&setup);
    let facade = &setup.facade;
    for (id, outgoing, status) in [
        ("SMR1", "Y", "SmsgError"),
        ("SMR2", "N", "SmsgError"),
        ("SMR3", "Y", "SmsgSent"),
    ] {
        seed(
            facade,
            MESSAGE,
            &[
                ("systemMessageId", id),
                ("statusId", status),
                ("isOutgoing", outgoing),
                ("failCount", "5"),
            ],
        );
        crate::service::sync(
            "org.moqui.impl.SystemMessageServices.reset#SystemMessageInError",
            &params(&[("systemMessageId", id)]),
        )
        .unwrap();
        assert_eq!(errors(&setup.context), "");
    }
    assert_eq!(message_field(facade, "SMR1", "statusId"), "SmsgProduced");
    assert_eq!(message_field(facade, "SMR1", "failCount"), "0");
    assert_eq!(message_field(facade, "SMR2", "statusId"), "SmsgReceived");
    assert_eq!(message_field(facade, "SMR2", "failCount"), "0");
    // Only a message in error is reset.
    assert_eq!(message_field(facade, "SMR3", "statusId"), "SmsgSent");
    assert_eq!(message_field(facade, "SMR3", "failCount"), "5");
}

/// `queue#AckSystemMessage` sends the ack it produced now (on a worker) by default, and with `sendNow` false leaves it
/// produced for the scheduled send: the parameter is declared, so it reaches the actions.
#[test]
fn a_queued_ack_is_sent_now_unless_send_now_is_false() {
    let setup = setup("ack");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install(&setup);
    let facade = &setup.facade;
    seed(
        facade,
        "moqui.service.message.SystemMessageType",
        &[
            ("systemMessageTypeId", "SmsgTestAcked"),
            ("produceAckServiceName", "produce#SmsgTestAck"),
            ("sendServiceName", "send#SmsgTestFail"),
        ],
    );
    let queue = |id: &str, send_now: Option<&str>| {
        seed(
            facade,
            MESSAGE,
            &[
                ("systemMessageId", id),
                ("systemMessageTypeId", "SmsgTestAcked"),
                ("statusId", "SmsgConsumed"),
                ("isOutgoing", "N"),
            ],
        );
        let mut pairs = vec![("systemMessageId", id)];
        pairs.extend(send_now.map(|value| ("sendNow", value)));
        let out = crate::service::sync(
            "org.moqui.impl.SystemMessageServices.queue#AckSystemMessage",
            &params(&pairs),
        )
        .unwrap();
        assert_eq!(errors(&setup.context), "");
        out.get("systemMessageId").map(to_plain_string).expect("ack id")
    };
    let held = queue("SMK1", Some("false"));
    let sent = queue("SMK2", None);
    assert_ne!(held, sent);
    // the send fails (send#SmsgTestFail), which counts the attempt
    assert!(
        wait_until(|| message_field(facade, &sent, "failCount") == "1"),
        "failCount {}",
        message_field(facade, &sent, "failCount")
    );
    assert_eq!(message_field(facade, &held, "statusId"), "SmsgProduced");
    assert_eq!(message_field(facade, &held, "lastAttemptDate"), "");
}

#[test]
fn send_all_produced_gives_up_after_the_retry_limit_and_skips_a_recent_attempt() {
    let setup = setup("sendall");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install(&setup);
    let facade = &setup.facade;
    let now = to_plain_string(&super::stamp(super::now_millis()));
    seed(
        facade,
        MESSAGE,
        &[
            ("systemMessageId", "SMA1"),
            ("statusId", "SmsgProduced"),
            ("isOutgoing", "Y"),
            ("failCount", "30"),
        ],
    );
    seed(
        facade,
        MESSAGE,
        &[
            ("systemMessageId", "SMA2"),
            ("statusId", "SmsgProduced"),
            ("isOutgoing", "Y"),
            ("failCount", "30"),
            ("lastAttemptDate", &now),
        ],
    );
    crate::service::sync(
        "org.moqui.impl.SystemMessageServices.send#AllProducedSystemMessages",
        &BTreeMap::new(),
    )
    .unwrap();
    assert_eq!(errors(&setup.context), "");
    assert_eq!(message_field(facade, "SMA1", "statusId"), "SmsgError");
    // Tried within retryMinutes, so not picked up.
    assert_eq!(message_field(facade, "SMA2", "statusId"), "SmsgProduced");
}

#[test]
fn the_json_rpc_sender_fails_clearly() {
    let setup = setup("jsonrpc");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install(&setup);
    let _ = crate::service::sync(
        "org.moqui.impl.SystemMessageServices.send#SystemMessageJsonRpc",
        &params(&[("systemMessageId", "SMJ1")]),
    );
    let text = errors(&setup.context);
    assert!(text.contains("JSON-RPC is not part of this port"), "{text}");
    assert!(text.contains("send#SystemMessageRest"), "{text}");
}

#[test]
fn the_rest_sender_posts_the_text_with_an_hmac_header_and_reads_the_remote_id() {
    let setup = setup("rest");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install(&setup);
    let facade = &setup.facade;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || serve_one(&listener, r#"{"systemMessageIdList":["REMOTE9"]}"#));
    seed(
        facade,
        "moqui.service.message.SystemMessageType",
        &[
            ("systemMessageTypeId", "SmsgTestRest"),
            (
                "sendServiceName",
                "org.moqui.impl.SystemMessageServices.send#SystemMessageRest",
            ),
            ("contentType", "application/json"),
        ],
    );
    seed(
        facade,
        "moqui.service.message.SystemMessageRemote",
        &[
            ("systemMessageRemoteId", "SmsgTestPeer"),
            (
                "sendUrl",
                &format!("http://127.0.0.1:{port}/rest/sm/${{systemMessageTypeId}}/${{systemMessageRemoteId}}/${{remoteMessageId}}"),
            ),
            ("messageAuthEnumId", "SmatHmacSha256"),
            ("authHeaderName", "X-Test-Signature"),
            ("sharedSecret", "s3cret"),
        ],
    );
    let body = r#"{"note":"to the peer"}"#;
    seed(
        facade,
        MESSAGE,
        &[
            ("systemMessageId", "SMS1"),
            ("systemMessageTypeId", "SmsgTestRest"),
            ("systemMessageRemoteId", "SmsgTestPeer"),
            ("statusId", "SmsgProduced"),
            ("isOutgoing", "Y"),
            ("messageText", body),
        ],
    );

    crate::service::sync(
        "org.moqui.impl.SystemMessageServices.send#ProducedSystemMessage",
        &params(&[("systemMessageId", "SMS1")]),
    )
    .unwrap();
    assert_eq!(errors(&setup.context), "");
    let request = server.join().unwrap();
    assert!(
        request.starts_with("POST /rest/sm/SmsgTestRest/SmsgTestPeer/SMS1 "),
        "{request}"
    );
    let lower = request.to_ascii_lowercase();
    assert!(lower.contains("content-type: application/json"), "{request}");
    let signature = super::message::hmac_base64_for_test("s3cret", body);
    assert!(
        lower.contains(&format!("x-test-signature: {}", signature.to_ascii_lowercase())),
        "{request}"
    );
    assert!(request.ends_with(body), "{request}");
    assert_eq!(message_field(facade, "SMS1", "statusId"), "SmsgSent");
    assert_eq!(message_field(facade, "SMS1", "remoteMessageId"), "REMOTE9");
}

/// The peer receives the entire body and closes without returning a response. The sender cannot infer rollback.
#[test]
fn a_lost_post_response_holds_the_message_for_reconciliation() {
    let setup = setup("lost-reply");
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install(&setup);
    let facade = &setup.facade;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let peer = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut request = Vec::new();
        let mut buf = [0; 4096];
        while !request.ends_with(b"committed") {
            let count = stream.read(&mut buf).unwrap();
            assert_ne!(count, 0);
            request.extend_from_slice(&buf[..count]);
        }
        String::from_utf8(request).unwrap()
    });
    seed(
        facade,
        "moqui.service.message.SystemMessageType",
        &[
            ("systemMessageTypeId", "SmsgPost"),
            (
                "sendServiceName",
                "org.moqui.impl.SystemMessageServices.send#SystemMessageRest",
            ),
        ],
    );
    seed(
        facade,
        "moqui.service.message.SystemMessageRemote",
        &[
            ("systemMessageRemoteId", "Peer"),
            ("sendUrl", &format!("http://127.0.0.1:{port}/commit")),
            ("messageAuthEnumId", "SmatNone"),
            ("holdOnSendError", "Y"),
        ],
    );
    seed(
        facade,
        MESSAGE,
        &[
            ("systemMessageId", "LOST"),
            ("systemMessageTypeId", "SmsgPost"),
            ("systemMessageRemoteId", "Peer"),
            ("statusId", "SmsgProduced"),
            ("isOutgoing", "Y"),
            ("messageText", "committed"),
        ],
    );
    let send = || {
        crate::service::sync(
            "org.moqui.impl.SystemMessageServices.send#ProducedSystemMessage",
            &params(&[("systemMessageId", "LOST")]),
        )
    };
    let _ = send();
    let error = errors(&setup.context);
    assert!(error.contains("OUTCOME_UNKNOWN"), "{error}");
    let request = peer.join().unwrap().to_ascii_lowercase();
    let key = <sha2::Sha256 as sha2::Digest>::digest(b"system-message:LOST");
    assert!(request.contains(&format!("idempotency-key: {}", moqui_lib::codec::hex_encode(&key))));
    assert_eq!(message_field(facade, "LOST", "statusId"), "SmsgSending");
    setup.context.message().clear_errors();
    let _ = send();
    assert!(errors(&setup.context).contains("SmsgSending"));
    assert_eq!(message_field(facade, "LOST", "statusId"), "SmsgSending");
}

/// A row's `allowPrivateNetwork` Y takes an internal address, never a host off the deployer's list: a system message,
/// an SFTP remote (a backup mirror's too) and an EntitySync's push. Nothing reaches the listener here, which the
/// same rows with its host on the list do reach (the SFTP client is only made).
#[test]
fn a_row_that_allows_the_private_network_is_held_to_the_outbound_list() {
    crate::outbound::install_conf();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let reached = || {
        std::thread::sleep(std::time::Duration::from_millis(20));
        listener.accept().is_ok()
    };
    let base = format!("http://127.0.0.1:{port}");
    for (hosts, listed) in [("api.example.com", false), ("127.0.0.1", true)] {
        let mut setup = setup("listed");
        setup.context = ExecutionContextFactory::test_context_in(
            &format!(r#"<moqui-conf><resource-facade outbound-hosts="{hosts}"/></moqui-conf>"#),
            ServicePools::bounded(2, 16),
            crate::context::framework_dir(),
        );
        setup.context.factory().set_entity(setup.facade.clone());
        let _entered = setup.context.enter();
        let _authz = setup.context.disable_authz();
        install(&setup);
        let sync: moqui_lib::object::ValueMap = [
            ("targetServerUrl".to_string(), Value::string(base.as_str())),
            ("allowPrivateNetwork".to_string(), Value::string("Y")),
        ]
        .into_iter()
        .collect();
        let factory = setup.context.factory().clone();
        let (sent, tried) = std::thread::scope(|scope| {
            // the listener answers nothing: closing what it took ends the push
            let push = scope.spawn(|| {
                let context = factory.new_context();
                let _entered = context.enter();
                super::entity_sync::call_remote(&sync, "get", &BTreeMap::new(), false)
                    .map(|_| ())
                    .map_err(|err| err.message().to_string())
            });
            let mut tried = false;
            while !push.is_finished() {
                tried |= reached();
            }
            (push.join().unwrap(), tried || reached())
        });
        let refused = |text: &str| text.contains("resource-facade@outbound-hosts");
        assert_eq!(
            (tried, refused(&sent.unwrap_err())),
            (listed, !listed),
            "{hosts}: the push"
        );

        seed(
            &setup.facade,
            "moqui.service.message.SystemMessageType",
            &[
                ("systemMessageTypeId", "SmsgListed"),
                ("contentType", "application/json"),
            ],
        );
        seed(
            &setup.facade,
            "moqui.service.message.SystemMessageRemote",
            &[
                ("systemMessageRemoteId", "SmsgListedPeer"),
                // nothing listens there: a message that goes out fails to connect
                ("sendUrl", "http://127.0.0.1:1/sm"),
                ("messageAuthEnumId", "SmatNone"),
                ("allowPrivateNetwork", "Y"),
            ],
        );
        seed(
            &setup.facade,
            MESSAGE,
            &[
                ("systemMessageId", "SMSL"),
                ("systemMessageTypeId", "SmsgListed"),
                ("systemMessageRemoteId", "SmsgListedPeer"),
                ("statusId", "SmsgProduced"),
                ("isOutgoing", "Y"),
                ("messageText", "{}"),
            ],
        );
        let sent = crate::service::sync(
            "org.moqui.impl.SystemMessageServices.send#SystemMessageRest",
            &params(&[("systemMessageId", "SMSL")]),
        );
        let text = sent.map_or_else(|err| err.message().to_string(), |_| String::new()) + &errors(&setup.context);
        assert!(
            !text.is_empty() && refused(&text) != listed,
            "{hosts}: the message: {text}"
        );

        let mut remote = setup
            .facade
            .make_value("moqui.service.message.SystemMessageRemote")
            .unwrap();
        remote.set("allowPrivateNetwork", Value::string("Y"));
        let sftp = crate::sftp::SftpClient::for_remote(&remote, "127.0.0.1", "joe").map(|_| ());
        assert_eq!(
            sftp.err().is_some_and(|err| refused(err.message())),
            !listed,
            "{hosts}: the SFTP remote"
        );
    }
}

/// SEC-RTE-86: a remote for one type delivers that type alone, and an unauthenticated remote must name its type.
#[test]
fn a_remote_for_one_type_takes_only_that_type() {
    let setup = setup("sm-remote-type");
    let _entered = setup.context.enter();
    install(&setup);
    let facade = &setup.facade;
    {
        let _authz = setup.context.disable_authz();
        for type_id in ["SmsgTestIn", "SmsgTestOther"] {
            seed(
                facade,
                "moqui.service.message.SystemMessageType",
                &[("systemMessageTypeId", type_id)],
            );
        }
        seed(
            facade,
            "moqui.service.message.SystemMessageRemote",
            &[
                ("systemMessageRemoteId", "SmsgTyped"),
                ("systemMessageTypeId", "SmsgTestIn"),
                ("messageAuthEnumId", "SmatHmacSha256"),
                ("authHeaderName", "X-Test-Signature"),
                ("sharedSecret", "s3cret"),
            ],
        );
        seed(
            facade,
            "moqui.service.message.SystemMessageRemote",
            &[
                ("systemMessageRemoteId", "SmsgOpenUntyped"),
                ("messageAuthEnumId", "SmatNone"),
            ],
        );
        seed(
            facade,
            "moqui.service.message.SystemMessageRemote",
            &[
                ("systemMessageRemoteId", "SmsgUntypedHmac"),
                ("messageAuthEnumId", "SmatHmacSha256"),
                ("sharedSecret", "s3cret"),
            ],
        );
    }
    // an untyped remote checked by a secret is still served, and named at startup so it is given its type
    assert_eq!(
        super::warn_untyped_remotes(setup.context.factory()),
        vec!["SmsgUntypedHmac".to_string()]
    );
    let body = r#"{"note":"from the peer"}"#;
    let receive = |type_id: &str, remote: &str| {
        let mut request = crate::web::WebRequest::new("POST", format!("/rest/sm/{type_id}/{remote}"));
        request.set_header("X-Test-Signature", super::message::hmac_base64_for_test("s3cret", body));
        request.body = body.as_bytes().to_vec();
        let _web = crate::web::install(BTreeMap::new());
        super::message::receive_rest_message(&request, &[type_id.to_string(), remote.to_string()]).unwrap();
        crate::web::output_status()
    };
    assert_eq!(receive("SmsgTestOther", "SmsgTyped"), 403);
    assert_eq!(receive("SmsgTestIn", "SmsgTyped"), 200, "{}", errors(&setup.context));
    assert_eq!(receive("SmsgTestIn", "SmsgOpenUntyped"), 403);
}

#[test]
fn an_hmac_receive_is_refused_when_the_remote_has_no_shared_secret() {
    let setup = setup("hmac-empty");
    let _entered = setup.context.enter();
    install(&setup);
    let facade = &setup.facade;
    {
        let _authz = setup.context.disable_authz();
        seed(
            facade,
            "moqui.service.message.SystemMessageType",
            &[("systemMessageTypeId", "SmsgTestIn")],
        );
        for (remote, secret) in [("SmsgNoSecret", ""), ("SmsgSecret", "s3cret")] {
            seed(
                facade,
                "moqui.service.message.SystemMessageRemote",
                &[
                    ("systemMessageRemoteId", remote),
                    ("messageAuthEnumId", "SmatHmacSha256"),
                    ("authHeaderName", "X-Test-Signature"),
                    ("sharedSecret", secret),
                ],
            );
        }
    }
    let body = r#"{"note":"from the peer"}"#;
    let receive = |remote: &str, secret: &str| {
        let mut request = crate::web::WebRequest::new("POST", format!("/rest/sm/SmsgTestIn/{remote}"));
        request.set_header("X-Test-Signature", super::message::hmac_base64_for_test(secret, body));
        request.body = body.as_bytes().to_vec();
        let _web = crate::web::install(BTreeMap::new());
        super::message::receive_rest_message(&request, &["SmsgTestIn".to_string(), remote.to_string()]).unwrap();
        crate::web::output_status()
    };
    // Anyone can sign with an empty secret, so the remote is not usable.
    assert_eq!(receive("SmsgNoSecret", ""), 403);
    assert_eq!(receive("SmsgSecret", "s3cret"), 200, "{}", errors(&setup.context));
}

/// SEC-BAP-96: a login remote takes a post only from its own account (`receiveUserId`): partner A's account, which may
/// receive, does not deliver on partner B's remote, and a remote with no account (one that is only polled) takes no post
/// by login.
#[test]
fn a_login_remote_takes_posts_only_from_its_own_account() {
    let setup = setup("sm-login-bound");
    let _entered = setup.context.enter();
    install(&setup);
    let facade = &setup.facade;
    // what the receive service may do is not the point here: each account below may receive
    let _authz = setup.context.disable_authz();
    seed(
        facade,
        "moqui.service.message.SystemMessageType",
        &[("systemMessageTypeId", "SmsgTestIn")],
    );
    for user in ["partner.a", "partner.b"] {
        seed(
            facade,
            "moqui.security.UserAccount",
            &[("userId", user), ("username", user)],
        );
    }
    // an empty messageAuthEnumId is a login remote too
    for (remote, auth, user) in [
        ("SmsgPartnerA", "SmatLogin", "partner.a"),
        ("SmsgPartnerB", "SmatLogin", "partner.b"),
        ("SmsgPolled", "SmatLogin", ""),
        ("SmsgPartnerBEmpty", "", "partner.b"),
    ] {
        seed(
            facade,
            "moqui.service.message.SystemMessageRemote",
            &[
                ("systemMessageRemoteId", remote),
                ("messageAuthEnumId", auth),
                ("receiveUserId", user),
            ],
        );
    }
    crate::user::internal_login_user("partner.a").unwrap();
    let body = r#"{"note":"from partner A"}"#;
    let receive = |remote: &str| {
        let mut request = crate::web::WebRequest::new("POST", format!("/rest/sm/SmsgTestIn/{remote}"));
        request.body = body.as_bytes().to_vec();
        let _web = crate::web::install(BTreeMap::new());
        super::message::receive_rest_message(&request, &["SmsgTestIn".to_string(), remote.to_string()]).unwrap();
        setup.context.message().clear_errors();
        crate::web::output_status()
    };
    assert_eq!(receive("SmsgPartnerB"), 403);
    assert_eq!(receive("SmsgPolled"), 403);
    assert_eq!(receive("SmsgPartnerBEmpty"), 403);
    assert_eq!(receive("SmsgPartnerA"), 200);
    let kept = facade
        .find("moqui.service.message.SystemMessage")
        .unwrap()
        .list()
        .unwrap();
    assert_eq!(kept.len(), 1, "only partner A's own remote kept the message");
    assert_eq!(
        kept.iter()
            .next()
            .and_then(|row| row.get("systemMessageRemoteId"))
            .and_then(Value::as_str),
        Some("SmsgPartnerA")
    );
}

/// SEC-RTE-13: every refused receive (an unknown type, an unknown remote, no signature header, a wrong signature) is
/// the same 403 text, which names no type, remote or header; a receive that fails is a 500 with an error id only.
#[test]
fn a_refused_receive_tells_nothing_of_what_exists() {
    let setup = setup("sm-refusals");
    let _entered = setup.context.enter();
    install(&setup);
    let facade = &setup.facade;
    {
        let _authz = setup.context.disable_authz();
        for (type_id, service) in [("SmsgTestIn", ""), ("SmsgTestInFail", "receive#SmsgTestFail")] {
            seed(
                facade,
                "moqui.service.message.SystemMessageType",
                &[("systemMessageTypeId", type_id), ("receiveServiceName", service)],
            );
        }
        seed(
            facade,
            "moqui.service.message.SystemMessageRemote",
            &[
                ("systemMessageRemoteId", "SmsgSecret"),
                ("messageAuthEnumId", "SmatHmacSha256"),
                ("authHeaderName", "X-Test-Signature"),
                ("sharedSecret", "s3cret"),
            ],
        );
    }
    let body = r#"{"note":"from the peer"}"#;
    let receive = |type_id: &str, remote: &str, signature: Option<&str>| {
        let mut request = crate::web::WebRequest::new("POST", format!("/rest/sm/{type_id}/{remote}"));
        if let Some(signature) = signature {
            request.set_header("X-Test-Signature", signature.to_string());
        }
        request.body = body.as_bytes().to_vec();
        let _web = crate::web::install(BTreeMap::new());
        super::message::receive_rest_message(&request, &[type_id.to_string(), remote.to_string()]).unwrap();
        setup.context.message().clear_errors();
        let (status, _, sent, _) = crate::web::take_output();
        (status, String::from_utf8_lossy(&sent).into_owned())
    };
    let signed = super::message::hmac_base64_for_test("s3cret", body);
    let refusals = [
        receive("SmsgNoType", "SmsgSecret", Some(&signed)),
        receive("SmsgTestIn", "SmsgNoRemote", Some(&signed)),
        receive("SmsgTestIn", "SmsgSecret", None),
        receive("SmsgTestIn", "SmsgSecret", Some("d3Jvbmc=")),
    ];
    for (status, text) in &refusals {
        assert_eq!(*status, 403, "{text}");
        assert_eq!(text, &refusals[0].1);
        for named in [
            "SmsgNoType",
            "SmsgTestIn",
            "SmsgSecret",
            "SmsgNoRemote",
            "X-Test-Signature",
            "HMAC",
        ] {
            assert!(!text.contains(named), "{text}");
        }
    }
    let (status, text) = receive("SmsgTestInFail", "SmsgSecret", Some(&signed));
    assert_eq!(status, 500, "{text}");
    assert!(text.contains("id "), "{text}");
    assert!(!text.contains("Test receive failed"), "{text}");
    assert_eq!(receive("SmsgTestIn", "SmsgSecret", Some(&signed)).0, 200);
}

#[test]
fn an_hmac_sha512_receive_checks_the_hex_signature_in_either_case_with_or_without_its_prefix() {
    let setup = setup("hmac-512");
    let _entered = setup.context.enter();
    install(&setup);
    let facade = &setup.facade;
    {
        let _authz = setup.context.disable_authz();
        seed(
            facade,
            "moqui.service.message.SystemMessageType",
            &[("systemMessageTypeId", "SmsgTestIn512")],
        );
        seed(
            facade,
            "moqui.service.message.SystemMessageRemote",
            &[
                ("systemMessageRemoteId", "SmsgAnet"),
                ("messageAuthEnumId", "SmatHmacSha512"),
                ("authHeaderName", "X-ANET-Signature"),
                ("sharedSecret", "s3cret"),
            ],
        );
    }
    let body = r#"{"notificationId":"n-1","eventType":"net.authorize.payment.authcapture.created"}"#;
    let signed = super::message::hmac_sha512_hex("s3cret", body);
    let receive = |signature: &str, sent: &str| {
        let mut request = crate::web::WebRequest::new("POST", "/rest/sm/SmsgTestIn512/SmsgAnet".to_string());
        request.set_header("X-ANET-Signature", signature.to_string());
        request.body = sent.as_bytes().to_vec();
        let _web = crate::web::install(BTreeMap::new());
        super::message::receive_rest_message(&request, &["SmsgTestIn512".to_string(), "SmsgAnet".to_string()]).unwrap();
        crate::web::output_status()
    };
    // Authorize.Net sends `sha512=` and upper-case hex
    let header = format!("sha512={}", signed.to_ascii_uppercase());
    assert_eq!(receive(&header, body), 200, "{}", errors(&setup.context));
    assert_eq!(receive(&signed, body), 200, "{}", errors(&setup.context));
    // another body, another key, an empty or a SHA-256 signature are refused before anything is kept
    assert_eq!(receive(&header, &body.replace("n-1", "n-2")), 403);
    let other_key = super::message::hmac_sha512_hex("other", body);
    assert_eq!(receive(&format!("sha512={other_key}"), body), 403);
    assert_eq!(receive("sha512=", body), 403);
    assert_eq!(
        receive(&super::message::hmac_base64_for_test("s3cret", body), body),
        403
    );
    assert!(!super::message::sha512_hex_matches_for_test(
        &signed[..64],
        "s3cret",
        body
    ));
}

#[test]
fn a_url_token_receive_needs_the_one_query_token_equal_to_the_shared_secret() {
    let setup = setup("url-token");
    let _entered = setup.context.enter();
    install(&setup);
    let facade = &setup.facade;
    {
        let _authz = setup.context.disable_authz();
        seed(
            facade,
            "moqui.service.message.SystemMessageType",
            &[("systemMessageTypeId", "SmsgTestInToken")],
        );
        for (remote, name, secret) in [
            ("SmsgToken", "", "t0ken-s3cret"),
            ("SmsgTokenNamed", "key", "t0ken-s3cret"),
            ("SmsgTokenEmpty", "", ""),
        ] {
            seed(
                facade,
                "moqui.service.message.SystemMessageRemote",
                &[
                    ("systemMessageRemoteId", remote),
                    ("messageAuthEnumId", "SmatUrlToken"),
                    ("authHeaderName", name),
                    ("sharedSecret", secret),
                ],
            );
        }
    }
    let body = r#"{"event":"track_updated","test":true,"data":{}}"#;
    let receive = |remote: &str, query: &[(&str, &str)]| {
        let mut request = crate::web::WebRequest::new("POST", format!("/rest/sm/SmsgTestInToken/{remote}"));
        request.query = query
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect();
        request.body = body.as_bytes().to_vec();
        let _web = crate::web::install(BTreeMap::new());
        super::message::receive_rest_message(&request, &["SmsgTestInToken".to_string(), remote.to_string()]).unwrap();
        crate::web::output_status()
    };
    // `token` by default, or the parameter authHeaderName names
    assert_eq!(
        receive("SmsgToken", &[("token", "t0ken-s3cret")]),
        200,
        "{}",
        errors(&setup.context)
    );
    assert_eq!(
        receive("SmsgTokenNamed", &[("key", "t0ken-s3cret")]),
        200,
        "{}",
        errors(&setup.context)
    );
    // missing, wrong, empty, another parameter's and a repeated token are refused before anything is kept
    assert_eq!(receive("SmsgToken", &[]), 403);
    assert_eq!(receive("SmsgToken", &[("token", "t0ken-s3creT")]), 403);
    assert_eq!(receive("SmsgToken", &[("token", "")]), 403);
    assert_eq!(receive("SmsgTokenNamed", &[("token", "t0ken-s3cret")]), 403);
    assert_eq!(
        receive("SmsgToken", &[("token", "t0ken-s3cret"), ("token", "other")]),
        403
    );
    // a remote with no secret is not usable: an empty token would match it
    assert_eq!(receive("SmsgTokenEmpty", &[("token", "")]), 403);
}

#[test]
fn a_timestamp_hmac_message_not_kept_gives_its_replay_key_back_so_the_retry_is_taken() {
    let setup = setup("hmac-ts-retry");
    let _entered = setup.context.enter();
    install(&setup);
    // the replay cache MoquiDefaultConf.xml declares, which a test context has not
    setup
        .context
        .factory()
        .cache()
        .get_or_create("moqui.security.hmac.replay")
        .unwrap();
    let facade = &setup.facade;
    {
        let _authz = setup.context.disable_authz();
        seed(
            facade,
            "moqui.service.message.SystemMessageType",
            &[
                ("systemMessageTypeId", "SmsgTestInTs"),
                ("receiveServiceName", "receive#SmsgTestFail"),
            ],
        );
        seed(
            facade,
            "moqui.service.message.SystemMessageRemote",
            &[
                ("systemMessageRemoteId", "SmsgShippo"),
                ("messageAuthEnumId", "SmatHmacSha256Timestamp"),
                ("authHeaderName", "Shippo-Auth-Signature"),
                ("sharedSecret", "s3cret"),
            ],
        );
    }
    let body = r#"{"event":"transaction_updated","test":true,"data":{"object_id":"tx_1"}}"#;
    let header = super::message::timestamp_header("s3cret", body, crate::service::util::now_millis() / 1000);
    let receive = || {
        let mut request = crate::web::WebRequest::new("POST", "/rest/sm/SmsgTestInTs/SmsgShippo".to_string());
        request.set_header("Shippo-Auth-Signature", header.clone());
        request.body = body.as_bytes().to_vec();
        let _web = crate::web::install(BTreeMap::new());
        super::message::receive_rest_message(&request, &["SmsgTestInTs".to_string(), "SmsgShippo".to_string()])
            .unwrap();
        setup.context.message().clear_errors();
        crate::web::output_status()
    };
    // the receive service fails: not kept, so the same signed delivery is taken when it is sent again
    assert_eq!(receive(), 500);
    {
        let _authz = setup.context.disable_authz();
        crate::service::call::sync_with(
            "update#moqui.service.message.SystemMessageType",
            &params(&[("systemMessageTypeId", "SmsgTestInTs"), ("receiveServiceName", "")]),
            &crate::service::call::CallOptions {
                disable_authz: true,
                ..crate::service::call::CallOptions::default()
            },
        )
        .unwrap();
    }
    assert_eq!(receive(), 200, "{}", errors(&setup.context));
    // kept once: the same signature again is a replay
    assert_eq!(receive(), 403);
}

#[test]
fn hmac_values_match_the_java_web_utilities() {
    // HMAC-SHA512 of the usual test vector, hex (SmatHmacSha512).
    assert_eq!(
        super::message::hmac_sha512_hex("key", "The quick brown fox jumps over the lazy dog"),
        "b42af09057bac1e2d41708e48a902e09b5ff7f12ab428a4fe86653c73dd248fb\
         82f948a549f7b791a5b41915ee4d1ec3935357e4e2317250d0372afa2ebeeb3a"
    );
    // HMAC-SHA256 of the usual test vector, base64 as hmacSha256Base64 gives it.
    assert_eq!(
        super::message::hmac_base64_for_test("key", "The quick brown fox jumps over the lazy dog"),
        "97yD9DBThCSxMpjmqm+xQ+9NWaFJRhdZl0edvC0aPNg="
    );
    let header = super::message::timestamp_header("key", "body", 1_492_774_577);
    assert!(header.starts_with("t=1492774577,v1="), "{header}");
    assert_eq!(header.len(), "t=1492774577,v1=".len() + 64, "{header}");
    // v1 is the hex HMAC-SHA256 of `1492774577.body`, not only a 64-hex suffix.
    assert_eq!(
        header,
        "t=1492774577,v1=8873a6cf255dadf109c64c83dc66b532eec7bd05304ed07365b8be223a257e3b"
    );
}

/// Accept one request, read it whole (headers and the Content-Length body), and answer `reply` as JSON.
fn serve_one(listener: &TcpListener, reply: &str) -> String {
    listener.set_nonblocking(true).unwrap();
    let started = Instant::now();
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() > Duration::from_secs(10) {
                    return String::from("accept timed out");
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return format!("accept failed: {err}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0_u8; 4096];
    loop {
        if let Some(split) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..split]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if buf.len() >= split + 4 + length {
                break;
            }
        }
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(size) => buf.extend_from_slice(&tmp[..size]),
        }
    }
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reply.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(reply.as_bytes());
    let _ = stream.flush();
    String::from_utf8_lossy(&buf).into_owned()
}

fn install_sftp(setup: &Setup) {
    let dir = crate::context::framework_dir().join("service/org/moqui");
    let files = [
        dir.join("impl/SystemMessageServices.xml"),
        dir.join("sftp/SftpMessageServices.xml"),
        setup.fixture.clone(),
    ];
    let failures = crate::service::lint(&files).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}

/// Wait until every received message of the type has been consumed. The consume runs on a service worker.
fn consumed(facade: &EntityFacade, type_id: &str) -> bool {
    wait_until(|| {
        facade
            .find(MESSAGE)
            .unwrap()
            .eq("systemMessageTypeId", Value::string(type_id))
            .list()
            .unwrap()
            .iter()
            .all(|row| row.get("statusId").map(to_plain_string).as_deref() == Some("SmsgConsumed"))
    })
}

fn received(facade: &EntityFacade, type_id: &str) -> Vec<(String, String)> {
    facade
        .find(MESSAGE)
        .unwrap()
        .eq("systemMessageTypeId", Value::string(type_id))
        .list()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row.get("remoteMessageId").map(to_plain_string).unwrap_or_default(),
                row.get("messageText").map(to_plain_string).unwrap_or_default(),
            )
        })
        .collect()
}

#[test]
fn a_message_goes_out_by_sftp_and_a_poll_receives_moves_and_skips() {
    let setup = setup("sftp");
    let connector = crate::sftp::tests::memory(setup.context.factory());
    let _entered = setup.context.enter();
    let _authz = setup.context.disable_authz();
    install_sftp(&setup);
    let facade = &setup.facade;
    seed(
        facade,
        "moqui.service.message.SystemMessageType",
        &[
            ("systemMessageTypeId", "SftpOut"),
            (
                "sendServiceName",
                "org.moqui.sftp.SftpMessageServices.send#SystemMessageSftp",
            ),
            (
                "sendPath",
                "/in/${systemMessageTypeId}-${remoteMessageId ?? systemMessageId}-${date}.txt",
            ),
        ],
    );
    seed(
        facade,
        "moqui.service.message.SystemMessageType",
        &[
            ("systemMessageTypeId", "SftpIn"),
            ("consumeServiceName", "consume#SmsgTestNote"),
            ("receivePath", "/in"),
            ("receiveFilePattern", "SftpOut-.*\\.txt"),
            ("receiveResponseEnumId", "MsgRrMove"),
            ("receiveMovePath", "/in/received/${systemMessageTypeId}"),
        ],
    );
    seed(
        facade,
        "moqui.service.message.SystemMessageType",
        &[
            ("systemMessageTypeId", "SftpGroovy"),
            ("sendPath", "/in/${remoteMessageId?:systemMessageId}"),
        ],
    );
    seed(
        facade,
        "moqui.service.message.SystemMessageRemote",
        &[
            ("systemMessageRemoteId", "SftpServer"),
            ("sendUrl", "files.example.com:2222"),
            ("username", "joe"),
            ("password", "pw"),
            ("remoteCharset", "ISO-8859-1"),
            ("sshHostKeyHash", "SHA256:pinned"),
        ],
    );

    let out = crate::service::sync(
        "org.moqui.impl.SystemMessageServices.queue#SystemMessage",
        &params(&[
            ("systemMessageTypeId", "SftpOut"),
            ("systemMessageRemoteId", "SftpServer"),
            ("messageText", "caf\u{e9} order"),
        ]),
    )
    .unwrap();
    assert_eq!(errors(&setup.context), "");
    let sent_id = out.get("systemMessageId").map(to_plain_string).expect("queued id");
    assert!(
        wait_until(|| message_field(facade, &sent_id, "statusId") == "SmsgSent"),
        "status {} errors {}",
        message_field(facade, &sent_id, "statusId"),
        message_field(facade, &sent_id, "lastAttemptMessage")
    );
    assert_eq!(message_field(facade, &sent_id, "remoteMessageId"), sent_id);
    let config = connector.seen.lock().unwrap()[0].clone();
    assert_eq!(
        (config.host.as_str(), config.port, config.username.as_str()),
        ("files.example.com", 2222, "joe")
    );
    assert_eq!(config.host_key_fingerprint.as_deref(), Some("SHA256:pinned"));
    let file = {
        let disk = connector.disk.lock().unwrap();
        let (name, bytes) = disk.files.iter().next().expect("the sent file");
        assert_eq!(bytes, b"caf\xe9 order", "written in the remote charset");
        name.clone()
    };
    assert!(file.starts_with(&format!("/in/SftpOut-{sent_id}-")), "{file}");

    // The poll receives the file in a new transaction, the consume runs, and the file moves.
    let poll = params(&[
        ("systemMessageTypeId", "SftpIn"),
        ("systemMessageRemoteId", "SftpServer"),
    ]);
    let polled = crate::service::sync("org.moqui.sftp.SftpMessageServices.poll#SystemMessageSftp", &poll).unwrap();
    assert!(consumed(facade, "SftpIn"), "{:?}", received(facade, "SftpIn"));
    assert_eq!(errors(&setup.context), "");
    assert_eq!(polled.get("fileCount").map(to_plain_string).as_deref(), Some("1"));
    let name = file.trim_start_matches("/in/").to_string();
    assert_eq!(
        received(facade, "SftpIn"),
        [(name.clone(), "caf\u{e9} order".to_string())]
    );
    {
        let disk = connector.disk.lock().unwrap();
        assert!(
            disk.files.contains_key(&format!("/in/received/SftpIn/{name}")),
            "{:?}",
            disk.files.keys()
        );
        assert!(!disk.files.contains_key(&file));
    }

    // The same file arriving again (its move failed after the receipt, say) is not received again: a message already
    // holds its text, so it is moved now.
    connector
        .disk
        .lock()
        .unwrap()
        .files
        .insert(file.clone(), b"caf\xe9 order".to_vec());
    connector
        .disk
        .lock()
        .unwrap()
        .files
        .insert("/in/other.csv".to_string(), b"no".to_vec());
    crate::service::sync("org.moqui.sftp.SftpMessageServices.poll#SystemMessageSftp", &poll).unwrap();
    assert_eq!(received(facade, "SftpIn").len(), 1);
    assert!(
        !connector.disk.lock().unwrap().files.contains_key(&file),
        "a file already received is moved"
    );

    // fileCountLimit takes the first names in order.
    for n in ["SftpOut-b.txt", "SftpOut-a.txt", "SftpOut-c.txt"] {
        connector
            .disk
            .lock()
            .unwrap()
            .files
            .insert(format!("/in/{n}"), n.as_bytes().to_vec());
    }
    let mut limited = poll.clone();
    limited.insert("fileCountLimit".to_string(), Value::I32(2));
    let polled = crate::service::sync("org.moqui.sftp.SftpMessageServices.poll#SystemMessageSftp", &limited).unwrap();
    assert!(consumed(facade, "SftpIn"), "{:?}", received(facade, "SftpIn"));
    assert_eq!(polled.get("fileCount").map(to_plain_string).as_deref(), Some("2"));
    let names: Vec<String> = received(facade, "SftpIn").into_iter().map(|(name, _)| name).collect();
    assert!(
        names.contains(&"SftpOut-a.txt".to_string()) && names.contains(&name),
        "{names:?} {}",
        errors(&setup.context)
    );
    assert!(!names.contains(&"SftpOut-c.txt".to_string()), "{names:?}");

    // A Groovy ?: in a path says to use ??.
    let mut groovy = BTreeMap::new();
    groovy.insert("systemMessageId".to_string(), Value::string(&sent_id));
    let mut row = facade.make_value(MESSAGE).unwrap();
    row.set("systemMessageId", Value::string(&sent_id));
    row.set("systemMessageTypeId", Value::string("SftpGroovy"));
    row.update(facade).unwrap();
    setup.context.message().clear();
    let _ = crate::service::sync("org.moqui.sftp.SftpMessageServices.send#SystemMessageSftp", &groovy);
    assert!(
        errors(&setup.context).contains("use ?? instead"),
        "{}",
        errors(&setup.context)
    );
}

/// A remote system is a machine peer of the sign-in core (plans/archive/Sealed-Secrets.md §3.6): a credential that does not
/// verify counts for the client's address (the web protection), a delivery refused for its type does not, and the
/// core never admits a peer whose verifier the request chose.
#[test]
fn a_remotes_failed_credential_counts_for_its_address_through_the_core() {
    let setup = setup("sm-peer-core");
    let _entered = setup.context.enter();
    install(&setup);
    let facade = &setup.facade;
    {
        let _authz = setup.context.disable_authz();
        seed(
            facade,
            "moqui.service.message.SystemMessageType",
            &[("systemMessageTypeId", "SmsgTestIn")],
        );
        seed(
            facade,
            "moqui.service.message.SystemMessageRemote",
            &[
                ("systemMessageRemoteId", "SmsgPeer"),
                ("systemMessageTypeId", "SmsgTestIn"),
                ("messageAuthEnumId", "SmatHmacSha256"),
                ("authHeaderName", "X-Test-Signature"),
                ("sharedSecret", "s3cret"),
            ],
        );
    }
    let body = r#"{"note":"from the peer"}"#;
    let receive = |type_id: &str, secret: &str| {
        let mut request = crate::web::WebRequest::new("POST", format!("/rest/sm/{type_id}/SmsgPeer"));
        request.set_header("X-Test-Signature", super::message::hmac_base64_for_test(secret, body));
        request.body = body.as_bytes().to_vec();
        let _web = crate::web::install(BTreeMap::new());
        crate::web::take_auth_failure();
        super::message::receive_rest_message(&request, &[type_id.to_string(), "SmsgPeer".to_string()]).unwrap();
        (crate::web::output_status(), crate::web::take_auth_failure())
    };
    assert_eq!(receive("SmsgTestIn", "not the secret"), (403, true));
    assert_eq!(receive("SmsgTestOther", "s3cret"), (403, false));
    assert_eq!(
        receive("SmsgTestIn", "s3cret"),
        (200, false),
        "{}",
        errors(&setup.context)
    );
    use crate::user::signin_core::{admit_peer, PeerKind, Refused, Verifier};
    assert_eq!(
        admit_peer(PeerKind::RemoteSystem, "SmsgPeer", Verifier::Request),
        Err(Refused::VerifierFromRequest)
    );
    assert!(admit_peer(PeerKind::RemoteSystem, "SmsgPeer", Verifier::ConfiguredNone).is_ok());
    assert!(admit_peer(PeerKind::PassClient, "pass1", Verifier::Configured).is_ok());
}
