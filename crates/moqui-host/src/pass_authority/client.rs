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

//! A PASS frontend's calls to its authority over gRPC (plans/archive/Edge-Node.md §5.5): the `moqui_core::pass_authority`
//! sender behind scripts' `ec.service.passAuthority(endpoint)`, on the host's runtime.
//! - `grpc://host:port` and `grpcs://host:port`: the authority's gRPC listener, plain HTTP/2 or TLS (WebPKI roots,
//!   ALPN h2), one connection per endpoint kept and dialed again when it closes; the client is `pass@client-id`, its
//!   secret `pass@client-secret` in the metadata.
//! - `edge:`: on an edge node, a local node down the link: the pairing whose Configure names the call's site, else the
//!   only one linked (`EdgeServer::pass_link`, plans/archive/Edge-Node2.md §4.1); "local node offline" at once while that
//!   link is down. Of the pairing's pool, the member the session handle hashes to while a sign-in is in progress, else
//!   the one with the fewest calls in flight (§4.4); a call that times out or loses its connection counts toward
//!   setting its member aside.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use moqui_core::pass_authority::{Call, Download, PassError, PassSender, Reply, UploadFile};
use moqui_lib::error::Error;
use moqui_lib::sync::lock;

use super::proto::pass_authority_client::PassAuthorityClient;
use super::proto::{download_part, upload_part, UploadPart};
use crate::edge_link::accept::Picked;
use crate::grpc_client::{DialError, H2Channel, H2Send};

/// A call, an upload, and each part of a download wait at most this long, as the REST adapter's calls.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// Dialing a direct endpoint, TCP and TLS.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// An upload's chunk.
const CHUNK: usize = 64 * 1024;

type AuthorityClient = PassAuthorityClient<H2Channel>;

/// Where a call goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Endpoint {
    Direct { host: String, port: u16, tls: bool },
    Edge,
}

/// `grpc://host:port`, `grpcs://host:port` (port 4317 when left out) or `edge:`.
pub(crate) fn parse_endpoint(endpoint: &str) -> Result<Endpoint, Error> {
    let text = endpoint.trim();
    if text == "edge:" {
        return Ok(Endpoint::Edge);
    }
    let (rest, tls) = match (text.strip_prefix("grpcs://"), text.strip_prefix("grpc://")) {
        (Some(rest), _) => (rest, true),
        (None, Some(rest)) => (rest, false),
        _ => {
            return Err(Error::new(format!(
                "{text} is not a PASS authority endpoint (grpc://host:port, grpcs://host:port or edge:)"
            )))
        }
    };
    let authority: http::uri::Authority = rest
        .trim_end_matches('/')
        .parse()
        .map_err(|_| Error::new(format!("{text} has no host")))?;
    let host = authority
        .host()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    if host.is_empty() {
        return Err(Error::new(format!("{text} has no host")));
    }
    Ok(Endpoint::Direct {
        host,
        port: authority.port_u16().unwrap_or(4317),
        tls,
    })
}

/// The sender, with its direct connections by endpoint.
#[derive(Default)]
pub(crate) struct Sender {
    direct: Arc<Mutex<HashMap<String, H2Send>>>,
}

/// A request with the direct client's metadata.
fn request<T>(message: T, endpoint: &Endpoint) -> Result<tonic::Request<T>, Error> {
    let mut request = tonic::Request::new(message);
    request.set_timeout(CALL_TIMEOUT);
    if matches!(endpoint, Endpoint::Direct { .. }) {
        let get = |name: &str| moqui_core::context::conf_env::setting_or_property(name);
        secret_may_go_to(
            endpoint,
            &get("pass@backend-grpc-url"),
            &get("pass@backend-url"),
            get("pass@backend-insecure").trim() == "true",
        )?;
        let (id, secret) = direct_client();
        if id.is_empty() || secret.is_empty() {
            return Err(Error::new(
                "pass@client-id and pass@client-secret must be set to call a gRPC authority",
            ));
        }
        let metadata = request.metadata_mut();
        for (name, value) in [("x-pass-client", id), ("x-pass-client-secret", secret)] {
            let value = value
                .parse()
                .map_err(|_| Error::new(format!("{name} is not a valid metadata value")))?;
            metadata.insert(name, value);
        }
    }
    Ok(request)
}

