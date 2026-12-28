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

//! `org.moqui.storage.ObjectStoreServices`: generic conf-driven object storage over named server-side profiles
//! (`resource-facade/object-store`). Supports local filesystem directories (`file://...`) and S3 / S3-compatible
//! buckets (`s3://...` when the `backup-s3` feature is built). Credentials stay strictly server-side and are never
//! returned to callers or scripts.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use moqui_lib::codec::hex_encode;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value, ValueMap};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::context::conf_env;
use crate::entity::EntityFacade;
use crate::service::rust_services::RustServiceFn;

const DEFAULT_MAX_READ_BYTES: usize = 16 * 1024 * 1024;
const DEFAULT_MAX_PART_BYTES: usize = 64 * 1024 * 1024;
const INTERNAL_DIR: &str = ".moqui-object-store";
/// The objects one list#Objects answers at most; the caller asks for the rest from the last key.
const MAX_LISTED: usize = 10_000;
/// How long a local store keeps an upload that is neither completed nor aborted.
const UPLOAD_DAYS: u64 = 7;
const COPY_BUF_BYTES: usize = 64 * 1024;

pub(in crate::service) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, head_object)?;
    rust_service!(map, get_object_range)?;
    rust_service!(map, put_object)?;
    rust_service!(map, start_multipart_upload)?;
    rust_service!(map, put_multipart_part)?;
    rust_service!(map, list_multipart_parts)?;
    rust_service!(map, complete_multipart_upload)?;
    rust_service!(map, abort_multipart_upload)?;
    rust_service!(map, delete_object)?;
    rust_service!(map, list_objects)?;
    Ok(())
}

// ---- Service entry points ----

fn head_object(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let store = open_store(required_text(parameters, "storeName")?)?;
    let key = validate_object_key(required_text(parameters, "objectKey")?)?;
    let meta = store.head(key)?;
    let mut out = BTreeMap::new();
    match meta {
        Some(meta) => {
            out.insert("exists".to_string(), Value::Bool(true));
            out.insert("size".to_string(), as_i64(meta.size));
            if let Some(etag) = meta.etag {
                out.insert("etag".to_string(), Value::string(etag));
            }
            if let Some(content_type) = meta.content_type {
                out.insert("contentType".to_string(), Value::string(content_type));
            }
            if let Some(last_modified) = meta.last_modified {
                out.insert("lastModified".to_string(), Value::string(last_modified));
            }
        }
        None => {
            out.insert("exists".to_string(), Value::Bool(false));
        }
    }
    Ok(out)
}

fn get_object_range(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let store = open_store(required_text(parameters, "storeName")?)?;
    let key = validate_object_key(required_text(parameters, "objectKey")?)?;
    let start = optional_u64(parameters, "startByte")?;
    let end = optional_u64(parameters, "endByte")?;
    let requested_max = optional_usize(parameters, "maxBytes")?;
    let max_bytes = match requested_max {
        Some(0) => return Err(LibError::new("maxBytes must be greater than zero")),
        Some(requested) => requested.min(store.max_read_bytes()),
        None => store.max_read_bytes(),
    };
    let range = match (start, end) {
        (Some(start), Some(end)) => {
            if end < start {
                return Err(LibError::new(format!(
                    "invalid byte range: startByte ({start}) exceeds endByte ({end})"
                )));
            }
            Some((start, end))
        }
        (Some(start), None) => {
            let span = (max_bytes as u64).saturating_sub(1);
            Some((start, start.saturating_add(span)))
        }
        (None, Some(_)) => return Err(LibError::new("endByte requires startByte")),
        (None, None) => None,
    };
    let result = store.get_range(key, range, max_bytes)?;
    let size = result.bytes.len() as u64;
    let mut out = BTreeMap::new();
    if optional_text(parameters, "includeBase64").as_deref() != Some("false") {
        let encoded = base64::engine::general_purpose::STANDARD.encode(&result.bytes);
        out.insert("contentBase64".to_string(), Value::string(encoded));
    }
    out.insert("bytes".to_string(), Value::Bytes(result.bytes));
    out.insert("size".to_string(), as_i64(size));
    if let Some(total) = result.total_size {
        out.insert("totalSize".to_string(), as_i64(total));
    }
    if let Some(content_range) = result.content_range {
        out.insert("contentRange".to_string(), Value::string(content_range));
    }
    if let Some(etag) = result.etag {
        out.insert("etag".to_string(), Value::string(etag));
    }
    if let Some(content_type) = result.content_type {
        out.insert("contentType".to_string(), Value::string(content_type));
    }
    out.insert("partial".to_string(), Value::Bool(result.partial));
    Ok(out)
}

fn put_object(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let store = open_store(required_text(parameters, "storeName")?)?;
    let key = validate_object_key(required_text(parameters, "objectKey")?)?;
    let body = extract_payload(parameters, store.max_part_bytes())?;
    let content_type = optional_text(parameters, "contentType");
    let sha256 = optional_text(parameters, "sha256");
    let result = store.put(key, body, content_type.as_deref(), sha256.as_deref())?;
    let mut out = BTreeMap::new();
    if let Some(etag) = result.etag {
        out.insert("etag".to_string(), Value::string(etag));
    }
    out.insert("bytes".to_string(), as_i64(result.bytes));
    Ok(out)
}

fn start_multipart_upload(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let store = open_store(required_text(parameters, "storeName")?)?;
    let key = validate_object_key(required_text(parameters, "objectKey")?)?;
    let content_type = optional_text(parameters, "contentType");
    let upload_id = store.start_multipart(key, content_type.as_deref())?;
    Ok(BTreeMap::from([("uploadId".to_string(), Value::string(upload_id))]))
}

fn put_multipart_part(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let store = open_store(required_text(parameters, "storeName")?)?;
    let key = validate_object_key(required_text(parameters, "objectKey")?)?;
    let upload_id = validate_upload_id(required_text(parameters, "uploadId")?)?;
    let part_number = required_part_number(parameters)?;
    let body = extract_payload(parameters, store.max_part_bytes())?;
    let sha256 = optional_text(parameters, "sha256");
    let part = store.put_part(key, upload_id, part_number, body, sha256.as_deref())?;
    Ok(BTreeMap::from([
        ("partNumber".to_string(), Value::I64(part.part_number as i64)),
        ("etag".to_string(), Value::string(part.etag)),
        ("size".to_string(), as_i64(part.size)),
    ]))
}

