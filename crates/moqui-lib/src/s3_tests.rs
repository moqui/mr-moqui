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
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use super::*;

fn aws_example() -> S3Config {
    S3Config {
        bucket: "examplebucket".into(),
        region: "us-east-1".into(),
        endpoint: None,
        access_key: "AKIAIOSFODNN7EXAMPLE".into(),
        secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
    }
}

/// The GET Object example of the AWS SigV4 documentation for S3 ("Example: GET Object").
#[test]
fn signs_the_aws_get_object_example() {
    let headers = vec![
        ("host".to_string(), "examplebucket.s3.amazonaws.com".to_string()),
        ("range".to_string(), "bytes=0-9".to_string()),
        ("x-amz-content-sha256".to_string(), EMPTY_SHA256.to_string()),
        ("x-amz-date".to_string(), "20130524T000000Z".to_string()),
    ];
    let header = authorization(
        "GET",
        "/test.txt",
        "",
        &headers,
        EMPTY_SHA256,
        &aws_example(),
        "20130524T000000Z",
    );
    assert_eq!(
        header,
        "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
         SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
         Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
    );
}

#[test]
fn urls_name_a_bucket_region_and_endpoint() {
    let aws = S3Config::from_url("s3://backups?region=eu-west-1", "a", "s").unwrap();
    assert_eq!(
        (aws.bucket.as_str(), aws.region.as_str(), aws.endpoint.as_deref()),
        ("backups", "eu-west-1", None)
    );
    assert_eq!(aws.base().1, "backups.s3.eu-west-1.amazonaws.com");
    let other = S3Config::from_url("s3://b?endpoint=https%3A%2F%2Fminio.example%3A9000%2F", "a", "s").unwrap();
    assert_eq!(other.endpoint.as_deref(), Some("https://minio.example:9000"));
    assert_eq!(other.base(), ("https".into(), "minio.example:9000".into(), "/b".into()));
    assert!(S3Config::from_url("s3://b/prefix", "a", "s").is_err());
    assert!(S3Config::from_url("sftp://b", "a", "s").is_err());
    assert!(S3Config::from_url("s3://b?endpoint=ftp://x", "a", "s").is_err());
    assert_eq!(uri_encode("a b/c+d~", false), "a%20b/c%2Bd~");
    assert_eq!(
        canonical_query(&[("uploadId", "x/y".into()), ("partNumber", "2".into())]),
        "partNumber=2&uploadId=x%2Fy"
    );
}

/// One stored object in the fake S3 server.
#[derive(Clone, Debug)]
struct StoredObject {
    data: Vec<u8>,
    content_type: Option<String>,
    etag: String,
    last_modified: String,
    sha256_header: Option<String>,
}

/// One in-progress multipart upload in the fake S3 server.
#[derive(Clone, Debug, Default)]
struct PendingUpload {
    key: String,
    content_type: Option<String>,
    parts: BTreeMap<usize, (Vec<u8>, String)>,
}

/// An in-memory S3 of one bucket: list, head, get/range, put, copy, delete, multipart.
#[derive(Default)]
struct Store {
    objects: BTreeMap<String, StoredObject>,
    uploads: BTreeMap<String, PendingUpload>,
    requests: Vec<String>,
    last_headers: BTreeMap<String, String>,
    list_parts_page_size: Option<usize>,
    forced_error: Option<(u16, String, String)>,
}

fn fake_s3() -> (S3Client, Arc<Mutex<Store>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let store = Arc::new(Mutex::new(Store::default()));
    let shared = store.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let store = shared.clone();
            std::thread::spawn(move || serve(stream, &store));
        }
    });
    let config = S3Config {
        bucket: "bk".into(),
        region: "us-east-1".into(),
        endpoint: Some(format!("http://127.0.0.1:{port}")),
        access_key: "a".into(),
        secret_key: "s".into(),
    };
    (S3Client::new(config).max_attempts(1), store)
}

