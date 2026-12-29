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

//! A small S3 client on blocking [`RestClient`], signed with AWS Signature Version 4: list, head, ranged/streamed get,
//! put (one request, or a streamed/resumable multipart upload), server-side copy, and delete. It speaks to AWS and to
//! S3-compatible stores (MinIO, Cloudflare R2, Backblaze B2, Wasabi, Garage) through
//! `s3://bucket?region=...&endpoint=https://...`.

use std::fmt;
use std::io::{self, Read, Write};
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use crate::error::Error;
use crate::http::{Method, OpenRequest, OpenResponse, RestClient};
use crate::node::MNode;
use crate::sigv4::{canonical_query, hex, uri_encode, EMPTY_SHA256};

/// The first parts of a streamed upload; every 1000 parts the size doubles, so 10,000 parts hold over 16 TB.
const FIRST_PART: usize = 16 * 1024 * 1024;
/// The largest object one CopyObject copies; a larger one is copied in parts.
const COPY_LIMIT: u64 = 5 * 1024 * 1024 * 1024;
const COPY_PART: u64 = 1024 * 1024 * 1024;
const ATTEMPTS: u32 = 4;
/// The largest list or error response read.
const MAX_RESPONSE: u64 = 16 * 1024 * 1024;

/// Where the objects go and the keys that sign for them.
#[derive(Clone)]
pub struct S3Config {
    pub bucket: String,
    pub region: String,
    /// `https://host[:port]` of an S3-compatible store, addressed path-style; none is AWS, virtual-hosted.
    pub endpoint: Option<String>,
    pub access_key: String,
    pub secret_key: String,
}

impl std::fmt::Debug for S3Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Config")
            .field("bucket", &self.bucket)
            .field("region", &self.region)
            .field("endpoint", &self.endpoint)
            .field("access_key", &self.access_key)
            .finish_non_exhaustive()
    }
}

impl S3Config {
    /// `s3://bucket`, with `region` (default `us-east-1`) and `endpoint` query parameters.
    ///
    /// # Errors
    ///
    /// When `url` is not an `s3://` URL with a bucket, or the endpoint is not http(s).
    pub fn from_url(url: &str, access_key: &str, secret_key: &str) -> Result<Self, Error> {
        let rest = url
            .trim()
            .strip_prefix("s3://")
            .ok_or_else(|| Error::new(format!("{url} is not an s3:// URL")))?;
        let (bucket, query) = rest.split_once('?').unwrap_or((rest, ""));
        let bucket = bucket.trim_end_matches('/');
        if bucket.is_empty() || bucket.contains('/') {
            return Err(Error::new(format!(
                "{url}: name the bucket alone (s3://bucket); the key prefix is the message type's sendPath"
            )));
        }
        let mut config = Self {
            bucket: bucket.to_string(),
            region: "us-east-1".to_string(),
            endpoint: None,
            access_key: access_key.to_string(),
            secret_key: secret_key.to_string(),
        };
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            let value = percent_decode(value);
            match name {
                "region" if !value.is_empty() => config.region = value,
                "endpoint" if !value.is_empty() => {
                    if !value.starts_with("https://") && !value.starts_with("http://") {
                        return Err(Error::new(format!("{url}: the endpoint must be an http(s) URL")));
                    }
                    config.endpoint = Some(value.trim_end_matches('/').to_string());
                }
                _ => {}
            }
        }
        Ok(config)
    }

    /// The scheme and host, and the path before the key.
    fn base(&self) -> (String, String, String) {
        match &self.endpoint {
            Some(endpoint) => {
                let (scheme, host) = endpoint.split_once("://").unwrap_or(("https", endpoint));
                (
                    scheme.to_string(),
                    host.to_string(),
                    format!("/{}", uri_encode(&self.bucket, true)),
                )
            }
            // a bucket name with a dot does not match the wildcard certificate as a host name
            None if self.bucket.contains('.') => (
                "https".to_string(),
                format!("s3.{}.amazonaws.com", self.region),
                format!("/{}", uri_encode(&self.bucket, true)),
            ),
            None => (
                "https".to_string(),
                format!("{}.s3.{}.amazonaws.com", self.bucket, self.region),
                String::new(),
            ),
        }
    }
}

/// Classified S3 failure categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum S3ErrorKind {
    NotFound,
    AccessDenied,
    PreconditionFailed,
    RangeNotSatisfiable,
    RateLimited,
    ChecksumMismatch,
    Transient,
    Other,
}

/// Structured S3 error carried inside [`crate::error::Error`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S3Error {
    pub kind: S3ErrorKind,
    pub status: Option<u16>,
    pub code: Option<String>,
    pub message: String,
}

