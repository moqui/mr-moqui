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

//! The SMTP listener's side of the mail client ([`super::delivery`]), as the host calls it with no user and
//! authorization disabled: routing by account and identity address, case and plus tag, and which accounts it takes;
//! delivery once per account with the trace fields, files, threading, rules and email ECAs once, a resend not doubled;
//! the gateway's spam verdict to Junk and only its Authentication-Results kept; a store that fails as that account's
//! error, and the steps after the store failure tolerant; DSN's Original-Recipient and "delivered" report.

use moqui_lib::object::Value;

use super::delivery::{
    check_full_mailboxes, deliver, find_recipient, over_quota, Envelope, Options, Outcome, RecipientAccount,
    RecipientDsn, RecipientIdentity, RecipientMap, Recipients, Report, FULL_TOPIC,
};
use super::sync_tests::{
    alice, by_message_id, field, folder_id, install, map, now, ok, one, out_text, rows, setup, setup_inline, stamp,
    text, update,
};
use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;

const MESSAGE: &str = "moqui.basic.email.EmailMessage";
const ACCOUNT: &str = "moqui.basic.email.EmailAccount";

fn account(kind: &str, address: &str, more: &[(&str, Value)]) -> String {
    let mut parameters = vec![("accountKindEnumId", text(kind)), ("emailAddress", text(address))];
    parameters.extend(more.iter().cloned());
    out_text(&ok("create#EmailAccount", &parameters), "emailAccountId")
}

fn identity(account: &str, address: &str) {
    ok(
        "create#EmailIdentity",
        &[("emailAccountId", text(account)), ("emailAddress", text(address))],
    );
}

fn envelope(from: &str) -> Envelope {
    Envelope {
        mail_from: from.to_string(),
        helo: "gw.example.com".to_string(),
        client_ip: "10.0.0.5".to_string(),
        protocol: "ESMTP".to_string(),
        session_id: "S1".to_string(),
        hostname: "moqui.example.com".to_string(),
        ..Envelope::default()
    }
}

fn options() -> Options {
    Options {
        spam_headers: vec!["X-Spam-Flag".to_string(), "X-Spam-Status".to_string()],
        authserv_id: "gw.example.com".to_string(),
    }
}

fn to(account: &str, addresses: &[&str]) -> Recipients {
    Recipients {
        email_account_id: account.to_string(),
        addresses: addresses.iter().map(|address| (*address).to_string()).collect(),
        ..Recipients::default()
    }
}

/// `deliver` as the listener calls it: no user, authorization disabled.
fn receive(facade: &EntityFacade, raw: &str, from: &str, recipients: &[Recipients]) -> Result<Report, String> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    deliver(facade, raw.as_bytes(), &envelope(from), recipients, &options())
}

fn stored(report: &Report, account: &str) -> (String, bool) {
    let delivery = report
        .deliveries
        .iter()
        .find(|delivery| delivery.email_account_id == account)
        .unwrap_or_else(|| panic!("no delivery for {account}: {report:?}"));
    match &delivery.result {
        Ok(Outcome::Stored { email_message_id, junk }) => (email_message_id.clone(), *junk),
        other => panic!("{account}: {other:?}"),
    }
}

fn eca_lines() -> Vec<String> {
    ExecutionContext::with_current(|ec| ec.message().messages().to_vec())
        .unwrap_or_default()
        .into_iter()
        .filter(|line| line.starts_with("eca "))
        .collect()
}

fn install_ecas(ctx: &ExecutionContext) {
    moqui_core::service::install_eca_rules(
        ctx.factory(),
        "",
        r#"<emecas>
            <emeca rule-name="Fails"><condition><expression>true</expression></condition>
                <actions><script>throw new Error('rule boom')</script></actions></emeca>
            <emeca rule-name="Seen">
                <actions><script>ec.message.addMessage('eca ' + emailAccountId + ' ' + fields.subject)</script></actions>
            </emeca>
        </emecas>"#,
    );
}

const FILES: &str = "Return-Path: <forged@example.net>\r
Authentication-Results: gw.example.com; spf=pass smtp.mailfrom=example.org; dkim=pass header.d=example.org\r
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
--mix\r
Content-Type: application/pdf; name=\"report.pdf\"\r
Content-Disposition: attachment; filename=\"report.pdf\"\r
Content-Transfer-Encoding: base64\r
\r
JVBERi0xLjQK\r
--mix--\r
";

fn plain(message_id: &str, subject: &str, to: &str, extra: &str) -> String {
    format!(
        "Message-ID: {message_id}\r\nFrom: Dan <dan@example.org>\r\nTo: {to}\r\nSubject: {subject}\r\n\
         Date: Mon, 19 Oct 2026 12:00:00 +0000\r\n{extra}\r\nHello\r\n"
    )
}