fn list_multipart_parts(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let store = open_store(required_text(parameters, "storeName")?)?;
    let key = validate_object_key(required_text(parameters, "objectKey")?)?;
    let upload_id = validate_upload_id(required_text(parameters, "uploadId")?)?;
    let parts = store.list_parts(key, upload_id)?;
    let list = parts
        .into_iter()
        .map(|part| {
            let mut map = ValueMap::default();
            map.insert("partNumber".to_string(), Value::I64(part.part_number as i64));
            map.insert("etag".to_string(), Value::string(part.etag));
            map.insert("size".to_string(), as_i64(part.size));
            Value::Map(map)
        })
        .collect();
    Ok(BTreeMap::from([("parts".to_string(), Value::List(list))]))
}

fn complete_multipart_upload(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let store = open_store(required_text(parameters, "storeName")?)?;
    let key = validate_object_key(required_text(parameters, "objectKey")?)?;
    let upload_id = validate_upload_id(required_text(parameters, "uploadId")?)?;
    let parts = extract_parts(parameters)?;
    let result = store.complete_multipart(key, upload_id, &parts)?;
    // the bytes of S3's answer are the sum of the sizes given: with one missing, the store is asked
    let bytes = if parts.iter().all(|part| part.size > 0) || matches!(store.backend, StoreBackend::Local(_)) {
        Some(result.bytes)
    } else {
        store.head(key).ok().flatten().map(|meta| meta.size)
    };
    let mut out = BTreeMap::new();
    if let Some(etag) = result.etag {
        out.insert("etag".to_string(), Value::string(etag));
    }
    if let Some(bytes) = bytes {
        out.insert("bytes".to_string(), as_i64(bytes));
    }
    Ok(out)
}

fn abort_multipart_upload(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let store = open_store(required_text(parameters, "storeName")?)?;
    let key = validate_object_key(required_text(parameters, "objectKey")?)?;
    let upload_id = validate_upload_id(required_text(parameters, "uploadId")?)?;
    store.abort_multipart(key, upload_id)?;
    Ok(BTreeMap::from([("aborted".to_string(), Value::Bool(true))]))
}

fn delete_object(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let store = open_store(required_text(parameters, "storeName")?)?;
    let key = validate_object_key(required_text(parameters, "objectKey")?)?;
    store.delete(key)?;
    Ok(BTreeMap::from([("deleted".to_string(), Value::Bool(true))]))
}

fn list_objects(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let store = open_store(required_text(parameters, "storeName")?)?;
    let raw_prefix = optional_text(parameters, "prefix");
    let prefix = validate_prefix(raw_prefix.as_deref().unwrap_or(""))?;
    let max = match optional_usize(parameters, "maxCount")? {
        Some(0) => return Err(LibError::new("maxCount must be greater than zero")),
        Some(max) => max.min(MAX_LISTED),
        None => MAX_LISTED,
    };
    let after = optional_text(parameters, "afterKey").unwrap_or_default();
    // one more than is given says whether there are more
    let mut objects = store.list(prefix, &after, max + 1)?;
    let more = objects.len() > max;
    objects.truncate(max);
    let next = objects.last().filter(|_| more).map(|object| object.key.clone());
    let list = objects
        .into_iter()
        .map(|obj| {
            let mut map = ValueMap::default();
            map.insert("key".to_string(), Value::string(obj.key));
            map.insert("size".to_string(), as_i64(obj.size));
            Value::Map(map)
        })
        .collect();
    let mut out = BTreeMap::from([("objects".to_string(), Value::List(list))]);
    if let Some(next) = next {
        out.insert("nextAfterKey".to_string(), Value::string(next));
    }
    Ok(out)
}

// ---- Common domain types ----

#[derive(Clone, Debug)]
struct ObjectMeta {
    size: u64,
    etag: Option<String>,
    content_type: Option<String>,
    last_modified: Option<String>,
}

#[derive(Clone, Debug)]
struct RangeBody {
    bytes: Vec<u8>,
    total_size: Option<u64>,
    content_range: Option<String>,
    etag: Option<String>,
    content_type: Option<String>,
    partial: bool,
}

