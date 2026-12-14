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

use super::*;
use moqui_core::{entity::EntityFacade, resource::blob::blob_id};
use std::path::Path;

const CONTENT: &str = "record";
const AS_OF: i64 = 100;

/// A directory of copied files with its index.
struct Copies(PathBuf);

impl Copies {
    fn new() -> Self {
        Self(moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-copies").unwrap())
    }

    fn add(&self, bytes: &[u8]) -> String {
        let digest = blob_id(bytes);
        std::fs::write(self.0.join(&digest), bytes).unwrap();
        digest
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn entry(table: &str, id: &str, location: &str, sha256: Option<&str>, original: Option<&str>) -> serde_json::Value {
    serde_json::json!({"table": table, "id": id, "location": location, "observedAt": "2026-01-02T00:00:00Z",
        "sha256": sha256, "originalHash": original})
}

fn index(entries: &[serde_json::Value]) -> Vec<u8> {
    serde_json::json!({"snapshot": "frozen", "entries": entries})
        .to_string()
        .into_bytes()
}

/// Organization OWN has the store SHOP, the room ROOM and the asset PRESS; OTHER has SHED.
const FACTS: &[(&str, &[&str])] = &[
    (
        "party_role",
        &[
            "party_id=OTHER role_type_id=OrgInternal",
            "party_id=OWN role_type_id=OrgInternal",
        ],
    ),
    ("party", &["party_id=CLIENT owner_party_id=OWN", "party_id=OWN"]),
    (
        "facility",
        &[
            "facility_id=ROOM owner_party_id=OWN",
            "facility_id=SHED owner_party_id=OTHER",
        ],
    ),
    ("product_store", &["product_store_id=SHOP organization_party_id=OWN"]),
    ("asset", &["asset_id=PRESS owner_party_id=OWN"]),
    ("asset_maintenance", &["asset_maintenance_id=FIX asset_id=PRESS"]),
    ("invoice", &["invoice_id=BILL from_party_id=VENDOR to_party_id=OWN"]),
    (
        "communication_event",
        &["communication_event_id=MAIL from_party_id=CLIENT to_party_id=OWN"],
    ),
    (
        "request",
        &[
            "request_id=ASK product_store_id=SHOP",
            "request_id=BOTH product_store_id=SHOP facility_id=SHED",
        ],
    ),
];

/// A source with these rows by table, the [`FACTS`], and every other table the set reads empty.
fn source(set: &Set, rows: &[(&str, &[&str])]) -> MemorySource {
    let parties = "from_party_id to_party_id override_org_party_id";
    let mut tables = owners::evidence();
    tables.retain(|table| set.mappings.iter().all(|m| m.table.name != table.name));
    tables.extend([
        shared::table("party", "party_id", "owner_party_id"),
        shared::table("invoice", "invoice_id", parties),
        shared::table("payment", "payment_id", parties),
        shared::table("payment_method", "payment_method_id", "owner_party_id"),
        shared::table("agreement", "agreement_id", "organization_party_id"),
        shared::table(
            "communication_event",
            "communication_event_id",
            "from_party_id to_party_id",
        ),
        shared::table("asset_maintenance", "asset_maintenance_id", "asset_id"),
        shared::table(
            "request",
            "request_id",
            "request_type_enum_id product_store_id facility_id root_work_effort_id",
        ),
        shared::table("db_resource", "resource_id", "parent_resource_id filename is_file"),
        shared::table("db_resource_file", "resource_id", "file_data"),
    ]);
    for m in &set.mappings {
        if tables.iter().all(|table| table.name != m.table.name) {
            tables.push(m.table.clone());
        }
    }
    let fill = |table: Table| {
        let found = rows.iter().chain(FACTS).find(|(name, _)| *name == table.name);
        let rows = found.map_or(&[][..], |(_, rows)| *rows);
        let rows = rows.iter().map(|text| named(&table, text)).collect();
        (table, rows)
    };
    MemorySource::new(tables.into_iter().map(fill).collect())
}

/// The target's parents.
fn records() -> Held {
    let record = |entity: &'static str, field: &str, id: &str| {
        (entity, [(field.to_string(), Value::string(id))].into_iter().collect())
    };
    Held(vec![
        record("mantle.party.Party", "partyId", "CLIENT"),
        record("mantle.party.Party", "partyId", "OWN"),
        record("mantle.facility.Facility", "facilityId", "ROOM"),
        record(
            "mantle.product.maintenance.AssetMaintenance",
            "assetMaintenanceId",
            "FIX",
        ),
        record("mantle.account.invoice.Invoice", "invoiceId", "BILL"),
        record("mantle.request.Request", "requestId", "ASK"),
        record("mantle.request.Request", "requestId", "BOTH"),
        record(
            "mantle.party.communication.CommunicationEvent",
            "communicationEventId",
            "MAIL",
        ),
    ])
}

fn prepared<'a>(
    facade: &'a EntityFacade,
    records: &'a Held,
    copies: Option<(&Path, &[u8])>,
) -> (Set, impl Mapper + 'a) {
    let (mappings, _, mapper) = content::prepare("frozen", facade, records, AS_OF, copies).unwrap();
    frozen("java-content", CONTENT, (mappings, mapper))
}

fn target() -> EntityFacade {
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    facade
}

/// The written row of a mapping by its source id.
fn written<'a>(j: &Journal, sink: &'a Sink, mapping: &str, id: &[Value]) -> &'a ValueMap {
    &sink.rows[&encode(&j.resolve(mapping, id).unwrap().unwrap()).unwrap()]
}

