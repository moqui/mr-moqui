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

//! The inbound SMTP listener (`inbound-smtp`) on the seeded embedded Postgres, driven by a scripted SMTP client on
//! localhost as the edge gateway would: a connection from an address outside `smtp-server@allowed-addresses` is refused at
//! connect; RCPT TO takes a hosted account's address with or without a plus tag, a shared account's address and
//! identity, and refuses any other with 550; one message to both accounts is stored once in each Inbox with its file as
//! a DbResource, the account rule and the email ECAs run once on each copy (a failing ECA logged, the other running);
//! the gateway's spam verdict files in Junk; a message over `smtp-server` `max-message-size` is refused with 552; a store that
//! fails answers 451 and the gateway's retry does not double the account that took it. In LMTP mode (with DSN) each
//! recipient gets its own reply: a store that fails for one account is 451 for its recipient only. Internal mail, a
//! hosted account's send to another through the listener, is DKIM-signed and verified with an Authentication-Results.
//! The listener turns on, moves and turns off while the server runs, telling its sessions 421 (plans/archive/Runtime-Config.md
//! RC8).

#![cfg(all(
    unix,
    feature = "embedded-postgres",
    feature = "postgres",
    feature = "axum",
    feature = "inbound-smtp"
))]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use moqui_core::entity::EntityValue;
use moqui_core::listeners::{Action, Cause, Outcome, ReconcileRequest};
use moqui_lib::object::{to_plain_string, Value};

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.basic.EnumerationType enumTypeId="GateSmtpEca" description="Email ECA runs of the SMTP gate"/>
</entity-facade-xml>"#;

/// A component of the test's own with two email ECA rules: one that always fails, and one that records each message
/// it runs on as an Enumeration row.
const COMPONENT: &str = r#"<component name="gate-smtp"/>"#;
const EMECAS: &str = r#"<emecas>
    <emeca rule-name="GateSmtpFails"><condition><expression>true</expression></condition>
        <actions><script>throw new Error('gate ECA boom')</script></actions></emeca>
    <emeca rule-name="GateSmtpSeen">
        <actions><script>
            const row = ec.entity.makeValue('moqui.basic.Enumeration')
            row.setSequencedIdPrimary()
            row.setFields({enumTypeId: 'GateSmtpEca', description: emailMessageId, enumCode: emailAccountId}, true, null, null)
            row.create()
        </script></actions></emeca>
</emecas>"#;

const FILES: &str = "Authentication-Results: gw.example.com; spf=pass smtp.mailfrom=example.org; dkim=pass\r
Authentication-Results: evil.example; dmarc=pass\r
Message-ID: <files@example.org>\r
From: Carol <carol@example.org>\r
To: sales@example.com, help@example.com\r
Subject: Files\r
Date: Mon, 19 Oct 2026 11:00:00 +0000\r
MIME-Version: 1.0\r
Content-Type: multipart/mixed; boundary=\"mix\"\r
\r
--mix\r
Content-Type: text/plain; charset=utf-8\r
\r
The report is attached.\r
.A line that starts with a dot.\r
--mix\r
Content-Type: application/pdf; name=\"report.pdf\"\r
Content-Disposition: attachment; filename=\"report.pdf\"\r
Content-Transfer-Encoding: base64\r
\r
JVBERi0xLjQK\r
--mix--\r
";

fn sync(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(name, value)| ((*name).to_string(), value.clone()))
        .collect();
    let result = crate::common::through_screen("component://basic-comms/screen/BasicComms.xml", || {
        moqui_core::service::sync(name, &parameters).unwrap()
    });
    let errors = moqui_core::context::ExecutionContext::with_current(|ctx| {
        let text = ctx.message().errors().join("\n");
        ctx.message().clear();
        text
    })
    .unwrap_or_default();
    assert_eq!(errors, "", "{name}");
    result
}

fn text(value: &str) -> Value {
    Value::string(value)
}

fn out(result: &BTreeMap<String, Value>, name: &str) -> String {
    result.get(name).map(to_plain_string).unwrap_or_default()
}

fn field(row: &EntityValue, name: &str) -> String {
    row.get(name).map(to_plain_string).unwrap_or_default()
}

