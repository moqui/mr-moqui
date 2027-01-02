//! The OTLP/gRPC receiver (plans/archive/Monitoring.md, Ingest): the trace, logs and metrics collector services on
//! tonic, on the webroot grpc-listen-port (4317 by default), opened while `grpc-enabled="true"` and the webroot's
//! grpc-listen-enabled is true, and on the HTTPS listener over HTTP/2; each call reads the switches
//! (plans/archive/Runtime-Config.md §3.8). It shares the
//! HTTP receiver's ingest keys, rate limit, concurrency budget, decoder and queue (`receiver.rs`); a refusal is the
//! matching gRPC status. The services are routes of the host's gRPC listener (`crate::grpc_listen`), which serves TLS
//! with the HTTPS listener's certificates (ALPN h2), else plain h2c, and admits each connection by the edge guard as
//! for HTTP. Each service is wrapped in [`KeyFirst`], which checks the request's key before tonic reads its message
//! (SEC-TLS-17).
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::telemetry::ingest::Signal;
use opentelemetry_proto::tonic::collector::logs::v1::logs_service_server::{LogsService, LogsServiceServer};
use opentelemetry_proto::tonic::collector::logs::v1::{
    ExportLogsPartialSuccess, ExportLogsServiceRequest, ExportLogsServiceResponse,
};
use opentelemetry_proto::tonic::collector::metrics::v1::metrics_service_server::{
    MetricsService, MetricsServiceServer,
};
use opentelemetry_proto::tonic::collector::metrics::v1::{
    ExportMetricsPartialSuccess, ExportMetricsServiceRequest, ExportMetricsServiceResponse,
};
use opentelemetry_proto::tonic::collector::trace::v1::trace_service_server::{TraceService, TraceServiceServer};
use opentelemetry_proto::tonic::collector::trace::v1::{
    ExportTracePartialSuccess, ExportTraceServiceRequest, ExportTraceServiceResponse,
};
use tonic::codec::CompressionEncoding;
use tonic::{Request, Response, Status};

use super::receiver::{self, Refusal};

/// A conf setting by element path and attribute, expanded and trimmed: [`ExecutionContextFactory::conf_setting`], or
/// the merged conf node before the factory is built (the port check, `crate::port_check`).
pub(crate) type Setting<'a> = &'a dyn Fn(&str, &str) -> String;

/// Whether the OTLP/gRPC receiver is on by `setting`: `<telemetry><receiver grpc-enabled="true">` with the receiver
/// enabled, as `moqui_core::listeners::carried::OTLP_GRPC` reads them.
pub(crate) fn enabled_by(setting: Setting) -> bool {
    setting("telemetry/receiver", "grpc-enabled") == "true" && setting("telemetry/receiver", "enabled") != "false"
}

/// `routes` with the collector services, held to the receiver's `body-limit`, each behind [`KeyFirst`].
pub(crate) fn add_routes(
    routes: tonic::service::Routes,
    factory: &Arc<ExecutionContextFactory>,
) -> tonic::service::Routes {
    let limit = receiver::body_limit(factory);
    let otlp = Arc::new(Otlp {
        factory: Arc::clone(factory),
    });
    routes
        .add_service(KeyFirst::new(
            TraceServiceServer::from_arc(Arc::clone(&otlp))
                .accept_compressed(CompressionEncoding::Gzip)
                .max_decoding_message_size(limit),
            factory,
        ))
        .add_service(KeyFirst::new(
            LogsServiceServer::from_arc(Arc::clone(&otlp))
                .accept_compressed(CompressionEncoding::Gzip)
                .max_decoding_message_size(limit),
            factory,
        ))
        .add_service(KeyFirst::new(
            MetricsServiceServer::from_arc(otlp)
                .accept_compressed(CompressionEncoding::Gzip)
                .max_decoding_message_size(limit),
            factory,
        ))
}

/// A collector service behind the ingest key's check (SEC-TLS-17): the key in the request's headers is authorized,
/// with one of the receiver's permits, before the inner service reads and decodes the message, so a made-up key costs
/// no decode of a message up to `body-limit` and is refused within the concurrency budget. The [`receiver::Authorized`]
/// goes to the service in the request's extensions and holds its permit until the request is done; the message has
/// [`receiver::BODY_WAIT`] to arrive. A refused key is a
/// failed sign-in of its client ([`receiver::note_refusal`]). While the receiver's switches are off, read on each call,
/// a call is answered as one for no such service (`UNIMPLEMENTED`, as tonic's routes answer it) before anything else
/// (plans/archive/Runtime-Config.md §3.8): the services are mounted always.
#[derive(Clone)]
pub(crate) struct KeyFirst<S> {
    inner: S,
    factory: Arc<ExecutionContextFactory>,
    /// The carried services' switches, kept so a call does not look them up.
    switches: Arc<crate::http::carried::Switches>,
}

