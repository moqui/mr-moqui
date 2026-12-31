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
use moqui_core::entity::{
    crypto::{encrypt, CryptConfig},
    field_rw::{open_audit_copy, AuditSide, AUDIT_TOO_LONG},
    EntityFacade,
};

const MILLIS: i64 = 1_704_164_645_600;

/// Where each row of another set went, by its first columns: an id, or the reason it was not written.
struct Went(Vec<Row>);
type Row = (&'static str, &'static str, Result<Vec<&'static str>, &'static str>);

impl Mapper for Went {
    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, _: &Journal) -> Result<Outcome, Error> {
        let key = m.table.key(source)?;
        let part = |value: &Value| match value {
            Value::Timestamp(at) => at.as_microsecond().to_string(),
            value => shared::plain(value),
        };
        let key = key.iter().map(part).collect::<Vec<_>>().join(" ");
        let found = self
            .0
            .iter()
            .find(|(mapping, start, _)| *mapping == m.name && key.starts_with(start));
        Ok(match found.map(|(.., went)| went) {
            Some(Ok(id)) => Outcome::Write {
                key: id.iter().map(|part| Value::string(*part)).collect(),
                row: ValueMap::default(),
            },
            Some(Err(reason)) => Outcome::Failed(reason),
            None => Outcome::Excluded("not-here"),
        })
    }
}

type Tables = Vec<(Table, Vec<ValueMap>)>;

/// The tables of three sets, with the mappings that say where their rows went.
fn others() -> [(Set, Tables); 3] {
    let mapping = |name: &str, entity: &str, table: &Table| Mapping {
        name: name.into(),
        entity: entity.into(),
        role: "primary".into(),
        table: table.clone(),
    };
    let fill = |table: Table, rows: &[String]| {
        let rows = rows.iter().map(|row| named(&table, row)).collect();
        (table, rows)
    };
    let set = |name: &str, mappings| Set {
        snapshot: "frozen".into(),
        revision: name.into(),
        mappings,
    };
    let contacts = shared::table(
        "party_contact_mech",
        "party_id contact_mech_id contact_mech_purpose_id from_date",
        "",
    );
    let contact = |party: &str, micros: i64| {
        format!("party_id={party} contact_mech_id=C contact_mech_purpose_id=Email from_date={micros}")
    };
    let meters = shared::table("asset_meter", "asset_id reading_date", "");
    let leaves = shared::table("employment_leave", "party_relationship_id from_date", "");
    let mut leave = named(&leaves, "party_relationship_id=JOB");
    leave.insert("from_date".into(), Value::Date("2024-01-02".parse().unwrap()));
    let header = shared::table("order_header", "order_id", "");
    let item = shared::table("order_item", "order_id order_item_seq_id", "");
    let at = MILLIS * 1000;
    [
        (
            set(
                "contacts",
                vec![mapping("party_contact_mech", "x.PartyContactMech", &contacts)],
            ),
            vec![fill(
                contacts,
                &[
                    contact("HELD", at),
                    contact("P", at + 7),
                    // two periods that begin in one millisecond: the audit log kept no more
                    contact("TWICE", at + 1),
                    contact("TWICE", at + 2),
                ],
            )],
        ),
        (
            set(
                "assets",
                vec![
                    mapping("asset_meter", "x.AssetMeter", &meters),
                    mapping("employment_leave", "x.EmploymentLeave", &leaves),
                ],
            ),
            vec![
                fill(
                    meters,
                    &[
                        format!("asset_id=A reading_date={at}"),
                        "asset_id=A reading_date=1704164646000000".into(),
                    ],
                ),
                (leaves, vec![leave]),
            ],
        ),
        (
            set(
                "orders",
                vec![
                    mapping("order_header", "mantle.order.OrderHeader", &header),
                    mapping("order_header_seller_2", "mantle.order.OrderHeader", &header),
                    mapping("order_item", "mantle.order.OrderItem", &item),
                    mapping("order_item_seller_2", "mantle.order.OrderItem", &item),
                ],
            ),
            vec![
                fill(header, &["order_id=SPLIT", "order_id=WHOLE"].map(String::from)),
                fill(
                    item,
                    &[
                        "SPLIT order_item_seq_id=01",
                        "SPLIT order_item_seq_id=02",
                        "SPLIT order_item_seq_id=03",
                        "WHOLE order_item_seq_id=01",
                    ]
                    .map(|key| format!("order_id={key}")),
                ),
            ],
        ),
    ]
}