#[derive(Clone, Debug)]
struct PutResult {
    etag: Option<String>,
    bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PartInfo {
    part_number: usize,
    etag: String,
    size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ListedObject {
    key: String,
    size: u64,
}

enum StoreBackend {
    Local(LocalStore),
    #[cfg(feature = "backup-s3")]
    S3(Box<S3Store>),
}

struct ConfiguredStore {
    backend: StoreBackend,
    max_read_bytes: usize,
    max_part_bytes: usize,
}

impl ConfiguredStore {
    fn max_read_bytes(&self) -> usize {
        self.max_read_bytes
    }

    fn max_part_bytes(&self) -> usize {
        self.max_part_bytes
    }

    fn head(&self, key: &str) -> Result<Option<ObjectMeta>, LibError> {
        match &self.backend {
            StoreBackend::Local(local) => local.head(key),
            #[cfg(feature = "backup-s3")]
            StoreBackend::S3(s3) => s3.head(key),
        }
    }

    fn get_range(&self, key: &str, range: Option<(u64, u64)>, max_bytes: usize) -> Result<RangeBody, LibError> {
        match &self.backend {
            StoreBackend::Local(local) => local.get_range(key, range, max_bytes),
            #[cfg(feature = "backup-s3")]
            StoreBackend::S3(s3) => s3.get_range(key, range, max_bytes),
        }
    }

    fn put(
        &self,
        key: &str,
        body: Vec<u8>,
        content_type: Option<&str>,
        sha256_hex: Option<&str>,
    ) -> Result<PutResult, LibError> {
        match &self.backend {
            StoreBackend::Local(local) => local.put(key, body, content_type, sha256_hex),
            #[cfg(feature = "backup-s3")]
            StoreBackend::S3(s3) => s3.put(key, body, content_type, sha256_hex),
        }
    }

    fn start_multipart(&self, key: &str, content_type: Option<&str>) -> Result<String, LibError> {
        match &self.backend {
            StoreBackend::Local(local) => local.start_multipart(key, content_type),
            #[cfg(feature = "backup-s3")]
            StoreBackend::S3(s3) => s3.start_multipart(key, content_type),
        }
    }

    fn put_part(
        &self,
        key: &str,
        upload_id: &str,
        part_number: usize,
        body: Vec<u8>,
        sha256_hex: Option<&str>,
    ) -> Result<PartInfo, LibError> {
        match &self.backend {
            StoreBackend::Local(local) => local.put_part(key, upload_id, part_number, body, sha256_hex),
            #[cfg(feature = "backup-s3")]
            StoreBackend::S3(s3) => s3.put_part(key, upload_id, part_number, body, sha256_hex),
        }
    }

    fn list_parts(&self, key: &str, upload_id: &str) -> Result<Vec<PartInfo>, LibError> {
        match &self.backend {
            StoreBackend::Local(local) => local.list_parts(key, upload_id),
            #[cfg(feature = "backup-s3")]
            StoreBackend::S3(s3) => s3.list_parts(key, upload_id),
        }
    }

    fn complete_multipart(&self, key: &str, upload_id: &str, parts: &[PartInfo]) -> Result<PutResult, LibError> {
        match &self.backend {
            StoreBackend::Local(local) => local.complete_multipart(key, upload_id, parts),
            #[cfg(feature = "backup-s3")]
            StoreBackend::S3(s3) => s3.complete_multipart(key, upload_id, parts),
        }
    }

    fn abort_multipart(&self, key: &str, upload_id: &str) -> Result<(), LibError> {
        match &self.backend {
            StoreBackend::Local(local) => local.abort_multipart(key, upload_id),
            #[cfg(feature = "backup-s3")]
            StoreBackend::S3(s3) => s3.abort_multipart(key, upload_id),
        }
    }

    fn delete(&self, key: &str) -> Result<(), LibError> {
        match &self.backend {
            StoreBackend::Local(local) => local.delete(key),
            #[cfg(feature = "backup-s3")]
            StoreBackend::S3(s3) => s3.delete(key),
        }
    }

    /// The first `max` objects after the key `after` (empty: from the first), in the order of their keys.
    fn list(&self, prefix: &str, after: &str, max: usize) -> Result<Vec<ListedObject>, LibError> {
        match &self.backend {
            StoreBackend::Local(local) => local.list(prefix, after, max),
            #[cfg(feature = "backup-s3")]
            StoreBackend::S3(s3) => s3.list(prefix, after, max),
        }
    }
}

// ---- Conf resolution ----

fn open_store(store_name: &str) -> Result<ConfiguredStore, LibError> {
    let store_name = validate_store_name(store_name)?;
    let selector = |attr: &str| format!("resource-facade/object-store[{store_name}]@{attr}");
    let url = conf_env::setting(&selector("url"));
    if url.is_empty() {
        return Err(LibError::new(format!(
            "object store profile {store_name:?} is not configured"
        )));
    }
    let max_read_bytes =
        parse_positive_usize(&conf_env::setting(&selector("max-read-bytes"))).unwrap_or(DEFAULT_MAX_READ_BYTES);
    let max_part_bytes =
        parse_positive_usize(&conf_env::setting(&selector("max-part-bytes"))).unwrap_or(DEFAULT_MAX_PART_BYTES);
    let prefix = normalize_profile_prefix(&conf_env::setting(&selector("prefix")))?;

    if let Some(local_path) = parse_file_url(&url)? {
        let root = if prefix.is_empty() {
            local_path
        } else {
            local_path.join(prefix.trim_end_matches('/'))
        };
        return Ok(ConfiguredStore {
            backend: StoreBackend::Local(LocalStore { root }),
            max_read_bytes,
            max_part_bytes,
        });
    }

    if url.starts_with("s3://") {
        #[cfg(feature = "backup-s3")]
        {
            let access_key = conf_env::secret(&selector("access-key")).unwrap_or_default();
            let secret_key = conf_env::secret(&selector("secret-key")).unwrap_or_default();
            if access_key.is_empty() || secret_key.is_empty() {
                return Err(LibError::new(format!(
                    "object store profile {store_name:?} is missing S3 credentials"
                )));
            }
            let region_override = conf_env::setting(&selector("region"));
            let endpoint_override = conf_env::setting(&selector("endpoint"));
            let allow_private = conf_env::setting(&selector("allow-private-network")) == "true";
            let s3 = S3Store::open(
                &url,
                &access_key,
                &secret_key,
                (!region_override.is_empty()).then_some(region_override.as_str()),
                (!endpoint_override.is_empty()).then_some(endpoint_override.as_str()),
                prefix,
                allow_private,
            )?;
            return Ok(ConfiguredStore {
                backend: StoreBackend::S3(Box::new(s3)),
                max_read_bytes,
                max_part_bytes,
            });
        }
        #[cfg(not(feature = "backup-s3"))]
        {
            return Err(LibError::new(
                "this build has no S3 object store support (the backup-s3 feature is off)",
            ));
        }
    }

    Err(LibError::new(format!(
        "object store profile {store_name:?} has unsupported URL scheme (use file:// or s3://)"
    )))
}

fn parse_file_url(url: &str) -> Result<Option<PathBuf>, LibError> {
    let Some(rest) = url.strip_prefix("file://") else {
        return Ok(None);
    };
    let path_str = rest.strip_prefix("localhost").unwrap_or(rest);
    if path_str.is_empty() {
        return Err(LibError::new("file:// object store URL requires a directory path"));
    }
    let path = PathBuf::from(path_str);
    if !path.is_absolute() {
        return Err(LibError::new("file:// object store URL must use an absolute path"));
    }
    Ok(Some(path))
}

fn normalize_profile_prefix(raw: &str) -> Result<String, LibError> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    validate_prefix(trimmed)?;
    Ok(format!("{trimmed}/"))
}

// ---- S3 backend ----

#[cfg(feature = "backup-s3")]
struct S3Store {
    client: moqui_lib::s3::S3Client,
    prefix: String,
}

#[cfg(feature = "backup-s3")]
impl S3Store {
    fn open(
        url: &str,
        access_key: &str,
        secret_key: &str,
        region_override: Option<&str>,
        endpoint_override: Option<&str>,
        prefix: String,
        allow_private: bool,
    ) -> Result<Self, LibError> {
        crate::entity::fence::check_effect(crate::entity::fence::Effect::RemoteCall, "object store")?;
        let sim = crate::context::ExecutionContext::with_current(|ec| ec.factory().entity())
            .flatten()
            .is_some_and(|facade| facade.sim_active());
        if sim {
            return Err(LibError::new("S3 object store denied because sim mode is active"));
        }
        let mut config = moqui_lib::s3::S3Config::from_url(url, access_key, secret_key)?;
        if let Some(region) = region_override {
            config.region = region.to_string();
        }
        if let Some(endpoint) = endpoint_override {
            if !endpoint.starts_with("https://") && !endpoint.starts_with("http://") {
                return Err(LibError::new("S3 endpoint must be an http(s) URL"));
            }
            config.endpoint = Some(endpoint.trim_end_matches('/').to_string());
        }
        plain_endpoint_refusal(config.endpoint.as_deref(), crate::web::is_production())?;
        // somebody waits for the answer: one more attempt, soon
        let client = moqui_lib::s3::S3Client::new(config)
            .deny_internal_addresses(!allow_private)
            .max_attempts(2)
            .retry_wait(std::time::Duration::from_millis(250));
        Ok(Self { client, prefix })
    }