impl S3Error {
    #[must_use]
    pub fn kind(&self) -> S3ErrorKind {
        self.kind
    }

    #[must_use]
    pub fn status_code(&self) -> Option<u16> {
        self.status
    }

    #[must_use]
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    /// Find the carried [`S3Error`] anywhere in `err`'s source chain.
    #[must_use]
    pub fn from_error(err: &Error) -> Option<&Self> {
        let mut source = std::error::Error::source(err);
        while let Some(current) = source {
            if let Some(found) = current.downcast_ref::<Self>() {
                return Some(found);
            }
            source = current.source();
        }
        None
    }
}

impl fmt::Display for S3Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for S3Error {}

/// The [`S3ErrorKind`] of an [`Error`] returned by [`S3Client`], or [`S3ErrorKind::Other`].
#[must_use]
pub fn error_kind(err: &Error) -> S3ErrorKind {
    S3Error::from_error(err).map_or(S3ErrorKind::Other, S3Error::kind)
}

/// The HTTP status code of an [`Error`] returned by [`S3Client`], when the failure came from an HTTP response.
#[must_use]
pub fn error_status(err: &Error) -> Option<u16> {
    S3Error::from_error(err).and_then(S3Error::status_code)
}

#[track_caller]
fn make_s3_error(kind: S3ErrorKind, status: Option<u16>, code: Option<String>, message: String) -> Error {
    let origin = std::panic::Location::caller();
    Error::carry(
        message.clone(),
        S3Error {
            kind,
            status,
            code,
            message,
        },
    )
    .with_origin(origin)
}

fn classify_http_error(status: u16, code: &str) -> (S3ErrorKind, bool) {
    match code {
        "NoSuchKey" | "NoSuchBucket" | "NoSuchUpload" | "NotFound" => (S3ErrorKind::NotFound, false),
        "AccessDenied" | "InvalidAccessKeyId" | "SignatureDoesNotMatch" | "ExpiredToken" => {
            (S3ErrorKind::AccessDenied, false)
        }
        "PreconditionFailed" => (S3ErrorKind::PreconditionFailed, false),
        "InvalidRange" => (S3ErrorKind::RangeNotSatisfiable, false),
        "SlowDown" | "TooManyRequests" | "Throttling" => (S3ErrorKind::RateLimited, true),
        "BadDigest" | "XAmzContentSHA256Mismatch" | "InvalidDigest" => (S3ErrorKind::ChecksumMismatch, false),
        "InternalError" | "ServiceUnavailable" | "RequestTimeout" => (S3ErrorKind::Transient, true),
        _ => match status {
            404 => (S3ErrorKind::NotFound, false),
            401 | 403 => (S3ErrorKind::AccessDenied, false),
            412 => (S3ErrorKind::PreconditionFailed, false),
            416 => (S3ErrorKind::RangeNotSatisfiable, false),
            429 => (S3ErrorKind::RateLimited, true),
            500..=599 => (S3ErrorKind::Transient, true),
            _ => (S3ErrorKind::Other, false),
        },
    }
}

/// One object a list returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S3Object {
    pub key: String,
    pub size: u64,
}

/// Metadata returned by [`S3Client::head`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S3ObjectMeta {
    pub key: String,
    pub size: u64,
    pub etag: Option<String>,
    pub content_type: Option<String>,
    pub last_modified: Option<String>,
}

/// Bounded object bytes returned by [`S3Client::get_range`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S3RangeBody {
    pub bytes: Vec<u8>,
    pub total_size: Option<u64>,
    pub content_range: Option<String>,
    pub etag: Option<String>,
    pub content_type: Option<String>,
    pub partial: bool,
}

/// Streaming object response returned by [`S3Client::get_stream`].
pub struct S3Stream {
    pub reader: Box<dyn Read + Send>,
    pub content_length: Option<u64>,
    pub total_size: Option<u64>,
    pub content_range: Option<String>,
    pub etag: Option<String>,
    pub content_type: Option<String>,
    pub partial: bool,
}

impl fmt::Debug for S3Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3Stream")
            .field("content_length", &self.content_length)
            .field("total_size", &self.total_size)
            .field("content_range", &self.content_range)
            .field("etag", &self.etag)
            .field("content_type", &self.content_type)
            .field("partial", &self.partial)
            .finish_non_exhaustive()
    }
}

/// Result of a single-object or multipart write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S3PutResult {
    pub etag: Option<String>,
    pub bytes: u64,
}

/// One uploaded part in a multipart upload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S3Part {
    pub part_number: usize,
    pub etag: String,
    pub size: u64,
}

pub struct S3Client {
    config: S3Config,
    http: RestClient,
    max_attempts: u32,
    retry_wait: Duration,
}

