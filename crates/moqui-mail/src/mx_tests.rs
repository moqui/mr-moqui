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

//! The MX delivery's pieces: the MTA-STS policy and its MX patterns (and enforce in a session), the retry schedule, a
//! null MX, A and AAAA answers that fail, and one session with a fake MX on 127.0.0.1 (through `mail-delivery@mx-override`):
//! each recipient's answer, sent, refused for good or tried again. With the entity facade: a try's answers committed
//! when its report cannot be queued (and not delivered again), and the reports, partial and final.

use std::io::{BufRead, BufReader, Write};
use std::net::IpAddr;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use super::*;

#[test]
fn an_mta_sts_policy_names_the_mx_hosts_it_allows() {
    let text = "version: STSv1\r\nmode: enforce\r\nmx: mail.example.com\r\nmx: *.example.net\r\nmax_age: 86400\r\n";
    let policy = sts::Policy::parse(text, "20261101").unwrap();
    assert!(policy.enforce);
    assert_eq!(policy.max_age, Duration::from_secs(86_400));
    assert!(policy.allows("mail.example.com."));
    assert!(policy.allows("MX1.example.net"));
    assert!(!policy.allows("a.b.example.net"), "a wildcard is one label");
    assert!(!policy.allows("example.net"));
    assert!(!policy.allows("evil.example.com"));
    let testing = sts::Policy::parse("version: STSv1\nmode: testing\nmx: mail.example.com\n", "1").unwrap();
    assert!(!testing.enforce);
    assert!(sts::Policy::parse("mode: enforce\n", "1").is_none(), "no version");
    assert!(sts::Policy::parse("version: STSv1\n", "1").is_none(), "no mode");
}

#[test]
fn each_pairing_with_rows_due_gets_its_share_of_the_sessions() {
    assert_eq!(node_share(0, 0), MAX_IN_FLIGHT);
    assert_eq!(node_share(1, 1), MAX_IN_FLIGHT, "one pairing has them all");
    assert_eq!(
        node_share(1, 2),
        MAX_IN_FLIGHT - 1,
        "one held back for another pairing's first row"
    );
    assert_eq!(node_share(2, 2), (MAX_IN_FLIGHT - 1) / 2);
    assert_eq!(node_share(MAX_IN_FLIGHT * 3, MAX_IN_FLIGHT * 3), 1, "at least one each");
    let mut flight = Flight::default();
    flight.nodes.insert("node-a".to_string(), 2);
    release(&mut flight, "node-a");
    assert_eq!(flight.nodes.get("node-a"), Some(&1));
    release(&mut flight, "node-a");
    release(&mut flight, "node-b");
    assert!(flight.nodes.is_empty());
}

#[test]
fn the_retry_wait_doubles_to_four_hours() {
    assert_eq!(retry_after(1), Duration::from_secs(300));
    assert_eq!(retry_after(2), Duration::from_secs(600));
    assert_eq!(retry_after(5), Duration::from_secs(4800));
    assert_eq!(retry_after(7), Duration::from_secs(4 * 3600));
    assert_eq!(retry_after(40), Duration::from_secs(4 * 3600));
    assert_eq!(domain_of(" Ann@Example.COM. "), "example.com");
}

/// A fake MX: refuses for good each recipient whose address starts with `bounce`, for now each starting with `later`,
/// takes the rest; keeps each message with its MAIL FROM line first.
fn fake_mx() -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let taken = Arc::new(Mutex::new(Vec::new()));
    let keep = Arc::clone(&taken);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let keep = Arc::clone(&keep);
            std::thread::spawn(move || mx_session(stream, &keep));
        }
    });
    (port, taken)
}