/// Hosted and shared accounts by their address and identities, in any case and with a plus tag; external accounts,
/// a shared account the sync feeds and a removed one are not the listener's; an address two accounts claim is the
/// first one's.
#[test]
fn recipients_are_hosted_and_shared_accounts_by_address_identity_and_plus_tag() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let sales = account("EakHosted", "Sales@Example.com", &[]);
    let support = account("EakShared", "support@example.com", &[]);
    identity(&sales, "orders@example.com");
    let external = account("EakExternal", "alice@example.com", &[]);
    let synced = account(
        "EakShared",
        "team@example.com",
        &[
            ("storeHost", text("imap.example.com")),
            ("mailPassword", text("secret")),
        ],
    );
    let removed = account("EakHosted", "old@example.com", &[]);
    update(
        &facade,
        ACCOUNT,
        ("emailAccountId", &removed),
        &[("statusId", text("EasRemoved"))],
    );
    let later = account("EakHosted", "later@example.com", &[]);
    identity(&later, "ORDERS@example.com");
    identity(&later, "external-alias@example.com");
    identity(&external, "external-alias@example.com");
    let find = |address: &str, plus: &str| {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        find_recipient(&facade, address, plus).unwrap()
    };
    assert_eq!(find("sales@example.com", "+"), Some(sales.clone()));
    assert_eq!(find("SALES@EXAMPLE.COM", "+"), Some(sales.clone()));
    assert_eq!(find("sales+news@example.com", "+"), Some(sales.clone()));
    assert_eq!(find("sales-news@example.com", "+-"), Some(sales.clone()));
    assert_eq!(find("sales+news@example.com", ""), None, "plus addressing off");
    assert_eq!(find("+news@example.com", "+"), None);
    assert_eq!(find("support@example.com", "+"), Some(support.clone()));
    assert_eq!(
        find("orders@example.com", "+"),
        Some(sales.clone()),
        "the first account with it"
    );
    assert_eq!(find("orders+x@example.com", "+"), Some(sales.clone()));
    assert_eq!(find("later@example.com", "+"), Some(later.clone()));
    assert_eq!(
        find("external-alias@example.com", "+"),
        Some(later),
        "not the external account's"
    );
    assert_eq!(find("alice@example.com", "+"), None, "an external account");
    assert_eq!(find("team@example.com", "+"), None, "a shared account the sync feeds");
    assert_eq!(find("old@example.com", "+"), None, "a removed account");
    assert_eq!(find("nobody@example.com", "+"), None);
    assert_eq!(find("postmaster", "+"), None);
    let _ = (synced, support);

    // the edge node's map from copies of the same rows answers alike
    let copies = recipient_map(&facade);
    for (address, plus) in [
        ("sales@example.com", "+"),
        ("SALES@EXAMPLE.COM", "+"),
        ("sales+news@example.com", "+"),
        ("sales-news@example.com", "+-"),
        ("sales+news@example.com", ""),
        ("+news@example.com", "+"),
        ("support@example.com", "+"),
        ("orders@example.com", "+"),
        ("orders+x@example.com", "+"),
        ("later@example.com", "+"),
        ("external-alias@example.com", "+"),
        ("alice@example.com", "+"),
        ("team@example.com", "+"),
        ("old@example.com", "+"),
        ("nobody@example.com", "+"),
        ("postmaster", "+"),
    ] {
        assert_eq!(
            copies.find(address, plus),
            find(address, plus),
            "{address} with {plus:?}"
        );
    }
}

/// A [`RecipientMap`] of every account, identity and server row, as the edge node builds one from its copies.
fn recipient_map(facade: &EntityFacade) -> RecipientMap {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let list = |entity: &str| facade.find(entity).unwrap().list().unwrap().values().to_vec();
    let stores: Vec<String> = list("moqui.basic.email.EmailServer")
        .iter()
        .filter(|row| !field(row, "storeHost").is_empty())
        .map(|row| field(row, "emailServerId"))
        .collect();
    let accounts: Vec<RecipientAccount> = list("moqui.basic.email.EmailAccountAndSync")
        .iter()
        .map(|row| RecipientAccount {
            email_account_id: field(row, "emailAccountId"),
            email_address: field(row, "emailAddress"),
            account_kind_enum_id: field(row, "accountKindEnumId"),
            status_id: field(row, "statusId"),
            has_store_server: stores.contains(&field(row, "emailServerId")),
            quota_full: !field(row, "quotaFullDate").is_empty(),
        })
        .collect();
    let identities: Vec<RecipientIdentity> = list("moqui.basic.email.EmailIdentity")
        .iter()
        .map(|row| RecipientIdentity {
            email_identity_id: field(row, "emailIdentityId"),
            email_address: field(row, "emailAddress"),
            email_account_id: field(row, "emailAccountId"),
        })
        .collect();
    RecipientMap::new(&accounts, &identities)
}