fn serve(stream: TcpStream, store: &Mutex<Store>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut out = stream;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("").to_string();
        let mut headers = BTreeMap::new();
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            let (name, value) = header.split_once(':').unwrap();
            headers.insert(name.to_ascii_lowercase(), value.trim().to_string());
        }
        let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut body = vec![0; len];
        reader.read_exact(&mut body).unwrap();
        assert!(headers
            .get("authorization")
            .is_some_and(|v| v.starts_with("AWS4-HMAC-SHA256 ")));
        let (status, extra, reply, declared_len) = answer(&method, &target, &headers, body, store);
        let content_len = declared_len.unwrap_or(reply.len());
        let head = format!("HTTP/1.1 {status} X\r\ncontent-length: {content_len}\r\n{extra}\r\n");
        if out.write_all(head.as_bytes()).is_err() {
            return;
        }
        if method != "HEAD" && !reply.is_empty() && out.write_all(&reply).is_err() {
            return;
        }
    }
}

fn answer(
    method: &str,
    target: &str,
    headers: &BTreeMap<String, String>,
    body: Vec<u8>,
    store: &Mutex<Store>,
) -> (u16, String, Vec<u8>, Option<usize>) {
    let mut store = store.lock().unwrap();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query: BTreeMap<String, String> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (name.to_string(), percent_decode(value))
        })
        .collect();
    let key = percent_decode(path.strip_prefix("/bk").unwrap().trim_start_matches('/'));
    store.requests.push(format!("{method} {key}"));
    store.last_headers = headers.clone();
    if let Some((status, code, message)) = store.forced_error.take() {
        let xml = format!("<?xml version=\"1.0\"?><Error><Code>{code}</Code><Message>{message}</Message></Error>");
        return (status, String::new(), xml.into_bytes(), None);
    }
    match method {
        "HEAD" => match store.objects.get(&key) {
            Some(obj) => {
                let mut extra = format!("etag: {}\r\nlast-modified: {}\r\n", obj.etag, obj.last_modified);
                if let Some(ct) = &obj.content_type {
                    extra.push_str(&format!("content-type: {ct}\r\n"));
                }
                (200, extra, Vec::new(), Some(obj.data.len()))
            }
            None => (404, String::new(), Vec::new(), Some(0)),
        },
        "GET" if query.get("list-type").map(String::as_str) == Some("2") => {
            let prefix = query.get("prefix").cloned().unwrap_or_default();
            let mut xml = String::from(
                "<?xml version=\"1.0\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><IsTruncated>false</IsTruncated>",
            );
            let after = query.get("start-after").cloned().unwrap_or_default();
            let max = query.get("max-keys").map_or(1000, |max| max.parse::<usize>().unwrap());
            let found = store
                .objects
                .iter()
                .filter(|(name, _)| name.starts_with(&prefix) && **name > after)
                .take(max);
            for (name, obj) in found {
                xml.push_str(&format!(
                    "<Contents><Key>{name}</Key><Size>{}</Size></Contents>",
                    obj.data.len()
                ));
            }
            xml.push_str("</ListBucketResult>");
            (200, String::new(), xml.into_bytes(), None)
        }
        "GET" if query.contains_key("uploadId") => {
            let upload_id = &query["uploadId"];
            let Some(upload) = store.uploads.get(upload_id) else {
                return (
                    404,
                    String::new(),
                    b"<?xml version=\"1.0\"?><Error><Code>NoSuchUpload</Code><Message>missing</Message></Error>"
                        .to_vec(),
                    None,
                );
            };
            assert_eq!(upload.key, key);
            let marker: usize = query
                .get("part-number-marker")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let matching: Vec<(&usize, &(Vec<u8>, String))> =
                upload.parts.iter().filter(|(num, _)| **num > marker).collect();
            let page_size = store.list_parts_page_size.unwrap_or(matching.len().max(1));
            let truncated = matching.len() > page_size;
            let page = &matching[..matching.len().min(page_size)];
            let next_marker = page.last().map(|(num, _)| **num).unwrap_or(0);
            let mut xml = format!(
                "<?xml version=\"1.0\"?><ListPartsResult><IsTruncated>{}</IsTruncated><NextPartNumberMarker>{next_marker}</NextPartNumberMarker>",
                if truncated { "true" } else { "false" }
            );
            for (num, (data, etag)) in page {
                xml.push_str(&format!(
                    "<Part><PartNumber>{num}</PartNumber><ETag>{}</ETag><Size>{}</Size></Part>",
                    xml_escape(etag),
                    data.len()
                ));
            }
            xml.push_str("</ListPartsResult>");
            (200, String::new(), xml.into_bytes(), None)
        }
        "GET" => match store.objects.get(&key) {
            Some(obj) => {
                let mut extra = format!("etag: {}\r\n", obj.etag);
                if let Some(ct) = &obj.content_type {
                    extra.push_str(&format!("content-type: {ct}\r\n"));
                }
                if let Some(range_header) = headers.get("range") {
                    let total = obj.data.len();
                    let spec = range_header.strip_prefix("bytes=").unwrap_or("");
                    let (start_s, end_s) = spec.split_once('-').unwrap_or(("", ""));
                    let start: usize = start_s.parse().unwrap_or(usize::MAX);
                    let end: usize = end_s.parse().unwrap_or(usize::MAX);
                    if total == 0 || start >= total || end < start {
                        return (
                            416,
                            format!("content-range: bytes */{total}\r\n"),
                            b"<?xml version=\"1.0\"?><Error><Code>InvalidRange</Code><Message>out of range</Message></Error>".to_vec(),
                            None,
                        );
                    }
                    let clamped_end = end.min(total - 1);
                    extra.push_str(&format!("content-range: bytes {start}-{clamped_end}/{total}\r\n"));
                    (206, extra, obj.data[start..=clamped_end].to_vec(), None)
                } else {
                    (200, extra, obj.data.clone(), None)
                }
            }
            None => (
                404,
                String::new(),
                b"<?xml version=\"1.0\"?><Error><Code>NoSuchKey</Code><Message>not found</Message></Error>".to_vec(),
                None,
            ),
        },
        "POST" if query.contains_key("uploads") => {
            let id = format!("up{}", store.uploads.len());
            store.uploads.insert(
                id.clone(),
                PendingUpload {
                    key,
                    content_type: headers.get("content-type").cloned(),
                    parts: BTreeMap::new(),
                },
            );
            (
                200,
                String::new(),
                format!("<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>")
                    .into_bytes(),
                None,
            )
        }
        "POST" => {
            let Some(upload) = store.uploads.remove(&query["uploadId"]) else {
                return (
                    404,
                    String::new(),
                    b"<?xml version=\"1.0\"?><Error><Code>NoSuchUpload</Code><Message>missing</Message></Error>"
                        .to_vec(),
                    None,
                );
            };
            assert_eq!(upload.key, key);
            let xml = String::from_utf8(body).unwrap();
            let named = xml.matches("<Part>").count();
            assert_eq!(named, upload.parts.len());
            let data: Vec<u8> = upload.parts.into_values().flat_map(|(bytes, _)| bytes).collect();
            let etag = format!("\"{}-mp\"", &hex(&Sha256::digest(&data))[..16]);
            store.objects.insert(
                key,
                StoredObject {
                    data,
                    content_type: upload.content_type,
                    etag: etag.clone(),
                    last_modified: "Wed, 23 Dec 2026 00:00:00 GMT".into(),
                    sha256_header: None,
                },
            );
            (
                200,
                format!("etag: {etag}\r\n"),
                format!(
                    "<CompleteMultipartUploadResult><ETag>{}</ETag></CompleteMultipartUploadResult>",
                    xml_escape(&etag)
                )
                .into_bytes(),
                None,
            )
        }
        "PUT" if query.contains_key("partNumber") => {
            let number: usize = query["partNumber"].parse().unwrap();
            let Some(upload) = store.uploads.get_mut(&query["uploadId"]) else {
                return (
                    404,
                    String::new(),
                    b"<?xml version=\"1.0\"?><Error><Code>NoSuchUpload</Code><Message>missing</Message></Error>"
                        .to_vec(),
                    None,
                );
            };
            let etag = format!("\"e{number}\"");
            upload.parts.insert(number, (body, etag.clone()));
            (200, format!("etag: {etag}\r\n"), Vec::new(), None)
        }
        "PUT" => {
            let (data, content_type) = match headers.get("x-amz-copy-source") {
                Some(source) => {
                    let from = percent_decode(source.strip_prefix("/bk/").unwrap());
                    let src = &store.objects[&from];
                    (src.data.clone(), src.content_type.clone())
                }
                None => (body, headers.get("content-type").cloned()),
            };
            let etag = format!("\"{}\"", &hex(&Sha256::digest(&data))[..16]);
            let sha256_header = headers.get("x-amz-content-sha256").cloned();
            store.objects.insert(
                key,
                StoredObject {
                    data,
                    content_type,
                    etag: etag.clone(),
                    last_modified: "Wed, 23 Dec 2026 00:00:00 GMT".into(),
                    sha256_header,
                },
            );
            (200, format!("etag: {etag}\r\n"), Vec::new(), None)
        }
        "DELETE" if query.contains_key("uploadId") => {
            store.uploads.remove(&query["uploadId"]);
            (204, String::new(), Vec::new(), None)
        }
        "DELETE" => {
            store.objects.remove(&key);
            (204, String::new(), Vec::new(), None)
        }
        _ => (400, String::new(), b"<Error><Code>Bad</Code></Error>".to_vec(), None),
    }
}

