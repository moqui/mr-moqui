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

//! One mapping per legacy table keeps distinct IDs even when the Java sequences collided.
//! Evidence files are addressed by an offline manifest. Never dereference a source URL.
use super::{encode, owners::table, proof::project_columns, Journal, Mapper, Mapping, Outcome, Set};
use jiff::Timestamp;
use moqui_core::{
    entity::EntityFacade,
    resource::blob::{blob_id, is_blob_id, BlobStore, Expected},
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const USE: &str = "moqui.resource.ProtectedContentUse";
const CONTENT: &str = "mantle.record.RecordContent";
const PARTY: &str = "mantle.party.PartyContent";

#[derive(Clone, Copy)]
struct Source {
    name: &'static str,
    key: &'static str,
    parent: &'static str,
    field: &'static str,
    columns: &'static str,
}
const PLAIN: &str = "content_location content_type_enum_id description content_date user_id last_updated_stamp";
const SOURCES:[Source;9]=[
    Source {
        name: "invoice_content",
        key: "invoice_content_id",
        parent: "mantle.account.invoice.Invoice",
        field: "invoiceId",
        columns: PLAIN,
    },
    Source {
        name: "payment_content",
        key: "payment_content_id",
        parent: "mantle.account.payment.Payment",
        field: "paymentId",
        columns: PLAIN,
    },
    Source {
        name: "payment_method_content",
        key: "payment_method_content_id",
        parent: "mantle.account.method.PaymentMethod",
        field: "paymentMethodId",
        columns: PLAIN,
    },
    Source {
        name: "agreement_content",
        key: "agreement_content_id",
        parent: "mantle.party.agreement.Agreement",
        field: "agreementId",
        columns: PLAIN,
    },
    Source {
        name: "request_content",
        key: "request_content_id",
        parent: "mantle.request.Request",
        field: "requestId",
        columns: "request_id content_location content_type_enum_id content_date description user_id last_updated_stamp",
    },
    Source {
        name: "facility_content",
        key: "facility_content_id",
        parent: "mantle.facility.Facility",
        field: "facilityId",
        columns: "facility_id content_location facility_content_type_enum_id content_date last_updated_stamp",
    },
    Source {
        name: "communication_event_content",
        key: "communication_event_content_id",
        parent: "mantle.party.communication.CommunicationEvent",
        field: "communicationEventId",
        columns: "communication_event_id content_location content_type_enum_id description content_date user_id sequence_num last_updated_stamp",
    },
    Source {
        name: "asset_maintenance_content",
        key: "asset_maintenance_id content_date",
        parent: "mantle.product.maintenance.AssetMaintenance",
        field: "assetMaintenanceId",
        columns: "content_type_enum_id content_location description user_id last_updated_stamp",
    },
    Source {
        name: "party_content",
        key: "party_content_id",
        parent: "mantle.party.Party",
        field: "partyId",
        columns: "party_id content_location party_content_type_enum_id description content_date viewed_date user_id party_id_type_enum_id original_party_content_id last_updated_stamp",
    },
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    snapshot: String,
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Entry {
    table: String,
    id: String,
    #[serde(default)]
    content_date: Option<String>,
    location: String,
    observed_at: String,
    sha256: Option<String>,
    original_hash: Option<String>,
}
struct Observation {
    location: String,
    observed_at: Timestamp,
    digest: Option<String>,
    original: Option<String>,
}
impl Observation {
    fn status(&self) -> &'static str {
        match (&self.digest, &self.original) {
            (None, _) => "missing",
            (Some(_), None) => "unverified",
            (Some(a), Some(b)) if a == b => "verified",
            _ => "mismatch",
        }
    }
}
type Lookup = BTreeMap<(String, String), Observation>;
fn observations(snapshot: &str, raw: &[u8]) -> Result<Lookup, Error> {
    let invalid = || Error::new("Invalid or duplicate Java content observation");
    let index: Index = serde_json::from_slice(raw).map_err(|_| invalid())?;
    if index.snapshot != snapshot {
        return Err(invalid());
    }
    let mut out = Lookup::new();
    for item in index.entries {
        let src = SOURCES.iter().find(|s| s.name == item.table).ok_or_else(invalid)?;
        if item.id.is_empty()
            || item.content_date.is_some() != src.key.contains(' ')
            || [&item.sha256, &item.original_hash]
                .into_iter()
                .flatten()
                .any(|h| !is_blob_id(h))
        {
            return Err(invalid());
        }
        let mut key = vec![Value::string(item.id)];
        if let Some(at) = item.content_date {
            key.push(Value::Timestamp(at.parse().map_err(|_| invalid())?));
        }
        let entry = Observation {
            location: item.location,
            observed_at: item.observed_at.parse().map_err(|_| invalid())?,
            digest: item.sha256,
            original: item.original_hash,
        };
        if out.insert((item.table, encode(&key)?), entry).is_some() {
            return Err(invalid());
        }
    }
    Ok(out)
}
struct Files<'a> {
    facade: &'a EntityFacade,
    directory: PathBuf,
    entries: Lookup,
}
pub fn prepare<'a>(
    snapshot: &str,
    facade: &'a EntityFacade,
    manifest: Option<(&Path, &[u8])>,
) -> Result<(Set, impl Mapper + 'a), Error> {
    let mut mappings = vec![];
    for src in SOURCES {
        let columns = if src.columns == PLAIN {
            format!("{}_id {PLAIN}", src.name.trim_end_matches("_content"))
        } else {
            src.columns.to_owned()
        };
        let t = table(src.name, src.key, &columns);
        for (name, entity) in [(format!("use_{}", src.name), USE), (src.name.to_owned(), CONTENT)] {
            mappings.push(Mapping {
                name,
                entity: entity.into(),
                role: src.parent.into(),
                table: t.clone(),
            });
        }
        if src.name == "party_content" {
            mappings.push(Mapping {
                name: "party_slots".into(),
                entity: PARTY.into(),
                role: src.parent.into(),
                table: t,
            });
        }
    }
    let (directory, entries, revision) = if let Some((dir, raw)) = manifest {
        (
            dir.into(),
            observations(snapshot, raw)?,
            format!("java-content-1-{}", blob_id(raw)),
        )
    } else {
        (PathBuf::new(), Lookup::new(), "java-content-1".into())
    };
    Ok((
        Set {
            snapshot: snapshot.into(),
            revision,
            mappings,
        },
        Files {
            facade,
            directory,
            entries,
        },
    ))
}

