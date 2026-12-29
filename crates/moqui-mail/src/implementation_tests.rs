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

use super::{field_text, host_in, smtp_delivery_outcome, stored_headers, SinkGuard, LIST_HEADERS, MESSAGE};
#[cfg(feature = "imap")]
#[cfg(feature = "imap")]
use crate::inbound::{header_one, parse_rfc822, read_line_bytes, FakeGuard, Inbound, FAKE_DELETED};
use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_core::screen::PDF_UNAVAILABLE;
use moqui_lib::object::Value;

/// The tests set `email-client` `allowed-hosts`, a process property, so they share the property lock.
fn lock_tests() -> moqui_lib::sync::MutexGuard<'static, ()> {
    moqui_core::user::session::cookie_property_lock()
}

fn fixture(name: &str) -> String {
    format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn smtp_server(facade: &EntityFacade, context: &moqui_core::context::ExecutionContext, id: &str) {
    seed(
        facade,
        context,
        "moqui.basic.email.EmailServer",
        &[
            ("emailServerId", id),
            ("smtpHost", "smtp.example.com"),
            ("smtpPort", "25"),
        ],
    );
}

/// `send#ScreenRenderEmail` requires a user, as in Java.
fn log_in(facade: &EntityFacade, context: &moqui_core::context::ExecutionContext) {
    seed(
        facade,
        context,
        "moqui.security.UserAccount",
        &[
            ("userId", "EMAILER"),
            ("username", "emailer"),
            ("emailAddress", "emailer@example.com"),
        ],
    );
    moqui_core::user::internal_login_user("emailer").expect("login");
}

fn map(pairs: Vec<(&str, Value)>) -> Value {
    Value::Map(
        pairs
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect::<moqui_lib::object::ValueMap>(),
    )
}

fn entered() -> (EntityFacade, moqui_core::context::ExecutionContext) {
    entered_with("")
}

/// [`entered`] with the conf text `conf`.
fn entered_with(conf: &str) -> (EntityFacade, moqui_core::context::ExecutionContext) {
    let facade = moqui_core::testing::open();
    // what a mail attaches by location is a component's: the crate's testdata is one, `mail-test`
    let component = moqui_core::context::ComponentInfo {
        name: "mail-test".to_string(),
        version: String::new(),
        location: std::path::PathBuf::from(fixture("")),
        depends_on: Vec::new(),
        purposes: Vec::new(),
    };
    let context = ExecutionContextFactory::test_context_with_components(
        conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
        vec![component],
    );
    context.factory().set_entity(facade.clone());
    (facade, context)
}

fn seed(facade: &EntityFacade, context: &moqui_core::context::ExecutionContext, entity: &str, fields: &[(&str, &str)]) {
    let _authz = context.disable_authz();
    let mut row = facade.make_value(entity).expect("make");
    for (name, value) in fields {
        row.set(*name, Value::string(*value));
    }
    row.create(facade).expect("create");
}

/// A server that was not reached is safe to try again: nothing was sent. lettre's errors are made by sending.
#[test]
fn a_server_not_reached_is_retryable() {
    // a port nothing listens on: the connection is refused
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .unwrap();
    let transport = lettre::SmtpTransport::builder_dangerous("127.0.0.1")
        .port(port)
        .timeout(Some(std::time::Duration::from_secs(2)))
        .build();
    let envelope = lettre::address::Envelope::new(None, vec!["a@example.com".parse().unwrap()]).unwrap();
    let err = lettre::Transport::send_raw(&transport, &envelope, b"Subject: x\r\n\r\nx\r\n").unwrap_err();
    let wrapped = moqui_core::context::Error::new(err.to_string()).with_source(err);
    assert_eq!(smtp_delivery_outcome(&wrapped), "retryable");
    assert_eq!(
        smtp_delivery_outcome(&moqui_core::context::Error::new("not SMTP")),
        "uncertain"
    );
}

/// A plain SMTP session to 127.0.0.1:`port`, as `smtp_transport` makes one.
fn plain_session(port: u16, timeout: std::time::Duration) -> super::SmtpSession {
    super::SmtpSession {
        host: "127.0.0.1".to_string(),
        connect_host: "127.0.0.1".to_string(),
        port,
        tls: None,
        timeout: Some(timeout),
        credentials: None,
    }
}

/// SEC-MAIL-83: an account's own SMTP server that sends its greeting a byte at a time, each well within a command's
/// timeout, is closed at the session's deadline, so the session's thread does not stay; one that sends a line with
/// no end is closed past `relay::MAX_REPLIES`. A server not reached is retryable, as nothing was sent.
#[test]
fn an_smtp_server_that_never_ends_a_reply_is_closed_at_the_deadline_or_the_byte_limit() {
    use std::io::Write;
    use std::time::{Duration, Instant};
    let serve = |first: &'static [u8], each: Vec<u8>, pause: Duration| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (closed, seen) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            if stream.write_all(first).is_ok() {
                while stream.write_all(&each).is_ok() {
                    std::thread::sleep(pause);
                }
            }
            let _ = closed.send(());
        });
        (port, seen)
    };
    let payload = std::sync::Arc::new(super::Payload::Message(
        lettre::Message::builder()
            .from("a@example.com".parse().unwrap())
            .to("b@example.com".parse().unwrap())
            .subject("x")
            .body("x".to_string())
            .unwrap(),
    ));
    let (slow, slow_closed) = serve(b"2", b"2".to_vec(), Duration::from_millis(50));
    let started = Instant::now();
    let deadline = started + Duration::from_secs(1);
    // Wait for lettre itself so only the relay can end this read, even if the calling thread is descheduled.
    let (transport, relay) = plain_session(slow, Duration::from_secs(30)).open(deadline).unwrap();
    assert!(matches!(
        super::send_via_relay(&transport, &relay, &payload),
        Err(super::SessionError::Deadline)
    ));
    slow_closed
        .recv_timeout(Duration::from_secs(5))
        .expect("the server's connection is closed at the deadline, not held");
    let (endless, endless_closed) = serve(b"220", vec![b'x'; 64 * 1024], Duration::ZERO);
    let deadline = Instant::now() + Duration::from_secs(60);
    assert!(super::send_within(&plain_session(endless, Duration::from_secs(30)), &payload, deadline).is_err());
    endless_closed
        .recv_timeout(Duration::from_secs(5))
        .expect("closed past the byte limit");

    let gone = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let refused = plain_session(gone, Duration::from_secs(2))
        .open(Instant::now() + Duration::from_secs(5))
        .err()
        .expect("not reached");
    assert!(refused.to_string().contains(super::SERVER_NOT_REACHED), "{refused}");
}

/// Admin P12: a delivery that failed keeps its outcome and error on the stored message, for the mail queue; the Sent status
/// clears the outcome, and a send with no stored message keeps nothing.
#[test]
fn a_failed_delivery_keeps_its_outcome_on_the_message() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    seed(
        &facade,
        &context,
        MESSAGE,
        &[("emailMessageId", "P12_OUTCOME"), ("statusId", "ES_READY")],
    );
    let message = || {
        let _authz = context.disable_authz();
        super::find_one(&facade, MESSAGE, "emailMessageId", "P12_OUTCOME")
            .unwrap()
            .unwrap()
    };
    let lost = moqui_core::context::Error::new("The SMTP session stopped before its end");
    super::record_send_failure(&facade, "P12_OUTCOME", &lost, "uncertain");
    super::record_send_failure(&facade, "", &lost, "uncertain");
    assert_eq!(field_text(&message(), "sendOutcome"), "uncertain");
    assert_eq!(field_text(&message(), "sendError"), lost.message());
    assert_eq!(field_text(&message(), "statusId"), "ES_READY");
    super::update_sent(&facade, "P12_OUTCOME", "<p12@example.com>").unwrap();
    assert_eq!(field_text(&message(), "statusId"), "ES_SENT");
    assert_eq!(field_text(&message(), "sendOutcome"), "");
}

