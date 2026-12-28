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

//! The `vector` entity field on a started server whose database is the embedded Postgres with `pgvector`, with the
//! development hash embedder in two embedding profiles: the columns made at first use, the status and backlog
//! services, the fill job, a nearest find from Rust, XML actions and a script, a field the application fills, and a
//! profile whose dimensions change across a restart. A build made without pgvector (`MOQUI_PGVECTOR=0`) skips it.
#![cfg(all(unix, feature = "embedded-postgres", feature = "axum"))]

use crate::common;
use moqui_core::entity::vector_field::{NearestInput, NearestQuery, VectorInput};
use moqui_core::entity::EntityFacade;
use moqui_lib::object::{to_plain_string, Value};
use std::collections::BTreeMap;

const ENTITY: &str = "vectest.VecNote";
pub(super) const COMPONENT: &str = r#"<component name="vector-test"/>"#;
pub(super) const ENTITIES: &str = r#"<entities>
    <entity entity-name="VecNote" package="vectest">
        <field name="noteId" type="id" is-pk="true"/>
        <field name="title" type="text-medium"/>
        <field name="body" type="text-long"/>
        <field name="kind" type="text-short"/>
        <field name="embedding" type="vector" embed-from="title,body"/>
        <field name="custom" type="vector" embed-profile="small"/>
    </entity>
</entities>
"#;
pub(super) const SERVICES: &str = r#"<services>
    <service verb="find" noun="NearNotes">
        <in-parameters><parameter name="queryText"/><parameter name="kind"/>
            <parameter name="most" type="Integer" default="3"/></in-parameters>
        <out-parameters><parameter name="idList" type="List"/><parameter name="scoreList" type="List"/></out-parameters>
        <actions>
            <entity-find entity-name="vectest.VecNote" list="noteList">
                <econdition field-name="kind" ignore-if-empty="true"/>
                <nearest field="embedding" text-from="queryText" limit="most" score-list="scoreList"/>
            </entity-find>
            <set field="idList" from="noteList.map((note) => note.noteId)"/>
        </actions>
    </service>
    <service verb="find" noun="NearCustom">
        <in-parameters><parameter name="vector" type="List"/></in-parameters>
        <out-parameters><parameter name="idList" type="List"/><parameter name="scoreList" type="List"/></out-parameters>
        <actions><script><![CDATA[
            const find = ec.entity.find("vectest.VecNote").nearest("custom", {vector: vector, limit: 2});
            idList = find.list().map((note) => note.noteId);
            scoreList = find.nearestScores();
        ]]></script></actions>
    </service>
    <service verb="set" noun="Custom">
        <in-parameters><parameter name="noteId" required="true"/><parameter name="vector" type="List"/>
            <parameter name="text"/></in-parameters>
        <out-parameters><parameter name="found" type="Boolean"/><parameter name="status" type="Map"/></out-parameters>
        <actions><script><![CDATA[
            found = ec.entity.setVector("vectest.VecNote", noteId, "custom", vector || text || null);
            status = ec.entity.vectorStatus("vectest.VecNote", "custom");
        ]]></script></actions>
    </service>
</services>
"#;
pub(super) const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.security.ArtifactGroup artifactGroupId="VEC_WOOD"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="VEC_WOOD" artifactName="vectest.VecNote" artifactTypeEnumId="AT_ENTITY" nameIsPattern="N"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="VEC_WOOD" userGroupId="ALL_USERS" artifactGroupId="VEC_WOOD" authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_ALL"/>
    <moqui.security.EntityFilterSet entityFilterSetId="VEC_WOOD"/>
    <moqui.security.EntityFilter entityFilterId="VEC_WOOD" entityFilterSetId="VEC_WOOD" entityName="vectest.VecNote" filterMap="({kind:'wood'})"/>
    <moqui.security.ArtifactAuthzFilter artifactAuthzId="VEC_WOOD" entityFilterSetId="VEC_WOOD"/>
    <vectest.VecNote noteId="WALNUT" kind="wood" title="Walnut table" body="A dining table of solid walnut wood"/>
    <vectest.VecNote noteId="OAK" kind="wood" title="Oak bench" body="A garden bench of oak wood"/>
    <vectest.VecNote noteId="STEEL" kind="metal" title="Steel shelf" body="A warehouse shelf of welded steel"/>
    <vectest.VecNote noteId="GLASS" kind="other" title="Glass lamp" body="A desk lamp with a glass shade"/>