/// One request before it is signed: the key (empty for the bucket) and query pairs, not encoded.
struct Request<'a> {
    method: Method,
    key: &'a str,
    query: Vec<(&'a str, String)>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    timeout: Duration,
}

impl<'a> Request<'a> {
    fn new(method: Method, key: &'a str) -> Self {
        Self {
            method,
            key,
            query: Vec::new(),
            headers: Vec::new(),
            body: Vec::new(),
            timeout: Duration::from_secs(60),
        }
    }
}

struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(found, _)| found.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

impl S3Client {
    #[must_use]
    pub fn new(config: S3Config) -> Self {
        Self {
            config,
            // a part of 16 MB and more on a slow link takes minutes; each request sets its own limit
            http: RestClient::new().timeout(Duration::from_secs(600)),
            max_attempts: ATTEMPTS,
            retry_wait: Duration::from_secs(4),
        }
    }

    /// Refuse a store at an internal address ([`RestClient::deny_internal_addresses`]): for an endpoint a user or a
    /// stored row supplied.
    #[must_use]
    pub fn deny_internal_addresses(mut self, deny: bool) -> Self {
        self.http = self.http.private_network(!deny);
        self
    }

    /// Override the maximum number of attempts for retryable failures (at least 1, default 4).
    #[must_use]
    pub fn max_attempts(mut self, attempts: u32) -> Self {
        self.max_attempts = attempts.max(1);
        self
    }

    /// The wait before the second attempt, four times as long before each later one (default 4 seconds, for a job): a
    /// request somebody waits for takes a shorter one.
    #[must_use]
    pub fn retry_wait(mut self, wait: Duration) -> Self {
        self.retry_wait = wait;
        self
    }

    #[must_use]
    pub fn config(&self) -> &S3Config {
        &self.config
    }

    /// Every object whose key starts with `prefix`.
    ///
    /// # Errors
    ///
    /// When a request fails or the store refuses it.
    pub fn list(&self, prefix: &str) -> Result<Vec<S3Object>, Error> {
        self.list_after(prefix, "", usize::MAX)
    }