fn mx_session(stream: TcpStream, taken: &Mutex<Vec<String>>) {
    let mut writer = stream.try_clone().unwrap();
    let mut reader = BufReader::new(stream);
    let mut say = |line: &str| writer.write_all(format!("{line}\r\n").as_bytes());
    if say("220 mx.test ESMTP").is_err() {
        return;
    }
    let (mut sender, mut accepted) = (String::new(), 0);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let upper = line.trim_end().to_ascii_uppercase();
        let answer = if upper.starts_with("EHLO") {
            "250-mx.test\r\n250 8BITMIME".to_string()
        } else if upper.starts_with("MAIL FROM") {
            sender = line.trim_end().to_string();
            "250 2.1.0 Ok".to_string()
        } else if upper.starts_with("RCPT TO:<BOUNCE") {
            "550 5.1.1 User unknown".to_string()
        } else if upper.starts_with("RCPT TO:<LATER") {
            "451 4.2.0 Mailbox busy".to_string()
        } else if upper.starts_with("RCPT TO") {
            accepted += 1;
            "250 2.1.5 Ok".to_string()
        } else if upper == "DATA" && accepted > 0 {
            if say("354 Go ahead").is_err() {
                return;
            }
            let mut message = String::new();
            loop {
                let mut data = String::new();
                if reader.read_line(&mut data).unwrap_or(0) == 0 {
                    return;
                }
                if data == ".\r\n" {
                    break;
                }
                message.push_str(&data);
            }
            taken.lock().unwrap().push(format!("{sender}\r\n{message}"));
            "250 2.0.0 Ok: queued as MX1".to_string()
        } else if upper == "QUIT" {
            let _ = say("221 2.0.0 Bye");
            return;
        } else {
            "250 2.0.0 Ok".to_string()
        };
        if say(&answer).is_err() {
            return;
        }
    }
}

/// Held by a test while it sets and uses the process-wide `mail-delivery@mx-override`.
static OVERRIDE: Mutex<()> = Mutex::new(());

#[test]
fn a_session_answers_each_recipient_and_a_host_not_reached_waits() {
    let _override = OVERRIDE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (port, taken) = fake_mx();
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    moqui_lib::env::set_property(
        "moqui_conf__mail_delivery__mx_override",
        format!("mx-unit.test=127.0.0.1:{port},mx-closed.test=127.0.0.1:{closed}"),
    );
    let raw = b"From: a@example.com\r\nTo: ok@mx-unit.test\r\nSubject: Hi\r\n\r\nHello\r\n";
    let recipients: Vec<String> = ["ok@mx-unit.test", "bounce@mx-unit.test", "later@mx-unit.test"]
        .iter()
        .map(ToString::to_string)
        .collect();
    let deadline = Instant::now() + Duration::from_secs(30);
    let answers = deliver_domain("mx-unit.test", "bounce+item1@bounce.test", &recipients, raw, deadline);
    assert!(
        matches!(&answers[0].1, Answer::Sent(reply) if reply.starts_with("250")),
        "{answers:?}"
    );
    assert!(
        matches!(&answers[1].1, Answer::Refused(reply) if reply.contains("550")),
        "{answers:?}"
    );
    assert!(
        matches!(&answers[2].1, Answer::Later(reply) if reply.contains("451")),
        "{answers:?}"
    );
    let taken = taken.lock().unwrap().clone();
    assert_eq!(taken.len(), 1);
    assert!(
        taken[0].starts_with("MAIL FROM:<bounce+item1@bounce.test>"),
        "{}",
        taken[0]
    );
    assert!(taken[0].contains("\r\nSubject: Hi\r\n"));
    // a null sender stays null; nobody accepted: no data
    let answers = deliver_domain("mx-unit.test", "", &["bounce@mx-unit.test".to_string()], raw, deadline);
    assert!(matches!(&answers[0].1, Answer::Refused(_)), "{answers:?}");
    // the MX not reached: every recipient waits
    let answers = deliver_domain(
        "mx-closed.test",
        "a@example.com",
        &["x@mx-closed.test".to_string()],
        raw,
        deadline,
    );
    assert!(
        matches!(&answers[0].1, Answer::Later(reply) if reply.contains("no MX of mx-closed.test took the message")),
        "{answers:?}"
    );
}

/// SEC-MAIL-66: a recipient domain in `mail-delivery@mx-require-tls` gets nothing in clear text from an MX that offers no
/// STARTTLS (the try waits, to bounce after `mail-delivery@days`); a domain not listed is still delivered to it, as
/// before. `*` lists every domain.
#[test]
fn a_domain_that_requires_tls_gets_no_clear_text_and_another_still_does() {
    let _override = OVERRIDE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (port, taken) = fake_mx();
    moqui_lib::env::set_property(
        "moqui_conf__mail_delivery__mx_override",
        format!("tls-required.test=127.0.0.1:{port},tls-free.test=127.0.0.1:{port}"),
    );
    moqui_lib::env::set_property(
        "moqui_conf__mail_delivery__mx_require_tls",
        "other.test, TLS-Required.test.".to_string(),
    );
    let raw = b"From: a@example.com\r\nSubject: Hi\r\n\r\nHello\r\n";
    let deadline = Instant::now() + Duration::from_secs(30);
    let to = |domain: &str| deliver_domain(domain, "a@example.com", &[format!("ok@{domain}")], raw, deadline);
    let required = to("tls-required.test");
    let free = to("tls-free.test");
    moqui_lib::env::set_property("moqui_conf__mail_delivery__mx_require_tls", "*".to_string());
    let all = to("tls-free.test");
    moqui_lib::env::set_property("moqui_conf__mail_delivery__mx_require_tls", String::new());
    assert!(
        matches!(&required[0].1, Answer::Later(reply) if reply.contains("no STARTTLS, and mail-delivery@mx-require-tls requires it")),
        "{required:?}"
    );
    assert!(
        matches!(&free[0].1, Answer::Sent(reply) if reply.starts_with("250")),
        "{free:?}"
    );
    assert!(matches!(&all[0].1, Answer::Later(_)), "{all:?}");
    let taken = taken.lock().unwrap().clone();
    assert_eq!(taken.len(), 1, "only the domain not listed was sent the message");
}