#[test]
fn objects_go_up_in_one_put_or_in_parts_and_are_copied_and_deleted() {
    let (client, store) = fake_s3();
    let mut small = client.upload("p/small one");
    small.write_all(b"tiny").unwrap();
    assert_eq!(small.finish().unwrap(), 4);

    let big: Vec<u8> = (0..FIRST_PART * 2 + 5).map(|i| (i % 253) as u8).collect();
    let mut upload = client.upload("p/big");
    for piece in big.chunks(1 << 20) {
        upload.write_all(piece).unwrap();
    }
    assert_eq!(upload.finish().unwrap(), big.len() as u64);
    assert_eq!(store.lock().unwrap().objects["p/big"].data, big);
    assert!(store.lock().unwrap().requests.contains(&"POST p/big".to_string()));

    let mut listed = client.list("p/").unwrap();
    listed.sort_by(|a, b| a.key.cmp(&b.key));
    assert_eq!(
        listed,
        [
            S3Object {
                key: "p/big".into(),
                size: big.len() as u64
            },
            S3Object {
                key: "p/small one".into(),
                size: 4
            },
        ]
    );
    client.copy("p/small one", "p/renamed", 4).unwrap();
    client.delete("p/small one").unwrap();
    let keys: Vec<String> = client.list("p/").unwrap().into_iter().map(|o| o.key).collect();
    assert_eq!(keys, ["p/big", "p/renamed"]);
    assert_eq!(store.lock().unwrap().objects["p/renamed"].data, b"tiny");
}