/// One message to two accounts (one of them by two addresses) is stored once in each Inbox, with the trace fields,
/// the gateway's Authentication-Results only, its file as a DbResource, and its thread; the rules and the email ECAs
/// run once on each copy, a failing ECA logged and the rest going on; the gateway sending it again stores nothing.
#[test]
fn a_message_is_stored_once_per_account_with_files_rules_and_ecas() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    install();
    alice(&facade);
    install_ecas(&ctx);
    let sales = account("EakHosted", "sales@example.com", &[]);
    let support = account("EakShared", "support@example.com", &[]);
    identity(&support, "help@example.com");
    let rule = out_text(
        &ok(
            "create#EmailRule",
            &[
                ("ruleName", text("Files")),
                (
                    "conditionList",
                    Value::List(vec![map(&[
                        ("field", "subject"),
                        ("operator", "contains"),
                        ("value", "Files"),
                    ])]),
                ),
                ("actionList", Value::List(vec![map(&[("action", "flag")])])),
            ],
        ),
        "emailRuleId",
    );
    moqui_core::user::logout().unwrap();

    let report = receive(
        &facade,
        FILES,
        "carol@example.org",
        &[
            to(&sales, &["sales@example.com", "Sales+x@example.com"]),
            to(&support, &["help@example.com"]),
            to(&sales, &["sales@example.com"]),
        ],
    )
    .unwrap();
    assert!(!report.store_failed(), "{report:?}");
    assert!(!report.spam);
    assert_eq!(report.authentication, "spf=pass dkim=pass");
    assert_eq!(report.deliveries.len(), 2, "once per account: {report:?}");
    for (account, addresses) in [
        (&sales, vec!["sales@example.com", "Sales+x@example.com"]),
        (&support, vec!["help@example.com"]),
    ] {
        let (id, junk) = stored(&report, account);
        assert!(!junk);
        let row = one(&facade, MESSAGE, "emailMessageId", &id);
        assert_eq!(field(&row, "emailFolderId"), folder_id(&facade, account, "EfkInbox"));
        assert_eq!(field(&row, "statusId"), "ES_RECEIVED");
        assert_eq!(field(&row, "isRead"), "N");
        assert_eq!(field(&row, "isFlagged"), "Y", "the rule ran");
        assert_eq!(field(&row, "hasAttachment"), "Y");
        assert_eq!(field(&row, "subject"), "Files");
        assert_eq!(field(&row, "fromAddress"), "carol@example.org");
        let headers = field(&row, "headersString");
        assert!(headers.starts_with("Return-Path: <carol@example.org>"), "{headers}");
        assert_eq!(headers.matches("Return-Path:").count(), 1, "{headers}");
        for address in &addresses {
            assert!(headers.contains(&format!("Delivered-To: {address}")), "{headers}");
        }
        assert!(
            headers.contains("by moqui.example.com (mr-moqui) with ESMTP id S1"),
            "{headers}"
        );
        assert_eq!(
            headers.contains("for <help@example.com>"),
            addresses.len() == 1,
            "{headers}"
        );
        assert!(headers.contains("Authentication-Results: gw.example.com;"), "{headers}");
        assert!(!headers.contains("evil.example"), "{headers}");
        let files = rows(
            &facade,
            "moqui.basic.email.EmailMessageAttachment",
            &[("emailMessageId", &id)],
        );
        assert_eq!(files.len(), 1, "{files:?}");
        assert_eq!(field(&files[0], "fileName"), "report.pdf");
        let location = field(&files[0], "attachmentLocation");
        assert!(
            location.starts_with(&format!("dbresource://email/{account}/{id}/")),
            "{location}"
        );
        let bytes = ctx.factory().resource().location_bytes(&location).unwrap();
        assert_eq!(bytes.as_deref(), Some(&b"%PDF-1.4\n"[..]));
    }
    assert_eq!(
        field(
            &one(&facade, "moqui.basic.email.EmailRuleUse", "emailRuleId", &rule),
            "matchedCount"
        ),
        "2"
    );
    let mut lines = eca_lines();
    lines.sort();
    let mut expected = vec![format!("eca {sales} Files"), format!("eca {support} Files")];
    expected.sort();
    assert_eq!(lines, expected);

    // a reply joins the thread
    let reply = receive(
        &facade,
        &plain(
            "<reply@example.org>",
            "Re: Files",
            "sales@example.com",
            "In-Reply-To: <files@example.org>\r\n",
        ),
        "dan@example.org",
        &[to(&sales, &["sales@example.com"])],
    )
    .unwrap();
    let (reply_id, _) = stored(&reply, &sales);
    let root = by_message_id(&facade, &sales, "<files@example.org>").unwrap();
    assert_eq!(
        field(
            &one(&facade, MESSAGE, "emailMessageId", &reply_id),
            "rootEmailMessageId"
        ),
        field(&root, "emailMessageId")
    );

    // the gateway sends it again (after a 451 for another account): not stored twice, nothing runs again
    let again = receive(
        &facade,
        FILES,
        "carol@example.org",
        &[to(&sales, &["sales@example.com"])],
    )
    .unwrap();
    assert_eq!(again.deliveries[0].result, Ok(Outcome::Duplicate));
    assert_eq!(
        rows(
            &facade,
            MESSAGE,
            &[("emailAccountId", &sales), ("messageId", "<files@example.org>")]
        )
        .len(),
        1
    );
    assert_eq!(eca_lines().len(), 3, "the reply's, once");
    // another sender's message that only takes the same Message-ID is not a retry: it is stored beside the first, which
    // stays as it was (SEC-MAIL-08)
    let forged = receive(
        &facade,
        &plain("<files@example.org>", "Files, corrected", "sales@example.com", ""),
        "mallory@example.net",
        &[to(&sales, &["sales@example.com"])],
    )
    .unwrap();
    assert!(
        matches!(forged.deliveries[0].result, Ok(Outcome::Stored { .. })),
        "{forged:?}"
    );
    assert_eq!(
        rows(
            &facade,
            MESSAGE,
            &[("emailAccountId", &sales), ("messageId", "<files@example.org>")]
        )
        .len(),
        2
    );
    // of the ids a message names, its parent is the nearest one stored
    let later = receive(
        &facade,
        &plain(
            "<later@example.org>",
            "Re: Files",
            "sales@example.com",
            "References: <files@example.org> <reply@example.org> <elsewhere@example.net>\r\n",
        ),
        "dan@example.org",
        &[to(&sales, &["sales@example.com"])],
    )
    .unwrap();
    let row = one(&facade, MESSAGE, "emailMessageId", &stored(&later, &sales).0);
    assert_eq!(field(&row, "parentEmailMessageId"), reply_id);
    assert_eq!(field(&row, "rootEmailMessageId"), field(&root, "emailMessageId"));
    // a message with no header fields is refused
    assert!(receive(
        &facade,
        "\r\njust a body\r\n",
        "x@example.org",
        &[to(&sales, &["sales@example.com"])]
    )
    .is_err());
}