/// SEC-OUT-04, SEC-MAIL-66: an MX host's internal addresses are never tried, and a domain whose hosts have only
/// internal ones is refused, so a recipient domain's DNS cannot point the node at its own network.
#[test]
fn an_mx_host_with_only_internal_addresses_is_not_tried() {
    let records = crate::dns::records();
    records.fix_mx("inside.test", &[(10, "mx.inside.test")]);
    records.fix_ips(
        "mx.inside.test",
        &["127.0.0.1".parse().unwrap(), "169.254.169.254".parse().unwrap()],
    );
    assert!(
        matches!(hosts("inside.test", None), Err(Answer::Refused(reply)) if reply.contains("has no public address")),
        "an internal MX"
    );
    records.fix_mx("mixed.test", &[(10, "mx.mixed.test")]);
    records.fix_ips(
        "mx.mixed.test",
        &["10.0.0.5".parse().unwrap(), "93.184.216.34".parse().unwrap()],
    );
    let found = hosts("mixed.test", None).unwrap_or_else(|_| panic!("a public address"));
    assert_eq!(found[0].1, vec!["93.184.216.34".parse::<IpAddr>().unwrap()]);
}

#[test]
fn a_null_mx_refuses_and_enforce_needs_the_policys_hosts_and_starttls() {
    let records = crate::dns::records();
    records.fix_mx("nullmx.test", &[(0, ".")]);
    assert!(
        matches!(hosts("nullmx.test", None), Err(Answer::Refused(reply)) if reply.starts_with("556 5.1.10")),
        "a null MX"
    );
    records.fix_mx("sts.test", &[(10, "mx1.sts.test")]);
    let policy = sts::Policy::parse("version: STSv1\nmode: enforce\nmx: mx9.sts.test\n", "1").unwrap();
    assert!(
        matches!(hosts("sts.test", Some(&policy)), Err(Answer::Later(reply)) if reply.contains("MTA-STS")),
        "no MX host in the policy"
    );
    // a host without STARTTLS, under enforce: no session
    let (port, taken) = fake_mx();
    let target = Target {
        host: "mx.test",
        address: SocketAddr::from(([127, 0, 0, 1], port)),
        secure: Some(TlsRule::MtaSts),
        deadline: Instant::now() + Duration::from_secs(30),
    };
    let refused = session(
        &target,
        "a@example.com",
        &["ok@sts.test".to_string()],
        b"Subject: x\r\n\r\nx\r\n",
    );
    assert!(
        matches!(&refused, Err(reason) if reason.contains("no STARTTLS")),
        "{refused:?}"
    );
    assert!(taken.lock().unwrap().is_empty());
    // the try's time already out: nothing is sent
    let late = Target {
        deadline: Instant::now(),
        ..target
    };
    assert!(session(&late, "a@example.com", &["ok@sts.test".to_string()], b"x").is_err());
}

/// A fake MX that writes `first`, then `each` every `pause`, until the client goes.
fn endless_mx(first: &'static [u8], each: Vec<u8>, pause: Duration) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let each = each.clone();
            std::thread::spawn(move || {
                if stream.write_all(first).is_err() {
                    return;
                }
                while stream.write_all(&each).is_ok() {
                    std::thread::sleep(pause);
                }
            });
        }
    });
    port
}