#[test]
fn a_files_owner_is_its_records_in_the_source_and_one_conflict_fails_alone() {
    let (facade, records) = (target(), records());
    let (set, mut mapper) = prepared(&facade, &records, None);
    let mut frozen = source(
        &set,
        &[
            ("invoice_content", &["invoice_content_id=1 invoice_id=BILL"]),
            (
                "request_content",
                &[
                    "request_content_id=1 request_id=ASK",
                    "request_content_id=2 request_id=BOTH",
                ],
            ),
            ("facility_content", &["facility_content_id=1 facility_id=ROOM"]),
            (
                "communication_event_content",
                &["communication_event_content_id=1 communication_event_id=MAIL"],
            ),
            (
                "asset_maintenance_content",
                &["asset_maintenance_id=FIX content_date=5"],
            ),
            (
                "party_content",
                &["party_content_id=1 party_id=CLIENT party_content_type_enum_id=PcntUserDefined"],
            ),
        ],
    );
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    let one = [Value::string("1")];
    let fix = [
        Value::string("FIX"),
        Value::Timestamp(jiff::Timestamp::from_microsecond(5).unwrap()),
    ];
    for (mapping, key) in [
        ("invoice_content", &one[..]),
        ("request_content", &one),
        ("facility_content", &one),
        ("asset_maintenance_content", &fix),
        ("party_content", &one),
    ] {
        let row = written(&j, &sink, mapping, key);
        assert_eq!(row["organizationPartyId"].as_str(), Some("OWN"), "{mapping}");
    }
    // a message is between its two parties and has no organization
    let mail = written(&j, &sink, "communication_event_content", &one);
    assert!(mail["organizationPartyId"].is_null());
    assert_eq!(mail["scopeFromPartyId"].as_str(), Some("CLIENT"));
    assert_eq!(reason(&j, "request_content", &["2"]), "owner_conflict");
}

