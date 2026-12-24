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

use moqui_lib::object::Value;

use super::{DataFileType, EntityDataWriter};
use crate::entity::load_feed::{load_entity_data, LoadOptions};
use crate::entity::EntityFacade;
use crate::hooks::viewer::as_user;

struct DirGuard(PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_dir() -> (PathBuf, DirGuard) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("moqui-writer-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    (path.clone(), DirGuard(path))
}

/// `rows` test entity rows, more than one chunk, and two `Foo` rows.
fn seeded(rows: usize) -> EntityFacade {
    let facade = crate::testing::open();
    for index in 0..rows {
        let mut row = facade.make_value("moqui.test.TestEntity").unwrap();
        row.set("testId", Value::string(format!("T{index:04}")));
        row.set("testMedium", Value::string(format!("medium <{index}>")));
        row.create(&facade).unwrap();
    }
    for id in ["F1", "F2"] {
        let mut row = facade.make_value("moqui.test.Foo").unwrap();
        row.set("fooId", Value::string(id));
        row.create(&facade).unwrap();
    }
    facade
}

fn count(facade: &EntityFacade, entity: &str) -> i64 {
    facade.find(entity).unwrap().count().unwrap()
}

#[test]
fn zip_directory_streams_each_entity_and_loads_back() {
    let source = seeded(1203);
    let (dir, _guard) = temp_dir();
    let zip_path = dir.join("export.zip");
    let zip_name = zip_path.to_str().unwrap();
    let mut writer = EntityDataWriter::new(&source);
    writer
        .entity_name("moqui.test.TestEntity")
        .entity_name("moqui.test.Foo")
        .entity_name("moqui.basic.Enumeration");
    assert_eq!(writer.zip_directory("data", zip_name).unwrap(), 1205);

    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
    let names: Vec<String> = archive.file_names().map(|name| name.unwrap().into_owned()).collect();
    assert_eq!(
        names,
        ["data/moqui.test.TestEntity.xml", "data/moqui.test.Foo.xml"],
        "no entry for an entity without records"
    );
    assert_eq!(
        archive.by_index(0).unwrap().compression(),
        zip::CompressionMethod::Deflated
    );

    let target = crate::testing::open();
    let loaded = load_entity_data(&target, zip_name, &LoadOptions::default()).unwrap();
    assert_eq!(loaded.records, 1205);
    assert_eq!(count(&target, "moqui.test.TestEntity"), 1203);
    assert_eq!(count(&target, "moqui.test.Foo"), 2);
    let last = target
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("T1202"))
        .one()
        .unwrap()
        .expect("last row");
    assert_eq!(last.get("testMedium").and_then(Value::as_str), Some("medium <1202>"));

    // A zip that is there already is a message error and is left as it was.
    let before = std::fs::read(&zip_path).unwrap();
    assert_eq!(writer.zip_directory("data", zip_name).unwrap(), 0);
    assert_eq!(std::fs::read(&zip_path).unwrap(), before);
}

/// A view's columns are its aliases, as Java's `getAllFieldNames`; with table column names, an alias's column is its
/// name underscored.
#[test]
fn a_csv_of_a_view_has_a_column_per_alias() {
    let source = crate::testing::open();
    let mut kind = source.make_value("moqui.basic.EnumerationType").unwrap();
    kind.set("enumTypeId", Value::string("CsvType"));
    kind.set("description", Value::string("Csv type"));
    kind.create(&source).unwrap();
    let mut row = source.make_value("moqui.basic.Enumeration").unwrap();
    row.set("enumId", Value::string("CsvOne"));
    row.set("enumTypeId", Value::string("CsvType"));
    row.set("description", Value::string("Csv one"));
    row.create(&source).unwrap();

    let mut writer = EntityDataWriter::new(&source);
    writer
        .entity_name("moqui.basic.EnumerationAndType")
        .file_type(DataFileType::Csv)
        .filter_map(BTreeMap::from([("enumTypeId".to_string(), Value::string("CsvType"))]));
    let (csv, written) = writer.text().unwrap();
    assert_eq!(written, 1, "{csv}");
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines[0], "moqui.basic.EnumerationAndType,export,enumId", "{csv}");
    let header: Vec<&str> = lines[1].split(',').collect();
    let at = |name: &str| {
        header
            .iter()
            .position(|column| *column == name)
            .unwrap_or_else(|| panic!("no {name} in {csv}"))
    };
    let cells: Vec<&str> = lines[2].split(',').collect();
    assert_eq!(cells[at("enumId")], "CsvOne", "{csv}");
    assert_eq!(cells[at("typeDescription")], "Csv type", "{csv}");

    let mut writer = EntityDataWriter::new(&source);
    writer
        .entity_name("moqui.basic.EnumerationAndType")
        .file_type(DataFileType::Csv)
        .table_column_names(true)
        .filter_map(BTreeMap::from([("enumTypeId".to_string(), Value::string("CsvType"))]));
    let (csv, _) = writer.text().unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert!(lines[0].ends_with(",export,ENUM_ID"), "{csv}");
    let header: Vec<&str> = lines[1].split(',').collect();
    assert!(
        header.contains(&"ENUM_TYPE_ID") && header.contains(&"TYPE_DESCRIPTION"),
        "{csv}"
    );
}

