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

use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_db::dialect::Dialects;
use moqui_db::model::EntityModel;
use moqui_db::sql::insert_or_update;
use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use moqui_lib::object::Value;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::feed::{insert_pending, look_again_now, probe_query, Touch, TOUCHES};
use super::xml::decode_xml_entities;
use super::{
    component_data_locations, conf_data_locations, data_directory_locations, data_types_of, eca_rules, error_chain,
    feed_service_names, load_entity_data, match_rules, register_feed_insert, LoadOptions,
};
use crate::driver::{DbCancel, DbConnection, DbDriver, DbRow};
use crate::entity::{EntityFacade, EntityGroup};
use crate::transaction::{PoolConfig, TransactionManager};

struct NoCancel;

impl DbCancel for NoCancel {
    fn cancel(&self) -> Result<(), Error> {
        Ok(())
    }
}

struct EmptyConn;

impl DbConnection for EmptyConn {
    fn execute(&mut self, _sql: &str, _params: &[Value]) -> Result<u64, Error> {
        Ok(0)
    }
    fn query(&mut self, _sql: &str, _params: &[Value]) -> Result<Vec<DbRow>, Error> {
        Ok(Vec::new())
    }
    fn query_once(&mut self, _sql: &str, _params: &[Value]) -> Result<Vec<DbRow>, Error> {
        Ok(Vec::new())
    }
    fn open_stream(&mut self, _sql: &str, _params: &[Value]) -> Result<(), Error> {
        Ok(())
    }
    fn next_row(&mut self) -> Result<Option<DbRow>, Error> {
        Ok(None)
    }
    fn close_stream(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn stream_open(&self) -> bool {
        false
    }
    fn begin(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn commit(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn rollback(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn savepoint(&mut self, _name: &str) -> Result<(), Error> {
        Ok(())
    }
    fn rollback_to_savepoint(&mut self, _name: &str) -> Result<(), Error> {
        Ok(())
    }
    fn release_savepoint(&mut self, _name: &str) -> Result<(), Error> {
        Ok(())
    }
    fn canceller(&self) -> Box<dyn DbCancel> {
        Box::new(NoCancel)
    }
}

struct EmptyDriver;

impl DbDriver for EmptyDriver {
    fn connect(&self) -> Result<Box<dyn DbConnection>, Error> {
        Ok(Box::new(EmptyConn))
    }
}

struct Script {
    inserts: Mutex<Vec<Vec<Value>>>,
    /// The `DataFeed` table is not there while set.
    missing_feed: AtomicBool,
    /// Questions to the database's catalog.
    catalog_reads: AtomicUsize,
    /// Entity inserts fail while set, as a duplicate key would.
    fail_inserts: AtomicBool,
    /// Queries of the feed and document definition tables.
    definition_reads: AtomicUsize,
    /// Savepoints set, one for each feed probe.
    savepoints: AtomicUsize,
    /// Rolling back to a savepoint fails while set.
    broken_rollback: AtomicBool,
    /// `DataFeedPending` inserts fail while set.
    fail_pending: AtomicBool,
    /// A find of `moqui.test.Foo` gives the stored row `F1` while set.
    foo_stored: AtomicBool,
    /// A deferred statement's failure waits for the next wait (a pipelining driver), while set.
    defer_failures: AtomicBool,
}

fn new_script(missing_feed: bool, fail_inserts: bool) -> Arc<Script> {
    Arc::new(Script {
        inserts: Mutex::new(Vec::new()),
        missing_feed: AtomicBool::new(missing_feed),
        catalog_reads: AtomicUsize::new(0),
        fail_inserts: AtomicBool::new(fail_inserts),
        definition_reads: AtomicUsize::new(0),
        savepoints: AtomicUsize::new(0),
        broken_rollback: AtomicBool::new(false),
        fail_pending: AtomicBool::new(false),
        foo_stored: AtomicBool::new(false),
        defer_failures: AtomicBool::new(false),
    })
}

struct ScriptConn {
    script: Arc<Script>,
    /// The failure of a deferred statement, for the next wait.
    deferred: Option<Error>,
    /// A statement failed in the transaction: as on Postgres, a savepoint set after it is not made, so a rollback to it
    /// fails.
    aborted: bool,
}

impl DbConnection for ScriptConn {
    fn execute(&mut self, sql: &str, params: &[Value]) -> Result<u64, Error> {
        if self.aborted {
            return Err(Error::new("current transaction is aborted"));
        }
        if sql.contains("data_feed_pending") {
            if self.script.fail_pending.load(Ordering::SeqCst) {
                return Err(Error::new("postgres execute: deadlock detected"));
            }
            self.script.inserts.lock().expect("inserts").push(params.to_vec());
        } else if sql.starts_with("INSERT") && self.script.fail_inserts.load(Ordering::SeqCst) {
            return Err(Error::new("duplicate key value violates unique constraint"));
        }
        Ok(1)
    }
    fn execute_deferred(&mut self, sql: &str, params: Vec<Value>, _zero_rows: Option<String>) -> Result<(), Error> {
        match self.execute(sql, &params) {
            Err(err) if self.script.defer_failures.load(Ordering::SeqCst) => {
                self.deferred.get_or_insert(err);
                self.aborted = true;
                Ok(())
            }
            other => other.map(|_| ()),
        }
    }
    fn execute_deferred_row(&mut self, sql: &str, params: Vec<Value>, _key: u64) -> Result<(), Error> {
        self.execute_deferred(sql, params, None)
    }
    fn finish_deferred(&mut self) -> Result<(), Error> {
        self.deferred.take().map_or(Ok(()), Err)
    }
    fn query(&mut self, sql: &str, _params: &[Value]) -> Result<Vec<DbRow>, Error> {
        if let Some(err) = self.deferred.take() {
            return Err(err);
        }
        let missing_feed = self.script.missing_feed.load(Ordering::SeqCst);
        if sql.contains("information_schema") {
            self.script.catalog_reads.fetch_add(1, Ordering::SeqCst);
            return Ok(if missing_feed {
                Vec::new()
            } else {
                vec![db_row(&[("table_name", "data_feed")])]
            });
        }
        if (sql.contains("data_feed") || sql.contains("data_document")) && !sql.contains("data_feed_pending") {
            self.script.definition_reads.fetch_add(1, Ordering::SeqCst);
        }
        if missing_feed && sql.contains("data_feed") {
            let source = std::io::Error::other("relation \"DataFeed\" does not exist");
            return Err(Error::new("postgres query").with_source(source));
        }
        if self.script.foo_stored.load(Ordering::SeqCst) && sql.starts_with("SELECT") && sql.contains("\"foo\"") {
            return Ok(vec![db_row(&[("fooId", "F1"), ("fooText", "stored")])]);
        }
        if sql.contains("xmin") {
            return Ok(vec![db_row(&[("fooId", "F1")])]);
        }
        // The document has one field: a write that sets it is fed, as Java's `dataFeedCheckAndRegister`.
        if sql.contains("data_document_field") {
            return Ok(vec![db_row(&[("dataDocumentId", "DOC1"), ("fieldPath", "fooId")])]);
        }
        if sql.contains("data_document_condition") {
            return Ok(Vec::new());
        }
        if sql.contains("data_feed_document") {
            return Ok(vec![db_row(&[("dataFeedId", "FEED1"), ("dataDocumentId", "DOC1")])]);
        }
        if sql.contains("data_document") {
            return Ok(vec![db_row(&[
                ("dataDocumentId", "DOC1"),
                ("primaryEntityName", "moqui.test.Foo"),
            ])]);
        }
        if sql.contains("data_feed") {
            return Ok(vec![db_row(&[
                ("dataFeedId", "FEED1"),
                ("feedReceiveServiceName", "index#DataDocuments"),
                ("feedDeleteServiceName", "delete#DataDocument"),
            ])]);
        }
        Ok(Vec::new())
    }
    fn query_once(&mut self, sql: &str, params: &[Value]) -> Result<Vec<DbRow>, Error> {
        self.query(sql, params)
    }
    fn open_stream(&mut self, _sql: &str, _params: &[Value]) -> Result<(), Error> {
        Ok(())
    }
    fn next_row(&mut self) -> Result<Option<DbRow>, Error> {
        Ok(None)
    }
    fn close_stream(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn stream_open(&self) -> bool {
        false
    }
    fn begin(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn commit(&mut self) -> Result<(), Error> {
        self.aborted = false;
        self.deferred.take().map_or(Ok(()), Err)
    }
    fn rollback(&mut self) -> Result<(), Error> {
        self.aborted = false;
        Ok(())
    }
    fn savepoint(&mut self, _name: &str) -> Result<(), Error> {
        self.script.savepoints.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn rollback_to_savepoint(&mut self, _name: &str) -> Result<(), Error> {
        if self.aborted {
            return Err(Error::new("savepoint \"moqui_feed\" does not exist"));
        }
        if self.script.broken_rollback.load(Ordering::SeqCst) {
            return Err(Error::new("current transaction is aborted"));
        }
        Ok(())
    }
    fn release_savepoint(&mut self, _name: &str) -> Result<(), Error> {
        Ok(())
    }
    fn canceller(&self) -> Box<dyn DbCancel> {
        Box::new(NoCancel)
    }
}

struct ScriptDriver {
    script: Arc<Script>,
}

impl DbDriver for ScriptDriver {
    fn connect(&self) -> Result<Box<dyn DbConnection>, Error> {
        Ok(Box::new(ScriptConn {
            script: Arc::clone(&self.script),
            deferred: None,
            aborted: false,
        }))
    }
}

fn db_row(pairs: &[(&str, &str)]) -> DbRow {
    DbRow {
        columns: pairs
            .iter()
            .map(|(name, value)| ((*name).into(), Value::string(*value)))
            .collect(),
        origins: None,
    }
}

fn transactions_on(driver: Arc<dyn DbDriver>) -> TransactionManager {
    TransactionManager::new(
        driver,
        PoolConfig {
            min: 0,
            max: 2,
            reserve: 1,
            acquire_timeout: Duration::from_secs(5),
            ..Default::default()
        },
    )
    .unwrap()
}

fn open_with(driver: Arc<dyn DbDriver>) -> EntityFacade {
    EntityFacade::open(
        &framework_dir(),
        "transactional",
        vec![EntityGroup::new("transactional", "postgres", transactions_on(driver))],
    )
    .unwrap()
}

/// A facade whose content group has a database of its own, as an embedded one has.
fn open_with_content(main: &Arc<Script>, content: &Arc<Script>) -> EntityFacade {
    let on = |script: &Arc<Script>| {
        transactions_on(Arc::new(ScriptDriver {
            script: Arc::clone(script),
        }))
    };
    EntityFacade::open(
        &framework_dir(),
        "transactional",
        vec![
            EntityGroup::new("transactional", "postgres", on(main)),
            EntityGroup::new("content", "postgres", on(content)),
        ],
    )
    .unwrap()
}

fn open_empty() -> EntityFacade {
    open_with(Arc::new(EmptyDriver))
}

fn framework_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework")
}

pub(super) struct DirGuard(PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn temp_dir() -> (PathBuf, DirGuard) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("moqui-load-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    let guard = DirGuard(path.clone());
    (path, guard)
}

/// A zip of `entries`, each written with `method`.
pub(super) fn zip_of(entries: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default().compression_method(method))
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn eca_rules_are_stored_and_disable_matches_nothing() {
    let facade = open_empty();
    let rules = eca_rules(&facade, "moqui.screen.form.DbForm");
    let form = rules.iter().find(|rule| rule.id == "DbFormCache").expect("DbFormCache");
    assert!(form.actions.contains("ec.cache"), "{}", form.actions);
    assert!(form.on_create && form.on_update && form.on_delete);
    let member = eca_rules(&facade, "moqui.security.UserGroupMember");
    let privileged = member
        .iter()
        .find(|rule| rule.id == "UserGroupMemberPrivileged")
        .expect("privileged");
    assert!(privileged.run_before);
    assert!(privileged.actions.contains("assertPrivilegedGroupMembership"));
    facade.begin("moqui.screen.form.DbForm", None).unwrap();
    let ids = match_rules(&facade, "moqui.screen.form.DbForm", "create");
    assert!(ids.iter().any(|id| id == "DbFormCache"));
    facade.set_disable_entity_eca(true);
    assert!(match_rules(&facade, "moqui.screen.form.DbForm", "update").is_empty());
    facade.rollback("moqui.screen.form.DbForm").unwrap();
}

#[test]
fn data_directory_loads_files_then_subdirectories_depth_first() {
    let (dir, _guard) = temp_dir();
    let data = dir.join("data");
    for subdir in ["z", "a/z", "a/b/deeper"] {
        std::fs::create_dir_all(data.join(subdir)).unwrap();
    }
    for file in [
        "z/end.csv",
        "a/z/next.xml",
        "a/b/deeper/last.json",
        "a/b/start.xml",
        "a/two.csv",
        "a/one.json",
        "Z.xml",
        "A.csv",
        "a/notes.txt",
    ] {
        std::fs::write(data.join(file), "").unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&data, data.join("a/b/back")).unwrap();
    let expected = [
        "A.csv",
        "Z.xml",
        "a/one.json",
        "a/two.csv",
        "a/b/start.xml",
        "a/b/deeper/last.json",
        "a/z/next.xml",
        "z/end.csv",
    ]
    .map(|name| format!("component://site/data/{name}"));
    assert_eq!(data_directory_locations("site", &data), expected);
}

/// A component's entity files come first when seed data loads (their `seed-data` blocks), never its entity ECA files,
/// then its data files.
#[test]
fn component_data_locations_take_entity_files_for_seed() {
    let (dir, _guard) = temp_dir();
    std::fs::create_dir_all(dir.join("entity/account/too-deep")).unwrap();
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("entity/SiteEntities.xml"), "<entities/>").unwrap();
    std::fs::write(dir.join("entity/Site.eecas.xml"), "<eecas/>").unwrap();
    std::fs::write(dir.join("entity/account/InvoiceEntities.xml"), "<entities/>").unwrap();
    std::fs::write(dir.join("entity/account/InvoiceExtensions.xml"), "<entities/>").unwrap();
    std::fs::write(dir.join("entity/account/Invoice.eecas.xml"), "<eecas/>").unwrap();
    std::fs::write(dir.join("entity/account/too-deep/Ignored.xml"), "<entities/>").unwrap();
    std::fs::write(dir.join("data/SiteSeedData.xml"), "<entity-facade-xml/>").unwrap();
    assert_eq!(
        component_data_locations("site", &dir, true),
        [
            "component://site/entity/SiteEntities.xml".to_string(),
            "component://site/entity/account/InvoiceEntities.xml".to_string(),
            "component://site/entity/account/InvoiceExtensions.xml".to_string(),
            "component://site/data/SiteSeedData.xml".to_string(),
        ]
    );
    assert_eq!(
        component_data_locations("site", &dir, false),
        ["component://site/data/SiteSeedData.xml".to_string()]
    );
}

/// The types a data file declares, as the loader reads them, for the choice of types to load.
#[test]
fn data_types_come_from_each_file_kind() {
    let (dir, _guard) = temp_dir();
    let write = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    let xml = write(
        "A.xml",
        r#"<entity-facade-xml type="seed-initial"><moqui.basic.Enumeration/></entity-facade-xml>"#,
    );
    assert_eq!(data_types_of(&xml), ["seed-initial"]);
    let entities = write(
        "E.xml",
        "<entities><entity entity-name=\"X\"/><seed-data><X/></seed-data></entities>",
    );
    assert_eq!(data_types_of(&entities), ["seed"]);
    let csv = write(
        "C.csv",
        "# comment\nmoqui.basic.Enumeration, demo\nenumId, description\n",
    );
    assert_eq!(data_types_of(&csv), ["demo"]);
    let json = write(
        "J.json",
        r#"[{"_dataType": "install"}, {"_entity": "moqui.basic.Enumeration"}]"#,
    );
    assert_eq!(data_types_of(&json), ["install"]);
    let untyped = write(
        "U.xml",
        "<entity-facade-xml><moqui.basic.Enumeration/></entity-facade-xml>",
    );
    assert!(data_types_of(&untyped).is_empty());
}

#[test]
fn conf_locations_name_the_seed_files() {
    let locations = conf_data_locations(&open_empty()).unwrap();
    assert!(locations.iter().any(|location| location.contains("MoquiSetupData.xml")));
}

#[test]
fn loader_reads_seed_data_inside_entity_definitions() {
    let facade = open_empty();
    let (dir, _guard) = temp_dir();
    let xml = dir.join("entities.xml");
    std::fs::write(
        &xml,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<entities xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <entity entity-name="One" package="moqui.test">
<field name="testId" type="id" is-pk="true"/>
<field name="testMedium" type="text-medium"/>
<relationship type="one" related="moqui.test.Foo"/>
<seed-data>
  <moqui.test.TestEntity testId="S1" testMedium="one"/>
</seed-data>
  </entity>
  <entity entity-name="Two" package="moqui.test">
<field name="testId" type="id" is-pk="true"/>
<seed-data>
  <moqui.test.TestEntity testId="S2" testMedium="two"/>
</seed-data>
  </entity>
</entities>"#,
    )
    .unwrap();
    let loaded = load_entity_data(&facade, xml.to_str().unwrap(), &LoadOptions::default()).unwrap();
    assert_eq!(loaded.records, 2);
    let demo = LoadOptions {
        data_types: vec!["demo".to_string()],
        ..LoadOptions::default()
    };
    let skipped = load_entity_data(&facade, xml.to_str().unwrap(), &demo).unwrap();
    assert_eq!(skipped.records, 0);

    let bare = dir.join("bare.xml");
    std::fs::write(
        &bare,
        r#"<entities><entity entity-name="Only" package="moqui.test"><field name="testId" type="id" is-pk="true"/></entity></entities>"#,
    )
    .unwrap();
    let none = load_entity_data(&facade, bare.to_str().unwrap(), &LoadOptions::default()).unwrap();
    assert_eq!(none.records, 0);

    // As Java's SAX handler, any other root is not an error: only the data elements inside it load.
    let other = dir.join("other.xml");
    std::fs::write(
        &other,
        r#"<services><service verb="noop"/><entity-facade-xml type="demo"><moqui.test.TestEntity testId="O1"/></entity-facade-xml></services>"#,
    )
    .unwrap();
    let seed_only = LoadOptions {
        data_types: vec!["seed".to_string()],
        ..LoadOptions::default()
    };
    assert_eq!(
        load_entity_data(&facade, other.to_str().unwrap(), &seed_only)
            .unwrap()
            .records,
        0
    );
    assert_eq!(
        load_entity_data(&facade, other.to_str().unwrap(), &demo)
            .unwrap()
            .records,
        1
    );
}

#[test]
fn nested_many_relationship_inherits_parent_primary_key() {
    let facade = open_empty();
    let xml = r#"<moqui.service.job.ServiceJob jobName="clean_test" serviceName="example" cronExpression="0 0 2 * * ?">
  <parameters parameterName="daysToKeep" parameterValue="1"/>
  <parameters jobName="other" parameterName="kept" parameterValue="2"/>
</moqui.service.job.ServiceJob>"#;
    let node = MNode::parse_text("job", xml).unwrap();
    let record = super::loader::parse_record(&facade, "moqui.service.job.ServiceJob", &node).unwrap();
    assert_eq!(record.children.len(), 2);
    assert_eq!(record.children[0].entity, "moqui.service.job.ServiceJobParameter");
    assert_eq!(
        record.children[0].fields.get("jobName").and_then(Value::as_str),
        Some("clean_test")
    );
    assert_eq!(
        record.children[0].fields.get("parameterName").and_then(Value::as_str),
        Some("daysToKeep")
    );
    assert_eq!(
        record.children[1].fields.get("jobName").and_then(Value::as_str),
        Some("other")
    );
}

#[test]
fn loader_streams_attributes_comments_and_json_arrays() {
    let element = r#"<moqui.test.TestEntity testId="A1" testMedium="a>b"/>"#;
    let end = super::xml::xml_element_end(element, true).unwrap().unwrap();
    assert_eq!(end, element.len());
    let node = MNode::parse_text("element", element).unwrap();
    assert_eq!(node.attribute("testMedium").as_deref(), Some("a>b"));

    let quoted = r#"{"testMedium":"say \"hi\""}"#;
    let value_end = super::json::json_value_end(quoted, true).unwrap().unwrap();
    assert_eq!(value_end, quoted.len());
    let super::json::Json::Object(pairs) = super::json::parse_json(quoted).unwrap() else {
        panic!("quoted json is not an object");
    };
    let medium = pairs.iter().find(|(key, _)| key == "testMedium").expect("testMedium");
    assert!(matches!(&medium.1, super::json::Json::String(text) if text == "say \"hi\""));

    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- see <http://creativecommons.org/publicdomain/zero/1.0/> -->
<!DOCTYPE entity-facade-xml [
  <!ELEMENT entity-facade-xml ANY>
]>
<entity-facade-xml type="seed">
  <moqui.test.TestEntity testId="A1" testMedium="a>b"/>
  <moqui.test.TestEntity testId="A2" testMedium="plain"/>
</entity-facade-xml>
"#;
    let facade = open_empty();
    let xml_reader = std::io::BufReader::with_capacity(1, std::io::Cursor::new(xml.as_bytes()));
    let xml_loaded = super::xml::load_xml_reader(&facade, "chunk.xml", xml_reader, &LoadOptions::default()).unwrap();
    assert_eq!(xml_loaded, 2);

    let json = r#"[{"_dataType":"seed"},{"_entity":"moqui.test.TestEntity","testId":"B1","testMedium":"one"},{"_entity":"moqui.test.TestEntity","testId":"B2","testMedium":"say \"hi\""}]"#;
    let json_reader = std::io::BufReader::with_capacity(1, std::io::Cursor::new(json.as_bytes()));
    let json_loaded =
        super::json::load_json_reader(&facade, "chunk.json", json_reader, &LoadOptions::default()).unwrap();
    assert_eq!(json_loaded, 2);

    let (dir, _guard) = temp_dir();
    let json_path = dir.join("rows.json");
    std::fs::write(&json_path, json).unwrap();
    let from_file = load_entity_data(&facade, json_path.to_str().unwrap(), &LoadOptions::default()).unwrap();
    assert_eq!(from_file.records, 2);
}

#[test]
fn loader_scans_one_large_element_in_linear_time() {
    let mut medium = String::new();
    while medium.len() < 8 * 1024 * 1024 {
        medium.push_str("0123456789abcdef");
    }
    let xml = format!(
        "<entity-facade-xml type=\"seed\"><moqui.test.TestEntity testId=\"BIG\" testMedium=\"{medium}\"/></entity-facade-xml>"
    );
    let facade = open_empty();
    let started = std::time::Instant::now();
    let reader = std::io::BufReader::with_capacity(4096, std::io::Cursor::new(xml.as_bytes()));
    let loaded = super::xml::load_xml_reader(&facade, "big.xml", reader, &LoadOptions::default()).unwrap();
    assert_eq!(loaded, 1);
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
}

#[test]
fn zip_entries_stream_past_the_old_inflate_limit() {
    // One element larger than the 16 MiB the hand-written inflate held, deflated.
    let mut medium = String::with_capacity(17 * 1024 * 1024);
    while medium.len() < 17 * 1024 * 1024 {
        medium.push_str("0123456789abcdef");
    }
    let xml = format!(
        "<entity-facade-xml type=\"seed\"><moqui.test.TestEntity testId=\"BIG\" testMedium=\"{medium}\"/>\
         <moqui.test.TestEntity testId=\"SMALL\" testMedium=\"small\"/></entity-facade-xml>"
    );
    drop(medium);
    let csv = b"moqui.test.TestEntity,seed\ntestId,testMedium\nC1,csv\n";
    let json = br#"[{"_entity":"moqui.test.TestEntity","testId":"J1","testMedium":"json"}]"#;
    let inner = zip_of(&[("inner.csv", csv)], CompressionMethod::Deflated);
    let archive = zip_of(
        &[
            ("data/big.xml", xml.as_bytes()),
            ("data/rows.json", json),
            ("data/inner.zip", &inner),
            ("data/notes.txt", b"not data"),
        ],
        CompressionMethod::Deflated,
    );
    assert!(archive.len() < xml.len() / 100, "the entry compressed");
    let (dir, _guard) = temp_dir();
    let path = dir.join("big.zip");
    std::fs::write(&path, archive).unwrap();
    let facade = open_empty();
    let loaded = load_entity_data(&facade, path.to_str().unwrap(), &LoadOptions::default()).unwrap();
    assert_eq!(loaded.records, 4);
}

#[test]
fn zip_nesting_and_entry_names_are_bounded() {
    let csv = b"moqui.test.TestEntity,seed\ntestId,testMedium\nN1,nested\n";
    let mut archive = zip_of(&[("rows.csv", csv)], CompressionMethod::Stored);
    for _ in 0..6 {
        archive = zip_of(&[("inner.zip", &archive)], CompressionMethod::Stored);
    }
    let (dir, _guard) = temp_dir();
    let deep = dir.join("deep.zip");
    std::fs::write(&deep, archive).unwrap();
    let facade = open_empty();
    let err = load_entity_data(&facade, deep.to_str().unwrap(), &LoadOptions::default()).unwrap_err();
    assert!(err.to_string().contains("too deep"), "{err}");

    let escape = dir.join("escape.zip");
    std::fs::write(&escape, zip_of(&[("../rows.csv", csv)], CompressionMethod::Stored)).unwrap();
    let err = load_entity_data(&facade, escape.to_str().unwrap(), &LoadOptions::default()).unwrap_err();
    assert!(err.to_string().contains("not a safe path"), "{err}");

    let mut corrupt = zip_of(&[("rows.csv", csv)], CompressionMethod::Stored);
    // The stored data starts after the 30-byte local header and the name; flip a byte of it so the CRC fails.
    corrupt[30 + "rows.csv".len() + 2] ^= 0x20;
    let bad = dir.join("bad.zip");
    std::fs::write(&bad, corrupt).unwrap();
    assert!(load_entity_data(&facade, bad.to_str().unwrap(), &LoadOptions::default()).is_err());
}

/// ASVS 5.2.3: what a zip data file holds, its nested zips' content included, is checked from its directory before a row
/// of it is loaded, and an entry that inflates to more than it says is refused.
#[test]
fn a_zip_past_its_entries_or_bytes_is_refused_before_a_row_is_loaded() {
    use super::zip::{load_zip_reader, ZipRoom};
    let csv = |id: &str| format!("moqui.test.TestEntity,seed\ntestId,testMedium\n{id},zipped\n").into_bytes();
    let (one, two) = (csv("ZR1"), csv("ZR2"));
    let size = one.len() as u64;
    let facade = crate::testing::open();
    let count = || facade.find("moqui.test.TestEntity").unwrap().list().unwrap().len();
    let load = |archive: &[u8], mut room: ZipRoom| {
        let reader = std::io::Cursor::new(archive.to_vec());
        load_zip_reader(&facade, "room.zip", reader, &LoadOptions::default(), 0, &mut room)
    };
    let flat = zip_of(&[("1.csv", &one), ("2.csv", &two)], CompressionMethod::Deflated);
    for room in [ZipRoom::of(1, 2 * size), ZipRoom::of(2, 2 * size - 1)] {
        let err = load(&flat, room).unwrap_err();
        assert!(err.to_string().contains("not loaded: it holds 2 entries"), "{err}");
    }
    assert_eq!(count(), 0);
    // the same zip in another takes from the same room: its own entry and bytes, then what is in it
    let nested = zip_of(&[("inner.zip", &flat)], CompressionMethod::Deflated);
    let inner = flat.len() as u64;
    let err = load(&nested, ZipRoom::of(3, inner + 2 * size - 1)).unwrap_err();
    assert!(err.to_string().contains("room.zip!inner.zip is not loaded"), "{err}");
    assert_eq!(count(), 0);
    // an entry whose directory gives a smaller size than it has
    let mut lying = flat.clone();
    for (start, field) in [(b"PK\x03\x04", 22), (b"PK\x01\x02", 24)] {
        let mut from = 0;
        while let Some(at) = lying[from..].windows(4).position(|window| window == start) {
            let at = from + at + field;
            lying[at..at + 4].copy_from_slice(&7_u32.to_le_bytes());
            from = at;
        }
    }
    let err = load(&lying, ZipRoom::of(2, 14)).unwrap_err();
    assert!(format!("{err:?}").contains("larger than its declared"), "{err:?}");
    assert_eq!(count(), 0);
    // the controls: each loads with just enough room
    assert_eq!(load(&flat, ZipRoom::of(2, 2 * size)).unwrap(), 2);
    assert_eq!(load(&nested, ZipRoom::of(3, inner + 2 * size)).unwrap(), 2);
    assert_eq!(count(), 2);
}

#[test]
fn json_decodes_surrogate_pairs_and_bounds_nesting() {
    let super::json::Json::Object(pairs) = super::json::parse_json(r#"{"note":"smile \ud83d\ude00"}"#).unwrap() else {
        panic!("json is not an object");
    };
    assert!(matches!(&pairs[0].1, super::json::Json::String(text) if text == "smile \u{1f600}"));
    assert!(
        super::json::parse_json(r#""\ud83d""#).is_err(),
        "a lone surrogate is not a character"
    );

    // Deep nesting is an error, not a stack overflow.
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let err = super::json::parse_json(&deep).err().expect("deep nesting is refused");
    assert!(err.to_string().contains("recursion limit"), "{err}");
    let facade = open_empty();
    let file = format!(r#"[{{"_entity":"moqui.test.TestEntity","testId":"D1","testMedium":{deep}}}]"#);
    let reader = std::io::BufReader::new(std::io::Cursor::new(file.into_bytes()));
    assert!(super::json::load_json_reader(&facade, "deep.json", reader, &LoadOptions::default()).is_err());

    // Members keep their document order.
    let super::json::Json::Object(pairs) = super::json::parse_json(r#"{"b":1,"a":2,"c":3}"#).unwrap() else {
        panic!("json is not an object");
    };
    let keys: Vec<&str> = pairs.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["b", "a", "c"]);
}

#[test]
fn json_numbers_convert_by_field_type_without_losing_digits() {
    let facade = crate::testing::open();
    let json = r#"[{"_entity":"moqui.test.TestEntity","testId":"N1","testNumberDecimal":12345678901234567890.123456789,
        "testNumberInteger":9007199254740993,"testMedium":1.50}]"#;
    let reader = std::io::BufReader::new(std::io::Cursor::new(json.as_bytes()));
    let loaded = super::json::load_json_reader(&facade, "numbers.json", reader, &LoadOptions::default()).unwrap();
    assert_eq!(loaded, 1);
    let row = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("N1"))
        .one()
        .unwrap()
        .expect("row");
    let decimal = row.get("testNumberDecimal").cloned().unwrap_or(Value::Null);
    assert_eq!(
        decimal,
        Value::Decimal("12345678901234567890.123456789".parse().unwrap()),
        "{decimal:?}"
    );
    assert_eq!(row.get("testNumberInteger"), Some(&Value::I64(9_007_199_254_740_993)));
    assert_eq!(row.get("testMedium").and_then(Value::as_str), Some("1.50"));
}

#[test]
fn the_upsert_is_one_statement_on_mysql_and_postgres() {
    let framework = framework_dir();
    let conf = MNode::parse_file(framework.join("conf/MoquiDefaultConf.xml")).unwrap();
    let dialects = Dialects::load(&conf).unwrap();
    let model = EntityModel::load_directory(&conf, &framework.join("test/entity")).unwrap();
    let entity = model.entity("moqui.test.Foo").unwrap();
    let mysql = dialects.get("mysql").unwrap();
    let sql = insert_or_update(entity, mysql, &["fooId", "fooText"]).unwrap();
    assert!(sql.contains("ON DUPLICATE KEY UPDATE"), "{sql}");
    let postgres = dialects.get("postgres").unwrap();
    let sql = insert_or_update(entity, postgres, &["fooId", "fooText"]).unwrap();
    assert!(sql.contains("ON CONFLICT"), "{sql}");
}

#[test]
fn feed_insert_uses_the_enlisted_connection_and_skips_a_missing_catalog() {
    let script = new_script(false, false);
    let facade = open_with(Arc::new(ScriptDriver {
        script: Arc::clone(&script),
    }));
    facade.begin("moqui.test.Foo", None).unwrap();
    match_rules(&facade, "moqui.test.Foo", "create");
    let tx = facade.transactions_for("moqui.test.Foo").unwrap();
    register_feed_insert(&facade, &tx).unwrap();
    enlist(&tx);
    facade.commit("moqui.test.Foo").unwrap();
    let inserts = script.inserts.lock().expect("inserts");
    assert_eq!(inserts.len(), 1, "{inserts:?}");
    assert_eq!(inserts[0][1], Value::string("DOC1"));
    assert_eq!(inserts[0][2], Value::string("moqui.test.Foo"));
    assert_eq!(inserts[0][3], Value::string("F1"));
    assert_eq!(inserts[0][4], Value::string("index"));
    drop(inserts);
    let held = feed_service_names(&facade);
    assert!(held
        .iter()
        .any(|service| service.receive_service == "index#DataDocuments"));
    assert!(held
        .iter()
        .any(|service| service.delete_service == "delete#DataDocument"));

    facade.set_disable_data_feed(true);
    facade.begin("moqui.test.Foo", None).unwrap();
    match_rules(&facade, "moqui.test.Foo", "create");
    let tx = facade.transactions_for("moqui.test.Foo").unwrap();
    register_feed_insert(&facade, &tx).unwrap();
    enlist(&tx);
    facade.commit("moqui.test.Foo").unwrap();
    assert_eq!(script.inserts.lock().expect("inserts").len(), 1);
    facade.set_disable_data_feed(false);

    facade.set_sim_active(true);
    facade.begin("moqui.test.Foo", None).unwrap();
    match_rules(&facade, "moqui.test.Foo", "delete");
    let tx = facade.transactions_for("moqui.test.Foo").unwrap();
    register_feed_insert(&facade, &tx).unwrap();
    enlist(&tx);
    facade.commit("moqui.test.Foo").unwrap();
    assert_eq!(script.inserts.lock().expect("inserts").len(), 1);
    facade.set_sim_active(false);

    let missing = new_script(true, false);
    let facade = open_with(Arc::new(ScriptDriver {
        script: Arc::clone(&missing),
    }));
    facade.begin("moqui.test.Foo", None).unwrap();
    match_rules(&facade, "moqui.test.Foo", "create");
    let tx = facade.transactions_for("moqui.test.Foo").unwrap();
    register_feed_insert(&facade, &tx).unwrap();
    enlist(&tx);
    facade.commit("moqui.test.Foo").unwrap();
    assert!(missing.inserts.lock().expect("inserts").is_empty());
}

/// As in Java's `EntityDataFeed`, a feed that fails is logged and the business transaction commits; only a savepoint
/// that cannot be rolled back, which leaves the transaction unusable, stops the commit.
#[test]
fn a_failed_feed_insert_does_not_roll_back_the_business_transaction() {
    let script = new_script(false, false);
    script.fail_pending.store(true, Ordering::SeqCst);
    let facade = open_with(Arc::new(ScriptDriver {
        script: Arc::clone(&script),
    }));
    facade.begin("moqui.test.Foo", None).unwrap();
    match_rules(&facade, "moqui.test.Foo", "create");
    let tx = facade.transactions_for("moqui.test.Foo").unwrap();
    register_feed_insert(&facade, &tx).unwrap();
    enlist(&tx);
    facade.commit("moqui.test.Foo").unwrap();
    assert!(script.inserts.lock().expect("inserts").is_empty());

    script.broken_rollback.store(true, Ordering::SeqCst);
    facade.begin("moqui.test.Foo", None).unwrap();
    match_rules(&facade, "moqui.test.Foo", "create");
    let tx = facade.transactions_for("moqui.test.Foo").unwrap();
    register_feed_insert(&facade, &tx).unwrap();
    enlist(&tx);
    let err = facade.commit("moqui.test.Foo").unwrap_err();
    assert!(error_chain(&err).contains("unusable"), "{}", error_chain(&err));
}

#[test]
fn a_missing_table_probe_fails_when_the_savepoint_rollback_fails() {
    let script = new_script(true, false);
    let mut conn = ScriptConn {
        script: Arc::clone(&script),
        deferred: None,
        aborted: false,
    };
    let rows = probe_query(&mut conn, "SELECT * FROM data_feed", &[]).unwrap();
    assert!(rows.is_empty());

    // the savepoint went out behind what was unanswered, so a rollback that fails is taken for an earlier failure:
    // the transaction cannot commit either way
    script.broken_rollback.store(true, Ordering::SeqCst);
    let err = probe_query(&mut conn, "SELECT * FROM data_feed", &[]).unwrap_err();
    assert!(err.to_string().contains("before the data feed failed"), "{err}");
}

fn enlist(tx: &TransactionManager) {
    tx.with_connection(|conn| conn.execute("SELECT 1", &[])).unwrap();
}

#[test]
fn autocommit_match_does_not_insert_on_a_later_commit() {
    let script = new_script(false, false);
    let facade = open_with(Arc::new(ScriptDriver {
        script: Arc::clone(&script),
    }));
    assert!(match_rules(&facade, "moqui.test.Foo", "create").is_empty());
    facade.begin("moqui.test.Foo", None).unwrap();
    let tx = facade.transactions_for("moqui.test.Foo").unwrap();
    register_feed_insert(&facade, &tx).unwrap();
    enlist(&tx);
    facade.commit("moqui.test.Foo").unwrap();
    assert!(script.inserts.lock().expect("inserts").is_empty());
}

fn create_foo(facade: &EntityFacade, id: &str) -> Result<(), Error> {
    let mut value = facade.make_value("moqui.test.Foo")?;
    value.set("fooId", Value::string(id));
    value.create(facade)
}

fn frame_touches() -> usize {
    TOUCHES.with(|touches| touches.borrow().values().map(Vec::len).sum())
}

/// Whether each touch of the open frames keeps its written values.
fn touch_fields_kept() -> Vec<bool> {
    TOUCHES.with(|touches| touches.borrow().values().flatten().map(Touch::keeps_fields).collect())
}

/// plans/archive/TX-Cache.md G3: the touch of an update held in a transaction-cache frame carries the row as it was, as a
/// direct update's does, so an update that changes no document field is not fed.
#[test]
fn a_held_update_touch_carries_the_old_row() {
    let script = new_script(false, false);
    let facade = open_with(Arc::new(ScriptDriver {
        script: Arc::clone(&script),
    }));
    // A first commit loads the feed definitions.
    facade.begin("moqui.test.Foo", None).unwrap();
    create_foo(&facade, "F0").unwrap();
    facade.commit("moqui.test.Foo").unwrap();
    script.foo_stored.store(true, Ordering::SeqCst);
    let tx = facade.transactions_for("moqui.test.Foo").unwrap();
    tx.run(crate::transaction::TransactionAttribute::Cache, None, || {
        let mut value = facade.make_value("moqui.test.Foo")?;
        value.set("fooId", Value::string("F1"));
        value.set("fooText", Value::string("changed"));
        value.update(&facade)?;
        assert!(tx.transaction_cache_active());
        let olds: Vec<bool> =
            TOUCHES.with(|touches| touches.borrow().values().flatten().map(Touch::keeps_old).collect());
        assert_eq!(olds, vec![true], "the held update's touch has the old row");
        Err::<(), _>(Error::new("rolled back"))
    })
    .unwrap_err();
}

/// A transaction-cache frame's commit batch is left for the commit's wait. The feed insert, which runs between them,
/// waits for it before its own statements, and a failure of the batch fails the commit: it is never logged as the
/// feed's and committed past.
#[test]
fn a_held_write_that_fails_at_the_commit_fails_it_through_the_feed_insert() {
    let script = new_script(false, false);
    let facade = open_with(Arc::new(ScriptDriver {
        script: Arc::clone(&script),
    }));
    // A first commit loads the feed definitions.
    facade.begin("moqui.test.Foo", None).unwrap();
    create_foo(&facade, "F0").unwrap();
    facade.commit("moqui.test.Foo").unwrap();
    let pending = script.inserts.lock().expect("inserts").len();
    script.defer_failures.store(true, Ordering::SeqCst);
    script.fail_inserts.store(true, Ordering::SeqCst);
    let tx = facade.transactions_for("moqui.test.Foo").unwrap();
    let failed = tx
        .run(crate::transaction::TransactionAttribute::Cache, None, || {
            create_foo(&facade, "F1")?;
            assert!(tx.transaction_cache_active());
            Ok(())
        })
        .unwrap_err();
    assert!(error_chain(&failed).contains("duplicate key"), "{failed:?}");
    assert_eq!(
        script.inserts.lock().expect("inserts").len(),
        pending,
        "no pending row for a write that failed"
    );
}

#[test]
fn a_failed_first_write_leaves_no_touch_and_feed_names_do_not_grow() {
    let script = new_script(false, true);
    let facade = open_with(Arc::new(ScriptDriver {
        script: Arc::clone(&script),
    }));
    facade.begin("moqui.test.Foo", None).unwrap();
    assert!(create_foo(&facade, "F9").is_err());
    assert_eq!(frame_touches(), 0, "the failed write noted nothing");
    facade.rollback("moqui.test.Foo").unwrap();
    assert_eq!(frame_touches(), 0);
    assert!(script.inserts.lock().expect("inserts").is_empty());

    script.fail_inserts.store(false, Ordering::SeqCst);
    facade.begin("moqui.test.Foo", None).unwrap();
    create_foo(&facade, "F1").unwrap();
    assert_eq!(frame_touches(), 1);
    facade.commit("moqui.test.Foo").unwrap();
    assert_eq!(frame_touches(), 0, "the commit took this frame's touches");
    let ids: Vec<Value> = script
        .inserts
        .lock()
        .expect("inserts")
        .iter()
        .map(|params| params[3].clone())
        .collect();
    assert_eq!(ids, vec![Value::string("F1")], "pending rows only for the written row");

    for id in ["F2", "F3"] {
        facade.begin("moqui.test.Foo", None).unwrap();
        create_foo(&facade, id).unwrap();
        facade.commit("moqui.test.Foo").unwrap();
    }
    assert_eq!(script.inserts.lock().expect("inserts").len(), 3);
    assert_eq!(
        feed_service_names(&facade).len(),
        1,
        "one entry per feed, whatever the commits"
    );
    assert_eq!(frame_touches(), 0);
}

/// The rows of `create_values` are fed as their creates would be: a touch with its values for each row of a document's
/// entity, a pending row for each at the commit; for an entity no document has, one touch without values for them all.
#[test]
fn rows_created_together_are_fed_as_their_creates() {
    let script = new_script(false, false);
    let facade = open_with(Arc::new(ScriptDriver {
        script: Arc::clone(&script),
    }));
    // A first commit loads the feed definitions.
    facade.begin("moqui.test.Foo", None).unwrap();
    create_foo(&facade, "F0").unwrap();
    facade.commit("moqui.test.Foo").unwrap();
    let pending = script.inserts.lock().expect("inserts").len();
    let rows = |entity: &str, field: &str, ids: &[&str]| {
        ids.iter()
            .map(|id| {
                let mut value = facade.make_value(entity).unwrap();
                value.set(field, Value::string(*id));
                value
            })
            .collect::<Vec<_>>()
    };
    facade.begin("moqui.test.Foo", None).unwrap();
    facade
        .create_values("moqui.test.Foo", rows("moqui.test.Foo", "fooId", &["F1", "F2", "F3"]))
        .unwrap();
    assert_eq!(touch_fields_kept(), vec![true, true, true]);
    facade
        .create_values(
            "moqui.test.TestEntity",
            rows("moqui.test.TestEntity", "testId", &["T1", "T2", "T3"]),
        )
        .unwrap();
    assert_eq!(touch_fields_kept(), vec![true, true, true, false]);
    facade.commit("moqui.test.Foo").unwrap();
    let ids: Vec<Value> = script.inserts.lock().expect("inserts")[pending..]
        .iter()
        .map(|params| params[3].clone())
        .collect();
    assert_eq!(ids, ["F1", "F2", "F3"].map(Value::string), "a pending row for each Foo");
}

#[test]
fn feed_definitions_are_read_once_until_one_is_written() {
    let script = new_script(false, false);
    let facade = open_with(Arc::new(ScriptDriver {
        script: Arc::clone(&script),
    }));
    let reads = || script.definition_reads.load(Ordering::SeqCst);
    facade.begin("moqui.test.Foo", None).unwrap();
    create_foo(&facade, "F1").unwrap();
    facade.commit("moqui.test.Foo").unwrap();
    let first = reads();
    assert!(first > 0, "the first commit read the definitions");
    assert_eq!(script.inserts.lock().expect("inserts").len(), 1);

    facade.begin("moqui.test.Foo", None).unwrap();
    create_foo(&facade, "F2").unwrap();
    facade.commit("moqui.test.Foo").unwrap();
    assert_eq!(reads(), first, "the second commit used the kept definitions");
    assert_eq!(script.inserts.lock().expect("inserts").len(), 2);

    // A write to an entity no document reads sets no savepoint and reads nothing, and its touch keeps no values
    // once the definitions are known; a document entity's keeps them.
    let savepoints = script.savepoints.load(Ordering::SeqCst);
    facade.begin("moqui.test.TestEntity", None).unwrap();
    let mut row = facade.make_value("moqui.test.TestEntity").unwrap();
    row.set("testId", Value::string("T1"));
    row.create(&facade).unwrap();
    assert_eq!(touch_fields_kept(), vec![false]);
    facade.commit("moqui.test.TestEntity").unwrap();
    assert_eq!(script.savepoints.load(Ordering::SeqCst), savepoints);
    assert_eq!(reads(), first);
    assert_eq!(script.inserts.lock().expect("inserts").len(), 2);
    facade.begin("moqui.test.Foo", None).unwrap();
    let mut row = facade.make_value("moqui.test.TestEntity").unwrap();
    row.set("testId", Value::string("T2"));
    row.create(&facade).unwrap();
    create_foo(&facade, "F2b").unwrap();
    assert_eq!(touch_fields_kept(), vec![false, true]);
    facade.commit("moqui.test.Foo").unwrap();
    assert_eq!(reads(), first);
    assert_eq!(script.inserts.lock().expect("inserts").len(), 3, "F2b was fed");

    // A definition write, here outside a transaction, makes the next commit read them again.
    let mut feed = facade.make_value("moqui.entity.feed.DataFeed").unwrap();
    feed.set("dataFeedId", Value::string("FEED2"));
    feed.create(&facade).unwrap();
    facade.begin("moqui.test.Foo", None).unwrap();
    create_foo(&facade, "F3").unwrap();
    facade.commit("moqui.test.Foo").unwrap();
    assert!(reads() > first, "the definitions were read again");
    let again = reads();

    // A definition written inside the frame is read from that frame and not kept for others.
    facade.begin("moqui.test.Foo", None).unwrap();
    let mut document = facade.make_value("moqui.entity.document.DataDocument").unwrap();
    document.set("dataDocumentId", Value::string("DOC2"));
    document.create(&facade).unwrap();
    create_foo(&facade, "F4").unwrap();
    facade.commit("moqui.test.Foo").unwrap();
    assert!(reads() > again);
    let after_frame = reads();
    facade.begin("moqui.test.Foo", None).unwrap();
    create_foo(&facade, "F5").unwrap();
    facade.commit("moqui.test.Foo").unwrap();
    assert!(
        reads() > after_frame,
        "the commit of the definition write counts as a write"
    );
    let settled = reads();
    facade.begin("moqui.test.Foo", None).unwrap();
    create_foo(&facade, "F6").unwrap();
    facade.commit("moqui.test.Foo").unwrap();
    assert_eq!(reads(), settled);
}

/// The feed and document definitions are in the default group's database. A commit of another group's database (the
/// content group's of its own) that was the first after a definition write read them from its own connection, where the
/// tables are missing, and kept "no documents" as the current configuration: no later write was fed, with nothing
/// logged, until a definition was written again.
#[test]
fn a_commit_on_another_groups_database_does_not_empty_the_feed_configuration() {
    let script = new_script(false, false);
    let content = new_script(true, false);
    let facade = open_with_content(&script, &content);
    let fed = || script.inserts.lock().expect("inserts").len();
    let create_resource = |id: &str| {
        let mut resource = facade.make_value("moqui.resource.DbResource").unwrap();
        resource.set("resourceId", Value::string(id));
        resource.create(&facade).unwrap();
    };
    let foo_in_transaction = |id: &str| {
        facade.begin("moqui.test.Foo", None).unwrap();
        create_foo(&facade, id).unwrap();
        facade.commit("moqui.test.Foo").unwrap();
    };
    let write_definition = |id: &str| {
        let mut feed = facade.make_value("moqui.entity.feed.DataFeed").unwrap();
        feed.set("dataFeedId", Value::string(id));
        feed.create(&facade).unwrap();
    };

    // the first commit of the process is of the content database alone
    facade.begin("moqui.resource.DbResource", None).unwrap();
    create_resource("R1");
    facade.commit("moqui.resource.DbResource").unwrap();
    foo_in_transaction("F1");
    assert_eq!(fed(), 1, "a write after the content commit is fed");

    // the first after a definition write is of both databases, the content's first
    write_definition("FEED2");
    facade.begin("moqui.test.Foo", None).unwrap();
    create_resource("R2");
    create_foo(&facade, "F2").unwrap();
    facade.commit("moqui.test.Foo").unwrap();
    assert_eq!(fed(), 2, "the transaction's own write is fed");
    foo_in_transaction("F3");
    assert_eq!(fed(), 3);

    // the first after a definition write is a content write with no transaction
    write_definition("FEED3");
    create_resource("R3");
    foo_in_transaction("F4");
    assert_eq!(fed(), 4);

    assert_eq!(
        content.definition_reads.load(Ordering::SeqCst),
        0,
        "the content database is not asked for the definitions"
    );
    assert!(content.inserts.lock().expect("inserts").is_empty());
}

/// A facade in memory with the data feed on.
fn feeding(facade: EntityFacade) -> EntityFacade {
    facade.set_disable_data_feed(false);
    facade
}

fn put(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (name, text) in fields {
        value.set(*name, Value::string(*text));
    }
    value.create(facade).unwrap();
}

/// A real-time feed with the document `document` of `primary`, whose one field is `path`.
fn define_document(facade: &EntityFacade, document: &str, primary: &str, path: &str) {
    put(
        facade,
        "moqui.entity.document.DataDocument",
        &[("dataDocumentId", document), ("primaryEntityName", primary)],
    );
    put(
        facade,
        "moqui.entity.document.DataDocumentField",
        &[
            ("dataDocumentId", document),
            ("fieldSeqId", "01"),
            ("sequenceNum", "1"),
            ("fieldPath", path),
        ],
    );
    put(
        facade,
        "moqui.entity.feed.DataFeed",
        &[("dataFeedId", document), ("dataFeedTypeEnumId", "DTFDTP_RT_PUSH")],
    );
    put(
        facade,
        "moqui.entity.feed.DataFeedDocument",
        &[("dataFeedId", document), ("dataDocumentId", document)],
    );
}

/// The records with a pending row, sorted.
fn pending_records(facade: &EntityFacade) -> Vec<String> {
    let rows = facade
        .find("moqui.entity.feed.DataFeedPending")
        .unwrap()
        .list()
        .unwrap();
    let mut keys: Vec<String> = rows
        .iter()
        .filter_map(|row| row.get("primaryKey").map(moqui_lib::object::to_plain_string))
        .collect();
    keys.sort();
    keys
}

/// What `run` logs on this thread.
fn logged(run: impl FnOnce()) -> Vec<String> {
    let lines = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), run);
    let lines = lines.lock().expect("lines");
    lines.clone()
}

/// A frame of a datasource at REPEATABLE READ reads the definitions as they were when it began. One that committed
/// after a definition was written elsewhere kept those as the current configuration, and no later write was fed.
#[test]
fn a_frame_that_reads_one_snapshot_does_not_keep_old_feed_definitions() {
    let facade = feeding(crate::testing::open_snapshot_reads());
    let entity = "moqui.basic.EnumerationType";
    let tx = facade.transactions_for(entity).unwrap();
    tx.begin(None).unwrap();
    put(&facade, entity, &[("enumTypeId", "SNAP1")]);
    let other = facade.clone();
    std::thread::spawn(move || define_document(&other, "SNAPDOC", "moqui.basic.EnumerationType", "enumTypeId"))
        .join()
        .unwrap();
    tx.commit().unwrap();
    for id in ["SNAP2", "SNAP3"] {
        tx.begin(None).unwrap();
        put(&facade, entity, &[("enumTypeId", id)]);
        tx.commit().unwrap();
    }
    put(&facade, entity, &[("enumTypeId", "SNAP4")]);
    assert_eq!(
        pending_records(&facade),
        ["SNAP1", "SNAP2", "SNAP3", "SNAP4"],
        "the frame's own write, committed after the definition, and the later ones"
    );
}

/// A component can move the definitions to another group, in a database of its own, while `DataFeedPending` stays:
/// they are read where they are.
#[test]
fn definitions_in_another_groups_database_are_read_there() {
    let (dir, _guard) = temp_dir();
    let moved: String = [
        ("DataFeed", "moqui.entity.feed"),
        ("DataFeedDocument", "moqui.entity.feed"),
        ("DataDocument", "moqui.entity.document"),
        ("DataDocumentField", "moqui.entity.document"),
        ("DataDocumentCondition", "moqui.entity.document"),
    ]
    .iter()
    .map(|(name, package)| format!(r#"<extend-entity entity-name="{name}" package="{package}" group="logging"/>"#))
    .collect();
    std::fs::write(dir.join("Moved.xml"), format!("<entities>{moved}</entities>")).unwrap();
    let facade = feeding(crate::testing::open_groups_with_components(
        "logging",
        std::slice::from_ref(&dir),
    ));
    let entity = "moqui.basic.EnumerationType";
    define_document(&facade, "MOVEDDOC", entity, "enumTypeId");
    let tx = facade.transactions_for(entity).unwrap();
    tx.begin(None).unwrap();
    put(&facade, entity, &[("enumTypeId", "MOVED1")]);
    tx.commit().unwrap();
    put(&facade, entity, &[("enumTypeId", "MOVED2")]);
    assert_eq!(pending_records(&facade), ["MOVED1", "MOVED2"]);
}

/// A definition table that is not there is no configuration with no documents: it is warned about once for the
/// definitions as they are, and the next commit looks for it again, by one question to the catalog and no failed read,
/// but not every commit of a second.
#[test]
fn a_missing_definition_table_is_warned_about_and_looked_for_again() {
    let script = new_script(true, false);
    let facade = open_with(Arc::new(ScriptDriver {
        script: Arc::clone(&script),
    }));
    let foo_in_transaction = |id: &str| {
        facade.begin("moqui.test.Foo", None).unwrap();
        create_foo(&facade, id).unwrap();
        facade.commit("moqui.test.Foo").unwrap();
    };
    let warned = |lines: &[String]| {
        lines
            .iter()
            .filter(|line| line.contains("moqui.entity.feed.DataFeed") && line.contains("no table"))
            .count()
    };
    let first = logged(|| foo_in_transaction("F1"));
    assert_eq!(warned(&first), 1, "{first:?}");
    let reads = script.definition_reads.load(Ordering::SeqCst);
    let asked = script.catalog_reads.load(Ordering::SeqCst);
    let later = logged(|| {
        foo_in_transaction("F2");
        create_foo(&facade, "F2b").unwrap();
        assert_eq!(
            script.catalog_reads.load(Ordering::SeqCst),
            asked,
            "looked for a moment ago"
        );
        look_again_now(&facade);
        foo_in_transaction("F3");
        foo_in_transaction("F3b");
    });
    assert_eq!(warned(&later), 0, "{later:?}");
    assert_eq!(script.definition_reads.load(Ordering::SeqCst), reads);
    assert_eq!(script.catalog_reads.load(Ordering::SeqCst), asked + 1);
    assert!(script.inserts.lock().expect("inserts").is_empty());

    // made by another process, which moves no generation here
    script.missing_feed.store(false, Ordering::SeqCst);
    look_again_now(&facade);
    foo_in_transaction("F4");
    create_foo(&facade, "F5").unwrap();
    assert_eq!(script.inserts.lock().expect("inserts").len(), 2);
    let asked = script.catalog_reads.load(Ordering::SeqCst);
    foo_in_transaction("F6");
    assert_eq!(script.catalog_reads.load(Ordering::SeqCst), asked, "found, it is kept");
}

/// A write in the content group's own database is fed once it is committed, when only the values kept at the write can
/// key it: one made before a document of its entity was defined, and committed after, is named in a warning. One made
/// with the feed switched off (a load's `disableDataFeed`) was not to be fed, and is not warned about.
#[test]
fn a_content_write_older_than_its_document_is_warned_about_unless_the_feed_was_off() {
    let facade = feeding(crate::testing::open_groups("content"));
    let resource = "moqui.resource.DbResource";
    let tx = facade.transactions_for(resource).unwrap();
    // the configuration is known, with no document of the entity
    tx.begin(None).unwrap();
    put(&facade, resource, &[("resourceId", "R0")]);
    tx.commit().unwrap();

    let define = |document: &'static str| {
        let other = facade.clone();
        std::thread::spawn(move || define_document(&other, document, "moqui.resource.DbResource", "filename"))
            .join()
            .unwrap();
    };
    let warned = |lines: &[String], document: &str| {
        lines
            .iter()
            .any(|line| line.contains(resource) && line.contains(document) && line.contains("IndexDataFeedDocuments"))
    };
    tx.begin(None).unwrap();
    put(&facade, resource, &[("resourceId", "R1"), ("filename", "one")]);
    define("RESDOC");
    let lines = logged(|| tx.commit().unwrap());
    assert!(warned(&lines, "RESDOC"), "{lines:?}");

    tx.begin(None).unwrap();
    let off = crate::entity::WriteSwitches {
        disable_data_feed: true,
        ..crate::entity::WriteSwitches::default()
    }
    .enter();
    put(&facade, resource, &[("resourceId", "R2"), ("filename", "two")]);
    drop(off);
    let lines = logged(|| tx.commit().unwrap());
    assert!(!lines.iter().any(|line| line.contains(resource)), "{lines:?}");
    assert!(pending_records(&facade).is_empty());
}

/// As Java's `loadEecaRulesAll`: a rule's entity is kept by its full name, a rule for an entity that is not defined is
/// skipped, and an entity's rules with no id come before those with one.
#[test]
fn eca_rule_entities_are_full_names_and_rules_with_no_id_come_first() {
    let facade = open_empty();
    super::add_eca_rules(
        &facade,
        r#"<eecas>
            <eeca id="ShortName" entity="TestEntity" on-create="true"><actions><log message="a"/></actions></eeca>
            <eeca entity="moqui.test.TestEntity" on-create="true"><actions><log message="b"/></actions></eeca>
            <eeca id="Undefined" entity="no.such.Entity" on-create="true"><actions><log message="c"/></actions></eeca>
        </eecas>"#,
    )
    .unwrap();
    let ids: Vec<String> = eca_rules(&facade, "moqui.test.TestEntity")
        .into_iter()
        .map(|rule| rule.id.clone())
        .collect();
    assert_eq!(ids, ["", "ShortName"]);
    assert!(eca_rules(&facade, "no.such.Entity").is_empty());
    facade.begin("moqui.test.TestEntity", None).unwrap();
    let matched = match_rules(&facade, "moqui.test.TestEntity", "create");
    facade.rollback("moqui.test.TestEntity").unwrap();
    assert_eq!(matched, ["", "ShortName"]);
}

#[test]
fn xml_entities_decode_between_text_and_name_the_bad_one() {
    assert_eq!(decode_xml_entities("plain é").unwrap(), "plain é");
    assert_eq!(
        decode_xml_entities("a &lt;b&gt; &amp;&#233;&#x41;é&quot;").unwrap(),
        "a <b> &éAé\""
    );
    let error = |raw: &str| decode_xml_entities(raw).unwrap_err().to_string();
    assert_eq!(error("x &amp y"), "unterminated entity '&amp y'");
    assert_eq!(error("x &nbsp; y"), "unknown entity '&nbsp;'");
}

/// A write recorded without values (made before the feed configuration targeted its entity, as a data load's are) of
/// an entity a document reads through a relationship is fed as the document's primary rows, by their keys, not by the
/// written row's own key, which the delivery would take for a document id it cannot read.
#[test]
fn a_related_write_without_values_is_fed_by_the_documents_primary_keys() {
    let facade = crate::testing::open();
    facade.set_disable_data_feed(false);
    let put = |entity: &str, fields: &[(&str, &str)]| {
        let mut value = facade.make_value(entity).unwrap();
        for (name, text) in fields {
            value.set(*name, Value::string(*text));
        }
        value.create(&facade).unwrap();
    };
    put(
        "moqui.basic.EnumerationType",
        &[("enumTypeId", "FEEDT"), ("description", "a type")],
    );
    put(
        "moqui.basic.Enumeration",
        &[("enumId", "FEEDE1"), ("enumTypeId", "FEEDT")],
    );
    put(
        "moqui.entity.document.DataDocument",
        &[
            ("dataDocumentId", "FEEDDOC"),
            ("primaryEntityName", "moqui.basic.Enumeration"),
            ("indexName", "feedtest"),
        ],
    );
    put(
        "moqui.entity.document.DataDocumentField",
        &[
            ("dataDocumentId", "FEEDDOC"),
            ("fieldSeqId", "01"),
            ("sequenceNum", "1"),
            ("fieldPath", "enumId"),
        ],
    );
    put(
        "moqui.entity.document.DataDocumentField",
        &[
            ("dataDocumentId", "FEEDDOC"),
            ("fieldSeqId", "02"),
            ("sequenceNum", "2"),
            ("fieldPath", "type:description"),
            ("fieldNameAlias", "typeDescription"),
        ],
    );
    put(
        "moqui.entity.feed.DataFeed",
        &[("dataFeedId", "FEEDF"), ("dataFeedTypeEnumId", "DTFDTP_RT_PUSH")],
    );
    put(
        "moqui.entity.feed.DataFeedDocument",
        &[("dataFeedId", "FEEDF"), ("dataDocumentId", "FEEDDOC")],
    );
    let tx = facade.transactions_for("moqui.basic.EnumerationType").unwrap();
    facade.begin("moqui.basic.EnumerationType", None).unwrap();
    let frame = tx.frame_token().unwrap();
    TOUCHES.with(|touches| {
        touches
            .borrow_mut()
            .entry(frame)
            .or_default()
            .push(Touch::without_values("moqui.basic.EnumerationType", "update"));
    });
    tx.with_connection(|conn| insert_pending(&facade, conn, Some(frame)))
        .unwrap();
    let pending: Vec<(String, String)> = facade
        .find("moqui.entity.feed.DataFeedPending")
        .unwrap()
        .eq("dataDocumentId", Value::string("FEEDDOC"))
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| {
            let text = |name: &str| {
                row.get(name)
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            };
            (text("entityName"), text("primaryKey"))
        })
        .collect();
    facade.rollback("moqui.basic.EnumerationType").unwrap();
    assert_eq!(pending, [("moqui.basic.Enumeration".to_string(), "FEEDE1".to_string())]);
}

/// Every `UserSecurityChecks` assert is a security check, which a load's `disableEntityEca` leaves running: those of
/// stored scripts, templates and translations as well as the membership and grant checks
/// (plans/archive/Security-Review-Medium.md SEC-DAT-83).
#[test]
fn every_user_security_checks_assert_is_a_security_check() {
    for actions in [
        "UserSecurityChecks.assertPrivilegedGroupMembership(userGroupId)",
        "UserSecurityChecks.assertSealedPermissionGrant(userPermissionId)",
        "UserSecurityChecks.assertStoredExpression(expression)",
        "UserSecurityChecks.assertStoredTemplate(templateText)",
        "UserSecurityChecks.assertTranslation(localized)",
        "UserSecurityChecks.assertDocumentCondition(fieldPath)",
        // the two rules of a grant that are in a file of their own
        "ec.resource.script(\"component://framework/service/org/moqui/admin/GrantGuard.js\").check('x')",
        "ec.resource.script(\"component://framework/service/org/moqui/admin/GrantRecentAuth.js\").check('x')",
    ] {
        assert!(super::is_security_check(actions), "{actions}");
    }
    assert!(!super::is_security_check(
        "ec.service.sync().name('update#Thing').call()"
    ));
}

/// A load that turns entity ECA rules off keeps the security checks and the authorization history's records
/// (plans/archive/Sealed-Secrets.md §3.10): an import's grants are dated, not shown as there before the history began.
#[test]
fn a_load_switch_keeps_the_security_checks_and_the_authorization_history() {
    assert!(super::is_kept_under_load(
        "UserSecurityChecks.assertSealedPermissionGrant(userPermissionId)"
    ));
    assert!(super::is_kept_under_load(
        "ec.resource.script('component://framework/service/org/moqui/admin/AccessHistory.js').record('moqui.security.ArtifactAuthz', eecaOperation, entityValue, originalValue)"
    ));
    assert!(super::is_kept_under_load(
        "ec.resource.script('component://framework/service/org/moqui/chat/ChatInvites.js').execute('checkMemberEntry', {})"
    ));
    assert!(super::is_kept_under_load(
        "ec.resource.script('component://framework/service/org/moqui/admin/EndpointSecrets.js').moved(entityValue, originalValue, {})"
    ));
    assert!(!super::is_kept_under_load(
        "ec.service.sync().name('update#Thing').call()"
    ));
}

/// SEC-DAT-91: a document read whole and a CSV line are held to the loader's unit size, 64 MiB, whatever the input.
#[test]
fn a_document_read_whole_and_a_csv_line_are_held_to_the_unit_size() {
    use std::io::Read as _;
    let unit = super::pull::MAX_UNIT as u64;
    let mut whole = super::pull::Pull::new(std::io::BufReader::new(std::io::repeat(b'a').take(unit + 1)));
    let refused = whole.read_to_end().unwrap_err();
    assert!(refused.message().contains("larger than"), "{refused}");
    let mut line = super::csv::RecordBound::new(std::io::repeat(b'a').take(unit + 1), b'"');
    assert!(std::io::copy(&mut line, &mut std::io::sink()).is_err());
    // a quoted field of many short lines is one record
    let quoted = std::io::Cursor::new(b"\"".to_vec()).chain(std::io::repeat(b'\n').take(unit + 1));
    let mut quoted = super::csv::RecordBound::new(quoted, b'"');
    assert!(std::io::copy(&mut quoted, &mut std::io::sink()).is_err());
    // short lines, \n or \r alone, are records of their own however many there are
    for end in *b"\n\r" {
        let short = std::io::repeat(b'a')
            .take(10)
            .chain(std::io::repeat(end).take(1))
            .chain(std::io::Cursor::new(
                [b'b'; 10].iter().chain(&[end]).copied().collect::<Vec<u8>>(),
            ));
        let mut lines = super::csv::RecordBound::new(short, b'"');
        assert_eq!(std::io::copy(&mut lines, &mut std::io::sink()).unwrap(), 22);
        let mut many = super::csv::RecordBound::new(std::io::repeat(end).take(unit + 1), b'"');
        assert_eq!(std::io::copy(&mut many, &mut std::io::sink()).unwrap(), unit + 1);
    }
}

/// What a data file would load is told however it is written: what only a comment, the root's type, an escape or an alias
/// changes is there, and what changes nothing is not.
#[test]
fn the_rows_of_a_data_file_are_what_it_loads() {
    let facade = open_empty();
    let rows = |name: &str, text: &str| super::data_rows(Some(&facade), name, text).unwrap();
    let member = r#"<moqui.security.UserGroupMember userGroupId="ADMIN" userId="X"/>"#;
    let file = |kind: &str, body: &str| format!("<entity-facade-xml{kind}>{body}</entity-facade-xml>");
    let plain = rows("a.xml", &file(" type=\"seed\"", member));
    assert_eq!((plain.len(), plain[0].file_type.as_deref()), (1, Some("seed")));
    assert!(rows("a.xml", &file("", &format!("<!-- {member} -->"))).is_empty());
    assert_eq!(
        rows("a.xml", &file(" type=\"none\"", member))[0].file_type.as_deref(),
        Some("none")
    );
    let moved =
        "<moqui.security.UserGroupMember\n  userId='X'\n  userGroupId=\"&#65;DMIN\"></moqui.security.UserGroupMember>";
    assert_eq!(rows("a.xml", &file(" type=\"seed\"", moved)), plain);
    assert_eq!(rows("a.xml", &format!("<seed-data>{member}</seed-data>")), plain);
    assert_eq!(
        rows(
            "a.xml",
            &format!("<entities><entity/><seed-data>{member}</seed-data></entities>")
        ),
        plain
    );
    assert!(rows("a.xml", "<screen><widgets/></screen>").is_empty() && rows("a.sh", member).is_empty());
    // an alias is told by its entity, at the top and for a relationship
    let alias = &rows("a.xml", &file("", "<users userId=\"X\"/>"))[0];
    assert!(
        alias.text.contains("moqui.security.UserAccount") && alias.unknown.is_none(),
        "{alias:?}"
    );
    let within =
        r#"<moqui.agent.AgentConversation conversationId="C"><user userId="X"/></moqui.agent.AgentConversation>"#;
    assert!(rows("a.xml", &file("", within))[0]
        .text
        .contains("<user is moqui.security.UserAccount"));
    assert_eq!(
        rows("a.xml", &file("", "<noSuch a=\"1\"/>"))[0].unknown.as_deref(),
        Some("noSuch")
    );
    assert!(rows("a.xml", &file("", "<my.NewThing a=\"1\"/>"))[0].unknown.is_none());
    // JSON by what its escapes say, and CSV by its entity line
    let json = rows(
        "a.json",
        r#"[{"_dataType": "seed"}, {"_entity": "moqui.sec\u0075rity.UserGroupMember", "userId": "X"}]"#,
    );
    assert!(json[0].text.contains("moqui.security.UserGroupMember") && json[0].file_type.as_deref() == Some("seed"));
    let csv = rows(
        "a.csv",
        "# one\nmoqui.security.UserGroupMember, seed\nuserGroupId,userId\n\"ADMIN\",X\n",
    );
    assert!(
        csv.len() == 1
            && csv[0]
                .text
                .contains("UserGroupMember userGroupId=\"ADMIN\" userId=\"X\""),
        "{csv:?}"
    );
    for (name, text) in [("a.xml", "<entity-facade-xml><a>"), ("a.json", "[{"), ("a.json", "7")] {
        assert!(super::data_rows(None, name, text).is_err(), "{text}");
    }
}

/// The reader that loads and the one that parses a whole document see the same records in a text, however its comments,
/// instructions and sections begin and end: a file is judged by the second and loaded by the first.
#[test]
fn both_xml_readers_see_the_same_records() {
    let facade = open_empty();
    let loaded = |text: &str| -> Option<Vec<String>> {
        let options = LoadOptions::default();
        let load = || super::loader::load_entity_xml_text(&facade, "a.xml", text, &options);
        let (_, result) = super::list_with(load).ok()?;
        let ids = result.values.iter().filter_map(|value| value.get("enumId").cloned());
        Some(ids.map(|id| moqui_lib::object::to_plain_string(&id)).collect())
    };
    let parsed = |text: &str| -> Option<Vec<String>> {
        let rows = super::data_rows(Some(&facade), "a.xml", text).ok()?;
        let id = |row: &super::DataRow| {
            row.text
                .split("enumId=\"")
                .nth(1)?
                .split('"')
                .next()
                .map(str::to_string)
        };
        // what is no entity is a service to the loader, with all that is in it
        Some(rows.iter().filter(|row| row.service.is_none()).filter_map(id).collect())
    };
    let row = |id: usize| format!("<moqui.basic.Enumeration enumId=\"E{id}\"/>");
    for (begins, ends) in [
        ("<!-->", "<!-- -->"),
        ("<!--->", "<!-- -->"),
        ("<?>", "<? ?>"),
        ("<!---->", ""),
    ] {
        let text = format!(
            "<entity-facade-xml>{begins}{}{ends}{}</entity-facade-xml>",
            row(1),
            row(2)
        );
        let seen = loaded(&text);
        let one: &[&str] = if ends.is_empty() { &["E1", "E2"] } else { &["E2"] };
        assert_eq!(
            seen.as_deref(),
            Some(&one.iter().map(ToString::to_string).collect::<Vec<_>>()[..]),
            "{text}"
        );
        assert_eq!(parsed(&text), seen, "{text}");
    }
    let pieces = [
        "<!--",
        "-->",
        "<!-->",
        "<!--->",
        "--->",
        "<!---->",
        "<?",
        "?>",
        "<?>",
        "<?a b?>",
        "<![CDATA[",
        "]]>",
        "-",
        ">",
        "'",
        "\"",
        " ",
        "\n",
        "&amp;",
        "<seed-data>",
        "</seed-data>",
    ];
    let before = [
        "",
        "<?xml version=\"1.0\"?>",
        "<!-- ' -->",
        "<!DOCTYPE a>",
        "<!DOCTYPE a [<!-- ' > -->]>",
        "\u{a0}",
    ];
    // a fixed sequence (xorshift), so a failure comes again
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = |most: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % most as u64).unwrap()
    };
    let mut both = 0;
    for _ in 0..3_000 {
        let mut text = format!("{}<entity-facade-xml>", before[next(before.len())]);
        for id in 0..=next(7) {
            match next(3) {
                0 => text.push_str(&row(id)),
                _ => text.push_str(pieces[next(pieces.len())]),
            }
        }
        text.push_str("</entity-facade-xml>");
        // what the second cannot read is judged as not known
        if let (Some(loaded), Some(parsed)) = (loaded(&text), parsed(&text)) {
            assert_eq!(loaded, parsed, "{text}");
            both += 1;
        }
    }
    assert!(both > 300, "{both} texts were read by both");
}