/// A scripted SMTP client: one reply is its lines joined with `|`, empty once the server closed.
struct Client {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Client {
    fn new(stream: TcpStream) -> Self {
        stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        Self {
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
        }
    }

    fn connect(address: SocketAddr) -> Self {
        Self::new(TcpStream::connect(address).unwrap())
    }

    /// The server's port this client is connected to.
    fn server_port(&self) -> u16 {
        self.writer.peer_addr().unwrap().port()
    }

    fn reply(&mut self) -> String {
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            if self.reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            let line = line.trim_end().to_string();
            let last = line.as_bytes().get(3) != Some(&b'-');
            lines.push(line);
            if last {
                break;
            }
        }
        lines.join("|")
    }

    fn command(&mut self, line: &str) -> String {
        self.writer.write_all(format!("{line}\r\n").as_bytes()).unwrap();
        self.reply()
    }

    /// DATA, then the message dot-stuffed and its end.
    fn data(&mut self, message: &str) -> String {
        assert_eq!(self.command("DATA"), "354 End data with <CR><LF>.<CR><LF>");
        let mut stuffed = String::new();
        for line in message.split_inclusive("\r\n") {
            if line.starts_with('.') {
                stuffed.push('.');
            }
            stuffed.push_str(line);
        }
        stuffed.push_str(".\r\n");
        self.writer.write_all(stuffed.as_bytes()).unwrap();
        self.reply()
    }
}

