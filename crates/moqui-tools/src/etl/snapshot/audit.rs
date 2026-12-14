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

//! Java's audit log, run last: each row with the new identity of the record it is of, from the key maps the other sets
//! recorded (F6). A record that kept its key keeps its rows as they are. An old key that names no imported row, or more
//! than one, stays in `originalKeyJson` under an id no record has, so its history is never shown as another record's
//! (K1). The change's time, its user and its values are the source's.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use jiff::tz::TimeZone;
use moqui_core::entity::{audit_identity, crypto::CryptConfig, field_rw, EntityFacade};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::{params, Connection, OpenFlags};

use super::{
    audit_secret, db, decode, encode,
    grants::{self, identity, AUDIT, MEMBER, PERMISSION},
    java_secret,
    shared::{camel, field, plain, primary, project_columns, text},
    Journal, Mapper, Mapping, Outcome, SnapshotSource,
};

/// The tables whose rows got another identity or were divided, with the set that records where each went. The rows of
/// any other table kept their keys.
pub(super) const MOVED: &[(&str, &[&str])] = &[
    (
        "java-events",
        &["user_password_history", "entity_sync_history", "system_message_error"],
    ),
    ("java-aliases", &["screen_path_alias"]),
    ("java-party-facts", &["party_badge_scan", "party_dimension"]),
    ("java-party-points", &["party_geo_point"]),
    ("java-classifications", &["party_classification_appl"]),
    ("java-party-contacts", &["party_contact_mech"]),
    (
        "java-facility-links",
        &["facility_group_member", "facility_contact_mech", "facility_party"],
    ),
    (
        "java-catalog-links",
        &[
            "product_category_member",
            "product_category_rollup",
            "product_category_feat_grp_appl",
            "product_feature_group_appl",
        ],
    ),
    (
        "java-store-links",
        &[
            "product_store_facility",
            "product_store_party",
            "product_store_group_member",
            "product_store_group_party",
            "product_feature_appl",
            "product_party",
            "product_subscription_resource",
        ],
    ),
    (
        "java-merchandising",
        &["product_assoc", "product_store_category", "product_store_product"],
    ),
    ("java-store-policies", &["product_store_setting", "product_store_email"]),
    ("java-work-links", &["work_effort_assoc"]),
    (
        "java-work-assignments",
        &[
            "work_effort_party",
            "work_effort_product",
            "work_effort_asset_assign",
            "work_effort_contact_mech",
        ],
    ),
    (
        "java-asset-links",
        &[
            "asset_party_assignment",
            "asset_pool_party",
            "asset_pool_store",
            "asset_meter",
        ],
    ),
    (
        "java-people",
        &[
            "empl_position_class_party",
            "empl_position_party",
            "employment_benefit",
            "employment_salary",
            "pay_grade_salary",
            "payroll_adj_calc_parameter",
            "payroll_garnish_min_wage",
            "empl_position_class_skill",
            "employment_leave",
            "employment_pay_history",
        ],
    ),
    (
        "java-business-roles",
        &[
            "gl_account_category_member",
            "tax_authority_party",
            "request_party",
            "requirement_party",
            "sales_opportunity_party",
        ],
    ),
    (
        "java-marketing",
        &[
            "marketing_campaign_party",
            "contact_list_party",
            "market_segment_party",
            "tracking_code_visit",
            "contact_list_email",
        ],
    ),
    (
        "java-orders",
        &[
            "order_header",
            "order_part",
            "order_item",
            "order_part_contact_mech",
            "order_part_party",
            "order_part_term",
            "order_item_party",
            "order_item_work_effort",
        ],
    ),
    (
        "java-files",
        &["db_resource", "db_resource_file", "db_resource_file_history"],
    ),
    (
        "java-content",
        &[
            "invoice_content",
            "payment_content",
            "payment_method_content",
            "agreement_content",
            "request_content",
            "facility_content",
            "communication_event_content",
            "asset_maintenance_content",
            "party_content",
        ],
    ),
    (
        "java-notes",
        &[
            "party_note",
            "order_note",
            "request_note",
            "work_effort_note",
            "facility_note",
            "marketing_campaign_note",
        ],
    ),
];