/// v5.0.0-1.2.10 (docs/security/proofs/V1-Encoding-and-Sanitization.md): an entity CSV written for a person starts no formula
/// in a cell, and one written to load back, the default, has the text as it is stored.
#[test]
fn a_csv_for_a_person_starts_no_formula_and_one_to_load_back_is_as_stored() {
    let source = seeded(0);
    let mut row = source.make_value("moqui.basic.Enumeration").unwrap();
    row.set("enumId", Value::string("CsvFormula"));
    row.set("description", Value::string("=1+1"));
    row.set("optionValue", Value::string("-12.50"));
    row.create(&source).unwrap();
    let csv = |guard: bool| {
        let mut writer = EntityDataWriter::new(&source);
        writer
            .entity_name("moqui.basic.Enumeration")
            .file_type(DataFileType::Csv)
            .formula_guard(guard)
            .filter_map(BTreeMap::from([("enumId".to_string(), Value::string("CsvFormula"))]));
        writer.text().unwrap().0
    };
    assert!(
        csv(true).contains(",'=1+1,") && csv(true).contains("-12.50"),
        "{}",
        csv(true)
    );
    assert!(
        csv(false).contains(",=1+1,") && !csv(false).contains('\''),
        "{}",
        csv(false)
    );
}

#[test]
fn text_files_and_a_zip_file_hold_every_record() {
    let source = seeded(600);
    let (dir, _guard) = temp_dir();

    let mut writer = EntityDataWriter::new(&source);
    writer.entity_name("moqui.test.TestEntity").file_type(DataFileType::Csv);
    let (csv, written) = writer.text().unwrap();
    assert_eq!(written, 600);
    assert_eq!(csv.lines().count(), 602, "two header lines, then a line per record");

    let json_path = dir.join("rows.json");
    let mut writer = EntityDataWriter::new(&source);
    writer
        .entity_name("moqui.test.TestEntity")
        .entity_name("moqui.test.Foo");
    assert_eq!(writer.file(json_path.to_str().unwrap()).unwrap(), 602);
    let target = crate::testing::open();
    let loaded = load_entity_data(&target, json_path.to_str().unwrap(), &LoadOptions::default()).unwrap();
    assert_eq!(loaded.records, 602);

    let tables = dir.join("tables");
    let mut writer = EntityDataWriter::new(&source);
    writer
        .entity_name("moqui.test.Foo")
        .entity_name("moqui.basic.Enumeration");
    assert_eq!(writer.directory(tables.to_str().unwrap()).unwrap(), 2);
    assert!(tables.join("moqui.test.Foo.xml").exists());
    assert!(!tables.join("moqui.basic.Enumeration.xml").exists());

    let zip_path = dir.join("one.zip");
    let mut writer = EntityDataWriter::new(&source);
    writer.entity_name("moqui.test.TestEntity");
    assert_eq!(writer.zip_file("rows.xml", zip_path.to_str().unwrap()).unwrap(), 600);
    let target = crate::testing::open();
    let loaded = load_entity_data(&target, zip_path.to_str().unwrap(), &LoadOptions::default()).unwrap();
    assert_eq!(loaded.records, 600);
}