/// Admin P12 (F179): a send of a stored message that begins supersedes what was kept of the send before. A settlement
/// (a person's report of an uncertain send) is cleared and a known outcome becomes uncertain before the transport is
/// contacted, so a send lost part way leaves the message uncertain and unsettled; the audit log keeps the settlement.
/// A refusal before any attempt (here a host that is not allowed) is no send and leaves the message as it was.
#[test]
fn a_send_that_begins_clears_the_settlement_of_the_send_before() {
    use super::superseded_by_send;
    // (the outcome is marked uncertain, a settlement is cleared)
    assert_eq!(superseded_by_send("ES_READY", "retryable", ""), (true, false));
    assert_eq!(
        superseded_by_send("ES_READY", "permanent", "notDelivered"),
        (true, true)
    );
    assert_eq!(superseded_by_send("ES_READY", "uncertain", "delivered"), (false, true));
    assert_eq!(superseded_by_send("ES_READY", "", ""), (false, false));
    assert_eq!(superseded_by_send("ES_BOUNCED", "", ""), (true, false));
    assert_eq!(
        superseded_by_send("ES_BOUNCED", "uncertain", "notDelivered"),
        (false, true)
    );
    assert_eq!(superseded_by_send("ES_SENT", "retryable", "delivered"), (false, true));

    let _lock = lock_tests();
    let (facade, context) = entered_with(r#"<moqui-conf><email-client allowed-hosts="example.com"/></moqui-conf>"#);
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    // the test database keeps no audit log unless asked
    facade.set_disable_audit_log(false);
    smtp_server(&facade, &context, "F179_SMTP");
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[("emailServerId", "F179_BAD"), ("smtpHost", "notexample.com")],
    );
    let settled = |id: &str, server: &str, outcome: &str, settlement: &str| {
        seed(
            &facade,
            &context,
            MESSAGE,
            &[
                ("emailMessageId", id),
                ("statusId", "ES_READY"),
                ("emailServerId", server),
                ("fromAddress", "from@example.com"),
                ("toAddresses", "to@example.com"),
                ("subject", "Settled"),
                ("bodyText", "Hello"),
                ("sendOutcome", outcome),
                ("sendError", "The SMTP session stopped before its end"),
                ("sendSettlement", settlement),
                ("sendSettledByUserId", "SETTLER"),
                ("sendSettledReason", "The relay's log"),
            ],
        );
    };
    let message = |id: &str| {
        let _authz = context.disable_authz();
        super::find_one(&facade, MESSAGE, "emailMessageId", id)
            .unwrap()
            .unwrap()
    };
    let send = |id: &str| {
        let _authz = context.disable_authz();
        let sent = moqui_core::service::sync(
            "org.moqui.mail.EmailServices.send#EmailMessage",
            &BTreeMap::from([("emailMessageId".to_string(), Value::string(id))]),
        );
        (sent.unwrap_or_default(), context.message().errors().join("\n"))
    };
    let sink = SinkGuard::install();

    // the start of a send alone, as a send lost part way leaves it: uncertain, and no settlement
    settled("F179_LOST", "F179_SMTP", "retryable", "notDelivered");
    super::begin_send(&facade, &message("F179_LOST")).unwrap();
    let lost = message("F179_LOST");
    assert_eq!(field_text(&lost, "statusId"), "ES_READY");
    assert_eq!(field_text(&lost, "sendOutcome"), "uncertain");
    for name in [
        "sendSettlement",
        "sendSettledByUserId",
        "sendSettledDate",
        "sendSettledReason",
    ] {
        assert_eq!(field_text(&lost, name), "", "{name}");
    }
    // the audit log keeps what was concluded
    let audits = {
        let _authz = context.disable_authz();
        facade
            .find("moqui.entity.EntityAuditLog")
            .unwrap()
            .eq("changedEntityName", Value::string(MESSAGE))
            .eq("changedFieldName", Value::string("sendSettlement"))
            .eq("pkPrimaryValue", Value::string("F179_LOST"))
            .list()
            .unwrap()
    };
    assert!(
        audits
            .values()
            .iter()
            .any(|row| field_text(row, "oldValueText") == "notDelivered" && field_text(row, "newValueText").is_empty()),
        "{} audit rows",
        audits.values().len()
    );

    // a whole send from outside the queue: the transport's result is the state, and the settlement is gone
    settled("F179_SENT", "F179_SMTP", "uncertain", "delivered");
    let (sent, errors) = send("F179_SENT");
    assert_eq!(errors, "");
    assert!(sent.contains_key("messageId"), "{sent:?}");
    assert_eq!(sink.messages().len(), 1);
    let went = message("F179_SENT");
    assert_eq!(field_text(&went, "statusId"), "ES_SENT");
    assert_eq!(field_text(&went, "sendOutcome"), "");
    assert_eq!(field_text(&went, "sendSettlement"), "");
    assert_eq!(field_text(&went, "sendSettledByUserId"), "");

    // refused before any attempt: nothing began, so the person's conclusion stands
    settled("F179_REFUSED", "F179_BAD", "uncertain", "notDelivered");
    let (_, errors) = send("F179_REFUSED");
    assert!(errors.contains("notexample.com"), "{errors}");
    assert_eq!(sink.messages().len(), 1);
    let refused = message("F179_REFUSED");
    assert_eq!(field_text(&refused, "sendSettlement"), "notDelivered");
    assert_eq!(field_text(&refused, "sendSettledByUserId"), "SETTLER");
    assert_eq!(field_text(&refused, "sendOutcome"), "uncertain");
}

/// Admin P11: a server that is disabled until a test of it passes sends nothing, and one that may not use the private
/// network (`allowPrivateNetwork` N) is connected to at no internal address; both before any socket.
#[test]
fn a_disabled_server_and_an_internal_address_are_refused_before_a_connection() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    for (id, host, field) in [
        ("OFF", "93.184.216.34", "disabled"),
        ("INNER", "127.0.0.1", "allowPrivateNetwork"),
        ("OUTER", "93.184.216.34", "allowPrivateNetwork"),
    ] {
        seed(
            &facade,
            &context,
            "moqui.basic.email.EmailServer",
            &[
                ("emailServerId", id),
                ("smtpHost", host),
                ("smtpPort", "25"),
                (field, if field == "disabled" { "Y" } else { "N" }),
            ],
        );
    }
    let server = |id: &str| {
        super::find_one(&facade, super::SERVER, "emailServerId", id)
            .unwrap()
            .unwrap()
    };
    let transport = |id: &str| super::smtp_transport(&server(id), &super::SmtpAuth::None, None).map(|_| ());
    let off = transport("OFF").unwrap_err();
    assert!(
        off.to_string().contains("is disabled until a test of it passes"),
        "{off}"
    );
    let inner = transport("INNER").unwrap_err();
    assert!(inner.to_string().contains("is an internal address"), "{inner}");
    // nothing was sent, so the message is tried again later, never left as possibly sent
    assert_eq!(super::delivery_outcome(&server("OFF"), &off), "retryable");
    assert_eq!(super::delivery_outcome(&server("INNER"), &inner), "retryable");
    assert_eq!(super::delivery_outcome(&server("OUTER"), &off), "uncertain");
    // a public address written out is taken as it is: no lookup, no connection yet
    transport("OUTER").unwrap();
}

/// A mail server's host is held to the deployer's list whatever its `allowPrivateNetwork`, for sending and for
/// reading, and the refusal names the setting: nothing was sent, and the server test says why.
#[cfg(feature = "imap")]
#[test]
fn a_mail_server_off_the_outbound_list_is_refused_by_the_setting_s_name() {
    let _lock = lock_tests();
    moqui_lib::net::install_outbound_hosts(|| moqui_core::context::conf_env::setting("resource-facade@outbound-hosts"));
    let facade = moqui_core::testing::open();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    for (hosts, listed) in [("mail.example.com", false), ("127.0.0.1", true)] {
        let context = moqui_core::context::ExecutionContextFactory::test_context_in(
            &format!(r#"<moqui-conf><resource-facade outbound-hosts="{hosts}"/></moqui-conf>"#),
            moqui_core::service::ServicePools::idle(),
            moqui_core::context::framework_dir(),
        );
        context.factory().set_entity(facade.clone());
        let _entered = context.enter();
        for allow in ["Y", "N"] {
            let mut server = facade.make_value("moqui.basic.email.EmailServer").unwrap();
            server.set("smtpHost", Value::string("127.0.0.1"));
            server.set("smtpPort", Value::string("25"));
            server.set("allowPrivateNetwork", Value::string(allow));
            let sent = super::smtp_transport(&server, &super::SmtpAuth::None, None).map(|_| ());
            let read = crate::inbound::connect_tcp("127.0.0.1", port, allow == "N").map(|_| ());
            for outcome in [&sent, &read] {
                let text = outcome.as_ref().err().map(ToString::to_string).unwrap_or_default();
                assert_eq!(
                    text.contains("resource-facade@outbound-hosts"),
                    !listed,
                    "{hosts} {allow}: {text}"
                );
                assert_eq!(outcome.is_ok(), listed && allow == "Y", "{hosts} {allow}: {text}");
            }
            if !listed {
                let err = sent.unwrap_err();
                assert_eq!(super::delivery_outcome(&server, &err), "retryable");
                assert_eq!(
                    super::test_failure_kind(&err.to_string()),
                    "the host is not in resource-facade outbound-hosts"
                );
            }
        }
    }
}

/// SEC-OUT-02, SEC-MAIL-02: a server whose `allowPrivateNetwork` is not Y reaches no internal address on a production
/// instance (a mail account's server among them, which its own services never give Y), and none reaches a link-local
/// or metadata address. SEC-OUT-01: a session that signs in requires TLS unless the server is on this machine.
#[test]
fn a_server_not_allowed_the_private_network_is_refused_on_production_and_credentials_need_tls() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    for (id, host, allow) in [
        ("EMPTY", "127.0.0.1", ""),
        ("ALLOWED", "127.0.0.1", "Y"),
        ("METADATA", "169.254.169.254", "Y"),
    ] {
        let mut fields = vec![("emailServerId", id), ("smtpHost", host), ("smtpPort", "25")];
        if !allow.is_empty() {
            fields.push(("allowPrivateNetwork", allow));
        }
        seed(&facade, &context, "moqui.basic.email.EmailServer", &fields);
    }
    let server = |id: &str| {
        super::find_one(&facade, super::SERVER, "emailServerId", id)
            .unwrap()
            .unwrap()
    };
    let transport = |id: &str| super::smtp_transport(&server(id), &super::SmtpAuth::None, None).map(|_| ());
    let on = |production: bool, id: &str| {
        moqui_core::web::TEST_PRODUCTION.with(|flag| flag.set(Some(production)));
        let result = transport(id);
        moqui_core::web::TEST_PRODUCTION.with(|flag| flag.set(None));
        result
    };
    let empty = on(true, "EMPTY").unwrap_err();
    assert!(empty.to_string().contains("is an internal address"), "{empty}");
    assert_eq!(super::delivery_outcome(&server("EMPTY"), &empty), "retryable");
    on(false, "EMPTY").unwrap();
    on(true, "ALLOWED").unwrap();
    let metadata = on(false, "METADATA").unwrap_err();
    assert!(metadata.to_string().contains("is an internal address"), "{metadata}");

    let row = |host: &str, ssl: &str, start_tls: &str| {
        let mut row = server("ALLOWED");
        row.set("smtpHost", Value::string(host));
        row.set("smtpSsl", Value::string(ssl));
        row.set("smtpStartTls", Value::string(start_tls));
        row
    };
    use super::SmtpTlsMode::{None as Plain, Opportunistic, Required, Wrapper};
    assert_eq!(super::smtp_tls_mode(&row("smtp.example.com", "", ""), true), Required);
    assert_eq!(super::smtp_tls_mode(&row("smtp.example.com", "", "Y"), true), Required);
    assert_eq!(super::smtp_tls_mode(&row("smtp.example.com", "Y", ""), true), Wrapper);
    assert_eq!(
        super::smtp_tls_mode(&row("smtp.example.com", "", "Y"), false),
        Opportunistic
    );
    assert_eq!(super::smtp_tls_mode(&row("smtp.example.com", "", ""), false), Plain);
    assert_eq!(super::smtp_tls_mode(&row("localhost", "", ""), true), Plain);
    assert_eq!(super::smtp_tls_mode(&row("127.0.0.1", "", "Y"), true), Opportunistic);

    // a server test answers a kind, never the peer's text
    assert_eq!(
        super::test_failure_kind("Connection refused (os error 111)"),
        "the connection was refused"
    );
    assert_eq!(
        super::test_failure_kind("permanent error (535): 5.7.8 Username and Password not accepted"),
        "the sign-in was refused"
    );
    assert_eq!(
        super::test_failure_kind("* OK [CAPABILITY IMAP4rev1] internal-admin ready"),
        "the server did not answer as a mail server"
    );
    // SEC-MAIL-94: a NO with a response code is judged by the code, not by "no [" alone, and a known code is kept as
    // a word while the text is not
    assert_eq!(
        super::test_failure_kind("a1 NO [UNAVAILABLE] Backend down, try later"),
        "the mail server is not available now"
    );
    assert_eq!(
        super::test_failure_kind("a1 NO [CANNOT] Mailbox name not valid here"),
        "the server did not answer as a mail server"
    );
    assert_eq!(
        super::test_failure("t", "p", "a1 NO [ALERT] Your account is locked: call 555-0100", &[]),
        "the server did not answer as a mail server (ALERT)"
    );
    assert_eq!(super::response_code("a1 NO [NOTACODE] x"), None);
    assert_eq!(
        super::response_code("a1 NO [authenticationfailed] x"),
        Some("AUTHENTICATIONFAILED")
    );
}

