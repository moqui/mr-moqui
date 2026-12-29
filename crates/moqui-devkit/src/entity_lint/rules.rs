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

//! Stable finding keys name a rule, the full entity and, where applicable, a field or a caller.
//! Checks that need knowledge of a business meaning are kept separate from enforceable violations.

use std::collections::{BTreeMap, BTreeSet};

use moqui_core::entity::{cache, fence, sensitive};
use moqui_core::service::mesh_admin::GUARDED_ENTITIES;
use moqui_db::model::{EntityDefinition, EntityModel, FieldDefinition, MasterDetail};

use super::Report;
use crate::index::{extract::ORIGIN_DERIVED, MemoryIndex};

fn field_rules(report: &mut Report, entity: &EntityDefinition, field: &FieldDefinition) {
    let name = field.name.as_str();
    let ty = field.field_type.as_str();
    let key = format!("{}.{}", entity.full_name, name);
    let mut reject = |rule: &str| {
        report.errors.insert(format!("{rule} {key}"));
    };
    let mut review = |rule: &str| {
        report.review.insert(format!("{rule} {key}"));
    };
    if !entity.rebuilt && field.is_pk {
        match ty {
            // Here the period itself identifies the fact (§3 K1), rather than the start of a validity range.
            "date-time" | "date"
                if matches!(
                    key.as_str(),
                    "mantle.account.invoice.InvoiceScheduleOccurrence.occurrenceDate"
                        | "moqui.maps.LocationTrailPoint.observedDate"
                ) => {}
            "date-time" | "date" | "time" => reject("date-in-key"),
            "text-medium" | "text-long" | "text-very-long" => review("mutable-text-key"),
            _ if name.ends_with("TypeEnumId") || name.ends_with("TypeId") => review("match-dimension-in-key"),
            _ => {}
        }
    }
    if name.ends_with("Json") && !matches!(ty, "text-very-long" | "json") {
        reject("bounded-json");
    }
    if name.ends_with("Ids") && matches!(ty, "text-medium" | "text-short") {
        reject("bounded-id-list");
    } else if name.ends_with("Ids") && ty.starts_with("text-") {
        review("id-list");
    }
    if name.ends_with("Millis") && ty != "number-integer" {
        reject("millis-type");
    }
    if name.ends_with("At") && matches!(ty, "date-time" | "number-integer") {
        reject("instant-at");
    } else if ty == "date-time" && !name.ends_with("Date") && name != "lastUpdatedStamp" {
        review("instant-name");
    }
    if ty == "date" && !name.ends_with("Day") {
        review("day-name");
    }
    if matches!(
        name,
        "expires"
            | "expiry"
            | "expiryDate"
            | "expiresDate"
            | "expirationDate"
            | "expireTime"
            | "expireStamp"
            | "leaseExpiresDate"
    ) {
        reject("expire-date-name");
    }
    if matches!(
        name,
        "createdDate" | "expireDate" | "leaseExpireDate" | "nextAttemptDate" | "lastAttemptDate"
    ) && ty != "date-time"
    {
        reject("instant-type");
    }
    if name == "createdByUserId" && ty != "id" {
        reject("creator-type");
    }
    if matches!(name, "createdDate" | "createdByUserId") && field.default_value.is_some() {
        reject("creation-default");
    }
    if matches!(name, "active" | "isActive" | "enabled" | "isEnabled") && ty == "text-indicator" {
        review("disabled-polarity");
    }
    if matches!(name, "comment" | "note" | "notes" | "noteText" | "commentText") {
        review("comments-name");
    }
    if name.ends_with("Flag") || name.ends_with("Indicator") {
        reject("boolean-suffix");
    }
    if name.ends_with("Digest") || name.ends_with("Fingerprint") {
        review("hash-name");
    }
    if name.ends_with("Hash") && matches!(ty, "text-intermediate" | "text-long" | "text-very-long" | "text-fts") {
        reject("oversize-hash");
    }
    if name.ends_with("Sha256") || matches!(name, "sha256" | "digest" | "checksum" | "contentChecksum") {
        review("content-hash");
    }
    if name == "operationKey"
        && (if entity.entity_name == "OperationReceipt" {
            ty != "id-long"
        } else {
            !matches!(ty, "text-medium" | "id-long")
        })
    {
        reject("operation-key-type");
    }
    if matches!(name, "leaseUntil" | "lastErrorText" | "nextRetryDate") {
        review("retry-lease-name");
    }
    if matches!(name, "state" | "phase" | "kind" | "status" | "statusEnumId") {
        review("class-or-lifecycle");
    }
    if name.ends_with("Rate") && ty.starts_with("number-") && ty != "number-rate" {
        review("rate-type");
    }
    if !field.is_pk && matches!(ty, "id" | "id-long") {
        let related = entity
            .relationships
            .iter()
            .filter(|rel| !rel.is_auto_reverse && matches!(rel.relationship_type.as_str(), "one" | "one-nofk"))
            .filter(|rel| rel.key_pairs.iter().any(|(source, _)| source == name));
        if name == "statusId" && !related.clone().any(|rel| rel.related == "moqui.basic.StatusItem") {
            review("status-relationship");
        }
        if related.count() == 0 {
            review(if name.ends_with("Id") {
                "id-without-relationship"
            } else {
                "review-id-type"
            });
        }
    }
}

