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

//! `java-copy` and `java-copy-late` over the framework's entities (the test facade has no Mantle): the Java source is
//! Java's whole schema, empty but for the rows each test gives.

use std::{cell::RefCell, collections::BTreeSet, path::PathBuf, rc::Rc};

use moqui_core::entity::crypto::{self, CryptConfig};

use super::schema_tests::java_schema;
use super::*;

fn crypt() -> CryptConfig {
    CryptConfig {
        pass: "isolated-snapshot-test".into(),
        salt: "20201202".into(),
        iterations: 10,
        algorithm: "PBEWithHmacSHA256AndAES_128".into(),
    }
}

/// Java's schema with `rows` (`column=value ...`, in key order) in the tables named.
fn source(rows: &[(&str, Vec<ValueMap>)]) -> MemorySource {
    MemorySource::new(
        java_schema()
            .into_iter()
            .map(|t| {
                let given = rows.iter().find(|(name, _)| *name == t.name);
                (t, given.map_or_else(Vec::new, |(_, rows)| rows.clone()))
            })
            .collect(),
    )
}

/// Rows of a table of Java's schema.
fn rows(table: &str, texts: &[&str]) -> (&'static str, Vec<ValueMap>) {
    let t = java_schema().into_iter().find(|t| t.name == table).unwrap();
    let name: &'static str = Box::leak(table.to_string().into_boxed_str());
    (name, texts.iter().map(|text| named(&t, text)).collect())
}

/// A target as the writer is: a links pass fills only the empty fields of a row it holds, and refuses one it does not.
#[derive(Default)]
struct Filled {
    rows: BTreeMap<(String, String), ValueMap>,
}

impl Filled {
    fn row(&self, entity: &str, key: &str) -> Option<&ValueMap> {
        let key = encode(&[Value::string(key)]).unwrap();
        self.rows.get(&(entity.to_string(), key))
    }
}

impl Target for Filled {
    fn write(&mut self, mapping: &Mapping, rows: &[Write]) -> Result<(), Error> {
        for write in rows {
            let key = (mapping.entity.clone(), encode(&write.key)?);
            if mapping.role == copy::LINKS {
                let row = self
                    .rows
                    .get_mut(&key)
                    .ok_or_else(|| Error::new("Original row missing"))?;
                for (name, value) in &write.row {
                    if row.get(name).is_none_or(Value::is_null) {
                        row.insert(name.clone(), value.clone());
                    }
                }
                continue;
            }
            if let Some(old) = self.rows.get(&key) {
                assert!(write.replay);
                assert_eq!(old, &write.row);
            }
            self.rows.insert(key, write.row.clone());
        }
        Ok(())
    }
}

fn copy_set(installed: &dyn Installed, crypt: Option<CryptConfig>) -> (Set, impl Mapper + '_) {
    let facade = Box::leak(Box::new(moqui_core::testing::open()));
    frozen("java-copy", "copy", copy::early(facade, installed, crypt))
}

#[test]
fn a_row_keeps_its_java_key_and_an_installed_one_is_taken_reviewed_or_kept_by_the_seed() {
    let installed = Held(vec![
        (
            "moqui.basic.Enumeration",
            named(
                &shared::table("t", "enumId", "enumTypeId description"),
                "enumId=E_SAME enumTypeId=T description=Same",
            ),
        ),
        (
            "moqui.basic.Enumeration",
            named(
                &shared::table("t", "enumId", "enumTypeId description"),
                "enumId=E_SEED enumTypeId=T description=MR",
            ),
        ),
        (
            "moqui.basic.StatusFlow",
            named(&shared::table("t", "statusFlowId", ""), "statusFlowId=Default"),
        ),
        (
            "moqui.security.UserAccount",
            named(
                &shared::table("t", "userId", "username disabled"),
                "userId=_NA_ username=_NA_ disabled=Y",
            ),
        ),
    ]);
    let (set, mut mapper) = copy_set(&installed, None);
    let mut src = source(&[
        rows(
            "enumeration",
            &[
                "enum_id=E_NEW enum_type_id=T description=New sequence_num=3 last_updated_stamp=7000",
                "enum_id=E_SAME enum_type_id=T description=Same",
                "enum_id=E_SEED enum_type_id=T description=Java",
            ],
        ),
        // the child sorts first: its parent is filled by the links pass, once both are in
        rows(
            "status_type",
            &[
                "status_type_id=A_CHILD parent_type_id=B_PARENT description=Child",
                "status_type_id=B_PARENT description=Parent",
            ],
        ),
        rows(
            "status_flow_transition",
            &[
                "status_flow_id=Default status_id=S1 to_status_id=S2",
                "status_flow_id=JavaFlow status_id=S1 to_status_id=S2",
            ],
        ),
        rows("user_account", &["user_id=_NA_ username=_NA_ disabled=N"]),
    ]);
    let file = File::new();
    let mut j = file.open(&set, "copy", true);
    let mut target = Filled::default();
    run(&set, &mut src, &mut j, &mut mapper, &mut target, 2, |_| Ok(())).unwrap();
    let new = target.row("moqui.basic.Enumeration", "E_NEW").unwrap();
    assert_eq!(new["description"].as_str(), Some("New"));
    assert_eq!(new["sequenceNum"], Value::Decimal(3.into()));
    // the source's stamp is the row's
    assert!(matches!(new["lastUpdatedStamp"], Value::Timestamp(_)));
    assert_eq!(reason(&j, "enumeration", &["E_SAME"]), "written");
    assert!(target.row("moqui.basic.Enumeration", "E_SAME").is_none());
    // MR's seed defines an enumeration: the installed one stays
    assert_eq!(reason(&j, "enumeration", &["E_SEED"]), "installed-seed-kept");
    let child = target.row("moqui.basic.StatusType", "A_CHILD").unwrap();
    assert_eq!(child["parentTypeId"].as_str(), Some("B_PARENT"));
    assert_eq!(reason(&j, "status_type_links", &["A_CHILD"]), "written");
    assert_eq!(reason(&j, "status_type_links", &["B_PARENT"]), "no-links");
    // a transition of the installed flow goes with the flow; one of Java's own flow is copied
    let flow = |id: &str| {
        let key = [id, "S1", "S2"].map(Value::string);
        let sql = "SELECT coalesce(reason,state) FROM outcome WHERE mapping='status_flow_transition' AND source_key=?";
        j.conn
            .query_row(sql, [encode(&key).unwrap()], |r| r.get::<_, String>(0))
            .unwrap()
    };
    assert_eq!(flow("Default"), "seed-parent-kept");
    assert_eq!(flow("JavaFlow"), "written");
    // an account is the site's: one that differs from the installed is for review
    assert_eq!(reason(&j, "user_account", &["_NA_"]), "installed-row-differs");
    let remarks = mapper.remarks().join("\n");
    assert!(remarks.contains("enumeration: 1 rows installed-seed-kept"), "{remarks}");
}