/// COM-UI-040: a password refused by a POP3, IMAP or SMTP server was shown as "the connection was refused".
#[test]
fn a_refused_sign_in_is_shown_as_such_whatever_its_text_or_host() {
    // the kind for POP3, IMAP and SMTP though the text says "refused", and a host named for TLS is not a TLS failure
    assert_eq!(
        super::test_failure_kind(
            "POP3 pop.example.com refused the sign-in: mail server rejected the command: -ERR [AUTH] bad password"
        ),
        "the sign-in was refused"
    );
    assert_eq!(
        super::test_failure_kind("IMAP imap.example.com refused the sign-in: No Response: LOGIN failed"),
        "the sign-in was refused"
    );
    assert_eq!(
        super::test_failure_kind("permanent error (535): 5.7.8 Authentication failed"),
        "the sign-in was refused"
    );
    assert_eq!(
        super::test_failure_kind("POP3 ssl.example.com refused the sign-in: mail server rejected the command: -ERR no"),
        "the sign-in was refused"
    );
    assert_eq!(
        super::test_failure_kind("IMAP ssl.example.com:993 sign-in: Connection refused (os error 61)"),
        "the connection was refused"
    );
    assert_eq!(
        super::test_failure_kind("POP3 mail.example.com: invalid peer certificate: UnknownIssuer"),
        "TLS failed"
    );
    assert_eq!(
        super::sign_in_failure("t", "tls.example.com:995", "POP3 tls.example.com refused: -ERR x", &[]),
        "the sign-in was refused"
    );
    // an SMTP reply code of a refused sign-in is read before the network words of its text
    assert_eq!(
        super::test_failure_kind("permanent error (535): 5.7.8 TLS session ended, connection reset"),
        "the sign-in was refused"
    );
    // 530 asking for STARTTLS is a TLS failure, not a refused sign-in
    assert_eq!(
        super::test_failure_kind("permanent error (530): 5.7.0 Must issue a STARTTLS command first"),
        "TLS failed"
    );
    assert_eq!(
        super::test_failure_kind("permanent error (530): 5.7.0 Authentication required"),
        "the sign-in was refused"
    );
    assert_eq!(
        super::test_failure_kind("SMTP auth.example.com:587: connection timed out"),
        "the connection timed out"
    );
}

/// COM-UI-040 review: a busy or failing POP3 server, and a refused STLS, are not a refused sign-in.
#[cfg(feature = "imap")]
#[test]
fn a_busy_pop3_server_is_not_a_refused_sign_in() {
    use crate::sync::{pop_failure, SyncFailure};
    let auth = |text: &str| matches!(pop_failure("pop.example.com", text), SyncFailure::Auth(_));
    assert!(auth("mail server rejected the command: -ERR [AUTH] invalid password"));
    assert!(!auth("mail server rejected the command: -ERR [IN-USE] mailbox locked"));
    assert!(!auth("mail server rejected the command: -ERR [SYS/TEMP] try later"));
    assert!(!auth("mail server rejected the command: -ERR [login-delay] wait"));
    assert!(!auth("POP3 server refused STLS"));
    assert_eq!(
        super::test_failure_kind(&pop_failure("pop.example.com", "POP3 server refused STLS").to_string()),
        "TLS failed"
    );
}

#[test]
fn host_suffix_matches_on_a_dot_boundary() {
    assert!(host_in("", "smtp.example.com"));
    assert!(host_in("example.com", "smtp.example.com"));
    assert!(host_in("example.com", "example.com"));
    assert!(!host_in("example.com", "notexample.com"));
}

#[test]
fn sink_receives_a_template_send_and_expands_the_subject() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[
            ("emailServerId", "TEST_SMTP"),
            ("smtpHost", "smtp.example.com"),
            ("smtpPort", "25"),
        ],
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "HELLO"),
            ("emailServerId", "TEST_SMTP"),
            ("fromAddress", "from@example.com"),
            ("subject", "Hello ${title}"),
        ],
    );
    let sink = SinkGuard::install();
    let mut body_parameters = indexmap::IndexMap::default();
    body_parameters.insert("title".into(), Value::string("there"));
    let mut params = std::collections::BTreeMap::new();
    params.insert("emailTemplateId".into(), Value::string("HELLO"));
    params.insert("toAddresses".into(), Value::string("to@example.com"));
    params.insert("body".into(), Value::string("Hi"));
    params.insert("bodyText".into(), Value::string("Hi"));
    params.insert("bodyParameters".into(), Value::Map(body_parameters));
    let out = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params).expect("send");
    let errors = context.message().errors().join("\n");
    assert!(errors.is_empty(), "{errors}");
    let sent = sink.messages();
    assert_eq!(sent.len(), 1, "{errors}");
    assert_eq!(sent[0].subject, "Hello there");
    assert!(out.contains_key("emailMessageId"));
}

/// SEC-MAIL-64: a user sends only a stored message they may send: system mail that is Ready (or Bounced), and their own
/// account's Ready message; another user's Sent mail, a received message and old system mail are answered as messages
/// that do not exist. Internal work (authorization disabled) sends any.
#[test]
fn a_user_sends_again_only_a_message_they_may_send() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[("emailServerId", "M64_NOHOST")],
    );
    seed(
        &facade,
        &context,
        "moqui.security.UserAccount",
        &[("userId", "M64_OTHER"), ("username", "m64.other")],
    );
    for (account, owner) in [("M64_MINE", "EMAILER"), ("M64_THEIRS", "M64_OTHER")] {
        seed(
            &facade,
            &context,
            "moqui.basic.email.EmailAccount",
            &[
                ("emailAccountId", account),
                ("ownerUserId", owner),
                ("emailServerId", "M64_NOHOST"),
                ("accountKindEnumId", "EakExternal"),
                ("statusId", "EasActive"),
            ],
        );
    }
    let message = |id: &str, account: &str, status: &str| {
        let mut fields = vec![
            ("emailMessageId", id),
            ("statusId", status),
            ("emailServerId", "M64_NOHOST"),
            ("fromAddress", "from@example.com"),
            ("toAddresses", "to@example.com"),
            ("subject", "Again"),
            ("bodyText", "Hello"),
        ];
        if !account.is_empty() {
            fields.push(("emailAccountId", account));
        }
        seed(&facade, &context, MESSAGE, &fields);
    };
    message("M64_SYS_READY", "", "ES_READY");
    message("M64_SYS_SENT", "", "ES_SENT");
    message("M64_MINE_READY", "M64_MINE", "ES_READY");
    message("M64_THEIRS_SENT", "M64_THEIRS", "ES_SENT");
    message("M64_THEIRS_READY", "M64_THEIRS", "ES_READY");
    message("M64_MINE_RECEIVED", "M64_MINE", "ES_RECEIVED");
    log_in(&facade, &context);
    let refused = |id: &str| {
        let _ = moqui_core::service::sync(
            "org.moqui.mail.EmailServices.send#EmailMessage",
            &BTreeMap::from([("emailMessageId".to_string(), Value::string(id))]),
        );
        let errors = context.message().errors().join("\n");
        context.message().clear_errors();
        errors.contains("No EmailMessage record found")
    };
    assert!(!refused("M64_SYS_READY"));
    assert!(!refused("M64_MINE_READY"));
    assert!(refused("M64_SYS_SENT"));
    assert!(refused("M64_THEIRS_SENT"));
    assert!(refused("M64_THEIRS_READY"));
    assert!(refused("M64_MINE_RECEIVED"));
    let _authz = context.disable_authz();
    assert!(!refused("M64_THEIRS_SENT"), "internal work sends any");
}

/// With the mail capture on, a send through a server with no SMTP host (the SYSTEM server) is captured, and the
/// message is Sent; with it off, the send is skipped as before: nothing kept, and the message stays Ready.
#[test]
fn a_captured_send_is_captured_whatever_the_host() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[("emailServerId", "NO_HOST")],
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "NO_HOST"),
            ("emailServerId", "NO_HOST"),
            ("fromAddress", "from@example.com"),
            ("subject", "Hello"),
        ],
    );
    let send = || {
        let mut params = std::collections::BTreeMap::new();
        params.insert("emailTemplateId".into(), Value::string("NO_HOST"));
        params.insert("toAddresses".into(), Value::string("to@example.com"));
        params.insert("body".into(), Value::string("Hi"));
        let out = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params).expect("send");
        let errors = context.message().errors().join("\n");
        assert!(errors.is_empty(), "{errors}");
        let id = out
            .get("emailMessageId")
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default();
        let _authz = context.disable_authz();
        let message = super::find_one(&facade, MESSAGE, "emailMessageId", &id)
            .unwrap()
            .unwrap();
        field_text(&message, "statusId")
    };
    let capture = moqui_core::service::mail_capture::MailCapture::of(context.factory());

    moqui_core::service::mail_capture::allow();
    capture.set_enabled(Some(true)).unwrap();
    capture.clear();
    assert_eq!(send(), "ES_SENT");
    let mails = capture.messages();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].to, ["to@example.com"]);

    capture.set_enabled(Some(false)).unwrap();
    capture.clear();
    assert_eq!(send(), "ES_READY");
    assert!(capture.messages().is_empty());
    capture.set_enabled(None).unwrap();
}