/// The gateway's spam verdict files the message in Junk, where no rule, ECA or automatic reply runs on it; a verdict
/// of no leaves it in the Inbox.
/// With no email ECA rule, Inbox mail and what the account's rules do to it commit in one frame; when the rules fail
/// there (here a rule's write that fails at the commit: a create of a row that is there), the message is stored alone and the rules run after it on their own,
/// so a failing rule never loses mail.
#[test]
fn a_rule_that_fails_with_the_store_leaves_the_message_stored() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let ctx = moqui_core::context::ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open_with(
        &moqui_core::context::framework_dir(),
        moqui_core::testing::Options {
            entity_eca: true,
            ..Default::default()
        },
    );
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    moqui_core::entity::load_feed::add_eca_rules(
        &facade,
        r#"<eecas>
            <eeca id="FlagRefused" entity="moqui.basic.email.EmailMessage" on-update="true">
                <condition><expression>entityValue.isFlagged == 'Y'</expression></condition>
                <actions><script>
                    const again = ec.entity.makeValue('moqui.basic.email.EmailAccount')
                    again.emailAccountId = entityValue.emailAccountId
                    again.create()
                </script></actions>
            </eeca>
        </eecas>"#,
    )
    .unwrap();
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let sales = account("EakHosted", "sales@example.com", &[]);
    let quiet = account("EakHosted", "quiet@example.com", &[]);
    ok(
        "create#EmailRule",
        &[
            ("ruleName", text("Flag all")),
            ("emailAccountId", text(&sales)),
            (
                "conditionList",
                Value::List(vec![map(&[
                    ("field", "subject"),
                    ("operator", "contains"),
                    ("value", "Files"),
                ])]),
            ),
            ("actionList", Value::List(vec![map(&[("action", "flag")])])),
        ],
    );
    moqui_core::user::logout().unwrap();
    let frames = |address: &str, account: &str| {
        let before = moqui_core::entity::cache::tx_cache_stats();
        let report = receive(&facade, FILES, "carol@example.org", &[to(account, &[address])]).unwrap();
        assert!(!report.store_failed(), "{report:?}");
        let (id, _) = stored(&report, account);
        let after = moqui_core::entity::cache::tx_cache_stats();
        (id, after.frames - before.frames)
    };
    // an account with no rule: the message and its (no) rules in one frame
    let (_, together) = frames("quiet@example.com", &quiet);
    // the rule's write fails the commit: the message is stored again alone, in a frame of its own
    let (id, apart) = frames("sales@example.com", &sales);
    assert!(
        apart > together,
        "the store was done again alone, and the rules apart: {apart} frames, {together}"
    );
    let row = one(&facade, MESSAGE, "emailMessageId", &id);
    assert_eq!(field(&row, "subject"), "Files");
    assert_eq!(field(&row, "emailAccountId"), sales);
    let messages = rows(&facade, MESSAGE, &[("emailAccountId", sales.as_str())]);
    assert_eq!(messages.len(), 1, "stored once");
}

/// A rule's forward is claimed in the frame that stores the message and runs its rules, and sent once that commits:
/// when the frame fails after the rules ran, the message is stored alone and the rules run again, and the forward goes
/// once (plans/archive/High-Level-Review.md HL-028). The send registered for the commit runs with no user, as the listener's
/// delivery has none.
#[test]
fn a_forward_whose_storing_frame_fails_after_the_rules_is_sent_once() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = setup_inline();
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let sales = account(
        "EakHosted",
        "sales@example.com",
        &[
            ("smtpHost", text("127.0.0.1")),
            ("smtpPort", text("2525")),
            ("smtpStartTls", text("N")),
        ],
    );
    ok(
        "create#EmailRule",
        &[
            ("ruleName", text("Keep plans")),
            ("emailAccountId", text(&sales)),
            (
                "conditionList",
                Value::List(vec![map(&[
                    ("field", "subject"),
                    ("operator", "contains"),
                    ("value", "Plan"),
                ])]),
            ),
            (
                "actionList",
                Value::List(vec![map(&[("action", "forwardTo"), ("value", "keep@example.org")])]),
            ),
        ],
    );
    moqui_core::user::logout().unwrap();
    let sink = super::SinkGuard::install();
    super::delivery::FAIL_AFTER_RULES.with(|fail| fail.set(true));
    let report = receive(
        &facade,
        &plain("<plan@example.org>", "Plan", "sales@example.com", ""),
        "dan@example.org",
        &[to(&sales, &["sales@example.com"])],
    )
    .unwrap();
    assert!(
        !super::delivery::FAIL_AFTER_RULES.with(std::cell::Cell::get),
        "the frame with the rules failed"
    );
    let (id, _) = stored(&report, &sales);
    assert!(sink.sent().is_empty(), "nothing is sent before a commit");
    ctx.factory().run_pending();
    let sent = sink.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].to, ["keep@example.org"]);
    assert_eq!(sent[0].subject, "Fwd: Plan");
    let forwards = rows(&facade, MESSAGE, &[("parentEmailMessageId", id.as_str())]);
    assert_eq!(forwards.len(), 1, "the first frame's forward went with it");
    assert_eq!(field(&forwards[0], "statusId"), "ES_SENT");
    ctx.factory().run_pending();
    assert_eq!(sink.sent().len(), 1, "sent once");
    // SEC-MAIL-05: a forward is marked automatic, so another account's rule does not send it back, and automatic mail
    // is not forwarded
    assert!(
        sent[0].mime.contains("Auto-Submitted: auto-generated"),
        "{}",
        sent[0].mime
    );
    receive(
        &facade,
        &plain(
            "<plan-reply@example.org>",
            "Plan (out of office)",
            "sales@example.com",
            "Auto-Submitted: auto-replied\r\n",
        ),
        "dan@example.org",
        &[to(&sales, &["sales@example.com"])],
    )
    .unwrap();
    ctx.factory().run_pending();
    assert_eq!(sink.sent().len(), 1, "automatic mail is not forwarded");
}