#[test]
fn the_smtp_listener_stores_gateway_mail_for_hosted_and_shared_accounts() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf_files(
        "smtp",
        Some(DATA),
        r#"<smtp-server spam-headers="X-Spam-Flag,X-Spam-Status" plus-separator="+" max-message-size="200000"/>
            <email-client idle-enabled="false"/>"#,
        &[
            ("moqui_conf__smtp_server__listen_port", "0"),
            ("moqui_conf__smtp_server__enabled", "true"),
            ("moqui_conf__smtp_server__allowed_addresses", "127.0.0.1"),
            ("moqui_conf__smtp_server__hostname", "mx.gate.test"),
            ("moqui_conf__smtp_server__authserv_id", "gw.example.com"),
        ],
        &[
            ("components/addon/gate-smtp/component.xml", COMPONENT),
            ("components/addon/gate-smtp/service/GateSmtp.emecas.xml", EMECAS),
        ],
    );
    let address = gate.server.smtp_address().expect("the SMTP listener listens");
    let factory = std::sync::Arc::clone(gate.server.factory());
    let entity = factory.entity().unwrap();
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    // set up and checked as internal work: john.doe owns the accounts and the rule
    let _authz = context.disable_authz();
    let account = |kind: &str, email: &str| {
        out(
            &sync(
                "org.moqui.mail.EmailClientServices.create#EmailAccount",
                &[("accountKindEnumId", text(kind)), ("emailAddress", text(email))],
            ),
            "emailAccountId",
        )
    };
    let sales = account("EakHosted", "sales@example.com");
    let support = account("EakShared", "support@example.com");
    let broken = account("EakHosted", "broken@example.com");
    sync(
        "org.moqui.mail.EmailClientServices.create#EmailIdentity",
        &[
            ("emailAccountId", text(&support)),
            ("emailAddress", text("help@example.com")),
        ],
    );
    let rule = out(
        &sync(
            "org.moqui.mail.EmailClientServices.create#EmailRule",
            &[
                ("ruleName", text("Files")),
                (
                    "conditionList",
                    Value::List(vec![Value::Map(
                        [("field", "subject"), ("operator", "contains"), ("value", "Files")]
                            .iter()
                            .map(|(key, value)| ((*key).to_string(), text(value)))
                            .collect(),
                    )]),
                ),
                (
                    "actionList",
                    Value::List(vec![Value::Map(
                        [("action".to_string(), text("flag"))].into_iter().collect(),
                    )]),
                ),
            ],
        ),
        "emailRuleId",
    );
    let rows = |entity_name: &str, conditions: &[(&str, &str)]| -> Vec<EntityValue> {
        let mut find = entity.find(entity_name).unwrap().disable_authz();
        for (name, value) in conditions {
            find = find.eq(name, text(value));
        }
        find.list().unwrap().values().to_vec()
    };
    let folder = |account: &str, kind: &str| -> String {
        field(
            &rows(
                "moqui.basic.email.EmailFolder",
                &[("emailAccountId", account), ("folderKindEnumId", kind)],
            )[0],
            "emailFolderId",
        )
    };
    // the broken account has no Inbox, so a store for it fails
    let mut inbox = entity.make_value("moqui.basic.email.EmailFolder").unwrap();
    inbox.set("emailFolderId", text(&folder(&broken, "EfkInbox")));
    inbox.delete(&entity).unwrap();

    // an address outside the allow-list is refused at connect; macOS routes only 127.0.0.1 unless lo0 has an alias
    let other = moqui_host::edge::block_on(async move {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        match socket.bind("127.0.0.2:0".parse().unwrap()) {
            Err(err) if err.kind() == std::io::ErrorKind::AddrNotAvailable => {
                eprintln!("skipping the 127.0.0.2 connect: this host does not route 127.0.0.2 ({err})");
                None
            }
            bound => {
                bound.unwrap();
                Some(socket.connect(address).await.unwrap().into_std().unwrap())
            }
        }
    })
    .unwrap();
    if let Some(other) = other {
        other.set_nonblocking(false).unwrap();
        let mut refused = Client::new(other);
        assert_eq!(
            refused.reply(),
            "554 5.7.1 mx.gate.test does not take mail from this address"
        );
        assert_eq!(refused.reply(), "");
    }

    let mut gateway = Client::connect(address);
    assert_eq!(gateway.reply(), "220 mx.gate.test ESMTP mr-moqui");
    assert!(gateway.command("EHLO gw.example.com").contains("250-SIZE 200000"));
    assert_eq!(
        gateway.command("MAIL FROM:<carol@example.org> SIZE=900"),
        "250 2.1.0 Ok"
    );
    assert_eq!(
        gateway.command("RCPT TO:<nobody@example.com>"),
        "550 5.1.1 <nobody@example.com>: Recipient address rejected: User unknown"
    );
    assert_eq!(gateway.command("RCPT TO:<sales@example.com>"), "250 2.1.5 Ok");
    assert_eq!(gateway.command("RCPT TO:<Sales+reports@Example.com>"), "250 2.1.5 Ok");
    assert_eq!(gateway.command("RCPT TO:<help@example.com>"), "250 2.1.5 Ok");
    assert_eq!(gateway.command("RCPT TO:<SUPPORT@example.com>"), "250 2.1.5 Ok");
    assert!(gateway.data(FILES).starts_with("250 2.0.0 Ok: stored as "));

    let ecas = || rows("moqui.basic.Enumeration", &[("enumTypeId", "GateSmtpEca")]);
    for account in [&sales, &support] {
        let stored = rows(
            "moqui.basic.email.EmailMessage",
            &[("emailAccountId", account), ("messageId", "<files@example.org>")],
        );
        assert_eq!(stored.len(), 1, "once in account {account}");
        let message = &stored[0];
        let id = field(message, "emailMessageId");
        assert_eq!(field(message, "emailFolderId"), folder(account, "EfkInbox"));
        assert_eq!(field(message, "statusId"), "ES_RECEIVED");
        assert_eq!(field(message, "isFlagged"), "Y", "the rule ran");
        assert!(field(message, "bodyText").contains("\n.A line that starts with a dot."));
        let headers = field(message, "headersString");
        assert!(headers.starts_with("Return-Path: <carol@example.org>"), "{headers}");
        assert!(
            headers.contains("by mx.gate.test (mr-moqui) with ESMTP id "),
            "{headers}"
        );
        assert!(headers.contains("Authentication-Results: gw.example.com;"), "{headers}");
        assert!(!headers.contains("evil.example"), "{headers}");
        let files = rows("moqui.basic.email.EmailMessageAttachment", &[("emailMessageId", &id)]);
        assert_eq!(files.len(), 1);
        let location = field(&files[0], "attachmentLocation");
        let stat = factory
            .resource()
            .stat(&location)
            .unwrap()
            .expect("the file is a DbResource");
        assert_eq!(stat.size, 9);
        assert_eq!(
            ecas().iter().filter(|row| field(row, "description") == id).count(),
            1,
            "the email ECA ran once on {id}"
        );
    }
    let sales_message = rows(
        "moqui.basic.email.EmailMessage",
        &[("emailAccountId", &sales), ("messageId", "<files@example.org>")],
    );
    let headers = field(&sales_message[0], "headersString");
    assert!(
        headers.contains("Delivered-To: sales@example.com\r\nDelivered-To: Sales+reports@Example.com"),
        "{headers}"
    );
    assert_eq!(ecas().len(), 2);
    assert_eq!(
        field(
            &rows("moqui.basic.email.EmailRuleUse", &[("emailRuleId", &rule)])[0],
            "matchedCount"
        ),
        "2"
    );

    // the gateway's spam verdict: Junk, and no ECA or rule runs on it
    assert_eq!(gateway.command("MAIL FROM:<promo@example.net>"), "250 2.1.0 Ok");
    assert_eq!(gateway.command("RCPT TO:<sales@example.com>"), "250 2.1.5 Ok");
    let spam = "Message-ID: <spam@example.net>\r\nFrom: promo@example.net\r\nTo: sales@example.com\r\n\
                Subject: Files for free\r\nX-Spam-Flag: YES\r\n\r\nBuy now\r\n";
    assert!(gateway.data(spam).starts_with("250 2.0.0"));
    let junk = rows(
        "moqui.basic.email.EmailMessage",
        &[("emailAccountId", &sales), ("messageId", "<spam@example.net>")],
    );
    assert_eq!(field(&junk[0], "emailFolderId"), folder(&sales, "EfkJunk"));
    assert_eq!(field(&junk[0], "isFlagged"), "N");
    assert_eq!(ecas().len(), 2);

    // over smtp-server max-message-size: refused when declared, and when sent
    assert_eq!(
        gateway.command("MAIL FROM:<big@example.org> SIZE=300000"),
        "552 5.3.4 Message size exceeds fixed maximum message size"
    );
    assert_eq!(gateway.command("MAIL FROM:<big@example.org>"), "250 2.1.0 Ok");
    assert_eq!(gateway.command("RCPT TO:<sales@example.com>"), "250 2.1.5 Ok");
    let big = format!(
        "Message-ID: <big@example.org>\r\nFrom: big@example.org\r\nSubject: Big\r\n\r\n{}",
        format!("{}\r\n", "x".repeat(998)).repeat(300)
    );
    assert_eq!(
        gateway.data(&big),
        "552 5.3.4 Message size exceeds fixed maximum message size"
    );
    assert!(rows("moqui.basic.email.EmailMessage", &[("messageId", "<big@example.org>")]).is_empty());

    // a store that fails answers 451; the retry does not double the account that took it
    let question =
        "Message-ID: <ask@example.org>\r\nFrom: dan@example.org\r\nTo: broken@example.com, sales@example.com\r\n\
                    Subject: Question\r\n\r\nHello\r\n";
    for _ in 0..2 {
        assert_eq!(gateway.command("MAIL FROM:<dan@example.org>"), "250 2.1.0 Ok");
        assert_eq!(gateway.command("RCPT TO:<broken@example.com>"), "250 2.1.5 Ok");
        assert_eq!(gateway.command("RCPT TO:<sales@example.com>"), "250 2.1.5 Ok");
        assert_eq!(gateway.data(question), "451 4.3.0 Message not stored, try again later");
    }
    assert_eq!(
        rows(
            "moqui.basic.email.EmailMessage",
            &[("emailAccountId", &sales), ("messageId", "<ask@example.org>")]
        )
        .len(),
        1
    );
    assert!(rows("moqui.basic.email.EmailMessage", &[("emailAccountId", &broken)]).is_empty());

    // an account that keeps its quotaBytes of mail is answered 452 at RCPT, not an error; another still takes mail,
    // and once the quota is raised so does it (SEC-MAIL-07)
    let quota = |bytes: Value| {
        let mut row = rows("moqui.basic.email.EmailAccount", &[("emailAccountId", &sales)]).remove(0);
        row.set("quotaBytes", bytes);
        row.update(&entity).unwrap();
    };
    quota(Value::I64(1));
    assert_eq!(gateway.command("MAIL FROM:<dan@example.org>"), "250 2.1.0 Ok");
    assert_eq!(
        gateway.command("RCPT TO:<sales@example.com>"),
        "452 4.2.2 <sales@example.com>: Mailbox full, try again later"
    );
    assert_eq!(gateway.command("RCPT TO:<help@example.com>"), "250 2.1.5 Ok");
    assert_eq!(gateway.command("RSET"), "250 2.0.0 Ok");
    quota(Value::I64(1 << 30));
    assert_eq!(gateway.command("MAIL FROM:<dan@example.org>"), "250 2.1.0 Ok");
    assert_eq!(gateway.command("RCPT TO:<sales@example.com>"), "250 2.1.5 Ok");
    assert_eq!(gateway.command("RSET"), "250 2.0.0 Ok");
    assert_eq!(gateway.command("QUIT"), "221 2.0.0 Bye");
    assert_eq!(gateway.reply(), "");

    // internal mail (plans/archive/Edge-Node.md §5.4, E5b): a hosted account's send is DKIM-signed with the node's key (made
    // into runtime/.env now), and delivered here it is verified against that key, with an Authentication-Results
    sync(
        "create#moqui.basic.email.EmailServer",
        &[
            ("emailServerId", text("GATE_LOOP")),
            ("smtpHost", text("127.0.0.1")),
            ("smtpPort", text(&address.port().to_string())),
            ("allowPrivateNetwork", text("Y")),
        ],
    );
    sync(
        "create#moqui.basic.email.EmailMessage",
        &[
            ("emailMessageId", text("GATE_INTERNAL")),
            ("statusId", text("ES_READY")),
            ("emailServerId", text("GATE_LOOP")),
            ("fromAddress", text("sales@example.com")),
            ("toAddresses", text("help@example.com")),
            ("subject", text("Internal")),
            ("bodyText", text("Between hosted accounts")),
        ],
    );
    let sent = sync(
        "org.moqui.mail.EmailServices.send#EmailMessage",
        &[("emailMessageId", text("GATE_INTERNAL"))],
    );
    let message_id = out(&sent, "messageId");
    assert!(!message_id.is_empty(), "{sent:?}");
    let internal = rows(
        "moqui.basic.email.EmailMessage",
        &[("emailAccountId", &support), ("messageId", &message_id)],
    );
    assert_eq!(internal.len(), 1, "stored once in the shared account");
    let headers = field(&internal[0], "headersString");
    assert!(headers.contains("DKIM-Signature: v=1; a=rsa-sha256;"), "{headers}");
    assert!(headers.contains("Authentication-Results: mx.gate.test;"), "{headers}");
    assert!(
        headers.contains("dkim=pass header.d=example.com header.s=moqui"),
        "{headers}"
    );
    // the key made is kept in the seal's store, never in runtime/.env (plans/archive/Sealed-Secrets.md S4)
    let env = std::fs::read_to_string(factory.runtime_dir().join(".env")).unwrap_or_default();
    assert!(
        !env.contains("moqui_conf__mail_delivery__dkim__key="),
        "no key in runtime/.env"
    );
    let kept = moqui_core::seal::secrets::get(&factory, "mail-delivery/dkim@key").unwrap();
    assert!(
        kept.is_some_and(|key| moqui_mail::auth::DkimKey::parse(&key).is_ok()),
        "the key made into the seal's store"
    );
}