// K5: add source -> target edges here with each split, merge or rename. Several sources may name one target.
// The predicates are the runtime's, not a second copy of its guarded names.
const LINEAGE: &[(&str, &str)] = &[
    ("moqui.server.instance.AppInstance", "AppInstanceObserved"),
    ("moqui.server.instance.AppInstance", "AppInstancePairing"),
    ("moqui.server.instance.AppInstance", "AppInstanceSeal"),
    ("moqui.security.UserLoginKey", "UserLoginKeyUse"),
    ("moqui.basic.email.EmailMessage", "EmailMessageRemote"),
    ("moqui.basic.email.EmailAccount", "EmailAccountSync"),
    ("moqui.resource.GitRepository", "GitRepositoryState"),
    ("moqui.resource.GitWebhook", "GitWebhookState"),
    ("moqui.resource.GitCiSecret", "GitCiSecretUse"),
    ("moqui.basic.email.EmailRule", "EmailRuleCondition"),
    ("moqui.basic.email.EmailRule", "EmailRuleAction"),
    ("moqui.edge.EdgeSenderLock", "NamedLock"),
    ("moqui.server.AcmeOrderLock", "NamedLock"),
    ("moqui.resource.GitLease", "NamedLock"),
    ("moqui.monitor.MonitorScopeLock", "NamedLock"),
    ("moqui.service.semaphore.ServiceParameterSemaphore", "NamedLock"),
    ("moqui.maps.LocationShareOwner", "NamedLock"),
    ("moqui.call.CallLimitLock", "NamedLock"),
    ("moqui.agent.code.AgentCodeSetting", "InstancePreference"),
    ("moqui.agent.code.AgentCodePolicy", "InstancePreference"),
    ("moqui.dev.DevAideSetting", "InstancePreference"),
    ("moqui.security.public.AccountAttempt", "NamedLock"),
    ("moqui.server.OperationResult", "OperationReceipt"),
    ("moqui.server.OperationResult", "BackupRequestLedger"),
    ("moqui.basic.client.ClientRequestRef", "OperationReceipt"),
    ("moqui.security.public.AccountAttempt", "BucketCounter"),
    ("moqui.maps.MapProviderDayCount", "BucketCounter"),
    ("moqui.call.SmsSendCount", "BucketCounter"),
    ("moqui.chat.ChatBridgeMediaDay", "BucketCounter"),
    ("moqui.resource.GitReviewRefusal", "BucketCounter"),
    ("moqui.screen.ScreenScheduled", "ReportSchedule"),
    ("moqui.call.CallRecordingConsent", "CallNoticeConsent"),
    ("moqui.call.CallTranscriptConsent", "CallNoticeConsent"),
    ("moqui.call.CallRecordingConsentHistory", "CallNoticeConsentHistory"),
    ("moqui.call.CallTranscriptConsentHistory", "CallNoticeConsentHistory"),
    ("moqui.report.Definition", "ReportDefinition"),
    ("moqui.report.DefinitionVersion", "ReportDefinitionVersion"),
    ("moqui.report.DefinitionReference", "ReportDefinitionReference"),
    ("moqui.agent.AgentTrigger", "AgentTriggerState"),
    ("moqui.call.VoiceTrunk", "VoiceTrunkState"),
    ("moqui.call.SipDevice", "SipDeviceState"),
    ("moqui.call.RingGroup", "RingGroupState"),
    ("moqui.call.CallQueue", "CallQueueState"),
    ("moqui.call.SmsSpamRule", "SmsSpamRuleState"),
    ("moqui.agent.AgentScorerAttach", "AgentScorerAttachState"),
    ("moqui.chat.MeshRadio", "MeshRadioState"),
    ("moqui.maps.MapLayer", "MapLayerSource"),
    ("moqui.maps.MapOverlay", "MapOverlayTiles"),
    ("moqui.maps.GeoDataSet", "GeoDataSetState"),
    // D2: a list of ids in a text field made a join entity
    (
        "moqui.security.CapabilityBundleArtifact",
        "CapabilityBundleArtifactFilter",
    ),
    ("moqui.resource.CollabDocument", "CollabDocumentEditor"),
    ("mantle.work.effort.WorkEffort", "WorkEffortMethod"),
    ("mantle.work.effort.WorkEffort", "ProductionRun"),
    ("mantle.work.effort.WorkEffort", "ProductionOperation"),
    ("mantle.work.effort.WorkEffort", "WorkEffortProcessPolicy"),
    ("mantle.work.effort.WorkEffortAssoc", "RoutingOperationStandard"),
    ("mantle.work.effort.WorkEffortAssoc", "WorkEffortRecurrenceInstance"),
    ("mantle.request.Request", "OrderChangeRequest"),
    ("mantle.request.Request", "WarrantyClaim"),
    ("mantle.order.OrderHeader", "OrderRecurrence"),
    ("mantle.product.asset.PhysicalInventory", "InventoryCount"),
    ("mantle.product.ProductOtherIdentification", "ProductIdentification"),
    ("mantle.humanres.employment.EmploymentChange", "EmploymentChangePay"),
    (
        "mantle.marketing.campaign.MarketingCampaign",
        "MarketingCampaignSummary",
    ),
];

