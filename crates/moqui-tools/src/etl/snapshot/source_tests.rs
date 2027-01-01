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

use std::cmp::Ordering;
use std::path::PathBuf;

use moqui_drivers::embedded::EmbeddedCluster;
use moqui_lib::object::compare_obj;

use super::*;

/// Fixtures supply complete tables, in ascending key order. Validate the order once, including
/// duplicate and absent key parts, then binary search for each checkpoint or dependent key.
pub struct MemorySource {
    pub data: Vec<(Table, Vec<ValueMap>)>,
    verified: BTreeSet<Table>,
    zones: Zones,
}

fn compare(row: &ValueMap, table: &Table, key: &[Value]) -> Result<Ordering, Error> {
    for (part, right) in table.key.iter().zip(key) {
        let left = row.get(part).ok_or_else(|| Error::new("missing key part"))?;
        let cmp = match (left, right) {
            (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
            _ => compare_obj(left, right)?,
        };
        if !cmp.is_eq() {
            return Ok(cmp);
        }
    }
    Ok(Ordering::Equal)
}

impl MemorySource {
    pub fn new(data: Vec<(Table, Vec<ValueMap>)>) -> Self {
        Self {
            data,
            verified: BTreeSet::new(),
            zones: Zones::default(),
        }
    }

    /// The same rows, of a source whose database and server are in this zone.
    pub fn in_zone(mut self, zone: &str) -> Self {
        let zone = jiff::tz::TimeZone::get(zone).unwrap();
        self.zones.database = zone.clone();
        self.zones.server = zone;
        self
    }

    fn rows(&self, table: &Table) -> Result<&[ValueMap], Error> {
        if !self.verified.contains(table) {
            return Err(Error::new("unchecked source fixture"));
        }
        self.data
            .iter()
            .find(|(t, _)| t.schema == table.schema && t.name == table.name)
            .map(|(_, rows)| rows.as_slice())
            .ok_or_else(|| Error::new("missing source fixture"))
    }

    fn seek(&self, table: &Table, key: &[Value]) -> Result<(usize, bool), Error> {
        table.check_key(key)?;
        let rows = self.rows(table)?;
        let (mut lo, mut hi) = (0, rows.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match compare(&rows[mid], table, key)? {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => return Ok((mid, true)),
            }
        }
        Ok((lo, false))
    }
}

fn project(table: &Table, row: &ValueMap) -> ValueMap {
    table
        .columns
        .iter()
        .map(|column| (column.clone(), row.get(column).cloned().unwrap_or(Value::Null)))
        .collect()
}

impl SnapshotSource for MemorySource {
    fn has_table(&mut self, schema: &str, name: &str) -> Result<bool, Error> {
        Ok(self.data.iter().any(|(t, _)| t.schema == schema && t.name == name))
    }
    fn table(&mut self, schema: &str, name: &str, columns: &[String], key: &[String]) -> Result<Table, Error> {
        let (source, rows) = self
            .data
            .iter()
            .find(|(t, _)| t.schema == schema && t.name == name)
            .ok_or_else(|| Error::new(format!("missing fixture {schema}.{name}")))?;
        let fields = if columns.is_empty() {
            source.columns.as_slice()
        } else {
            columns
        };
        if key.is_empty()
            || source.key != key
            || key.iter().any(|part| !fields.contains(part))
            || fields.iter().any(|field| !source.columns.contains(field))
            || fields.iter().collect::<BTreeSet<_>>().len() != fields.len()
        {
            return Err(Error::new("invalid source fixture projection or key"));
        }
        let mut table = source.clone();
        table.columns = fields.to_vec();
        if !self.verified.contains(&table) {
            let mut previous = None;
            for row in rows {
                let key = table.key(row)?;
                if let Some(prior) = previous {
                    if !compare(prior, &table, &key)?.is_lt() {
                        return Err(Error::new("duplicate or unordered source key"));
                    }
                }
                previous = Some(row);
            }
            self.verified.insert(table.clone());
        }
        Ok(table)
    }
    fn page(&mut self, table: &Table, after: Option<&[Value]>, limit: usize) -> Result<Vec<ValueMap>, Error> {
        table.page_bounds(after, limit)?;
        let start = if let Some(key) = after {
            let (i, found) = self.seek(table, key)?;
            i + usize::from(found)
        } else {
            0
        };
        Ok(self.rows(table)?[start..]
            .iter()
            .take(limit)
            .map(|row| project(table, row))
            .collect())
    }
    fn lookup(&mut self, table: &Table, key: &[Value]) -> Result<Option<ValueMap>, Error> {
        let (i, found) = self.seek(table, key)?;
        Ok(if found {
            Some(project(table, &self.rows(table)?[i]))
        } else {
            None
        })
    }
    fn count(&mut self, table: &Table) -> Result<i64, Error> {
        Ok(self.rows(table)?.len() as i64)
    }
    fn zones(&self) -> Zones {
        self.zones.clone()
    }
}

fn sample() -> Table {
    Table {
        schema: "public".into(),
        name: "Period".into(),
        columns: vec!["group".into(), "id".into(), "payload".into()],
        key: vec!["group".into(), "id".into()],
    }
}

fn exercise(source: &mut dyn SnapshotSource) {
    let t = sample();
    assert!(source.table(&t.schema, &t.name, &[], &t.key[..1]).is_err());
    assert!(source.table(&t.schema, &t.name, &t.columns[..1], &t.key).is_err());
    let table = source.table(&t.schema, &t.name, &[], &t.key).unwrap();
    assert_eq!(table, t);
    assert_eq!(source.count(&table).unwrap(), 4);
    assert!(source.page(&table, None, 0).is_err());
    assert!(source.page(&table, None, MAX_PAGE_SIZE + 1).is_err());
    let page = source.page(&table, None, 2).unwrap();
    assert_eq!(page.len(), 2);
    let cursor = table.key(&page[1]).unwrap();
    assert_eq!(cursor, [Value::string("A"), Value::I32(2)]);
    assert!(source.page(&table, Some(&cursor[..1]), 2).is_err());
    assert!(source.lookup(&table, &[Value::string("A"), Value::Null]).is_err());
    let next = source.page(&table, Some(&cursor), 2).unwrap();
    assert_eq!(next.len(), 2);
    assert_eq!(next[0]["id"], Value::I32(3));
    assert_eq!(next[1]["group"], Value::string("B"));
    assert!(source
        .page(&table, Some(&table.key(&next[1]).unwrap()), 2)
        .unwrap()
        .is_empty());
    assert_eq!(source.page(&table, Some(&cursor), 2).unwrap(), next);
    assert_eq!(source.lookup(&table, &cursor).unwrap().as_ref(), Some(&page[1]));
    assert_eq!(page[1]["payload"], Value::Bytes(vec![0xff, 0]));
    assert!(source
        .lookup(&table, &[Value::string("a"), Value::I32(2)])
        .unwrap()
        .is_none());
    let mut changed = table;
    changed.name = "ignored".into();
    assert!(source.page(&changed, None, 1).is_err());
}

#[test]
fn memory_snapshot_contract() {
    let rows = [("A", 1), ("A", 2), ("A", 3), ("B", 1)]
        .into_iter()
        .map(|(group, id)| {
            [
                ("group".to_string(), Value::string(group)),
                ("id".to_string(), Value::I32(id)),
                ("payload".to_string(), Value::Bytes(vec![0xff, 0])),
            ]
            .into_iter()
            .collect()
        })
        .collect();
    exercise(&mut MemorySource::new(vec![(sample(), rows)]));
}

struct Directory(PathBuf);
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn postgres_source_has_a_repeatable_read_only_view_and_requires_the_full_key() {
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = Directory(std::env::temp_dir().join(format!("snapshot-source-{}-{time}", std::process::id())));
    let (_cluster, driver) = EmbeddedCluster::start(&dir.0, 12).unwrap();
    let mut setup = driver.connect().unwrap();
    for sql in [
        r#"CREATE TABLE "Period" ("group" text NOT NULL, id integer NOT NULL, payload bytea, PRIMARY KEY ("group",id))"#,
        r#"INSERT INTO "Period" VALUES ('A',3,NULL), ('A',1,NULL), ('A',2,decode('ff00','hex')), ('B',1,NULL)"#,
        "CREATE TABLE invalid (part text NOT NULL, other integer, UNIQUE(part,other))",
        "CREATE UNIQUE INDEX partial ON invalid (part) WHERE other IS NULL",
        "CREATE UNIQUE INDEX expr ON invalid (lower(part))",
        "CREATE TABLE instants (at_time timestamp(6) PRIMARY KEY)",
        "INSERT INTO instants VALUES ('2012-01-02 00:00:00.123456'), ('2012-01-02 00:00:00.123457')",
    ] {
        setup.execute(sql, &[]).unwrap();
    }
    let mut reader = Reader::connect(Backend::Postgres, &driver).unwrap();
    exercise(&mut reader);
    let t = sample();
    setup
        .execute(r#"INSERT INTO "Period" VALUES ('C',1,NULL)"#, &[])
        .unwrap();
    assert_eq!(reader.count(&t).unwrap(), 4);
    assert!(reader.table("public", "invalid", &[], &["part".into()]).is_err());
    assert!(reader
        .table("public", "invalid", &[], &["part".into(), "other".into()])
        .is_err());
    let instants = reader.table("public", "instants", &[], &["at_time".into()]).unwrap();
    let page = reader.page(&instants, None, 1).unwrap();
    let stamp = instants.key(&page[0]).unwrap();
    let next = reader.page(&instants, Some(&stamp), 1).unwrap();
    assert_ne!(stamp, instants.key(&next[0]).unwrap());
    assert!(reader.connection.execute("DELETE FROM instants", &[]).is_err());
}

#[test]
fn mysql_quotes_projects_and_rechecks_text_comparisons_exactly() {
    let mut t = sample();
    t.name = "t`x".into();
    let sql = Backend::Mysql.select(&t, true, Some(8));
    assert_eq!(sql,"SELECT `group`, `id`, `payload` FROM `public`.`t``x` WHERE (`group`, `id`) > (?, ?) ORDER BY `group`, `id` LIMIT 8");
    let mut row = ValueMap::default();
    row.insert("group".into(), Value::string("A"));
    row.insert("id".into(), Value::I32(7));
    for mismatch in ["a", "A ", "Á"] {
        assert!(!exact_text(&t, &row, &[Value::string(mismatch), Value::I32(7)]));
    }
    let part = |name: Value| DbRow::new(vec![("idx".into(), Value::string("uk")), ("part".into(), name)]);
    assert!(!complete_index(
        &[part(Value::string("group")), part(Value::Null)],
        &["group".into()]
    ));
    assert!(Backend::parse("oracle").is_err());
}

#[test]
fn production_rejects_the_source_before_opening_a_connection() {
    let old = moqui_core::web::TEST_PRODUCTION.replace(Some(true));
    let result = Reader::open(&ConfDb::default());
    moqui_core::web::TEST_PRODUCTION.set(old);
    assert_eq!(result.err().unwrap().message(), crate::NOT_AVAILABLE);
}
