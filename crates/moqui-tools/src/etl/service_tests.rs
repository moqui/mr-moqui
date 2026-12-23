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

use moqui_lib::etl::SimpleEtl;
use moqui_lib::object::{to_plain_string, Value};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};

use super::source::{self, SourceOptions};
use super::{inline_spreadsheet_load, match_fields};

/// `load#SpreadsheetEntity` through its inline mapping: the header names the fields (`fieldMap` renaming one), a
/// column that is no field is left out, the rows go through the entity-auto store in the caller's transaction, and a
/// row that fails stops the load with its error.
#[test]
fn a_spreadsheet_loads_through_an_inline_mapping() {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let book = |rows: &[[&str; 4]]| {
        let mut workbook = rust_xlsxwriter::Workbook::new();
        let sheet = workbook.add_worksheet();
        for (column, title) in ["uomId", "Name", "uomTypeEnumId", "ignored column"].iter().enumerate() {
            sheet.write_string(0, column as u16, *title).unwrap();
        }
        for (row, cells) in rows.iter().enumerate() {
            for (column, cell) in cells.iter().enumerate() {
                sheet.write_string(row as u32 + 1, column as u16, *cell).unwrap();
            }
        }
        workbook.save_to_buffer().unwrap()
    };
    let mut call = BTreeMap::new();
    call.insert("entityName".to_string(), Value::string("moqui.basic.Uom"));
    call.insert(
        "contentBytes".to_string(),
        Value::Bytes(book(&[
            ["ETL_SHEET_A", "Sheet A", "UT_LENGTH_MEASURE", "x"],
            ["ETL_SHEET_B", "Sheet B", "UT_LENGTH_MEASURE", "x"],
        ])),
    );
    let mut field_map = indexmap::IndexMap::default();
    field_map.insert("Name".to_string(), Value::string("description"));
    call.insert("fieldMap".to_string(), Value::Map(field_map));
    let out = inline_spreadsheet_load(&call).unwrap();
    assert_eq!(out.get("recordCount"), Some(&Value::I64(2)));
    let row = facade
        .find("moqui.basic.Uom")
        .unwrap()
        .eq("uomId", Value::string("ETL_SHEET_B"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(row.get("description").map(to_plain_string).as_deref(), Some("Sheet B"));
    // an unknown load mode is refused before any row
    call.insert("loadMode".to_string(), Value::string("merge"));
    assert!(inline_spreadsheet_load(&call).is_err());
    let _ = ExecutionContext::with_current(|ec| ec.message().clear_errors());
}

/// Columns match target fields by name, then by their words, then by the nearest name; each field once.
#[test]
fn columns_match_by_name_then_words_then_nearest() {
    let columns: Vec<String> = ["productId", "Product Name", "QTY", "Descripton", "Unrelated Column"]
        .iter()
        .map(|column| (*column).to_string())
        .collect();
    let fields: Vec<String> = ["productId", "productName", "quantity", "description", "qty"]
        .iter()
        .map(|field| (*field).to_string())
        .collect();
    let matches: Vec<(String, Option<String>, &str)> = match_fields(&columns, &fields);
    let found: Vec<(&str, Option<&str>, &str)> = matches
        .iter()
        .map(|(column, field, how)| (column.as_str(), field.as_deref(), *how))
        .collect();
    assert_eq!(
        found,
        [
            ("productId", Some("productId"), "name"),
            ("Product Name", Some("productName"), "prettyName"),
            ("QTY", Some("qty"), "name"),
            ("Descripton", Some("description"), "nearest"),
            ("Unrelated Column", None, "none"),
        ]
    );
}

/// An entity source reads no encrypted or password field into a row, and no source condition or lookup matches on one
/// or answers it: the entity facade decrypts an encrypted field as it reads it, so a row, a check's sample or a lookup
/// would answer it in clear (plans/archive/Security-Review-Medium.md SEC-TLS-89).
#[test]
fn an_entity_source_and_a_lookup_read_no_encrypted_or_password_field() {
    use super::Mapping;
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut endpoint = facade.make_value("moqui.llm.LlmEndpoint").unwrap();
    endpoint.set("llmEndpointId", Value::string("ETL_SECRET"));
    endpoint.set("description", Value::string("Endpoint"));
    endpoint.set("apiKey", Value::string("stored-api-key"));
    endpoint.create(&facade).unwrap();
    let field = |pairs: &[(&str, &str)]| {
        Value::Map(
            pairs
                .iter()
                .map(|(key, value)| (key.to_string(), Value::string(*value)))
                .collect(),
        )
    };
    let mapping = |fields: Vec<Value>, conditions: &[(&str, &str)]| {
        let mut map = indexmap::IndexMap::default();
        map.insert("sourceTypeEnumId".to_string(), Value::string("EtlsEntity"));
        map.insert("sourceEntityName".to_string(), Value::string("moqui.llm.LlmEndpoint"));
        map.insert("targetTypeEnumId".to_string(), Value::string("EtltEntity"));
        map.insert("targetName".to_string(), Value::string("moqui.basic.Enumeration"));
        map.insert("fields".to_string(), Value::List(fields));
        map.insert(
            "sourceConditions".to_string(),
            Value::Map(
                conditions
                    .iter()
                    .map(|(key, value)| (key.to_string(), Value::string(*value)))
                    .collect(),
            ),
        );
        Mapping::from_map(&map).unwrap()
    };
    let plain = mapping(
        vec![field(&[("targetField", "enumId"), ("sourceColumn", "llmEndpointId")])],
        &[],
    );
    plain.validate_with(&facade).unwrap();
    let source = source::open(&facade, &plain, &SourceOptions::default()).unwrap();
    let rows = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut etl = SimpleEtl::from_boxes(source.extractor, Box::new(super::Collect(std::rc::Rc::clone(&rows))));
    etl.process();
    let rows = rows.borrow();
    let row = rows
        .iter()
        .find(|row| row.get("llmEndpointId").map(to_plain_string).as_deref() == Some("ETL_SECRET"))
        .expect("the endpoint's row");
    assert_eq!(row.get("description").map(to_plain_string).as_deref(), Some("Endpoint"));
    assert!(!row.contains_key("apiKey"), "{row:?}");
    // a condition on it would tell whether a guess is its value
    let conditioned = mapping(
        vec![field(&[("targetField", "enumId"), ("sourceColumn", "llmEndpointId")])],
        &[("apiKey", "guess")],
    );
    let refused = conditioned.validate_with(&facade).unwrap_err().to_string();
    assert!(
        refused.contains("apiKey is not available in an ETL source condition"),
        "{refused}"
    );
    // a lookup neither answers it nor matches on it
    for (matched, result) in [("llmEndpointId", "apiKey"), ("apiKey", "llmEndpointId")] {
        let looked_up = mapping(
            vec![
                field(&[("targetField", "enumId"), ("sourceColumn", "llmEndpointId")]),
                field(&[
                    ("targetField", "description"),
                    ("sourceColumn", "llmEndpointId"),
                    ("lookupEntityName", "moqui.llm.LlmEndpoint"),
                    ("lookupMatchField", matched),
                    ("lookupResultField", result),
                ]),
            ],
            &[],
        );
        let refused = looked_up.validate_with(&facade).unwrap_err().to_string();
        assert!(
            refused.contains("apiKey is not available in an ETL lookup"),
            "{refused}"
        );
    }
    // a target record is found by its match fields: matching on it would tell whether a guess is its value
    let mut matched = indexmap::IndexMap::default();
    matched.insert("sourceTypeEnumId".to_string(), Value::string("EtlsEntity"));
    matched.insert("sourceEntityName".to_string(), Value::string("moqui.basic.Enumeration"));
    matched.insert("targetTypeEnumId".to_string(), Value::string("EtltEntity"));
    matched.insert("targetName".to_string(), Value::string("moqui.llm.LlmEndpoint"));
    matched.insert("matchFields".to_string(), Value::string("apiKey"));
    matched.insert(
        "fields".to_string(),
        Value::List(vec![
            field(&[("targetField", "description"), ("sourceColumn", "description")]),
            field(&[("targetField", "apiKey"), ("constantValue", "guess")]),
        ]),
    );
    let refused = Mapping::from_map(&matched)
        .unwrap()
        .validate_with(&facade)
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("apiKey is not available as an ETL match field"),
        "{refused}"
    );

    // a holder of the sealed ADMIN_BACKUP_DOWNLOAD reads encrypted fields, as a full export does
    for (entity, fields) in [
        (
            "moqui.security.UserAccount",
            vec![("userId", "ETL_BACKUP"), ("username", "etl.backup")],
        ),
        ("moqui.security.UserGroup", vec![("userGroupId", "ETL_BACKUP_GROUP")]),
        (
            "moqui.security.UserGroupMember",
            vec![("userGroupId", "ETL_BACKUP_GROUP"), ("userId", "ETL_BACKUP")],
        ),
        (
            "moqui.security.UserGroupPermission",
            vec![
                ("userGroupId", "ETL_BACKUP_GROUP"),
                ("userPermissionId", "ADMIN_BACKUP_DOWNLOAD"),
            ],
        ),
    ] {
        let mut row = facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(name, Value::string(value));
        }
        if entity.ends_with("Member") || entity.ends_with("Permission") {
            row.set("fromDate", Value::I64(1_265_184_000_000));
        }
        row.create(&facade).unwrap();
    }
    moqui_core::user::internal_login_user("etl.backup").unwrap();
    assert!(super::access::may_read_encrypted());
    conditioned.validate_with(&facade).unwrap();
    let source = source::open(&facade, &plain, &SourceOptions::default()).unwrap();
    let held = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut etl = SimpleEtl::from_boxes(source.extractor, Box::new(super::Collect(std::rc::Rc::clone(&held))));
    etl.process();
    let held = held.borrow();
    let row = held
        .iter()
        .find(|row| row.get("llmEndpointId").map(to_plain_string).as_deref() == Some("ETL_SECRET"))
        .expect("the endpoint's row");
    assert_eq!(
        row.get("apiKey").map(to_plain_string).as_deref(),
        Some("stored-api-key")
    );
    let _ = moqui_core::user::logout();
}