    fn full_key(&self, key: &str) -> String {
        if self.prefix.is_empty() {
            key.to_string()
        } else {
            format!("{}{key}", self.prefix)
        }
    }

    fn head(&self, key: &str) -> Result<Option<ObjectMeta>, LibError> {
        let full = self.full_key(key);
        Ok(self.client.head(&full)?.map(|meta| ObjectMeta {
            size: meta.size,
            etag: meta.etag,
            content_type: meta.content_type,
            last_modified: meta.last_modified,
        }))
    }

    fn get_range(&self, key: &str, range: Option<(u64, u64)>, max_bytes: usize) -> Result<RangeBody, LibError> {
        let full = self.full_key(key);
        let body = self.client.get_range(&full, range, max_bytes)?;
        Ok(RangeBody {
            bytes: body.bytes,
            total_size: body.total_size,
            content_range: body.content_range,
            etag: body.etag,
            content_type: body.content_type,
            partial: body.partial,
        })
    }

    fn put(
        &self,
        key: &str,
        body: Vec<u8>,
        content_type: Option<&str>,
        sha256_hex: Option<&str>,
    ) -> Result<PutResult, LibError> {
        let full = self.full_key(key);
        let result = self.client.put_with_meta(&full, body, content_type, sha256_hex)?;
        Ok(PutResult {
            etag: result.etag,
            bytes: result.bytes,
        })
    }

    fn start_multipart(&self, key: &str, content_type: Option<&str>) -> Result<String, LibError> {
        let full = self.full_key(key);
        self.client.create_multipart(&full, content_type)
    }

    fn put_part(
        &self,
        key: &str,
        upload_id: &str,
        part_number: usize,
        body: Vec<u8>,
        sha256_hex: Option<&str>,
    ) -> Result<PartInfo, LibError> {
        let full = self.full_key(key);
        let part = self
            .client
            .upload_part(&full, upload_id, part_number, body, sha256_hex)?;
        Ok(PartInfo {
            part_number: part.part_number,
            etag: part.etag,
            size: part.size,
        })
    }

    fn list_parts(&self, key: &str, upload_id: &str) -> Result<Vec<PartInfo>, LibError> {
        let full = self.full_key(key);
        Ok(self
            .client
            .list_parts(&full, upload_id)?
            .into_iter()
            .map(|part| PartInfo {
                part_number: part.part_number,
                etag: part.etag,
                size: part.size,
            })
            .collect())
    }

    fn complete_multipart(&self, key: &str, upload_id: &str, parts: &[PartInfo]) -> Result<PutResult, LibError> {
        let full = self.full_key(key);
        let s3_parts: Vec<moqui_lib::s3::S3Part> = parts
            .iter()
            .map(|part| moqui_lib::s3::S3Part {
                part_number: part.part_number,
                etag: part.etag.clone(),
                size: part.size,
            })
            .collect();
        let result = self.client.complete_multipart(&full, upload_id, &s3_parts)?;
        Ok(PutResult {
            etag: result.etag,
            bytes: result.bytes,
        })
    }

    fn abort_multipart(&self, key: &str, upload_id: &str) -> Result<(), LibError> {
        let full = self.full_key(key);
        self.client.abort_multipart(&full, upload_id)
    }

    fn delete(&self, key: &str) -> Result<(), LibError> {
        let full = self.full_key(key);
        self.client.delete(&full)
    }

    fn list(&self, prefix: &str, after: &str, max: usize) -> Result<Vec<ListedObject>, LibError> {
        let full_prefix = self.full_key(prefix);
        let after = if after.is_empty() {
            String::new()
        } else {
            self.full_key(after)
        };
        let listed = self.client.list_after(&full_prefix, &after, max)?;
        Ok(listed
            .into_iter()
            .filter_map(|obj| {
                let relative = if self.prefix.is_empty() {
                    obj.key
                } else {
                    obj.key.strip_prefix(&self.prefix)?.to_string()
                };
                Some(ListedObject {
                    key: relative,
                    size: obj.size,
                })
            })
            .collect())
    }
}

#[cfg(feature = "backup-s3")]
fn plain_endpoint_refusal(endpoint: Option<&str>, production: bool) -> Result<(), LibError> {
    let Some(rest) = endpoint.and_then(|value| value.strip_prefix("http://")) else {
        return Ok(());
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|ch| ch.is_ascii_digit()) => host,
        _ => authority,
    };
    if production || !(moqui_lib::net::loopback_host(host) || on_private_network(host)) {
        return Err(LibError::new(format!(
            "the S3 endpoint http://{authority} is not encrypted: use https (http is allowed only for loopback or \
             private network addresses on a non-production instance)"
        )));
    }
    Ok(())
}

#[cfg(feature = "backup-s3")]
fn on_private_network(host: &str) -> bool {
    use std::net::ToSocketAddrs as _;
    let name = host.trim_start_matches('[').trim_end_matches(']');
    match (name, 0).to_socket_addrs() {
        Ok(addresses) => {
            let addresses: Vec<_> = addresses.collect();
            !addresses.is_empty()
                && addresses.iter().all(|address| {
                    moqui_lib::net::internal_address(address.ip()) && !moqui_lib::net::link_local_address(address.ip())
                })
        }
        Err(_) => false,
    }
}

// ---- Local filesystem backend ----

struct LocalStore {
    root: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct StoredMeta {
    etag: String,
    content_type: Option<String>,
    /// The size and the modified time (nanoseconds) of the file this is about, so what is kept of an earlier content is
    /// not given for a later one.
    #[serde(default)]
    size: u64,
    #[serde(default)]
    modified: u64,
}

/// A file's modified time in nanoseconds, 0 when the system tells none.
fn modified_nanos(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|time| u64::try_from(time.as_nanos()).ok())
        .unwrap_or(0)
}