#[test]
fn passwords_stay_only_where_mrs_login_verifies_them_and_each_account_gets_its_own_username_form() {
    let installed = Held(vec![(
        "moqui.security.UserAccount",
        named(
            &shared::table("t", "userId", "username"),
            "userId=OPERATOR username=Operator",
        ),
    )]);
    let (set, mut mapper) = copy_set(&installed, None);
    let mut src = source(&[rows(
        "user_account",
        &[
            "user_id=U1 username=Joe current_password=abc password_hash_type=SHA-256",
            "user_id=U2 username=joe current_password=def password_salt=s password_hash_type=SHA-512 reset_password=r reset_password_set_date=5",
            "user_id=U3 username=Bea current_password=$argon2id$v=19$m=65536 password_hash_type=argon2",
            // the test facade has the framework's account alone: Mantle's party is a field it does not have
            "user_id=U4 username=Ned party_id=P1",
            "user_id=U5 username=operator",
        ],
    )]);
    let file = File::new();
    let mut j = file.open(&set, "accounts", true);
    let mut target = Filled::default();
    run(&set, &mut src, &mut j, &mut mapper, &mut target, 8, |_| Ok(())).unwrap();
    let account = |id: &str| target.row("moqui.security.UserAccount", id).unwrap().clone();
    let u1 = account("U1");
    assert_eq!(u1["currentPassword"].as_str(), Some("abc"));
    // Joe and joe have one form: neither keeps it
    assert!(u1.get("canonicalUsername").is_none());
    let u2 = account("U2");
    for name in [
        "currentPassword",
        "passwordSalt",
        "passwordHashType",
        "resetPassword",
        "resetPasswordSetDate",
    ] {
        assert!(u2[name].is_null(), "{name}");
    }
    assert_eq!(account("U3")["canonicalUsername"].as_str(), Some("bea"));
    assert_eq!(account("U3")["passwordHashType"].as_str(), Some("argon2"));
    assert_eq!(reason(&j, "user_account", &["U4"]), "field-not-in-target");
    // the target's own account has the form already
    assert!(account("U5").get("canonicalUsername").is_none());
    let remarks = mapper.remarks().join("\n");
    for told in [
        "1 passwords of hash type 'SHA-512' left out",
        "1 reset passwords left out",
        "3 accounts share a username's canonical form",
        "user_account.party_id",
    ] {
        assert!(remarks.contains(told), "{told}: {remarks}");
    }
}

