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

//! The carried services' switches (plans/archive/Runtime-Config.md §3.8): read from the running conf on each request, taken in
//! again by the conf-reload hook, a turn off firing the signal once; a long-lived handler's closing that ends on its
//! listener or on its switch; a streamed response cut as the switch turns off; and a request in progress dropped.

use std::time::Duration;

use axum::body::Body;
use axum::routing::get;
use moqui_core::context::ExecutionContext;

use super::*;
use crate::http::ListenLimits;

/// A factory whose conf has DAV and the webhooks on, its switches taken in as the web listeners take them. Each test
/// that sets a switch sets one no other test here sets: a set keeps a process property.
fn installed() -> (ExecutionContext, Arc<ExecutionContextFactory>) {
    let context = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><dav-server enabled="true"/><channels webhooks-enabled="true"/>
            <telemetry><receiver enabled="true"/></telemetry></moqui-conf>"#,
    );
    let factory = Arc::clone(context.factory());
    install(&factory);
    (context, factory)
}

/// A switch put back as the conf has it, and its process property cleared, however the test ends.
struct PutBack<'a>(&'a ExecutionContextFactory, &'static str);

impl Drop for PutBack<'_> {
    fn drop(&mut self) {
        let _ = moqui_core::context::conf_reload::set_many(self.0, &[(self.1, None)], false);
    }
}

/// A switch set while the server runs applies to the next request: turned off, the hook of the `routes` group fires its
/// signal once; turned on again, it serves and fires nothing. Core is told which services this host built.
#[test]
fn a_switch_set_while_running_applies_to_the_next_request_and_fires_once_as_it_turns_off() {
    let (_context, factory) = installed();
    let _put_back = PutBack(&factory, carried::DAV.selector);
    let switches = switches(&factory);
    let mut off = switches.turned_off(Carried::Dav);
    assert!(serves(&factory, Carried::Dav));
    assert_eq!(carried::built(&factory, &carried::DAV), Some(true));
    assert_eq!(carried::built(&factory, &carried::MCP), Some(cfg!(feature = "llm")));

    factory
        .set_conf_value(carried::DAV.selector, Some("false"), false)
        .unwrap();
    assert!(off.has_changed().unwrap(), "the hook fired the signal");
    off.borrow_and_update();
    assert!(!serves(&factory, Carried::Dav));
    assert!(!off.has_changed().unwrap(), "once");

    factory
        .set_conf_value(carried::DAV.selector, Some("true"), false)
        .unwrap();
    assert!(serves(&factory, Carried::Dav));
    assert!(!off.has_changed().unwrap(), "a turn on fires nothing");
}

/// A request that finds a switch off before any hook did (here the hooks are held, as a live override of Monitor ›
/// Settings runs none) fires the signal itself, once; and a request's reading from before the switch turned, taken in
/// after, is read again and does not turn it back on.
#[test]
fn a_request_that_finds_a_switch_off_first_fires_its_signal_and_a_stale_reading_is_read_again() {
    let (_context, factory) = installed();
    let _put_back = PutBack(&factory, carried::OTLP.selector);
    let switches = switches(&factory);
    let mut off = switches.turned_off(Carried::Otlp);
    assert!(switches.serves(&factory, Carried::Otlp));
    moqui_core::context::conf_reload::set_many_holding(
        &factory,
        &[(carried::OTLP.selector, Some("false"))],
        false,
        moqui_core::context::conf_schema::Group::Listeners,
    )
    .unwrap();
    assert!(!off.has_changed().unwrap(), "no hook ran");
    assert!(!switches.serves(&factory, Carried::Otlp));
    assert!(off.has_changed().unwrap(), "the request fired it");
    off.borrow_and_update();
    assert!(!switches.serves(&factory, Carried::Otlp));
    assert!(!off.has_changed().unwrap(), "still off: nothing more");
    // a request that read the switch on before it turned off is taken in after: read again, it stays off
    assert!(!switches.observe(&factory, Carried::Otlp, true));
    assert!(!switches.on[Carried::Otlp.index()].load(Ordering::Acquire));
    assert!(!off.has_changed().unwrap());
}

/// MCP, A2A and the gateway are under the LLM facade's switch as the agent runtime started, as their handlers read it,
/// whatever the running conf says after; core's rows are told the same.
#[cfg(feature = "llm")]
#[test]
fn mcp_is_off_while_the_llm_facade_started_off() {
    let context = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><llm-facade enabled="false"><mcp server-enabled="true"/></llm-facade></moqui-conf>"#,
    );
    let factory = Arc::clone(context.factory());
    install(&factory);
    assert!(carried::MCP.switched_on(&factory));
    assert!(!serves(&factory, Carried::Mcp));
    assert!(
        !carried::MCP.under_on(&factory),
        "core's rows show it under the facade as it started"
    );
    assert!(!carried::MCP.on(&factory));
}