/// With the mail capture on, a send with no EmailServer at all is captured as one through a server with no host: a
/// template's and a stored system message's are Sent, while a mail client message's is still refused. With it off, the
/// send is refused as before.
#[test]
fn a_captured_send_is_captured_with_no_server() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "NO_SERVER"),
            ("fromAddress", "from@example.com"),
            ("subject", "Hello"),
        ],
    );
    let status = |id: &str| {
        let _authz = context.disable_authz();
        let message = super::find_one(&facade, MESSAGE, "emailMessageId", id)
            .unwrap()
            .unwrap();
        field_text(&message, "statusId")
    };
    let errors = || {
        let errors = context.message().errors().join("\n");
        context.message().clear_errors();
        errors
    };
    let send_template = || {
        let params = BTreeMap::from([
            ("emailTemplateId".to_string(), Value::string("NO_SERVER")),
            ("toAddresses".to_string(), Value::string("to@example.com")),
            ("body".to_string(), Value::string("Hi")),
        ]);
        let out = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params).expect("send");
        out.get("emailMessageId")
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };
    let send_message = |id: &str| {
        let params = BTreeMap::from([("emailMessageId".to_string(), Value::string(id))]);
        let _ = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailMessage", &params);
    };
    let message = |id: &str, account: &str| {
        let mut fields = vec![
            ("emailMessageId", id),
            ("statusId", "ES_READY"),
            ("fromAddress", "from@example.com"),
            ("toAddresses", "to@example.com"),
            ("subject", "Stored"),
            ("bodyText", "Hello"),
        ];
        if !account.is_empty() {
            fields.push(("emailAccountId", account));
        }
        seed(&facade, &context, MESSAGE, &fields);
    };
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailAccount",
        &[
            ("emailAccountId", "NO_SERVER_ACCT"),
            ("accountKindEnumId", "EakExternal"),
            ("statusId", "EasActive"),
        ],
    );
    message("NO_SERVER_SYS", "");
    message("NO_SERVER_CLIENT", "NO_SERVER_ACCT");
    let _authz = context.disable_authz();
    let capture = moqui_core::service::mail_capture::MailCapture::of(context.factory());
    moqui_core::service::mail_capture::allow();

    capture.set_enabled(Some(true)).unwrap();
    capture.clear();
    let id = send_template();
    assert_eq!(errors(), "");
    assert_eq!(status(&id), "ES_SENT");
    send_message("NO_SERVER_SYS");
    assert_eq!(errors(), "");
    assert_eq!(status("NO_SERVER_SYS"), "ES_SENT");
    let mails = capture.messages();
    assert_eq!(mails.len(), 2);
    assert_eq!(mails[0].subject, "Hello");
    assert_eq!(mails[1].subject, "Stored");
    send_message("NO_SERVER_CLIENT");
    assert_eq!(status("NO_SERVER_CLIENT"), "ES_READY");
    assert_eq!(
        capture.messages().len(),
        2,
        "a client message with no server is not captured"
    );

    capture.set_enabled(Some(false)).unwrap();
    capture.clear();
    let id = send_template();
    assert!(errors().contains("No EmailServer record found"));
    assert_eq!(status(&id), "ES_READY");
    assert!(capture.messages().is_empty());
    capture.set_enabled(None).unwrap();
}

/// A list email's extra headers go out and stay on the message for a send again; one the letter writes itself, or a
/// value with a line break (an injected header), is left out.
#[test]
fn a_template_send_adds_the_list_headers_and_keeps_them() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[("emailServerId", "TEST_LIST"), ("smtpHost", "smtp.example.com")],
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "LIST"),
            ("emailServerId", "TEST_LIST"),
            ("fromAddress", "news@example.com"),
            ("subject", "News"),
        ],
    );
    let sink = SinkGuard::install();
    let mut extra = indexmap::IndexMap::default();
    extra.insert(
        "List-Unsubscribe".into(),
        Value::string("<https://example.com/u/TOKEN/oneClick>, <mailto:leave@example.com?subject=unsubscribe>"),
    );
    extra.insert(
        "List-Unsubscribe-Post".into(),
        Value::string("List-Unsubscribe=One-Click"),
    );
    extra.insert("Subject".into(), Value::string("Not this one"));
    extra.insert("X-Note".into(), Value::string("a\r\nBcc: someone@example.net"));
    let mut params = std::collections::BTreeMap::new();
    params.insert("emailTemplateId".into(), Value::string("LIST"));
    params.insert("toAddresses".into(), Value::string("member@example.com"));
    params.insert("body".into(), Value::string("<p>News</p>"));
    params.insert("extraHeaders".into(), Value::Map(extra));
    let out = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params).expect("send");
    let errors = context.message().errors().join("\n");
    assert!(errors.is_empty(), "{errors}");
    let sent = sink.messages();
    assert_eq!(sent.len(), 1);
    let names: Vec<&str> = sent[0].extra_headers.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["List-Unsubscribe", "List-Unsubscribe-Post"]);
    assert_eq!(sent[0].subject, "News");
    assert!(sent[0].bcc.is_empty());
    // kept on the message, and what a send again of it takes
    let id = moqui_lib::object::to_plain_string(out.get("emailMessageId").expect("id"));
    let row = facade
        .find(MESSAGE)
        .unwrap()
        .eq("emailMessageId", Value::string(&id))
        .one()
        .unwrap()
        .unwrap();
    let stored = field_text(&row, "headersString");
    let again = stored_headers(&stored, &LIST_HEADERS);
    assert_eq!(again, sent[0].extra_headers);
}

#[test]
fn a_template_send_threads_and_replies_as_the_caller_says() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[("emailServerId", "TEST_THREAD"), ("smtpHost", "smtp.example.com")],
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "THREAD"),
            ("emailServerId", "TEST_THREAD"),
            ("fromAddress", "forum@example.com"),
            ("replyToAddresses", "template@example.com"),
            ("subject", "Reply"),
        ],
    );
    let sink = SinkGuard::install();
    let send = |in_reply_to: &str, references: &str, reply_to: &str| {
        let mut params = std::collections::BTreeMap::new();
        params.insert("emailTemplateId".into(), Value::string("THREAD"));
        params.insert("toAddresses".into(), Value::string("member@example.com"));
        params.insert("body".into(), Value::string("<p>Reply</p>"));
        params.insert("inReplyTo".into(), Value::string(in_reply_to));
        params.insert("references".into(), Value::string(references));
        params.insert("replyToAddresses".into(), Value::string(reply_to));
        moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params).expect("send")
    };
    let out = send(
        "<b@forum.example.com>",
        "<a@forum.example.com> <b@forum.example.com>",
        "reply+t1@forum.example.com",
    );
    send("not an id", "<a@x> bad", "");
    let errors = context.message().errors().join("\n");
    assert!(errors.is_empty(), "{errors}");
    let sent = sink.messages();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].in_reply_to, "<b@forum.example.com>");
    assert_eq!(sent[0].references, "<a@forum.example.com> <b@forum.example.com>");
    assert_eq!(sent[0].reply_to, ["reply+t1@forum.example.com"]);
    assert!(sent[1].in_reply_to.is_empty() && sent[1].references.is_empty());
    assert_eq!(sent[1].reply_to, ["template@example.com"]);
    let id = moqui_lib::object::to_plain_string(out.get("emailMessageId").expect("id"));
    let row = facade
        .find(MESSAGE)
        .unwrap()
        .eq("emailMessageId", Value::string(&id))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(field_text(&row, "inReplyTo"), "<b@forum.example.com>");
}

/// One call's subject, sender, relay and bounce address go out over the template's (F17: a sending profile's delivery),
/// the subject as given, never expanded; the stored message names the call's relay and subject. A call that gives none
/// sends as the template says, and a value with a line break is left out.
#[test]
fn a_call_gives_its_subject_sender_relay_and_bounce_address() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    smtp_server(&facade, &context, "TEST_TEMPLATE_RELAY");
    smtp_server(&facade, &context, "TEST_PROFILE_RELAY");
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "PROFILED"),
            ("emailServerId", "TEST_TEMPLATE_RELAY"),
            ("fromAddress", "template@example.com"),
            ("fromName", "Template name"),
            ("bounceAddress", "template-bounces@example.com"),
            ("subject", "Template ${title}"),
        ],
    );
    let sink = SinkGuard::install();
    let send = |extra: &[(&str, &str)]| {
        let mut params = std::collections::BTreeMap::new();
        params.insert("emailTemplateId".into(), Value::string("PROFILED"));
        params.insert("toAddresses".into(), Value::string("member@example.com"));
        params.insert("body".into(), Value::string("<p>Hi</p>"));
        for (name, value) in extra {
            params.insert((*name).into(), Value::string(*value));
        }
        moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params).expect("send")
    };
    let out = send(&[
        ("subject", "Spring ${title}\r\nBcc: x@example.com"),
        ("fromAddress", "news@retail.example"),
        ("fromName", "Retail news"),
        ("bounceAddress", "bounces+D100@bounce.retail.example"),
        ("emailServerId", "TEST_PROFILE_RELAY"),
    ]);
    send(&[
        ("bounceAddress", "bad\r\nX: y@example.com"),
        ("fromAddress", "no-at-sign"),
        ("fromName", "Evil\r\nBcc: x@example.com"),
        ("emailServerId", "TEST_PROFILE_RELAY\nX"),
    ]);
    let errors = context.message().errors().join("\n");
    assert!(errors.is_empty(), "{errors}");
    let sent = sink.messages();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].subject, "Spring ${title} Bcc: x@example.com");
    assert_eq!(sent[0].from_address, "news@retail.example");
    assert_eq!(sent[0].from_name, "Retail news");
    assert_eq!(sent[0].bounce, "bounces+D100@bounce.retail.example");
    assert!(sent[1].subject.starts_with("Template"), "{}", sent[1].subject);
    assert_eq!(sent[1].from_address, "template@example.com");
    assert_eq!(sent[1].from_name, "Template name");
    assert_eq!(sent[1].bounce, "template-bounces@example.com");
    let id = moqui_lib::object::to_plain_string(out.get("emailMessageId").expect("id"));
    let row = facade
        .find(MESSAGE)
        .unwrap()
        .eq("emailMessageId", Value::string(&id))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(field_text(&row, "emailServerId"), "TEST_PROFILE_RELAY");
    assert_eq!(field_text(&row, "fromAddress"), "news@retail.example");
    assert_eq!(field_text(&row, "subject"), "Spring ${title} Bcc: x@example.com");
}

