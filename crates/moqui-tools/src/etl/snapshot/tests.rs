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

use super::overlap::Installed;
use super::source::MemorySource;
use super::*;

struct File(PathBuf);

impl File {
    fn new() -> Self {
        // the clock alone can give two tests starting at once one name (a microsecond clock, as macOS's)
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Self(std::env::temp_dir().join(format!("moqui-import-{}-{nanos}-{n}.sqlite", std::process::id())))
    }

    fn open(&self, set: &Set, target: &str, create: bool) -> Journal {
        Journal::open(&self.0, set, target, "fixture", create).unwrap()
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A directory of this test alone.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        Self(moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-import").unwrap())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The set `name` of the registry at `snapshot`, over what its module prepared.
fn frozen<M>(name: &str, snapshot: &str, (mappings, mapper): (Vec<Mapping>, M)) -> (Set, M) {
    let def = SETS.iter().find(|def| def.name == name).unwrap();
    let set = Set {
        snapshot: snapshot.into(),
        revision: def.revision.into(),
        mappings,
    };
    (set, mapper)
}

/// The rows a target holds, by entity, where the test facade has no such entity.
struct Held(Vec<(&'static str, ValueMap)>);

/// A target with no dated rows.
static NOTHING: Held = Held(Vec::new());

impl Installed for Held {
    fn rows(
        &self,
        entity: &str,
        fields: &[String],
        by: Option<(&str, &Value)>,
        visit: &mut dyn FnMut(ValueMap) -> Result<(), Error>,
    ) -> Result<(), Error> {
        for (name, row) in &self.0 {
            let value = |field: &str| row.get(field).cloned().unwrap_or(Value::Null);
            if *name == entity && by.is_none_or(|(field, wanted)| value(field) == *wanted) {
                visit(fields.iter().map(|field| (field.clone(), value(field))).collect())?;
            }
        }
        Ok(())
    }
}

/// A row of `table`, `column=value ...`, the other columns null. An instant is in microseconds.
fn named(table: &Table, text: &str) -> ValueMap {
    let mut row: ValueMap = table.columns.iter().map(|c| (c.clone(), Value::Null)).collect();
    for (name, text) in text.split_whitespace().map(|part| part.split_once('=').unwrap()) {
        let value = match name {
            "price" | "min_quantity" | "tax_percentage" | "sequence_num" | "seq_num" => {
                Value::Decimal(text.parse().unwrap())
            }
            "file_data" => Value::Bytes(text.into()),
            _ if name.ends_with("_date") || name.ends_with("_stamp") => {
                Value::Timestamp(jiff::Timestamp::from_microsecond(text.parse().unwrap()).unwrap())
            }
            _ => Value::string(text),
        };
        assert!(row.insert(name.into(), value).is_some(), "{name}");
    }
    row
}

/// The journal's reason for a row with a key of text, or its state when there is none.
fn reason(j: &Journal, mapping: &str, key: &[&str]) -> String {
    let key = encode(&key.iter().map(|part| Value::string(*part)).collect::<Vec<_>>()).unwrap();
    let sql = "SELECT coalesce(reason,state) FROM outcome WHERE target=? AND mapping=? AND source_key=?";
    let row = |r: &rusqlite::Row<'_>| r.get(0);
    j.conn.query_row(sql, params![j.target, mapping, key], row).unwrap()
}

const SCOPE: &str = "A,'B:C";
fn key(number: i32) -> Vec<Value> {
    vec![Value::string(SCOPE), Value::I32(number)]
}

fn fixture(names: &[&str], n: i32) -> (Set, MemorySource) {
    let mut set = Set {
        snapshot: "frozen".into(),
        revision: "one".into(),
        mappings: Vec::new(),
    };
    let mut tables = Vec::new();
    for &name in names {
        let table = Table {
            schema: "test".into(),
            name: name.into(),
            columns: vec!["scope".into(), "num".into()],
            key: vec!["scope".into(), "num".into()],
        };
        let rows = (1..=n)
            .map(|i| table.columns.iter().cloned().zip(key(i)).collect())
            .collect();
        tables.push((table.clone(), rows));
        set.mappings.push(Mapping {
            name: name.into(),
            table,
            entity: format!("t.{name}"),
            role: "primary".into(),
        });
    }
    (set, MemorySource::new(tables))
}

#[derive(Default)]
struct Project {
    allocated: i64,
    fail: bool,
}

impl Mapper for Project {
    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        if self.fail {
            return Ok(Outcome::Failed("conversion"));
        }
        let mut row = source.clone();
        if mapping.name == "child" {
            let key = mapping.table.key(source)?;
            let Some(parent) = journal.resolve("parent", &key)? else {
                return Ok(Outcome::Blocked {
                    mapping: "parent".into(),
                    key,
                });
            };
            row.insert("parentKey".into(), Value::List(parent));
        } else if mapping.name == "other" && row["num"] == Value::I32(2) {
            return Ok(Outcome::Excluded("disposable"));
        }
        let key = match assigned {
            Some(key) => key.to_vec(),
            None => {
                self.allocated += 1;
                vec![Value::string(&mapping.entity), Value::I64(self.allocated)]
            }
        };
        Ok(Outcome::Write { key, row })
    }
}

#[derive(Default)]
struct Sink {
    /// By key; a row of another entity under a key already held goes under `entity:key` (an extension keyed by its
    /// parent's key, as OrderRecurrence by its order's).
    rows: BTreeMap<String, ValueMap>,
    entities: BTreeMap<String, String>,
    reject_first: bool,
    replays: usize,
    largest: usize,
}

impl Target for Sink {
    fn write(&mut self, mapping: &Mapping, rows: &[Write]) -> Result<(), Error> {
        self.largest = self.largest.max(rows.len());
        // Refuse the whole transaction before changing any rows. An independent sibling can retry alone.
        if self.reject_first && mapping.name == "parent" && rows.iter().any(|w| w.row["num"] == Value::I32(1)) {
            return Err(Error::new("fixture refusal"));
        }
        for write in rows {
            let mut key = encode(&write.key)?;
            if self.entities.get(&key).is_some_and(|entity| *entity != mapping.entity) {
                key = format!("{}:{key}", mapping.entity);
            }
            self.entities
                .entry(key.clone())
                .or_insert_with(|| mapping.entity.clone());
            if let Some(old) = self.rows.get(&key) {
                assert!(write.replay);
                assert_eq!(old, &write.row);
            }
            self.replays += usize::from(write.replay);
            self.rows.insert(key, write.row.clone());
        }
        Ok(())
    }
}

fn interrupt(_: &Mapping) -> Result<(), Error> {
    Err(Error::new("fixture interruption"))
}

#[test]
fn a_retry_behind_the_checkpoint_unblocks_only_after_the_parent_is_durable() {
    let (set, mut source) = fixture(&["parent", "child", "other"], 4);
    let file = File::new();
    let mut journal = file.open(&set, "a", true);
    let mut mapper = Project::default();
    let mut sink = Sink {
        reject_first: true,
        ..Default::default()
    };
    run(&set, &mut source, &mut journal, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(journal.counts("parent").unwrap()["failed"], 1);
    assert_eq!(journal.counts("child").unwrap()["blocked"], 1);
    assert_eq!(journal.counts("other").unwrap()["excluded"], 1);
    assert_eq!(journal.counts("other").unwrap()["written"], 3);
    assert!(journal.resolve("parent", &key(1)).unwrap().is_none());
    let reserved = journal
        .assigned(&set.mappings[0], &encode(&key(1)).unwrap())
        .unwrap()
        .unwrap();
    for m in &set.mappings {
        assert_eq!(journal.position(m).unwrap(), Some(key(4)));
    }
    assert_eq!(sink.rows.len(), 9);
    sink.reject_first = false;
    // The target writes the corrected parent, then stops before the retry can be checkpointed.
    assert!(run(&set, &mut source, &mut journal, &mut mapper, &mut sink, 2, interrupt).is_err());
    assert_eq!(sink.rows.len(), 10);
    assert!(journal.resolve("parent", &key(1)).unwrap().is_none());
    drop(journal);
    let mut journal = file.open(&set, "a", false);
    run(&set, &mut source, &mut journal, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(sink.rows.len(), 11);
    // The failed parent was written as a replay in the interrupted run (it had a reserved key), and again here.
    assert_eq!(sink.replays, 2);
    assert_eq!(journal.resolve("parent", &key(1)).unwrap().unwrap(), reserved);
    let child = journal.resolve("child", &key(1)).unwrap().unwrap();
    assert_eq!(sink.rows[&encode(&child).unwrap()]["parentKey"], Value::List(reserved));
    for wrong in [
        vec![Value::I32(1), Value::string(SCOPE)],
        vec![Value::string(SCOPE), Value::I64(1)],
        vec![Value::string(SCOPE), Value::string("1")],
        vec![Value::string("a,'b:c"), Value::I32(1)],
    ] {
        assert!(journal.resolve("parent", &wrong).unwrap().is_none());
    }
    assert_eq!(
        journal.counts("child").unwrap(),
        BTreeMap::from([("written".into(), 4)])
    );
}

/// A target whose batch commits and still reports a failure (a lost reply), and that then refuses a one-row write of a
/// key it holds unless it is a replay, as a database refuses a duplicate key.
#[derive(Default)]
struct LostReply {
    rows: BTreeMap<String, ValueMap>,
    lose_batches: bool,
}

impl Target for LostReply {
    fn write(&mut self, _: &Mapping, rows: &[Write]) -> Result<(), Error> {
        for write in rows {
            let key = encode(&write.key)?;
            if self.rows.contains_key(&key) && !write.replay {
                return Err(Error::new("duplicate key"));
            }
            self.rows.insert(key, write.row.clone());
        }
        if self.lose_batches && rows.len() > 1 {
            return Err(Error::new("connection lost after commit"));
        }
        Ok(())
    }
}

/// Rows of a batch that committed while it reported a failure end failed (their one-row retries meet the duplicate
/// key), and the next run replays them against the stored rows instead of inserting them again.
#[test]
fn rows_of_a_batch_that_committed_without_a_reply_are_replayed_on_resume() {
    let (set, mut source) = fixture(&["parent"], 2);
    let file = File::new();
    let mut journal = file.open(&set, "a", true);
    let mut mapper = Project::default();
    let mut target = LostReply {
        lose_batches: true,
        ..Default::default()
    };
    run(&set, &mut source, &mut journal, &mut mapper, &mut target, 2, |_| Ok(())).unwrap();
    assert_eq!(journal.counts("parent").unwrap()["failed"], 2);
    assert_eq!(target.rows.len(), 2);
    target.lose_batches = false;
    run(&set, &mut source, &mut journal, &mut mapper, &mut target, 2, |_| Ok(())).unwrap();
    assert_eq!(
        journal.counts("parent").unwrap(),
        BTreeMap::from([("written".into(), 2)])
    );
    assert_eq!((target.rows.len(), mapper.allocated), (2, 2));
}

#[test]
fn resume_across_a_page_boundary_and_reuse_ids_for_a_different_target() {
    let (mut set, mut source) = fixture(&["parent"], 7);
    set.mappings[0].table.columns.clear();
    let file = File::new();
    let mut journal = file.open(&set, "a", true);
    let mut mapper = Project::default();
    let mut a = Sink::default();
    let mut pages = 0;
    run(&set, &mut source, &mut journal, &mut mapper, &mut a, 3, |m| {
        pages += 1;
        if pages == 2 {
            interrupt(m)
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert_eq!(journal.position(&set.mappings[0]).unwrap(), Some(key(3)));
    assert_eq!(journal.counts("parent").unwrap()["pending"], 3);
    assert_eq!(a.rows.len(), 6);
    drop(journal);
    let mut journal = file.open(&set, "a", false);
    run(&set, &mut source, &mut journal, &mut mapper, &mut a, 2, |_| Ok(())).unwrap();
    assert_eq!((a.rows.len(), a.replays, mapper.allocated), (7, 3, 7));
    let last = journal.resolve("parent", &key(7)).unwrap();
    drop(journal);
    let mut journal = file.open(&set, "b", false);
    assert!(journal.resolve("parent", &key(7)).unwrap().is_none());
    let mut b = Sink::default();
    run(&set, &mut source, &mut journal, &mut mapper, &mut b, 4, |_| Ok(())).unwrap();
    assert_eq!(b.rows, a.rows);
    assert_eq!(journal.resolve("parent", &key(7)).unwrap(), last);
    assert_eq!((b.replays, b.largest, mapper.allocated), (0, 4, 7));
}

#[test]
fn changed_inputs_fail_before_any_target_writes() {
    let (set, mut source) = fixture(&["parent", "child"], 2);
    let file = File::new();
    assert!(Journal::open(&file.0, &set, "a", "fixture", false).is_err());
    drop(file.open(&set, "a", true));
    for change in 0..5 {
        let mut changed = set.clone();
        match change {
            0 => changed.snapshot.push('!'),
            1 => changed.revision.push('!'),
            2 => changed.mappings[0].role.push('!'),
            3 => changed.mappings[0].table.key.reverse(),
            _ => changed.mappings.reverse(),
        }
        assert!(Journal::open(&file.0, &changed, "a", "fixture", false).is_err());
    }
    let mut journal = file.open(&set, "a", false);
    let mut sink = Sink::default();
    let mut mapper = Project::default();
    let mut changed = set.clone();
    changed.revision.push('!');
    assert!(
        run(&changed, &mut source, &mut journal, &mut mapper, &mut sink, 2, |_| Ok(
            ()
        ))
        .is_err()
    );
    let (_, mut incomplete) = fixture(&["parent"], 2);
    assert!(
        run(&set, &mut incomplete, &mut journal, &mut mapper, &mut sink, 2, |_| Ok(
            ()
        ))
        .is_err()
    );
    assert!(sink.rows.is_empty());
}

#[test]
fn persistent_row_failures_outlive_the_ui_limit() {
    let (set, mut source) = fixture(&["parent"], 1001);
    let file = File::new();
    let mut journal = file.open(&set, "a", true);
    let mut mapper = Project {
        fail: true,
        ..Default::default()
    };
    let mut sink = Sink::default();
    run(&set, &mut source, &mut journal, &mut mapper, &mut sink, 79, |_| Ok(())).unwrap();
    assert_eq!(journal.counts("parent").unwrap()["failed"], 1001);
    drop(journal);
    let mut journal = file.open(&set, "a", false);
    mapper.fail = false;
    run(&set, &mut source, &mut journal, &mut mapper, &mut sink, 79, |_| Ok(())).unwrap();
    assert_eq!(
        journal.counts("parent").unwrap(),
        BTreeMap::from([("written".into(), 1001)])
    );
    assert_eq!((sink.largest, sink.rows.len()), (79, 1001));
}

#[test]
fn a_reconciled_seed_resolves_for_dependents_and_a_new_targets_other_id_fails_its_row() {
    struct Seed(&'static str);
    impl Mapper for Seed {
        fn project(&mut self, _: &Mapping, _: &ValueMap, _: Option<&[Value]>, _: &Journal) -> Result<Outcome, Error> {
            Ok(Outcome::Reconciled(vec![Value::string(self.0)]))
        }
    }
    let (set, mut source) = fixture(&["seed"], 1);
    let file = File::new();
    let mut sink = Sink::default();
    let mut journal = file.open(&set, "one", true);
    run(
        &set,
        &mut source,
        &mut journal,
        &mut Seed("stable"),
        &mut sink,
        1,
        interrupt,
    )
    .unwrap();
    assert_eq!(
        journal.resolve("seed", &key(1)).unwrap(),
        Some(vec![Value::string("stable")])
    );
    assert!(sink.rows.is_empty());
    drop(journal);
    let mut journal = file.open(&set, "two", false);
    run(
        &set,
        &mut source,
        &mut journal,
        &mut Seed("different"),
        &mut sink,
        1,
        |_| Ok(()),
    )
    .unwrap();
    // the row fails for review on this target, so its dependents here are blocked
    assert_eq!(journal.counts("seed").unwrap()["failed"], 1);
    assert!(journal.resolve("seed", &key(1)).unwrap().is_none());
}

/// Each entry prepares from its inputs alone, and a name and a revision say which set a journal is of.
#[test]
fn every_set_of_the_registry_prepares_under_its_own_name_and_revision() {
    let facade = moqui_core::testing::open();
    let folder = Folder::new();
    let mut names = std::collections::BTreeSet::new();
    for def in &SETS {
        assert!(names.insert(def.name), "{} is listed twice", def.name);
        assert!(def.revision.starts_with(def.name), "{}", def.revision);
        assert!(!def.covers.is_empty());
        let mut source = MemorySource::new(orders::evidence().into_iter().map(|t| (t, vec![])).collect());
        let prepared = def.prepare(Inputs {
            snapshot: "frozen",
            target: &facade,
            source: &mut source,
            page_size: 8,
            crypt: None,
            owner_as_of: def.options.contains(&SetOption::OwnerAsOf).then_some(7),
            content_index: None,
            key_maps: def.options.contains(&SetOption::KeyMaps).then_some(&folder.0),
        });
        if def.name == "java-proof" {
            assert!(prepared.is_err(), "the rehearsal needs its source's key");
            continue;
        }
        let (set, _) = prepared.unwrap();
        assert_eq!(set.snapshot, "frozen");
        assert!(set.revision.starts_with(def.revision), "{}", set.revision);
        assert_eq!(
            set.revision.ends_with("-7"),
            matches!(def.name, "java-owners" | "java-content" | "java-boms")
        );
        journal::plan(&set).unwrap();
    }
}

#[path = "grants_tests.rs"]
mod grants_tests;

#[path = "events_tests.rs"]
mod events_tests;

#[path = "identifications_tests.rs"]
mod identifications_tests;

#[path = "classifications_tests.rs"]
mod classifications_tests;

#[path = "contact_consent_tests.rs"]
mod contact_consent_tests;

#[path = "party_points_tests.rs"]
mod party_points_tests;

#[path = "overlap_tests.rs"]
mod overlap_tests;

#[path = "audit_tests.rs"]
mod audit_tests;

#[path = "content_tests.rs"]
mod content_tests;

#[path = "files_tests.rs"]
mod files_tests;

#[path = "sequences_tests.rs"]
mod sequences_tests;

#[path = "zone_tests.rs"]
mod zone_tests;

#[path = "convert_tests.rs"]
mod convert_tests;

#[path = "shipments_tests.rs"]
mod shipments_tests;

#[path = "ledger_tests.rs"]
mod ledger_tests;

#[path = "gateways_tests.rs"]
mod gateways_tests;

#[path = "preferences_tests.rs"]
mod preferences_tests;

#[path = "prices_tests.rs"]
mod prices_tests;

#[path = "periods_tests.rs"]
mod periods_tests;

#[path = "owners_tests.rs"]
mod owners_tests;

#[path = "invoices_tests.rs"]
mod invoices_tests;
#[path = "ledger_config_tests.rs"]
mod ledger_config_tests;
#[path = "orders_tests.rs"]
mod orders_tests;
#[path = "payments_tests.rs"]
mod payments_tests;
#[path = "rates_tests.rs"]
mod rates_tests;

#[path = "approvals_tests.rs"]
mod approvals_tests;

#[path = "dimensions_tests.rs"]
mod dimensions_tests;

#[path = "boms_tests.rs"]
mod boms_tests;

#[path = "schema_tests.rs"]
mod schema_tests;

#[path = "copy_tests.rs"]
mod copy_tests;

#[path = "agents_tests.rs"]
mod agents_tests;

#[path = "held_tests.rs"]
mod held_tests;