fn went() -> Went {
    Went(vec![
        ("party_contact_mech", "HELD", Err("overlaps")),
        ("party_contact_mech", "P ", Ok(vec!["CONTACT"])),
        ("party_contact_mech", "TWICE C Email 1704164645600001", Ok(vec!["ONE"])),
        ("party_contact_mech", "TWICE", Ok(vec!["TWO"])),
        ("asset_meter", "A 1704164645600", Ok(vec!["METER"])),
        ("asset_meter", "A", Ok(vec!["LATER"])),
        ("employment_leave", "JOB", Ok(vec!["LEAVE"])),
        ("order_header", "SPLIT", Ok(vec!["SPLIT"])),
        ("order_header", "WHOLE", Ok(vec!["WHOLE"])),
        ("order_header_seller_2", "SPLIT", Ok(vec!["SECOND"])),
        ("order_item", "SPLIT 01", Ok(vec!["SPLIT", "01"])),
        ("order_item", "SPLIT 03", Ok(vec!["SPLIT", "03"])),
        ("order_item", "WHOLE 01", Ok(vec!["WHOLE", "01"])),
        ("order_item_seller_2", "SPLIT 02", Ok(vec!["SECOND", "02"])),
        // a charge both sellers share
        ("order_item_seller_2", "SPLIT 03", Ok(vec!["SECOND", "03"])),
    ])
}

/// Run the other sets into `folder`, all but `missing`.
fn record(folder: &Folder, missing: &str, target: &str) {
    for (set, tables) in others() {
        if set.revision == missing {
            continue;
        }
        let path = folder.0.join(format!("{}.db", set.revision));
        let mut j = Journal::open(&path, &set, target, "fixture", !path.exists()).unwrap();
        let mut source = MemorySource::new(tables);
        run(&set, &mut source, &mut j, &mut went(), &mut Sink::default(), 2, |_| {
            Ok(())
        })
        .unwrap();
    }
}

/// An audit row: its id, entity, field and key, then both values.
type Change<'a> = (&'a str, &'a str, &'a str, [&'a str; 3], [&'a str; 2]);

fn source(set: &Set, changes: &[Change<'_>]) -> MemorySource {
    let table = set.mappings[0].table.clone();
    let rows = changes
        .iter()
        .map(|(id, entity, name, key, values)| {
            let mut row = named(
                &table,
                &format!("audit_history_seq_id={id} changed_by_user_id=JO changed_date=9"),
            );
            for (column, text) in ["changed_entity_name", "changed_field_name"].iter().zip([entity, name]) {
                row.insert((*column).into(), Value::string(*text));
            }
            let columns = [
                "pk_primary_value",
                "pk_secondary_value",
                "pk_rest_combined_value",
                "old_value_text",
                "new_value_text",
            ];
            for (column, text) in columns.iter().zip(key.iter().chain(values)) {
                let value = if text.is_empty() {
                    Value::Null
                } else {
                    Value::string(*text)
                };
                row.insert((*column).into(), value);
            }
            row
        })
        .collect();
    let mut tables: Vec<_> = others().into_iter().flat_map(|(_, tables)| tables).collect();
    tables.push((table, rows));
    let sequences = shared::table("sequence_value_item", "seq_name", "seq_num last_updated_stamp");
    tables.push((sequences, vec![]));
    // the source still has a server that the target does not
    let servers = shared::table("email_server", "email_server_id", "");
    let late = named(&servers, "email_server_id=LATE");
    tables.push((servers, vec![late]));
    MemorySource::new(tables)
}

const SERVER: &str = "moqui.basic.email.EmailServer";
/// A key value with quotes, which Java's log does not escape.
const QUOTED: &str = "it's, locale:'x'";

/// A target with one mail server and one translated field.
fn target() -> EntityFacade {
    let facade = moqui_core::testing::open();
    let create = |entity: &str, fields: &[(&str, &str)]| {
        let mut row = facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(*name, Value::string(*value));
        }
        row.create(&facade).unwrap();
    };
    create(SERVER, &[("emailServerId", "KEPT")]);
    let translated = [
        ("entityName", "E"),
        ("fieldName", "f"),
        ("pkValue", QUOTED),
        ("locale", "de"),
    ];
    create("moqui.basic.LocalizedEntityField", &translated);
    facade
}

