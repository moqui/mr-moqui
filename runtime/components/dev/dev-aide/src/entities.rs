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

//! `org.moqui.devaide.EntityServices`: the entity modeler's server side (plans/archive/design-dev-aide.md 8). The entity view
//! reads an entity as the server merged it, with the origin of each field (the defining file, each `extend-entity`),
//! where its edits go (the site's `extend-entity` for an upstream entity, D17; the defining file with the upstream
//! toggle on), its incoming relationships, its EECA rules, its table against its fields and its first rows. Saving the
//! view's files relinks the model and runs the additive table check (F5, through the save's reload); what the check
//! never does (drop a column, change its type, copy a renamed field's data, recreate the table) is planned and run
//! here for the full tier only, after the table's name is typed back, and audited. A modeler's seed data file loads
//! here after its save.

// hemp: dev-aide:outline/EntityModeler
use std::collections::BTreeMap;
use std::path::Path;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::entity::info;
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::index::{self, Direction};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::artifacts::{shown, workspace_url};
use crate::audit::{self, Write};
use crate::roots;
use crate::site;
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(list_entities), list_entities)?;
    registry.service_function(moqui_core::service_location!(get_entity_view), get_entity_view)?;
    registry.service_function(moqui_core::service_location!(plan_entity_ddl), plan_entity_ddl)?;
    registry.service_function(moqui_core::service_location!(run_entity_ddl), run_entity_ddl)?;
    registry.service_function(moqui_core::service_location!(load_seed_file), load_seed_file)?;
    registry.service_function(moqui_core::service_location!(check_data_file), check_data_file)?;
    registry.service_function(moqui_core::service_location!(export_records), export_records)?;
    registry.service_function(moqui_core::service_location!(get_view_sql), get_view_sql)?;
    registry.service_function(moqui_core::service_location!(list_data_files), list_data_files)
}

/// The most records Export writes into a file.
const MAX_EXPORT: i64 = 1000;

/// `check#DataFile`: a data file's records (the buffer's `text`, or the file) against the database, as `checkData`
/// reports them (12): each record not found and each field that differs. It is a restricted check
/// (`restrictSensitiveEntities`): an entity no generic read takes is refused, and a password or encrypted field is not
/// compared. An element with a record of an entity whose records export#Records refuses the caller is not checked at
/// all, so nothing of the answer (a message, a row, the count of fields compared) depends on that entity's rows: one
/// line names it (plans/archive/Security-Review.md SEC-DEV-01).
fn check_data_file(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = context.root(&text(parameters, "rootId"))?;
    let resolved = context.resolve(root, &text(parameters, "path"))?;
    let body = Some(text(parameters, "text"))
        .filter(|body| !body.is_empty())
        .map_or_else(|| std::fs::read_to_string(&resolved.path), Ok)
        .map_err(|err| LibError::new(format!("{}: {err}", resolved.relative)))?;
    let location = resolved.path.display().to_string();
    let (checked_text, unchecked) = without_refused(&context, &location, &body);
    let checked = moqui_core::entity::load_feed::check_entity_xml_text(
        &context.facade,
        &location,
        &checked_text,
        &moqui_core::entity::load_feed::LoadOptions {
            restrict_sensitive_entities: true,
            ..moqui_core::entity::load_feed::LoadOptions::default()
        },
    )?;
    let diffs: Vec<Json> = checked
        .diff_info
        .into_iter()
        .map(|row| moqui_json(&Value::Map(row)))
        .collect();
    let mut messages = checked.messages;
    messages.extend(
        unchecked
            .iter()
            .map(|entity| format!("Entity {entity}: not checked for you")),
    );
    let mut out = Parameters::new();
    out.insert("messages".into(), json_value(&messages));
    out.insert("differences".into(), json_value(&diffs));
    out.insert(
        "fieldsChecked".into(),
        Value::I64(i64::try_from(checked.fields_checked).unwrap_or(i64::MAX)),
    );
    Ok(out)
}