#[derive(Serialize, Deserialize)]
struct LocalUploadMeta {
    key: String,
    content_type: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct LocalPartMeta {
    part_number: usize,
    etag: String,
    size: u64,
}

impl LocalStore {
    fn object_path(&self, key: &str) -> Result<PathBuf, LibError> {
        let mut path = self.root.clone();
        for segment in key.split('/') {
            path.push(segment);
            if let Ok(meta) = fs::symlink_metadata(&path) {
                if meta.file_type().is_symlink() {
                    return Err(LibError::new(format!(
                        "refusing symlink component in object path for {key}"
                    )));
                }
            }
        }
        Ok(path)
    }

    fn internal_dir(&self) -> PathBuf {
        self.root.join(INTERNAL_DIR)
    }

    fn meta_path(&self, key: &str) -> PathBuf {
        let hash = hex_encode(&Sha256::digest(key.as_bytes()));
        self.internal_dir().join("meta").join(format!("{hash}.json"))
    }

    fn upload_dir(&self, upload_id: &str) -> Result<PathBuf, LibError> {
        if !upload_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(LibError::new("invalid uploadId"));
        }
        Ok(self.internal_dir().join("uploads").join(upload_id))
    }

    /// What was kept of the object of `key` when it was written, when that is the file `file` tells of.
    fn read_stored_meta(&self, key: &str, file: &fs::Metadata) -> Option<StoredMeta> {
        let text = fs::read_to_string(self.meta_path(key)).ok()?;
        let saved: StoredMeta = serde_json::from_str(&text).ok()?;
        (saved.size == file.len() && saved.modified == modified_nanos(file)).then_some(saved)
    }