/// Whether the client's secret may be sent to `endpoint` (SEC-OUT-83): only to the authority the settings name,
/// `pass@backend-grpc-url` (`grpc_url`), or with none the host of `pass@backend-url` (`backend_url`) on the gRPC
/// listener's default port, as mr-pass's Transport derives it; and in clear text (`grpc://`) only to this machine's
/// loopback unless `pass@backend-insecure` is true. The endpoint is the script's, so the check is here, in the sender,
/// not only in the script that chose it.
pub(crate) fn secret_may_go_to(
    endpoint: &Endpoint,
    grpc_url: &str,
    backend_url: &str,
    insecure: bool,
) -> Result<(), Error> {
    let Endpoint::Direct { host, port, tls } = endpoint else {
        return Ok(());
    };
    let configured = if grpc_url.trim().is_empty() {
        backend_url.trim().parse::<http::Uri>().ok().and_then(|uri| {
            let tls = match uri.scheme_str()? {
                "https" => true,
                "http" => false,
                _ => return None,
            };
            let host = uri.host()?.trim_start_matches('[').trim_end_matches(']').to_string();
            Some(Endpoint::Direct { host, port: 4317, tls })
        })
    } else {
        parse_endpoint(grpc_url).ok()
    };
    let named = matches!(&configured, Some(Endpoint::Direct { host: to, port: at, tls: secure })
        if to.eq_ignore_ascii_case(host) && at == port && secure == tls);
    if !named {
        return Err(Error::new(format!(
            "the PASS client secret goes only to the authority pass@backend-grpc-url (or pass@backend-url) names, \
             not to {host}:{port}"
        )));
    }
    if !tls && !insecure && !moqui_lib::net::loopback_host(host) {
        return Err(Error::new(format!(
            "grpc://{host}:{port} would send the PASS client secret in clear text to another host: use grpcs://, or \
             set pass@backend-insecure to true"
        )));
    }
    Ok(())
}

/// `pass@client-id` and `pass@client-secret`.
fn direct_client() -> (String, String) {
    let get = |name: &str| moqui_core::context::conf_env::setting_or_property(name);
    (get("pass@client-id"), get("pass@client-secret"))
}

/// A transport failure, with the gRPC status's message.
fn failed(status: &tonic::Status) -> Error {
    Error::new(format!(
        "the PASS authority call failed: {} ({:?})",
        status.message(),
        status.code()
    ))
}

impl Sender {
    /// Let go of the kept direct connections: each closes once no call is using it.
    pub(crate) fn close(&self) {
        lock(&self.direct).clear();
    }

    /// A client for `endpoint`: the kept connection, dialed again when it has closed; or the edge node's down
    /// connection.
    async fn client(
        direct: Arc<Mutex<HashMap<String, H2Send>>>,
        endpoint: &Endpoint,
        link: Option<H2Send>,
    ) -> Result<AuthorityClient, Error> {
        let (send, origin) = match endpoint {
            Endpoint::Edge => {
                let send = link.ok_or_else(|| Error::new("edge: names no link"))?;
                (send, crate::edge_link::origin())
            }
            Endpoint::Direct { host, port, tls } => {
                let key = format!("{}://{host}:{port}", if *tls { "https" } else { "http" });
                let kept = lock(&direct).get(&key).filter(|send| !send.is_closed()).cloned();
                let send = match kept {
                    Some(send) => send,
                    None => {
                        let send = dial(host, *port, *tls).await?;
                        lock(&direct).insert(key.clone(), send.clone());
                        send
                    }
                };
                let origin: http::Uri = key.parse().map_err(|_| Error::new(format!("{key} is not a URI")))?;
                (send, origin)
            }
        };
        Ok(PassAuthorityClient::with_origin(H2Channel(send), origin)
            .max_decoding_message_size(super::MAX_MESSAGE)
            .max_encoding_message_size(super::MAX_MESSAGE))
    }
}