/// A data file's text without its top-level elements that hold a record of an entity `export_refused` refuses the
/// caller, and those entities (full names). An element that does not read is kept, for the check to report.
fn without_refused(context: &Context, location: &str, body: &str) -> (String, std::collections::BTreeSet<String>) {
    let mut unchecked = std::collections::BTreeSet::new();
    let Ok(doc) = moqui_lib::xml_edit::Doc::parse(body) else {
        return (body.to_string(), unchecked);
    };
    let Some(root) = doc.root() else {
        return (body.to_string(), unchecked);
    };
    let mut kept = Vec::new();
    for element in doc.elements(root) {
        let element_text = doc.slice(&doc.nodes[element].span);
        let wrapped = format!("<entity-facade-xml>\n{element_text}\n</entity-facade-xml>\n");
        let listed = moqui_core::entity::load_feed::list_with(|| {
            moqui_core::entity::load_feed::load_entity_xml_text(
                &context.facade,
                location,
                &wrapped,
                &moqui_core::entity::load_feed::LoadOptions::default(),
            )
        });
        let refused: Vec<String> = match listed {
            Ok((_, result)) => result
                .values
                .iter()
                .map(|value| value.entity_name().to_string())
                .filter(|entity| export_refused(context, entity).is_some())
                .map(|entity| full_name_of(context, &entity))
                .collect(),
            Err(_) => Vec::new(),
        };
        if refused.is_empty() {
            kept.push(element_text.to_string());
        } else {
            unchecked.extend(refused);
        }
    }
    (
        format!("<entity-facade-xml>\n{}\n</entity-facade-xml>\n", kept.join("\n")),
        unchecked,
    )
}

/// An entity's full name, or `name` when the model does not know it.
fn full_name_of(context: &Context, name: &str) -> String {
    info::definition_info(&context.facade, name)
        .and_then(|detail| detail.get("fullEntityName").map(moqui_lib::object::to_plain_string))
        .filter(|full| !full.is_empty())
        .unwrap_or_else(|| name.to_string())
}

/// Entities whose rows hold credentials, which only the full tier with `ADMIN` exports (get#Credentials and
/// store#Credential keep them for `ADMIN`).
const CREDENTIAL_ENTITIES: &[&str] = &[
    "moqui.dev.DevAideCredential",
    "moqui.dev.DevAideServer",
    "moqui.dev.DevAideTaskSource",
];

/// Why `export#Records` does not export `name` for this caller, nor `get#EntityView` show its rows, or None: a
/// restricted entity for anyone (login keys, sign-in factors, secret configuration, the audit entities, a view over
/// one), and below the full tier with `ADMIN` a `moqui.security` entity, Dev AIDE's credential entities, or an entity
/// with an encrypted field (plans/archive/Security-Review-Medium.md SEC-DEV-01). Neither answers a password or encrypted
/// field to anyone: the data writer leaves them out without a full backup.
pub(crate) fn export_refused(context: &Context, name: &str) -> Option<String> {
    let full_name = info::definition_info(&context.facade, name)
        .and_then(|detail| detail.get("fullEntityName").map(moqui_lib::object::to_plain_string))
        .filter(|full| !full.is_empty())
        .unwrap_or_else(|| name.to_string());
    let admin = context.tier == Tier::Full && moqui_core::user::is_in_group("ADMIN").unwrap_or(false);
    let access = moqui_core::entity::sensitive::generic_access(&context.facade, name);
    if !access.read {
        return Some(format!("{full_name} is not exported by Dev AIDE"));
    }
    let credentials = full_name.starts_with("moqui.security.") || CREDENTIAL_ENTITIES.contains(&full_name.as_str());
    (!admin && (credentials || !access.encrypted.is_empty()))
        .then(|| format!("{full_name} holds credentials or encrypted fields: its records are exported by ADMIN only"))
}