// K5 for a lock merged into one scope of `NamedLock`: the guard lists name the scope, not the entity, so the source's
// fence and sim protections are checked against the scope lists the runtime reads.
const SCOPED_LINEAGE: &[(&str, &str)] = &[("moqui.llm.LlmQuotaLock", "LlmQuota")];

pub(super) fn check_scoped_inheritance(report: &mut Report, source: &str, scope: &str) {
    let mut target = protections("moqui.server.NamedLock");
    if fence::allows_lock_scope(scope) {
        target.insert("fence");
    }
    if cache::SIM_PRODUCTION_LOCK_SCOPES.contains(&scope) {
        target.insert("sim");
    }
    for missing in protections(source).difference(&target) {
        report
            .errors
            .insert(format!("missing-{missing}-protection NamedLock:{scope} from {source}"));
    }
}

fn protections(name: &str) -> BTreeSet<&'static str> {
    let short = name.rsplit('.').next().unwrap_or(name);
    [
        ("identity", sensitive::is_identity_admin_entity(name)),
        ("secret", sensitive::is_secret_config_entity(name)),
        ("audit", sensitive::is_audit_entity(name)),
        ("host", sensitive::is_host_config_entity(name)),
        ("service", sensitive::is_service_written_entity(name)),
        ("mesh", GUARDED_ENTITIES.contains(&short)),
        ("fence", fence::allows_entity(name)),
        ("sim", cache::SIM_PRODUCTION_ENTITIES.contains(&name)),
    ]
    .into_iter()
    .filter_map(|(key, present)| present.then_some(key))
    .collect()
}