#[test]
fn the_lmtp_listener_answers_each_recipient_by_its_account() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf_files(
        "lmtp",
        None,
        r#"<smtp-server protocol="lmtp" dsn="true"/>
            <email-client idle-enabled="false"/>"#,
        &[
            ("moqui_conf__smtp_server__listen_port", "0"),
            ("moqui_conf__smtp_server__enabled", "true"),
            ("moqui_conf__smtp_server__allowed_addresses", "127.0.0.1"),
            ("moqui_conf__smtp_server__hostname", "mx.gate.test"),
        ],
        &[],
    );
    let address = gate.server.smtp_address().expect("the LMTP listener listens");
    let factory = std::sync::Arc::clone(gate.server.factory());
    let entity = factory.entity().unwrap();
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let _authz = context.disable_authz();
    let account = |email: &str| {
        out(
            &sync(
                "org.moqui.mail.EmailClientServices.create#EmailAccount",
                &[("accountKindEnumId", text("EakHosted")), ("emailAddress", text(email))],
            ),
            "emailAccountId",
        )
    };
    let sales = account("sales@example.com");
    let broken = account("broken@example.com");
    let rows = |conditions: &[(&str, &str)]| -> Vec<EntityValue> {
        let mut find = entity.find("moqui.basic.email.EmailMessage").unwrap().disable_authz();
        for (name, value) in conditions {
            find = find.eq(name, text(value));
        }
        find.list().unwrap().values().to_vec()
    };
    // the broken account has no Inbox, so a store for it fails
    let inbox = entity
        .find("moqui.basic.email.EmailFolder")
        .unwrap()
        .disable_authz()
        .eq("emailAccountId", text(&broken))
        .eq("folderKindEnumId", text("EfkInbox"))
        .one()
        .unwrap()
        .unwrap();
    inbox.delete(&entity).unwrap();

    let mut gateway = Client::connect(address);
    assert_eq!(gateway.reply(), "220 mx.gate.test LMTP mr-moqui");
    assert_eq!(
        gateway.command("EHLO gw.example.com"),
        "500 5.5.1 This is an LMTP server: use LHLO"
    );
    let lhlo = gateway.command("LHLO gw.example.com");
    assert!(lhlo.contains("|250-CHUNKING|250-DSN|"), "{lhlo}");
    let question =
        "Message-ID: <lmtp@example.org>\r\nFrom: dan@example.org\r\nTo: sales@example.com, broken@example.com\r\n\
         Subject: Question\r\n\r\nHello\r\n";
    for _ in 0..2 {
        assert_eq!(gateway.command("MAIL FROM:<dan@example.org> ENVID=Q1"), "250 2.1.0 Ok");
        assert_eq!(
            gateway.command("RCPT TO:<sales@example.com> NOTIFY=SUCCESS ORCPT=rfc822;Sales+2Blist@example.com"),
            "250 2.1.5 Ok"
        );
        assert_eq!(gateway.command("RCPT TO:<broken@example.com>"), "250 2.1.5 Ok");
        let stored = gateway.data(question);
        assert!(
            stored.starts_with("250 2.1.5 <sales@example.com> Ok: stored as "),
            "{stored}"
        );
        assert_eq!(
            gateway.reply(),
            "451 4.3.0 <broken@example.com>: Message not stored, try again later"
        );
    }
    let kept = rows(&[("emailAccountId", &sales), ("messageId", "<lmtp@example.org>")]);
    assert_eq!(kept.len(), 1, "the resend is not stored twice");
    let headers = field(&kept[0], "headersString");
    assert!(
        headers.contains("Original-Recipient: rfc822;Sales+list@example.com"),
        "{headers}"
    );
    assert!(
        headers.contains("by mx.gate.test (mr-moqui) with LMTP id "),
        "{headers}"
    );
    assert!(rows(&[("emailAccountId", &broken)]).is_empty());
    assert_eq!(gateway.command("QUIT"), "221 2.0.0 Bye");
    assert_eq!(gateway.reply(), "");
}