/// SEC-MAIL-83: an MX that sends its greeting a byte at a time, each well within a read's timeout, is closed at the
/// try's deadline, and one that sends a line with no end is closed past `MAX_SESSION_REPLIES`; neither holds the
/// session (lettre reads a reply line to its end, with a timeout of one read). A session under both still delivers
/// (`a_session_answers_each_recipient_and_a_host_not_reached_waits`).
#[test]
fn an_mx_that_never_ends_a_reply_is_closed_at_the_deadline_or_the_byte_limit() {
    let run = |port: u16, within: Duration| {
        let (done, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let target = Target {
                host: "mx.test",
                address: SocketAddr::from(([127, 0, 0, 1], port)),
                secure: None,
                deadline: Instant::now() + within,
            };
            let started = Instant::now();
            let outcome = session(
                &target,
                "a@example.com",
                &["ok@mx.test".to_string()],
                b"Subject: x\r\n\r\nx\r\n",
            );
            let _ = done.send((outcome, started.elapsed()));
        });
        ended
            .recv_timeout(within + Duration::from_secs(10))
            .expect("the session ended")
    };
    let slow = endless_mx(b"2", b"2".to_vec(), Duration::from_millis(50));
    let (outcome, took) = run(slow, Duration::from_secs(2));
    assert!(outcome.is_err(), "{outcome:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
    let endless = endless_mx(b"220", vec![b'x'; 64 * 1024], Duration::ZERO);
    let (outcome, took) = run(endless, Duration::from_secs(60));
    assert!(outcome.is_err(), "{outcome:?}");
    assert!(took < Duration::from_secs(30), "{took:?}");
}

#[test]
fn an_address_lookup_that_failed_is_not_a_domain_with_no_address() {
    let not_found = || {
        mail_auth::Error::Dns(mail_auth::DnsError::RecordNotFound(
            hickory_resolver::proto::op::ResponseCode::NXDomain,
        ))
    };
    let failed = || mail_auth::Error::Dns(mail_auth::DnsError::Resolver("timed out".to_string()));
    let v4: IpAddr = "192.0.2.1".parse().unwrap();
    assert!(crate::dns::combine_ips("a.test", Err(failed()), Err(not_found())).is_err());
    assert!(crate::dns::combine_ips("a.test", Err(not_found()), Err(failed())).is_err());
    assert_eq!(
        crate::dns::combine_ips("a.test", Err(not_found()), Err(not_found())),
        Ok(Vec::new())
    );
    assert_eq!(
        crate::dns::combine_ips("a.test", Ok(vec![v4]), Err(failed())),
        Ok(vec![v4])
    );
}

/// The reports of a message to `a.test` (two recipients) and `b.test`, with the status kind listed or not.
fn two_domains(conf: &str) -> (moqui_core::context::ExecutionContext, EntityFacade, Vec<EntityValue>) {
    let (ctx, facade) = crate::sync_tests::setup_with(conf);
    let to: Vec<String> = ["ok@a.test", "no@a.test", "x@b.test"]
        .iter()
        .map(ToString::to_string)
        .collect();
    record(
        ctx.factory(),
        &facade,
        "node1",
        "item1",
        &|_: &str| "bounce+item1@bounce.test".to_string(),
        &to,
        &[],
        &[],
        b"Subject: x\r\n\r\nx\r\n",
    )
    .unwrap();
    let rows = facade
        .find(DELIVERY)
        .unwrap()
        .order_by("domain", false)
        .disable_authz()
        .list()
        .unwrap()
        .values()
        .to_vec();
    assert_eq!(rows.len(), 2);
    (ctx, facade, rows)
}

fn row(facade: &EntityFacade, domain: &str) -> EntityValue {
    facade
        .find(DELIVERY)
        .unwrap()
        .eq("domain", Value::string(domain))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap()
}