#[test]
fn host_rejected_by_allowed_hosts_does_not_touch_the_sink() {
    let _lock = lock_tests();
    let (facade, context) = entered_with(r#"<moqui-conf><email-client allowed-hosts="example.com"/></moqui-conf>"#);
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[("emailServerId", "TEST_BAD"), ("smtpHost", "notexample.com")],
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "BADHOST"),
            ("emailServerId", "TEST_BAD"),
            ("fromAddress", "from@example.com"),
            ("subject", "No"),
        ],
    );
    let sink = SinkGuard::install();
    let mut params = std::collections::BTreeMap::new();
    params.insert("emailTemplateId".into(), Value::string("BADHOST"));
    params.insert("toAddresses".into(), Value::string("to@example.com"));
    params.insert("body".into(), Value::string("Hi"));
    params.insert("bodyText".into(), Value::string("Hi"));
    let _ = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params);
    let errors = context.message().errors().join("\n");
    assert!(errors.contains("notexample.com"), "{errors}");
    assert!(sink.messages().is_empty(), "{errors}");
}

/// Gate 4: a screen body renders in html and text and goes out as multipart/alternative, with
/// screen attachments (forEachIn, attachmentCondition, csv/text/html), a plain file, and an xsl-fo
/// attachment that is skipped because no PDF engine is installed.
#[test]
fn screen_body_renders_html_and_text_and_sends_with_attachments() {
    let _lock = lock_tests();
    let _pdf = moqui_core::screen::pdf_test_lock();
    moqui_core::screen::clear_pdf_engine();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    smtp_server(&facade, &context, "GATE_SMTP");
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "GATE_BODY"),
            ("emailServerId", "GATE_SMTP"),
            ("fromAddress", "from@example.com"),
            ("subject", "Report for ${name}"),
            ("bodyScreenLocation", &fixture("MailBody.xml")),
        ],
    );
    let report = "component://mail-test/screen/MailReport.xml".to_string();
    let attachments: [&[(&str, &str)]; 5] = [
        &[
            ("fileName", "report-${rowName}.csv"),
            ("attachmentLocation", &report),
            ("screenRenderMode", "csv"),
            ("forEachIn", "reportRows"),
        ],
        &[
            ("fileName", "report.txt"),
            ("attachmentLocation", &report),
            ("screenRenderMode", "text"),
            ("attachmentCondition", "includeText"),
        ],
        &[
            ("fileName", "report.xml"),
            ("attachmentLocation", &report),
            ("screenRenderMode", "xml"),
            ("attachmentCondition", "!includeText"),
        ],
        &[
            ("fileName", "report.pdf"),
            ("attachmentLocation", &report),
            ("screenRenderMode", "xsl-fo"),
        ],
        &[
            ("fileName", "plain.txt"),
            ("attachmentLocation", "component://mail-test/template/plain.txt"),
        ],
    ];
    for fields in attachments {
        let mut row = vec![("emailTemplateId", "GATE_BODY")];
        row.extend_from_slice(fields);
        seed(&facade, &context, "moqui.basic.email.EmailTemplateAttachment", &row);
    }
    let sink = SinkGuard::install();
    let rows = Value::List(vec![
        map(vec![("rowName", Value::string("one"))]),
        map(vec![("rowName", Value::string("two"))]),
    ]);
    let mut params = BTreeMap::new();
    params.insert("emailTemplateId".into(), Value::string("GATE_BODY"));
    params.insert("toAddresses".into(), Value::string("to@example.com"));
    params.insert(
        "bodyParameters".into(),
        map(vec![
            ("name", Value::string("Ada")),
            ("includeText", Value::Bool(true)),
            ("reportRows", rows),
        ]),
    );
    params.insert(
        "attachments".into(),
        // a call's file name is taken as written, `${}` and all: it can come from a request (SEC-MAIL-61); a template
        // row's (report-${rowName}.csv) is still a template
        Value::List(vec![map(vec![
            ("fileName", Value::string("inline-${name}.html")),
            ("attachmentLocation", Value::string(&report)),
            ("screenRenderMode", Value::string("html")),
        ])]),
    );
    params.insert(
        "inlineAttachments".into(),
        Value::List(vec![map(vec![
            ("contentId", Value::string("report-image@moqui")),
            ("fileName", Value::string("report.png")),
            ("contentType", Value::string("image/png")),
            ("contentBytes", Value::Bytes(vec![137, 80, 78, 71])),
        ])]),
    );
    let out = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params).expect("send");
    let errors = context.message().errors().join("\n");
    let messages = context.message().messages().join("\n");
    assert!(errors.is_empty(), "{errors}");
    assert!(!messages.contains("Error sending email"), "{messages}");
    let sent = sink.sent();
    assert_eq!(sent.len(), 1, "{messages}");
    let mail = &sent[0];
    assert_eq!(mail.subject, "Report for Ada");
    assert!(mail.mime.contains("Content-ID: <report-image@moqui>"), "{}", mail.mime);
    assert!(mail.mime.contains("Content-Type: image/png"), "{}", mail.mime);
    assert!(mail.mime.contains("iVBORw=="), "{}", mail.mime);
    let email_message_id = out
        .get("emailMessageId")
        .and_then(Value::as_str)
        .expect("emailMessageId");
    assert!(
        mail.body.contains(r#"<p class="greeting">Hello Ada</p>"#),
        "{}",
        mail.body
    );
    assert!(mail.body.contains("Report for Ada via webroot"), "{}", mail.body);
    assert!(
        mail.body.contains(&format!("message {email_message_id}")),
        "{}",
        mail.body
    );
    assert!(
        mail.body_text.contains("Hello Ada\nSubject: Report for Ada"),
        "{}",
        mail.body_text
    );
    assert!(!mail.body_text.contains('<'), "{}", mail.body_text);

    let names: Vec<&str> = mail.attachments.iter().map(|(name, _, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "inline-${name}.html",
            "report-one.csv",
            "report-two.csv",
            "report.txt",
            "plain.txt"
        ]
    );
    let part = |name: &str| mail.attachments.iter().find(|(file, _, _)| file == name).unwrap();
    assert_eq!(part("inline-${name}.html").1, "text/html");
    assert!(String::from_utf8_lossy(&part("inline-${name}.html").2).contains("<p>Report all</p>"));
    assert_eq!(part("report-one.csv").1, "text/csv");
    assert_eq!(
        String::from_utf8_lossy(&part("report-one.csv").2).trim(),
        "\u{FEFF}name,greeting\none,Ada"
    );
    assert!(String::from_utf8_lossy(&part("report-two.csv").2).contains("two,Ada"));
    assert_eq!(part("report.txt").1, "text/plain");
    assert_eq!(String::from_utf8_lossy(&part("report.txt").2).trim(), "Report all");
    assert_eq!(String::from_utf8_lossy(&part("plain.txt").2), "plain attachment text\n");

    assert!(mail.mime.contains("multipart/mixed"), "{}", mail.mime);
    assert!(mail.mime.contains("multipart/alternative"), "{}", mail.mime);
    assert!(mail.mime.contains("Content-Type: text/plain"), "{}", mail.mime);
    assert!(mail.mime.contains("Content-Type: text/html"), "{}", mail.mime);
    assert!(mail.mime.contains("report-one.csv"), "{}", mail.mime);
    assert!(!mail.mime.contains("report.pdf"), "{}", mail.mime);

    let _authz = context.disable_authz();
    let row = facade
        .find("moqui.basic.email.EmailMessage")
        .unwrap()
        .eq("emailMessageId", Value::string(email_message_id))
        .one()
        .unwrap()
        .expect("EmailMessage row");
    assert_eq!(row.get("statusId").and_then(Value::as_str), Some("ES_SENT"));
    assert!(row
        .get("bodyText")
        .and_then(Value::as_str)
        .unwrap_or("")
        .contains("Hello Ada"));
    assert!(row
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .contains("Hello Ada"));
}