/// `export#Records`: the records of an entity (`filter`, a JSON object of field values, narrows) as the elements of a
/// data file, for the view to insert into its buffer (12); at most a thousand.
fn export_records(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let name = entity_name_in(parameters);
    if let Some(refused) = export_refused(&context, &name) {
        return Err(LibError::new(refused));
    }
    let filter: BTreeMap<String, Value> = match parameters.get("filter") {
        Some(Value::String(raw)) if !raw.trim().is_empty() => {
            serde_json::from_str::<serde_json::Map<String, Json>>(raw)
                .map_err(|err| LibError::new(format!("filter: {err}")))?
                .into_iter()
                .map(|(key, value)| (key, moqui_lib::json::from_json(&value)))
                .collect()
        }
        Some(Value::Map(map)) => map.iter().map(|(key, value)| (key.clone(), value.clone())).collect(),
        _ => BTreeMap::new(),
    };
    let mut find = context.facade.find(&name)?;
    for (key, value) in &filter {
        find = find.eq(key, value.clone());
    }
    let count = find.count()?;
    if count > MAX_EXPORT {
        return Err(LibError::new(format!(
            "{name} has {count} records{}: narrow them to {MAX_EXPORT} or fewer",
            if filter.is_empty() { "" } else { " that match" }
        )));
    }
    let mut writer = moqui_core::entity::EntityDataWriter::new(&context.facade);
    writer.entity_name(&name);
    if !filter.is_empty() {
        writer.filter_map(filter);
    }
    let (document, written) = writer.text()?;
    // the records alone, without the document element
    let records = document
        .find("<entity-facade-xml")
        .and_then(|start| document[start..].find('>').map(|end| start + end + 1))
        .and_then(|from| {
            document
                .rfind("</entity-facade-xml>")
                .map(|to| document[from..to].trim().to_string())
        })
        .unwrap_or_default();
    // the writer names a record by its entity's short alias; the file's records go by the full name, as the views read them
    let records = match info::definition_info(&context.facade, &name) {
        Some(detail) => {
            let text_of = |key: &str| {
                detail
                    .get(key)
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            };
            let (alias, full) = (text_of("shortAlias"), text_of("fullEntityName"));
            if alias.is_empty() || full.is_empty() {
                records
            } else {
                records
                    .replace(&format!("<{alias} "), &format!("<{full} "))
                    .replace(&format!("<{alias}>"), &format!("<{full}>"))
                    .replace(&format!("<{alias}/>"), &format!("<{full}/>"))
                    .replace(&format!("</{alias}>"), &format!("</{full}>"))
            }
        }
        None => records,
    };
    let mut out = Parameters::new();
    out.insert("records".into(), Value::string(records));
    out.insert("count".into(), Value::I64(i64::try_from(written).unwrap_or(i64::MAX)));
    Ok(out)
}

/// `get#ViewSql`: the SQL of a view entity's find, as the view-entity editor's Run shows it with its first rows.
fn get_view_sql(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let name = entity_name_in(parameters);
    let mut out = Parameters::new();
    out.insert("sql".into(), Value::string(info::view_sql(&context.facade, &name, 20)?));
    Ok(out)
}

fn moqui_json(value: &Value) -> Json {
    moqui_lib::json::to_json(value)
}

/// `list#Entities`: the entities and view entities of the index, by name, with their component, file and whether
/// the site extends them; `filter` matches the name, `component` narrows.
fn list_entities(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let filter = text(parameters, "filter").to_lowercase();
    let components: Vec<String> = text(parameters, "component")
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    let kinds = match text(parameters, "kind").as_str() {
        "entity" => vec!["entity".to_string()],
        "view-entity" => vec!["view-entity".to_string()],
        _ => vec!["entity".to_string(), "view-entity".to_string()],
    };
    let rows = index::of_kinds(&context.factory, &kinds, &components, 20_000)?;
    let mut extended: BTreeMap<String, usize> = BTreeMap::new();
    for extension in index::extensions(&context.factory, &[])? {
        if extension.target.starts_with("entity:") {
            *extended.entry(extension.target.clone()).or_insert(0) += 1;
        }
    }
    let entities: Vec<Json> = rows
        .iter()
        .filter(|row| filter.is_empty() || row.name.to_lowercase().contains(&filter))
        .map(|row| {
            let mut out = shown(&context, row);
            out["extensions"] = json!(extended.get(&row.id).copied().unwrap_or(0));
            out["package"] = json!(row.name.rsplit_once('.').map_or("", |(package, _)| package));
            out["editUrl"] = json!(format!("/qapps/dev/TechnicalDesign/DataModel/Edit?artifact={}", row.id));
            out
        })
        .collect();
    let mut out = Parameters::new();
    out.insert("entities".into(), json_value(&entities));
    Ok(out)
}