    /// The first `max` objects, in the order of their keys, whose key starts with `prefix` and comes after `after` (empty:
    /// from the first).
    ///
    /// # Errors
    ///
    /// When a request fails or the store refuses it.
    pub fn list_after(&self, prefix: &str, after: &str, max: usize) -> Result<Vec<S3Object>, Error> {
        let mut found = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut request = Request::new(Method::Get, "");
            request.query.push(("list-type", "2".to_string()));
            request.query.push(("prefix", prefix.to_string()));
            if let Some(token) = &token {
                request.query.push(("continuation-token", token.clone()));
            } else if !after.is_empty() {
                request.query.push(("start-after", after.to_string()));
            }
            let left = max - found.len();
            if left < 1000 {
                request.query.push(("max-keys", left.to_string()));
            }
            let response = self.send(request)?;
            let root = parse_xml(&response.body)?;
            for contents in root.children_named("Contents") {
                let key = child_text(&contents, "Key");
                let size = child_text(&contents, "Size").parse().unwrap_or(0);
                found.push(S3Object { key, size });
            }
            token = Some(child_text(&root, "NextContinuationToken")).filter(|token| !token.is_empty());
            if child_text(&root, "IsTruncated") != "true" || token.is_none() || found.len() >= max {
                found.truncate(max);
                return Ok(found);
            }
        }
    }

    /// Read metadata for `key`, returning `Ok(None)` when the object does not exist (HTTP 404).
    ///
    /// # Errors
    ///
    /// When the request fails or the store refuses it with a status other than 404.
    pub fn head(&self, key: &str) -> Result<Option<S3ObjectMeta>, Error> {
        let request = Request::new(Method::Head, key);
        let opened = self.retry_loop(&request, || {
            let opened = self.open_once(&request)?;
            if opened.status == 404 || (200..300).contains(&opened.status) {
                return Ok(opened);
            }
            Err(self.error_from_opened(&request, opened))
        })?;
        if opened.status == 404 {
            return Ok(None);
        }
        let size = find_header(&opened.headers, "content-length")
            .and_then(|value| value.trim().parse::<u64>().ok())
            .or(opened.length)
            .unwrap_or(0);
        Ok(Some(S3ObjectMeta {
            key: key.to_string(),
            size,
            etag: find_header(&opened.headers, "etag").map(str::to_string),
            content_type: find_header(&opened.headers, "content-type").map(str::to_string),
            last_modified: find_header(&opened.headers, "last-modified").map(str::to_string),
        }))
    }

    /// Open a streaming `GET` for `key`, optionally constrained to an inclusive byte `range` (`start..=end`).
    ///
    /// # Errors
    ///
    /// When `range` is inverted, the request fails, or the store returns an error (including `404` as
    /// [`S3ErrorKind::NotFound`] and `416` as [`S3ErrorKind::RangeNotSatisfiable`]).
    pub fn get_stream(&self, key: &str, range: Option<(u64, u64)>) -> Result<S3Stream, Error> {
        let mut request = Request::new(Method::Get, key);
        if let Some((start, end)) = range {
            if end < start {
                return Err(make_s3_error(
                    S3ErrorKind::RangeNotSatisfiable,
                    Some(416),
                    Some("InvalidRange".to_string()),
                    format!("S3 GET {key} invalid range: start {start} exceeds end {end}"),
                ));
            }
            request
                .headers
                .push(("range".to_string(), format!("bytes={start}-{end}")));
        }
        let opened = self.retry_loop(&request, || {
            let opened = self.open_once(&request)?;
            if opened.status == 200 || opened.status == 206 {
                return Ok(opened);
            }
            Err(self.error_from_opened(&request, opened))
        })?;
        let partial = opened.status == 206;
        let content_range = find_header(&opened.headers, "content-range").map(str::to_string);
        let content_length = find_header(&opened.headers, "content-length")
            .and_then(|value| value.trim().parse::<u64>().ok())
            .or(opened.length);
        let total_size = content_range
            .as_deref()
            .and_then(parse_content_range_total)
            .or_else(|| (!partial).then_some(content_length).flatten());
        Ok(S3Stream {
            reader: opened.reader,
            content_length,
            total_size,
            content_range,
            etag: find_header(&opened.headers, "etag").map(str::to_string),
            content_type: find_header(&opened.headers, "content-type").map(str::to_string),
            partial,
        })
    }

    /// Read at most `max_bytes` of `key` (optionally limited to inclusive byte `range` `start..=end`).
    /// Enforces a hard memory cap before and during streaming so multi-GB objects are never loaded unbounded into RAM.
    ///
    /// # Errors
    ///
    /// When the requested range or returned object exceeds `max_bytes`, the range is unsatisfiable (`416`), or the
    /// request fails.
    pub fn get_range(&self, key: &str, range: Option<(u64, u64)>, max_bytes: usize) -> Result<S3RangeBody, Error> {
        let cap = max_bytes as u64;
        if let Some((start, end)) = range {
            if end < start {
                return Err(make_s3_error(
                    S3ErrorKind::RangeNotSatisfiable,
                    Some(416),
                    Some("InvalidRange".to_string()),
                    format!("S3 GET {key} invalid range: start {start} exceeds end {end}"),
                ));
            }
            let requested = end.saturating_sub(start).saturating_add(1);
            if requested > cap {
                return Err(make_s3_error(
                    S3ErrorKind::Other,
                    None,
                    Some("RangeTooLarge".to_string()),
                    format!("S3 GET {key} requested {requested} bytes, exceeding max_bytes {max_bytes}"),
                ));
            }
        }
        let stream = self.get_stream(key, range)?;
        if stream.content_length.is_some_and(|length| length > cap) {
            return Err(make_s3_error(
                S3ErrorKind::Other,
                None,
                Some("ResponseTooLarge".to_string()),
                format!(
                    "S3 GET {key} returned {} bytes, exceeding max_bytes {max_bytes}",
                    stream.content_length.unwrap_or(0)
                ),
            ));
        }
        let mut bytes = Vec::new();
        stream
            .reader
            .take(cap.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|err| {
                make_s3_error(
                    S3ErrorKind::Transient,
                    None,
                    None,
                    format!("could not read S3 object {key}: {err}"),
                )
            })?;
        if bytes.len() > max_bytes {
            return Err(make_s3_error(
                S3ErrorKind::Other,
                None,
                Some("ResponseTooLarge".to_string()),
                format!("S3 GET {key} exceeded max_bytes {max_bytes}"),
            ));
        }
        let total_size = stream
            .total_size
            .or_else(|| (!stream.partial).then_some(bytes.len() as u64));
        Ok(S3RangeBody {
            bytes,
            total_size,
            content_range: stream.content_range,
            etag: stream.etag,
            content_type: stream.content_type,
            partial: stream.partial,
        })
    }

    /// Put `body` as `key` in one request.
    ///
    /// # Errors
    ///
    /// When the request fails or the store refuses it.
    pub fn put(&self, key: &str, body: Vec<u8>) -> Result<(), Error> {
        self.put_with_meta(key, body, None, None).map(|_| ())
    }

    /// Put `body` as `key` with optional `Content-Type` and SHA-256 verification before upload.
    /// Sends `x-amz-content-sha256` (signed in SigV4) and returns the server `ETag` and byte count.
    ///
    /// # Errors
    ///
    /// Returns [`S3ErrorKind::ChecksumMismatch`] before uploading if `sha256_hex` does not match `body`, or an S3 error
    /// if the request fails.
    pub fn put_with_meta(
        &self,
        key: &str,
        body: Vec<u8>,
        content_type: Option<&str>,
        sha256_hex: Option<&str>,
    ) -> Result<S3PutResult, Error> {
        verify_sha256(key, &body, sha256_hex)?;
        let bytes = body.len() as u64;
        let mut request = Request::new(Method::Put, key);
        if let Some(ct) = content_type.map(str::trim).filter(|value| !value.is_empty()) {
            request.headers.push(("content-type".to_string(), ct.to_string()));
        }
        request.timeout = part_timeout(body.len());
        request.body = body;
        let response = self.send(request)?;
        Ok(S3PutResult {
            etag: response.header("etag").map(str::to_string),
            bytes,
        })
    }

    /// # Errors
    ///
    /// When the request fails or the store refuses it. A missing key is no error.
    pub fn delete(&self, key: &str) -> Result<(), Error> {
        self.send(Request::new(Method::Delete, key)).map(|_| ())
    }

    /// Copy `from` (of `size` bytes) to `to` on the store, in parts past 5 GB.
    ///
    /// # Errors
    ///
    /// When a request fails or the store refuses it.
    pub fn copy(&self, from: &str, to: &str, size: u64) -> Result<(), Error> {
        let source = format!("/{}/{}", self.config.bucket, uri_encode(from, false));
        if size <= COPY_LIMIT {
            let mut request = Request::new(Method::Put, to);
            request.headers.push(("x-amz-copy-source".to_string(), source));
            request.timeout = Duration::from_secs(3600);
            return self.send(request).map(|_| ());
        }
        let upload_id = self.create_multipart(to, None)?;
        let copied = (|| {
            let mut parts = Vec::new();
            let mut start = 0;
            while start < size {
                let end = (start + COPY_PART).min(size) - 1;
                let number = parts.len() + 1;
                let mut request = Request::new(Method::Put, to);
                request.query.push(("partNumber", number.to_string()));
                request.query.push(("uploadId", upload_id.clone()));
                request.headers.push(("x-amz-copy-source".to_string(), source.clone()));
                request
                    .headers
                    .push(("x-amz-copy-source-range".to_string(), format!("bytes={start}-{end}")));
                request.timeout = Duration::from_secs(3600);
                let response = self.send(request)?;
                parts.push(S3Part {
                    part_number: number,
                    etag: child_text(&parse_xml(&response.body)?, "ETag"),
                    size: end - start + 1,
                });
                start = end + 1;
            }
            self.complete_multipart(to, &upload_id, &parts).map(|_| ())
        })();
        if copied.is_err() {
            self.abort_multipart_quiet(to, &upload_id);
        }
        copied
    }

    /// A streamed upload to `key`: what is written goes up in parts, and [`Upload::finish`] makes the object. Dropped
    /// before that, nothing is left on the store.
    #[must_use]
    pub fn upload<'a>(&'a self, key: &'a str) -> Upload<'a> {
        Upload {
            client: self,
            key,
            upload_id: None,
            parts: Vec::new(),
            buffer: Vec::new(),
            bytes: 0,
        }
    }

    /// Initiate a multipart upload for `key`, returning its `upload_id`.
    ///
    /// # Errors
    ///
    /// When the request fails or the store returns no `UploadId`.
    pub fn create_multipart(&self, key: &str, content_type: Option<&str>) -> Result<String, Error> {
        let mut request = Request::new(Method::Post, key);
        request.query.push(("uploads", String::new()));
        if let Some(ct) = content_type.map(str::trim).filter(|value| !value.is_empty()) {
            request.headers.push(("content-type".to_string(), ct.to_string()));
        }
        let response = self.send(request)?;
        let id = child_text(&parse_xml(&response.body)?, "UploadId");
        if id.is_empty() {
            return Err(make_s3_error(
                S3ErrorKind::Other,
                Some(response.status),
                None,
                format!("S3 gave no UploadId for {key}"),
            ));
        }
        Ok(id)
    }

    /// Upload part `number` (`1..=10000`) of an active multipart upload, optionally verifying `sha256_hex` locally
    /// before sending.
    ///
    /// # Errors
    ///
    /// Returns [`S3ErrorKind::ChecksumMismatch`] if `sha256_hex` does not match `body`, or an S3 error if the request
    /// fails or returns no `ETag`.
    pub fn upload_part(
        &self,
        key: &str,
        upload_id: &str,
        number: usize,
        body: Vec<u8>,
        sha256_hex: Option<&str>,
    ) -> Result<S3Part, Error> {
        if number == 0 || number > 10_000 {
            return Err(make_s3_error(
                S3ErrorKind::Other,
                None,
                Some("InvalidArgument".to_string()),
                format!("S3 multipart part number must be in 1..=10000, got {number}"),
            ));
        }
        verify_sha256(key, &body, sha256_hex)?;
        let size = body.len() as u64;
        let mut request = Request::new(Method::Put, key);
        request.query.push(("partNumber", number.to_string()));
        request.query.push(("uploadId", upload_id.to_string()));
        request.timeout = part_timeout(body.len());
        request.body = body;
        let response = self.send(request)?;
        let etag = response.header("etag").map(str::to_string).ok_or_else(|| {
            make_s3_error(
                S3ErrorKind::Other,
                Some(response.status),
                None,
                format!("S3 gave no ETag for part {number} of {key}"),
            )
        })?;
        Ok(S3Part {
            part_number: number,
            etag,
            size,
        })
    }

    /// List already-uploaded parts of a multipart upload, following `IsTruncated` / `NextPartNumberMarker` pagination.
    ///
    /// # Errors
    ///
    /// When the upload does not exist ([`S3ErrorKind::NotFound`]) or a request fails.
    pub fn list_parts(&self, key: &str, upload_id: &str) -> Result<Vec<S3Part>, Error> {
        let mut parts = Vec::new();
        let mut marker: Option<String> = None;
        loop {
            let mut request = Request::new(Method::Get, key);
            request.query.push(("uploadId", upload_id.to_string()));
            if let Some(current) = &marker {
                request.query.push(("part-number-marker", current.clone()));
            }
            let response = self.send(request)?;
            let root = parse_xml(&response.body)?;
            for part in root.children_named("Part") {
                let number_text = child_text(&part, "PartNumber");
                let part_number: usize = number_text.trim().parse().map_err(|_| {
                    make_s3_error(
                        S3ErrorKind::Other,
                        Some(response.status),
                        None,
                        format!("S3 ListParts returned invalid PartNumber {number_text:?} for {key}"),
                    )
                })?;
                let etag = child_text(&part, "ETag");
                let size: u64 = child_text(&part, "Size").trim().parse().unwrap_or(0);
                parts.push(S3Part {
                    part_number,
                    etag,
                    size,
                });
            }
            marker = Some(child_text(&root, "NextPartNumberMarker")).filter(|next| !next.is_empty());
            if child_text(&root, "IsTruncated") != "true" || marker.is_none() {
                return Ok(parts);
            }
        }
    }

    /// Complete a multipart upload with `parts` (sorted by part number in the request body).
    ///
    /// # Errors
    ///
    /// When `parts` is empty, a request fails, or the store rejects the completion.
    pub fn complete_multipart(&self, key: &str, upload_id: &str, parts: &[S3Part]) -> Result<S3PutResult, Error> {
        if parts.is_empty() {
            return Err(make_s3_error(
                S3ErrorKind::Other,
                None,
                Some("InvalidArgument".to_string()),
                format!("S3 CompleteMultipartUpload requires at least one part for {key}"),
            ));
        }
        let mut ordered: Vec<&S3Part> = parts.iter().collect();
        ordered.sort_by_key(|part| part.part_number);
        let mut xml = String::from("<CompleteMultipartUpload>");
        let mut total_bytes: u64 = 0;
        for part in ordered {
            let etag = xml_escape(&part.etag);
            xml.push_str(&format!(
                "<Part><PartNumber>{}</PartNumber><ETag>{etag}</ETag></Part>",
                part.part_number
            ));
            total_bytes = total_bytes.saturating_add(part.size);
        }
        xml.push_str("</CompleteMultipartUpload>");
        let mut request = Request::new(Method::Post, key);
        request.query.push(("uploadId", upload_id.to_string()));
        request
            .headers
            .push(("content-type".to_string(), "application/xml".to_string()));
        request.body = xml.into_bytes();
        request.timeout = Duration::from_secs(3600);
        let response = self.send(request)?;
        let etag = parse_xml(&response.body)
            .ok()
            .map(|root| child_text(&root, "ETag"))
            .filter(|value| !value.is_empty())
            .or_else(|| response.header("etag").map(str::to_string));
        Ok(S3PutResult {
            etag,
            bytes: total_bytes,
        })
    }

    /// Abort an in-progress multipart upload so staged parts are discarded.
    ///
    /// # Errors
    ///
    /// When the request fails or the store refuses it. A missing upload (`404`) is no error.
    pub fn abort_multipart(&self, key: &str, upload_id: &str) -> Result<(), Error> {
        let mut request = Request::new(Method::Delete, key);
        request.query.push(("uploadId", upload_id.to_string()));
        self.send(request).map(|_| ())
    }

    fn abort_multipart_quiet(&self, key: &str, upload_id: &str) {
        if let Err(err) = self.abort_multipart(key, upload_id) {
            tracing::error!("could not abort the S3 upload of {key}: {err}");
        }
    }

    fn retry_loop<T>(
        &self,
        request: &Request<'_>,
        mut attempt_fn: impl FnMut() -> Result<T, (Error, bool)>,
    ) -> Result<T, Error> {
        let mut last = None;
        for attempt in 0..self.max_attempts {
            if attempt > 0 {
                std::thread::sleep(self.retry_wait.saturating_mul(4_u32.saturating_pow(attempt - 1)));
            }
            match attempt_fn() {
                Ok(value) => return Ok(value),
                Err((err, retry)) => {
                    if !retry {
                        return Err(err);
                    }
                    tracing::warn!("S3 {} {}: {err}; trying again", request.method, request.key);
                    last = Some(err);
                }
            }
        }
        Err(last.unwrap_or_else(|| make_s3_error(S3ErrorKind::Transient, None, None, "S3 request failed".to_string())))
    }

    /// Sign and send, again after a connection failure, 429 or 5xx, up to `max_attempts` times.
    fn send(&self, request: Request<'_>) -> Result<Response, Error> {
        self.retry_loop(&request, || self.send_once(&request))
    }

    /// Sign and open a single HTTP exchange without draining the body.
    fn open_once(&self, request: &Request<'_>) -> Result<OpenResponse, (Error, bool)> {
        let (scheme, host, base) = self.config.base();
        let path = format!("{base}/{}", uri_encode(request.key, false));
        let query = canonical_query(&request.query);
        let payload_hash = if request.body.is_empty() {
            EMPTY_SHA256.to_string()
        } else {
            hex(&Sha256::digest(&request.body))
        };
        let amz_date = jiff::Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
        let mut headers = request.headers.clone();
        headers.push(("host".to_string(), host.clone()));
        headers.push(("x-amz-content-sha256".to_string(), payload_hash.clone()));
        headers.push(("x-amz-date".to_string(), amz_date.clone()));
        let authorization = authorization(
            &request.method.to_string(),
            &path,
            &query,
            &headers,
            &payload_hash,
            &self.config,
            &amz_date,
        );
        headers.retain(|(name, _)| name != "host");
        headers.push(("authorization".to_string(), authorization));
        let url = if query.is_empty() {
            format!("{scheme}://{host}{path}")
        } else {
            format!("{scheme}://{host}{path}?{query}")
        };
        self.http
            .open(OpenRequest {
                method: request.method,
                url,
                headers,
                body: Some(bytes::Bytes::from(request.body.clone())),
                timeout: Some(request.timeout),
            })
            .map_err(|err| {
                let message = format!("S3 {} {} transport error: {err}", request.method, request.key);
                // an address the client may not reach is refused the next time too
                let refused = crate::http::guard_refusal(&err).is_some();
                let kind = if refused {
                    S3ErrorKind::Other
                } else {
                    S3ErrorKind::Transient
                };
                (make_s3_error(kind, None, None, message), !refused)
            })
    }

    fn error_from_body(&self, request: &Request<'_>, status: u16, body: &str) -> (Error, bool) {
        let (code, message) = parse_xml(body)
            .map(|root| (child_text(&root, "Code"), child_text(&root, "Message")))
            .unwrap_or_default();
        let (kind, retry) = classify_http_error(status, &code);
        let target = if request.key.is_empty() {
            &self.config.bucket
        } else {
            request.key
        };
        let detail = format!("S3 {} {target} returned {status} {code}: {message}", request.method);
        let code_opt = (!code.is_empty()).then_some(code);
        (make_s3_error(kind, Some(status), code_opt, detail), retry)
    }

    fn error_from_opened(&self, request: &Request<'_>, opened: OpenResponse) -> (Error, bool) {
        let mut body = String::new();
        let _ = opened.reader.take(MAX_RESPONSE).read_to_string(&mut body);
        self.error_from_body(request, opened.status, &body)
    }

    /// The error, and whether another attempt may succeed.
    fn send_once(&self, request: &Request<'_>) -> Result<Response, (Error, bool)> {
        let opened = self.open_once(request)?;
        let status = opened.status;
        let mut body = String::new();
        opened
            .reader
            .take(MAX_RESPONSE)
            .read_to_string(&mut body)
            .map_err(|err| {
                (
                    make_s3_error(
                        S3ErrorKind::Transient,
                        Some(status),
                        None,
                        format!("could not read the S3 response: {err}"),
                    ),
                    true,
                )
            })?;
        let response = Response {
            status,
            headers: opened.headers,
            body,
        };
        // CompleteMultipartUpload and CopyObject can fail after a 200, with an <Error> body
        let error_body = response.body.trim_start().starts_with("<?xml") && response.body.contains("<Error>");
        if (200..300).contains(&status) && !error_body {
            return Ok(response);
        }
        if request.method == Method::Delete && status == 404 {
            return Ok(response);
        }
        Err(self.error_from_body(request, status, &response.body))
    }
}