/// As Java's writer, an XML record count takes in the nested dependent records, and JSON counts each top record
/// once; a file or directory whose parent is not there is not written, as Java's `createNewFile` and `mkdir`.
#[test]
fn xml_counts_dependents_and_a_missing_parent_is_not_made() {
    let source = crate::testing::open();
    let create = |entity: &str, pairs: &[(&str, &str)]| {
        let mut row = source.make_value(entity).unwrap();
        for (name, value) in pairs {
            row.set(*name, Value::string(*value));
        }
        row.create(&source).unwrap();
    };
    create("moqui.basic.EnumerationType", &[("enumTypeId", "T1")]);
    create("moqui.basic.Enumeration", &[("enumId", "E1"), ("enumTypeId", "T1")]);
    create("moqui.basic.Enumeration", &[("enumId", "E2"), ("enumTypeId", "T1")]);
    let mut writer = EntityDataWriter::new(&source);
    writer.entity_name("moqui.basic.EnumerationType").dependent_levels(1);
    let (xml, written) = writer.text().unwrap();
    assert!(xml.contains("E2"), "{xml}");
    assert_eq!(written, 3);
    writer.file_type(DataFileType::Json);
    assert_eq!(writer.text().unwrap().1, 1);

    let (dir, _guard) = temp_dir();
    let nested = dir.join("missing/rows.xml");
    assert_eq!(writer.file(nested.to_str().unwrap()).unwrap(), 0);
    assert!(!dir.join("missing").exists());
    let deep = dir.join("missing/tables");
    assert_eq!(writer.directory(deep.to_str().unwrap()).unwrap(), 0);
    assert!(!dir.join("missing").exists());
    let zip = dir.join("made/rows.zip");
    assert_eq!(writer.zip_file("rows.json", zip.to_str().unwrap()).unwrap(), 1);
}

/// SEC-DAT-06: an export holds decrypted fields, so its file is this user's alone (`0600`) and the directories made for
/// it `0700`, whatever the process umask.
#[cfg(unix)]
#[test]
fn an_export_file_and_its_new_directories_are_this_user_s_alone() {
    use std::io::Write as _;
    use std::os::unix::fs::PermissionsExt as _;
    let (dir, _guard) = temp_dir();
    let path = dir.join("made/below/rows.zip");
    super::write_new(&path, true, |out| {
        out.write_all(b"rows")
            .map_err(|err| moqui_lib::error::Error::new(err.to_string()))
    })
    .unwrap();
    let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&dir.join("made")), 0o700);
    assert_eq!(mode(&dir.join("made/below")), 0o700);
}

fn crypt(pass: &str) -> crate::entity::crypto::CryptConfig {
    crate::entity::crypto::CryptConfig {
        pass: pass.to_string(),
        salt: "20201202".to_string(),
        iterations: 10,
        algorithm: "PBEWithHmacSHA256AndAES_128".to_string(),
    }
}

/// A database holding one encrypted field, under `pass`.
fn secret_held(pass: &str) -> EntityFacade {
    let facade = crate::testing::open();
    facade.set_crypt(crypt(pass), Vec::new());
    let mut foo = facade.make_value("moqui.test.Foo").unwrap();
    foo.set("fooId", Value::string("S1"));
    foo.create(&facade).unwrap();
    let mut secret = facade.make_value("moqui.test.TestSecret").unwrap();
    secret.set("fooId", Value::string("S1"));
    secret.set("secretText", Value::string("the plain secret"));
    secret.create(&facade).unwrap();
    facade
}

/// An export and a snapshot hold no plaintext of an encrypted field (§4 S5, plans/archive/Sealed-Secrets.md §3.10): a file
/// leaves it out; a full backup carries the `v2` text it is stored as, which loads back into the same keyring and row,
/// and is refused, naming the field, by another keyring.
#[test]
fn an_export_and_a_backup_hold_no_plaintext_of_an_encrypted_field() {
    let facade = secret_held("pass-one");
    let mut writer = EntityDataWriter::new(&facade);
    writer.entity_name("moqui.test.TestSecret");
    let (file, _) = writer.text().unwrap();
    assert!(!file.contains("the plain secret") && !file.contains("v2:"), "{file}");
    writer.full(true);
    let (backup, _) = writer.text().unwrap();
    assert!(!backup.contains("the plain secret"), "{backup}");
    assert!(backup.contains("v2:"), "{backup}");

    // a real load takes the carried text only where it opens: this keyring, this record; never sealed again as text
    let (dir, _guard) = temp_dir();
    let load = |facade: &EntityFacade, name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        // this crate has no service facade for the store path: dummy foreign keys take create-or-update
        let options = LoadOptions {
            dummy_fks: true,
            ..LoadOptions::default()
        };
        load_entity_data(facade, path.to_str().unwrap(), &options)
    };
    facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("S1"))
        .one()
        .unwrap()
        .unwrap()
        .delete(&facade)
        .unwrap();
    load(&facade, "same.xml", &backup).unwrap();
    let read = |facade: &EntityFacade, id: &str| {
        facade
            .find("moqui.test.TestSecret")
            .unwrap()
            .eq("fooId", Value::string(id))
            .use_cache(false)
            .one()
            .unwrap()
            .and_then(|row| row.get("secretText").and_then(Value::as_str).map(str::to_string))
    };
    assert_eq!(read(&facade, "S1").as_deref(), Some("the plain secret"));

    let mut foo = facade.make_value("moqui.test.Foo").unwrap();
    foo.set("fooId", Value::string("S2"));
    foo.create(&facade).unwrap();
    let moved = load(&facade, "moved.xml", &backup.replace("\"S1\"", "\"S2\"")).unwrap_err();
    assert!(
        crate::entity::load_feed::error_chain(&moved).contains("secretText"),
        "{moved}"
    );
    assert_eq!(read(&facade, "S2"), None);

    let other = secret_held("pass-two");
    let foreign = load(&other, "foreign.xml", &backup).unwrap_err();
    assert!(
        crate::entity::load_feed::error_chain(&foreign).contains("secretText"),
        "{foreign}"
    );
    assert_eq!(read(&other, "S1").as_deref(), Some("the plain secret"));
}