#[test]
fn the_gateways_spam_verdict_files_in_junk() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    install();
    alice(&facade);
    install_ecas(&ctx);
    let sales = account("EakHosted", "sales@example.com", &[]);
    moqui_core::user::logout().unwrap();
    let report = receive(
        &facade,
        &plain(
            "<spam@example.org>",
            "Win",
            "sales@example.com",
            "X-Spam-Flag: YES\r\nX-Spam-Status: Yes, score=9.1\r\n",
        ),
        "dan@example.org",
        &[to(&sales, &["sales@example.com"])],
    )
    .unwrap();
    assert!(report.spam);
    let (id, junk) = stored(&report, &sales);
    assert!(junk);
    assert_eq!(
        field(&one(&facade, MESSAGE, "emailMessageId", &id), "emailFolderId"),
        folder_id(&facade, &sales, "EfkJunk")
    );
    assert!(eca_lines().is_empty());
    let report = receive(
        &facade,
        &plain(
            "<ham@example.org>",
            "Lunch",
            "sales@example.com",
            "X-Spam-Status: No, score=0.2\r\n",
        ),
        "dan@example.org",
        &[to(&sales, &["sales@example.com"])],
    )
    .unwrap();
    let (id, junk) = stored(&report, &sales);
    assert!(!junk && !report.spam);
    assert_eq!(
        field(&one(&facade, MESSAGE, "emailMessageId", &id), "emailFolderId"),
        folder_id(&facade, &sales, "EfkInbox")
    );
    assert_eq!(eca_lines().len(), 1);
}

/// A full mark whose notice fails is rolled back with it, so the next check marks the account and tells its users then
/// (COM-UI-032: the mark and the notice are kept or lost together).
#[test]
fn a_full_mark_whose_notice_fails_is_rolled_back_and_told_at_the_next_check() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let sales = account("EakHosted", "sales@example.com", &[]);
    moqui_core::user::logout().unwrap();
    let first = plain("<qf1@example.org>", "One", "sales@example.com", "");
    receive(
        &facade,
        &first,
        "dan@example.org",
        &[to(&sales, &["sales@example.com"])],
    )
    .unwrap();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut topic = facade.make_value("moqui.security.user.NotificationTopic").unwrap();
    topic.set("topic", Value::string(FULL_TOPIC));
    topic.set("persistOnSend", Value::string("Y"));
    topic.create(&facade).unwrap();
    update(
        &facade,
        ACCOUNT,
        ("emailAccountId", &sales),
        &[("quotaBytes", Value::I64(1))],
    );
    let marked = || {
        !field(
            &one(
                &facade,
                "moqui.basic.email.EmailAccountAndSync",
                "emailAccountId",
                &sales,
            ),
            "quotaFullDate",
        )
        .is_empty()
    };
    let notices = || {
        facade
            .find("moqui.security.user.NotificationMessage")
            .unwrap()
            .eq("topic", Value::string(FULL_TOPIC))
            .count()
            .unwrap()
    };
    let refused = super::delivery::mark_full(&facade, &sales, true, || {
        Err(moqui_lib::error::Error::new("the notice fails"))
    });
    assert!(refused.is_err());
    assert!(!marked(), "the mark is rolled back with its notice");
    assert_eq!(notices(), 0);
    assert!(over_quota(&facade, &sales).unwrap());
    assert!(marked(), "the next check marks it");
    assert_eq!(notices(), 1, "and tells its users");
}

/// SEC-MAIL-07: an account that keeps its quota of mail (`quotaBytes`, else the conf's 10 GiB) is over it, and a message
/// for it is held (a temporary failure, the listener's 451, an edge node's retry) while another account takes it; once
/// it has room, the retry stores it.
#[test]
fn a_full_account_takes_no_more_mail_until_it_has_room() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let sales = account("EakHosted", "sales@example.com", &[]);
    let support = account("EakShared", "support@example.com", &[]);
    moqui_core::user::logout().unwrap();
    let both = [
        to(&sales, &["sales@example.com"]),
        to(&support, &["support@example.com"]),
    ];
    let first = plain("<q1@example.org>", "One", "sales@example.com, support@example.com", "");
    receive(&facade, &first, "dan@example.org", &both).unwrap();
    let full = |account: &str| {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        over_quota(&facade, account).unwrap()
    };
    assert!(!full(&sales) && !full(&support), "under the default quota");
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut topic = facade.make_value("moqui.security.user.NotificationTopic").unwrap();
        topic.set("topic", Value::string(FULL_TOPIC));
        topic.set("persistOnSend", Value::string("Y"));
        topic.create(&facade).unwrap();
    }
    let marked = |account: &str| {
        !field(
            &one(
                &facade,
                "moqui.basic.email.EmailAccountAndSync",
                "emailAccountId",
                account,
            ),
            "quotaFullDate",
        )
        .is_empty()
    };
    let notices = || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find("moqui.security.user.NotificationMessage")
            .unwrap()
            .eq("topic", Value::string(FULL_TOPIC))
            .count()
            .unwrap()
    };
    update(
        &facade,
        ACCOUNT,
        ("emailAccountId", &sales),
        &[("quotaBytes", Value::I64(1))],
    );
    // found full in a transaction that then rolls back: the mark and its notice are kept together, in their own
    let rolled = facade.default_transactions().unwrap().run(
        moqui_core::transaction::TransactionAttribute::UseOrBegin,
        None,
        || {
            assert!(full(&sales));
            Err::<(), _>(moqui_lib::error::Error::new("the caller rolls back"))
        },
    );
    assert!(rolled.is_err());
    assert!(!full(&support));
    assert!(
        marked(&sales) && !marked(&support),
        "the full mark, which an edge node answers 452 by"
    );
    assert!(full(&sales));
    assert_eq!(notices(), 1, "its users are told once");
    let second = plain("<q2@example.org>", "Two", "sales@example.com, support@example.com", "");
    let report = receive(&facade, &second, "dan@example.org", &both).unwrap();
    assert!(report.store_failed());
    let held = report
        .deliveries
        .iter()
        .find(|delivery| delivery.email_account_id == sales)
        .unwrap();
    assert!(
        matches!(&held.result, Err(text) if text.contains("over its mailbox quota")),
        "{held:?}"
    );
    stored(&report, &support);
    update(
        &facade,
        ACCOUNT,
        ("emailAccountId", &sales),
        &[("quotaBytes", Value::I64(1 << 30))],
    );
    assert!(!full(&sales));
    assert!(!marked(&sales), "found under, the mark is cleared");
    let retry = receive(&facade, &second, "dan@example.org", &both).unwrap();
    stored(&retry, &sales);
    assert!(retry
        .deliveries
        .iter()
        .any(|delivery| delivery.email_account_id == support && delivery.result == Ok(Outcome::Duplicate)));

    // a full account gets no mail that would check it again: the job clears the mark once it has room
    update(
        &facade,
        ACCOUNT,
        ("emailAccountId", &sales),
        &[("quotaBytes", Value::I64(1))],
    );
    assert!(full(&sales) && marked(&sales));
    assert_eq!(notices(), 2, "each time it fills up again");
    update(
        &facade,
        ACCOUNT,
        ("emailAccountId", &sales),
        &[("quotaBytes", Value::I64(1 << 30))],
    );
    assert!(marked(&sales), "nothing checked it yet");
    let out = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        check_full_mailboxes(&std::collections::BTreeMap::new(), &facade).unwrap()
    };
    assert_eq!(out.get("clearedCount"), Some(&Value::I64(1)));
    assert!(!marked(&sales));
}