/// The `type` attribute of a data file's `entity-facade-xml` root, read from the file's head; `None` when the file is
/// not a data file.
fn data_type_of(head: &str) -> Option<String> {
    let (_, tag) = head.split_once("<entity-facade-xml")?;
    let tag = tag.split('>').next().unwrap_or(tag);
    let kind = tag.split_once("type=").map_or(String::new(), |(_, rest)| {
        let mut value = rest.chars();
        let quote = value.next().unwrap_or('"');
        value.as_str().split(quote).next().unwrap_or("").to_string()
    });
    Some(kind)
}

/// `list#DataFiles`: the data files of the loaded components' `data` directories (12), by component, with their type
/// (seed, demo, install …), size and the Workspace link; `type` and `component` narrow, `filter` matches the path. A
/// file that cannot be read is left out with a warning.
fn list_data_files(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    use std::io::Read as _;
    let context = Context::of(ec, Tier::View)?;
    let filter = text(parameters, "filter").to_lowercase();
    let only_type = text(parameters, "type");
    let only_component = text(parameters, "component");
    let mut files = Vec::new();
    for component in context.factory.components().iter() {
        if !only_component.is_empty() && component.name != only_component {
            continue;
        }
        let mut paths = Vec::new();
        collect_xml(&component.location.join("data"), &mut paths);
        for path in paths {
            let mut head = vec![0u8; 4096];
            let read = std::fs::File::open(&path).and_then(|mut file| file.read(&mut head));
            let Ok(read) = read else {
                tracing::warn!("Data files: cannot read {}", path.display());
                continue;
            };
            let head = String::from_utf8_lossy(&head[..read]);
            let Some(kind) = data_type_of(&head) else {
                continue;
            };
            if !only_type.is_empty() && kind != only_type {
                continue;
            }
            let mut out = json!({
                "component": component.name,
                "type": kind,
                "fileName": path.file_name().map(|name| name.to_string_lossy().into_owned()),
                "size": std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0),
            });
            if let Some((root, relative)) = roots::locate(&context.roots, &path) {
                if !filter.is_empty() && !relative.to_lowercase().contains(&filter) {
                    continue;
                }
                out["rootId"] = json!(root.id);
                out["relativePath"] = json!(relative);
                out["site"] = json!(root.is_site_path(&relative));
                out["url"] = json!(workspace_url(&root.id, &relative, 1));
            } else if !filter.is_empty() {
                continue;
            }
            files.push(out);
        }
    }
    let mut out = Parameters::new();
    out.insert("files".into(), json_value(&files));
    Ok(out)
}

/// The XML files under `dir`, sorted, recursively.
fn collect_xml(dir: &Path, into: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<std::path::PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_xml(&path, into);
        } else if path.extension().is_some_and(|ext| ext == "xml") {
            into.push(path);
        }
    }
}

/// The entity's full name from `artifactId` (`entity:moqui.example.Example`) or `entityName`.
fn entity_name_in(parameters: &Parameters) -> String {
    let id = text(parameters, "artifactId");
    match id.split_once(':') {
        Some(("entity" | "view-entity", name)) => name.to_string(),
        _ if !id.is_empty() => id,
        _ => text(parameters, "entityName"),
    }
}