/// SEC-TLS-103: a user other than the owner who saves a mapping (a DATABASE_ADMIN holder) becomes its owner, so a
/// scheduled run, which signs in as the owner, never runs what another user wrote as the old owner.
#[test]
fn a_mapping_saved_by_another_user_becomes_that_users() {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.set_disable_fk_create(true);
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let owner_of = || {
        let _authz = ctx.disable_authz();
        facade
            .find("moqui.etl.EtlMapping")
            .unwrap()
            .eq("mappingId", Value::string("EtlOwned"))
            .one()
            .unwrap()
            .and_then(|row| row.get("ownerUserId").map(to_plain_string))
            .unwrap_or_default()
    };
    {
        let _authz = ctx.disable_authz();
        for (user_id, username) in [("ETL_OWNER", "etl.owner"), ("ETL_EDITOR", "etl.editor")] {
            let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
            account.set("userId", Value::string(user_id));
            account.set("username", Value::string(username));
            account.create(&facade).unwrap();
        }
        let mut row = facade.make_value("moqui.etl.EtlMapping").unwrap();
        row.set("mappingId", Value::string("EtlOwned"));
        row.set("ownerUserId", Value::string("ETL_OWNER"));
        row.create(&facade).unwrap();
    }
    let mut map = moqui_lib::object::ValueMap::default();
    for (name, value) in [
        ("mappingId", "EtlOwned"),
        ("description", "changed by the editor"),
        ("sourceTypeEnumId", "EtlsFile"),
        ("sourceLocation", "dbresource://moqui/etl/x.csv"),
        ("targetTypeEnumId", "EtltEntity"),
        ("targetName", "moqui.basic.Enumeration"),
    ] {
        map.insert(name.to_string(), Value::string(value));
    }
    let mapping = crate::etl::mapping::Mapping::from_map(&map).unwrap();
    moqui_core::user::internal_login_user("etl.owner").unwrap();
    super::save_mapping(&facade, &mapping).unwrap();
    assert_eq!(owner_of(), "ETL_OWNER", "the owner's own save keeps the owner");
    moqui_core::user::internal_login_user("etl.editor").unwrap();
    super::save_mapping(&facade, &mapping).unwrap();
    assert_eq!(owner_of(), "ETL_EDITOR");
    moqui_core::user::logout().unwrap();
}