pub(super) fn check_inheritance(report: &mut Report, source: &str, target: &str) {
    for missing in protections(source).difference(&protections(target)) {
        report
            .errors
            .insert(format!("missing-{missing}-protection {target} from {source}"));
    }
}

/// Whether a field of this name lets whoever knows its value, or wrote the row, act as someone: the hash or text of a
/// token, a code, a PIN or a password, or the user something runs as.
fn is_credential_field(name: &str) -> bool {
    const HASHED: &[&str] = &[
        "token",
        "code",
        "pin",
        "password",
        "credential",
        "capability",
        "verifier",
        "refresh",
        "returnkey",
    ];
    matches!(
        name,
        "token" | "accessToken" | "sessionToken" | "refreshToken" | "publishToken" | "keyHash" | "runAsUserId"
    ) || name.strip_suffix("Hash").is_some_and(|stem| {
        let stem = stem.to_ascii_lowercase();
        HASHED.iter().any(|end| stem.ends_with(end))
    })
}

/// An entity that holds a credential says what the generic tools may do with it: by one of the lists of `sensitive.rs`,
/// or by its `generic-access`, `any` where the row lets nobody in.
fn check_generic_access(report: &mut Report, entity: &EntityDefinition) {
    if entity.generic_access.is_some()
        || sensitive::is_generic_write_refused(&entity.full_name)
        || sensitive::is_user_account_entity(&entity.full_name)
    {
        return;
    }
    if let Some(field) = entity.fields.iter().find(|field| is_credential_field(&field.name)) {
        report.errors.insert(format!(
            "credential-without-generic-access {}.{}",
            entity.full_name, field.name
        ));
    }
}

fn check_references(report: &mut Report, model: &EntityModel, index: &MemoryIndex) {
    let mut referenced = BTreeSet::new();
    let mut deprecated = BTreeSet::new();
    for entity in model.entities() {
        if entity.deprecated {
            deprecated.insert(format!("entity:{}", entity.full_name));
        }
        for field in entity.fields.iter().filter(|field| field.deprecated) {
            deprecated.insert(format!("field:{}.{}", entity.full_name, field.name));
        }
        for alias in entity.aliases.iter().filter(|alias| alias.deprecated) {
            deprecated.insert(format!("field:{}.{}", entity.full_name, alias.name));
        }
    }
    // Keep occurrences separate within one artifact without invalidating known references on line moves.
    let mut counts = BTreeMap::new();
    let mut deprecated_sites = Vec::new();
    let mut note = |target: &str, from: &str, kind: &str| {
        if deprecated.contains(target) {
            let site = format!("deprecated-reference {target} from {from} {kind}");
            let number = counts.entry(site.clone()).or_insert(0usize);
            *number += 1;
            deprecated_sites.push(format!("{site} #{number}"));
        }
    };
    // Data files can also call a service. The element gives its name without the verb/noun separator.
    let services: BTreeSet<_> = index
        .artifacts
        .iter()
        .filter_map(|a| a.id.strip_prefix("service:").map(|name| name.replace('#', "")))
        .collect();
    for (_, reference) in &index.refs {
        if reference.origin == ORIGIN_DERIVED {
            continue;
        }
        if let Some(id) = &reference.to_id {
            if let Some(name) = id.strip_prefix("entity:") {
                referenced.insert(name);
            }
            note(id, &reference.from, &reference.ref_type);
        } else if reference.ref_type == "data"
            && !services.contains(&reference.to_name.replace('-', ""))
            && model.entity(&reference.to_name).is_err()
        {
            report.errors.insert(format!(
                "unknown-data-entity {} from {}",
                reference.to_name, reference.from
            ));
        }
    }
    for (_, binding) in &index.bindings {
        if binding.origin != ORIGIN_DERIVED {
            note(&binding.to_id, &binding.from, "binding");
        }
    }
    // A member's alias-all or an implicit relationship key can refer to a deprecated field
    // without the caller spelling its name. Inspect the linked definitions too.
    for entity in model.entities() {
        for alias in entity.aliases.iter().filter(|alias| alias.deprecated) {
            let id = format!("field:{}.{}", entity.full_name, alias.name);
            note(&id, &entity.full_name, "view-alias");
        }
        for rel in entity.relationships.iter().filter(|rel| !rel.is_auto_reverse) {
            let from = format!("relationship:{}@{}", entity.full_name, rel.name);
            for (local, target) in &rel.key_pairs {
                note(&format!("field:{}.{}", entity.full_name, local), &from, "local-key");
                note(&format!("field:{}.{}", rel.related, target), &from, "related-key");
            }
        }
    }
    report.errors.extend(deprecated_sites);
    for entity in model.entities() {
        if entity.package_name != "moqui.test" && !referenced.contains(entity.full_name.as_str()) {
            let guards = protections(&entity.full_name);
            if guards.is_empty() {
                report
                    .review
                    .insert(format!("no-static-reference {}", entity.full_name));
            } else {
                report
                    .review
                    .insert(format!("guarded-no-static-reference {} {guards:?}", entity.full_name));
            }
        }
    }
}