/// `get#EntityView`: everything the entity view shows of one entity.
fn get_entity_view(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let facade = &context.facade;
    let asked = entity_name_in(parameters);
    let detail = info::entity_detail(facade, &asked).ok_or_else(|| LibError::new(format!("no entity {asked}")))?;
    let detail_json = moqui_json(&Value::Map(detail));
    let full_name = detail_json["fullEntityName"].as_str().unwrap_or(&asked).to_string();
    let short_name = detail_json["entityName"].as_str().unwrap_or_default().to_string();
    let is_view = detail_json["isViewEntity"].as_bool().unwrap_or(false);
    let id = format!("entity:{full_name}");
    let mut out = Parameters::new();
    let artifact = index::describe(&context.factory, &id)?;
    let defining = artifact.as_ref().map(|row| shown(&context, row));
    // each field where it is defined: the entity's file, or an extend-entity of another component
    let fields: Vec<Json> = index::children(&context.factory, &id)?
        .iter()
        .filter(|row| row.kind == "field" || row.kind == "alias")
        .map(|row| {
            let mut field = site::located(&context, &row.path);
            field["name"] = json!(row.short_name);
            field["line"] = json!(row.line);
            field["fromExtension"] =
                json!(row.component != artifact.as_ref().map_or("", |artifact| &artifact.component));
            field["artifactId"] = json!(row.id);
            field
        })
        .collect();
    let users = index::refs(&context.factory, &id, Direction::In, &[])?;
    let extensions: Vec<Json> = users
        .iter()
        .filter(|entry| {
            entry.ref_type == "extend" && entry.other.as_ref().is_some_and(|other| other.kind == "extend-entity")
        })
        .map(|entry| {
            let mut extension = site::located(&context, &entry.path);
            extension["line"] = json!(entry.line);
            extension
        })
        .collect();
    let eecas: Vec<Json> = users
        .iter()
        .filter(|entry| entry.other.as_ref().is_some_and(|other| other.kind == "eeca"))
        .map(|entry| {
            let mut rule = entry.other.as_ref().map_or(Json::Null, |other| shown(&context, other));
            rule["refType"] = json!(entry.ref_type);
            rule
        })
        .collect();
    let used_by = users
        .iter()
        .filter(|entry| !matches!(entry.ref_type.as_str(), "extend" | "anchor"))
        .count();
    // where the view's edits go: in place in a site component's or a developed root's
    let defining_site = defining
        .as_ref()
        .is_some_and(|row| row["site"].as_bool().unwrap_or(false) || row["developed"].as_bool().unwrap_or(false));
    let in_place = defining_site || context.upstream_edits();
    let site_name = context.settings.default_site().map(str::to_string);
    let class = site_name.as_deref().map(site::class_of).unwrap_or_default();
    let target = if in_place {
        defining.as_ref().map(|row| {
            json!({ "rootId": row["rootId"], "path": row["relativePath"], "exists": true, "inPlace": true,
                "component": row["component"] })
        })
    } else {
        site::site_file(
            &context,
            "entity",
            &format!("{class}Entities.xml"),
            ".xml",
            Some(&format!("entity-name=\"{short_name}\"")),
        )
        .map(|file| {
            let mut target = file.json();
            target["inPlace"] = json!(false);
            target
        })
    };
    let seed = site::site_file(
        &context,
        "data",
        &format!("{class}SeedData.xml"),
        ".xml",
        Some("type=\"seed\""),
    )
    .map(|file| file.json());
    // the table against the fields
    let mut table = json!({ "exists": false, "columns": [], "missingColumns": [], "extraColumns": [] });
    if !is_view {
        match facade.table_columns(&full_name) {
            Ok(columns) => {
                let wanted: Vec<String> = detail_json["fields"]
                    .as_array()
                    .map(|fields| {
                        fields
                            .iter()
                            .filter_map(|field| field["columnName"].as_str().map(str::to_ascii_lowercase))
                            .collect()
                    })
                    .unwrap_or_default();
                let have: Vec<String> = columns.iter().map(|(name, _)| name.to_ascii_lowercase()).collect();
                let missing: Vec<&String> = wanted.iter().filter(|name| !have.contains(name)).collect();
                let extra: Vec<&String> = have.iter().filter(|name| !wanted.contains(name)).collect();
                table = json!({
                    "exists": !columns.is_empty(),
                    "columns": columns.iter().map(|(name, sql_type)| json!({ "name": name, "sqlType": sql_type })).collect::<Vec<_>>(),
                    "missingColumns": missing,
                    "extraColumns": extra,
                });
            }
            Err(err) => table["error"] = json!(err.to_string()),
        }
    }
    // the data: its count and first rows, read as the user; no row of an entity whose records are not exported to them, and
    // no password or encrypted field of any
    let mut data = json!({});
    if table["exists"].as_bool().unwrap_or(false) || is_view {
        match facade.find(&full_name).and_then(|find| find.count()) {
            Ok(count) => data["count"] = json!(count),
            Err(err) => data["error"] = json!(err.to_string()),
        }
        if let Some(withheld) = export_refused(&context, &full_name) {
            data["withheld"] = json!(withheld);
        } else if let Ok(rows) = facade.find(&full_name).and_then(|find| find.limit(10).list()) {
            let access = moqui_core::entity::sensitive::generic_access(facade, &full_name);
            data["rows"] = Json::Array(
                rows.iter()
                    .map(|row| {
                        Json::Object(
                            row.fields()
                                .iter()
                                .filter(|(name, _)| !access.hidden(name))
                                .map(|(name, value)| (name.to_string(), moqui_json(value)))
                                .collect(),
                        )
                    })
                    .collect(),
            );
        }
    }
    let group = detail_json["groupName"].as_str().map(str::to_string);
    let types: Vec<Json> = info::field_types(facade, group.as_deref())
        .into_iter()
        .map(|row| moqui_json(&Value::Map(row)))
        .collect();
    let view = json!({
        "entity": detail_json,
        "artifact": defining,
        "fields": fields,
        "extensions": extensions,
        "eecas": eecas,
        "usedByCount": used_by,
        "target": target,
        "seedFile": seed,
        "site": site_name,
        "inPlace": in_place,
        "upstream": !defining_site,
        "table": table,
        "data": data,
        "fieldTypes": types,
        "tier": context.tier.name(),
        "upstreamEdits": context.upstream_edits(),
    });
    out.insert("view".into(), json_value(&view));
    Ok(out)
}