/// A mail attaches by location only what a component has for it: a template row or a call that names any other place, by
/// `file:`, a plain path, `runtime:`, a way out of the folder or a component's conf, gets an error that names the
/// attachment, and the file is not in the mail. A screen to render is a component's too.
#[test]
fn a_mail_attaches_no_file_of_the_server_but_a_components() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    smtp_server(&facade, &context, "GATE_SMTP");
    let dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-mail-secret").unwrap();
    let secret = dir.join("seal.json");
    std::fs::write(&secret, "the server's secret").unwrap();
    let secret = secret.display().to_string();
    let send = |id: &str, location: &str, mode: &str, stored: bool| {
        let fields = [
            ("fileName", "terms.txt"),
            ("attachmentLocation", location),
            ("screenRenderMode", mode),
        ];
        seed(
            &facade,
            &context,
            "moqui.basic.email.EmailTemplate",
            &[
                ("emailTemplateId", id),
                ("emailServerId", "GATE_SMTP"),
                ("fromAddress", "from@example.com"),
                ("subject", "Terms"),
            ],
        );
        let mut params = BTreeMap::new();
        if stored {
            let mut row = vec![("emailTemplateId", id)];
            row.extend_from_slice(&fields);
            seed(&facade, &context, "moqui.basic.email.EmailTemplateAttachment", &row);
        } else {
            let fields = fields.map(|(name, value)| (name, Value::string(value))).to_vec();
            params.insert("attachments".into(), Value::List(vec![map(fields)]));
        }
        params.insert("emailTemplateId".into(), Value::string(id));
        params.insert("toAddresses".into(), Value::string("to@example.com"));
        params.insert("body".into(), Value::string("<p>Terms</p>"));
        let sink = SinkGuard::install();
        let answer = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params).unwrap();
        // a file that is refused is an error and the mail goes without it, a screen that is stops the mail
        let mut errors = context.message().errors().join("\n");
        errors.push_str(
            &answer
                .get("notSentReason")
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default(),
        );
        context.message().clear();
        let sent = sink.sent();
        let files: Vec<String> = sent
            .iter()
            .flat_map(|mail| &mail.attachments)
            .map(|(_, _, bytes)| String::from_utf8_lossy(bytes).into_owned())
            .collect();
        (errors, files)
    };
    let refused = [
        format!("file:{secret}"),
        format!("file://{secret}"),
        secret.clone(),
        "runtime://.env".to_string(),
        "runtime/conf/MoquiProductionConf.xml".to_string(),
        format!("component://mail-test/template/../../../../../../../../../../..{secret}"),
        "component://mail-test/MailBody.xml".to_string(),
        "component://../framework/template/TemplateSupport.js".to_string(),
        "component://mail-test/template/.hidden".to_string(),
        "http://127.0.0.1:1/terms.txt".to_string(),
        "dbresource://moqui/anothers.txt".to_string(),
    ];
    for (at, location) in refused.iter().enumerate() {
        for stored in [true, false] {
            let (errors, files) = send(&format!("REFUSED_{at}_{stored}"), location, "", stored);
            assert!(
                errors.contains("terms.txt") && errors.contains("component"),
                "{location}: {errors}"
            );
            assert!(files.is_empty(), "{location}: {files:?}");
        }
    }
    let screen = fixture("screen/MailReport.xml");
    let (errors, files) = send("REFUSED_SCREEN", &screen, "text", false);
    assert!(errors.contains("terms.txt") && files.is_empty(), "{errors} {files:?}");
    // the component's own file and screen are attached
    for (id, location, mode, text) in [
        (
            "TAKEN_FILE",
            "component://mail-test/template/plain.txt",
            "",
            "plain attachment text",
        ),
        (
            "TAKEN_SCREEN",
            "component://mail-test/screen/MailReport.xml",
            "text",
            "Report all",
        ),
    ] {
        let (errors, files) = send(id, location, mode, true);
        assert!(errors.is_empty(), "{errors}");
        assert!(files.len() == 1 && files[0].contains(text), "{files:?}");
    }
    // a stored message's file is one of the database's store
    for location in [format!("file:{secret}"), "dbresource://email/../moqui/x".to_string()] {
        let err = super::read_stored(&location, "terms.txt").unwrap_err();
        assert!(err.message().contains("terms.txt"), "{err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn screen_render_email_sends_the_rendered_screen_as_an_attachment() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    smtp_server(&facade, &context, "SYSTEM");
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "SCREEN_RENDER"),
            ("emailServerId", "SYSTEM"),
            ("emailTypeEnumId", "EMT_SCREEN_RENDER"),
            (
                "bodyScreenLocation",
                "component://framework/screen/ScreenRenderEmail.xml",
            ),
            ("webappName", "webroot"),
            ("fromAddress", "reports@example.com"),
            ("subject", "${title}"),
        ],
    );
    log_in(&facade, &context);
    let sink = SinkGuard::install();
    let mut params = BTreeMap::new();
    params.insert(
        "screenLocation".into(),
        Value::string("component://mail-test/screen/MailReport.xml"),
    );
    params.insert("screenRenderMode".into(), Value::string("csv"));
    params.insert("toAddresses".into(), Value::string("boss@example.com"));
    params.insert("title".into(), Value::string("Monthly Report"));
    params.insert("bodyParameters".into(), map(vec![("rowName", Value::string("March"))]));
    moqui_core::service::sync("org.moqui.mail.EmailServices.send#ScreenRenderEmail", &params).expect("send");
    let errors = context.message().errors().join("\n");
    let messages = context.message().messages().join("\n");
    assert!(errors.is_empty(), "{errors}");
    let sent = sink.sent();
    assert_eq!(sent.len(), 1, "{messages}");
    let mail = &sent[0];
    assert_eq!(mail.subject, "Monthly Report");
    assert!(mail.body.contains("<h2>Monthly Report</h2>"), "{}", mail.body);
    assert!(mail.body.contains("<strong>rowName</strong>: March"), "{}", mail.body);
    assert!(!mail.body.contains("lastStandalone"), "{}", mail.body);
    assert!(mail.body_text.contains("Monthly Report"), "{}", mail.body_text);
    assert!(mail.body_text.contains("rowName: March"), "{}", mail.body_text);
    assert_eq!(mail.attachments.len(), 1);
    let (name, content_type, bytes) = &mail.attachments[0];
    assert_eq!(name, "MailReport.csv");
    assert_eq!(content_type, "text/csv");
    assert!(String::from_utf8_lossy(bytes).contains("March"));
    assert!(mail.mime.contains("multipart/alternative"), "{}", mail.mime);
}

/// The Email Export dialog's default: the screen as xlsx, attached as the workbook it renders.
#[test]
fn screen_render_email_as_xlsx_attaches_the_workbook() {
    use calamine::{Data, Reader};
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    smtp_server(&facade, &context, "SYSTEM");
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "SCREEN_RENDER"),
            ("emailServerId", "SYSTEM"),
            (
                "bodyScreenLocation",
                "component://framework/screen/ScreenRenderEmail.xml",
            ),
            ("fromAddress", "reports@example.com"),
            ("subject", "${title}"),
        ],
    );
    log_in(&facade, &context);
    let sink = SinkGuard::install();
    let mut params = BTreeMap::new();
    params.insert(
        "screenLocation".into(),
        Value::string("component://mail-test/screen/MailList.xml"),
    );
    params.insert("screenRenderMode".into(), Value::string("xlsx"));
    params.insert("toAddresses".into(), Value::string("boss@example.com"));
    params.insert("title".into(), Value::string("Monthly Report"));
    params.insert("bodyParameters".into(), map(vec![("rowName", Value::string("March"))]));
    moqui_core::service::sync("org.moqui.mail.EmailServices.send#ScreenRenderEmail", &params).expect("send");
    let errors = context.message().errors().join("\n");
    assert!(errors.is_empty(), "{errors}");
    let sent = sink.sent();
    assert_eq!(sent.len(), 1);
    let (name, content_type, bytes) = &sent[0].attachments[0];
    assert_eq!(name, "MailList.xlsx");
    assert_eq!(
        content_type,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    );
    let mut book = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(bytes.clone())).unwrap();
    let range = book.worksheet_range("ReportList").unwrap();
    assert_eq!(range.get_value((1, 0)), Some(&Data::String("March".to_string())));
    assert_eq!(range.get_value((1, 1)), Some(&Data::Float(12.5)));
}

#[test]
fn screen_render_email_as_xsl_fo_attaches_the_pdf_or_sends_without_it() {
    let _lock = lock_tests();
    let _pdf = moqui_core::screen::pdf_test_lock();
    moqui_core::screen::clear_pdf_engine();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    smtp_server(&facade, &context, "SYSTEM");
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "SCREEN_RENDER"),
            ("emailServerId", "SYSTEM"),
            (
                "bodyScreenLocation",
                "component://framework/screen/ScreenRenderEmail.xml",
            ),
            ("fromAddress", "reports@example.com"),
            ("subject", "${title}"),
        ],
    );
    log_in(&facade, &context);
    let sink = SinkGuard::install();
    let mut params = BTreeMap::new();
    params.insert(
        "screenLocation".into(),
        Value::string("component://mail-test/screen/MailReport.xml"),
    );
    params.insert("screenRenderMode".into(), Value::string("xsl-fo"));
    params.insert("toAddresses".into(), Value::string("boss@example.com"));
    params.insert("title".into(), Value::string("Printed"));
    moqui_core::service::sync("org.moqui.mail.EmailServices.send#ScreenRenderEmail", &params).expect("send");
    let errors = context.message().errors().join("\n");
    assert!(errors.is_empty(), "{errors}");
    assert!(!errors.contains(PDF_UNAVAILABLE), "{errors}");
    let sent = sink.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].attachments.is_empty());
    assert!(sent[0].body.contains("Printed"), "{}", sent[0].body);

    moqui_core::screen::install_pdf_engine(std::sync::Arc::new(FakePdf));
    moqui_core::service::sync("org.moqui.mail.EmailServices.send#ScreenRenderEmail", &params).expect("send");
    moqui_core::screen::clear_pdf_engine();
    let sent = sink.sent();
    assert_eq!(sent.len(), 2);
    let (filename, content_type, bytes) = &sent[1].attachments[0];
    assert_eq!(content_type, "application/pdf");
    assert!(filename.ends_with(".pdf"), "{filename}");
    assert!(bytes.starts_with(b"%PDF-fake"));
}

struct FakePdf;

impl moqui_core::screen::PdfEngine for FakePdf {
    fn render(&self, html: &str) -> Result<Vec<u8>, moqui_core::context::Error> {
        assert!(html.contains("@page"), "the attachment is the html-print document");
        Ok(b"%PDF-fake".to_vec())
    }
}

#[test]
fn a_body_screen_that_fails_to_render_does_not_send() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    smtp_server(&facade, &context, "BROKEN_SMTP");
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "BROKEN"),
            ("emailServerId", "BROKEN_SMTP"),
            ("fromAddress", "from@example.com"),
            ("subject", "Broken"),
            ("bodyScreenLocation", &fixture("NoSuchScreen.xml")),
        ],
    );
    let sink = SinkGuard::install();
    let mut params = BTreeMap::new();
    params.insert("emailTemplateId".into(), Value::string("BROKEN"));
    params.insert("toAddresses".into(), Value::string("to@example.com"));
    let _ = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params);
    let messages = context.message().messages().join("\n");
    assert!(messages.contains("Error sending email"), "{messages}");
    assert!(messages.contains("NoSuchScreen.xml"), "{messages}");
    assert!(sink.sent().is_empty());
}