    /// Take away the uploads and staged files nobody finished in [`UPLOAD_DAYS`], when another upload starts. One that
    /// cannot be removed is logged and left for the next time.
    fn remove_stale(&self) {
        let Some(before) = SystemTime::now().checked_sub(std::time::Duration::from_secs(UPLOAD_DAYS * 86_400)) else {
            return;
        };
        for dir in ["uploads", "tmp"] {
            let Ok(entries) = fs::read_dir(self.internal_dir().join(dir)) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if !meta.modified().is_ok_and(|modified| modified < before) {
                    continue;
                }
                let removed = if meta.is_dir() {
                    fs::remove_dir_all(entry.path())
                } else {
                    fs::remove_file(entry.path())
                };
                if let Err(err) = removed {
                    tracing::warn!(
                        "could not remove the unfinished upload {}: {err}",
                        entry.path().display()
                    );
                }
            }
        }
    }

    fn write_stored_meta(&self, key: &str, meta: &StoredMeta) -> Result<(), LibError> {
        let path = self.meta_path(key);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| LibError::new("could not create object metadata directory").with_source(err))?;
        }
        let json = serde_json::to_vec(meta)
            .map_err(|err| LibError::new("could not encode object metadata").with_source(err))?;
        write_atomic(&self.internal_dir().join("tmp"), &path, &json).map(|_| ())
    }

    fn head(&self, key: &str) -> Result<Option<ObjectMeta>, LibError> {
        let path = self.object_path(key)?;
        let meta = match fs::metadata(&path) {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => return Ok(None),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(LibError::new(format!("could not stat object {key}")).with_source(err)),
        };
        let sidecar = self.read_stored_meta(key, &meta);
        let etag = match sidecar.as_ref() {
            Some(saved) => Some(saved.etag.clone()),
            None => Some(file_etag(&path)?),
        };
        Ok(Some(ObjectMeta {
            size: meta.len(),
            etag,
            content_type: sidecar.and_then(|saved| saved.content_type),
            last_modified: meta.modified().ok().and_then(format_http_time),
        }))
    }

    fn get_range(&self, key: &str, range: Option<(u64, u64)>, max_bytes: usize) -> Result<RangeBody, LibError> {
        let path = self.object_path(key)?;
        let mut file = File::open(&path).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                LibError::new(format!("object {key} not found"))
            } else {
                LibError::new(format!("could not open object {key}")).with_source(err)
            }
        })?;
        let meta = file
            .metadata()
            .map_err(|err| LibError::new(format!("could not read metadata for {key}")).with_source(err))?;
        if !meta.is_file() {
            return Err(LibError::new(format!("object {key} is not a file")));
        }
        let total = meta.len();
        let sidecar = self.read_stored_meta(key, &meta);
        let etag = match sidecar.as_ref() {
            Some(saved) => Some(saved.etag.clone()),
            None => Some(file_etag(&path)?),
        };
        let content_type = sidecar.and_then(|saved| saved.content_type);
        let cap = max_bytes as u64;

        match range {
            Some((start, end)) => {
                if total == 0 || start >= total || end < start {
                    return Err(LibError::new(format!(
                        "range bytes={start}-{end} is not satisfiable for {key} (size {total})"
                    )));
                }
                let clamped_end = end.min(total - 1);
                let to_read = clamped_end - start + 1;
                if to_read > cap {
                    return Err(LibError::new(format!(
                        "range of {to_read} bytes for {key} exceeds max_bytes {max_bytes}"
                    )));
                }
                file.seek(SeekFrom::Start(start))
                    .map_err(|err| LibError::new(format!("could not seek object {key}")).with_source(err))?;
                let mut bytes = vec![0_u8; to_read as usize];
                file.read_exact(&mut bytes)
                    .map_err(|err| LibError::new(format!("could not read range of {key}")).with_source(err))?;
                Ok(RangeBody {
                    bytes,
                    total_size: Some(total),
                    content_range: Some(format!("bytes {start}-{clamped_end}/{total}")),
                    etag,
                    content_type,
                    partial: true,
                })
            }
            None => {
                if total > cap {
                    return Err(LibError::new(format!(
                        "object {key} is {total} bytes, exceeding max_bytes {max_bytes}"
                    )));
                }
                let mut bytes = Vec::with_capacity(total as usize);
                file.take(cap.saturating_add(1))
                    .read_to_end(&mut bytes)
                    .map_err(|err| LibError::new(format!("could not read object {key}")).with_source(err))?;
                if bytes.len() > max_bytes {
                    return Err(LibError::new(format!("object {key} exceeded max_bytes {max_bytes}")));
                }
                Ok(RangeBody {
                    bytes,
                    total_size: Some(total),
                    content_range: None,
                    etag,
                    content_type,
                    partial: false,
                })
            }
        }
    }

    fn put(
        &self,
        key: &str,
        body: Vec<u8>,
        content_type: Option<&str>,
        sha256_hex: Option<&str>,
    ) -> Result<PutResult, LibError> {
        let digest = verify_sha256(key, &body, sha256_hex)?;
        let path = self.object_path(key)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| LibError::new(format!("could not create directory for {key}")).with_source(err))?;
        }
        let written = write_atomic(&self.internal_dir().join("tmp"), &path, &body)?;
        let etag = format!("\"{digest}\"");
        let saved = StoredMeta {
            etag: etag.clone(),
            content_type: content_type
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            size: written.len(),
            modified: modified_nanos(&written),
        };
        self.write_stored_meta(key, &saved)?;
        Ok(PutResult {
            etag: Some(etag),
            bytes: body.len() as u64,
        })
    }

    fn start_multipart(&self, key: &str, content_type: Option<&str>) -> Result<String, LibError> {
        // Validate target path components before allocating an upload ID
        let _ = self.object_path(key)?;
        self.remove_stale();
        let mut raw = [0_u8; 16];
        getrandom::fill(&mut raw)
            .map_err(|err| LibError::new("could not allocate multipart uploadId").with_source(err))?;
        let upload_id = hex_encode(&raw);
        let dir = self.upload_dir(&upload_id)?;
        fs::create_dir_all(&dir)
            .map_err(|err| LibError::new("could not create multipart staging directory").with_source(err))?;
        let meta = LocalUploadMeta {
            key: key.to_string(),
            content_type: content_type
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        };
        let json = serde_json::to_vec(&meta)
            .map_err(|err| LibError::new("could not encode multipart metadata").with_source(err))?;
        write_atomic(&self.internal_dir().join("tmp"), &dir.join("meta.json"), &json)?;
        Ok(upload_id)
    }

    fn load_upload_meta(&self, key: &str, upload_id: &str) -> Result<(PathBuf, LocalUploadMeta), LibError> {
        let dir = self.upload_dir(upload_id)?;
        let text = fs::read_to_string(dir.join("meta.json")).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                LibError::new(format!("multipart upload {upload_id} not found"))
            } else {
                LibError::new(format!("could not read multipart upload {upload_id}")).with_source(err)
            }
        })?;
        let meta: LocalUploadMeta = serde_json::from_str(&text)
            .map_err(|err| LibError::new(format!("corrupt multipart metadata for {upload_id}")).with_source(err))?;
        if meta.key != key {
            return Err(LibError::new(format!(
                "multipart upload {upload_id} does not belong to object key {key}"
            )));
        }
        Ok((dir, meta))
    }

    fn put_part(
        &self,
        key: &str,
        upload_id: &str,
        part_number: usize,
        body: Vec<u8>,
        sha256_hex: Option<&str>,
    ) -> Result<PartInfo, LibError> {
        let (dir, _meta) = self.load_upload_meta(key, upload_id)?;
        let digest = verify_sha256(key, &body, sha256_hex)?;
        let etag = format!("\"{digest}\"");
        let size = body.len() as u64;
        let part_file = dir.join(format!("part-{part_number:06}.bin"));
        write_atomic(&self.internal_dir().join("tmp"), &part_file, &body)?;
        let part_meta = LocalPartMeta {
            part_number,
            etag: etag.clone(),
            size,
        };
        let meta_json = serde_json::to_vec(&part_meta)
            .map_err(|err| LibError::new("could not encode part metadata").with_source(err))?;
        let part_meta_file = dir.join(format!("part-{part_number:06}.meta.json"));
        write_atomic(&self.internal_dir().join("tmp"), &part_meta_file, &meta_json)?;
        Ok(PartInfo {
            part_number,
            etag,
            size,
        })
    }

    fn list_parts(&self, key: &str, upload_id: &str) -> Result<Vec<PartInfo>, LibError> {
        let (dir, _meta) = self.load_upload_meta(key, upload_id)?;
        let mut parts = Vec::new();
        let entries = fs::read_dir(&dir)
            .map_err(|err| LibError::new(format!("could not read multipart upload {upload_id}")).with_source(err))?;
        for entry in entries {
            let entry = entry.map_err(|err| LibError::new("could not read multipart entry").with_source(err))?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with("part-") || !name.ends_with(".meta.json") {
                continue;
            }
            let text = fs::read_to_string(entry.path())
                .map_err(|err| LibError::new("could not read part metadata").with_source(err))?;
            let meta: LocalPartMeta =
                serde_json::from_str(&text).map_err(|err| LibError::new("corrupt part metadata").with_source(err))?;
            parts.push(PartInfo {
                part_number: meta.part_number,
                etag: meta.etag,
                size: meta.size,
            });
        }
        parts.sort_by_key(|part| part.part_number);
        Ok(parts)
    }

    fn complete_multipart(&self, key: &str, upload_id: &str, parts: &[PartInfo]) -> Result<PutResult, LibError> {
        if parts.is_empty() {
            return Err(LibError::new("complete#MultipartUpload requires at least one part"));
        }
        let (dir, upload_meta) = self.load_upload_meta(key, upload_id)?;
        let mut ordered: Vec<&PartInfo> = parts.iter().collect();
        ordered.sort_by_key(|part| part.part_number);

        let tmp_dir = self.internal_dir().join("tmp");
        fs::create_dir_all(&tmp_dir)
            .map_err(|err| LibError::new("could not create staging tmp directory").with_source(err))?;
        let tmp_path = temp_file_path(&tmp_dir)?;
        let mut out_file = File::create(&tmp_path)
            .map_err(|err| LibError::new("could not create assembled object temp file").with_source(err))?;
        let mut hasher = Sha256::new();
        let mut total_bytes: u64 = 0;
        let mut buf = vec![0_u8; COPY_BUF_BYTES];

        let assemble = (|| -> Result<fs::Metadata, LibError> {
            for part in &ordered {
                let meta_path = dir.join(format!("part-{:06}.meta.json", part.part_number));
                let meta_text = fs::read_to_string(&meta_path).map_err(|_| {
                    LibError::new(format!(
                        "multipart part {} of upload {upload_id} is missing",
                        part.part_number
                    ))
                })?;
                let stored: LocalPartMeta = serde_json::from_str(&meta_text)
                    .map_err(|err| LibError::new("corrupt part metadata").with_source(err))?;
                if stored.etag != part.etag {
                    return Err(LibError::new(format!(
                        "etag mismatch for part {} of upload {upload_id}",
                        part.part_number
                    )));
                }
                let data_path = dir.join(format!("part-{:06}.bin", part.part_number));
                let mut part_file = File::open(&data_path).map_err(|err| {
                    LibError::new(format!(
                        "could not open part {} of upload {upload_id}",
                        part.part_number
                    ))
                    .with_source(err)
                })?;
                loop {
                    let read = part_file
                        .read(&mut buf)
                        .map_err(|err| LibError::new("could not read multipart part").with_source(err))?;
                    if read == 0 {
                        break;
                    }
                    out_file
                        .write_all(&buf[..read])
                        .map_err(|err| LibError::new("could not write assembled object").with_source(err))?;
                    hasher.update(&buf[..read]);
                    total_bytes = total_bytes.saturating_add(read as u64);
                }
            }
            // on the disk before it takes its name, as the parts go once it has it
            out_file
                .sync_all()
                .and_then(|()| out_file.metadata())
                .map_err(|err| LibError::new("could not write assembled object").with_source(err))
        })();
        drop(out_file);
        let written = match assemble {
            Ok(written) => written,
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(err);
            }
        };

        let target = self.object_path(key)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| LibError::new(format!("could not create directory for {key}")).with_source(err))?;
        }
        fs::rename(&tmp_path, &target).map_err(|err| {
            let _ = fs::remove_file(&tmp_path);
            LibError::new(format!("could not finalize object {key}")).with_source(err)
        })?;
        let etag = format!("\"{}\"", hex_encode(&hasher.finalize()));
        self.write_stored_meta(
            key,
            &StoredMeta {
                etag: etag.clone(),
                content_type: upload_meta.content_type,
                size: written.len(),
                modified: modified_nanos(&written),
            },
        )?;
        let _ = fs::remove_dir_all(&dir);
        Ok(PutResult {
            etag: Some(etag),
            bytes: total_bytes,
        })
    }

    fn abort_multipart(&self, key: &str, upload_id: &str) -> Result<(), LibError> {
        let dir = self.upload_dir(upload_id)?;
        if !dir.exists() {
            return Ok(());
        }
        if let Ok(text) = fs::read_to_string(dir.join("meta.json")) {
            if let Ok(meta) = serde_json::from_str::<LocalUploadMeta>(&text) {
                if meta.key != key {
                    return Err(LibError::new(format!(
                        "multipart upload {upload_id} does not belong to object key {key}"
                    )));
                }
            }
        }
        fs::remove_dir_all(&dir)
            .map_err(|err| LibError::new(format!("could not abort multipart upload {upload_id}")).with_source(err))?;
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), LibError> {
        let path = self.object_path(key)?;
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(LibError::new(format!("could not delete object {key}")).with_source(err)),
        }
        let _ = fs::remove_file(self.meta_path(key));
        Ok(())
    }

    fn list(&self, prefix: &str, after: &str, max: usize) -> Result<Vec<ListedObject>, LibError> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        walk_local(&self.root, "", prefix, &mut out)?;
        out.retain(|object| object.key.as_str() > after);
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out.truncate(max);
        Ok(out)
    }
}