#[test]
fn an_upload_dropped_unfinished_is_aborted() {
    let (client, store) = fake_s3();
    let mut upload = client.upload("p/half");
    upload.write_all(&vec![1; FIRST_PART + 1]).unwrap();
    drop(upload);
    let store = store.lock().unwrap();
    assert!(store.uploads.is_empty());
    assert!(!store.objects.contains_key("p/half"));
}

#[test]
fn head_returns_metadata_and_none_on_404() {
    let (client, _) = fake_s3();
    assert_eq!(client.head("missing/key").unwrap(), None);

    let put = client
        .put_with_meta("docs/hello.txt", b"hello world".to_vec(), Some("text/plain"), None)
        .unwrap();
    assert_eq!(put.bytes, 11);
    assert!(put.etag.is_some());

    let meta = client.head("docs/hello.txt").unwrap().expect("object should exist");
    assert_eq!(meta.key, "docs/hello.txt");
    assert_eq!(meta.size, 11);
    assert_eq!(meta.etag, put.etag);
    assert_eq!(meta.content_type.as_deref(), Some("text/plain"));
    assert_eq!(meta.last_modified.as_deref(), Some("Wed, 23 Dec 2026 00:00:00 GMT"));
}

#[test]
fn get_range_supports_full_partial_out_of_range_and_max_bytes_cap() {
    let (client, store) = fake_s3();
    let payload: Vec<u8> = (0_u8..100).collect();
    let put = client
        .put_with_meta(
            "bin/sample.dat",
            payload.clone(),
            Some("application/octet-stream"),
            None,
        )
        .unwrap();

    // Full 200 read
    let full = client.get_range("bin/sample.dat", None, 1024).unwrap();
    assert!(!full.partial);
    assert_eq!(full.bytes, payload);
    assert_eq!(full.total_size, Some(100));
    assert_eq!(full.etag, put.etag);
    assert_eq!(full.content_type.as_deref(), Some("application/octet-stream"));
    assert!(!store.lock().unwrap().last_headers.contains_key("range"));

    // Partial 206 byte-range slice
    let slice = client.get_range("bin/sample.dat", Some((10, 24)), 1024).unwrap();
    assert!(slice.partial);
    assert_eq!(slice.bytes, payload[10..=24]);
    assert_eq!(slice.total_size, Some(100));
    assert_eq!(slice.content_range.as_deref(), Some("bytes 10-24/100"));
    assert_eq!(
        store.lock().unwrap().last_headers.get("range").map(String::as_str),
        Some("bytes=10-24")
    );

    // 416 Range Not Satisfiable
    let out_of_range = client.get_range("bin/sample.dat", Some((200, 210)), 1024).unwrap_err();
    assert_eq!(error_kind(&out_of_range), S3ErrorKind::RangeNotSatisfiable);
    assert_eq!(error_status(&out_of_range), Some(416));

    // Inverted range rejected before network
    let inverted = client.get_range("bin/sample.dat", Some((30, 10)), 1024).unwrap_err();
    assert_eq!(error_kind(&inverted), S3ErrorKind::RangeNotSatisfiable);

    // Hard memory cap enforced on full read and range read
    let too_big_full = client.get_range("bin/sample.dat", None, 50).unwrap_err();
    assert!(too_big_full.to_string().contains("max_bytes"), "{too_big_full}");
    let too_big_range = client.get_range("bin/sample.dat", Some((0, 60)), 50).unwrap_err();
    assert!(too_big_range.to_string().contains("max_bytes"), "{too_big_range}");
}