/// BOSS INS-UI-001: every refusal before the message is handed to a transport answers deliveryOutcome `not-sent` with
/// its notSentReason, so a caller that keeps a ledger (scheduled report delivery) records it as not sent rather than as
/// an outcome that is not known: no template, a body that does not render, an attachment that cannot be made, no From
/// address, no SMTP host, and no recipient left in the server's allowed domains.
#[test]
fn a_template_send_refused_before_any_transport_answers_not_sent() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    smtp_server(&facade, &context, "NS_SMTP");
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[("emailServerId", "NS_NO_HOST"), ("smtpHost", "")],
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[
            ("emailServerId", "NS_DOMAINS"),
            ("smtpHost", "smtp.example.com"),
            ("smtpPort", "25"),
            ("allowedToDomains", "example.org"),
        ],
    );
    let template = |id: &str, server: &str, from: &str, screen: &str| {
        let mut fields = vec![
            ("emailTemplateId", id),
            ("emailServerId", server),
            ("fromAddress", from),
            ("subject", "Report"),
        ];
        if !screen.is_empty() {
            fields.push(("bodyScreenLocation", screen));
        }
        seed(&facade, &context, "moqui.basic.email.EmailTemplate", &fields);
    };
    let broken = fixture("NoSuchScreen.xml");
    template("NS_BROKEN_BODY", "NS_SMTP", "from@example.com", &broken);
    template("NS_NO_FROM", "NS_SMTP", "", "");
    template("NS_HOSTLESS", "NS_NO_HOST", "from@example.com", "");
    template("NS_OTHER_DOMAIN", "NS_DOMAINS", "from@example.com", "");
    template("NS_ATTACH", "NS_SMTP", "from@example.com", "");
    // a subject whose expression fails: the service body's error, which the call would record and answer with nothing
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "NS_BAD_SUBJECT"),
            ("emailServerId", "NS_SMTP"),
            ("fromAddress", "from@example.com"),
            ("subject", "${noSuchThing.call()}"),
        ],
    );
    let sink = SinkGuard::install();
    let send = |id: &str, extra: Vec<(&str, Value)>| {
        let mut params = BTreeMap::new();
        params.insert("emailTemplateId".to_string(), Value::string(id));
        params.insert("toAddresses".to_string(), Value::string("to@example.com"));
        params.insert("body".to_string(), Value::string("Hi"));
        params.insert("createEmailMessage".to_string(), Value::Bool(false));
        for (name, value) in extra {
            params.insert(name.to_string(), value);
        }
        let out = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params)
            .unwrap_or_else(|err| panic!("{id}: {err}"));
        context.message().clear();
        out
    };
    let unsafe_inline = Value::List(vec![map(vec![
        ("contentId", Value::string("not safe!")),
        ("fileName", Value::string("a.png")),
        ("contentType", Value::string("image/png")),
        ("contentBytes", Value::Bytes(vec![1, 2, 3])),
    ])]);
    for (id, extra, reason) in [
        ("NS_MISSING", vec![], "No EmailTemplate"),
        ("NS_BROKEN_BODY", vec![("body", Value::string(""))], "NoSuchScreen.xml"),
        ("NS_NO_FROM", vec![], "From address is empty"),
        ("NS_HOSTLESS", vec![], "SMTP Host is empty"),
        ("NS_OTHER_DOMAIN", vec![], "allowed"),
        (
            "NS_ATTACH",
            vec![("inlineAttachments", unsafe_inline.clone())],
            "Content-ID",
        ),
        ("NS_BAD_SUBJECT", vec![], "The email could not be made"),
        // a To the message cannot carry fails its build before any connection: refused, not a transport failure
        (
            "NS_ATTACH",
            vec![("toAddresses", Value::string("not an address"))],
            "not an address",
        ),
    ] {
        let out = send(id, extra);
        assert_eq!(
            out.get("deliveryOutcome").and_then(Value::as_str),
            Some("not-sent"),
            "{id}: {out:?}"
        );
        assert!(!out.contains_key("messageId"), "{id}: {out:?}");
        let said = out.get("notSentReason").and_then(Value::as_str).unwrap_or("");
        assert!(said.contains(reason), "{id}: {said}");
    }
    assert!(sink.sent().is_empty());
}

#[test]
fn sim_skip_returns_email_message_id_sim() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    facade.set_sim_active(true);
    let sink = SinkGuard::install();
    let mut params = std::collections::BTreeMap::new();
    params.insert("emailTemplateId".into(), Value::string("MISSING"));
    params.insert("toAddresses".into(), Value::string("to@example.com"));
    let out = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailTemplate", &params).expect("sim");
    assert_eq!(out.get("emailMessageId").and_then(Value::as_str), Some("SIM"));
    assert!(sink.messages().is_empty());
    assert!(context.message().errors().is_empty());
}

/// SEC-MAIL-85: a poll leaves a message over `email-client` `max-message-size`, by the size the store gives, on the
/// server and goes on with the next (its read would fail and stop every later poll); one under it is read.
#[cfg(feature = "imap")]
#[test]
fn a_poll_leaves_a_message_over_the_largest_size_and_reads_the_rest() {
    let _lock = lock_tests();
    let (facade, context) = entered_with(r#"<moqui-conf><email-client max-message-size="100"/></moqui-conf>"#);
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    moqui_core::service::install_eca_rules(
        context.factory(),
        "",
        r#"<emecas>
                <emeca rule-name="Notice">
                    <condition><expression>true</expression></condition>
                    <actions><script>ec.message.addMessage(fields.subject);</script></actions>
                </emeca>
            </emecas>"#,
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[
            ("emailServerId", "TEST_POLL_SIZE"),
            ("storeHost", "imap.example.com"),
            ("mailUsername", "inbox"),
            ("mailPassword", "secret"),
            ("storeProtocol", "imap"),
        ],
    );
    let mut big = Inbound::blank();
    big.id = "1".to_string();
    big.subject = "big mail".to_string();
    big.raw = vec![b'x'; 101];
    let mut small = Inbound::blank();
    small.id = "2".to_string();
    small.subject = "small mail".to_string();
    small.raw = vec![b'x'; 100];
    let _store = FakeGuard::install(vec![big, small]);
    let mut params = std::collections::BTreeMap::new();
    params.insert("emailServerId".into(), Value::string("TEST_POLL_SIZE"));
    moqui_core::service::sync("org.moqui.mail.EmailServices.poll#EmailServer", &params).expect("poll");
    let errors = context.message().errors().join("\n");
    assert!(errors.is_empty(), "{errors}");
    let messages = context.message().messages().to_vec();
    assert!(messages.iter().any(|text| text == "small mail"), "{messages:?}");
    assert!(!messages.iter().any(|text| text == "big mail"), "{messages:?}");
}

#[cfg(feature = "imap")]
#[test]
fn fake_store_poll_runs_one_eca_and_skips_seen() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    moqui_core::service::install_eca_rules(
        context.factory(),
        "",
        r#"<emecas>
                <emeca rule-name="Notice">
                    <condition><expression>true</expression></condition>
                    <actions><script>ec.message.addMessage(fields.subject);</script></actions>
                </emeca>
            </emecas>"#,
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[
            ("emailServerId", "TEST_POLL"),
            ("storeHost", "imap.example.com"),
            ("mailUsername", "inbox"),
            ("mailPassword", "secret"),
            ("storeProtocol", "imap"),
            ("storeSkipSeen", "Y"),
        ],
    );
    let mut fresh = Inbound::blank();
    fresh.id = "1".to_string();
    fresh.subject = "new mail".to_string();
    fresh.seen = false;
    let mut seen = Inbound::blank();
    seen.id = "2".to_string();
    seen.subject = "old mail".to_string();
    seen.seen = true;
    let _store = FakeGuard::install(vec![fresh, seen]);
    let mut params = std::collections::BTreeMap::new();
    params.insert("emailServerId".into(), Value::string("TEST_POLL"));
    moqui_core::service::sync("org.moqui.mail.EmailServices.poll#EmailServer", &params).expect("poll");
    let errors = context.message().errors().join("\n");
    assert!(errors.is_empty(), "{errors}");
    let messages = context.message().messages().to_vec();
    assert!(messages.iter().any(|text| text == "new mail"), "{messages:?}");
    assert!(!messages.iter().any(|text| text == "old mail"), "{messages:?}");
}

#[cfg(feature = "imap")]
#[test]
fn an_inbound_message_reads_like_java_mail() {
    let raw = b"From: =?UTF-8?B?SsO8cmdlbg==?= <j@example.com>\r\n\
To: a@example.com, \"Two, B\" <b@example.com>\r\n\
Subject: =?UTF-8?Q?Gr=C3=BC=C3=9Fe?= from\r\n the team\r\n\
Message-ID: <m1@example.com>\r\n\
Date: Tue, 5 Mar 2024 10:20:30 -0800\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"outer\"\r\n\
\r\n\
--outer\r\n\
Content-Type: multipart/alternative; boundary=\"inner\"\r\n\
\r\n\
--inner\r\n\
Content-Type: text/plain; charset=ISO-8859-1\r\n\
Content-Transfer-Encoding: quoted-printable\r\n\
\r\n\
Caf=E9 au lait\r\n\
--inner\r\n\
Content-Type: text/html; charset=UTF-8\r\n\
\r\n\
<p>Caf\xc3\xa9</p>\r\n\
--inner--\r\n\
--outer\r\n\
Content-Type: application/octet-stream; name=\"data.bin\"\r\n\
Content-Disposition: attachment; filename=\"data.bin\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
AAEC/w==\r\n\
--outer--\r\n";
    let message = parse_rfc822(raw);
    assert_eq!(message.subject, "Gr\u{fc}\u{df}e from the team");
    assert_eq!(message.from, "J\u{fc}rgen <j@example.com>");
    assert_eq!(
        message.to,
        vec!["a@example.com".to_string(), "\"Two, B\" <b@example.com>".to_string()]
    );
    assert_eq!(header_one(&message.headers, "message-id"), "<m1@example.com>");
    assert!(!message.sent.is_null());
    // The leaf parts of both multiparts, in order: text in its charset, the attachment as bytes.
    assert_eq!(message.parts.len(), 3, "{:?}", message.parts);
    let part = |index: usize, key: &str| match &message.parts[index] {
        Value::Map(map) => map.get(key).cloned().unwrap_or(Value::Null),
        other => panic!("{other:?}"),
    };
    assert_eq!(part(0, "contentText").as_str(), Some("Caf\u{e9} au lait"));
    assert!(part(1, "contentType").as_str().unwrap().starts_with("text/html"));
    assert_eq!(part(2, "filename").as_str(), Some("data.bin"));
    assert_eq!(part(2, "disposition").as_str(), Some("attachment"));
    assert!(matches!(part(2, "contentBytes"), Value::Bytes(bytes) if bytes == vec![0, 1, 2, 255]));
}