/// A master's details name relationships of the entity they read, by name or short alias as the master read resolves
/// them (`query_rest.rs`, `attach_detail_list`), and a `use-master` names a master of the related entity: a retired
/// relationship left in a master fails every read of it. `path` is the master and the details above, `master/a/b`.
fn check_master_details(
    report: &mut Report,
    model: &EntityModel,
    entity: &EntityDefinition,
    path: &str,
    details: &[MasterDetail],
) {
    for detail in details {
        let here = format!("{path}/{}", detail.relationship);
        let Some(relationship) = entity
            .relationships
            .iter()
            .find(|rel| rel.matches(&detail.relationship))
        else {
            report
                .errors
                .insert(format!("master-detail-relationship {}#{here}", entity.full_name));
            continue;
        };
        let Some(related) = model.entity_full(&relationship.related) else {
            continue;
        };
        if let Some(name) = &detail.use_master {
            if !related.masters.iter().any(|master| &master.name == name) {
                report
                    .errors
                    .insert(format!("master-detail-use-master {}#{here} {name}", entity.full_name));
            }
        }
        check_master_details(report, model, related, &here, &detail.details);
    }
}

pub(super) fn lint(model: &EntityModel, index: &MemoryIndex) -> Report {
    let mut report = Report::default();
    let mut owners = BTreeMap::<_, Vec<_>>::new();
    for entity in model.entities() {
        for master in &entity.masters {
            check_master_details(&mut report, model, entity, &master.name, &master.details);
        }
        if entity.is_view || entity.package_name == "moqui.test" {
            continue;
        }
        if !entity.rebuilt {
            if let [key] = entity.pk_field_names().as_slice() {
                owners.entry(*key).or_default().push(&entity.full_name);
            }
        }
        for field in &entity.fields {
            field_rules(&mut report, entity, field);
        }
        check_generic_access(&mut report, entity);
        for rel in entity
            .relationships
            .iter()
            .filter(|rel| !rel.is_auto_reverse && rel.relationship_type == "one")
        {
            if let Some(other) = model.entity_full(&rel.related) {
                let content = |e: &EntityDefinition| e.group.as_deref() == Some("content");
                if content(entity) != content(other) {
                    report
                        .errors
                        .insert(format!("cross-content-foreign-key {}.{}", entity.full_name, rel.name));
                }
                // a log may be kept in a database of its own (a group of its own) one day, which no foreign key crosses
                let log = |e: &EntityDefinition| e.entity_use == "logging";
                if log(entity) != log(other) {
                    report
                        .errors
                        .insert(format!("log-foreign-key {}.{}", entity.full_name, rel.name));
                }
            }
        }
    }
    for (key, entities) in owners {
        if entities.len() > 1 {
            for name in entities {
                report.review.insert(format!("shared-key-name {name}.{key}"));
            }
        }
    }
    for &(source, scope) in SCOPED_LINEAGE {
        check_scoped_inheritance(&mut report, source, scope);
    }
    for &(source, destination) in LINEAGE {
        if let Ok(target) = model.entity(destination) {
            check_inheritance(&mut report, source, &target.full_name);
            if let Some(original) = model.entity_full(source) {
                for field in &target.fields {
                    if let Some(old) = original.field(&field.name) {
                        if (old.enable_audit_log.is_some() && field.enable_audit_log != old.enable_audit_log)
                            || (old.encrypt
                                && (!field.encrypt || old.audit != field.audit || old.audit_hmac != field.audit_hmac))
                        {
                            report.errors.insert(format!(
                                "changed-field-protection {}.{} from {source}",
                                target.full_name, field.name
                            ));
                        }
                    }
                }
            }
        }
    }
    check_references(&mut report, model, index);
    report
}

