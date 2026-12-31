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

use jiff::tz::TimeZone;

use super::*;

/// A wall time as the source's reader gives it: labelled UTC.
fn wall(text: &str) -> Value {
    let civil: jiff::civil::DateTime = text.parse().unwrap();
    Value::Timestamp(TimeZone::UTC.to_timestamp(civil).unwrap())
}

fn instant(text: &str) -> Value {
    Value::Timestamp(text.parse().unwrap())
}

fn chicago() -> Zones {
    let zone = TimeZone::get("America/Chicago").unwrap();
    Zones {
        database: zone.clone(),
        server: zone,
    }
}

/// Contact periods with starts and ends on both changes of 2024 in Chicago: March 10 skips 02:00 to 03:00 and November 3
/// repeats 01:00 to 02:00. `starts` are their walls, in key order.
fn contacts(starts: &[(&str, Option<&str>)]) -> (Table, MemorySource) {
    let table = shared::table(
        "party_contact_mech",
        "party_id contact_mech_id contact_mech_purpose_id from_date",
        "thru_date",
    );
    let rows = starts
        .iter()
        .map(|(start, end)| {
            let mut row = named(&table, "party_id=P contact_mech_id=C contact_mech_purpose_id=Email");
            row.insert("from_date".into(), wall(start));
            row.insert("thru_date".into(), end.map_or(Value::Null, wall));
            row
        })
        .collect();
    (table.clone(), MemorySource::new(vec![(table, rows)]))
}

#[test]
fn a_source_in_a_named_zone_reads_its_walls_as_instants_across_both_changes() {
    let (table, memory) = contacts(&[
        ("2024-03-10T01:30", Some("2024-03-10T02:30")),
        ("2024-03-10T03:30", None),
        ("2024-11-03T00:30", None),
        ("2024-11-03T01:30", Some("2024-11-03T01:45")),
        ("2024-11-03T02:30", None),
    ]);
    let mut source = Converting::new(memory, chicago());
    let table = source.table("public", &table.name, &table.columns, &table.key).unwrap();
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    let mut after = None;
    // one row a page: each next page starts after a key given back in the database's zone
    while let Some(row) = source.page(&table, after.as_deref(), 1).unwrap().pop() {
        starts.push(row["from_date"].clone());
        ends.push(row["thru_date"].clone());
        let key = table.key(&row).unwrap();
        assert_eq!(source.lookup(&table, &key).unwrap().as_ref(), Some(&row));
        after = Some(key);
    }
    assert_eq!(
        starts,
        [
            // CST before the spring change, CDT after it
            "2024-03-10T07:30:00Z",
            "2024-03-10T08:30:00Z",
            "2024-11-03T05:30:00Z",
            // the repeated hour is the later, standard time instant, as Java's driver read it
            "2024-11-03T07:30:00Z",
            "2024-11-03T08:30:00Z",
        ]
        .map(instant)
    );
    // a wall the spring change skips, outside a key, is read as Java read it: at the offset before the change
    assert_eq!(ends[0], instant("2024-03-10T08:30:00Z"));
    assert_eq!(ends[3], instant("2024-11-03T07:45:00Z"));
    // each row with a value of the repeated hour is counted once, however often it is read, for the operator
    let repeated = source.repeated();
    assert_eq!(
        repeated,
        [
            ("party_contact_mech".to_string(), "from_date".to_string(), 1),
            ("party_contact_mech".to_string(), "thru_date".to_string(), 1),
        ]
    );
    // a key the source does not hold is not found, however it is given
    let mut gone = table.key(&source.page(&table, None, 1).unwrap()[0]).unwrap();
    gone[3] = instant("2024-03-10T07:31:00Z");
    assert!(source.lookup(&table, &gone).unwrap().is_none());
}

#[test]
fn a_skipped_wall_in_a_key_stops_the_reader_and_a_utc_source_is_unchanged() {
    let (table, memory) = contacts(&[("2024-03-10T02:30", None)]);
    let mut source = Converting::new(memory, chicago());
    let table = source.table("public", &table.name, &table.columns, &table.key).unwrap();
    let said = source.page(&table, None, 5).unwrap_err().message().to_string();
    assert!(said.contains("from_date") && said.contains("America/Chicago"), "{said}");
    // in UTC the reader gives the walls as they are
    let (table, memory) = contacts(&[("2024-03-10T02:30", Some("2024-11-03T01:30"))]);
    let mut utc = Converting::new(memory, Zones::default());
    let table = utc.table("public", &table.name, &table.columns, &table.key).unwrap();
    let row = utc.page(&table, None, 5).unwrap().pop().unwrap();
    assert_eq!(row["from_date"], wall("2024-03-10T02:30"));
    assert_eq!(row["thru_date"], wall("2024-11-03T01:30"));
    assert!(utc.repeated().is_empty());
}