fn slot(kind: &str) -> Option<bool> {
    match kind {
        "PcntInternal" | "PcntUserDefined" => Some(false),
        "PcntPrimaryImage"
        | "PcntLogoImage"
        | "PcntFaceImage"
        | "PcntVendorShipping"
        | "PcntInvoiceMessageFrom"
        | "PcntInvoiceMessageTo"
        | "PcntPaymentSignaturePrimary"
        | "PcntPaymentSignatureSecondary"
        | "PcntIdentityDocument"
        | "PcntEmplAuthzDocument"
        | "PcntBio"
        | "PcntConstitution" => Some(true),
        _ => None,
    }
}
fn identifier(name: &str, key: &str) -> Value {
    let id = blob_id(format!("{name}:{key}").as_bytes());
    Value::string(format!("JAVA_RC_{}", &id[..32]))
}
fn store(facade: &EntityFacade, directory: &Path, digest: &str) -> Result<(), Error> {
    let path = directory.join(digest);
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(Error::new("Expected a regular content file"));
    }
    let mut file = std::fs::File::open(path).map_err(|_| Error::new("Unavailable content file"))?;
    let size = file
        .metadata()
        .map_err(|_| Error::new("Unavailable content metadata"))?
        .len();
    BlobStore::new(facade.clone()).put(
        &mut file,
        &Expected {
            id: Some(digest.into()),
            size: Some(size),
        },
        size,
    )?;
    Ok(())
}
fn text<'a>(row: &'a ValueMap, k: &str) -> &'a str {
    row.get(k).and_then(Value::as_str).unwrap_or_default()
}

