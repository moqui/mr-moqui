use super::*;

#[test]
fn receiver_refusals_are_the_matching_grpc_status() {
    for (code, expected) in [
        (401, tonic::Code::Unauthenticated),
        (429, tonic::Code::ResourceExhausted),
        (413, tonic::Code::ResourceExhausted),
        (503, tonic::Code::Unavailable),
        (400, tonic::Code::InvalidArgument),
        (404, tonic::Code::Unimplemented),
        (500, tonic::Code::Internal),
    ] {
        let status = status(Refusal::new(code, format!("refused {code}")));
        assert_eq!(status.code(), expected, "{code}");
        assert_eq!(status.message(), format!("refused {code}"));
    }
    let shed = status(Refusal::shed(7));
    assert_eq!(shed.code(), tonic::Code::Unavailable);
    assert_eq!(shed.metadata().get("retry-after").unwrap(), "7");
    assert_eq!(
        shed.metadata().get(crate::shed::OVERLOAD_HEADER).unwrap(),
        crate::shed::OVERLOAD_VALUE
    );
}

#[test]
fn the_key_comes_from_api_key_or_a_bearer_authorization() {
    let mut metadata = tonic::metadata::MetadataMap::new();
    assert_eq!(token(&metadata), "");
    metadata.insert("authorization", "Basic abc".parse().unwrap());
    assert_eq!(token(&metadata), "");
    metadata.insert("authorization", "Bearer mqi_one".parse().unwrap());
    assert_eq!(token(&metadata), "mqi_one");
    metadata.insert("api_key", "mqi_two".parse().unwrap());
    assert_eq!(token(&metadata), "mqi_two");
}

/// An inner service that must not be reached: the key is checked before the message is read.
#[derive(Clone)]
struct Unreached;

impl tonic::server::NamedService for Unreached {
    const NAME: &'static str = "test.Unreached";
}

impl tonic::codegen::Service<http::Request<tonic::body::Body>> for Unreached {
    type Response = http::Response<tonic::body::Body>;
    type Error = std::convert::Infallible;
    type Future = tonic::codegen::BoxFuture<Self::Response, Self::Error>;

    fn poll_ready(&mut self, _cx: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, _request: http::Request<tonic::body::Body>) -> Self::Future {
        panic!("the message was read before the key was checked");
    }
}

/// The gRPC status `KeyFirst` answers a call with no key, its receiver's conf `receiver`.
fn answer_without_a_key(receiver: &str) -> tonic::Code {
    use tonic::codegen::Service as _;
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(&format!(
        "<moqui-conf><telemetry>{receiver}</telemetry></moqui-conf>"
    ));
    let mut service = KeyFirst::new(Unreached, context.factory());
    assert_eq!(
        <KeyFirst<Unreached> as tonic::server::NamedService>::NAME,
        "test.Unreached"
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let response = runtime
        .block_on(service.call(http::Request::new(tonic::body::Body::empty())))
        .unwrap();
    tonic::Status::from_header_map(response.headers())
        .expect("a gRPC status")
        .code()
}

/// SEC-TLS-17: a request with no key is refused by `KeyFirst` before the service that decodes its message is called,
/// as the matching gRPC status in the response's headers; the service keeps its name for the router.
#[test]
fn a_request_without_a_key_is_refused_before_its_message_is_read() {
    assert_eq!(
        answer_without_a_key(r#"<receiver grpc-enabled="true"/>"#),
        tonic::Code::Unauthenticated
    );
}

/// While the receiver's gRPC switch, or the receiver's own, is off, a call is answered as one for no such service
/// before anything else (plans/archive/Runtime-Config.md §3.8): the services are mounted always and read the switches on each
/// call.
#[test]
fn a_call_while_the_receiver_is_off_is_unimplemented() {
    for receiver in [
        r#"<receiver grpc-enabled="false"/>"#,
        r#"<receiver enabled="false" grpc-enabled="true"/>"#,
        "",
    ] {
        assert_eq!(answer_without_a_key(receiver), tonic::Code::Unimplemented, "{receiver}");
    }
}

/// A call's message is read whole when it arrives in time, and the wait for it ends at its limit.
#[tokio::test]
async fn a_message_has_a_limited_time_to_arrive() {
    let wait = std::time::Duration::from_millis(20);
    let read = |message: axum::body::Body| {
        let arriving = Arriving::within(tonic::body::Body::new(message), wait);
        axum::body::to_bytes(axum::body::Body::new(arriving), 1024)
    };
    assert_eq!(read("message".into()).await.unwrap(), "message");
    let waiting = futures_util::stream::pending::<Result<axum::body::Bytes, Status>>();
    assert!(read(axum::body::Body::from_stream(waiting)).await.is_err());
}