/// A sync partner's replica and an entity REST answer hold no plaintext of an encrypted field, and neither decrypts
/// one (§4 S5): the replica carries the stored `v2` text, the answer says only whether the field is set.
#[test]
fn a_replica_carries_the_ciphertext_and_an_answer_only_whether_the_field_is_set() {
    use crate::entity::query_rest::{answer_fields, ciphertext_fields, guarded_xml_element, RecordGuard};
    let facade = secret_held("pass-one");
    let found = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("S1"))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap();
    let opened_before = crate::entity::field_rw::OPENED.with(std::cell::Cell::get);
    let replica = guarded_xml_element(
        &facade,
        "moqui.test.TestSecret",
        &ciphertext_fields(&facade, &found),
        0,
        RecordGuard::Replica,
    )
    .unwrap();
    assert!(
        replica.contains("v2:") && !replica.contains("the plain secret"),
        "{replica}"
    );
    let answer = answer_fields(&facade, &found);
    assert_eq!(answer.get("fooId").and_then(Value::as_str), Some("S1"));
    assert_eq!(
        crate::entity::field_rw::OPENED.with(std::cell::Cell::get),
        opened_before,
        "nothing was opened"
    );
}

/// An export of every entity writes the records a foreign key names before the ones that have it, so an import finds
/// nearly every one as it reads: in the framework's model no foreign key but one to its own entity goes the other way.
#[test]
fn every_entity_is_exported_after_the_ones_its_foreign_keys_name() {
    let facade = seeded(0);
    let mut writer = EntityDataWriter::new(&facade);
    writer.all_entities();
    let at: BTreeMap<&str, usize> = writer
        .entity_names
        .iter()
        .enumerate()
        .map(|(at, name)| (name.as_str(), at))
        .collect();
    let mut late = Vec::new();
    let mut keys = 0;
    facade.with_model(|model| {
        for entity in model.entities().iter().filter(|entity| !entity.is_view) {
            for relationship in &entity.relationships {
                let related = model.entity(&relationship.related).unwrap();
                if relationship.is_auto_reverse || relationship.relationship_type != "one" || related.is_view {
                    continue;
                }
                keys += 1;
                if at[related.full_name.as_str()] > at[entity.full_name.as_str()] {
                    late.push(format!("{} before {}", entity.full_name, related.full_name));
                }
            }
        }
    });
    assert!(keys > 500, "{keys}");
    assert!(late.is_empty(), "{late:?}");
}

/// Of a record's custom fields an export has the ones the user sees, in each file type; a full backup has all, whoever
/// makes it.
#[test]
fn an_export_has_the_custom_fields_the_user_sees() {
    use crate::testing::json_fields::{limited_record, OPEN_VALUE, SHUT_VALUE, VIEWERS};
    let facade = crate::testing::open();
    limited_record(&facade);
    let export = |file_type: DataFileType, full: bool| {
        let mut writer = EntityDataWriter::new(&facade);
        writer
            .entity_name("moqui.test.TestCustom")
            .file_type(file_type)
            .full(full);
        writer.text().unwrap()
    };
    for file_type in [DataFileType::Xml, DataFileType::Json, DataFileType::Csv] {
        for full in [false, true] {
            let nobody = export(file_type, full);
            let mut exports = vec![("nobody", false, nobody)];
            exports.extend(VIEWERS.map(|(user, sees, _)| (user, sees, as_user(user, || export(file_type, full)))));
            for (user, sees, (text, written)) in exports {
                assert_eq!(written, 1, "{text}");
                assert!(text.contains(OPEN_VALUE), "{text}");
                assert_eq!(text.contains(SHUT_VALUE), full || sees, "{user} full {full}: {text}");
            }
        }
    }
}