/// An agent protocol's integration row follows its switch while the server runs, as the webhooks' does
/// (plans/archive/Runtime-Config.md RC9, RC11), so System Home says what is on now: A2A, off at the start, is on once its
/// switch is, and off again naming its switch. (The webhooks' switch is the dropped request's test's.)
#[cfg(feature = "llm")]
#[test]
fn an_agent_protocol_row_follows_its_switch() {
    use moqui_core::startup::{Section, State};
    let context = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><llm-facade enabled="true"><a2a enabled="false"/></llm-facade></moqui-conf>"#,
    );
    let factory = Arc::clone(context.factory());
    let _put_back = PutBack(&factory, carried::A2A.selector);
    install(&factory);
    let row = |name: &str| {
        moqui_core::startup::report(&factory)
            .entries()
            .into_iter()
            .find(|entry| entry.section == Section::Integration && entry.name == name)
            .map(|entry| entry.state)
    };
    assert_eq!(
        row("A2A server"),
        Some(State::off("llm-facade/a2a@enabled is not true"))
    );

    factory
        .set_conf_value(carried::A2A.selector, Some("true"), false)
        .unwrap();
    assert_eq!(row("A2A server"), Some(State::on("")));
    factory
        .set_conf_value(carried::A2A.selector, Some("false"), false)
        .unwrap();
    assert_eq!(
        row("A2A server"),
        Some(State::off("llm-facade/a2a@enabled is not true"))
    );
}

/// A long-lived handler's closing ends on its listener's closing or on its switch's turn off, whichever comes first,
/// and one taken after the listener began closing sees that as a change.
#[tokio::test]
async fn a_carried_handler_closes_with_its_listener_or_its_switch() {
    let wait = |mut closing: watch::Receiver<bool>| async move {
        tokio::time::timeout(Duration::from_secs(5), closing.wait_for(|closing| *closing))
            .await
            .expect("it closed")
            .is_ok()
    };
    let (listener, listener_rx) = watch::channel(false);
    let (switch, switch_rx) = watch::channel(0_u64);
    let by_switch = closing_with(listener_rx.clone(), switch_rx.clone());
    assert!(!*by_switch.borrow());
    switch.send_modify(|turned| *turned += 1);
    assert!(wait(by_switch).await, "the switch turned off");

    let by_listener = closing_with(listener_rx.clone(), switch.subscribe());
    listener.send(true).unwrap();
    assert!(wait(by_listener).await, "the listener closing");

    let mut late = closing_with(listener_rx, switch.subscribe());
    tokio::time::timeout(Duration::from_secs(5), late.changed())
        .await
        .expect("a change")
        .unwrap();
    assert!(*late.borrow(), "taken after the listener began closing");
}

/// A response that streams is cut, in an error, as its switch turns off; one already whole is left as it is.
#[tokio::test]
async fn a_streamed_response_is_cut_as_its_switch_turns_off() {
    let (switch, off) = watch::channel(0_u64);
    let whole = until_off(Response::new(Body::empty()), off.clone());
    assert!(whole.body().is_end_stream());
    let complete = until_off(Response::new(Body::from("all of it")), off.clone());
    let read = axum::body::to_bytes(complete.into_body(), usize::MAX).await.unwrap();
    assert_eq!(&read[..], b"all of it");

    let endless = futures_util::stream::pending::<Result<bytes::Bytes, std::io::Error>>();
    let streaming = until_off(Response::new(Body::from_stream(endless)), off);
    let reading = tokio::spawn(axum::body::to_bytes(streaming.into_body(), usize::MAX));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!reading.is_finished());
    switch.send_modify(|turned| *turned += 1);
    let read = tokio::time::timeout(Duration::from_secs(5), reading)
        .await
        .unwrap()
        .unwrap();
    assert!(read.is_err(), "cut, not complete");
}

/// A request a gated route is still working on when its switch turns off is dropped and answered 503; while the
/// switch is on the route serves as before.
#[tokio::test]
async fn a_request_in_progress_is_dropped_as_its_switch_turns_off() {
    use tower::ServiceExt as _;
    let (_context, factory) = installed();
    let _put_back = PutBack(&factory, carried::WEBHOOKS.selector);
    let (_, shutdown) = watch::channel(false);
    let state = Arc::new(HttpState {
        factory: Arc::clone(&factory),
        shutdown,
        limits: ListenLimits::defaults(),
        guard: crate::guard::tests::guard("<web-protection/>", ""),
        uploads: Arc::default(),
    });
    let app = gated(
        &state,
        Carried::Webhooks,
        Router::new()
            .route("/channels/done", get(|| async { "served" }))
            .route("/channels/wait", get(std::future::pending::<&'static str>)),
    )
    .with_state(Arc::clone(&state));
    let request = |path: &str| {
        axum::http::Request::builder()
            .uri(path)
            .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))))
            .body(Body::empty())
            .unwrap()
    };
    let done = app.clone().oneshot(request("/channels/done")).await.unwrap();
    assert_eq!(done.status(), 200);
    let waiting = tokio::spawn(app.oneshot(request("/channels/wait")));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!waiting.is_finished());
    factory
        .set_conf_value(carried::WEBHOOKS.selector, Some("false"), false)
        .unwrap();
    let answer = tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(answer.status(), 503);
}