impl<S> KeyFirst<S> {
    pub(crate) fn new(inner: S, factory: &Arc<ExecutionContextFactory>) -> Self {
        Self {
            inner,
            factory: Arc::clone(factory),
            switches: crate::http::carried::switches(factory),
        }
    }
}

impl<S: tonic::server::NamedService> tonic::server::NamedService for KeyFirst<S> {
    const NAME: &'static str = S::NAME;
}

impl<S> tonic::codegen::Service<http::Request<tonic::body::Body>> for KeyFirst<S>
where
    S: tonic::codegen::Service<
            http::Request<tonic::body::Body>,
            Response = http::Response<tonic::body::Body>,
            Error = std::convert::Infallible,
        > + Clone
        + Send
        + 'static,
    S::Future: Send + 'static,
{
    type Response = http::Response<tonic::body::Body>;
    type Error = std::convert::Infallible;
    type Future = tonic::codegen::BoxFuture<Self::Response, Self::Error>;

    fn poll_ready(&mut self, cx: &mut std::task::Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut request: http::Request<tonic::body::Body>) -> Self::Future {
        // the service made ready serves this call; a fresh clone waits for the next
        let ready = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, ready);
        let factory = Arc::clone(&self.factory);
        let switches = Arc::clone(&self.switches);
        Box::pin(async move {
            if !switches.serves(&factory, crate::http::carried::Carried::OtlpGrpc) {
                return Ok(Status::unimplemented("").into_http());
            }
            if receiver::receiver_enabled(&factory) {
                let token = token(&tonic::metadata::MetadataMap::from_headers(request.headers().clone()));
                let declared_bytes = request
                    .headers()
                    .get("content-length")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let caller = request.extensions().get::<crate::grpc_listen::Caller>().cloned();
                let token_given = !token.is_empty();
                let from = caller.as_ref().map(|caller| (&*caller.guard, caller.client));
                match receiver::authorize(&factory, token, declared_bytes, from).await {
                    Ok(authorized) => {
                        request.extensions_mut().insert(Arc::new(authorized));
                    }
                    Err(refusal) => {
                        if let Some(caller) = &caller {
                            receiver::note_refusal(&caller.guard, caller.client, token_given, &refusal);
                        }
                        return Ok(status(refusal).into_http());
                    }
                }
            }
            let request = request.map(|body| tonic::body::Body::new(Arriving::within(body, receiver::BODY_WAIT)));
            inner.call(request).await
        })
    }
}

/// A call's message as it arrives, which fails with `DEADLINE_EXCEEDED` when it has not ended by a deadline, so a call
/// gives its permit back as an OTLP/HTTP request does.
struct Arriving {
    body: tonic::body::Body,
    deadline: Pin<Box<tokio::time::Sleep>>,
}

impl Arriving {
    fn within(body: tonic::body::Body, wait: std::time::Duration) -> Self {
        Self {
            body,
            deadline: Box::pin(tokio::time::sleep(wait)),
        }
    }
}