fn statuses(facade: &EntityFacade) -> Vec<(String, String)> {
    facade
        .find(queue::QUEUE_ITEM)
        .unwrap()
        .eq("kind", Value::string("mailStatus"))
        .order_by("sequenceNum", false)
        .disable_authz()
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| {
            let payload: serde_json::Value = serde_json::from_str(&field_text(row, "payload")).unwrap();
            (
                payload["status"].as_str().unwrap_or_default().to_string(),
                payload["reply"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

#[test]
fn a_try_is_committed_when_its_report_cannot_be_queued_and_is_not_tried_again() {
    // no mailStatus kind listed: every report fails to queue
    let (ctx, facade, rows) = two_domains("");
    let _entered = ctx.enter();
    let answers = vec![
        ("ok@a.test".to_string(), Answer::Sent("250 ok".to_string())),
        ("no@a.test".to_string(), Answer::Refused("550 no".to_string())),
    ];
    finish(ctx.factory(), &facade, &rows[0], 0, &answers).unwrap();
    let a = row(&facade, "a.test");
    assert_eq!(field_text(&a, "statusId"), BOUNCED, "done, not to be delivered again");
    assert_eq!(
        field_text(&a, "reportPending"),
        "Y",
        "its report waits for the next round"
    );
    assert_eq!((number(&a, "sentCount"), number(&a, "bouncedCount")), (1, 1));
    assert!(field_text(&a, "refusedText").starts_with("no@a.test: 550 no"));
    // the rows of an active pairing are read for a round: b.test's, not a.test's, which is done
    let mut client = facade.make_value("moqui.edge.EdgeClient").unwrap();
    client.set("pairedNodeId", Value::string("node1"));
    client.set("keyHash", Value::string("ab"));
    client.set("statusId", Value::string("EdgeClientActive"));
    client.create(&facade).unwrap();
    let due: Vec<String> = due_rows(&facade, &["node1".to_string()], now_millis() + 1000)
        .unwrap()
        .iter()
        .map(|row| field_text(row, "domain"))
        .collect();
    assert_eq!(due, ["b.test"]);
    assert!(report(ctx.factory(), &facade, &field_text(&a, "mailDeliveryId")).is_err());
    assert!(report_rows(&facade)
        .unwrap()
        .contains(&field_text(&a, "mailDeliveryId")));
}

const STATUS_KIND: &str = r#"<moqui-conf><edge><queue-kind name="mailStatus" service="org.moqui.mail.EmailServices.note#EdgeMailStatus"/></edge></moqui-conf>"#;

#[test]
fn a_partial_delivery_reports_the_refused_and_a_message_none_got_bounces() {
    let (ctx, facade, rows) = two_domains(STATUS_KIND);
    let _entered = ctx.enter();
    let sent = |address: &str| (address.to_string(), Answer::Sent("250 ok".to_string()));
    let refused = |address: &str| (address.to_string(), Answer::Refused("550 5.1.1 unknown".to_string()));
    finish(
        ctx.factory(),
        &facade,
        &rows[0],
        0,
        &[sent("ok@a.test"), refused("no@a.test")],
    )
    .unwrap();
    // b.test still waits: the refused go back now, as partial
    assert_eq!(
        statuses(&facade),
        [("partial".to_string(), "no@a.test: 550 5.1.1 unknown".to_string())]
    );
    assert_eq!(field_text(&row(&facade, "a.test"), "reportPending"), "N");
    finish(ctx.factory(), &facade, &rows[1], 0, &[sent("x@b.test")]).unwrap();
    let all = statuses(&facade);
    assert_eq!(all.len(), 2);
    assert_eq!(
        all[1],
        ("partial".to_string(), "no@a.test: 550 5.1.1 unknown".to_string()),
        "the last report"
    );

    // none delivered: bounced
    let (ctx, facade, rows) = two_domains(STATUS_KIND);
    let _entered = ctx.enter();
    finish(
        ctx.factory(),
        &facade,
        &rows[0],
        0,
        &[refused("ok@a.test"), refused("no@a.test")],
    )
    .unwrap();
    finish(ctx.factory(), &facade, &rows[1], 0, &[refused("x@b.test")]).unwrap();
    let all = statuses(&facade);
    let last = all.last().unwrap();
    assert_eq!(last.0, "bounced");
    assert!(last.1.contains("ok@a.test") && last.1.contains("x@b.test"), "{last:?}");
}

#[test]
fn the_servers_own_accounts_refused_are_reported_with_the_rest() {
    let (ctx, facade) = crate::sync_tests::setup_with(STATUS_KIND);
    let _entered = ctx.enter();
    record(
        ctx.factory(),
        &facade,
        "node1",
        "item2",
        &|_: &str| "bounce+item2@bounce.test".to_string(),
        &[],
        &["ann@desk.test".to_string(), "sales@server.test".to_string()],
        &["help@server.test: the server's account 101 is gone".to_string()],
        b"Subject: x\r\n\r\nx\r\n",
    )
    .unwrap();
    let local = row(&facade, LOCAL_DOMAIN);
    assert_eq!(field_text(&local, "statusId"), BOUNCED);
    assert_eq!((number(&local, "sentCount"), number(&local, "bouncedCount")), (2, 1));
    assert_eq!(field_text(&local, "reportPending"), "Y");
    report(ctx.factory(), &facade, &field_text(&local, "mailDeliveryId")).unwrap();
    assert_eq!(
        statuses(&facade),
        [(
            "partial".to_string(),
            "help@server.test: the server's account 101 is gone".to_string()
        )]
    );
}

/// A round reads only the pending rows of nodes no longer paired (HL-039): a backlog of a paired node's rows costs no
/// row read, and a row of a node that is gone still bounces, its message removed.
#[test]
fn a_round_reads_only_the_rows_of_nodes_no_longer_paired() {
    let (ctx, facade) = crate::sync_tests::setup_with("");
    let _entered = ctx.enter();
    for node in ["node1", "node2"] {
        let mut client = facade.make_value("moqui.edge.EdgeClient").unwrap();
        client.set("pairedNodeId", Value::string(node));
        client.set("keyHash", Value::string("00"));
        client.set("statusId", Value::string("EdgeClientActive"));
        client.create(&facade).unwrap();
    }
    for index in 0..40 {
        let to = [format!("x{index}@a.test")];
        record(
            ctx.factory(),
            &facade,
            if index % 2 == 0 { "node1" } else { "node2" },
            &format!("item{index}"),
            &|_: &str| "bounce@bounce.test".to_string(),
            &to,
            &[],
            &[],
            b"Subject: x\r\n\r\nx\r\n",
        )
        .unwrap();
    }
    assert_eq!(
        fail_unpaired(ctx.factory(), &facade).unwrap(),
        0,
        "no row of a paired node is read"
    );
    let to = ["y@b.test".to_string()];
    record(
        ctx.factory(),
        &facade,
        "gone",
        "itemGone",
        &|_: &str| "bounce@bounce.test".to_string(),
        &to,
        &[],
        &[],
        b"Subject: y\r\n\r\ny\r\n",
    )
    .unwrap();
    let location = format!("{CONTENT_ROOT}gone/itemGone.eml");
    assert!(ctx.factory().resource().location_bytes(&location).unwrap().is_some());
    assert_eq!(fail_unpaired(ctx.factory(), &facade).unwrap(), 1);
    let gone = row(&facade, "b.test");
    assert_eq!(field_text(&gone, "statusId"), BOUNCED);
    assert_eq!(field_text(&gone, "lastReplyText"), "the local node is not paired");
    assert!(ctx.factory().resource().location_bytes(&location).unwrap().is_none());
    // node2 is revoked: its rows bounce, node1's stay pending
    let mut client = facade.make_value("moqui.edge.EdgeClient").unwrap();
    client.set("pairedNodeId", Value::string("node2"));
    client.set("statusId", Value::string("EdgeClientRevoked"));
    client.update(&facade).unwrap();
    assert_eq!(fail_unpaired(ctx.factory(), &facade).unwrap(), 20);
    assert_eq!(fail_unpaired(ctx.factory(), &facade).unwrap(), 0);
    let pending = facade
        .find(DELIVERY)
        .unwrap()
        .eq("statusId", Value::string(PENDING))
        .disable_authz()
        .count()
        .unwrap();
    assert_eq!(pending, 20);
}

/// A domain's MTA-STS policy is fetched whatever the deployer's list of hosts, as its mail is delivered whatever the list:
/// without it the mail would go without the TLS the domain enforces. Never from an internal address (SEC-MAIL-66).
#[test]
fn a_policy_is_fetched_off_the_outbound_list_and_never_from_an_internal_address() {
    moqui_lib::net::install_outbound_hosts(|| moqui_core::context::conf_env::setting("resource-facade@outbound-hosts"));
    let context = moqui_core::context::ExecutionContextFactory::test_context_in(
        r#"<moqui-conf><resource-facade outbound-hosts="mail.example.com"/></moqui-conf>"#,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let _entered = context.enter();
    // the list is on: the full guard refuses the host by it
    let guarded = moqui_lib::http::RestClient::new().deny_internal_addresses(true);
    let listed = guarded.get("https://mta-sts.localhost/").send(false).unwrap_err();
    assert!(listed.to_string().contains("outbound-hosts"), "{listed}");
    // localhost is this machine, where nothing is fetched from either, but it is the resolver that says so
    let fetched = sts::fetch("localhost").unwrap_err();
    assert!(!fetched.contains("outbound-hosts"), "{fetched}");
    let internal = sts::client().get("https://127.0.0.1/").send(false).unwrap_err();
    assert!(internal.to_string().contains("is an internal address"), "{internal}");
}