#[test]
fn a_secret_opens_with_javas_key_and_running_state_is_left_empty() {
    let java = crypto::encrypt("me@example.invalid", &crypt()).unwrap();
    let factors = |t: &Table| {
        let mut good = named(t, "factor_id=F1 user_id=U1 factor_type_enum_id=UafEmail");
        good.insert("factor_option".into(), Value::string(&java));
        let bad = named(t, "factor_id=F2 user_id=U1 factor_option=undeciphered");
        let none = named(t, "factor_id=F3 user_id=U1");
        vec![good, bad, none]
    };
    let schema = java_schema();
    let t = schema.iter().find(|t| t.name == "user_authc_factor").unwrap();
    let given = [
        ("user_authc_factor", factors(t)),
        rows(
            "service_job_run_lock",
            &["job_name=J1 job_run_id=R1 last_run_time=7000"],
        ),
        // a search vector is derived: never copied, never in the way
        ("enumeration", Vec::new()),
    ];
    let (set, mut mapper) = copy_set(&NOTHING, Some(crypt()));
    let file = File::new();
    let mut j = file.open(&set, "keyed", true);
    let mut target = Filled::default();
    run(&set, &mut source(&given), &mut j, &mut mapper, &mut target, 8, |_| {
        Ok(())
    })
    .unwrap();
    let factor = target.row("moqui.security.UserAuthcFactor", "F1").unwrap();
    // the plain value, which the target seals as it writes
    assert_eq!(factor["factorOption"].as_str(), Some("me@example.invalid"));
    assert_eq!(reason(&j, "user_authc_factor", &["F2"]), "source-decryption");
    assert_eq!(reason(&j, "user_authc_factor", &["F3"]), "written");
    let lock = target.row("moqui.service.job.ServiceJobRunLock", "J1").unwrap();
    assert!(lock["jobRunId"].is_null());
    assert_eq!(lock["lastRunTime"].as_str(), Some("7000"));
    assert!(mapper
        .remarks()
        .join("\n")
        .contains("service_job_run_lock.job_run_id: 1 values left empty"));
    // without the source's key the secret waits for it
    let (set, mut mapper) = copy_set(&NOTHING, None);
    let file = File::new();
    let mut j = file.open(&set, "keyless", true);
    run(
        &set,
        &mut source(&given),
        &mut j,
        &mut mapper,
        &mut Filled::default(),
        8,
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(reason(&j, "user_authc_factor", &["F1"]), "source-key-missing");
    assert_eq!(reason(&j, "user_authc_factor", &["F3"]), "written");
}

#[test]
fn a_column_with_no_field_fails_its_row_unless_it_is_a_search_vector_or_empty() {
    let mut schema = java_schema();
    let t = schema.iter_mut().find(|t| t.name == "enumeration").unwrap();
    t.columns.push("description_tsv".into());
    t.columns.push("site_code".into());
    let t = t.clone();
    let data = vec![
        named(&t, "enum_id=E1 description=One description_tsv='one':1"),
        named(&t, "enum_id=E2 description=Two site_code=X"),
    ];
    let mut src = MemorySource::new(
        schema
            .into_iter()
            .map(|table| {
                let given = if table.name == "enumeration" {
                    data.clone()
                } else {
                    Vec::new()
                };
                (table, given)
            })
            .collect(),
    );
    let (set, mut mapper) = copy_set(&NOTHING, None);
    let file = File::new();
    let mut j = file.open(&set, "extended", true);
    let mut target = Filled::default();
    run(&set, &mut src, &mut j, &mut mapper, &mut target, 8, |_| Ok(())).unwrap();
    let one = target.row("moqui.basic.Enumeration", "E1").unwrap();
    assert!(!one.contains_key("descriptionTsv") && !one.contains_key("siteCode"));
    assert_eq!(reason(&j, "enumeration", &["E2"]), "field-not-in-target");
    assert!(mapper.remarks().join("\n").contains("enumeration.site_code"));
}

#[test]
fn a_resumed_page_is_written_again_as_it_was_and_not_taken_as_installed() {
    let mut src = source(&[rows(
        "enumeration",
        &[
            "enum_id=E1 enum_type_id=T",
            "enum_id=E2 enum_type_id=T",
            "enum_id=E3 enum_type_id=T",
        ],
    )]);
    let (set, mut mapper) = copy_set(&NOTHING, None);
    let file = File::new();
    let mut j = file.open(&set, "resumed", true);
    let mut target = Filled::default();
    assert!(run(&set, &mut src, &mut j, &mut mapper, &mut target, 1, interrupt).is_err());
    // the target holds the first row now, as an installed one is held (here unlike the source's, as a seed of the same
    // key would be): the resume writes it again, which the writer compares, and never takes it as the seed's
    let held = Held(vec![(
        "moqui.basic.Enumeration",
        named(
            &shared::table("t", "enumId", "enumTypeId"),
            "enumId=E1 enumTypeId=Other",
        ),
    )]);
    let (_, mut mapper) = copy_set(&held, None);
    run(&set, &mut src, &mut j, &mut mapper, &mut target, 1, |_| Ok(())).unwrap();
    for id in ["E1", "E2", "E3"] {
        assert_eq!(reason(&j, "enumeration", &[id]), "written");
        assert!(target.row("moqui.basic.Enumeration", id).is_some());
    }
}

/// A second target shares the first's key map (`etl_key_map` holds a row's key whatever the target), and its seed is
/// its own: a row the first took as installed is looked up on the second too, never written over its seed.
#[test]
fn a_second_target_looks_its_own_seed_up_though_the_key_map_has_the_row() {
    let installed = Held(vec![
        (
            "moqui.basic.Enumeration",
            named(
                &shared::table("t", "enumId", "enumTypeId"),
                "enumId=E_SAME enumTypeId=T",
            ),
        ),
        (
            "moqui.basic.Enumeration",
            named(
                &shared::table("t", "enumId", "enumTypeId"),
                "enumId=E_SEED enumTypeId=MR",
            ),
        ),
    ]);
    let given = || {
        source(&[rows(
            "enumeration",
            &[
                "enum_id=E_NEW enum_type_id=T",
                "enum_id=E_SAME enum_type_id=T",
                "enum_id=E_SEED enum_type_id=T",
            ],
        )])
    };
    let file = File::new();
    for (target, create) in [("first", true), ("second", false)] {
        let (set, mut mapper) = copy_set(&installed, None);
        let mut j = file.open(&set, target, create);
        let mut written = Filled::default();
        run(&set, &mut given(), &mut j, &mut mapper, &mut written, 2, |_| Ok(())).unwrap();
        assert_eq!(reason(&j, "enumeration", &["E_SAME"]), "written", "{target}");
        assert_eq!(
            reason(&j, "enumeration", &["E_SEED"]),
            "installed-seed-kept",
            "{target}"
        );
        // taken as the installed row: nothing written over the seed
        assert!(written.row("moqui.basic.Enumeration", "E_SAME").is_none(), "{target}");
        assert!(written.row("moqui.basic.Enumeration", "E_NEW").is_some(), "{target}");
    }
}

/// A list of the tests' own, over the framework's entities.
static OWN: [copy::Copied; 4] = [
    copy::Copied {
        seed: copy::Seed::Kept,
        later: "parent_type_id",
        ..copy::c("status_type", "moqui.basic.StatusType", "status_type_id")
    },
    // a description Java never encrypted, which the target keeps plain
    copy::Copied {
        secret: "description",
        ..copy::c("enumeration", "moqui.basic.Enumeration", "enum_id")
    },
    // reviewed under another key than MR's
    copy::c("status_item", "moqui.basic.StatusItem", "status_id status_type_id"),
    // an entity the target does not have
    copy::c("product", "mantle.product.Product", "product_id"),
];

#[test]
fn a_later_pass_fills_only_what_the_first_copy_wrote_by_its_journal() {
    let facade = moqui_core::testing::open();
    let folder = Folder::new();
    let mut schema = java_schema();
    let t = schema.iter_mut().find(|t| t.name == "status_type").unwrap();
    t.columns.push("site_code".into());
    let t = t.clone();
    let data: Vec<ValueMap> = [
        "status_type_id=A parent_type_id=P",
        "status_type_id=B parent_type_id=P",
        "status_type_id=C parent_type_id=P site_code=X",
        "status_type_id=E",
    ]
    .iter()
    .map(|text| named(&t, text))
    .collect();
    // D sorts between C and E
    let given = |extra: Option<ValueMap>| {
        let mut data = data.clone();
        data.extend(extra);
        data.sort_by(|a, b| a["status_type_id"].as_str().cmp(&b["status_type_id"].as_str()));
        MemorySource::new(
            schema
                .iter()
                .map(|table| {
                    let rows = if table.name == "status_type" {
                        data.clone()
                    } else {
                        Vec::new()
                    };
                    (table.clone(), rows)
                })
                .collect(),
        )
    };
    // java-copy: A is written, B is MR's (kept), C fails, E has nothing to fill; D is not in its source
    let installed = Held(vec![(
        "moqui.basic.StatusType",
        named(
            &shared::table("t", "statusTypeId", "description"),
            "statusTypeId=B description=MR",
        ),
    )]);
    let first = Set {
        snapshot: "frozen".into(),
        revision: "java-copy-2".into(),
        mappings: vec![copy::mappings(&OWN[..1]).remove(0)],
    };
    let mut j = Journal::open(&folder.0.join("java-copy.db"), &first, "copy", "fixture", true).unwrap();
    let mut target = Filled::default();
    let mut mapper = copy::mapper(&facade, &installed, None, None, &OWN[..1]);
    run(
        &first,
        &mut given(None),
        &mut j,
        &mut mapper,
        &mut target,
        8,
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(reason(&j, "status_type", &["A"]), "written");
    // the reference the pass fills is given empty, never left out: a field left out takes its default (Party's
    // ownerPartyId is _NA_), which the pass would find in the way, while one given empty stays empty
    let first_write = target.row("moqui.basic.StatusType", "A").unwrap();
    assert!(first_write.get("parentTypeId").is_some_and(Value::is_null));
    assert_eq!(reason(&j, "status_type", &["B"]), "installed-seed-kept");
    assert_eq!(reason(&j, "status_type", &["C"]), "field-not-in-target");
    drop(j);
    // java-copy-late, its own journal beside java-copy's
    let pass = copy::pass(&OWN[0], "later", OWN[0].later);
    assert_eq!(pass.role, copy::LINKS);
    assert_eq!(pass.table.columns, ["status_type_id", "parent_type_id"]);
    let late = Set {
        snapshot: "frozen".into(),
        revision: "java-copy-late-2".into(),
        mappings: vec![pass],
    };
    let d = named(&t, "status_type_id=D parent_type_id=P");
    let mut j = Journal::open(&folder.0.join("java-copy-late.db"), &late, "copy", "fixture", true).unwrap();
    let mut mapper = copy::mapper(&facade, &NOTHING, None, Some(&folder.0), &OWN[..1]);
    // the first copy refused C: no part of it is written here, and the target never sees a second failure
    target.rows.insert(
        (
            "moqui.basic.StatusType".to_string(),
            encode(&[Value::string("C")]).unwrap(),
        ),
        ValueMap::default(),
    );
    run(&late, &mut given(Some(d)), &mut j, &mut mapper, &mut target, 8, |_| {
        Ok(())
    })
    .unwrap();
    assert_eq!(
        target.row("moqui.basic.StatusType", "A").unwrap()["parentTypeId"].as_str(),
        Some("P")
    );
    assert_eq!(reason(&j, "status_type_later", &["B"]), "row-not-copied");
    assert!(target.row("moqui.basic.StatusType", "C").unwrap().is_empty());
    assert!(reason(&j, "status_type_later", &["C"]).starts_with(r#"["status_type""#));
    assert!(reason(&j, "status_type_later", &["D"]).starts_with(r#"["status_type""#));
    assert_eq!(reason(&j, "status_type_later", &["E"]), "no-links");
    // with no journal of java-copy beside it, the pass does not start
    let empty = Folder::new();
    let mut j = Journal::open(&empty.0.join("late.db"), &late, "copy", "fixture", true).unwrap();
    let mut mapper = copy::mapper(&facade, &NOTHING, None, Some(&empty.0), &OWN[..1]);
    let refused = run(
        &late,
        &mut given(None),
        &mut j,
        &mut mapper,
        &mut Filled::default(),
        8,
        |_| Ok(()),
    );
    assert!(refused.unwrap_err().to_string().contains("--key-maps"));
}

/// Java has no such table: a target entity with a calendar day, which none of the framework's copied ones has.
static DAY: [copy::Copied; 1] = [copy::c(
    "comms_schedule_rule",
    "moqui.call.CommsScheduleRule",
    "comms_schedule_id rule_seq_id",
)];

#[test]
fn a_time_java_kept_for_a_calendar_day_is_the_day_it_was_in_the_source_zone() {
    let facade = moqui_core::testing::open();
    // the start of the last day of 2026 where the company is, on each side of UTC
    for (zone, at) in [
        ("Pacific/Auckland", "2026-12-30T11:00:00Z"),
        ("America/Los_Angeles", "2026-12-31T08:00:00Z"),
    ] {
        let table = shared::table(
            "comms_schedule_rule",
            "comms_schedule_id rule_seq_id",
            "on_day thru_day",
        );
        let mut row = named(&table, "comms_schedule_id=S rule_seq_id=01");
        row.insert("on_day".into(), Value::Timestamp(at.parse().unwrap()));
        row.insert("thru_day".into(), Value::Null);
        let set = Set {
            snapshot: "frozen".into(),
            revision: "java-copy-own".into(),
            mappings: copy::mappings(&DAY),
        };
        let mut mapper = copy::mapper(&facade, &NOTHING, None, None, &DAY);
        let file = File::new();
        let mut j = file.open(&set, "own", true);
        let mut target = Filled::default();
        let mut source = MemorySource::new(vec![(table, vec![row])]).in_zone(zone);
        run(&set, &mut source, &mut j, &mut mapper, &mut target, 8, |_| Ok(())).unwrap();
        let written = target.rows.values().next().unwrap();
        assert_eq!(written["onDay"], Value::Date(jiff::civil::date(2026, 12, 31)), "{zone}");
        assert!(written["thruDay"].is_null());
    }
}

#[test]
fn a_secret_the_target_keeps_plain_a_changed_key_and_a_missing_entity_each_fail_their_rows() {
    let facade = moqui_core::testing::open();
    let set = Set {
        snapshot: "frozen".into(),
        revision: "java-copy-own".into(),
        mappings: copy::mappings(&OWN[1..]),
    };
    // a source whose status item has the key the list was reviewed with, which MR's is not
    let mut schema = java_schema();
    let item = schema.iter_mut().find(|t| t.name == "status_item").unwrap();
    item.key = vec!["status_id".into(), "status_type_id".into()];
    let given = [
        rows("enumeration", &["enum_id=E1 description=Plain", "enum_id=E2"]),
        ("status_item", vec![named(item, "status_id=S1 status_type_id=T")]),
        rows("product", &["product_id=P1"]),
    ];
    let mut src = MemorySource::new(
        schema
            .into_iter()
            .map(|t| {
                let rows = given
                    .iter()
                    .find(|(name, _)| *name == t.name)
                    .map_or_else(Vec::new, |(_, r)| r.clone());
                (t, rows)
            })
            .collect(),
    );
    let mut mapper = copy::mapper(&facade, &NOTHING, Some(crypt()), None, &OWN[1..]);
    let file = File::new();
    let mut j = file.open(&set, "own", true);
    run(&set, &mut src, &mut j, &mut mapper, &mut Filled::default(), 8, |_| {
        Ok(())
    })
    .unwrap();
    assert_eq!(reason(&j, "enumeration", &["E1"]), "secret-not-sealed");
    assert_eq!(reason(&j, "enumeration", &["E2"]), "written");
    assert_eq!(reason(&j, "status_item", &["S1", "T"]), "target-key-changed");
    assert_eq!(reason(&j, "product", &["P1"]), "target-entity-missing");
    let remarks = mapper.remarks().join("\n");
    assert!(
        remarks.contains("status_item: every row target-key-changed"),
        "{remarks}"
    );
    assert!(
        remarks.contains("product: every row target-entity-missing"),
        "{remarks}"
    );
}

/// The list as reviewed: each table is Java's with its key, the columns it names are Java's, the passes run where the
/// rows they fill are, and dispositions.py marks each table `copy` of its set.
#[test]
fn the_copy_list_is_of_javas_tables_and_keys_and_agrees_with_the_inventory_rule() {
    let schema = java_schema();
    let mut seen = BTreeSet::new();
    for (set, list) in [
        ("java-copy", &copy::tables::EARLY[..]),
        ("java-copy-late", &copy::tables::LATE[..]),
    ] {
        for t in list {
            assert!(seen.insert(t.table), "{} is listed twice", t.table);
            let java = schema
                .iter()
                .find(|j| j.name == t.table)
                .unwrap_or_else(|| panic!("{}", t.table));
            assert_eq!(java.key.join(" "), t.key, "{}", t.table);
            let parent = t.parent.split_whitespace().skip(1);
            for column in [t.links, t.later, t.secret, t.dropped, t.cleared]
                .iter()
                .flat_map(|list| list.split_whitespace())
                .chain(parent)
            {
                assert!(java.columns.iter().any(|c| c == column), "{}.{column}", t.table);
            }
            // a type MR's seed defines names nothing of the later sets
            assert!(!(t.seed == copy::Seed::Kept && !t.later.is_empty()), "{}", t.table);
            assert!(set == "java-copy" || t.later.is_empty(), "{}", t.table);
            let rule = format!("\"{}\": \"{set}\",", t.table);
            assert!(DISPOSITIONS.contains(&rule), "dispositions.py COPY has no {rule}");
        }
    }
    let listed = DISPOSITIONS
        .lines()
        .filter(|line| line.contains("\": \"java-copy"))
        .count();
    assert_eq!(listed, seen.len());
}

const DISPOSITIONS: &str = include_str!("../../../../../scripts/data-model/dispositions.py");

/// A target that is its own installed check, as the import's is: a row a set wrote is in the target for the rows after it.
#[derive(Clone, Default)]
struct Live(Rc<RefCell<BTreeMap<(String, String), ValueMap>>>);

impl Live {
    fn seed(&self, entity: &str, key: &str, text: &str) {
        let fields: Vec<&str> = text
            .split_whitespace()
            .map(|part| part.split_once('=').unwrap().0)
            .collect();
        let row = named(&shared::table("t", "", &fields.join(" ")), text);
        let id = encode(&[Value::string(key)]).unwrap();
        self.0.borrow_mut().insert((entity.to_string(), id), row);
    }
}

impl Installed for Live {
    fn rows(
        &self,
        entity: &str,
        fields: &[String],
        by: Option<(&str, &Value)>,
        visit: &mut dyn FnMut(ValueMap) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let rows: Vec<ValueMap> = self
            .0
            .borrow()
            .iter()
            .filter(|((name, _), row)| {
                name == entity && by.is_none_or(|(field, wanted)| row.get(field).unwrap_or(&Value::Null) == wanted)
            })
            .map(|(_, row)| row.clone())
            .collect();
        for row in rows {
            visit(
                fields
                    .iter()
                    .map(|f| (f.clone(), row.get(f).cloned().unwrap_or(Value::Null)))
                    .collect(),
            )?;
        }
        Ok(())
    }
}

impl Target for Live {
    fn write(&mut self, mapping: &Mapping, rows: &[Write]) -> Result<(), Error> {
        let mut held = self.0.borrow_mut();
        for write in rows {
            let key = (mapping.entity.clone(), encode(&write.key)?);
            if mapping.role == copy::LINKS {
                let row = held.get_mut(&key).ok_or_else(|| Error::new("Original row missing"))?;
                for (name, value) in &write.row {
                    if row.get(name).is_none_or(Value::is_null) {
                        row.insert(name.clone(), value.clone());
                    }
                }
            } else {
                held.insert(key, write.row.clone());
            }
        }
        Ok(())
    }
}

/// A detail row goes with its parent only where the parent is MR's seed, which the journal says: a parent of Java's own
/// that this set wrote is in the target as well, and its details are copied.
#[test]
fn a_detail_row_goes_with_a_seed_parent_and_is_copied_with_one_of_javas_own_even_in_the_live_target() {
    let live = Live::default();
    live.seed(
        "moqui.basic.StatusFlow",
        "Default",
        "statusFlowId=Default description=MR",
    );
    live.seed("moqui.basic.StatusFlow", "Same", "statusFlowId=Same");
    live.seed("moqui.service.job.ServiceJob", "J", "jobName=J serviceName=svc");
    let (set, mut mapper) = copy_set(&live, None);
    let mut src = source(&[
        rows(
            "status_flow",
            &[
                "status_flow_id=Default description=Java",
                "status_flow_id=JavaFlow",
                "status_flow_id=Same",
            ],
        ),
        rows(
            "status_flow_transition",
            &[
                "status_flow_id=Default status_id=S1 to_status_id=S2",
                "status_flow_id=JavaFlow status_id=S1 to_status_id=S2",
                "status_flow_id=Orphan status_id=S1 to_status_id=S2",
                "status_flow_id=Same status_id=S1 to_status_id=S2",
            ],
        ),
        // a site's row under a seed job is the site's: compared by its key alone
        rows("service_job_user", &["job_name=J user_id=U1 receive_notifications=Y"]),
    ]);
    let file = File::new();
    let mut j = file.open(&set, "live", true);
    let mut target = live.clone();
    run(&set, &mut src, &mut j, &mut mapper, &mut target, 2, |_| Ok(())).unwrap();
    assert_eq!(reason(&j, "status_flow", &["Default"]), "installed-seed-kept");
    assert_eq!(reason(&j, "status_flow", &["JavaFlow"]), "written");
    assert_eq!(reason(&j, "status_flow", &["Same"]), "written");
    let flow = |id: &str| {
        let key = [id, "S1", "S2"].map(Value::string);
        let sql = "SELECT coalesce(reason,state) FROM outcome WHERE mapping='status_flow_transition' AND source_key=?";
        j.conn
            .query_row(sql, [encode(&key).unwrap()], |r| r.get::<_, String>(0))
            .unwrap()
    };
    assert_eq!(flow("Default"), "seed-parent-kept");
    // the flow this set wrote is in the target now, and still Java's own
    assert_eq!(flow("JavaFlow"), "written");
    // one the target installed as Java has it is the seed's
    assert_eq!(flow("Same"), "seed-parent-kept");
    // a flow in neither: the target's foreign key decides
    assert_eq!(flow("Orphan"), "written");
    assert_eq!(reason(&j, "service_job_user", &["J", "U1"]), "written");
}

/// Site data that names a seed type or group is the site's, compared by its key: the parent rule is for the seed's own
/// detail tables alone.
#[test]
fn the_seed_keeps_only_its_own_detail_tables_and_not_site_data_under_a_seed_type() {
    for name in [
        "gl_account_type_default",
        "facility_location_type",
        "payment_method_file_type",
        "system_message_enum_map",
        "service_job_user",
        "subscreens_item",
    ] {
        let t = copy::tables::EARLY
            .iter()
            .chain(&copy::tables::LATE)
            .find(|t| t.table == name)
            .unwrap();
        assert!(t.seed == copy::Seed::Review && t.parent.is_empty(), "{name}");
    }
    let kept = |entity: &str| {
        copy::tables::EARLY
            .iter()
            .any(|t| t.entity == entity && t.seed == copy::Seed::Kept)
    };
    for t in copy::tables::EARLY.iter().filter(|t| !t.parent.is_empty()) {
        let parent = t.parent.split_whitespace().next().unwrap();
        assert!(t.seed == copy::Seed::Kept && kept(parent), "{}", t.table);
        // the parent is named by the first parts of the detail row's key
        let named: Vec<_> = t.parent.split_whitespace().skip(1).collect();
        let key: Vec<_> = t.key.split_whitespace().collect();
        assert!(named.iter().all(|column| key.contains(column)), "{}", t.table);
    }
}

#[test]
fn a_seed_row_whose_safety_or_site_value_differs_is_for_review_and_never_kept_silently() {
    let held = |entity: &'static str, text: &str| {
        let fields: Vec<&str> = text
            .split_whitespace()
            .map(|part| part.split_once('=').unwrap().0)
            .collect();
        (entity, named(&shared::table("t", "", &fields.join(" ")), text))
    };
    let installed = Held(vec![
        held(
            "moqui.security.UserGroup",
            "userGroupId=ADMIN description=MR requireAuthcFactor=Y",
        ),
        held("moqui.security.UserGroup", "userGroupId=G2 description=MR"),
        held("moqui.security.UserGroup", "userGroupId=G3 description=MR"),
        held("moqui.service.job.ServiceJob", "jobName=J paused=N"),
        held("moqui.service.job.ServiceJob", "jobName=K paused=N cronExpression=mr"),
        held(
            "moqui.basic.email.EmailTemplate",
            "emailTemplateId=T fromAddress=mr@example.invalid",
        ),
    ]);
    let (set, mut mapper) = copy_set(&installed, None);
    let mut src = source(&[
        rows(
            "user_group",
            &[
                "user_group_id=ADMIN description=Java",
                "user_group_id=G2 description=Java",
                "user_group_id=G3 description=Java ip_allowed=10.0.0.*",
            ],
        ),
        rows(
            "service_job",
            &["job_name=J paused=Y", "job_name=K paused=N cron_expression=java"],
        ),
        rows(
            "email_template",
            &["email_template_id=T from_address=site@example.invalid"],
        ),
    ]);
    let file = File::new();
    let mut j = file.open(&set, "guarded", true);
    run(&set, &mut src, &mut j, &mut mapper, &mut Filled::default(), 8, |_| {
        Ok(())
    })
    .unwrap();
    // MR's ADMIN asks a second factor that Java's did not: the operator decides, either way
    assert_eq!(reason(&j, "user_group", &["ADMIN"]), "installed-row-differs");
    assert_eq!(reason(&j, "user_group", &["G2"]), "installed-seed-kept");
    assert_eq!(reason(&j, "user_group", &["G3"]), "installed-row-differs");
    assert_eq!(reason(&j, "service_job", &["J"]), "installed-row-differs");
    assert_eq!(reason(&j, "service_job", &["K"]), "installed-seed-kept");
    assert_eq!(reason(&j, "email_template", &["T"]), "installed-row-differs");
}

#[test]
fn a_password_of_no_type_has_the_one_javas_conf_gave_it() {
    let given = || source(&[rows("user_account", &["user_id=U1 username=ann current_password=abc"])]);
    let (set, mut mapper) = copy_set(&NOTHING, None);
    let file = File::new();
    let mut j = file.open(&set, "default", true);
    let mut target = Filled::default();
    run(&set, &mut given(), &mut j, &mut mapper, &mut target, 8, |_| Ok(())).unwrap();
    let account = target.row("moqui.security.UserAccount", "U1").unwrap();
    // Java's default conf's, written on the account: MR's conf is not taken for Java's
    assert_eq!(account["passwordHashType"].as_str(), Some("SHA-256"));
    assert_eq!(account["currentPassword"].as_str(), Some("abc"));
    // a source whose conf hashed with a type MR's login does not verify
    let (set, mut mapper) = copy_set(&NOTHING, None);
    let file = File::new();
    let mut j = file.open(&set, "configured", true);
    let mut target = Filled::default();
    let mut src = Converting::new(given(), Zones::default()).with_password_hash_type("SHA-512");
    run(&set, &mut src, &mut j, &mut mapper, &mut target, 8, |_| Ok(())).unwrap();
    let account = target.row("moqui.security.UserAccount", "U1").unwrap();
    assert!(account["currentPassword"].is_null() && account["passwordHashType"].is_null());
    assert!(mapper.remarks().join("\n").contains("hash type 'SHA-512' left out"));
}

#[test]
fn a_card_security_code_is_never_kept_and_an_unknown_artifact_group_is_for_review() {
    let card = copy::tables::EARLY.iter().find(|t| t.table == "credit_card").unwrap();
    assert!(card.cleared.split_whitespace().any(|c| c == "card_security_code"));
    assert!(!card.secret.split_whitespace().any(|c| c == "card_security_code"));
    let installed = Held(vec![(
        "moqui.security.ArtifactGroup",
        named(&shared::table("t", "artifactGroupId", ""), "artifactGroupId=MR_GROUP"),
    )]);
    let (set, mut mapper) = copy_set(&installed, None);
    let mut src = source(&[rows(
        "entity_sync_artifact",
        &[
            "entity_sync_id=S artifact_group_id=JAVA_ONLY",
            "entity_sync_id=S artifact_group_id=MR_GROUP",
        ],
    )]);
    let file = File::new();
    let mut j = file.open(&set, "sync", true);
    run(&set, &mut src, &mut j, &mut mapper, &mut Filled::default(), 8, |_| {
        Ok(())
    })
    .unwrap();
    assert_eq!(
        reason(&j, "entity_sync_artifact", &["S", "JAVA_ONLY"]),
        "artifact-group-for-review"
    );
    assert_eq!(reason(&j, "entity_sync_artifact", &["S", "MR_GROUP"]), "written");
    assert!(mapper
        .remarks()
        .join("\n")
        .contains("1 entity sync artifacts name an artifact group"));
}

/// MR's `LocalizedEntityField.pkValue` is 63 characters (its key fits a MySQL index): a Java row naming a longer record
/// key fails with its reason and is counted, and one of an id is copied.
#[test]
fn a_localized_field_of_a_record_key_past_mrs_width_is_reported_not_cut() {
    let installed = Held(Vec::new());
    let (set, mut mapper) = copy_set(&installed, None);
    let long = "K".repeat(64);
    let mut src = source(&[rows(
        "localized_entity_field",
        &[
            // in key order, as a source reads them
            "entity_name=moqui.basic.Enumeration field_name=description pk_value=GEOT_COUNTRY locale=fr localized=Pays",
            &format!(
                "entity_name=moqui.basic.Enumeration field_name=description pk_value={long} locale=fr localized=L"
            ),
        ],
    )]);
    let file = File::new();
    let mut j = file.open(&set, "localized", true);
    run(&set, &mut src, &mut j, &mut mapper, &mut Filled::default(), 8, |_| {
        Ok(())
    })
    .unwrap();
    let key = |pk: &str| ["moqui.basic.Enumeration", "description", pk, "fr"].map(String::from);
    let reason_of = |pk: &str| {
        let key = key(pk);
        reason(
            &j,
            "localized_entity_field",
            &key.iter().map(String::as_str).collect::<Vec<_>>(),
        )
    };
    assert_eq!(reason_of(&long), "pk-value-too-long");
    assert_eq!(reason_of("GEOT_COUNTRY"), "written");
    assert!(mapper
        .remarks()
        .join("\n")
        .contains("1 localized entity fields name a record key over 63 characters"));
}

/// The list against MR's entity definitions as they are now (with Mantle's when its checkout is beside the framework):
/// each table's entity has Java's key and a field for every Java column, and each foreign key of a copied row names a
/// row written before it, or is one its passes fill. Drift shows here, not in a run.
#[test]
fn every_copied_table_matches_mrs_entity_and_names_only_rows_written_before_it() {
    let mantle = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/addon/mr-mantle/entity");
    let with_mantle = mantle.is_dir();
    let facade = if with_mantle {
        moqui_core::testing::open_groups_with_components("logging", &[mantle])
    } else {
        eprintln!("no mr-mantle checkout: the framework's tables alone are checked");
        moqui_core::testing::open()
    };
    let schema = java_schema();
    // the tables the other sets write, all of them after java-copy
    let folder = Folder::new();
    let mut later_sets = BTreeSet::new();
    for def in SETS
        .iter()
        .filter(|d| !matches!(d.name, "java-proof" | "java-copy" | "java-copy-late"))
    {
        let mut source = MemorySource::new(schema.iter().map(|t| (t.clone(), Vec::new())).collect());
        let (set, _) = def
            .prepare(Inputs {
                snapshot: "frozen",
                target: &facade,
                source: &mut source,
                page_size: 8,
                crypt: None,
                owner_as_of: Some(7),
                content_index: None,
                key_maps: Some(&folder.0),
            })
            .unwrap();
        later_sets.extend(set.mappings.into_iter().map(|m| m.table.name));
    }
    let table_of = |entity: &str| {
        facade
            .with_entity(entity, |def, _, _| Ok(def.table_name.to_ascii_lowercase()))
            .ok()
    };
    let early: Vec<&str> = copy::tables::EARLY.iter().map(|t| t.table).collect();
    let late: Vec<&str> = copy::tables::LATE.iter().map(|t| t.table).collect();
    let mut checked = 0;
    let mut wrong = Vec::new();
    for (list, is_early) in [(&copy::tables::EARLY[..], true), (&copy::tables::LATE[..], false)] {
        for (at, t) in list.iter().enumerate() {
            let shape = facade.with_entity(t.entity, |def, _, _| {
                let column = |field: &str| {
                    def.fields
                        .iter()
                        .find(|f| f.name == field)
                        .map(|f| f.column_name.to_ascii_lowercase())
                };
                let keys: Vec<String> = def.pk_field_names().iter().filter_map(|f| column(f)).collect();
                let columns: Vec<String> = def.fields.iter().map(|f| f.column_name.to_ascii_lowercase()).collect();
                let fixed: Vec<String> = def
                    .fields
                    .iter()
                    .filter(|f| f.create_only)
                    .map(|f| f.column_name.to_ascii_lowercase())
                    .collect();
                let references: Vec<(String, Vec<String>)> = def
                    .relationships
                    .iter()
                    .filter(|r| r.relationship_type == "one" && !r.is_auto_reverse)
                    .map(|r| {
                        let fields = r.key_pairs.iter().filter_map(|(field, _)| column(field)).collect();
                        (r.related_entity_name.clone(), fields)
                    })
                    .collect();
                Ok((keys, columns, references, fixed))
            });
            let Ok((keys, columns, references, fixed)) = shape else {
                assert!(
                    t.entity.starts_with("mantle.") && !with_mantle,
                    "{} has no MR entity",
                    t.table
                );
                continue;
            };
            checked += 1;
            assert_eq!(keys.join(" "), t.key, "{}: MR's key", t.table);
            // a pass updates the row it fills, and an update never sets a create-only field
            for column in t.links.split_whitespace().chain(t.later.split_whitespace()) {
                if fixed.iter().any(|f| f == column) {
                    wrong.push(format!("{}.{column} is create-only: no pass can fill it", t.table));
                }
            }
            let java = schema.iter().find(|j| j.name == t.table).unwrap();
            let left = |c: &str| {
                t.dropped.split_whitespace().any(|d| d == c)
                    || c.strip_suffix("_tsv")
                        .is_some_and(|base| java.columns.iter().any(|j| j == base))
            };
            for column in &java.columns {
                assert!(
                    columns.contains(column) || left(column),
                    "{}.{column} has no MR field",
                    t.table
                );
            }
            // a part of the reference left empty until a pass fills it holds no foreign key (SQL's MATCH SIMPLE)
            let filled = |cols: &[String], list: &str| cols.iter().any(|c| list.split_whitespace().any(|l| l == c));
            for (related, cols) in references {
                // a reference of a field MR added is empty on a Java row
                if cols.is_empty() || !cols.iter().all(|c| java.columns.contains(c)) {
                    continue;
                }
                let Some(other) = table_of(&related) else { continue };
                let deferred = filled(&cols, t.links) || filled(&cols, t.later);
                let before = if is_early {
                    match early.iter().position(|e| *e == other) {
                        Some(j) => j < at,
                        None => !late.contains(&other.as_str()) && !later_sets.contains(&other),
                    }
                } else {
                    match late.iter().position(|e| *e == other) {
                        // a create-only reference to its own table (a reversal of an earlier transaction) goes in with
                        // the row, which follows the one it names in key order
                        Some(j) if j == at => cols.iter().all(|c| fixed.contains(c)),
                        Some(j) => j < at,
                        None => true,
                    }
                };
                if !(before || deferred) {
                    wrong.push(format!(
                        "{} names {other} by {} before it is written",
                        t.table,
                        cols.join(" ")
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(checked > if with_mantle { 280 } else { 60 }, "{checked}");
}

/// A set whose rows name a financial account transaction writes them with the reference empty; `java-copy-late` writes
/// the transaction whole (its entity is create-only) and then fills the reference, in a row the target holds.
#[test]
fn a_reference_to_a_financial_account_transaction_is_filled_after_it_is_written() {
    struct Payments;
    impl Mapper for Payments {
        fn project(
            &mut self,
            m: &Mapping,
            source: &ValueMap,
            _: Option<&[Value]>,
            _: &Journal,
        ) -> Result<Outcome, Error> {
            let mut row = shared::project_columns(source);
            row.retain(|name, _| matches!(name.as_str(), "paymentId" | "finAccountTransId" | "amount"));
            Ok(Outcome::Write {
                key: m.table.key(source)?,
                row,
            })
        }
    }
    let schema = java_schema();
    let payment = schema.iter().find(|t| t.name == "payment").unwrap().clone();
    let given = vec![
        named(&payment, "payment_id=P1 fin_account_trans_id=T1 amount=5"),
        named(&payment, "payment_id=P2 fin_account_trans_id=T2"),
        named(&payment, "payment_id=P3"),
    ];
    let m = Mapping {
        name: "payment".into(),
        table: payment.clone(),
        entity: "mantle.account.payment.Payment".into(),
        role: "primary".into(),
    };
    let set = Set {
        snapshot: "frozen".into(),
        revision: "java-payments-test".into(),
        mappings: vec![m],
    };
    let mut deferring = copy::deferring(Payments);
    let file = File::new();
    let mut j = file.open(&set, "t", true);
    let mut written = Filled::default();
    let mut src = MemorySource::new(vec![(payment.clone(), given.clone())]);
    run(&set, &mut src, &mut j, &mut deferring, &mut written, 8, |_| Ok(())).unwrap();
    let p1 = written.row("mantle.account.payment.Payment", "P1").unwrap().clone();
    assert!(p1["finAccountTransId"].is_null());
    assert_eq!(p1["amount"].as_str(), Some("5"));
    // the pass of java-copy-late, over Mantle's definitions where the checkout is there
    let mantle = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/addon/mr-mantle/entity");
    if !mantle.is_dir() {
        eprintln!("no mr-mantle checkout: the pass that fills the reference is not run");
        return;
    }
    let facade = moqui_core::testing::open_groups_with_components("logging", &[mantle]);
    let folder = Folder::new();
    let first = Set {
        snapshot: "frozen".into(),
        revision: "java-copy-3".into(),
        mappings: copy::mappings(&copy::tables::EARLY[..1]),
    };
    drop(Journal::open(&folder.0.join("java-copy.db"), &first, "t", "fixture", true).unwrap());
    let pass = copy::pass(&copy::tables::FILLED[0], "filled", copy::tables::FILLED[0].later);
    let late = Set {
        snapshot: "frozen".into(),
        revision: "java-copy-late-3".into(),
        mappings: vec![pass],
    };
    // the target holds P1 and P3, which java-payments wrote; P2 it does not
    let held = Held(vec![
        (
            "mantle.account.payment.Payment",
            named(&shared::table("t", "paymentId", ""), "paymentId=P1"),
        ),
        (
            "mantle.account.payment.Payment",
            named(&shared::table("t", "paymentId", ""), "paymentId=P3"),
        ),
    ]);
    let mut mapper = copy::mapper(&facade, &held, None, Some(&folder.0), &copy::tables::FILLED);
    let mut j = Journal::open(&folder.0.join("java-copy-late.db"), &late, "t", "fixture", true).unwrap();
    let mut src = MemorySource::new(vec![(payment, given)]);
    run(&late, &mut src, &mut j, &mut mapper, &mut written, 8, |_| Ok(())).unwrap();
    let p1 = written.row("mantle.account.payment.Payment", "P1").unwrap();
    assert_eq!(p1["finAccountTransId"].as_str(), Some("T1"));
    assert!(reason(&j, "payment_filled", &["P2"]).starts_with(r#"["payment""#));
    assert_eq!(reason(&j, "payment_filled", &["P3"]), "no-links");
}
