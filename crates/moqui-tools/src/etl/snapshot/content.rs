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
use super::{
    decode, encode, files,
    overlap::Installed,
    owners::{self, Facts, CONFLICT},
    shared::{java_id, project_columns, table, text, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource,
};
use jiff::Timestamp;
use moqui_core::{
    entity::EntityFacade,
    resource::{
        blob::{blob_id, is_blob_id, BlobStore, Expected},
        version::VersionAuthor,
    },
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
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
    /// The bytes are in Java's own database and `java-files` brought them, so no copy was supplied.
    stored: bool,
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
            stored: false,
        };
        if out.insert((item.table, encode(&key)?), entry).is_some() {
            return Err(invalid());
        }
    }
    Ok(out)
}
struct Files<'a> {
    facade: &'a EntityFacade,
    /// The records of the target.
    installed: &'a dyn Installed,
    directory: PathBuf,
    entries: Lookup,
    /// The frozen source's instant, in microseconds.
    as_of: i64,
    /// By table, how many attachments there are and how many of them no internal organization owns.
    owned: BTreeMap<String, (u64, u64)>,
}
/// The mappings, and the digest of the index for the set's revision when there is one.
pub(super) fn prepare<'a>(
    snapshot: &str,
    facade: &'a EntityFacade,
    installed: &'a dyn Installed,
    as_of: i64,
    manifest: Option<(&Path, &[u8])>,
) -> Result<(Vec<Mapping>, Option<String>, impl Mapper + 'a), Error> {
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
    let (directory, entries, index) = if let Some((dir, raw)) = manifest {
        (dir.into(), observations(snapshot, raw)?, Some(blob_id(raw)))
    } else {
        (PathBuf::new(), Lookup::new(), None)
    };
    Ok((
        mappings,
        index,
        Files {
            facade,
            installed,
            directory,
            entries,
            as_of,
            owned: BTreeMap::new(),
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
    java_id("RC", &[name, ":", key])
}
/// A copied file of the index: a regular file and not a link, checked on the handle that is read. A link in its place
/// (`O_NOFOLLOW`) is refused, and a pipe does not hold the open (`O_NONBLOCK`).
fn open_copy(directory: &Path, digest: &str) -> Result<(File, u64), Error> {
    let path = directory.join(digest);
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        options.custom_flags(flags.bits().cast_signed());
    }
    #[cfg(not(unix))]
    if path.symlink_metadata().is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(Error::new("Expected a regular content file"));
    }
    let file = options.open(path).map_err(|_| Error::new("Unavailable content file"))?;
    let meta = file
        .metadata()
        .map_err(|_| Error::new("Unavailable content metadata"))?;
    if !meta.is_file() {
        return Err(Error::new("Expected a regular content file"));
    }
    Ok((file, meta.len()))
}

/// Whether `bytes` are the content whose id is `blob`.
fn is_blob(bytes: &[u8], blob: &str) -> bool {
    blob_id(bytes) == blob
}

/// The reason a row fails for, or what it was asked for.
type Checked<T> = Result<T, &'static str>;
const UNVERIFIED: &str = "content_byte_verification_failed";
const NOT_STORED: &str = "stored_file_not_imported";

impl Files<'_> {
    /// The bytes at a `dbresource://` location of the target when they are the source's.
    fn stored(&self, entry: &Observation, digest: &str) -> Checked<Vec<u8>> {
        let found = files::bytes_at(self.facade, &entry.location);
        match found {
            Ok(Some(bytes)) if is_blob(&bytes, digest) => Ok(bytes),
            _ => Err(NOT_STORED),
        }
    }

    /// Keep an observed file in the content store.
    fn keep(&self, entry: &Observation, digest: &str) -> Checked<()> {
        let blobs = BlobStore::new(self.facade.clone());
        let kept = if entry.stored {
            blobs.put_bytes(&self.stored(entry, digest)?)
        } else {
            open_copy(&self.directory, digest).and_then(|(mut file, size)| {
                let expected = Expected {
                    id: Some(digest.into()),
                    size: Some(size),
                };
                blobs.put(&mut file, &expected, size)
            })
        };
        kept.map(drop).map_err(|_| UNVERIFIED)
    }

    /// Put the file of a typed party slot where the application keeps one, and return that location. A slot is read by its
    /// location and shows no evidence status, so bytes that are not the original's are not put there.
    fn fill_slot(&self, entry: &Observation, digest: &str, row: &ValueMap) -> Checked<String> {
        if entry.status() == "mismatch" {
            return Err("slot_file_mismatch");
        }
        if entry.stored {
            return self.stored(entry, digest).map(|_| entry.location.clone());
        }
        // Where save#PartyContentFile puts one. The source's own location says nothing of what else is there.
        let (party, id) = (text(row, "partyId"), text(row, "partyContentId"));
        if ![party, id].into_iter().all(is_path_id) {
            return Err("slot_key_invalid");
        }
        let name = file_name(&entry.location);
        let location = format!("dbresource://mantle/content/party/{party}/content_{id}/{name}");
        match files::bytes_at(self.facade, &location) {
            Ok(None) => {}
            // an interrupted run put it there
            Ok(Some(bytes)) if is_blob(&bytes, digest) => return Ok(location),
            _ => return Err("slot_file_differs"),
        }
        let mut bytes = Vec::new();
        open_copy(&self.directory, digest)
            .ok()
            .and_then(|(file, size)| file.take(size).read_to_end(&mut bytes).ok())
            .filter(|_| is_blob(&bytes, digest))
            .ok_or(UNVERIFIED)?;
        let author = VersionAuthor {
            user_id: super::shared::field(row, "userId").map(String::from),
            date: super::shared::stamp(&row["contentDate"]).map(Timestamp::as_millisecond),
        };
        files::write_at(self.facade, &location, &bytes, author).map_err(|_| "slot_file_not_written")?;
        Ok(location)
    }

    /// Each entry of the index names a row of the source. One that does not is a mistake in the index, which a run
    /// would not show: its row, if it has another key, imports as missing.
    fn check_entries(&self, mappings: &[Mapping], source: &mut dyn SnapshotSource) -> Result<(), Error> {
        let mut unknown = Vec::new();
        for (name, key) in self.entries.keys() {
            let mapping = mappings.iter().find(|m| m.table.name == *name);
            let mapping = mapping.ok_or_else(|| Error::new("Unknown source for record content"))?;
            if source.lookup(&mapping.table, &decode(key)?)?.is_none() {
                unknown.push(format!("{name} {key}"));
            }
        }
        if unknown.is_empty() {
            return Ok(());
        }
        let shown = unknown.iter().take(20).cloned().collect::<Vec<_>>().join(", ");
        Err(Error::new(format!(
            "{} entries of the content index match no source row: {shown}",
            unknown.len()
        )))
    }

    /// An attachment whose location is a file Java kept in its database needs no entry: the bytes are in the source.
    fn find_stored(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        limit: usize,
    ) -> Result<(), Error> {
        let observed_at = Timestamp::from_microsecond(self.as_of).map_err(|_| Error::new("Invalid owner cutoff"))?;
        let tree = files::Tree::read(source, limit)?;
        let bytes = table("db_resource_file", "resource_id", "file_data");
        let bytes = source.table("public", &bytes.name, &bytes.columns, &bytes.key)?;
        for mapping in mappings.iter().filter(|m| SOURCES.iter().any(|s| s.name == m.name)) {
            let mut pages = Pages::new(&mapping.table, limit);
            while let Some(page) = pages.next(source)? {
                for row in page {
                    let key = (mapping.name.clone(), encode(&mapping.table.key(&row)?)?);
                    let location = text(&row, "content_location");
                    let Some(id) = tree.file_at(location).filter(|_| !self.entries.contains_key(&key)) else {
                        continue;
                    };
                    let found = source.lookup(&bytes, &[Value::string(id)])?;
                    let Some(Value::Bytes(data)) = found.as_ref().map(|found| &found["file_data"]) else {
                        continue;
                    };
                    let entry = Observation {
                        location: location.into(),
                        observed_at,
                        digest: Some(blob_id(data)),
                        original: None,
                        stored: true,
                    };
                    self.entries.insert(key, entry);
                }
            }
        }
        Ok(())
    }

    /// Count the attachments of each table that no internal organization owns. A message has two parties and no owner.
    fn count_owned(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let mut owned = BTreeMap::new();
        for src in SOURCES.iter().filter(|s| s.name != "communication_event_content") {
            let Some(mapping) = mappings.iter().find(|m| m.name == src.name) else {
                continue;
            };
            let parent = format!("{}_id", src.name.trim_end_matches("_content"));
            let count: &mut (u64, u64) = owned.entry(src.name.to_string()).or_default();
            let mut pages = Pages::new(&mapping.table, limit);
            while let Some(page) = pages.next(source)? {
                for row in &page {
                    if slot(text(row, "party_content_type_enum_id")) == Some(true) {
                        continue;
                    }
                    let scope = self.scope(src, text(row, &parent), &Facts(&journal.conn, self.as_of))?;
                    let has = |scope: Vec<(&str, Value)>| {
                        let mut owner = scope.iter().filter(|(name, _)| *name == "organizationPartyId");
                        owner.any(|(_, party)| !party.is_null())
                    };
                    count.0 += 1;
                    count.1 += u64::from(!scope.is_ok_and(has));
                }
            }
        }
        self.owned = owned;
        Ok(())
    }

    /// Who a file's record belongs to, as `parentScope` of RecordContent.js gives it, from the frozen source: the
    /// target's row can be changed after its own set.
    fn scope(&self, src: &Source, id: &str, facts: &Facts<'_>) -> Result<Checked<Vec<(&'static str, Value)>>, Error> {
        let read = |column: &str| {
            let name = src.name.trim_end_matches("_content");
            facts.lookup(&format!("SELECT {column} FROM d1_{name} WHERE {name}_id=?"), Some(id))
        };
        let real = |party: Option<String>| party.filter(|party| party != "_NA_");
        let mut scope = Vec::new();
        let mut owner = None;
        match src.name {
            "invoice_content" | "payment_content" | "communication_event_content" => {
                let from = real(read("from_party_id")?);
                let to = real(read("to_party_id")?);
                if src.name != "communication_event_content" {
                    let by = real(read("override_org_party_id")?);
                    owner = match &by {
                        Some(_) => facts.internal(by.as_deref())?,
                        None => match facts.internal(from.as_deref())? {
                            Some(owner) => Some(owner),
                            None => facts.internal(to.as_deref())?,
                        },
                    };
                    scope.push(("scopeOverrideOrgPartyId", by));
                }
                scope.extend([("scopeFromPartyId", from), ("scopeToPartyId", to)]);
            }
            "request_content" if read("request_type_enum_id")?.as_deref() == Some("RqtHrCase") => {}
            "request_content" => {
                owner = facts.request(
                    Some(id),
                    read("product_store_id")?.as_deref(),
                    read("facility_id")?.as_deref(),
                    read("root_work_effort_id")?.as_deref(),
                )?;
            }
            "asset_maintenance_content" => {
                let asset = read("asset_id")?;
                let held = facts.lookup("SELECT owner_party_id FROM d1_asset WHERE asset_id=?", asset.as_deref())?;
                owner = facts.internal(held.as_deref())?;
            }
            "agreement_content" => owner = facts.internal(read("organization_party_id")?.as_deref())?,
            _ => owner = facts.internal(read("owner_party_id")?.as_deref())?,
        }
        if owner.as_deref() == Some(CONFLICT) {
            return Ok(Err("owner_conflict"));
        }
        scope.push(("organizationPartyId", owner));
        Ok(Ok(scope
            .into_iter()
            .map(|(name, party)| (name, party.map_or(Value::Null, Value::string)))
            .collect()))
    }
}