/// For `edge:`, the member of the local node's pool that is the authority of `call`'s site (`EdgeServer::pass_link`),
/// read on the caller's thread before the call goes to the runtime, counted in flight until it drops; none for a
/// direct endpoint.
fn edge_link(endpoint: &Endpoint, call: &Call) -> Result<Option<Picked>, Error> {
    if *endpoint != Endpoint::Edge {
        return Ok(None);
    }
    let server = crate::edge_link::hook::edge_server().ok_or_else(|| {
        Error::new(format!(
            "{}: this is not a running edge node, so edge: names no local node",
            moqui_core::edge::OFFLINE
        ))
    })?;
    let picked = server.pass_link(&call.site_id, &call.session_handle)?;
    server.count_member("moqui.edgelink.requests", "pass", &picked.node, &picked.member);
    Ok(Some(picked))
}

/// Count a call's first answer on its member (plans/archive/Edge-Node2.md §4.4, health): a time-out or a lost connection
/// counts toward setting it aside, any answer (a refusal too) clears its count.
fn note<T>(link: Option<&Picked>, answered: &Result<Result<T, tonic::Status>, tokio::time::error::Elapsed>) {
    let (Some(picked), Some(server)) = (link, crate::edge_link::hook::edge_server()) else {
        return;
    };
    match answered {
        Ok(Err(status)) if crate::edge_link::accept::lost(status) => server.failed(picked, "pass"),
        Ok(_) => server.succeeded(picked),
        Err(_) => server.failed(picked, "pass"),
    }
}

/// An HTTP/2 connection to a direct endpoint, its driver on the runtime.
async fn dial(host: &str, port: u16, tls: bool) -> Result<H2Send, Error> {
    let tls = if tls {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|err| Error::new(format!("PASS authority TLS: {err}")))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.alpn_protocols = vec![b"h2".to_vec()];
        let name = rustls::pki_types::ServerName::try_from(host.to_string())
            .map_err(|_| Error::new(format!("{host} is not a host name")))?;
        Some((Arc::new(config), name))
    } else {
        None
    };
    crate::grpc_client::dial(crate::grpc_client::Dial {
        what: "the PASS authority",
        host,
        port,
        tls,
        timeout: CONNECT_TIMEOUT,
        keep_alive: Duration::from_secs(30),
        keep_alive_timeout: Duration::from_secs(20),
    })
    .await
    .map_err(|err| match err {
        DialError::NotH2 => Error::new(format!("the PASS authority at {host}:{port} does not take gRPC: {err}")),
        DialError::Failed(message) => Error::new(message),
    })
}

impl PassSender for Sender {
    fn names_site(&self, endpoint: &str, site: &str) -> bool {
        if !matches!(parse_endpoint(endpoint), Ok(Endpoint::Edge)) {
            return false;
        }
        crate::edge_link::hook::edge_server().is_some_and(|server| server.names_pass_site(site))
    }

    fn call(&self, endpoint: &str, mut call: Call) -> Result<Reply, Error> {
        let endpoint = parse_endpoint(endpoint)?;
        let link = edge_link(&endpoint, &call)?;
        let direct = Arc::clone(&self.direct);
        crate::edge::block_on(async move {
            call.client_id = direct_client_id(&endpoint);
            let mut client = Sender::client(direct, &endpoint, link.as_ref().map(|picked| picked.send.clone())).await?;
            let request = request(super::call_message(&call), &endpoint)?;
            let answer = tokio::time::timeout(CALL_TIMEOUT, client.call(request)).await;
            note(link.as_ref(), &answer);
            let answer = answer
                .map_err(|_| Error::new("the PASS authority did not answer in time"))?
                .map_err(|status| failed(&status))?;
            Ok(super::reply_from(answer.into_inner()))
        })?
    }