/// In place of a verification code, which is never copied. The change and who made it are.
const WITHHELD: &str = "_VALUE_NOT_IMPORTED_";
/// Java cut an audited value, or its ciphertext, to this many characters.
const JAVA_LIMIT: usize = 4000;

/// A mapping of another set's journal that says where the rows of its table went.
struct Route {
    mapping: String,
    entity: String,
    /// The table's key columns, as fields.
    names: Vec<String>,
}

struct Audit<'a> {
    facade: &'a EntityFacade,
    crypt: Option<CryptConfig>,
    journals: Vec<PathBuf>,
    /// By table, of the sets this target has whole.
    routes: BTreeMap<String, Vec<Route>>,
    /// The orders of more than one seller, whose lines went to several orders.
    split: BTreeSet<String>,
}

pub(super) fn prepare<'a>(
    facade: &'a EntityFacade,
    crypt: Option<CryptConfig>,
    key_maps: &Path,
) -> Result<(Vec<Mapping>, impl Mapper + 'a), Error> {
    Ok((
        vec![primary(AUDIT, grants::audit_table())],
        Audit {
            facade,
            crypt,
            journals: journals(key_maps)?,
            routes: BTreeMap::new(),
            split: BTreeSet::new(),
        },
    ))
}

/// The journals in the directory: its files that are SQLite databases.
fn journals(directory: &Path) -> Result<Vec<PathBuf>, Error> {
    let unreadable = |err: std::io::Error| Error::new("Cannot read the directory of key maps").with_source(err);
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory).map_err(unreadable)? {
        let path = entry.map_err(unreadable)?.path();
        let mut magic = [0; 16];
        let regular = path.symlink_metadata().is_ok_and(|meta| meta.is_file());
        if regular
            && File::open(&path)
                .and_then(|mut file| file.read_exact(&mut magic))
                .is_ok()
            && &magic == b"SQLite format 3\0"
        {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// `PartyContactMech` as `party_contact_mech`.
fn table_of(entity: &str) -> String {
    let mut table = String::new();
    for c in entity.rsplit('.').next().unwrap_or_default().chars() {
        if c.is_ascii_uppercase() && !table.is_empty() {
            table.push('_');
        }
        table.push(c.to_ascii_lowercase());
    }
    table
}

/// Whether a mapping of `table` says where its rows went: not one for a link, an evidence row or a later pass.
fn is_route(table: &str, mapping: &str) -> bool {
    mapping == table
        || (table == "party_content" && mapping == "party_slots")
        || (table == "work_effort_assoc" && mapping == "work_effort_recurrence_instance")
        // a header stays with the order that kept the id
        || (table != "order_header" && mapping.strip_prefix(table).is_some_and(|rest| rest.starts_with("_seller_")))
}

/// The first two parts of a key were written as Java prints the value: an instant as `2024-01-02 03:04:05.6`.
fn printed(value: &Value) -> String {
    let Value::Timestamp(at) = value else {
        return plain(value);
    };
    // the reader takes the source's times as UTC, so this is the text of the column in any zone
    let at = TimeZone::UTC.to_datetime(*at);
    let fraction = format!("{:09}", at.subsec_nanosecond());
    let fraction = fraction.trim_end_matches('0');
    let fraction = if fraction.is_empty() { "0" } else { fraction };
    format!("{}.{fraction}", at.strftime("%Y-%m-%d %H:%M:%S"))
}

/// The rest of a key of more than two parts, `roleTypeId:'Assignee',fromDate:'1704164645600'`.
fn rest(names: &[String], key: &[Value]) -> Option<String> {
    let parts: Vec<_> = names.iter().zip(key).skip(2).collect();
    if parts.is_empty() {
        return None;
    }
    let parts = parts.iter().map(|(name, value)| format!("{name}:'{}'", plain(value)));
    Some(parts.collect::<Vec<_>>().join(","))
}

/// A mapping as a journal's manifest lists it (`journal::plan`).
type Planned = (String, String, String, Vec<String>, Vec<String>, String, String);

impl Audit<'_> {
    /// Copy one set's key map. A set this target has not finished tells nothing about the rows still to come, so its
    /// tables have no route and their audit rows wait.
    fn read(
        &mut self,
        path: &Path,
        source: &mut dyn SnapshotSource,
        journal: &Journal,
        add: &mut rusqlite::Statement<'_>,
    ) -> Result<(), Error> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let unreadable = |err: rusqlite::Error| Error::new(format!("Cannot read the key map {name}: {err}"));
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(unreadable)?;
        let manifest = "SELECT snapshot,revision,plan FROM manifest WHERE id=1";
        let (snapshot, revision, plan): (String, String, String) = conn
            .query_row(manifest, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(unreadable)?;
        if revision.starts_with("java-audit") {
            return Ok(());
        }
        let own: String = journal
            .conn
            .query_row("SELECT snapshot FROM manifest WHERE id=1", [], |r| r.get(0))
            .map_err(db)?;
        if snapshot != own {
            return Err(Error::new(format!("The key map {name} is of another snapshot")));
        }
        let (_, _, planned): (String, String, Vec<Planned>) =
            serde_json::from_str(&plan).map_err(|_| Error::new(format!("The key map {name} has no mapping list")))?;
        let moved = |table: &str| MOVED.iter().any(|(_, tables)| tables.contains(&table));
        if !planned.iter().any(|(_, _, table, ..)| moved(table)) {
            return Ok(());
        }
        let mut counts = BTreeMap::new();
        for (mapping, schema, table, columns, key, ..) in &planned {
            if !counts.contains_key(table) {
                let counted = source.table(schema, table, columns, key)?;
                counts.insert(table, source.count(&counted)?);
            }
            let sql = "SELECT count(*) FROM outcome WHERE target=? AND mapping=?";
            let reached: i64 = conn
                .query_row(sql, params![journal.target, mapping], |r| r.get(0))
                .map_err(unreadable)?;
            if reached != counts[table] {
                return Ok(());
            }
        }
        for (mapping, _, table, _, key, entity, _) in planned {
            let header = table == "order_header" && mapping.starts_with("order_header_seller_");
            if !moved(&table) || !(header || is_route(&table, &mapping)) {
                continue;
            }
            let routes = self.routes.entry(table.clone()).or_default();
            if routes.iter().any(|route| route.mapping == mapping) {
                return Err(Error::new(format!("Two key maps hold {mapping}, the second is {name}")));
            }
            let names: Vec<_> = key.iter().map(|column| camel(column)).collect();
            let mut rows = conn
                .prepare(
                    "SELECT o.source_key,o.state,k.target_key FROM outcome o LEFT JOIN etl_key_map k
                    USING(mapping,source_key) WHERE o.target=? AND o.mapping=? AND o.state<>'excluded'",
                )
                .map_err(unreadable)?;
            let mut rows = rows.query(params![journal.target, mapping]).map_err(unreadable)?;
            while let Some(row) = rows.next().map_err(unreadable)? {
                let source_key: String = row.get(0).map_err(unreadable)?;
                let state: String = row.get(1).map_err(unreadable)?;
                let target_key: Option<String> = row.get(2).map_err(unreadable)?;
                let parts = decode(&source_key)?;
                if header {
                    self.split.insert(plain(&parts[0]));
                    continue;
                }
                let (first, second) = (printed(&parts[0]), parts.get(1).map(printed));
                let rest = rest(&names, &parts);
                add.execute(params![
                    table, first, second, rest, mapping, source_key, target_key, state
                ])
                .map_err(db)?;
            }
            if !header {
                routes.push(Route { mapping, entity, names });
            }
        }
        Ok(())
    }

    /// Where the row of an old key went, as far as the key maps of this target say.
    fn find(&self, table: &str, row: &ValueMap, j: &Journal) -> Result<Found<'_>, Error> {
        let Some(routes) = self.routes.get(table) else {
            return Ok(Found::Waiting(None));
        };
        let mut query = j
            .conn
            .prepare_cached(
                "SELECT mapping,source_key,target_key,state FROM audit_keys
                WHERE tbl=? AND first=? AND second IS ? AND rest IS ?",
            )
            .map_err(db)?;
        let key = [
            Some(table),
            field(row, "pkPrimaryValue"),
            field(row, "pkSecondaryValue"),
            field(row, "pkRestCombinedValue"),
        ];
        let rows = query
            .query_map(params![key[0], key[1], key[2], key[3]], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(db)?
            .collect::<Result<Vec<(String, String, Option<String>, String)>, _>>()
            .map_err(db)?;
        let mut written = BTreeMap::new();
        for (mapping, source_key, target_key, state) in rows {
            let Some(target_key) = target_key.filter(|_| state == "written") else {
                return Ok(Found::Waiting(Some((mapping, source_key))));
            };
            written.insert((target_key, mapping), source_key);
        }
        let targets: BTreeSet<_> = written.keys().map(|(target, _)| target).collect();
        if targets.len() > 1 {
            return Ok(Found::Several);
        }
        let Some(((target_key, mapping), source_key)) = written.into_iter().next() else {
            return Ok(Found::Nowhere);
        };
        let route = routes.iter().find(|route| route.mapping == mapping);
        let route = route.ok_or_else(|| Error::new("Unknown mapping in the audit keys"))?;
        Ok(Found::One {
            route,
            source: decode(&source_key)?,
            target: decode(&target_key)?,
        })
    }

    /// Seal a copy of an encrypted field under the target's key, bound to the row it is in.
    fn reseal(&self, row: &mut ValueMap, side: field_rw::AuditSide) -> Result<(), &'static str> {
        let column = side.column();
        let Some(stored) = field(row, column).filter(|text| !text.is_empty()) else {
            return Ok(());
        };
        let copy = if stored.chars().count() >= JAVA_LIMIT {
            // Java cut the ciphertext, and a cut one opens to nothing
            format!("{}{JAVA_LIMIT}", field_rw::AUDIT_TOO_LONG)
        } else {
            let crypt = self.crypt.as_ref().ok_or("source-key-missing")?;
            let open = java_secret(&row[column], crypt, &[]).map_err(|_| "source-decryption")?;
            audit_secret(self.facade, row, side, text_of(&open)).map_err(|_| "target-encryption")?
        };
        row.insert(column.into(), Value::string(copy));
        Ok(())
    }
}