/// A streamed upload: [`Write`] it, then [`finish`](Self::finish).
pub struct Upload<'a> {
    client: &'a S3Client,
    key: &'a str,
    upload_id: Option<String>,
    parts: Vec<S3Part>,
    buffer: Vec<u8>,
    bytes: u64,
}

impl Upload<'_> {
    fn part_size(&self) -> usize {
        let doublings = (self.parts.len() / 1000).min(8);
        FIRST_PART << doublings
    }

    fn send_part(&mut self) -> Result<(), Error> {
        let upload_id = match &self.upload_id {
            Some(id) => id.clone(),
            None => {
                let id = self.client.create_multipart(self.key, None)?;
                self.upload_id = Some(id.clone());
                id
            }
        };
        let body = std::mem::take(&mut self.buffer);
        let part = self
            .client
            .upload_part(self.key, &upload_id, self.parts.len() + 1, body, None)?;
        self.parts.push(part);
        Ok(())
    }

    /// Send what is left and make the object. Returns the bytes uploaded.
    ///
    /// # Errors
    ///
    /// When a request fails; the parts sent are then removed.
    pub fn finish(mut self) -> Result<u64, Error> {
        let finished = if self.upload_id.is_none() {
            let body = std::mem::take(&mut self.buffer);
            self.client.put(self.key, body)
        } else {
            self.send_part().and_then(|()| {
                let id = self.upload_id.clone().unwrap_or_default();
                self.client.complete_multipart(self.key, &id, &self.parts).map(|_| ())
            })
        };
        if finished.is_ok() {
            self.upload_id = None;
        }
        finished.map(|()| self.bytes)
    }
}