    fn upload(&self, endpoint: &str, mut call: Call, file: UploadFile) -> Result<Reply, Error> {
        let endpoint = parse_endpoint(endpoint)?;
        let link = edge_link(&endpoint, &call)?;
        let direct = Arc::clone(&self.direct);
        crate::edge::block_on(async move {
            call.client_id = direct_client_id(&endpoint);
            let mut client = Sender::client(direct, &endpoint, link.as_ref().map(|picked| picked.send.clone())).await?;
            let length = file.bytes.len() as u64;
            let mut parts = vec![
                UploadPart {
                    part: Some(upload_part::Part::Call(super::call_message(&call))),
                },
                UploadPart {
                    part: Some(upload_part::Part::File(super::proto::UploadFile {
                        filename: file.filename,
                        content_type: file.content_type,
                        length,
                    })),
                },
            ];
            for chunk in file.bytes.chunks(CHUNK) {
                parts.push(UploadPart {
                    part: Some(upload_part::Part::Chunk(chunk.to_vec())),
                });
            }
            let request = request(futures_util::stream::iter(parts), &endpoint)?;
            let answer = tokio::time::timeout(CALL_TIMEOUT, client.upload(request)).await;
            note(link.as_ref(), &answer);
            let answer = answer
                .map_err(|_| Error::new("the PASS authority did not answer in time"))?
                .map_err(|status| failed(&status))?;
            Ok(super::reply_from(answer.into_inner()))
        })?
    }

    fn download(&self, endpoint: &str, mut call: Call) -> Result<Result<Download, PassError>, Error> {
        let endpoint = parse_endpoint(endpoint)?;
        let link = edge_link(&endpoint, &call)?;
        let direct = Arc::clone(&self.direct);
        let operation = call.operation.clone();
        let opened = crate::edge::block_on(async move {
            call.client_id = direct_client_id(&endpoint);
            let mut client = Sender::client(direct, &endpoint, link.as_ref().map(|picked| picked.send.clone())).await?;
            let request = request(super::call_message(&call), &endpoint)?;
            let stream = tokio::time::timeout(CALL_TIMEOUT, client.download(request)).await;
            note(link.as_ref(), &stream);
            let mut stream = stream
                .map_err(|_| Error::new("the PASS authority did not answer in time"))?
                .map_err(|status| failed(&status))?
                .into_inner();
            let first = tokio::time::timeout(CALL_TIMEOUT, stream.message())
                .await
                .map_err(|_| Error::new("the PASS authority did not answer in time"))?
                .map_err(|status| failed(&status))?
                .and_then(|part| part.part);
            Ok::<_, Error>((first, stream))
        })??;
        let meta = match opened.0 {
            Some(download_part::Part::Meta(meta)) => meta,
            Some(download_part::Part::Error(error)) => return Ok(Err(super::error_from(error))),
            _ => return Err(Error::new("the PASS authority's download began with no metadata")),
        };
        let (sender, receiver) = tokio::sync::mpsc::channel(8);
        let mut stream = opened.1;
        crate::edge::handle().spawn(async move {
            loop {
                let next = match tokio::time::timeout(CALL_TIMEOUT, stream.message()).await {
                    Ok(Ok(Some(part))) => match part.part {
                        Some(download_part::Part::Chunk(chunk)) => Ok(Bytes::from(chunk)),
                        _ => Err("the PASS authority sent a download part out of place".to_string()),
                    },
                    Ok(Ok(None)) => return,
                    Ok(Err(status)) => Err(failed(&status).message().to_string()),
                    Err(_) => Err("the PASS authority's download stalled".to_string()),
                };
                let stop = next.is_err();
                if sender.send(next).await.is_err() || stop {
                    return;
                }
            }
        });
        Ok(Ok(Download {
            meta: super::meta_from(meta, &operation),
            reader: Box::new(ChannelReader {
                receiver,
                current: Bytes::new(),
            }),
        }))
    }
}

/// The client id a direct call names in its message too; none on the link.
fn direct_client_id(endpoint: &Endpoint) -> String {
    match endpoint {
        Endpoint::Direct { .. } => direct_client().0,
        Endpoint::Edge => String::new(),
    }
}

/// A download's bytes as they arrive, for a reader on a blocking thread (a streamed response's, or a script's
/// `bytes()`).
struct ChannelReader {
    receiver: tokio::sync::mpsc::Receiver<Result<Bytes, String>>,
    current: Bytes,
}

impl Read for ChannelReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.current.is_empty() {
            match self.receiver.blocking_recv() {
                Some(Ok(chunk)) => self.current = chunk,
                Some(Err(message)) => return Err(std::io::Error::other(message)),
                None => return Ok(0),
            }
        }
        let count = buf.len().min(self.current.len());
        buf[..count].copy_from_slice(&self.current.split_to(count));
        Ok(count)
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