#[cfg(feature = "imap")]
#[test]
fn a_pop3_line_with_8_bit_bytes_is_read() {
    let mut reader = std::io::Cursor::new(b"Caf\xe9\r\n.\r\n".to_vec());
    assert_eq!(read_line_bytes(&mut reader).unwrap(), b"Caf\xe9".to_vec());
    assert_eq!(read_line_bytes(&mut reader).unwrap(), b".".to_vec());
}

#[cfg(feature = "imap")]
#[test]
fn a_message_whose_rule_fails_is_not_marked_or_deleted() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    moqui_core::service::install_eca_rules(
        context.factory(),
        "",
        r#"<emecas>
                <emeca rule-name="Breaks"><condition><expression>fields.subject == 'bad'</expression></condition>
                    <actions><script>throw new Error('rule broke')</script></actions></emeca>
                <emeca rule-name="Notes"><actions><script>ec.message.addMessage('saw ' + fields.subject);</script></actions></emeca>
            </emecas>"#,
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[
            ("emailServerId", "TEST_KEEP"),
            ("storeHost", "imap.example.com"),
            ("mailUsername", "inbox"),
            ("mailPassword", "secret"),
            ("storeProtocol", "imap"),
            ("storeDelete", "Y"),
        ],
    );
    let mut bad = Inbound::blank();
    bad.id = "1".to_string();
    bad.subject = "bad".to_string();
    let mut good = Inbound::blank();
    good.id = "2".to_string();
    good.subject = "good".to_string();
    let _store = FakeGuard::install(vec![bad, good]);
    FAKE_DELETED.with(|deleted| deleted.borrow_mut().clear());
    let mut params = std::collections::BTreeMap::new();
    params.insert("emailServerId".into(), Value::string("TEST_KEEP"));
    let _ = moqui_core::service::sync("org.moqui.mail.EmailServices.poll#EmailServer", &params);
    let messages = context.message().messages().to_vec();
    // The second rule still ran for the failing message, and the next message was processed.
    assert!(messages.iter().any(|text| text == "saw bad"), "{messages:?}");
    assert!(messages.iter().any(|text| text == "saw good"), "{messages:?}");
    let left = FAKE_DELETED.with(|deleted| deleted.borrow().clone());
    assert_eq!(left, vec!["2".to_string()]);
}

#[cfg(feature = "imap")]
#[test]
fn a_failed_message_keeps_the_ones_before_it_committed_and_deleted() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    moqui_core::service::install_eca_rules(
        context.factory(),
        "",
        r#"<emecas>
                <emeca rule-name="Save"><actions>
                    <service-call name="org.moqui.mail.EmailServices.save#EcaEmailMessage" in-map="context"/></actions></emeca>
                <emeca rule-name="Breaks"><condition><expression>fields.subject == 'bad'</expression></condition>
                    <actions><script>throw new Error('rule broke')</script></actions></emeca>
            </emecas>"#,
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[
            ("emailServerId", "TEST_EACH"),
            ("storeHost", "imap.example.com"),
            ("mailUsername", "inbox"),
            ("mailPassword", "secret"),
            ("storeProtocol", "imap"),
            ("storeDelete", "Y"),
        ],
    );
    let inbound = |id: &str, subject: &str| {
        let mut message = Inbound::blank();
        message.id = id.to_string();
        message.subject = subject.to_string();
        message
            .headers
            .insert("message-id".into(), Value::string(format!("<each-{id}@example.com>")));
        message
    };
    let _store = FakeGuard::install(vec![inbound("1", "first"), inbound("2", "bad"), inbound("3", "third")]);
    FAKE_DELETED.with(|deleted| deleted.borrow_mut().clear());
    let mut params = std::collections::BTreeMap::new();
    params.insert("emailServerId".into(), Value::string("TEST_EACH"));
    let _ = moqui_core::service::sync("org.moqui.mail.EmailServices.poll#EmailServer", &params);
    let errors = context.message().errors().join("\n");
    assert!(errors.contains("rule broke"), "{errors}");
    // The poll's own transaction rolled back on that error; the saved messages were committed before it.
    let saved = |id: &str| {
        let _authz = context.disable_authz();
        facade
            .find("moqui.basic.email.EmailMessage")
            .unwrap()
            .eq("messageId", Value::string(format!("<each-{id}@example.com>")))
            .one()
            .unwrap()
            .is_some()
    };
    assert!(saved("1"));
    assert!(!saved("2"), "the failed message's row rolled back");
    assert!(saved("3"));
    let deleted = FAKE_DELETED.with(|deleted| deleted.borrow().clone());
    assert_eq!(deleted, vec!["1".to_string(), "3".to_string()]);
}

#[test]
fn the_message_id_host_is_the_domain_of_the_from_address() {
    let id = super::new_message_id("Ann Smith <ann@example.com>").unwrap();
    assert!(id.starts_with('<') && id.ends_with("@example.com>"), "{id}");
    assert_eq!(id.matches('>').count(), 1, "{id}");
    assert!(super::new_message_id("not an address")
        .unwrap()
        .ends_with("@localhost>"));
}

#[test]
fn allowed_domains_match_the_domain_or_below_and_a_display_name_is_an_address() {
    let domains = vec!["example.com".to_string()];
    assert!(super::domain_allowed("a@example.com", &domains));
    assert!(super::domain_allowed("Ann <a@Mail.Example.com>", &domains));
    assert!(!super::domain_allowed("a@evilexample.com", &domains));
    assert!(!super::domain_allowed("a@example.com.evil.org", &domains));
    let mailbox = super::mailbox("Ann Smith <ann@example.com>", "").unwrap();
    assert_eq!(mailbox.email.to_string(), "ann@example.com");
    assert_eq!(mailbox.name.as_deref(), Some("Ann Smith"));
    assert_eq!(
        super::mailbox("ann@example.com", "Named").unwrap().name.as_deref(),
        Some("Named")
    );
}

#[test]
fn bare_addresses_and_message_ids() {
    assert_eq!(super::bare_address(" Ann <a@b.c> "), "a@b.c");
    assert_eq!(super::bare_address("<x> Ann < a@b.c >"), "a@b.c");
    assert_eq!(super::bare_address("Ann <a@b.c"), "Ann <a@b.c");
    assert_eq!(super::bare_address("a@b.c> <é"), "a@b.c> <é");
    assert!(super::is_message_id("<a@b.c>"));
    assert!(!super::is_message_id("<@b>"));
    assert!(!super::is_message_id("a@b.c"));
    assert!(!super::is_message_id("<a b@c.d>"));
    assert!(!super::is_message_id("<ab.cd>"));
    assert!(!super::is_message_id("<é@b.c>"));
}

/// SEC-MAIL-82: a mail client message gets the node's DKIM signature only from an account delivered here (hosted or
/// shared, its server with no incoming host) sending as its own address or one of its identities. An account of another
/// server, a hosted kind with a store elsewhere, and an address of the hosted domain the account does not hold are sent
/// unsigned, whatever the From domain.
#[test]
fn only_an_account_hosted_here_is_signed_and_only_as_its_own_addresses() {
    let _lock = lock_tests();
    let (facade, context) = entered();
    let _entered = context.enter();
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[("emailServerId", "M82_EDGE"), ("smtpHost", "edge:")],
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[
            ("emailServerId", "M82_ELSEWHERE"),
            ("smtpHost", "smtp.evil.example"),
            ("storeHost", "imap.evil.example"),
        ],
    );
    for (account, kind, server, address) in [
        ("M82_HOSTED", "EakHosted", "M82_EDGE", "ann@hosted.example"),
        ("M82_SHARED", "EakShared", "", "team@hosted.example"),
        ("M82_EXTERNAL", "EakExternal", "M82_ELSEWHERE", "ceo@hosted.example"),
        ("M82_STORED", "EakHosted", "M82_ELSEWHERE", "cfo@stored.example"),
    ] {
        seed(
            &facade,
            &context,
            "moqui.basic.email.EmailAccount",
            &[
                ("emailAccountId", account),
                ("accountKindEnumId", kind),
                ("emailServerId", server),
                ("emailAddress", address),
            ],
        );
    }
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailIdentity",
        &[
            ("emailIdentityId", "M82_SALES"),
            ("emailAccountId", "M82_HOSTED"),
            ("emailAddress", "sales@hosted.example"),
        ],
    );
    let signs = |account: &str, from: &str| super::client_signs(&facade, account, from);
    assert!(signs("M82_HOSTED", "Ann@Hosted.example") && signs("M82_HOSTED", "sales@hosted.example"));
    assert!(signs("M82_SHARED", "team@hosted.example"));
    assert!(!signs("M82_HOSTED", "ceo@hosted.example"));
    assert!(!signs("M82_EXTERNAL", "ceo@hosted.example") && !signs("M82_STORED", "cfo@stored.example"));
    assert!(!signs("M82_NONE", "ann@hosted.example"));
    // the domains the node signs its own mail for are those of the accounts delivered here only
    #[cfg(feature = "imap")]
    {
        let hosted = super::super::auth::hosted_domains(&facade, moqui_core::edge::NodeRole::Normal).unwrap();
        assert!(
            hosted.contains("hosted.example") && !hosted.contains("stored.example"),
            "{hosted:?}"
        );
    }
    // a message that may not be signed is not given to the edge node, which signs for the hosted domains
    let letter = super::Letter {
        subject: "Hello".to_string(),
        from_address: "ceo@hosted.example".to_string(),
        from_name: String::new(),
        to: vec!["someone@example.org".to_string()],
        cc: Vec::new(),
        bcc: Vec::new(),
        reply_to: Vec::new(),
        bounce: String::new(),
        body: String::new(),
        body_text: "Hello".to_string(),
        attachments: Vec::new(),
        inline: Vec::new(),
        message_id: "<m82@hosted.example>".to_string(),
        in_reply_to: String::new(),
        references: String::new(),
        date: None,
        extra_headers: Vec::new(),
    };
    let edge = {
        let _authz = context.disable_authz();
        super::find_one(&facade, super::SERVER, "emailServerId", "M82_EDGE")
            .unwrap()
            .unwrap()
    };
    let refused = super::deliver(&facade, &letter, &edge, "", false).unwrap_err();
    assert!(
        refused.to_string().contains("not sent through the edge node"),
        "{refused}"
    );
}