impl Write for Upload<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        if self.buffer.len() >= self.part_size() {
            self.send_part().map_err(io::Error::other)?;
        }
        let size = self.part_size();
        if self.buffer.capacity() < size {
            self.buffer.reserve_exact(size - self.buffer.len());
        }
        let take = data.len().min(size - self.buffer.len());
        self.buffer.extend_from_slice(&data[..take]);
        self.bytes += take as u64;
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Upload<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.upload_id.take() {
            self.client.abort_multipart_quiet(self.key, &id);
        }
    }
}

fn verify_sha256(key: &str, body: &[u8], expected: Option<&str>) -> Result<(), Error> {
    let Some(expected) = expected.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(());
    };
    let actual = if body.is_empty() {
        EMPTY_SHA256.to_string()
    } else {
        hex(&Sha256::digest(body))
    };
    if !expected.eq_ignore_ascii_case(&actual) {
        return Err(make_s3_error(
            S3ErrorKind::ChecksumMismatch,
            None,
            Some("ChecksumMismatch".to_string()),
            format!("SHA-256 mismatch for {key}: expected {expected}, computed {actual}"),
        ));
    }
    Ok(())
}

fn parse_content_range_total(header: &str) -> Option<u64> {
    let (_, total) = header.trim().rsplit_once('/')?;
    total.trim().parse::<u64>().ok()
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn part_timeout(len: usize) -> Duration {
    // at least 100 KB/s, and a minute for the round trips
    Duration::from_secs(60 + (len / 100_000) as u64)
}

fn parse_xml(text: &str) -> Result<MNode, Error> {
    MNode::parse_text("s3-response", text)
}

fn child_text(node: &MNode, name: &str) -> String {
    node.first_named(name)
        .and_then(|child| child.text())
        .unwrap_or_default()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            if let Some(byte) = text
                .get(at + 1..at + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                out.push(byte);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The `Authorization` header of a request to S3 ([`crate::sigv4`]): `path` and `query` already encoded, `headers`
/// with `host` and every `x-amz-` header, all of them signed.
fn authorization(
    method: &str,
    path: &str,
    query: &str,
    headers: &[(String, String)],
    payload_hash: &str,
    config: &S3Config,
    amz_date: &str,
) -> String {
    crate::sigv4::authorization(
        &crate::sigv4::Request {
            method,
            path,
            query,
            headers,
            payload_hash,
        },
        &crate::sigv4::Credentials {
            access_key: &config.access_key,
            secret_key: &config.secret_key,
        },
        crate::sigv4::Scope {
            region: &config.region,
            service: "s3",
        },
        amz_date,
    )
}

#[cfg(test)]
#[path = "s3_tests.rs"]
mod tests;