impl Mapper for Files<'_> {
    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, j: &Journal) -> Result<Outcome, Error> {
        let src = SOURCES
            .iter()
            .find(|s| s.name == m.table.name)
            .ok_or_else(|| Error::new("Unknown source for record content"))?;
        let key = m.table.key(source)?;
        let mut legacy = project_columns(source);
        if src.name == "party_content" {
            let Some(typed) = slot(text(&legacy, "partyContentTypeEnumId")) else {
                return Ok(Outcome::Failed("unknown_party_slot"));
            };
            if typed != (m.entity == PARTY) {
                return Ok(Outcome::Excluded(if typed { "typed_slot" } else { "party_upload" }));
            }
            if typed {
                return Ok(Outcome::Write { row: legacy, key });
            }
            if ["originalPartyContentId", "partyIdTypeEnumId", "viewedDate"]
                .iter()
                .any(|k| !legacy[*k].is_null())
            {
                return Ok(Outcome::Failed("party_upload_specialized"));
            }
        }
        let parent = &legacy[src.field];
        if parent.as_str().is_none_or(str::is_empty) {
            return Ok(Outcome::Failed("content_parent_required"));
        }
        let Some(record) = self
            .facade
            .find(src.parent)?
            .eq(src.field, parent.clone())
            .use_cache(false)
            .one()?
        else {
            return Ok(Outcome::Failed("content_parent_unknown"));
        };
        let old = encode(&key)?;
        let entry = self.entries.get(&(src.name.into(), old.clone()));
        if entry.is_some_and(|r| r.location != text(&legacy, "contentLocation")) {
            return Ok(Outcome::Failed("content_location_changed"));
        }
        let status = entry.map_or("missing", Observation::status);
        let digest = entry.and_then(|v| v.digest.as_deref());
        let mut row = ValueMap::default();
        row.insert("recordEntityName".into(), Value::string(src.parent));
        row.insert("recordId".into(), parent.clone());
        row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
        row.insert(
            "observedDate".into(),
            entry.map_or(Value::Null, |e| Value::Timestamp(e.observed_at)),
        );
        let kind = legacy
            .shift_remove("contentTypeEnumId")
            .or_else(|| legacy.shift_remove("partyContentTypeEnumId"))
            .or_else(|| legacy.shift_remove("facilityContentTypeEnumId"))
            .unwrap_or(Value::Null);
        // Keep in sync with RequestContent.js. Unclassified files and case summaries stay internal.
        let external = src.name == "request_content"
            && matches!(
                kind.as_str(),
                Some(
                    "RqCntCustomerShared"
                        | "RqCntUserDefined"
                        | "RqCntDocumentation"
                        | "RqCntStory"
                        | "RqCntImage"
                        | "RqCntRfqPublished"
                )
            );
        let id = identifier(&m.name, &old);
        if m.entity == USE {
            if let Some(hash) = digest {
                if store(self.facade, &self.directory, hash).is_err() {
                    return Ok(Outcome::Failed("content_byte_verification_failed"));
                }
            }
            let purpose = match (src.name, kind.as_str()) {
                ("invoice_content", Some("IctInvoiceDocument")) => "invoice-pdf",
                _ => "attachment",
            };
            row.insert("contentUseId".into(), id.clone());
            row.insert("purpose".into(), Value::string(purpose));
            row.insert(
                "audience".into(),
                Value::string(if external { "external" } else { "internal" }),
            );
            row.insert(
                "verified".into(),
                Value::string(if status == "verified" { "Y" } else { "N" }),
            );
            row.insert("blobId".into(), digest.map_or(Value::Null, Value::string));
            row.insert(
                "originalHash".into(),
                entry
                    .and_then(|e| e.original.as_deref())
                    .map_or(Value::Null, Value::string),
            );
        } else {
            let name = format!("use_{}", src.name);
            let Some(saved) = j.resolve(&name, &key)? else {
                return Ok(Outcome::Blocked { mapping: name, key });
            };
            row.insert("recordContentId".into(), id.clone());
            row.insert("contentUseId".into(), saved[0].clone());
            row.insert("contentHash".into(), digest.map_or(Value::Null, Value::string));
            row.insert("importedEvidenceStatus".into(), Value::string(status));
            if src.name == "invoice_content" && kind.as_str() == Some("IctInvoiceDocument") {
                row.insert("isImmutable".into(), Value::string("Y"));
            }
            row.insert("contentTypeEnumId".into(), kind);
            row.insert(
                "audienceEnumId".into(),
                Value::string(if external { "RecExternal" } else { "RecInternal" }),
            );
            for name in ["contentLocation", "contentDate", "description", "userId", "sequenceNum"] {
                row.insert(name.into(), legacy.shift_remove(name).unwrap_or(Value::Null));
            }
            let field = |name: &str| {
                record
                    .get(name)
                    .filter(|v| !v.is_null() && v.as_str() != Some("_NA_"))
                    .cloned()
            };
            let mut owner = field("organizationPartyId").or_else(|| field("ownerPartyId"));
            if matches!(src.name, "invoice_content" | "payment_content") {
                owner = field("overrideOrgPartyId");
                for (name, source) in [
                    ("scopeFromPartyId", "fromPartyId"),
                    ("scopeToPartyId", "toPartyId"),
                    ("scopeOverrideOrgPartyId", "overrideOrgPartyId"),
                ] {
                    if let Some(v) = field(source) {
                        if owner.is_none()
                            && self
                                .facade
                                .find("mantle.party.PartyRole")?
                                .eq("partyId", v.clone())
                                .eq("roleTypeId", Value::string("OrgInternal"))
                                .one()?
                                .is_some()
                        {
                            owner = Some(v.clone())
                        }
                        row.insert(name.into(), v);
                    }
                }
            }
            if let Some(ref party) = owner {
                if self
                    .facade
                    .find("mantle.party.PartyRole")?
                    .eq("partyId", party.clone())
                    .eq("roleTypeId", Value::string("OrgInternal"))
                    .one()?
                    .is_none()
                {
                    owner = None;
                }
            }
            row.insert("organizationPartyId".into(), owner.unwrap_or(Value::Null));
        }
        Ok(Outcome::Write { key: vec![id], row })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manifests_bind_the_snapshot_and_full_original_key() {
        let digest = blob_id(&[0, 255, 128, 1]);
        let entry = serde_json::json!({"table":"asset_maintenance_content","id":"work","contentDate":"2020-01-02T03:04:05.123456Z",
            "observedAt":"2026-01-02T00:00:00Z","location":"never://fetched","sha256":digest});
        let read = |entries: Vec<serde_json::Value>| {
            observations(
                "A",
                serde_json::json!({"snapshot":"A","entries":entries})
                    .to_string()
                    .as_bytes(),
            )
        };
        assert!(read(vec![entry.clone(), entry.clone()]).is_err());
        let mut second = entry.clone();
        second["contentDate"] = "2020-01-02T03:04:05.123457Z".into();
        second["originalHash"] = digest.into();
        let rows = read(vec![entry.clone(), second]).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.values().any(|e| e.status() == "verified"));
        assert!(rows.values().any(|e| e.status() == "unverified"));
        let mut invalid = entry;
        invalid["sha256"] = "../other".into();
        assert!(read(vec![invalid]).is_err());
        assert!(observations("B", br#"{"snapshot":"A","entries":[]}"#).is_err());
        assert_ne!(identifier("party_content", "1"), identifier("invoice_content", "1"));
        assert_eq!(identifier("invoice_content", "1").as_str(), Some("JAVA_RC_ff5b6be077d9c781f0a05136a022072f"));
        assert_eq!(slot("PcntLogoImage"), Some(true));
        assert_eq!(slot("PcntUserDefined"), Some(false));
        assert_eq!(slot("custom"), None);
    }
}