</entity-facade-xml>
"#;
const CONF: &str = r#"<entity-facade>
    <embedding-profile name="default" embedder="hash" dimensions="64"/>
    <embedding-profile name="small" embedder="hash" dimensions="8" representation="vector" allow-remote="true"/>
</entity-facade>"#;

fn call(name: &str, params: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let params = params
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    moqui_core::service::sync(name, &params).unwrap_or_else(|err| panic!("{name}: {err}"))
}

fn number(out: &BTreeMap<String, Value>, key: &str) -> i64 {
    let text = to_plain_string(out.get(key).unwrap_or_else(|| panic!("{key} missing: {out:?}")));
    text.parse::<f64>()
        .unwrap_or_else(|_| panic!("{key} is not a number: {out:?}")) as i64
}

fn texts(out: &BTreeMap<String, Value>, key: &str) -> Vec<String> {
    match out.get(key) {
        Some(Value::List(items)) => items.iter().map(to_plain_string).collect(),
        other => panic!("{key}: {other:?}"),
    }
}

fn numbers(out: &BTreeMap<String, Value>, key: &str) -> Vec<f64> {
    texts(out, key)
        .iter()
        .map(|text| text.parse().unwrap_or_else(|_| panic!("{key}: {text}")))
        .collect()
}

/// The entry of one field in `get#VectorFields`.
fn field_entry(field: &str) -> BTreeMap<String, Value> {
    let out = call(
        "org.moqui.EntityServices.get#VectorFields",
        &[("entityName", Value::string(ENTITY))],
    );
    let Some(Value::List(items)) = out.get("fieldList") else {
        panic!("fieldList: {out:?}")
    };
    items
        .iter()
        .find_map(|item| match item {
            Value::Map(map) if map.get("fieldName").map(to_plain_string).as_deref() == Some(field) => Some(
                map.iter()
                    .map(|(key, value)| (key.to_string(), value.clone()))
                    .collect::<BTreeMap<_, _>>(),
            ),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{field} is not in {out:?}"))
}

pub(super) fn embed() -> BTreeMap<String, Value> {
    call(
        "org.moqui.EntityServices.embed#PendingVectors",
        &[
            ("entityName", Value::string(ENTITY)),
            ("fieldName", Value::string("embedding")),
        ],
    )
}

/// The one field's entry of a run's `resultList`.
fn result(run: &BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    match run.get("resultList") {
        Some(Value::List(items)) if items.len() == 1 => match &items[0] {
            Value::Map(map) => map
                .iter()
                .map(|(key, value)| (key.to_string(), value.clone()))
                .collect(),
            other => panic!("result: {other:?}"),
        },
        other => panic!("resultList: {other:?}"),
    }
}

pub(super) fn near(entity: &EntityFacade, text: &str) -> (Vec<String>, Vec<f64>) {
    let (rows, scores) = entity
        .find(ENTITY)
        .unwrap()
        .nearest(NearestQuery {
            field: "embedding".to_string(),
            input: NearestInput::Text(text.to_string()),
            limit: Some(4),
            min_score: None,
        })
        .nearest_list()
        .unwrap();
    (
        rows.iter()
            .map(|row| to_plain_string(row.get("noteId").unwrap()))
            .collect(),
        scores,
    )
}

fn floats(values: &[f64]) -> Value {
    Value::List(values.iter().map(|value| Value::F64(*value)).collect())
}

#[test]
fn a_vector_field_is_filled_found_by_nearest_and_follows_its_profile() {
    if !crate::common::own_process() {
        return;
    }
    if moqui_host::db::embedded::pgvector().is_none() {
        eprintln!("skipped: this build has no pgvector for embedded Postgres");
        return;
    }
    moqui_host::logging::install();
    let files = [
        ("components/addon/vector-test/component.xml", COMPONENT),
        ("components/addon/vector-test/entity/VectorTestEntities.xml", ENTITIES),
        ("components/addon/vector-test/service/vectest/VecServices.xml", SERVICES),
    ];
    let gate = common::start_with_conf_files("vector-field", Some(DATA), CONF, &[], &files);
    {
        let factory = gate.server.factory();
        let ec = factory.new_context();
        let _entered = ec.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let _setup = ec.disable_authz();
        let entity = factory.entity().unwrap();

        // The job that fills entity vectors is seeded.
        let job = entity
            .find("moqui.service.job.ServiceJob")
            .unwrap()
            .eq("jobName", Value::string("embed_PendingVectors_frequent"))
            .one()
            .unwrap()
            .expect("the vector job is seeded");
        assert_eq!(
            to_plain_string(job.get("serviceName").unwrap()),
            "org.moqui.EntityServices.embed#PendingVectors"
        );

        // The entity reads and writes as any other: its vector fields are not among its fields.
        let walnut = entity
            .find(ENTITY)
            .unwrap()
            .eq("noteId", Value::string("WALNUT"))
            .one()
            .unwrap()
            .expect("the fixture row");
        assert!(
            walnut.get("embedding").is_none(),
            "a vector field is not a field of the value"
        );
        assert_eq!(to_plain_string(walnut.get("title").unwrap()), "Walnut table");

        // Both fields are available with their profiles, and the four rows wait for the framework-filled one.
        let filled = field_entry("embedding");
        assert_eq!(to_plain_string(filled.get("available").unwrap()), "true", "{filled:?}");
        assert_eq!(to_plain_string(filled.get("profile").unwrap()), "default", "{filled:?}");
        assert_eq!(number(&filled, "dimensions"), 64, "{filled:?}");
        assert_eq!(
            to_plain_string(filled.get("frameworkFilled").unwrap()),
            "true",
            "{filled:?}"
        );
        assert_eq!(to_plain_string(filled.get("embedsText").unwrap()), "true", "{filled:?}");
        assert_eq!(number(&filled, "pending"), 4, "{filled:?}");
        let custom = field_entry("custom");
        assert_eq!(to_plain_string(custom.get("available").unwrap()), "true", "{custom:?}");
        assert_eq!(to_plain_string(custom.get("profile").unwrap()), "small", "{custom:?}");
        assert_eq!(number(&custom, "dimensions"), 8, "{custom:?}");
        assert_eq!(
            to_plain_string(custom.get("frameworkFilled").unwrap()),
            "false",
            "{custom:?}"
        );
        assert!(matches!(custom.get("pending"), None | Some(Value::Null)), "{custom:?}");

        // Before the job has run, a nearest find answers no rows: none has a vector of this model.
        assert!(near(&entity, "walnut table").0.is_empty());

        // The job embeds the four rows and leaves none; a second run has nothing to do.
        let run = embed();
        assert_eq!(number(&run, "embedded"), 4, "{run:?}");
        assert_eq!(number(&run, "failed"), 0, "{run:?}");
        assert_eq!(number(&run, "pending"), 0, "{run:?}");
        assert_eq!(number(&field_entry("embedding"), "pending"), 0);
        let again = embed();
        assert_eq!(number(&again, "embedded"), 0, "{again:?}");
        // The pass over every field, as the seeded job makes it, finds nothing waiting either.
        let all = call("org.moqui.EntityServices.embed#PendingVectors", &[]);
        assert_eq!(number(&all, "embedded"), 0, "{all:?}");
        assert_eq!(number(&all, "failed"), 0, "{all:?}");

        // Nearest by text, from Rust: the row that shares the words comes first, scores go down.
        let (ids, scores) = near(&entity, "walnut table");
        assert_eq!(ids.len(), 4, "{ids:?}");
        assert_eq!(ids[0], "WALNUT", "{ids:?} {scores:?}");
        assert!(scores.windows(2).all(|pair| pair[0] >= pair[1]), "{scores:?}");
        assert!(scores[0] > scores[3], "{scores:?}");
        // A least score keeps only the rows that reach it.
        let (rows, kept) = entity
            .find(ENTITY)
            .unwrap()
            .nearest(NearestQuery {
                field: "embedding".to_string(),
                input: NearestInput::Text("walnut table".to_string()),
                limit: None,
                min_score: Some(scores[0] - 1e-6),
            })
            .nearest_list()
            .unwrap();
        assert_eq!(rows.len(), 1, "{kept:?}");
        // list() gives the same rows in the same order, and a nearest find refuses what it cannot do.
        let listed = entity
            .find(ENTITY)
            .unwrap()
            .nearest(NearestQuery {
                field: "embedding".to_string(),
                input: NearestInput::Text("steel shelf".to_string()),
                limit: Some(2),
                min_score: None,
            })
            .list()
            .unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(to_plain_string(listed.get(0).unwrap().get("noteId").unwrap()), "STEEL");
        let refused = entity
            .find(ENTITY)
            .unwrap()
            .order_by("title", false)
            .nearest(NearestQuery {
                field: "embedding".to_string(),
                input: NearestInput::Text("steel".to_string()),
                limit: None,
                min_score: None,
            })
            .list();
        assert!(refused.is_err(), "a nearest find has its own order");
        let counted = entity
            .find(ENTITY)
            .unwrap()
            .nearest(NearestQuery {
                field: "embedding".to_string(),
                input: NearestInput::Text("steel".to_string()),
                limit: None,
                min_score: None,
            })
            .count();
        assert!(counted.is_err(), "a nearest find is not counted");

        // The same through XML actions, with a condition beside it: only the wood rows, oak first.
        let wood = call(
            "vectest.VecServices.find#NearNotes",
            &[
                ("queryText", Value::string("oak bench")),
                ("kind", Value::string("wood")),
            ],
        );
        assert_eq!(texts(&wood, "idList"), ["OAK", "WALNUT"], "{wood:?}");
        let wood_scores = numbers(&wood, "scoreList");
        assert_eq!(wood_scores.len(), 2, "{wood:?}");
        assert!(wood_scores[0] > wood_scores[1], "{wood:?}");
        let most = call(
            "vectest.VecServices.find#NearNotes",
            &[("queryText", Value::string("glass lamp")), ("most", Value::I64(1))],
        );
        assert_eq!(texts(&most, "idList"), ["GLASS"], "{most:?}");
        // No text is no query: no rows, no error.
        let none = call("vectest.VecServices.find#NearNotes", &[]);
        assert!(texts(&none, "idList").is_empty(), "{none:?}");

        // A row whose text changes waits again, is no longer found by the new words until the job has run,
        // and is found by them after.
        let mut steel = entity.make_value(ENTITY).unwrap();
        steel.set("noteId", Value::string("STEEL"));
        steel.set("title", Value::string("Copper kettle"));
        steel.set("body", Value::string("A kettle of hammered copper for the stove"));
        steel.update(&entity).unwrap();
        assert_eq!(number(&field_entry("embedding"), "pending"), 1);
        let changed = embed();
        assert_eq!(number(&changed, "embedded"), 1, "{changed:?}");
        assert_eq!(near(&entity, "copper kettle").0[0], "STEEL");

        // A row written without a change to its text costs no model call: only its mark moves.
        let mut glass = entity.make_value(ENTITY).unwrap();
        glass.set("noteId", Value::string("GLASS"));
        glass.set("kind", Value::string("lamp"));
        glass.update(&entity).unwrap();
        assert_eq!(number(&field_entry("embedding"), "pending"), 1);
        let touched = embed();
        assert_eq!(number(&touched, "embedded"), 0, "{touched:?}");
        assert_eq!(number(&result(&touched), "unchanged"), 1, "{touched:?}");
        assert_eq!(number(&field_entry("embedding"), "pending"), 0);

        // A row with no text is stored without a vector and stays out of nearest finds.
        let mut blank = entity.make_value(ENTITY).unwrap();
        blank.set("noteId", Value::string("BLANK"));
        blank.set("kind", Value::string("other"));
        blank.create(&entity).unwrap();
        let empty = embed();
        assert_eq!(number(&result(&empty), "empty"), 1, "{empty:?}");
        assert_eq!(number(&empty, "pending"), 0, "{empty:?}");
        assert!(!near(&entity, "walnut table").0.contains(&"BLANK".to_string()));

        // The field the application fills: a vector of the profile's length, from a script.
        let set = call(
            "vectest.VecServices.set#Custom",
            &[
                ("noteId", Value::string("WALNUT")),
                ("vector", floats(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])),
            ],
        );
        assert_eq!(to_plain_string(set.get("found").unwrap()), "true", "{set:?}");
        call(
            "vectest.VecServices.set#Custom",
            &[
                ("noteId", Value::string("OAK")),
                ("vector", floats(&[0.6, 0.8, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])),
            ],
        );
        call(
            "vectest.VecServices.set#Custom",
            &[
                ("noteId", Value::string("GLASS")),
                ("vector", floats(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0])),
            ],
        );
        let missing = call(
            "vectest.VecServices.set#Custom",
            &[
                ("noteId", Value::string("NO_SUCH_NOTE")),
                ("vector", floats(&[0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])),
            ],
        );
        assert_eq!(to_plain_string(missing.get("found").unwrap()), "false", "{missing:?}");
        let by_vector = call(
            "vectest.VecServices.find#NearCustom",
            &[("vector", floats(&[1.0, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]))],
        );
        assert_eq!(texts(&by_vector, "idList"), ["WALNUT", "OAK"], "{by_vector:?}");
        let custom_scores = numbers(&by_vector, "scoreList");
        assert!(
            custom_scores[0] > 0.99 && custom_scores[1] < custom_scores[0],
            "{by_vector:?}"
        );
        // Text for the application-filled field is embedded with its profile's embedder.
        assert!(entity
            .set_vector(
                ENTITY,
                &[("noteId".to_string(), Value::string("STEEL"))],
                "custom",
                &VectorInput::Text("copper kettle".to_string()),
            )
            .unwrap());
        let (by_text, _) = entity
            .find(ENTITY)
            .unwrap()
            .nearest(NearestQuery {
                field: "custom".to_string(),
                input: NearestInput::Text("copper kettle".to_string()),
                limit: Some(1),
                min_score: None,
            })
            .nearest_list()
            .unwrap();
        assert_eq!(to_plain_string(by_text.get(0).unwrap().get("noteId").unwrap()), "STEEL");
        // Cleared, the row leaves the field's nearest finds.
        assert!(entity
            .set_vector(
                ENTITY,
                &[("noteId".to_string(), Value::string("WALNUT"))],
                "custom",
                &VectorInput::Clear,
            )
            .unwrap());
        let cleared = call(
            "vectest.VecServices.find#NearCustom",
            &[("vector", floats(&[1.0, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]))],
        );
        assert!(
            !texts(&cleared, "idList").contains(&"WALNUT".to_string()),
            "{cleared:?}"
        );
        // An application may be allowed a remote model, but it may only embed this caller's
        // text under the caller's own policy. A background write would bypass the refusal.
        struct Restricted(std::sync::atomic::AtomicUsize);
        impl moqui_core::entity::vector::Embedder for Restricted {
            fn model(&self) -> &str {
                "restricted"
            }
            fn dimensions(&self) -> usize {
                8
            }
            fn embed(&self, _: &[String]) -> Result<Vec<Vec<f32>>, moqui_lib::error::Error> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Err(moqui_lib::error::Error::new("caller restricted"))
            }
            fn embed_for_site_index(&self, _: &[String]) -> Result<Vec<Vec<f32>>, moqui_lib::error::Error> {
                panic!("user text sent to the site index")
            }
        }
        let restricted = std::sync::Arc::new(Restricted(std::sync::atomic::AtomicUsize::new(0)));
        entity.install_vector_embedder("small", restricted.clone()).unwrap();
        let write = || {
            entity.set_vector(
                ENTITY,
                &[("noteId".into(), Value::string("OAK"))],
                "custom",
                &VectorInput::Text("private".into()),
            )
        };
        assert!(write().unwrap_err().message().contains("caller restricted"));
        entity.set_sim_active(true);
        assert!(write().unwrap_err().message().contains("simulation"));
        assert_eq!(restricted.0.load(std::sync::atomic::Ordering::Relaxed), 1);
        let clear = entity.set_vector(
            ENTITY,
            &[("noteId".into(), Value::string("OAK"))],
            "custom",
            &VectorInput::Clear,
        );
        let fill = entity.embed_pending_vectors(ENTITY, "embedding", 1);
        let read = entity
            .find(ENTITY)
            .unwrap()
            .nearest(NearestQuery {
                field: "embedding".into(),
                input: NearestInput::Text("oak".into()),
                limit: None,
                min_score: None,
            })
            .nearest_list();
        entity.set_sim_active(false);
        for err in [clear.unwrap_err(), fill.unwrap_err(), read.unwrap_err()] {
            assert!(err.message().contains("simulation"), "{err}");
        }
        // While an account is guarded no text goes to a model outside this server, though the field may have one.
        assert!(entity.vector_status(ENTITY, "custom").embeds_text);
        let guarded = |entity_name: &str, fields: &[(&str, &str)]| {
            let mut row = entity.make_value(entity_name).unwrap();
            for (field, text) in fields {
                row.set(*field, Value::string(*text));
            }
            if !entity_name.ends_with("UserGroup") {
                row.set("fromDate", moqui_core::user::stamp_value(0));
            }
            row.create(&entity).unwrap();
            row
        };
        guarded("moqui.security.UserGroup", &[("userGroupId", "VEC_GUARDED")]);
        let group = guarded(
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupPermissionId", "VEC_GUARDED"),
                ("userGroupId", "VEC_GUARDED"),
                ("userPermissionId", moqui_core::user::GUARDED_ACCOUNT),
            ],
        );
        let member = guarded(
            "moqui.security.UserGroupMember",
            &[
                ("userGroupMemberId", "VEC_GUARDED"),
                ("userGroupId", "VEC_GUARDED"),
                ("userId", "EX_JOHN_DOE"),
            ],
        );
        assert!(!entity.vector_status(ENTITY, "custom").embeds_text);
        assert!(write().unwrap_err().message().contains("outside this server"));
        assert_eq!(restricted.0.load(std::sync::atomic::Ordering::Relaxed), 1);
        member.delete(&entity).unwrap();
        group.delete(&entity).unwrap();
        assert!(entity.vector_status(ENTITY, "custom").embeds_text);

        // What is refused: a vector of another length, and setting the field the framework fills.
        let wrong = entity.set_vector(
            ENTITY,
            &[("noteId".to_string(), Value::string("OAK"))],
            "custom",
            &VectorInput::Vector(vec![1.0, 0.0]),
        );
        assert!(wrong.is_err(), "a vector of another length is refused");
        let by_hand = entity.set_vector(
            ENTITY,
            &[("noteId".to_string(), Value::string("OAK"))],
            "embedding",
            &VectorInput::Text("anything".to_string()),
        );
        let message = by_hand.expect_err("the framework fills this field").to_string();
        assert!(message.contains("embed-from"), "{message}");
        // A field that is not a vector field says so.
        let unknown = entity
            .find(ENTITY)
            .unwrap()
            .nearest(NearestQuery {
                field: "title".to_string(),
                input: NearestInput::Text("walnut".to_string()),
                limit: None,
                min_score: None,
            })
            .nearest_list();
        let message = unknown.expect_err("title is not a vector field").to_string();
        assert!(message.contains("no vector field title"), "{message}");
    }

    {
        let factory = gate.server.factory();
        let ec = factory.new_context();
        let _entered = ec.enter();
        moqui_core::user::session::set_user("vec_tester", "vec_tester");
        let entity = factory.entity().unwrap();
        let hits = near(&entity, "copper kettle").0;
        assert!(
            !hits.is_empty() && hits.iter().all(|id| matches!(id.as_str(), "OAK" | "WALNUT")),
            "{hits:?}"
        );
        let clear = |name: &str, id: &str| {
            entity
                .set_vector(
                    name,
                    &[("noteId".into(), Value::string(id))],
                    "custom",
                    &VectorInput::Clear,
                )
                .unwrap()
        };
        assert!(!clear(ENTITY, "STEEL"));
        assert!(!clear("VecNote", "STEEL"));
        assert!(clear("VecNote", "WALNUT"));
    }

    // The profile's dimensions change in the conf: after a restart the column has the new type, every row waits
    // again, and the job fills them under the new size.
    let conf_path = gate.runtime.join("conf/MoquiDevConf.xml");
    let conf = std::fs::read_to_string(&conf_path).unwrap();
    assert!(
        conf.contains(r#"dimensions="64""#),
        "the test's profile is in the runtime conf"
    );
    // An incompatible application field stays intact and unavailable until migrated or reverted.
    std::fs::write(&conf_path, conf.replace(r#"dimensions="8""#, r#"dimensions="16""#)).unwrap();
    let gate = gate.restart();
    {
        let factory = gate.server.factory();
        let ec = factory.new_context();
        let _entered = ec.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let _setup = ec.disable_authz();
        let entity = factory.entity().unwrap();
        let status = field_entry("custom");
        assert_eq!(to_plain_string(&status["available"]), "false");
        assert!(to_plain_string(&status["reason"]).contains("migration"), "{status:?}");
        assert!(entity
            .set_vector(
                ENTITY,
                &[("noteId".into(), Value::string("OAK"))],
                "custom",
                &VectorInput::Clear
            )
            .is_err());
        assert!(entity
            .find(ENTITY)
            .unwrap()
            .nearest(NearestQuery {
                field: "custom".into(),
                input: NearestInput::Text("oak".into()),
                limit: None,
                min_score: None
            })
            .nearest_list()
            .is_err());
        assert!(entity
            .find(ENTITY)
            .unwrap()
            .eq("noteId", Value::string("OAK"))
            .one()
            .unwrap()
            .is_some());
    }
    std::fs::write(&conf_path, conf.replace(r#"dimensions="64""#, r#"dimensions="32""#)).unwrap();
    let gate = gate.restart();
    let factory = gate.server.factory();
    let ec = factory.new_context();
    let _entered = ec.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let _setup = ec.disable_authz();
    let entity = factory.entity().unwrap();
    let resized = field_entry("embedding");
    assert_eq!(
        to_plain_string(resized.get("available").unwrap()),
        "true",
        "{resized:?}"
    );
    assert_eq!(number(&resized, "dimensions"), 32, "{resized:?}");
    assert_eq!(number(&resized, "pending"), 5, "{resized:?}");
    assert!(
        near(&entity, "walnut table").0.is_empty(),
        "no row has a vector of the new size yet"
    );
    let refilled = embed();
    assert_eq!(number(&refilled, "embedded"), 4, "{refilled:?}");
    assert_eq!(number(&result(&refilled), "empty"), 1, "{refilled:?}");
    assert_eq!(number(&refilled, "pending"), 0, "{refilled:?}");
    assert_eq!(near(&entity, "walnut table").0[0], "WALNUT");
    // The other profile did not change, so the application's vectors are as they were.
    let kept = call(
        "vectest.VecServices.find#NearCustom",
        &[("vector", floats(&[0.6, 0.8, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]))],
    );
    assert_eq!(texts(&kept, "idList")[0], "OAK", "{kept:?}");
}