// Catalog failures a model-only boot otherwise misses (Step 1 catalog comparison).
pub(super) fn storage_rules(model: &EntityModel, profiles: &moqui_db::dialect::Dialects, report: &mut Report) {
    use moqui_db::sql;
    for name in ["postgres", "mysql", "mysql8"] {
        let Some(dialect) = profiles.get(name) else { continue };
        let mut shared_names = BTreeMap::new();
        let mut register = |report: &mut Report, namespace: &str, group: &str, mut physical: String, owner: String| {
            // PostgreSQL clips identifiers after folding, retaining only whole characters within 63 bytes.
            if name == "postgres" {
                physical.truncate(physical.floor_char_boundary(63));
            } else if namespace == "column" {
                physical.make_ascii_lowercase();
            }
            if let Some(other) = shared_names.insert(
                (namespace.to_owned(), group.to_owned(), physical.clone()),
                owner.clone(),
            ) {
                report
                    .errors
                    .insert(format!("duplicate-{namespace} {name} {physical} {other} {owner}"));
            }
        };
        for e in model
            .entities()
            .iter()
            .filter(|e| !e.is_view && e.package_name != "moqui.test")
        {
            let group = e.group.as_deref().unwrap_or("transactional");
            for field in &e.fields {
                register(
                    report,
                    "column",
                    &e.full_name,
                    sql::physical_column_name(dialect, &field.column_name),
                    format!("{}.{}", e.full_name, field.name),
                );
            }
            if name == "postgres" {
                register(
                    report,
                    "relation",
                    group,
                    sql::physical_name(dialect, &e.table_name),
                    e.full_name.clone(),
                );
                for index in &e.indexes {
                    register(
                        report,
                        "relation",
                        group,
                        sql::physical_name(dialect, &index.name),
                        format!("{}.{}", e.full_name, index.name),
                    );
                }
            } else {
                for rel in e
                    .relationships
                    .iter()
                    .filter(|rel| rel.relationship_type == "one" && !rel.is_auto_reverse)
                {
                    let constraint = sql::foreign_key_name(e, rel, dialect).to_ascii_lowercase();
                    register(
                        report,
                        "foreign-key",
                        group,
                        constraint,
                        format!("{}.{} {:?}", e.full_name, rel.name, rel.key_pairs),
                    );
                }
                if dialect.character_set.as_deref() == Some("utf8mb4") {
                    // A lower bound suffices. Other storage types contribute additional bytes.
                    let chars = |field: &moqui_db::model::FieldDefinition| -> Option<u32> {
                        let ty = sql::field_sql_type(model, dialect, field).ok()?;
                        let size = ty.strip_prefix("VARCHAR(").or_else(|| ty.strip_prefix("CHAR("))?;
                        size.strip_suffix(')')?.parse().ok()
                    };
                    let count = e
                        .fields
                        .iter()
                        .filter(|field| field.is_pk)
                        .filter_map(chars)
                        .fold(0u32, u32::saturating_add);
                    if count > 3072 / 4 {
                        report.errors.insert(format!(
                            "oversize-key {name} {} {count} utf8mb4 characters",
                            e.full_name
                        ));
                    }
                }
            }
        }
    }
}

pub(super) fn is_guarded(name: &str) -> bool {
    !protections(name).is_empty()
}