/// A store that fails is that account's error (the listener's 451) and the other account keeps its copy; after the
/// store, a failing ECA is logged and the automatic reply still goes.
#[test]
fn a_failed_store_is_that_accounts_error_and_later_steps_are_failure_tolerant() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = setup_inline();
    let _entered = ctx.enter();
    install();
    alice(&facade);
    install_ecas(&ctx);
    let broken = account("EakHosted", "broken@example.com", &[]);
    let support = account(
        "EakShared",
        "support@example.com",
        &[
            ("smtpHost", text("127.0.0.1")),
            ("smtpPort", text("2525")),
            ("smtpStartTls", text("N")),
        ],
    );
    ok(
        "store#EmailOutOfOffice",
        &[
            ("emailAccountId", text(&support)),
            ("fromDate", stamp(now() - 86_400_000)),
            ("bodyHtml", text("<p>We answer within a day</p>")),
        ],
    );
    let inbox = folder_id(&facade, &broken, "EfkInbox");
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut row = facade.make_value("moqui.basic.email.EmailFolder").unwrap();
        row.set("emailFolderId", text(&inbox));
        row.delete(&facade).unwrap();
    }
    moqui_core::user::logout().unwrap();
    let sink = super::SinkGuard::install();
    let report = receive(
        &facade,
        &plain(
            "<ask@example.org>",
            "Question",
            "broken@example.com, support@example.com",
            "",
        ),
        "dan@example.org",
        &[
            to(&broken, &["broken@example.com"]),
            to(&support, &["support@example.com"]),
        ],
    )
    .unwrap();
    assert!(report.store_failed());
    let failed = report
        .deliveries
        .iter()
        .find(|delivery| delivery.email_account_id == broken)
        .unwrap();
    assert!(
        failed
            .result
            .as_ref()
            .is_err_and(|text| text.contains("no Inbox folder")),
        "{failed:?}"
    );
    let (id, _) = stored(&report, &support);
    assert_eq!(
        field(&one(&facade, MESSAGE, "emailMessageId", &id), "subject"),
        "Question"
    );
    assert_eq!(eca_lines(), [format!("eca {support} Question")], "the other rule ran");
    ctx.factory().run_pending();
    let sent = sink.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].to, ["dan@example.org"]);
    assert!(rows(&facade, MESSAGE, &[("emailAccountId", &broken)]).is_empty());
}