/// `plan#EntityDdl`: the SQL of a change the table check never makes, to read before running it. Full tier.
fn plan_entity_ddl(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let name = entity_name_in(parameters);
    let statements = context.facade.plan_ddl(
        &name,
        &text(parameters, "action"),
        &text(parameters, "fieldName"),
        &text(parameters, "columnName"),
    )?;
    let table = context
        .facade
        .with_entity_table(&name)
        .ok_or_else(|| LibError::new(format!("no entity {name}")))?;
    let mut out = Parameters::new();
    out.insert("statements".into(), json_value(&statements));
    out.insert("tableName".into(), Value::string(table));
    Ok(out)
}

/// `run#EntityDdl`: run what [`plan_entity_ddl`] planned, when `confirmTable` is the table's name typed back; each
/// statement audited. Full tier: the extend tier never sees a destructive change.
fn run_entity_ddl(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let name = entity_name_in(parameters);
    let action = text(parameters, "action");
    let table = context
        .facade
        .with_entity_table(&name)
        .ok_or_else(|| LibError::new(format!("no entity {name}")))?;
    if !text(parameters, "confirmTable").eq_ignore_ascii_case(&table) {
        return Err(LibError::new(format!("type the table's name, {table}, to run it")));
    }
    let statements = context.facade.plan_ddl(
        &name,
        &action,
        &text(parameters, "fieldName"),
        &text(parameters, "columnName"),
    )?;
    let group = context.facade.group_of(&name).unwrap_or_default();
    let mut ran = Vec::new();
    for sql in &statements {
        let result = info::run_sql(&context.facade, &group, sql, 0);
        audit::record(
            &context.facade,
            &Write {
                action: "DAA_DDL",
                root: "",
                path: &name,
                detail: Some(json!({ "action": action, "sql": sql, "ok": result.is_ok(),
                    "error": result.as_ref().err().map(ToString::to_string) })),
                ..Write::default()
            },
        );
        match result {
            Ok(_) => ran.push(sql.clone()),
            Err(err) => {
                return Err(LibError::new(format!(
                    "{sql}: {err} (ran before it: {})",
                    if ran.is_empty() {
                        "nothing".to_string()
                    } else {
                        ran.join("; ")
                    }
                )))
            }
        }
    }
    context.facade.forget_tables();
    let mut out = Parameters::new();
    out.insert("ran".into(), json_value(&ran));
    Ok(out)
}