impl hyper::body::Body for Arriving {
    type Data = <tonic::body::Body as hyper::body::Body>::Data;
    type Error = Status;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Status>>> {
        match Pin::new(&mut self.body).poll_frame(cx) {
            Poll::Pending => self
                .deadline
                .as_mut()
                .poll(cx)
                .map(|()| Some(Err(Status::deadline_exceeded("the message took too long to arrive")))),
            ready => ready,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.body.size_hint()
    }
}

struct Otlp {
    factory: Arc<ExecutionContextFactory>,
}

impl Otlp {
    /// Decode the message of a request whose key [`KeyFirst`] authorized through its serde form, as the HTTP receiver
    /// does a protobuf body. tonic has decoded the message, held to `body-limit` by `max_decoding_message_size`, after
    /// the key was checked.
    async fn receive<T: prost::Message + 'static>(
        &self,
        signal: Signal,
        request: Request<T>,
        to_json: fn(&T) -> serde_json::Result<serde_json::Value>,
    ) -> Result<(u64, String), Status> {
        if !receiver::receiver_enabled(&self.factory) {
            return Err(Status::unimplemented("the telemetry receiver is disabled"));
        }
        // KeyFirst puts it there: a service reached without it is not this receiver's
        let Some(authorized) = request.extensions().get::<Arc<receiver::Authorized>>().cloned() else {
            return Err(Status::unauthenticated("an ingest key is required"));
        };
        let message = request.into_inner();
        // the message's whole size counts for the key, as a body's does over HTTP
        let extra_bytes = (message.encoded_len() as u64).saturating_sub(authorized.declared_bytes);
        let username = authorized.username.clone();
        receiver::run_as(&self.factory, username, move |factory, ec| {
            receiver::record_bytes(factory, &authorized.key, extra_bytes);
            let json =
                to_json(&message).map_err(|error| Refusal::new(400, format!("OTLP normalization failed: {error}")))?;
            let answer = receiver::enqueue(factory, &authorized.source, authorized.client_only, |decoder| {
                Ok(decoder.decode_value(signal, &json, &authorized.key, &authorized.source))
            })?;
            receiver::touch_key(factory, ec, &authorized.key);
            Ok(answer)
        })
        .await
        .map_err(status)
    }
}

/// The key, from `authorization: Bearer` or `api_key`, as the HTTP receiver takes it.
fn token(metadata: &tonic::metadata::MetadataMap) -> String {
    let text = |name: &str| metadata.get(name).and_then(|value| value.to_str().ok());
    text("api_key")
        .or_else(|| text("authorization").and_then(|value| value.strip_prefix("Bearer ")))
        .unwrap_or("")
        .to_owned()
}

/// The gRPC status for an HTTP receiver refusal, carrying `retry-after` and `x-moqui-overload` metadata when set.
pub(crate) fn status(refusal: Refusal) -> Status {
    let mut out = match refusal.status {
        401 => Status::unauthenticated(refusal.message),
        413 | 429 => Status::resource_exhausted(refusal.message),
        503 => Status::unavailable(refusal.message),
        400 | 415 => Status::invalid_argument(refusal.message),
        404 => Status::unimplemented(refusal.message),
        _ => Status::internal(refusal.message),
    };
    if let Some(seconds) = refusal.retry_after {
        if let Ok(value) = seconds.to_string().parse() {
            out.metadata_mut().insert("retry-after", value);
        }
    }
    if refusal.load_shed {
        out.metadata_mut().insert(
            crate::shed::OVERLOAD_HEADER,
            tonic::metadata::MetadataValue::from_static(crate::shed::OVERLOAD_VALUE),
        );
    }
    out
}

fn rejected(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

#[tonic::async_trait]
impl TraceService for Otlp {
    async fn export(
        &self,
        request: Request<ExportTraceServiceRequest>,
    ) -> Result<Response<ExportTraceServiceResponse>, Status> {
        let (count, error_message) = self
            .receive(Signal::Traces, request, |message| serde_json::to_value(message))
            .await?;
        Ok(Response::new(ExportTraceServiceResponse {
            partial_success: (count > 0).then(|| ExportTracePartialSuccess {
                rejected_spans: rejected(count),
                error_message,
            }),
        }))
    }
}

#[tonic::async_trait]
impl LogsService for Otlp {
    async fn export(
        &self,
        request: Request<ExportLogsServiceRequest>,
    ) -> Result<Response<ExportLogsServiceResponse>, Status> {
        let (count, error_message) = self
            .receive(Signal::Logs, request, |message| serde_json::to_value(message))
            .await?;
        Ok(Response::new(ExportLogsServiceResponse {
            partial_success: (count > 0).then(|| ExportLogsPartialSuccess {
                rejected_log_records: rejected(count),
                error_message,
            }),
        }))
    }
}

#[tonic::async_trait]
impl MetricsService for Otlp {
    async fn export(
        &self,
        request: Request<ExportMetricsServiceRequest>,
    ) -> Result<Response<ExportMetricsServiceResponse>, Status> {
        let (count, error_message) = self
            .receive(Signal::Metrics, request, |message| serde_json::to_value(message))
            .await?;
        Ok(Response::new(ExportMetricsServiceResponse {
            partial_success: (count > 0).then(|| ExportMetricsPartialSuccess {
                rejected_data_points: rejected(count),
                error_message,
            }),
        }))
    }
}

#[cfg(test)]
#[path = "grpc_tests.rs"]
mod tests;