/// A recipient with NOTIFY=SUCCESS gets one "delivered" report through its account's server, and an ORCPT its
/// Original-Recipient field; the gateway's resend (a duplicate) and a recipient that did not ask tell nothing.
#[test]
fn a_delivered_report_goes_to_the_sender_for_notify_success() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let server = [
        ("smtpHost", text("127.0.0.1")),
        ("smtpPort", text("2525")),
        ("smtpStartTls", text("N")),
    ];
    let sales = account("EakHosted", "sales@example.com", &server);
    let support = account("EakShared", "support@example.com", &server);
    moqui_core::user::logout().unwrap();
    let sink = super::SinkGuard::install();
    let recipients = [
        Recipients {
            dsn: vec![RecipientDsn {
                address: "sales@example.com".to_string(),
                notify: "SUCCESS,FAILURE".to_string(),
                original: "rfc822;Sales+news@example.com".to_string(),
            }],
            ..to(&sales, &["sales@example.com"])
        },
        Recipients {
            dsn: vec![RecipientDsn {
                address: "support@example.com".to_string(),
                notify: "FAILURE".to_string(),
                original: String::new(),
            }],
            ..to(&support, &["support@example.com"])
        },
    ];
    let raw = plain(
        "<dsn@example.org>",
        "Tell me",
        "sales@example.com, support@example.com",
        "Authentication-Results: gw.example.com; spf=pass smtp.mailfrom=example.org\r\n",
    );
    let envelope = Envelope {
        dsn_envid: "QQ314159".to_string(),
        ..envelope("dan@example.org")
    };
    let delivered = || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        deliver(&facade, raw.as_bytes(), &envelope, &recipients, &options()).unwrap()
    };
    let report = delivered();
    let (id, _) = stored(&report, &sales);
    let headers = field(&one(&facade, MESSAGE, "emailMessageId", &id), "headersString");
    assert!(
        headers.contains("Original-Recipient: rfc822;Sales+news@example.com"),
        "{headers}"
    );
    let sent = sink.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].to, ["dan@example.org"]);
    assert_eq!(sent[0].subject, "Delivery Status Notification (delivered)");
    let report_text = &sent[0].body_text;
    assert!(
        report_text.contains("Original-Envelope-Id: QQ314159\r\n"),
        "{report_text}"
    );
    assert!(
        report_text.contains("Final-Recipient: rfc822; sales@example.com\r\nAction: delivered\r\n"),
        "{report_text}"
    );
    assert!(!report_text.contains("support@example.com\r\nAction"), "{report_text}");
    assert!(report_text.contains("Subject: Tell me\r\n"), "the header is returned");
    let again = delivered();
    assert!(again
        .deliveries
        .iter()
        .all(|delivery| delivery.result == Ok(Outcome::Duplicate)));
    assert_eq!(sink.sent().len(), 1, "a resend tells nothing again");

    // SEC-MAIL-06: only an authenticated sender is told, under a set authserv-id
    let gw = "gw.example.com";
    let cases = [
        (
            gw,
            gw,
            "spf=fail smtp.mailfrom=example.org; dmarc=pass header.from=example.org",
            true,
        ),
        (gw, gw, "spf=softfail; dmarc=pass header.from=news.example.org", true),
        (gw, gw, "spf=fail; dmarc=pass header.from=bank.example", false),
        (
            gw,
            gw,
            "spf=fail; dmarc=pass (header.from=example.org) header.from=bank.example",
            false,
        ),
        (gw, gw, "none", false),
        (gw, "evil.example", "spf=pass smtp.mailfrom=example.org", false),
        ("", gw, "spf=pass smtp.mailfrom=example.org", false),
    ];
    for (index, (authserv, writer, results, told)) in cases.into_iter().enumerate() {
        let before = sink.sent().len();
        let raw = plain(
            &format!("<dsn{index}@example.org>"),
            "Tell me",
            "sales@example.com",
            &format!("Authentication-Results: {writer}; {results}\r\n"),
        );
        let options = Options {
            authserv_id: authserv.to_string(),
            ..options()
        };
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let report = deliver(&facade, raw.as_bytes(), &envelope, &recipients[..1], &options).unwrap();
        stored(&report, &sales);
        assert_eq!(sink.sent().len(), before + usize::from(told), "{authserv}: {results}");
    }
}

// The message text helpers, with no database: header fields, the gateway's verdict, the trace fields and the
// "delivered" report.

mod text {
    use crate::delivery::{
        authserv_of, authserv_warning, delivered_report, field_name_value, header_fields, notice_authenticated,
        relaxed_aligned, says_yes, split_head, verdict, with_trace, Envelope, RecipientDsn, Recipients,
    };
    use crate::store::parse_message;