/// One pass of the server's listener registry, as a person's change asks it (the settings set with its hook held), with
/// `end_now`'s connections ended at once, and the SMTP listener's outcome.
fn smtp_pass(factory: &moqui_core::context::ExecutionContextFactory, end_now: &[&str]) -> Outcome {
    let asked = Cause::Request {
        user: "smtp-live".to_string(),
        reason: "the test".to_string(),
        selectors: Vec::new(),
    };
    smtp_pass_for(factory, asked, end_now)
}

/// One pass of the server's listener registry for `cause`, and the SMTP listener's outcome.
fn smtp_pass_for(factory: &moqui_core::context::ExecutionContextFactory, cause: Cause, end_now: &[&str]) -> Outcome {
    let control = moqui_core::listeners::control(factory).expect("the server's listener control");
    let request = ReconcileRequest {
        cause,
        end_now: end_now.iter().map(ToString::to_string).collect(),
    };
    let outcomes = control.reconcile(request, Duration::from_secs(10)).unwrap();
    outcomes
        .into_iter()
        .find(|outcome| outcome.name == "SMTP")
        .expect("SMTP's outcome")
}

/// Set `settings` on the running server with the listeners' hook held, as the listener services do, so the pass that
/// applies them is the test's own ([`smtp_pass`]).
fn smtp_set(factory: &moqui_core::context::ExecutionContextFactory, settings: &[(&str, &str)]) {
    let settings: Vec<(&str, Option<&str>)> = settings
        .iter()
        .map(|(selector, value)| (*selector, Some(*value)))
        .collect();
    moqui_core::context::conf_reload::set_many_holding(
        factory,
        &settings,
        false,
        moqui_core::context::conf_schema::Group::Listeners,
    )
    .unwrap();
}