fn walk_local(dir: &Path, rel: &str, prefix: &str, out: &mut Vec<ListedObject>) -> Result<(), LibError> {
    let entries = fs::read_dir(dir)
        .map_err(|err| LibError::new("could not list local object store directory").with_source(err))?;
    for entry in entries {
        let entry = entry.map_err(|err| LibError::new("could not read directory entry").with_source(err))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name == INTERNAL_DIR {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|err| LibError::new("could not read entry type").with_source(err))?;
        if file_type.is_symlink() {
            continue;
        }
        let child_key = if rel.is_empty() {
            name.to_string()
        } else {
            format!("{rel}/{name}")
        };
        if file_type.is_dir() {
            let dir_prefix = format!("{child_key}/");
            if prefix.is_empty() || dir_prefix.starts_with(prefix) || prefix.starts_with(&dir_prefix) {
                walk_local(&entry.path(), &child_key, prefix, out)?;
            }
        } else if file_type.is_file() && child_key.starts_with(prefix) {
            let size = entry
                .metadata()
                .map_err(|err| LibError::new("could not read object metadata").with_source(err))?
                .len();
            out.push(ListedObject { key: child_key, size });
        }
    }
    Ok(())
}

/// Write `data` beside and give it its name once it is on the disk. Answers what the system tells of the file, read before
/// another write of the same name can take its place.
fn write_atomic(tmp_dir: &Path, target: &Path, data: &[u8]) -> Result<fs::Metadata, LibError> {
    fs::create_dir_all(tmp_dir).map_err(|err| LibError::new("could not create staging directory").with_source(err))?;
    let tmp = temp_file_path(tmp_dir)?;
    let written = (|| -> io::Result<fs::Metadata> {
        let mut file = File::create(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        file.metadata()
    })();
    let written = match written {
        Ok(written) => written,
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            return Err(LibError::new("could not write object file").with_source(err));
        }
    };
    fs::rename(&tmp, target).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        LibError::new("could not move object file into place").with_source(err)
    })?;
    Ok(written)
}

fn temp_file_path(tmp_dir: &Path) -> Result<PathBuf, LibError> {
    let mut raw = [0_u8; 12];
    getrandom::fill(&mut raw).map_err(|err| LibError::new("could not allocate temp file name").with_source(err))?;
    Ok(tmp_dir.join(format!("tmp-{}", hex_encode(&raw))))
}

fn file_etag(path: &Path) -> Result<String, LibError> {
    let mut file = File::open(path).map_err(|err| LibError::new("could not open object for ETag").with_source(err))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; COPY_BUF_BYTES];
    loop {
        let read = file
            .read(&mut buf)
            .map_err(|err| LibError::new("could not hash object").with_source(err))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(format!("\"{}\"", hex_encode(&hasher.finalize())))
}

fn format_http_time(time: SystemTime) -> Option<String> {
    let dur = time.duration_since(UNIX_EPOCH).ok()?;
    let secs = i64::try_from(dur.as_secs()).ok()?;
    let ts = jiff::Timestamp::from_second(secs).ok()?;
    Some(ts.strftime("%a, %d %b %Y %H:%M:%S GMT").to_string())
}

// ---- Validation & parameter parsing ----

fn validate_store_name(name: &str) -> Result<&str, LibError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(LibError::new(format!("invalid storeName {name:?}")));
    }
    Ok(trimmed)
}