    #[test]
    fn header_fields_keep_their_folded_lines() {
        let raw = b"A: one\r\nB: two\r\n  more\r\nC: three\r\n\r\nbody\r\n";
        let (head, body) = split_head(raw);
        assert_eq!(body, b"\r\nbody\r\n");
        let fields = header_fields(head);
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[1], b"B: two\r\n  more\r\n");
        assert_eq!(field_name_value(fields[1]), ("B".to_string(), "two more".to_string()));
        let (head, body) = split_head(b"Only: header\n");
        assert_eq!(head, b"Only: header\n");
        assert!(body.is_empty());
    }

    #[test]
    fn an_empty_authserv_id_is_warned_of_where_mail_comes_without_a_listener() {
        assert!(authserv_warning("", true, || false).is_some_and(|text| text.contains("edge node")));
        assert!(authserv_warning("", false, || true).is_some_and(|text| text.contains("IMAP")));
        assert_eq!(authserv_warning("", false, || false), None);
        assert_eq!(authserv_warning("mx.example.com", true, || true), None);
    }

    #[test]
    fn verdicts_read_the_gateway_fields() {
        assert!(says_yes("YES"));
        assert!(says_yes(" Yes, score=7.1 required=5.0"));
        assert!(!says_yes("No, score=0.1"));
        assert!(!says_yes(""));
        assert_eq!(authserv_of("mx.example.com 1; spf=pass"), "mx.example.com");
        assert_eq!(
            verdict(&[
                "mx.example.com; spf=pass smtp.mailfrom=a.org; dkim=fail header.d=a.org".to_string(),
                "mx.example.com; dkim=pass; dmarc=pass (p=none)".to_string(),
            ]),
            "spf=pass dkim=fail dmarc=pass"
        );
        // a quoted value or a comment that holds `;` separates nothing: a sender's text there is not a result
        assert_eq!(
            verdict(&[
                "mx.example.com; spf=fail (x; dmarc=pass) smtp.mailfrom=\"a; dmarc=pass header.from=bank.example\\\" (\"@a.org; dmarc=fail header.from=a.org".to_string()
            ]),
            "spf=fail dmarc=fail"
        );
    }

    /// SEC-MAIL-06: a delivered notice needs a trusted spf=pass, or dmarc=pass aligned with the envelope sender.
    #[test]
    fn a_delivered_notice_needs_an_authenticated_sender() {
        let ok = |id: &str, value: &str| notice_authenticated(id, &[value.to_string()], "dan@mail.example.org");
        assert!(ok("mx", "mx; spf=pass smtp.mailfrom=mail.example.org"));
        assert!(ok("mx", "mx; spf=none; dmarc=pass (p=reject) header.from=example.org"));
        assert!(!ok("mx", "mx; spf=fail; dmarc=pass header.from=example.net"));
        assert!(!ok("mx", "mx; spf=fail; dmarc=pass"));
        assert!(!ok("mx", "mx; dkim=pass header.d=mail.example.org"));
        assert!(!ok(
            "mx",
            "mx; spf=fail (spf=pass); dmarc=fail header.from=mail.example.org"
        ));
        assert!(!ok("", "mx; spf=pass smtp.mailfrom=mail.example.org"));
        assert!(!notice_authenticated("mx", &[], "dan@example.org"));
        assert!(relaxed_aligned("Example.org.", "example.org"));
        assert!(relaxed_aligned("a.example.org", "example.org"));
        assert!(!relaxed_aligned("a.example.org", "b.example.org"));
        assert!(!relaxed_aligned("evilexample.org", "example.org"));
        assert!(!relaxed_aligned("org", "example.org"));
    }

    #[test]
    fn the_trace_fields_go_on_top() {
        let raw = b"Return-Path: <forged@x.org>\r\nSubject: Hi\r\n\r\nbody\r\n";
        let (head, body) = split_head(raw);
        let fields: Vec<&[u8]> = header_fields(head)
            .into_iter()
            .filter(|field| !field.starts_with(b"Return-Path"))
            .collect();
        let envelope = Envelope {
            mail_from: "a@x.org".to_string(),
            helo: "gw.example.com\u{7}".to_string(),
            client_ip: "10.0.0.5".to_string(),
            protocol: "ESMTP".to_string(),
            session_id: "s1".to_string(),
            hostname: "moqui.example.com".to_string(),
            ..Envelope::default()
        };
        let recipient = Recipients {
            email_account_id: "A1".to_string(),
            addresses: vec!["Sales@example.com".to_string()],
            dsn: vec![RecipientDsn {
                address: "Sales@example.com".to_string(),
                notify: "SUCCESS".to_string(),
                original: "rfc822;sales+x@example.com".to_string(),
            }],
        };
        let text = String::from_utf8(with_trace(&fields, body, &envelope, &recipient)).unwrap();
        assert!(text.starts_with("Return-Path: <a@x.org>\r\nDelivered-To: Sales@example.com\r\nOriginal-Recipient: rfc822;sales+x@example.com\r\nReceived: from gw.example.com? ([10.0.0.5])\r\n\tby moqui.example.com (mr-moqui) with ESMTP id s1\r\n\tfor <Sales@example.com>;"), "{text}");
        assert!(text.ends_with("\r\nSubject: Hi\r\n\r\nbody\r\n"), "{text}");
        assert_eq!(text.matches("Return-Path").count(), 1);
    }

    #[test]
    fn a_delivered_report_names_each_recipient_and_returns_the_header() {
        let envelope = Envelope {
            mail_from: "a@x.org".to_string(),
            session_id: "S1".to_string(),
            hostname: "mx.example.com".to_string(),
            dsn_envid: "QQ314159".to_string(),
            ..Envelope::default()
        };
        let one = RecipientDsn {
            address: "sales@example.com".to_string(),
            notify: "SUCCESS,FAILURE".to_string(),
            original: "rfc822;Sales@Example.com".to_string(),
        };
        assert!(one.wants_success());
        assert!(!RecipientDsn {
            notify: "FAILURE,DELAY".to_string(),
            ..RecipientDsn::default()
        }
        .wants_success());
        let text = String::from_utf8(delivered_report(
            b"Subject: Hi\r\nMessage-ID: <m@x.org>\r\n",
            &envelope,
            &[&one],
            "Mon, 19 Oct 2026 11:00:00 +0000",
        ))
        .unwrap();
        assert!(
            text.starts_with("From: Mail Delivery System <MAILER-DAEMON@mx.example.com>\r\nTo: <a@x.org>\r\n"),
            "{text}"
        );
        assert!(
            text.contains(
                "Content-Type: multipart/report; report-type=delivery-status;\r\n\tboundary=\"S1.dsn/mx.example.com\""
            ),
            "{text}"
        );
        assert!(text.contains("Reporting-MTA: dns; mx.example.com\r\nOriginal-Envelope-Id: QQ314159\r\nArrival-Date: Mon, 19 Oct 2026 11:00:00 +0000\r\n\r\nOriginal-Recipient: rfc822;Sales@Example.com\r\nFinal-Recipient: rfc822; sales@example.com\r\nAction: delivered\r\nStatus: 2.0.0\r\n"), "{text}");
        assert!(text.ends_with("Content-Type: text/rfc822-headers\r\n\r\nSubject: Hi\r\nMessage-ID: <m@x.org>\r\n\r\n--S1.dsn/mx.example.com--\r\n"), "{text}");
        assert!(parse_message(text.as_bytes()).is_ok());
        // the sender wrote the header block: a notice returns its whole fields up to 4 KiB, not a megabyte of chosen
        // text (SEC-MAIL-06)
        let big = format!(
            "Subject: Hi\r\nX-Chosen: {}\r\nMessage-ID: <m@x.org>\r\n",
            "spam ".repeat(200_000)
        );
        let cut = String::from_utf8(delivered_report(
            big.as_bytes(),
            &envelope,
            &[&one],
            "Mon, 19 Oct 2026 11:00:00 +0000",
        ))
        .unwrap();
        assert!(cut.len() < 6000, "{}", cut.len());
        assert!(cut.contains("text/rfc822-headers\r\n\r\nSubject: Hi\r\n") && !cut.contains("X-Chosen"));
        assert!(parse_message(cut.as_bytes()).is_ok());
    }
}