/// Whether a connection to `port` on loopback is refused.
fn refused(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(1)).is_err()
}

/// The SMTP listener switched while the server runs (plans/archive/Runtime-Config.md RC8): off at the start, turned on it
/// answers; its hostname applies to the next session while an open one keeps its own; moved to another port with "end
/// connections now" the open session is told 421 at once and the old port refuses; turned off, an open session keeps
/// working through the grace and is then told 421, and the port refuses at once; on but lacking its allowed addresses it
/// is Failed; and a STARTTLS certificate that does not load keeps the bind it had, which takes mail with no 530 and which
/// the retry leaves alone.
#[test]
fn the_smtp_listener_turns_on_moves_and_off_while_the_server_runs() {
    if !crate::common::own_process() {
        return;
    }
    let (first, second) = (crate::common::free_port(), crate::common::free_port());
    let first_text = first.to_string();
    let gate = crate::common::start_with_conf_files(
        "smtp-live",
        None,
        r#"<email-client idle-enabled="false"/>"#,
        &[
            ("moqui_conf__smtp_server__listen_port", &first_text),
            ("moqui_conf__smtp_server__enabled", "false"),
            ("moqui_conf__smtp_server__allowed_addresses", "127.0.0.1"),
            ("moqui_conf__smtp_server__hostname", "mx.gate.test"),
        ],
        &[],
    );
    let factory = std::sync::Arc::clone(gate.server.factory());
    assert_eq!(gate.server.smtp_address(), None, "off at the start");
    assert!(refused(first));

    smtp_set(&factory, &[("smtp-server@enabled", "true")]);
    assert_eq!(smtp_pass(&factory, &[]).action, Action::Started);
    assert_eq!(gate.server.smtp_address().map(|address| address.port()), Some(first));
    let mut open = Client::connect(SocketAddr::from(([127, 0, 0, 1], first)));
    assert_eq!(open.reply(), "220 mx.gate.test ESMTP mr-moqui");
    assert!(open.command("EHLO gw.example.com").starts_with("250-mx.gate.test"));

    // in place: the next session greets with the new hostname, the open one keeps its own
    smtp_set(&factory, &[("smtp-server@hostname", "mx2.gate.test")]);
    assert_eq!(smtp_pass(&factory, &[]).action, Action::Applied);
    let mut next = Client::connect(SocketAddr::from(([127, 0, 0, 1], first)));
    assert_eq!(next.reply(), "220 mx2.gate.test ESMTP mr-moqui");
    assert_eq!(next.command("QUIT"), "221 2.0.0 Bye");
    assert!(open.command("EHLO gw.example.com").starts_with("250-mx.gate.test"));

    // moved, ending the old port's sessions now: the open one is told 421, the old port refuses, the new one answers
    smtp_set(&factory, &[("smtp-server@listen-port", &second.to_string())]);
    assert_eq!(smtp_pass(&factory, &["SMTP"]).action, Action::Rebound);
    assert_eq!(open.reply(), "421 4.3.2 Server stopping, try again later");
    assert!(refused(first), "the old port is let go");
    assert_eq!(gate.server.smtp_address().map(|address| address.port()), Some(second));
    let mut open = Client::connect(SocketAddr::from(([127, 0, 0, 1], second)));
    assert_eq!(open.reply(), "220 mx2.gate.test ESMTP mr-moqui");

    // off with the grace, set as System › Conf sets it (its hook asks for a pass, which drains in the background): the
    // port refuses at once, the open session works on, then is told 421
    let turned_off = std::time::Instant::now();
    factory
        .set_conf_value("smtp-server@enabled", Some("false"), false)
        .unwrap();
    let closed = |check: &dyn Fn() -> bool, what: &str| {
        while !check() {
            assert!(turned_off.elapsed() < Duration::from_secs(4), "{what} within the grace");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    closed(&|| refused(second), "the port refuses");
    closed(&|| gate.server.smtp_address().is_none(), "no SMTP address");
    assert_eq!(open.command("NOOP"), "250 2.0.0 Ok", "within the grace");
    assert_eq!(open.reply(), "421 4.3.2 Server stopping, try again later");
    assert!(
        turned_off.elapsed() >= Duration::from_secs(4),
        "{:?}",
        turned_off.elapsed()
    );
    let row = moqui_core::startup::report(&factory)
        .entries()
        .into_iter()
        .find(|row| row.name == "SMTP")
        .expect("SMTP's row");
    assert_eq!(
        row.state,
        moqui_core::startup::State::off("smtp-server@enabled is false")
    );

    // on but with no allowed address it cannot run: a Failed row naming it, and nothing listens
    smtp_set(
        &factory,
        &[("smtp-server@allowed-addresses", ""), ("smtp-server@enabled", "true")],
    );
    let outcome = smtp_pass(&factory, &[]);
    assert_eq!(outcome.action, Action::Failed);
    assert!(
        outcome.detail.contains("smtp-server@allowed-addresses is empty"),
        "{}",
        outcome.detail
    );
    assert!(refused(second));

    // on again, then STARTTLS with require-tls and a certificate that does not load: the bind it had is kept, and takes
    // mail with no 530, as require-tls is not in force on a bind with no STARTTLS; the retry leaves it alone
    smtp_set(&factory, &[("smtp-server@allowed-addresses", "127.0.0.1")]);
    assert_eq!(smtp_pass(&factory, &[]).action, Action::Started);
    smtp_set(
        &factory,
        &[
            ("smtp-server@starttls", "true"),
            ("smtp-server@require-tls", "true"),
            ("smtp-server@tls-cert-file", "cert/none.crt"),
            ("smtp-server@tls-key-file", "cert/none.key"),
        ],
    );
    let kept = smtp_pass(&factory, &[]);
    assert_eq!(kept.action, Action::Failed);
    assert!(
        kept.detail.starts_with(&format!("kept on 127.0.0.1:{second}")),
        "{}",
        kept.detail
    );
    let mut gateway = Client::connect(SocketAddr::from(([127, 0, 0, 1], second)));
    assert_eq!(gateway.reply(), "220 mx2.gate.test ESMTP mr-moqui");
    let hello = gateway.command("EHLO gw.example.com");
    assert!(!hello.contains("STARTTLS"), "{hello}");
    assert_eq!(gateway.command("MAIL FROM:<carol@example.org>"), "250 2.1.0 Ok");
    let retried = smtp_pass_for(&factory, Cause::Signal("retry"), &[]);
    assert_eq!(retried.action, Action::Failed);
    assert!(retried.detail.starts_with("kept on"), "{}", retried.detail);
    assert_eq!(gateway.command("RSET"), "250 2.0.0 Ok", "the session goes on");
    assert_eq!(gateway.server_port(), second);
    let row = moqui_core::startup::report(&factory)
        .entries()
        .into_iter()
        .find(|row| row.name == "SMTP")
        .expect("SMTP's row");
    let detail = row.state.detail().to_string();
    assert!(detail.contains("require-tls is not in force"), "{detail}");
    assert!(detail.contains("the new settings did not bind"), "{detail}");
    assert_eq!(gateway.command("QUIT"), "221 2.0.0 Bye");
}