#[test]
fn put_with_meta_verifies_sha256_and_sends_headers() {
    let (client, store) = fake_s3();
    let data = b"checksummed payload".to_vec();
    let good_sha = hex(&Sha256::digest(&data));

    // Mismatched SHA-256 fails locally before any HTTP request
    let bad = client
        .put_with_meta(
            "chk/fail",
            data.clone(),
            Some("application/octet-stream"),
            Some(&"0".repeat(64)),
        )
        .unwrap_err();
    assert_eq!(error_kind(&bad), S3ErrorKind::ChecksumMismatch);
    assert!(store.lock().unwrap().requests.is_empty());

    // Valid SHA-256 uploads with Content-Type and x-amz-content-sha256
    let ok = client
        .put_with_meta("chk/ok", data, Some("application/json"), Some(&good_sha))
        .unwrap();
    assert_eq!(ok.bytes, 19);
    assert!(ok.etag.is_some());
    let stored = store.lock().unwrap();
    let obj = &stored.objects["chk/ok"];
    assert_eq!(obj.content_type.as_deref(), Some("application/json"));
    assert_eq!(obj.sha256_header.as_deref(), Some(good_sha.as_str()));
}

#[test]
fn resumable_multipart_upload_lists_parts_across_restart_and_completes() {
    let (client, store) = fake_s3();
    store.lock().unwrap().list_parts_page_size = Some(1);

    let upload_id = client.create_multipart("mp/video.bin", Some("video/mp4")).unwrap();
    let part1_data = b"first-part-bytes-".to_vec();
    let part1_sha = hex(&Sha256::digest(&part1_data));
    let part1 = client
        .upload_part("mp/video.bin", &upload_id, 1, part1_data.clone(), Some(&part1_sha))
        .unwrap();
    assert_eq!(part1.part_number, 1);
    assert_eq!(part1.size, part1_data.len() as u64);

    // Simulated restart: a fresh client with the same config resumes by calling list_parts
    let resumed_client = S3Client::new(client.config().clone()).max_attempts(1);
    let listed_before = resumed_client.list_parts("mp/video.bin", &upload_id).unwrap();
    assert_eq!(listed_before, vec![part1.clone()]);

    let part2_data = b"second-part-bytes-".to_vec();
    let part3_data = b"third-part-tail".to_vec();
    let part2 = resumed_client
        .upload_part("mp/video.bin", &upload_id, 2, part2_data.clone(), None)
        .unwrap();
    let part3 = resumed_client
        .upload_part("mp/video.bin", &upload_id, 3, part3_data.clone(), None)
        .unwrap();

    // Paginated list_parts (page_size = 1) returns all 3 parts
    let listed_all = resumed_client.list_parts("mp/video.bin", &upload_id).unwrap();
    assert_eq!(listed_all, vec![part1, part2, part3]);

    let completed = resumed_client
        .complete_multipart("mp/video.bin", &upload_id, &listed_all)
        .unwrap();
    let mut expected = Vec::new();
    expected.extend_from_slice(&part1_data);
    expected.extend_from_slice(&part2_data);
    expected.extend_from_slice(&part3_data);
    assert_eq!(completed.bytes, expected.len() as u64);
    assert!(completed.etag.is_some());

    let fetched = resumed_client.get_range("mp/video.bin", None, 4096).unwrap();
    assert_eq!(fetched.bytes, expected);
    assert_eq!(fetched.content_type.as_deref(), Some("video/mp4"));
}