/// SEC-TLS-115: the `DbaEtlRun` audit row's detail is JSON that parses, each value under its own key, a target name with
/// quotes and braces included.
#[test]
fn the_run_audit_detail_is_json_with_each_value_under_its_key() {
    let text = super::run_detail_json(&super::RunDetail {
        run_id: "R1",
        mapping_id: "M1",
        target: r#"Target","admin":true,"x":"{"#,
        job_name: None,
        check: true,
        loaded: 3,
        errors: 1,
    });
    let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed["target"], r#"Target","admin":true,"x":"{"#);
    assert_eq!(parsed["jobName"], serde_json::Value::Null);
    assert_eq!(parsed["mappingId"], "M1");
    assert_eq!(parsed["loaded"], 3);
    assert!(parsed.get("admin").is_none(), "{text}");
}

/// Of a record's custom fields a source row has the ones the user sees, and a target takes no other.
#[test]
fn a_mapping_reads_and_writes_the_custom_fields_the_user_may() {
    use super::Mapping;
    use moqui_core::testing::json_fields::{limited_record, OPEN_VALUE, SHUT_VALUE, VIEWERS};
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    limited_record(&facade);
    let text = |value: &str| Value::string(value);
    let map = |pairs: &[(&str, Value)]| -> indexmap::IndexMap<String, Value, _> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect()
    };
    let field = map(&[("targetField", text("testId")), ("sourceColumn", text("testId"))]);
    let mapping = Mapping::from_map(&map(&[
        ("sourceTypeEnumId", text("EtlsEntity")),
        ("sourceEntityName", text("moqui.test.TestCustom")),
        ("targetTypeEnumId", text("EtltEntity")),
        ("targetName", text("moqui.test.TestCustom")),
        ("fields", Value::List(vec![Value::Map(field)])),
    ]))
    .unwrap();
    let read = || {
        let source = source::open(&facade, &mapping, &SourceOptions::default()).unwrap();
        let rows = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut etl = SimpleEtl::from_boxes(source.extractor, Box::new(super::Collect(std::rc::Rc::clone(&rows))));
        etl.process();
        let row = rows.borrow()[0].get("customFields").cloned();
        row
    };
    let seen = Value::Map([("open".into(), text(OPEN_VALUE))].into_iter().collect());
    assert_eq!(read(), Some(seen));

    let write = |key: &str| {
        let fields = Value::Map([(key.into(), text("written"))].into_iter().collect());
        let values = BTreeMap::from([("customFields".to_string(), fields)]);
        crate::etl::run::refuse_custom_fields(&facade, "moqui.test.TestCustom", &values)
    };
    write("open").unwrap();
    assert!(write("shut").is_err());

    // a lookup answers no custom field the user does not see nor them all, and of the audit log no change of another. (One
    // they see is answered in crates/moqui-host/tests/it/json_fields.rs, as the database here reads no key.)
    for (id, key, value) in [("A1", "shut", SHUT_VALUE), ("A2", "open", OPEN_VALUE)] {
        let mut change = facade.make_value("moqui.entity.EntityAuditLog").unwrap();
        for (name, given) in [
            ("auditHistorySeqId", id),
            ("changedEntityName", "moqui.test.TestCustom"),
            ("changedFieldName", &format!("customFields.{key}")),
            ("pkPrimaryValue", id),
            ("newValueText", value),
        ] {
            change.set(name, text(given));
        }
        change.create(&facade).unwrap();
    }
    let lookup = |entity: &str, by: &str, result: &str, value: &str| {
        let field = map(&[
            ("targetField", text("testMedium")),
            ("sourceColumn", text("from")),
            ("lookupEntityName", text(entity)),
            ("lookupMatchField", text(by)),
            ("lookupResultField", text(result)),
        ]);
        let mapping = Mapping::from_map(&map(&[
            ("sourceTypeEnumId", text("EtlsFile")),
            ("sourceLocation", text("runtime://import/x.csv")),
            ("targetTypeEnumId", text("EtltEntity")),
            ("targetName", text("moqui.test.TestCustom")),
            ("fields", Value::List(vec![Value::Map(field)])),
        ]))
        .unwrap();
        mapping.validate_with(&facade).map_err(|err| err.to_string())?;
        let transformer =
            crate::etl::MappingTransformer::new(&facade, &mapping, Default::default(), Default::default());
        let row = transformer.transform_row(&BTreeMap::from([("from".to_string(), text(value))]));
        row.map(|out| out.get("testMedium").map(moqui_lib::object::to_plain_string))
            .map_err(|failed| format!("{failed:?}"))
    };
    const RECORD: &str = "moqui.test.TestCustom";
    const AUDIT: &str = "moqui.entity.EntityAuditLog";
    for refused in ["customFields.shut", "customFields.other", "customFields"] {
        let error = lookup(RECORD, "testId", refused, "LIMITED").unwrap_err();
        assert!(error.contains("not available in an ETL lookup"), "{refused}: {error}");
        assert!(lookup(RECORD, refused, "testId", "x").is_err(), "{refused}");
    }
    let change = |id: &str| lookup(AUDIT, "pkPrimaryValue", "newValueText", id);
    assert_eq!(change("A2").unwrap().as_deref(), Some(OPEN_VALUE));
    assert!(change("A1")
        .unwrap_err()
        .contains("no moqui.entity.EntityAuditLog with"));

    // a member of the field's group reads and writes it, and an administrator of the custom fields reads it
    for (user, sees, changes) in VIEWERS {
        moqui_core::user::session::set_user(user, user);
        let row = format!("{:?}", read());
        assert_eq!(row.contains(SHUT_VALUE), sees, "{user}: {row}");
        assert_eq!(write("shut").is_ok(), changes, "{user}");
        let of_key = lookup(RECORD, "testId", "customFields.shut", "LIMITED");
        let refused = of_key.is_err_and(|error| error.contains("not available in an ETL lookup"));
        assert_eq!(refused, !sees, "{user}");
        assert_eq!(
            change("A1").is_ok_and(|text| text.as_deref() == Some(SHUT_VALUE)),
            sees,
            "{user}"
        );
    }
}