const CONTACT: &str = "mantle.party.contact.PartyContactMech";
const LEAVE: &str = "mantle.humanres.employment.EmploymentLeave";
const ITEM: &str = "mantle.order.OrderItem";

#[test]
fn history_follows_its_record_to_the_new_key_and_an_old_key_of_no_record_is_marked() {
    let facade = target();
    let folder = Folder::new();
    record(&folder, "", "resumed");
    record(&folder, "", "clean");
    std::fs::write(folder.0.join("files.json"), "not a journal").unwrap();
    let meter = "mantle.product.maintenance.AssetMeter";
    let rest = "contactMechPurposeId:'Email',fromDate:'1704164645600'";
    let quoted = format!("pkValue:'{QUOTED}',locale:'de'");
    let changes: Vec<Change<'_>> = vec![
        ("01", CONTACT, "verifyCode", ["P", "C", rest], ["", "123456"]),
        ("02", CONTACT, "verifyCode", ["GONE", "C", rest], ["1", "2"]),
        ("03", CONTACT, "comments", ["TWICE", "C", rest], ["a", "b"]),
        ("04", CONTACT, "comments", ["HELD", "C", rest], ["a", "b"]),
        (
            "05",
            meter,
            "meterValue",
            ["A", "2024-01-02 03:04:05.6", ""],
            ["1", "2"],
        ),
        (
            "06",
            meter,
            "meterValue",
            ["A", "2024-01-02 03:04:06.0", ""],
            ["1", "2"],
        ),
        (
            "07",
            "mantle.order.OrderHeader",
            "statusId",
            ["SPLIT", "", ""],
            ["a", "b"],
        ),
        ("08", ITEM, "quantity", ["SPLIT", "01", ""], ["1", "2"]),
        ("09", ITEM, "quantity", ["SPLIT", "02", ""], ["1", "2"]),
        ("10", ITEM, "quantity", ["SPLIT", "03", ""], ["1", "2"]),
        ("11", ITEM, "quantity", ["SPLIT", "99", ""], ["1", "2"]),
        ("12", ITEM, "quantity", ["WHOLE", "99", ""], ["1", "2"]),
        ("13", SERVER, "smtpHost", ["KEPT", "", ""], ["a", "b"]),
        (
            "14",
            "moqui.security.UserGroupMember",
            "thruDate",
            ["G", "U", "fromDate:'1'"],
            ["", "2"],
        ),
        (
            "15",
            "UserGroupMember",
            "thruDate",
            ["G", "U", "fromDate:'1'"],
            ["", "2"],
        ),
        // Java prints a date as a date
        ("16", LEAVE, "leaveApproved", ["JOB", "2024-01-02", ""], ["N", "Y"]),
        // a deleted record of a table that kept its keys, one no set has brought yet, and an entity the target lacks
        ("17", SERVER, "smtpHost", ["100000", "", ""], ["a", "b"]),
        ("18", SERVER, "smtpHost", ["LATE", "", ""], ["a", "b"]),
        (
            "19",
            "moqui.example.Example",
            "statusId",
            ["100000", "", ""],
            ["a", "b"],
        ),
        (
            "20",
            "moqui.basic.LocalizedEntityField",
            "localized",
            ["E", "f", &quoted],
            ["a", "b"],
        ),
    ];
    let prepare = || audit::prepare(&facade, None, &folder.0).unwrap();
    let (set, mut mapper) = frozen("java-audit", "frozen", prepare());
    let mut frozen = source(&set, &changes);
    let own = folder.0.join("java-audit.db");
    let open = |target, create| Journal::open(&own, &set, target, "fixture", create).unwrap();
    let mut sink = Sink::default();
    let mut j = open("resumed", true);
    assert!(run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 2, interrupt).is_err());
    drop(j);
    // its own journal is beside the others from now on
    let mut mapper = prepare().1;
    let mut j = open("resumed", false);
    run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 4, |_| Ok(())).unwrap();

    let saved = |id: &str| {
        let key = j.resolve("entity_audit_log", &[Value::string(id)]).unwrap().unwrap();
        sink.rows[&encode(&key).unwrap()].clone()
    };
    let key = |id: &str| {
        let row = saved(id);
        ["pkPrimaryValue", "pkSecondaryValue", "pkRestCombinedValue"].map(|name| shared::text(&row, name).to_string())
    };
    let contact = saved("01");
    assert_eq!(key("01"), ["CONTACT", "", ""]);
    assert_eq!(contact["changedEntityName"], Value::string("x.PartyContactMech"));
    let json = |name: &str| serde_json::from_str::<serde_json::Value>(shared::text(&contact, name)).unwrap();
    assert_eq!(
        json("originalKeyJson"),
        serde_json::json!({"format": "positional-v1", "entity": CONTACT, "primary": "P", "secondary": "C", "rest": rest})
    );
    assert_eq!(
        json("businessIdentityJson"),
        serde_json::json!({"format": "business-v1", "fields": {"partyId": "P", "contactMechId": "C",
            "contactMechPurposeId": "Email", "fromDate": "1704164645600"}})
    );
    // the change stays, with who made it and when, and the code does not
    assert_eq!(contact["changedByUserId"], Value::string("JO"));
    assert!(contact["oldValueText"].is_null());
    for (id, side) in [("01", "newValueText"), ("02", "oldValueText"), ("02", "newValueText")] {
        assert_eq!(saved(id)[side], Value::string("_VALUE_NOT_IMPORTED_"));
    }
    for (id, mark) in [
        ("02", "JH"),
        ("03", "JM"),
        ("10", "JM"),
        ("11", "JH"),
        // also a line deleted from an order that was not divided: its next line can get that number
        ("12", "JH"),
        ("17", "JH"),
        ("19", "JH"),
    ] {
        let [first, second, rest] = key(id);
        assert!(first.starts_with(mark) && first.len() == 38, "{id} {first}");
        assert!(second.is_empty() && rest.is_empty());
        assert!(!saved(id).contains_key("businessIdentityJson"), "{id}");
        assert!(
            shared::text(&saved(id), "originalKeyJson").contains("positional-v1"),
            "{id}"
        );
    }
    assert_eq!(saved("03")["newValueText"], Value::string("b"));
    for (id, expected) in [
        ("05", ["METER", "", ""]),
        ("06", ["LATER", "", ""]),
        // the header's with the order that kept the id, a line's with the order that has the line
        ("07", ["SPLIT", "", ""]),
        ("08", ["SPLIT", "01", ""]),
        ("09", ["SECOND", "02", ""]),
        ("13", ["KEPT", "", ""]),
        ("16", ["LEAVE", "", ""]),
        ("20", ["E", "f", &quoted]),
    ] {
        assert_eq!(key(id), expected, "{id}");
        let moved = matches!(id, "05" | "06" | "09" | "16");
        assert_eq!(saved(id).contains_key("originalKeyJson"), moved, "{id}");
        assert_eq!(
            saved(id)["changedDate"],
            Value::Timestamp(jiff::Timestamp::from_microsecond(9).unwrap())
        );
    }
    assert!(reason(&j, "entity_audit_log", &["04"]).starts_with("[\"party_contact_mech\""));
    assert!(reason(&j, "entity_audit_log", &["18"]).starts_with("[\"email_server\""));
    assert_eq!(reason(&j, "entity_audit_log", &["14"]), "in-java-grants");
    assert_eq!(reason(&j, "entity_audit_log", &["15"]), "review-grant-entity-name");
    drop(j);
    let mut j = open("clean", false);
    let mut clean = Sink::default();
    run(&set, &mut frozen, &mut j, &mut mapper, &mut clean, 50, |_| Ok(())).unwrap();
    assert_eq!(clean.rows, sink.rows);
}