#[test]
fn abort_multipart_cleans_up_orphaned_upload() {
    let (client, _) = fake_s3();
    let upload_id = client.create_multipart("mp/aborted.bin", None).unwrap();
    client
        .upload_part("mp/aborted.bin", &upload_id, 1, b"orphan".to_vec(), None)
        .unwrap();
    assert_eq!(client.list_parts("mp/aborted.bin", &upload_id).unwrap().len(), 1);

    client.abort_multipart("mp/aborted.bin", &upload_id).unwrap();
    let err = client.list_parts("mp/aborted.bin", &upload_id).unwrap_err();
    assert_eq!(error_kind(&err), S3ErrorKind::NotFound);
    assert_eq!(error_status(&err), Some(404));
}

#[test]
fn http_errors_are_classified_into_typed_kinds() {
    let (client, store) = fake_s3();
    let cases = [
        (403, "AccessDenied", S3ErrorKind::AccessDenied),
        (404, "NoSuchKey", S3ErrorKind::NotFound),
        (412, "PreconditionFailed", S3ErrorKind::PreconditionFailed),
        (429, "SlowDown", S3ErrorKind::RateLimited),
        (500, "InternalError", S3ErrorKind::Transient),
    ];
    for (status, code, expected_kind) in cases {
        store.lock().unwrap().forced_error = Some((status, code.to_string(), "boom".to_string()));
        let err = client.get_range("any/key", None, 1024).unwrap_err();
        assert_eq!(error_kind(&err), expected_kind, "status {status} code {code}: {err}");
        assert_eq!(error_status(&err), Some(status));
        let s3_err = S3Error::from_error(&err).expect("structured S3Error should be attached");
        assert_eq!(s3_err.kind(), expected_kind);
        assert_eq!(s3_err.status_code(), Some(status));
        assert_eq!(s3_err.code(), Some(code));
    }
}

#[test]
fn a_list_goes_on_after_a_key_and_stops_at_its_limit() {
    let (client, _) = fake_s3();
    for key in ["a/1", "a/2", "a/3", "b/1"] {
        client.put_with_meta(key, b"x".to_vec(), None, None).unwrap();
    }
    let keys = |after: &str, max: usize| -> Vec<String> {
        let found = client.list_after("a/", after, max).unwrap();
        found.into_iter().map(|object| object.key).collect()
    };
    assert_eq!(keys("", 2), ["a/1", "a/2"]);
    assert_eq!(keys("a/2", 2), ["a/3"]);
    assert_eq!(client.list("a/").unwrap().len(), 3);
}

#[test]
fn an_address_that_is_refused_is_not_asked_again() {
    let (client, store) = fake_s3();
    let guarded = S3Client::new(client.config().clone()).deny_internal_addresses(true);
    let begun = std::time::Instant::now();
    let err = guarded.head("any/key").unwrap_err();
    assert!(err.to_string().contains("internal address"), "{err}");
    assert_eq!(error_kind(&err), S3ErrorKind::Other);
    assert!(begun.elapsed() < Duration::from_secs(3), "no wait for another attempt");
    assert!(store.lock().unwrap().requests.is_empty());
}