/// Whether a segment of a key names one file or directory of its own in every store: not `.` or `..`, not the store's own
/// directory in any case, and on `windows` no drive, stream or name whose end the system leaves out.
fn plain_segment(segment: &str, windows: bool) -> bool {
    !(segment == "."
        || segment == ".."
        || segment.eq_ignore_ascii_case(INTERNAL_DIR)
        || windows && (segment.contains(':') || segment.ends_with(['.', ' '])))
}

fn validate_object_key(key: &str) -> Result<&str, LibError> {
    if key.is_empty() {
        return Err(LibError::new("objectKey must not be empty"));
    }
    if key.starts_with('/') || key.starts_with('\\') || key.contains('\\') || key.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(LibError::new(format!("invalid objectKey {key:?}")));
    }
    for segment in key.split('/') {
        if segment.is_empty() || !plain_segment(segment, cfg!(windows)) {
            return Err(LibError::new(format!(
                "invalid objectKey {key:?}: path traversal or reserved segment is not allowed"
            )));
        }
    }
    Ok(key)
}

fn validate_prefix(prefix: &str) -> Result<&str, LibError> {
    if prefix.is_empty() {
        return Ok(prefix);
    }
    if prefix.starts_with('/')
        || prefix.starts_with('\\')
        || prefix.contains('\\')
        || prefix.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(LibError::new(format!("invalid prefix {prefix:?}")));
    }
    for segment in prefix.split('/') {
        if !segment.is_empty() && !plain_segment(segment, cfg!(windows)) {
            return Err(LibError::new(format!(
                "invalid prefix {prefix:?}: path traversal or reserved segment is not allowed"
            )));
        }
    }
    Ok(prefix)
}

fn validate_upload_id(upload_id: &str) -> Result<&str, LibError> {
    let trimmed = upload_id.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(LibError::new("invalid uploadId"));
    }
    Ok(trimmed)
}

fn verify_sha256(key: &str, body: &[u8], expected: Option<&str>) -> Result<String, LibError> {
    let actual = hex_encode(&Sha256::digest(body));
    if let Some(expected) = expected.map(str::trim).filter(|value| !value.is_empty()) {
        if !expected.eq_ignore_ascii_case(&actual) {
            return Err(LibError::new(format!(
                "SHA-256 checksum mismatch for {key}: expected {expected}, computed {actual}"
            )));
        }
    }
    Ok(actual)
}

fn required_text<'a>(parameters: &'a BTreeMap<String, Value>, name: &str) -> Result<&'a str, LibError> {
    parameters
        .get(name)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| LibError::new(format!("missing required parameter {name}")))
}

fn optional_text(parameters: &BTreeMap<String, Value>, name: &str) -> Option<String> {
    parameters
        .get(name)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .filter(|text| !text.is_empty())
}

fn optional_u64(parameters: &BTreeMap<String, Value>, name: &str) -> Result<Option<u64>, LibError> {
    let Some(value) = parameters.get(name).filter(|value| !is_empty(value)) else {
        return Ok(None);
    };
    let text = to_plain_string(value);
    let parsed: u64 = text
        .trim()
        .parse()
        .map_err(|_| LibError::new(format!("invalid {name}: {text:?}")))?;
    Ok(Some(parsed))
}

fn optional_usize(parameters: &BTreeMap<String, Value>, name: &str) -> Result<Option<usize>, LibError> {
    optional_u64(parameters, name)?
        .map(|value| usize::try_from(value).map_err(|_| LibError::new(format!("{name} exceeds platform limit"))))
        .transpose()
}

fn required_part_number(parameters: &BTreeMap<String, Value>) -> Result<usize, LibError> {
    let number = optional_usize(parameters, "partNumber")?
        .ok_or_else(|| LibError::new("missing required parameter partNumber"))?;
    if number == 0 || number > 10_000 {
        return Err(LibError::new(format!(
            "partNumber must be between 1 and 10000, got {number}"
        )));
    }
    Ok(number)
}

fn extract_payload(parameters: &BTreeMap<String, Value>, max_bytes: usize) -> Result<Vec<u8>, LibError> {
    let bytes = match parameters.get("bytes") {
        Some(Value::Bytes(raw)) => raw.clone(),
        Some(Value::Null) | None => match parameters.get("contentBase64") {
            Some(Value::String(encoded)) => base64::engine::general_purpose::STANDARD
                .decode(encoded.trim())
                .map_err(|err| LibError::new("contentBase64 is not valid base64").with_source(err))?,
            _ => return Err(LibError::new("provide either bytes or contentBase64")),
        },
        Some(_) => return Err(LibError::new("bytes must be a byte array")),
    };
    if bytes.len() > max_bytes {
        return Err(LibError::new(format!(
            "payload size {} exceeds max-part-bytes limit {max_bytes}",
            bytes.len()
        )));
    }
    Ok(bytes)
}

fn extract_parts(parameters: &BTreeMap<String, Value>) -> Result<Vec<PartInfo>, LibError> {
    let Some(Value::List(items)) = parameters.get("parts") else {
        return Err(LibError::new("missing required list parameter parts"));
    };
    let mut parts = Vec::with_capacity(items.len());
    for item in items {
        let Value::Map(map) = item else {
            return Err(LibError::new("each entry in parts must be a map"));
        };
        let num_text = map
            .get("partNumber")
            .filter(|value| !is_empty(value))
            .map(to_plain_string)
            .ok_or_else(|| LibError::new("each part requires partNumber"))?;
        let part_number: usize = num_text
            .trim()
            .parse()
            .map_err(|_| LibError::new(format!("invalid partNumber {num_text:?}")))?;
        if part_number == 0 || part_number > 10_000 {
            return Err(LibError::new(format!("invalid partNumber {part_number}")));
        }
        if parts.iter().any(|part: &PartInfo| part.part_number == part_number) {
            return Err(LibError::new(format!("part {part_number} is named twice")));
        }
        let etag = map
            .get("etag")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| LibError::new(format!("part {part_number} requires etag")))?
            .to_string();
        let size = map
            .get("size")
            .filter(|value| !is_empty(value))
            .map(to_plain_string)
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(0);
        parts.push(PartInfo {
            part_number,
            etag,
            size,
        });
    }
    Ok(parts)
}

fn parse_positive_usize(raw: &str) -> Option<usize> {
    raw.trim().parse::<usize>().ok().filter(|value| *value > 0)
}

fn as_i64(value: u64) -> Value {
    Value::I64(i64::try_from(value).unwrap_or(i64::MAX))
}

#[cfg(test)]
#[path = "object_store_tests.rs"]
mod tests;