/// The audit log of the contacts: each start's epoch milliseconds, as Java kept the instant it had then, and the meter
/// readings' starts printed by a server in `server`.
fn audited(starts: &[&str], kept: &[&str], server: &TimeZone) -> MemorySource {
    let (_, mut memory) = contacts(&starts.iter().map(|start| (*start, None)).collect::<Vec<_>>());
    let meters = shared::table("asset_meter", "asset_id reading_date", "");
    let log = shared::table(
        "entity_audit_log",
        "audit_history_seq_id",
        "changed_entity_name pk_primary_value pk_secondary_value pk_rest_combined_value",
    );
    let mut rows = Vec::new();
    let mut readings = Vec::new();
    for (n, (start, at)) in starts.iter().zip(kept).enumerate() {
        let at: jiff::Timestamp = at.parse().unwrap();
        let rest = format!("contactMechPurposeId:'Email',fromDate:'{}'", at.as_millisecond());
        let mut row = named(
            &log,
            &format!("audit_history_seq_id={n:03}a changed_entity_name=PartyContactMech"),
        );
        for (column, text) in log.columns[2..].iter().zip(["P", "C", &rest]) {
            row.insert(column.clone(), Value::string(text));
        }
        rows.push(row);
        let printed = server.to_datetime(at).strftime("%Y-%m-%d %H:%M:%S%.3f").to_string();
        let mut row = named(
            &log,
            &format!("audit_history_seq_id={n:03}b changed_entity_name=AssetMeter pk_primary_value=A"),
        );
        row.insert("pk_secondary_value".into(), Value::string(printed));
        rows.push(row);
        let mut reading = named(&meters, "asset_id=A");
        reading.insert("reading_date".into(), wall(start));
        readings.push(reading);
    }
    memory.data.push((log, rows));
    memory.data.push((meters, readings));
    memory
}

#[test]
fn the_zone_check_compares_a_converted_source_in_its_own_zones() {
    let zone = chicago().database;
    // the first of the repeated hour, as Java had it when it wrote the row: the column reads as the second
    let starts = ["2024-03-10T03:30:00.123", "2024-11-03T01:30:00.456"];
    let kept = ["2024-03-10T08:30:00.123Z", "2024-11-03T06:30:00.456Z"];
    let mut source = Converting::new(audited(&starts, &kept, &zone), chicago());
    assert_eq!(check_time_zone(&mut source, 3).unwrap(), 4);
    // read as UTC, or in the wrong zone, the same source is refused as before
    let said = check_time_zone(&mut audited(&starts, &kept, &zone), 3).unwrap_err();
    assert!(
        said.message().contains("-05:00") || said.message().contains("-06:00"),
        "{said}"
    );
    let denver = Zones {
        database: TimeZone::get("America/Denver").unwrap(),
        server: zone,
    };
    let said = check_time_zone(
        &mut Converting::new(audited(&starts, &kept, &chicago().server), denver),
        3,
    );
    assert!(said.unwrap_err().message().contains("+01:00"));
}

/// The audit log's keys were printed by Java's server in its zone, and are read back in it.
#[test]
fn audit_keys_print_and_parse_in_the_servers_zone() {
    let server = chicago().server;
    let at = instant("2024-11-03T07:30:00.6Z");
    let printed = audit::printed(&at, &server);
    assert_eq!(printed, "2024-11-03 01:30:00.6");
    // the repeated hour parses as the later instant, as the reader takes a column
    assert_eq!(audit::parsed(&printed, "Timestamp", &server), Some(at.clone()));
    assert_eq!(audit::printed(&at, &TimeZone::UTC), "2024-11-03 07:30:00.6");
    assert_eq!(audit::parsed("1730619000600", "Timestamp", &server), Some(at));
}

/// A source whose catalog, as a database's, says which columns of a projection keep no zone.
struct Catalog(MemorySource, &'static [&'static str]);

impl SnapshotSource for Catalog {
    fn has_table(&mut self, schema: &str, table: &str) -> Result<bool, Error> {
        self.0.has_table(schema, table)
    }
    fn table(&mut self, schema: &str, table: &str, columns: &[String], key: &[String]) -> Result<Table, Error> {
        self.0.table(schema, table, columns, key)
    }
    fn page(&mut self, table: &Table, after: Option<&[Value]>, limit: usize) -> Result<Vec<ValueMap>, Error> {
        self.0.page(table, after, limit)
    }
    fn lookup(&mut self, table: &Table, key: &[Value]) -> Result<Option<ValueMap>, Error> {
        self.0.lookup(table, key)
    }
    fn count(&mut self, table: &Table) -> Result<i64, Error> {
        self.0.count(table)
    }
    fn zoneless(&mut self, table: &Table) -> Result<std::collections::BTreeSet<String>, Error> {
        Ok(table
            .columns
            .iter()
            .filter(|c| self.1.contains(&c.as_str()))
            .cloned()
            .collect())
    }
}

/// A preflight that reads a few columns of a table first does not leave the set's whole projection unconverted.
#[test]
fn each_projection_of_a_table_converts_all_of_its_zoneless_columns() {
    let (table, memory) = contacts(&[("2024-01-10T12:00", Some("2024-01-11T12:00"))]);
    let mut source = Converting::new(Catalog(memory, &["from_date", "thru_date"]), chicago());
    let narrow = source.table("public", &table.name, &table.key, &table.key).unwrap();
    assert_eq!(
        source.page(&narrow, None, 5).unwrap()[0]["from_date"],
        instant("2024-01-10T18:00:00Z")
    );
    let full = source.table("public", &table.name, &table.columns, &table.key).unwrap();
    let row = source.page(&full, None, 5).unwrap().pop().unwrap();
    assert_eq!(row["from_date"], instant("2024-01-10T18:00:00Z"));
    assert_eq!(row["thru_date"], instant("2024-01-11T18:00:00Z"));
}