/// Whether an id can be a directory of a content path, `safe` of RecordContent.js.
fn is_path_id(id: &str) -> bool {
    (1..=40).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// The last name of a location, as `pathFor` of RecordContent.js keeps one.
fn file_name(location: &str) -> String {
    let path = location.split(['?', '#']).next().unwrap_or_default();
    let name: String = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_control() || "%:*\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name: String = name.trim_start_matches('.').chars().take(180).collect();
    if name.is_empty() {
        "file".into()
    } else {
        name
    }
}

/// The parents' tables that tell whose file it is, beside those of [`owners::evidence`].
const OWNERS: [&str; 7] = [
    "party_role",
    "facility",
    "product_store",
    "work_effort",
    "work_effort_party",
    "request_party",
    "asset",
];

impl Mapper for Files<'_> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.entries.retain(|_, entry| !entry.stored);
        self.check_entries(mappings, source)?;
        self.find_stored(mappings, source, limit)?;
        let mut evidence = owners::evidence();
        evidence.retain(|table| OWNERS.contains(&table.name.as_str()));
        let parties = "from_party_id to_party_id override_org_party_id";
        evidence.extend([
            table("invoice", "invoice_id", parties),
            table("payment", "payment_id", parties),
            table("payment_method", "payment_method_id", "owner_party_id"),
            table("agreement", "agreement_id", "organization_party_id"),
            table(
                "request",
                "request_id",
                "request_type_enum_id product_store_id facility_id root_work_effort_id",
            ),
            table(
                "communication_event",
                "communication_event_id",
                "from_party_id to_party_id",
            ),
            table("asset_maintenance", "asset_maintenance_id", "asset_id"),
            table("party", "party_id", "owner_party_id"),
        ]);
        owners::index(evidence, source, journal, limit)?;
        self.count_owned(mappings, source, journal, limit)
    }

    fn remarks(&self) -> Vec<String> {
        let unowned = self.owned.iter().filter(|(_, (_, unowned))| *unowned > 0);
        unowned
            .map(|(table, (all, unowned))| {
                format!("{table}: no internal organization owns the record of {unowned} of {all} attachments")
            })
            .collect()
    }

    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, j: &Journal) -> Result<Outcome, Error> {
        let src = SOURCES
            .iter()
            .find(|s| s.name == m.table.name)
            .ok_or_else(|| Error::new("Unknown source for record content"))?;
        let key = m.table.key(source)?;
        let mut legacy = project_columns(source);
        let old = encode(&key)?;
        let entry = self.entries.get(&(src.name.into(), old.clone()));
        if entry.is_some_and(|r| r.location != text(&legacy, "contentLocation")) {
            return Ok(Outcome::Failed("content_location_changed"));
        }
        let digest = entry.and_then(|v| v.digest.as_deref());
        if src.name == "party_content" {
            let Some(typed) = slot(text(&legacy, "partyContentTypeEnumId")) else {
                return Ok(Outcome::Failed("unknown_party_slot"));
            };
            if typed != (m.entity == PARTY) {
                return Ok(Outcome::Excluded(if typed { "typed_slot" } else { "party_upload" }));
            }
            if typed {
                if let Some((entry, digest)) = entry.zip(digest) {
                    match self.fill_slot(entry, digest, &legacy) {
                        Ok(location) => legacy.insert("contentLocation".into(), Value::string(location)),
                        Err(reason) => return Ok(Outcome::Failed(reason)),
                    };
                }
                return Ok(Outcome::Write { row: legacy, key });
            }

            if ["originalPartyContentId", "partyIdTypeEnumId", "viewedDate"]
                .iter()
                .any(|k| !legacy[*k].is_null())
            {
                return Ok(Outcome::Failed("party_upload_specialized"));
            }
        }
        let Some(parent) = legacy[src.field].as_str().filter(|id| !id.is_empty()).map(String::from) else {
            return Ok(Outcome::Failed("content_parent_required"));
        };
        let mut known = false;
        let by = (src.field, &legacy[src.field]);
        self.installed
            .rows(src.parent, &[src.field.into()], Some(by), &mut |_| {
                known = true;
                Ok(())
            })?;
        if !known {
            return Ok(Outcome::Failed("content_parent_unknown"));
        }
        let status = entry.map_or("missing", Observation::status);
        let mut row = ValueMap::default();
        row.insert("recordEntityName".into(), Value::string(src.parent));
        row.insert("recordId".into(), Value::string(&parent));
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
            if let Some((entry, digest)) = entry.zip(digest) {
                if let Err(reason) = self.keep(entry, digest) {
                    return Ok(Outcome::Failed(reason));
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
            match self.scope(src, &parent, &Facts(&j.conn, self.as_of))? {
                Ok(scope) => row.extend(scope.into_iter().map(|(name, party)| (name.to_string(), party))),
                Err(reason) => return Ok(Outcome::Failed(reason)),
            }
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
        assert_eq!(
            identifier("invoice_content", "1").as_str(),
            Some("JAVA_RC_ff5b6be077d9c781f0a05136a022072f")
        );
        assert_eq!(slot("PcntLogoImage"), Some(true));
        assert_eq!(slot("PcntUserDefined"), Some(false));
        assert_eq!(slot("custom"), None);
    }
}