/// A set that is not whole in this target says nothing about the rows still to come.
#[test]
fn history_waits_for_the_set_that_moved_its_record() {
    let facade = moqui_core::testing::open();
    let folder = Folder::new();
    record(&folder, "contacts", "target");
    let rest = "contactMechPurposeId:'Email',fromDate:'1704164645600'";
    let changes: [Change<'_>; 2] = [
        ("1", CONTACT, "comments", ["P", "C", rest], ["a", "b"]),
        ("2", ITEM, "quantity", ["WHOLE", "01", ""], ["1", "2"]),
    ];
    let file = File::new();
    let attempt = |create: bool| {
        let (set, mut mapper) = frozen(
            "java-audit",
            "frozen",
            audit::prepare(&facade, None, &folder.0).unwrap(),
        );
        let mut j = file.open(&set, "target", create);
        run(
            &set,
            &mut source(&set, &changes),
            &mut j,
            &mut mapper,
            &mut Sink::default(),
            2,
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(reason(&j, "entity_audit_log", &["2"]), "written");
        reason(&j, "entity_audit_log", &["1"])
    };
    assert!(attempt(true).starts_with("[\"java-party-contacts\""));
    // begun in this target and stopped, then run on another one only
    let (set, tables) = others().into_iter().next().unwrap();
    let path = folder.0.join("contacts.db");
    let contacts = |target: &str, create: bool, stop: bool| {
        let mut j = Journal::open(&path, &set, target, "fixture", create).unwrap();
        let mut source = MemorySource::new(tables.clone());
        let hook = |m: &Mapping| if stop { interrupt(m) } else { Ok(()) };
        run(&set, &mut source, &mut j, &mut went(), &mut Sink::default(), 2, hook).is_ok()
    };
    assert!(!contacts("target", true, true));
    assert!(contacts("elsewhere", false, false));
    assert!(attempt(false).starts_with("[\"java-party-contacts\""));
    assert!(contacts("target", false, false));
    assert_eq!(attempt(false), "written");
}

#[test]
fn a_secrets_history_is_sealed_for_its_new_row_and_one_that_does_not_open_fails_alone() {
    let facade = target();
    let config = || CryptConfig {
        pass: "isolated-snapshot-test".into(),
        salt: "20201202".into(),
        iterations: 10,
        algorithm: "PBEWithHmacSHA256AndAES_128".into(),
    };
    facade.set_crypt(config(), Vec::new());
    let folder = Folder::new();
    let old = encrypt("private", &config()).unwrap();
    let cut = "A".repeat(4000);
    let changes: [Change<'_>; 3] = [
        ("1", SERVER, "mailPassword", ["KEPT", "", ""], [&old, &cut]),
        ("2", SERVER, "mailPassword", ["KEPT", "", ""], ["", "broken"]),
        ("3", SERVER, "smtpHost", ["KEPT", "", ""], ["", "host"]),
    ];
    let attempt = |crypt: Option<CryptConfig>| {
        let (set, mut mapper) = frozen(
            "java-audit",
            "frozen",
            audit::prepare(&facade, crypt, &folder.0).unwrap(),
        );
        let file = File::new();
        let mut j = file.open(&set, "target", true);
        let mut sink = Sink::default();
        run(
            &set,
            &mut source(&set, &changes),
            &mut j,
            &mut mapper,
            &mut sink,
            3,
            |_| Ok(()),
        )
        .unwrap();
        let reasons = ["1", "2", "3"].map(|id| reason(&j, "entity_audit_log", &[id]));
        let first = j.resolve("entity_audit_log", &[Value::string("1")]).unwrap();
        (reasons, first.map(|key| sink.rows[&encode(&key).unwrap()].clone()))
    };
    let (reasons, row) = attempt(Some(config()));
    assert_eq!(reasons, ["written", "source-decryption", "written"]);
    let row = row.unwrap();
    let (id, sealed) = (
        shared::text(&row, "auditHistorySeqId"),
        shared::text(&row, "oldValueText"),
    );
    let opened = open_audit_copy(&facade, SERVER, "mailPassword", id, AuditSide::Old, &[], sealed).unwrap();
    assert_eq!(opened, "private");
    // Java cut a long ciphertext, which then opens to nothing
    assert_eq!(shared::text(&row, "newValueText"), format!("{AUDIT_TOO_LONG}4000"));
    assert_eq!(attempt(None).0, ["source-key-missing", "source-key-missing", "written"]);
}

/// Java logs a day as the instant it starts where its server is, on either side of UTC; a time stays one.
#[test]
fn a_calendar_days_history_is_its_day_where_the_source_was() {
    let facade = target();
    let folder = Folder::new();
    let rule = "moqui.call.CommsScheduleRule";
    for (zone, at) in [
        ("Pacific/Auckland", "2026-12-30T11:00:00Z"),
        ("America/Los_Angeles", "2026-12-31T08:00:00Z"),
    ] {
        let at: jiff::Timestamp = at.parse().unwrap();
        let at = at.as_millisecond().to_string();
        let changes: [Change<'_>; 2] = [
            ("1", rule, "onDay", ["S", "01", ""], ["", &at]),
            ("2", rule, "lastUpdatedStamp", ["S", "01", ""], ["", &at]),
        ];
        let (set, mut mapper) = frozen(
            "java-audit",
            "frozen",
            audit::prepare(&facade, None, &folder.0).unwrap(),
        );
        let file = File::new();
        let mut j = file.open(&set, "target", true);
        let mut sink = Sink::default();
        let mut from = source(&set, &changes).in_zone(zone);
        run(&set, &mut from, &mut j, &mut mapper, &mut sink, 3, |_| Ok(())).unwrap();
        let saved = |id: &str| {
            let key = j.resolve("entity_audit_log", &[Value::string(id)]).unwrap().unwrap();
            sink.rows[&encode(&key).unwrap()].clone()
        };
        assert_eq!(saved("1")["newValueText"], Value::string("2026-12-31"), "{zone}");
        assert!(saved("1")["oldValueText"].is_null());
        assert_eq!(saved("2")["newValueText"], Value::string(at.as_str()), "{zone}");
    }
}

/// A new set says whether its rows keep their keys, or history would stay with a key nothing has.
#[test]
fn every_table_of_the_registry_is_listed_as_moved_or_keeps_its_keys() {
    const KEPT: &str = "sequence_value_item entity_audit_log user_group_member user_group_permission uom_conversion
        product_price_modify product_price_modify_parameter product_price employment_pay_detail
        invoice invoice_item invoice_party order_item_billing shipment_item_source order_content
        work_effort budget budget_item budget_item_detail budget_party budget_revision
        budget_revision_impact tax_statement return_header return_item
        return_item_billing request requirement asset_receipt asset_issuance physical_inventory
        physical_inventory_count asset_detail product_review subscription payment payment_application acctg_trans
        acctg_trans_entry payment_method_trans communication_event communication_event_party request_comm_event
        work_effort_comm_event order_communication_event communication_event_purpose marketing_campaign
        payment_gateway_response shipment shipment_item shipment_contact_mech shipment_party shipment_route_segment
        shipment_package shipment_package_content shipment_package_route_seg party_acctg_preference payment_gateway_config
        payment_gateway_authorize_net payment_gateway_pay_trace";
    let facade = moqui_core::testing::open();
    let folder = Folder::new();
    for def in SETS.iter().filter(|def| def.name != "java-proof") {
        let agents = agents::mappings().into_iter().map(|m| m.table);
        let mut source = MemorySource::new(
            orders::evidence()
                .into_iter()
                .chain(agents)
                .map(|t| (t, vec![]))
                .collect(),
        );
        let inputs = Inputs {
            snapshot: "frozen",
            target: &facade,
            source: &mut source,
            page_size: 8,
            crypt: None,
            owner_as_of: Some(7),
            content_index: None,
            key_maps: Some(&folder.0),
        };
        let (set, _) = def.prepare(inputs).unwrap();
        let mut moved = audit::MOVED
            .iter()
            .filter(|(name, _)| *name == def.name)
            .flat_map(|(_, tables)| *tables);
        let tables: std::collections::BTreeSet<_> = set.mappings.iter().map(|m| m.table.name.as_str()).collect();
        assert!(moved.all(|table| tables.contains(table)), "{}", def.name);
        for table in tables {
            let moved = audit::MOVED
                .iter()
                .any(|(name, tables)| *name == def.name && tables.contains(&table));
            // the copy sets' tables keep their keys, as their list was reviewed to
            let copied = copy::tables::EARLY
                .iter()
                .chain(&copy::tables::LATE)
                .any(|t| t.table == table);
            let kept = KEPT.split_whitespace().any(|kept| kept == table) || copied;
            // a set that reads a table another set moves, into rows of its own, and moves none of it
            let reads = audit::READS.contains(&(def.name, table));
            assert!(!(reads && moved), "{} {table} is read, not moved", def.name);
            assert!(reads || moved != kept, "{} {table}", def.name);
        }
    }
}

/// The audit reads the journals of the party contacts and of the contact consent beside each other: the consent set
/// reads party_contact_mech but moves none of it, so only java-party-contacts' map is its route.
#[test]
fn a_set_that_reads_a_moved_table_is_not_a_second_route_of_its_history() {
    let facade = moqui_core::testing::open();
    let folder = Folder::new();
    let schema = super::schema_tests::java_schema();
    let source = || MemorySource::new(schema.iter().map(|t| (t.clone(), Vec::new())).collect());
    for name in ["java-party-contacts", "java-contact-consent"] {
        let def = SETS.iter().find(|def| def.name == name).unwrap();
        let (set, _) = def
            .prepare(Inputs {
                snapshot: "frozen",
                target: &facade,
                source: &mut source(),
                page_size: 8,
                crypt: None,
                owner_as_of: None,
                content_index: None,
                key_maps: None,
            })
            .unwrap();
        Journal::open(&folder.0.join(format!("{name}.db")), &set, "t", "fixture", true).unwrap();
    }
    let (mappings, mut mapper) = audit::prepare(&facade, None, &folder.0).unwrap();
    let def = SETS.iter().find(|def| def.name == "java-audit").unwrap();
    let set = Set {
        snapshot: "frozen".into(),
        revision: def.revision.into(),
        mappings,
    };
    let mut j = Journal::open(&folder.0.join("java-audit.db"), &set, "t", "fixture", true).unwrap();
    run(
        &set,
        &mut source(),
        &mut j,
        &mut mapper,
        &mut Sink::default(),
        8,
        |_| Ok(()),
    )
    .unwrap();
}