fn text_of(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

enum Found<'a> {
    One {
        route: &'a Route,
        source: Vec<Value>,
        target: Vec<Value>,
    },
    Nowhere,
    Several,
    /// For a row of another set that is not in the target yet, or for the whole set.
    Waiting(Option<(String, String)>),
}

impl Mapper for Audit<'_> {
    fn preflight(
        &mut self,
        _: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        _: usize,
    ) -> Result<(), Error> {
        self.routes.clear();
        self.split.clear();
        let journal: &Journal = journal;
        journal
            .conn
            .execute_batch(
                "DROP TABLE IF EXISTS temp.audit_keys;
                CREATE TEMP TABLE audit_keys (
                    tbl TEXT, first TEXT, second TEXT, rest TEXT,
                    mapping TEXT, source_key TEXT, target_key TEXT, state TEXT
                );
                CREATE INDEX temp.audit_key ON audit_keys(tbl,first,second,rest);",
            )
            .map_err(db)?;
        let tx = journal.conn.unchecked_transaction().map_err(db)?;
        {
            let mut add = tx
                .prepare("INSERT INTO audit_keys VALUES (?,?,?,?,?,?,?,?)")
                .map_err(db)?;
            // this set's own journal can be beside the others
            let real = |path: &Path| path.canonicalize().ok();
            let own = journal.conn.path().map(Path::new).and_then(real);
            for path in self.journals.clone() {
                if own.is_some() && real(&path) == own {
                    continue;
                }
                self.read(&path, source, journal, &mut add)?;
            }
        }
        tx.commit().map_err(db)
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        _: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let mut row = project_columns(source);
        let named = text(&row, "changedEntityName").to_string();
        if matches!(named.as_str(), MEMBER | PERMISSION) {
            return Ok(Outcome::Excluded("in-java-grants"));
        }
        let table = table_of(&named);
        if matches!(table.as_str(), "user_group_member" | "user_group_permission") {
            return Ok(Outcome::Failed("review-grant-entity-name"));
        }
        let given = [&named, text(&row, "changedFieldName")].map(str::to_string);
        // the full name, where Java wrote a short one
        let full = self.facade.with_entity(&named, |def, _, _| Ok(def.full_name.clone()));
        row.insert(
            "changedEntityName".into(),
            Value::string(full.as_ref().unwrap_or(&named)),
        );
        let sets = MOVED.iter().find(|(_, tables)| tables.contains(&table.as_str()));
        if let Some((set, _)) = sets {
            let old = audit_identity::original_key_json(
                &project_columns(source)
                    .into_iter()
                    .map(|(name, value)| (name.as_str().into(), value))
                    .collect(),
            )?;
            let whole_order = *set == "java-orders" && !self.split.contains(text(&row, "pkPrimaryValue"));
            match self.find(&table, &row, journal)? {
                Found::Waiting(Some((mapping, key))) => {
                    return Ok(Outcome::Blocked {
                        mapping,
                        key: decode(&key)?,
                    })
                }
                Found::Waiting(None) => {
                    return Ok(Outcome::Blocked {
                        mapping: (*set).into(),
                        key: vec![Value::string(&table)],
                    })
                }
                // a line deleted before the snapshot was still of this order
                Found::Nowhere if whole_order => {}
                Found::Nowhere => unresolved(&mut row, "JH", &named, &old),
                Found::Several => unresolved(&mut row, "JM", &named, &old),
                Found::One {
                    route,
                    source: from,
                    target: to,
                } => {
                    row.insert("changedEntityName".into(), Value::string(&route.entity));
                    if given[1] == "noteText" {
                        row.insert("changedFieldName".into(), Value::string("body"));
                    }
                    if from != to {
                        let fields: serde_json::Map<_, _> = route
                            .names
                            .iter()
                            .zip(&from)
                            .map(|(name, value)| (name.clone(), plain(value).into()))
                            .collect();
                        let business = serde_json::json!({"format": "business-v1", "fields": fields});
                        row.insert("originalKeyJson".into(), Value::string(old));
                        row.insert("businessIdentityJson".into(), Value::string(business.to_string()));
                        row.insert("pkPrimaryValue".into(), Value::string(plain(&to[0])));
                        let second = to.get(1).map_or(Value::Null, |part| Value::string(plain(part)));
                        row.insert("pkSecondaryValue".into(), second);
                        if to.len() < 3 {
                            row.insert("pkRestCombinedValue".into(), Value::Null);
                        }
                    }
                }
            }
        }
        let id = identity("JA", AUDIT, &encode(&m.table.key(source)?)?);
        row.insert("auditHistorySeqId".into(), id.clone());
        if table == "party_contact_mech" && given[1] == "verifyCode" {
            for column in ["oldValueText", "newValueText"] {
                if !row[column].is_null() {
                    row.insert(column.into(), Value::string(WITHHELD));
                }
            }
        }
        let name = text(&row, "changedEntityName");
        let secret = self.facade.with_entity(name, |def, _, _| {
            Ok(def.field(&given[1]).is_some_and(|field| field.encrypt))
        });
        if secret.unwrap_or(false) {
            for side in [field_rw::AuditSide::Old, field_rw::AuditSide::New] {
                if let Err(reason) = self.reseal(&mut row, side) {
                    return Ok(Outcome::Failed(reason));
                }
            }
        }
        Ok(Outcome::Write { key: vec![id], row })
    }
}

/// Keep a change whose record is not known, under an id made from the old key: every change of that key has the same
/// one, and no record has it. `JH` is for a key that names no row, as of a deleted record, and `JM` for more than one.
fn unresolved(row: &mut ValueMap, mark: &str, entity: &str, old: &str) {
    row.insert("originalKeyJson".into(), Value::string(old));
    row.insert("pkPrimaryValue".into(), identity(mark, entity, old));
    row.insert("pkSecondaryValue".into(), Value::Null);
    row.insert("pkRestCombinedValue".into(), Value::Null);
}