/// Load one data file the user may write into the database, audited: `load#SeedFile`, and a guided editor's seed
/// file after its Save (`crate::buffers`). Answers the records loaded.
pub(crate) fn load_data_file(
    context: &Context,
    root: &roots::Root,
    resolved: &crate::confine::Resolved,
) -> Result<i64, LibError> {
    context.may_write(root, &resolved.relative)?;
    if !resolved.relative.ends_with(".xml") {
        return Err(LibError::new("a seed data file is an XML file"));
    }
    let location = resolved.path.display().to_string();
    let loaded = moqui_core::entity::load_feed::load_entity_data(
        &context.facade,
        &location,
        &moqui_core::entity::load_feed::LoadOptions::default(),
    );
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_LOAD",
            root: &root.id,
            path: &resolved.relative,
            detail: Some(json!({ "records": loaded.as_ref().map(|result| result.records).ok(),
                "error": loaded.as_ref().err().map(ToString::to_string) })),
            ..Write::default()
        },
    );
    Ok(i64::try_from(loaded?.records).unwrap_or(i64::MAX))
}

/// `load#SeedFile`: load one data file of a site component into the database, as the modeler does after saving the
/// seed rows of a Picklist or Status field. Extend tier, site files only (or any file with the upstream toggle on).
fn load_seed_file(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let root = context.root(&text(parameters, "rootId"))?;
    let resolved = context.resolve(root, &text(parameters, "path"))?;
    let records = load_data_file(&context, root, &resolved)?;
    let mut out = Parameters::new();
    out.insert("records".into(), Value::I64(records));
    out.insert(
        "file".into(),
        Value::string(
            Path::new(&resolved.relative)
                .file_name()
                .map_or(String::new(), |name| name.to_string_lossy().into_owned()),
        ),
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use serde_json::Value as Json;

    #[test]
    fn a_data_type_is_the_type_attribute_of_the_root() {
        let kind = |head: &str| super::data_type_of(head);
        assert_eq!(
            kind("<?xml?>\n<entity-facade-xml type=\"seed\">\n<a/>").as_deref(),
            Some("seed")
        );
        assert_eq!(kind("<entity-facade-xml type='demo'>").as_deref(), Some("demo"));
        assert_eq!(kind("<entity-facade-xml>").as_deref(), Some(""));
        assert_eq!(kind("<entity-facade-xml><a type=\"x\"/>").as_deref(), Some(""));
        assert_eq!(kind("<entities/>"), None);
        // a head cut off after the attribute name, or a quote that is not ASCII, is read without a panic
        assert_eq!(kind("<entity-facade-xml type=").as_deref(), Some(""));
        assert_eq!(
            kind("<entity-facade-xml type=\u{201c}seed\u{201c}>").as_deref(),
            Some("seed")
        );
    }

    /// The entity view's operations (test/vectors/entity-view-vectors.json): each vector's outline is the one this layer
    /// reads, and its operations, which test/client/pages/DevAideEntity.page.js makes from that outline with the view's
    /// builders, give the expected text, comments and order kept. With MOQUI_REGENERATE_VECTORS set the outlines and
    /// texts are written instead, for review.
    #[test]
    fn the_entity_view_vectors_apply() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test/vectors/entity-view-vectors.json");
        let mut file: Json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let regenerate = std::env::var_os("MOQUI_REGENERATE_VECTORS").is_some();
        for vector in file["vectors"].as_array_mut().unwrap() {
            let name = vector["name"].as_str().unwrap_or_default().to_string();
            let input = vector["input"].as_str().unwrap().to_string();
            let outline = serde_json::to_value(moqui_lib::xml_edit::outline(&input).unwrap()).unwrap();
            if regenerate {
                vector["outline"] = outline;
            } else {
                assert_eq!(vector["outline"], outline, "{name}: the outline");
            }
            let Some(ops) = vector.get("ops").cloned() else {
                assert!(regenerate, "{name}: no ops");
                continue;
            };
            let ops: Vec<moqui_lib::xml_edit::Op> = serde_json::from_value(ops).unwrap();
            let applied = moqui_lib::xml_edit::apply(&input, &ops).unwrap_or_else(|err| panic!("{name}: {err}"));
            if regenerate {
                vector["expected"] = Json::String(applied.text);
            } else {
                assert_eq!(vector["expected"].as_str(), Some(applied.text.as_str()), "{name}");
            }
        }
        if regenerate {
            std::fs::write(&path, serde_json::to_string_pretty(&file).unwrap() + "\n").unwrap();
        }
    }
}