#[test]
fn a_typed_slot_opens_its_supplied_file_and_never_replaces_another() {
    let (facade, records, copies) = (target(), records(), Copies::new());
    facade
        .write_db_resource("dbresource://old/busy.png", b"installed")
        .unwrap();
    let logo = copies.add(b"logo");
    let slot = |id, location| entry("party_content", id, location, Some(&logo), None);
    let raw = index(&[
        slot("1", "https://old.example/logo.png?v=2"),
        slot("2", "dbresource://old/face.png"),
        slot("3", "dbresource://old/busy.png"),
        entry(
            "party_content",
            "4",
            "file:/old/id.png",
            Some(&logo),
            Some(&"0".repeat(64)),
        ),
    ]);
    let (set, mut mapper) = prepared(&facade, &records, Some((&copies.0, &raw)));
    let rows = [
        ("1", "https://old.example/logo.png?v=2"),
        ("2", "dbresource://old/face.png"),
        ("3", "dbresource://old/busy.png"),
        ("4", "file:/old/id.png"),
        ("5", "file:/old/none.png"),
    ]
    .map(|(id, location)| {
        format!(
            "party_content_id={id} party_id=OWN party_content_type_enum_id=PcntLogoImage content_location={location} content_date=5 user_id=JO"
        )
    });
    let mut frozen = source(&set, &[("party_content", &rows.each_ref().map(String::as_str))]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    // the file is put in place before its row, so a run again finds it there
    assert!(run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 5, |_| Ok(())).unwrap();
    let place = "dbresource://mantle/content/party/OWN/content_1/logo.png";
    for (id, location) in [("1", place), ("2", "dbresource://old/face.png")] {
        let row = written(&j, &sink, "party_slots", &[Value::string(id)]);
        assert_eq!(row["contentLocation"].as_str(), Some(location));
        assert_eq!(facade.read_db_resource_bytes(location).unwrap().unwrap(), b"logo");
        let versions = facade.db_resource_version_history(location).unwrap();
        assert_eq!(versions.len(), 1, "an interrupted run writes no second version");
        assert_eq!(versions[0].user_id.as_deref(), Some("JO"));
    }
    assert_eq!(reason(&j, "party_slots", &["3"]), "slot_file_differs");
    assert_eq!(reason(&j, "party_slots", &["4"]), "slot_file_mismatch");
    // no copy was supplied: the slot keeps its location, as before
    let none = written(&j, &sink, "party_slots", &[Value::string("5")]);
    assert_eq!(none["contentLocation"].as_str(), Some("file:/old/none.png"));
    let busy = facade.read_db_resource_bytes("dbresource://old/busy.png").unwrap();
    assert_eq!(busy.unwrap(), b"installed");
}

/// The bytes of an attachment Java kept in its database come from the source, with no entry for it.
#[test]
fn a_stored_file_is_kept_as_an_attachments_bytes_once_java_files_has_run() {
    let (facade, records) = (target(), records());
    let (set, mut mapper) = prepared(&facade, &records, None);
    let mut frozen = source(
        &set,
        &[
            (
                "invoice_content",
                &["invoice_content_id=1 invoice_id=BILL content_location=dbresource://a/bill.pdf"],
            ),
            (
                "db_resource",
                &[
                    "resource_id=1 filename=a is_file=N",
                    "resource_id=2 parent_resource_id=1 filename=bill.pdf is_file=Y",
                ],
            ),
            ("db_resource_file", &["resource_id=2 file_data=paper"]),
        ],
    );
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(reason(&j, "use_invoice_content", &["1"]), "stored_file_not_imported");
    facade.write_db_resource("dbresource://a/bill.pdf", b"paper").unwrap();
    run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    let row = written(&j, &sink, "invoice_content", &[Value::string("1")]);
    assert_eq!(row["importedEvidenceStatus"].as_str(), Some("unverified"));
    assert_eq!(row["contentHash"].as_str(), Some(blob_id(b"paper").as_str()));
    let observed = Value::Timestamp(jiff::Timestamp::from_microsecond(AS_OF).unwrap());
    assert_eq!(row["observedDate"], observed);
}

#[test]
fn an_index_entry_of_no_source_row_stops_the_run_before_it_writes() {
    let (facade, records, copies) = (target(), records(), Copies::new());
    let raw = index(&[
        entry("invoice_content", "1", "x", None, None),
        entry("invoice_content", "MISTYPED", "x", None, None),
    ]);
    let (set, mut mapper) = prepared(&facade, &records, Some((&copies.0, &raw)));
    let rows: &[&str] = &["invoice_content_id=1 invoice_id=BILL content_location=x"];
    let mut frozen = source(&set, &[("invoice_content", rows)]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    let err = run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap_err();
    assert!(err.message().starts_with("1 entries"), "{}", err.message());
    assert!(err.message().contains("MISTYPED") && sink.rows.is_empty());
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_a_copied_file_is_not_followed() {
    let (facade, records, copies, elsewhere) = (target(), records(), Copies::new(), Copies::new());
    let digest = elsewhere.add(b"outside");
    std::os::unix::fs::symlink(elsewhere.0.join(&digest), copies.0.join(&digest)).unwrap();
    let good = copies.add(b"inside");
    let raw = index(&[
        entry("invoice_content", "1", "x", Some(&digest), None),
        entry("invoice_content", "2", "x", Some(&good), None),
    ]);
    let (set, mut mapper) = prepared(&facade, &records, Some((&copies.0, &raw)));
    let rows: &[&str] = &[
        "invoice_content_id=1 invoice_id=BILL content_location=x",
        "invoice_content_id=2 invoice_id=BILL content_location=x",
    ];
    let mut frozen = source(&set, &[("invoice_content", rows)]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    run(&set, &mut frozen, &mut j, &mut mapper, &mut Sink::default(), 2, |_| {
        Ok(())
    })
    .unwrap();
    assert_eq!(
        reason(&j, "use_invoice_content", &["1"]),
        "content_byte_verification_failed"
    );
    assert_eq!(reason(&j, "use_invoice_content", &["2"]), "written");
}
