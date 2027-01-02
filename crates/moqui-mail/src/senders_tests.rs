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

//! The framework's mail senders, which moved here with the send path (plans/archive/Crate-Split.md): an email ECA that
//! sends a template, a notification topic's email, the daily digest, the login code and the password reset mailed from
//! the service worker, and the read fence on a send.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use moqui_lib::object::{to_plain_string, Value};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::notify::NotificationMessage;
use moqui_core::service::ServicePools;
use moqui_core::web::{WebRequest, WebResponse};

use crate::SharedSinkGuard;

const NOTIFICATIONS: &str = "org.moqui.ui.NotificationServices";
const MESSAGE_USER: &str = "moqui.security.user.NotificationMessageUser";
const MAIL_WAIT: Duration = Duration::from_secs(10);

/// A factory on the framework component with the in-memory entity facade.
fn open(pools: ServicePools) -> (ExecutionContext, EntityFacade) {
    let ctx = ExecutionContextFactory::test_context_in("", pools, moqui_core::context::framework_dir());
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

fn unique(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "{prefix}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut row = facade.make_value(entity).unwrap();
    for (field, value) in fields {
        row.set(*field, Value::string(*value));
    }
    row.create(facade).unwrap();
}

fn seed(facade: &EntityFacade, context: &ExecutionContext, entity: &str, fields: &[(&str, &str)]) {
    let _authz = context.disable_authz();
    row(facade, entity, fields);
}

fn account(facade: &EntityFacade, user_id: &str, email: &str) {
    row(
        facade,
        "moqui.security.UserAccount",
        &[
            ("userId", user_id),
            ("username", user_id),
            ("emailAddress", email),
            ("timeZone", "America/Chicago"),
        ],
    );
}

fn topic_row(facade: &EntityFacade, name: &str, fields: &[(&str, &str)]) {
    let mut all = vec![("topic", name)];
    all.extend_from_slice(fields);
    row(facade, "moqui.security.user.NotificationTopic", &all);
}

fn text(row: &EntityValue, field: &str) -> String {
    row.get(field).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Send a persisted notification to `user_id` and return its id.
fn notify(topic: &str, user_id: &str, title: &str, fill: impl FnOnce(&mut NotificationMessage)) -> String {
    let mut note = NotificationMessage::new();
    note.topic(topic).user_id(user_id).title(title).persist(true);
    fill(&mut note);
    note.send().unwrap();
    note.notification_message_id().unwrap().to_string()
}

/// A `NotificationServices` service.
fn call(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    moqui_core::service::sync(&format!("{NOTIFICATIONS}.{name}"), &parameters)
        .unwrap_or_else(|err| panic!("{name}: {err}"))
}

/// The errors of the current context, cleared for the next call.
fn errors() -> String {
    ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default()
}

fn count(out: &BTreeMap<String, Value>, key: &str) -> i64 {
    out.get(key)
        .map(to_plain_string)
        .and_then(|text| text.parse().ok())
        .unwrap_or(-1)
}

#[test]
fn email_eca_runs_its_action_and_sends_the_screen_mail() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let facade = moqui_core::testing::open();
    let context = ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    moqui_core::service::install_eca_rules(
        context.factory(),
        "",
        r#"<emecas>
                <emeca rule-name="SendNotice">
                    <condition><expression>true</expression></condition>
                    <actions>
                        <script>ec.message.addMessage("emailEcaRan");</script>
                        <service-call name="org.moqui.mail.EmailServices.send#EmailTemplate">
                            <field-map field-name="emailTemplateId" value="T1"/>
                            <field-map field-name="toAddresses" value="a@example.com"/>
                        </service-call>
                    </actions>
                </emeca>
            </emecas>"#,
    );
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    moqui_core::service::load_definitions().unwrap();
    // No template yet: the send adds an error and the rule's generated code returns, as in Java.
    moqui_core::service::run_email_rules(&BTreeMap::new()).unwrap();
    let errors = context.message().errors().join("\n");
    assert!(errors.contains("No EmailTemplate record found"), "{errors}");
    assert!(context.message().messages().iter().any(|text| text == "emailEcaRan"));
    context.message().clear();

    // With the template, its body screen renders in html and text and the mail goes out.
    let body = format!("{}/testdata/MailBody.xml", env!("CARGO_MANIFEST_DIR"));
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailServer",
        &[("emailServerId", "ECA_SMTP"), ("smtpHost", "smtp.example.com")],
    );
    seed(
        &facade,
        &context,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "T1"),
            ("emailServerId", "ECA_SMTP"),
            ("fromAddress", "from@example.com"),
            ("subject", "Noticed"),
            ("bodyScreenLocation", &body),
        ],
    );
    let sink = crate::SinkGuard::install();
    moqui_core::service::run_email_rules(&BTreeMap::new()).unwrap();
    let errors = context.message().errors().join("\n");
    assert!(errors.is_empty(), "{errors}");
    let sent = sink.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, ["a@example.com"]);
    assert!(sent[0].body.contains("Hello nobody"), "{}", sent[0].body);
    assert!(sent[0].body_text.contains("Subject: Noticed"), "{}", sent[0].body_text);
}

/// The SMTP server `NOTE_SMTP` (returned, to change), the template `NOTE_MAIL` with the `NotificationEmail.xml` body,
/// and a new topic that emails it and saves each `EmailMessage` (its name returned).
fn mail_topic(facade: &EntityFacade) -> (EntityValue, String) {
    let mut server = facade.make_value("moqui.basic.email.EmailServer").unwrap();
    server.set("emailServerId", Value::string("NOTE_SMTP"));
    server.set("smtpHost", Value::string("smtp.example.com"));
    server.create(facade).unwrap();
    let mut template = facade.make_value("moqui.basic.email.EmailTemplate").unwrap();
    for (field, value) in [
        ("emailTemplateId", "NOTE_MAIL"),
        ("emailServerId", "NOTE_SMTP"),
        (
            "bodyScreenLocation",
            "component://framework/screen/NotificationEmail.xml",
        ),
        ("webappName", "webroot"),
        ("fromAddress", "notify@example.com"),
        ("subject", "${title}"),
    ] {
        template.set(field, Value::string(value));
    }
    template.create(facade).unwrap();
    let topic = unique("MailOut");
    topic_row(
        facade,
        &topic,
        &[
            ("description", "Mail Out"),
            ("emailNotifications", "Y"),
            ("emailTemplateId", "NOTE_MAIL"),
            ("emailMessageSave", "Y"),
        ],
    );
    (server, topic)
}

/// COM-UI-032: a notification sent inside a transaction has its rows in it and is emailed at its commit, its
/// `EmailMessage` id then stored on the recipient's row; a rollback takes the rows away and sends no email.
#[test]
fn a_notification_email_waits_for_the_senders_commit() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    let _authz = ctx.disable_authz();
    let (_, topic) = mail_topic(&facade);
    let user = unique("carol");
    account(&facade, &user, "carol@example.com");
    let sink = crate::SinkGuard::install();
    let tx = facade.default_transactions().unwrap();
    let send = |title: &str| {
        let mut note = NotificationMessage::new();
        note.topic(&topic)
            .user_id(&user)
            .title(title)
            .persist(true)
            .send()
            .unwrap();
        assert!(
            note.email_message_id_by_user_id().is_empty(),
            "no email before the commit"
        );
        note.notification_message_id().unwrap().to_string()
    };
    let user_row = |id: &str| {
        facade
            .find(MESSAGE_USER)
            .unwrap()
            .eq("notificationMessageId", Value::string(id))
            .eq("userId", Value::string(&user))
            .one()
            .unwrap()
    };

    let mut dropped = String::new();
    let rolled = tx.run(moqui_core::transaction::TransactionAttribute::UseOrBegin, None, || {
        dropped = send("Rolled back");
        assert!(sink.sent().is_empty(), "no email before the commit");
        Err::<(), _>(moqui_lib::error::Error::new("roll back the notice"))
    });
    assert!(rolled.is_err());
    assert!(sink.sent().is_empty(), "no email for a rollback");
    assert!(user_row(&dropped).is_none(), "no row for a rollback");

    let mut kept = String::new();
    tx.run(moqui_core::transaction::TransactionAttribute::UseOrBegin, None, || {
        kept = send("Committed");
        assert!(sink.sent().is_empty(), "no email before the commit");
        let row = user_row(&kept).expect("the row is in the transaction");
        assert!(text(&row, "emailMessageId").is_empty(), "no email id before the commit");
        Ok::<(), moqui_lib::error::Error>(())
    })
    .unwrap();
    let sent = sink.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].subject, "Committed");
    assert_eq!(sent[0].to, ["carol@example.com"]);
    let row = user_row(&kept).expect("NotificationMessageUser");
    assert!(
        !text(&row, "emailMessageId").is_empty(),
        "the email id is stored after the commit"
    );
    assert!(row.get("sentDate").is_some_and(|value| !value.is_null()));
}

/// `emailNotifications` Y: the notification goes out by email with the `NotificationEmail.xml` body in html
/// and text, and the saved `EmailMessage` id is stored on the recipient's `NotificationMessageUser` row.
#[test]
fn email_notification_sends_the_screen_body_and_stores_the_email_message_id() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    let _authz = ctx.disable_authz();
    let (mut server, topic) = mail_topic(&facade);
    let user = unique("bob");
    account(&facade, &user, "bob@example.com");
    let title = unique("Disk full");
    let sink = crate::SinkGuard::install();
    ctx.message().add_error("caller-error");
    let mut note = NotificationMessage::new();
    note.topic(&topic)
        .user_id(&user)
        .title(&title)
        .link("/apps/System")
        .persist(true)
        .send()
        .unwrap();
    assert_eq!(
        ctx.message().errors(),
        ["caller-error"],
        "the caller's errors survive independent mail delivery"
    );
    let sent = sink.sent();
    assert_eq!(sent.len(), 1);
    let mail = &sent[0];
    assert_eq!(mail.subject, title);
    assert_eq!(mail.to, ["bob@example.com"]);
    assert!(mail.body.contains(&format!("<h4>{title}</h4>")), "{}", mail.body);
    assert!(mail.body.contains("Mail Out Notification (info)"), "{}", mail.body);
    assert!(mail.body_text.contains(&title), "{}", mail.body_text);
    assert!(mail.body_text.contains("/apps/System"), "{}", mail.body_text);
    assert!(mail.mime.contains("multipart/alternative"), "{}", mail.mime);

    let email_message_id = note
        .email_message_id_by_user_id()
        .get(&user)
        .cloned()
        .expect("email message id");
    let notification_message_id = note.notification_message_id().unwrap().to_string();
    let row = facade
        .find(MESSAGE_USER)
        .unwrap()
        .eq("notificationMessageId", Value::string(&notification_message_id))
        .eq("userId", Value::string(&user))
        .one()
        .unwrap()
        .expect("NotificationMessageUser");
    assert_eq!(text(&row, "emailMessageId"), email_message_id);
    assert!(row.get("sentDate").is_some_and(|value| !value.is_null()));

    // A draft id survives a skipped SMTP send, but is not evidence of delivery.
    server.set("smtpHost", Value::string(""));
    server.update(&facade).unwrap();
    let mut skipped = NotificationMessage::new();
    skipped
        .topic(&topic)
        .user_id(&user)
        .title("SMTP disabled")
        .persist(true)
        .send()
        .unwrap();
    assert!(!skipped.email_message_id_by_user_id().get(&user).unwrap().is_empty());
    let row = facade
        .find(MESSAGE_USER)
        .unwrap()
        .eq(
            "notificationMessageId",
            Value::string(skipped.notification_message_id().unwrap()),
        )
        .eq("userId", Value::string(&user))
        .one()
        .unwrap()
        .unwrap();
    assert!(!text(&row, "emailMessageId").is_empty());
    assert!(row.get("sentDate").is_none_or(Value::is_null));
    assert_eq!(sink.sent().len(), 1);
}

/// A notice that could not be mailed is in the mail queue also when its topic stores no mail: whose it is and why, without
/// its words, which may hold a code or a link. One that went is not stored, nor one of an instance with no mail server.
#[test]
fn a_notice_that_could_not_be_mailed_is_kept_without_its_words() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    let _authz = ctx.disable_authz();
    let (mut server, topic) = mail_topic(&facade);
    let user = unique("erin");
    account(&facade, &user, "erin@example.com");
    let notify = || {
        let mut note = NotificationMessage::new();
        note.topic(&topic)
            .user_id(&user)
            .title("Your code is 481516")
            .persist(true)
            .email_message_save(false)
            .send()
            .unwrap();
        // the daily digest takes only a notice whose row names no mail
        let on_its_row = facade
            .find(MESSAGE_USER)
            .unwrap()
            .eq(
                "notificationMessageId",
                Value::string(note.notification_message_id().unwrap()),
            )
            .one()
            .unwrap()
            .unwrap();
        assert_eq!(text(&on_its_row, "emailMessageId"), "");
        assert!(note.email_message_id_by_user_id().is_empty());
    };
    let stored = || {
        let found = facade.find("moqui.basic.email.EmailMessage").unwrap();
        found.eq("toUserId", Value::string(&user)).list().unwrap()
    };
    {
        let sink = crate::SinkGuard::install();
        notify();
        assert_eq!((stored().len(), sink.sent().len()), (0, 1), "sent, and not stored");
    }
    // nothing listens there any more
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    server.set("smtpHost", Value::string("127.0.0.1"));
    server.set("smtpPort", Value::string(port.to_string()));
    server.update(&facade).unwrap();
    notify();
    let kept = stored();
    let row = kept.iter().next().expect("the failed mail is kept");
    assert_eq!(
        [
            "statusId",
            "sendOutcome",
            "toAddresses",
            "toUserId",
            "emailServerId",
            "emailTemplateId"
        ]
        .map(|name| text(row, name)),
        [
            "ES_READY",
            "retryable",
            "erin@example.com",
            &user,
            "NOTE_SMTP",
            "NOTE_MAIL"
        ]
    );
    assert!(!text(row, "sendError").is_empty());
    for name in ["subject", "body", "bodyText"] {
        assert_eq!(text(row, name), "", "{name}");
    }
    // no mail server set up is no failure
    server.set("smtpHost", Value::string(""));
    server.update(&facade).unwrap();
    notify();
    assert_eq!(stored().len(), 1);
}

/// The daily digest: one email per user of the unviewed notifications on the topics they get as a digest (the topic's
/// default or their own choice), not those a topic emailed at once or an earlier digest carried; each row is marked.
#[test]
fn the_daily_digest_sends_each_user_one_email_of_their_digest_topics() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    {
        let _authz = ctx.disable_authz();
        row(
            &facade,
            "moqui.basic.email.EmailServer",
            &[("emailServerId", "DIGEST_SMTP"), ("smtpHost", "smtp.example.com")],
        );
        row(
            &facade,
            "moqui.basic.email.EmailTemplate",
            &[
                ("emailTemplateId", "TEST_DIGEST"),
                ("emailServerId", "DIGEST_SMTP"),
                (
                    "bodyScreenLocation",
                    "component://framework/screen/NotificationDigestEmail.xml",
                ),
                ("webappName", "webroot"),
                ("fromAddress", "notify@example.com"),
                ("subject", "Your notifications (${notificationCount})"),
            ],
        );
        account(&facade, "carol", "carol@example.com");
        account(&facade, "dave", "dave@example.com");
        account(&facade, "erin", "");
        let topic = |name: &str, fields: &[(&str, &str)]| {
            let mut all = vec![("topic", name), ("description", name)];
            all.extend_from_slice(fields);
            row(&facade, "moqui.security.user.NotificationTopic", &all);
        };
        topic("Daily", &[("digestDefault", "Y"), ("description", "Daily feed")]);
        topic("Chosen", &[("description", "Chosen feed")]);
        topic(
            "Mentions",
            &[("emailNotifications", "Y"), ("emailTemplateId", "TEST_DIGEST")],
        );
        let choice = |topic: &str, user: &str, fields: &[(&str, &str)]| {
            let mut all = vec![("topic", topic), ("userId", user)];
            all.extend_from_slice(fields);
            row(&facade, "moqui.security.user.NotificationTopicUser", &all);
        };
        choice("Chosen", "carol", &[("digest", "Y")]);
        // Dave turned the default off, and wants mentions as a digest though they are emailed at once
        choice("Daily", "dave", &[("digest", "N")]);
        choice("Mentions", "dave", &[("digest", "Y"), ("emailNotifications", "Y")]);
    }
    let daily = notify("Daily", "carol", "Daily one", |note| {
        note.link("/qapps/Hub/Tasks").app_name("Warehouse");
    });
    let daily_later = notify("Daily", "carol", "Daily later", |note| {
        note.app_name("Warehouse");
    });
    let chosen = notify("Chosen", "carol", "Chosen one", |note| {
        note.app_name("Purchasing");
    });
    let viewed_one = notify("Daily", "carol", "Seen already", |_| {});
    {
        let _authz = ctx.disable_authz();
        moqui_core::notify::mark_viewed(&viewed_one, "carol").unwrap();
    }
    notify("Chosen", "dave", "Not Dave's choice", |_| {});
    notify("Daily", "dave", "Dave said no", |_| {});
    notify("Daily", "erin", "No address", |_| {});
    let sink = crate::SinkGuard::install();
    notify("Mentions", "dave", "Mentioned at once", |_| {});
    assert_eq!(sink.sent().len(), 1, "the mention went out at once");

    let out = call(
        "send#NotificationDigests",
        &[
            ("emailTemplateId", Value::string("TEST_DIGEST")),
            ("ignoreHour", Value::Bool(true)),
        ],
    );
    assert_eq!(errors(), "");
    assert_eq!(count(&out, "userCount"), 1, "{out:?}");
    assert_eq!(count(&out, "notificationCount"), 3);
    let sent = sink.sent();
    assert_eq!(sent.len(), 2, "one digest");
    let digest = &sent[1];
    assert_eq!(digest.to, ["carol@example.com"]);
    assert_eq!(digest.subject, "Your notifications (3)");
    for text in ["Daily one", "Daily later", "Chosen one", "/qapps/Hub/Tasks"] {
        assert!(digest.body_text.contains(text), "{text} in {}", digest.body_text);
    }
    assert!(!digest.body_text.contains("Seen already"), "{}", digest.body_text);
    // grouped by app, then topic; first seen (oldest) first, so the later daily title follows the first
    let warehouse = digest.body.find("<h3>Warehouse</h3>").expect(&digest.body);
    let purchasing = digest.body.find("<h3>Purchasing</h3>").expect(&digest.body);
    assert!(warehouse < purchasing, "{}", digest.body);
    assert!(digest.body.contains("<h4>Daily feed</h4>"), "{}", digest.body);
    assert!(digest.body.contains("<h4>Chosen feed</h4>"), "{}", digest.body);
    let first = digest.body.find("Daily one").expect(&digest.body);
    let later = digest.body.find("Daily later").expect(&digest.body);
    assert!(first < later, "{}", digest.body);
    assert!(digest.body_text.contains("Warehouse\n"), "{}", digest.body_text);
    assert!(digest.body_text.contains("  Daily feed"), "{}", digest.body_text);
    assert!(digest.body_text.contains("  Chosen feed"), "{}", digest.body_text);
    // the dates are in the user's time zone
    let chicago = jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::get("America/Chicago").unwrap())
        .strftime("%Y-%m-%d")
        .to_string();
    assert!(digest.body_text.contains(&chicago), "{chicago} in {}", digest.body_text);
    {
        let _authz = ctx.disable_authz();
        for id in [&daily, &daily_later, &chosen] {
            let row = facade
                .find("moqui.security.user.NotificationMessageUser")
                .unwrap()
                .eq("notificationMessageId", Value::string(id))
                .eq("userId", Value::string("carol"))
                .one()
                .unwrap()
                .unwrap();
            assert!(row.get("digestDate").is_some_and(|value| !value.is_null()));
        }
    }
    // a notification goes in one digest
    let again = call(
        "send#NotificationDigests",
        &[
            ("emailTemplateId", Value::string("TEST_DIGEST")),
            ("ignoreHour", Value::Bool(true)),
        ],
    );
    assert_eq!(count(&again, "userCount"), 0);
    assert_eq!(sink.sent().len(), 2);
}

/// The digest goes by what became of each notice's own email, whosever template it went by and whether it is stored: one that
/// failed is in it, one that went or may have gone is not, and one still being sent waits for the next digest.
#[test]
fn the_daily_digest_takes_a_notice_whose_email_failed_and_none_that_went() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    let sink = crate::SinkGuard::install();
    {
        let _authz = ctx.disable_authz();
        row(
            &facade,
            "moqui.basic.email.EmailServer",
            &[("emailServerId", "DIGEST_SMTP"), ("smtpHost", "smtp.example.com")],
        );
        let body = "component://framework/screen/NotificationDigestEmail.xml";
        for (id, from) in [("GOES", "notify@example.com"), ("FAILS", "")] {
            row(
                &facade,
                "moqui.basic.email.EmailTemplate",
                &[
                    ("emailTemplateId", id),
                    ("emailServerId", "DIGEST_SMTP"),
                    ("bodyScreenLocation", body),
                    ("webappName", "webroot"),
                    ("fromAddress", from),
                    ("subject", "Notice"),
                ],
            );
        }
        account(&facade, "carol", "carol@example.com");
        let by_email = [("digestDefault", "Y"), ("emailNotifications", "Y")];
        topic_row(
            &facade,
            "OwnGoes",
            &[by_email.as_slice(), &[("emailTemplateId", "GOES")]].concat(),
        );
        topic_row(
            &facade,
            "OwnFails",
            &[by_email.as_slice(), &[("emailTemplateId", "FAILS")]].concat(),
        );
        topic_row(&facade, "Callers", &by_email);
        topic_row(
            &facade,
            "DigestOnly",
            &[("digestDefault", "Y"), ("emailTemplateId", "GOES")],
        );
    }
    notify("OwnFails", "carol", "Own failed", |_| {});
    notify("OwnGoes", "carol", "Own went", |_| {});
    notify("Callers", "carol", "Callers failed", |note| {
        note.email_template_id("FAILS");
    });
    notify("Callers", "carol", "Callers went", |note| {
        note.email_template_id("GOES");
    });
    let resent = notify("Callers", "carol", "Stored and sent again", |note| {
        note.email_template_id("FAILS").email_message_save(true);
    });
    notify("DigestOnly", "carol", "Digest only", |_| {});
    let uncertain = notify("DigestOnly", "carol", "May have gone", |_| {});
    let under_way = notify("DigestOnly", "carol", "Under way", |_| {});
    assert_eq!(sink.sent().len(), 2, "the two that went");
    let set = |id: &str, fields: &[(&str, Value)]| {
        let _authz = ctx.disable_authz();
        let of_user = facade
            .find(MESSAGE_USER)
            .unwrap()
            .eq("notificationMessageId", Value::string(id));
        let fields = fields.iter().map(|(name, value)| ((*name).to_string(), value.clone()));
        assert_eq!(of_user.update_all(fields).unwrap(), 1);
    };
    {
        let _authz = ctx.disable_authz();
        row(
            &facade,
            "moqui.basic.email.EmailMessage",
            &[("emailMessageId", "RESENT"), ("statusId", "ES_SENT")],
        );
    }
    set(&resent, &[("emailMessageId", Value::string("RESENT"))]);
    set(&uncertain, &[("emailOutcome", Value::string("uncertain"))]);
    set(&under_way, &[("emailOutcome", Value::string("sending"))]);
    let digest = || {
        let before = sink.sent().len();
        call(
            "send#NotificationDigests",
            &[
                ("emailTemplateId", Value::string("GOES")),
                ("ignoreHour", Value::Bool(true)),
            ],
        );
        assert_eq!(errors(), "");
        let sent = sink.sent();
        let titles = [
            "Own failed",
            "Own went",
            "Callers failed",
            "Callers went",
            "Stored and sent again",
            "Digest only",
            "May have gone",
            "Under way",
        ];
        let digests = sent[before..].iter().map(|mail| {
            let held = titles.iter().filter(|title| mail.body_text.contains(**title));
            held.copied().collect::<Vec<_>>()
        });
        digests.collect::<Vec<_>>()
    };
    assert_eq!(digest(), [["Own failed", "Callers failed", "Digest only"]]);
    // later its send has ended, or stopped with its server
    sent_hours_ago(&facade, &under_way, 20);
    assert_eq!(digest(), [["Under way"]]);
    assert!(digest().is_empty());
}

/// A mail server, a template `DIGEST` that goes by it, and a topic `Daily` that is in everybody's digest and has been for
/// long.
fn digest_bed(facade: &EntityFacade) -> EntityValue {
    let _authz = ExecutionContext::with_current(|ec| ec.disable_authz());
    row(
        facade,
        "moqui.basic.email.EmailServer",
        &[
            ("emailServerId", "DIGEST_SMTP"),
            ("smtpHost", "127.0.0.1"),
            ("smtpPort", "1"),
            ("smtpStartTls", "N"),
            ("smtpSsl", "N"),
        ],
    );
    row(
        facade,
        "moqui.basic.email.EmailTemplate",
        &[
            ("emailTemplateId", "DIGEST"),
            ("emailServerId", "DIGEST_SMTP"),
            (
                "bodyScreenLocation",
                "component://framework/screen/NotificationDigestEmail.xml",
            ),
            ("webappName", "webroot"),
            ("fromAddress", "notify@example.com"),
            ("subject", "Digest"),
        ],
    );
    topic_row(facade, "Daily", &[("digestDefault", "Y")]);
    changed_days_ago(facade, "moqui.security.user.NotificationTopic", "Daily", 30);
    let server = facade.find("moqui.basic.email.EmailServer").unwrap();
    server
        .eq("emailServerId", Value::string("DIGEST_SMTP"))
        .one()
        .unwrap()
        .unwrap()
}

fn hours_ago(hours: i64) -> Value {
    // and some seconds, as a job's run starts a little later than the last
    Value::Timestamp(jiff::Timestamp::now() - jiff::SignedDuration::from_secs(hours * 3600 + 20))
}

fn sent_hours_ago(facade: &EntityFacade, notification_message_id: &str, hours: i64) {
    let _authz = ExecutionContext::with_current(|ec| ec.disable_authz());
    let message = facade.find("moqui.security.user.NotificationMessage").unwrap();
    let changed = message
        .eq("notificationMessageId", Value::string(notification_message_id))
        .update_all([("sentDate".to_string(), hours_ago(hours))]);
    assert_eq!(changed.unwrap(), 1);
}

/// As if the row of `topic` was last changed so many days ago: made again, as an update stamps the row itself.
fn changed_days_ago(facade: &EntityFacade, entity: &str, topic: &str, days: i64) {
    let _authz = ExecutionContext::with_current(|ec| ec.disable_authz());
    let of_topic = facade.find(entity).unwrap().eq("topic", Value::string(topic));
    let mut row = of_topic.one().unwrap().unwrap();
    row.delete(facade).unwrap();
    row.set("lastUpdatedStamp", hours_ago(days * 24));
    row.create(facade).unwrap();
}

/// Send the digests by `DIGEST`, whatever the hour, and return the number of users who got one.
fn send_digests() -> i64 {
    let out = call(
        "send#NotificationDigests",
        &[
            ("emailTemplateId", Value::string("DIGEST")),
            ("ignoreHour", Value::Bool(true)),
        ],
    );
    assert_eq!(errors(), "");
    count(&out, "userCount")
}

/// Whether the notice was in a digest, by its user's row, and the number of stored mails.
fn digested(facade: &EntityFacade, notification_message_id: &str) -> (bool, i64) {
    let _authz = ExecutionContext::with_current(|ec| ec.disable_authz());
    let row = facade
        .find(MESSAGE_USER)
        .unwrap()
        .eq("notificationMessageId", Value::string(notification_message_id))
        .one();
    let marked = row
        .unwrap()
        .unwrap()
        .get("digestDate")
        .is_some_and(|value| !value.is_null());
    let mails = facade.find("moqui.basic.email.EmailMessage").unwrap().count().unwrap();
    (marked, mails)
}

/// A digest that was not mailed, its server not reached or with no host, leaves its notices to the next one, which has them
/// once, and no mail that the queue could send as well. One user's that cannot be sent keeps nobody else's back.
#[test]
fn a_digest_that_was_not_mailed_leaves_its_notices_to_the_next_one() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    let mut server = digest_bed(&facade);
    {
        let _authz = ctx.disable_authz();
        account(&facade, "alice", "no address");
        account(&facade, "carol", "carol@example.com");
    }
    let alices = notify("Daily", "alice", "Alice one", |_| {});
    let carols = notify("Daily", "carol", "Carol one", |_| {});
    assert_eq!(send_digests(), 0, "the server is not reached");
    assert_eq!(digested(&facade, &carols), (false, 0));
    {
        let _authz = ctx.disable_authz();
        server.set("smtpHost", Value::Null);
        server.update(&facade).unwrap();
    }
    assert_eq!(send_digests(), 0, "the server has no host");
    assert_eq!(digested(&facade, &carols), (false, 0));
    {
        let _authz = ctx.disable_authz();
        server.set("smtpHost", Value::string("smtp.example.com"));
        server.update(&facade).unwrap();
    }
    let sink = crate::SinkGuard::install();
    assert_eq!(send_digests(), 1);
    assert_eq!(digested(&facade, &carols), (true, 1));
    assert_eq!(digested(&facade, &alices), (false, 1));
    assert_eq!(send_digests(), 0);
    let sent = sink.sent();
    assert_eq!(sent.len(), 1, "once");
    assert!(sent[0].body_text.contains("Carol one"), "{}", sent[0].body_text);
}

/// A digest whose session is lost once it was handed over may have gone: its notices are in no other, it is not counted, and
/// its mail is in the queue.
#[test]
fn a_digest_that_may_have_gone_is_not_sent_again() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    let mut server = digest_bed(&facade);
    {
        let _authz = ctx.disable_authz();
        account(&facade, "carol", "carol@example.com");
        server.set("smtpPort", Value::string(lost_after_data().to_string()));
        server.update(&facade).unwrap();
    }
    let id = notify("Daily", "carol", "Carol one", |_| {});
    assert_eq!(send_digests(), 0);
    assert_eq!(digested(&facade, &id), (true, 1));
    let sink = crate::SinkGuard::install();
    assert_eq!(send_digests(), 0);
    assert!(sink.sent().is_empty());
}

/// A digest has what the ones before it missed, for three days: a run a little later than a day after the last, a server that
/// was down in the hour. One who just turned the digest on gets no more than the last day's.
#[test]
fn a_digest_has_what_was_missed_for_three_days_and_nothing_from_long_before_it_was_wanted() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    let _server = digest_bed(&facade);
    {
        let _authz = ctx.disable_authz();
        account(&facade, "carol", "carol@example.com");
        account(&facade, "dave", "dave@example.com");
        topic_row(&facade, "Chosen", &[]);
        let choice = [("topic", "Chosen"), ("userId", "dave"), ("digest", "Y")];
        row(&facade, "moqui.security.user.NotificationTopicUser", &choice);
    }
    let sent = |topic: &str, user: &str, hours: i64| {
        let id = notify(topic, user, &format!("{topic} of {hours} hours"), |_| {});
        sent_hours_ago(&facade, &id, hours);
        id
    };
    for hours in [1, 24, 50, 73] {
        sent("Daily", "carol", hours);
    }
    let read = sent("Daily", "carol", 30);
    {
        let _authz = ctx.disable_authz();
        moqui_core::notify::mark_viewed(&read, "carol").unwrap();
    }
    for hours in [1, 30] {
        sent("Chosen", "dave", hours);
    }
    let sink = crate::SinkGuard::install();
    let held = |from: usize| {
        let mails = sink.sent();
        let held = mails[from..].iter().map(|mail| {
            let hours = [1, 24, 30, 50, 73].into_iter();
            hours
                .filter(|hours| mail.body_text.contains(&format!(" of {hours} hours")))
                .collect::<Vec<_>>()
        });
        held.collect::<Vec<_>>()
    };
    assert_eq!(send_digests(), 2);
    assert_eq!(held(0), [vec![1, 24, 50], vec![1]]);
    // wanted for some days, the older one is among those a digest missed
    changed_days_ago(&facade, "moqui.security.user.NotificationTopicUser", "Chosen", 2);
    assert_eq!(send_digests(), 1);
    assert_eq!(held(2), [[30]]);
    assert_eq!(send_digests(), 0);
}

/// A notice's email whose session is lost once the mail was handed over may have gone: its row says so.
#[test]
fn a_notice_whose_email_may_have_gone_says_so_on_its_users_row() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    let _authz = ctx.disable_authz();
    let (mut server, topic) = mail_topic(&facade);
    let user = unique("frank");
    account(&facade, &user, "frank@example.com");
    server.set("smtpHost", Value::string("127.0.0.1"));
    server.set("smtpStartTls", Value::string("N"));
    server.set("smtpSsl", Value::string("N"));
    server.set("smtpPort", Value::string(lost_after_data().to_string()));
    server.update(&facade).unwrap();
    let outcome = || {
        let id = notify(&topic, &user, "Your code is 481516", |note| {
            note.email_message_save(false);
        });
        let row = facade
            .find(MESSAGE_USER)
            .unwrap()
            .eq("notificationMessageId", Value::string(id))
            .one();
        let row = row.unwrap().unwrap();
        (text(&row, "emailOutcome"), text(&row, "emailMessageId"))
    };
    assert_eq!(outcome(), ("uncertain".to_string(), String::new()));
    let _sink = crate::SinkGuard::install();
    assert_eq!(outcome(), ("sent".to_string(), String::new()));
}

/// The port of a mail server that takes one mail and closes the connection in place of its answer to it.
fn lost_after_data() -> u16 {
    use std::io::{BufRead as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut lines = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
        stream.write_all(b"220 test\r\n").unwrap();
        while let Some(Ok(line)) = lines.next() {
            let answer: &[u8] = match line.get(..4).unwrap_or_default() {
                "DATA" => {
                    stream.write_all(b"354 go on\r\n").unwrap();
                    while lines.next().is_some_and(|line| line.is_ok_and(|line| line != ".")) {}
                    return;
                }
                _ => b"250 ok\r\n",
            };
            stream.write_all(answer).unwrap();
        }
    });
    port
}

/// A digest the setup cannot send (its template has no From address) is no error of the job, so it waits for the next run:
/// no message is stored for it and its notifications stay unmarked. The run after the address is set sends it.
#[test]
fn a_digest_with_no_from_address_waits_for_the_next_run() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    {
        let _authz = ctx.disable_authz();
        row(
            &facade,
            "moqui.basic.email.EmailServer",
            &[("emailServerId", "DIGEST_SMTP"), ("smtpHost", "smtp.example.com")],
        );
        row(
            &facade,
            "moqui.basic.email.EmailTemplate",
            &[
                ("emailTemplateId", "TEST_DIGEST"),
                ("emailServerId", "DIGEST_SMTP"),
                (
                    "bodyScreenLocation",
                    "component://framework/screen/NotificationDigestEmail.xml",
                ),
                ("webappName", "webroot"),
                ("subject", "Your notifications (${notificationCount})"),
            ],
        );
        account(&facade, "carol", "carol@example.com");
        account(&facade, "dave", "dave@example.com");
        row(
            &facade,
            "moqui.security.user.NotificationTopic",
            &[
                ("topic", "Daily"),
                ("description", "Daily feed"),
                ("digestDefault", "Y"),
            ],
        );
    }
    notify("Daily", "carol", "Carol one", |_| {});
    notify("Daily", "dave", "Dave one", |_| {});
    let sink = crate::SinkGuard::install();
    let digests = || {
        call(
            "send#NotificationDigests",
            &[
                ("emailTemplateId", Value::string("TEST_DIGEST")),
                ("ignoreHour", Value::Bool(true)),
            ],
        )
    };
    let messages = || {
        let _authz = ctx.disable_authz();
        facade.find("moqui.basic.email.EmailMessage").unwrap().count().unwrap()
    };
    let out = digests();
    assert_eq!(errors(), "");
    assert_eq!(count(&out, "userCount"), 0, "{out:?}");
    assert_eq!(messages(), 0, "{out:?}");
    assert!(sink.sent().is_empty());

    {
        let _authz = ctx.disable_authz();
        let mut template = facade
            .find("moqui.basic.email.EmailTemplate")
            .unwrap()
            .eq("emailTemplateId", Value::string("TEST_DIGEST"))
            .one()
            .unwrap()
            .unwrap();
        template.set("fromAddress", Value::string("notify@example.com"));
        template.update(&facade).unwrap();
    }
    let out = digests();
    assert_eq!(errors(), "");
    assert_eq!(count(&out, "userCount"), 2, "{out:?}");
    assert_eq!(messages(), 2);
    assert_eq!(sink.sent().len(), 2);
}

/// Each user is sent only in their hour (NOTIFICATION_DIGEST_HOUR) in their time zone. Carol's hour is now in
/// America/Chicago; Dave's is three hours off, so only Carol is sent and Dave's row stays unmarked.
#[test]
fn the_digest_sends_a_user_only_in_their_hour() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (ctx, facade) = open(ServicePools::idle());
    let _entered = ctx.enter();
    moqui_core::service::load_definitions().unwrap();
    let chicago = jiff::tz::TimeZone::get("America/Chicago").unwrap();
    let hour = i32::from(jiff::Timestamp::now().to_zoned_datetime(chicago).hour());
    let carol_hour = hour.to_string();
    let dave_hour = (hour + 3).rem_euclid(24).to_string();
    {
        let _authz = ctx.disable_authz();
        row(
            &facade,
            "moqui.basic.email.EmailServer",
            &[("emailServerId", "DIGEST_SMTP"), ("smtpHost", "smtp.example.com")],
        );
        row(
            &facade,
            "moqui.basic.email.EmailTemplate",
            &[
                ("emailTemplateId", "TEST_DIGEST"),
                ("emailServerId", "DIGEST_SMTP"),
                (
                    "bodyScreenLocation",
                    "component://framework/screen/NotificationDigestEmail.xml",
                ),
                ("webappName", "webroot"),
                ("fromAddress", "notify@example.com"),
                ("subject", "Your notifications (${notificationCount})"),
            ],
        );
        account(&facade, "carol", "carol@example.com");
        account(&facade, "dave", "dave@example.com");
        row(
            &facade,
            "moqui.security.user.NotificationTopic",
            &[
                ("topic", "Daily"),
                ("description", "Daily feed"),
                ("digestDefault", "Y"),
            ],
        );
        let pref = |user: &str, value: &str| {
            row(
                &facade,
                "moqui.security.UserPreference",
                &[
                    ("userId", user),
                    ("preferenceKey", "NOTIFICATION_DIGEST_HOUR"),
                    ("preferenceValue", value),
                ],
            );
        };
        pref("carol", &carol_hour);
        pref("dave", &dave_hour);
    }
    let carol_id = notify("Daily", "carol", "Carol now", |note| {
        note.app_name("Warehouse");
    });
    let dave_id = notify("Daily", "dave", "Dave later", |_| {});
    let sink = crate::SinkGuard::install();
    let out = call(
        "send#NotificationDigests",
        &[("emailTemplateId", Value::string("TEST_DIGEST"))],
    );
    assert_eq!(errors(), "");
    assert_eq!(count(&out, "userCount"), 1, "{out:?}");
    let sent = sink.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].to, ["carol@example.com"]);
    assert!(sent[0].body_text.contains("Carol now"), "{}", sent[0].body_text);
    assert!(!sent[0].body_text.contains("Dave later"), "{}", sent[0].body_text);
    {
        let _authz = ctx.disable_authz();
        let marked = |id: &str, user: &str| {
            facade
                .find("moqui.security.user.NotificationMessageUser")
                .unwrap()
                .eq("notificationMessageId", Value::string(id))
                .eq("userId", Value::string(user))
                .one()
                .unwrap()
                .unwrap()
                .get("digestDate")
                .is_some_and(|value| !value.is_null())
        };
        assert!(marked(&carol_id, "carol"));
        assert!(!marked(&dave_id, "dave"));
    }
}

/// Under the read fence (plans/archive/LLM-A2A-Assist.md 4.6) a send is refused before it reaches a server.
#[test]
fn a_send_is_refused_under_the_read_fence() {
    let (ctx, _facade) = open(ServicePools::inline());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    moqui_core::service::load_definitions().unwrap();
    let guard = moqui_core::entity::fence::enter("tool run_tool");
    let message = BTreeMap::from([("emailMessageId".to_string(), Value::string("NO_SUCH_MESSAGE"))]);
    let _ = moqui_core::service::sync("org.moqui.mail.EmailServices.send#EmailMessage", &message);
    let errors = errors();
    assert!(
        errors.contains(moqui_core::entity::fence::FENCE_ERROR) && errors.contains("mail (send#EmailMessage)"),
        "{errors}"
    );
    drop(guard);
}

// The second factor and the password reset through the webroot's `rest.xml` transitions, with mail from the service
// worker kept by the shared sink (moqui-core's screen/tests/authc.rs has the rest of these).

fn webroot() -> std::path::PathBuf {
    moqui_core::context::framework_dir().join("../webroot/screen/webroot.xml")
}

/// The session cookie key a request needs, for the life of a test, under the lock of the process properties.
struct Env {
    _lock: moqui_lib::sync::MutexGuard<'static, ()>,
}

impl Env {
    fn new() -> Self {
        let lock = moqui_core::user::session::cookie_property_lock();
        moqui_lib::env::set_property(
            "moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key",
            STANDARD.encode([0x09_u8; 32]),
        );
        Self { _lock: lock }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        moqui_lib::env::clear_property("moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key");
    }
}

fn request(method: &str, path: &str) -> WebRequest {
    let mut request = WebRequest::new(method, path);
    request.peer_ip = "127.0.0.1".to_string();
    request
}

/// A factory with the framework services, two service workers for the async mail, an SMTP server
/// row, and the seed email templates.
struct Flow {
    _env: Env,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
}

impl Flow {
    fn open() -> Self {
        let env = Env::new();
        let context = ExecutionContextFactory::test_context_in(
            "",
            ServicePools::bounded(2, 16),
            moqui_core::context::framework_dir(),
        );
        let facade = moqui_core::testing::open();
        context.factory().set_entity(facade.clone());
        let _entered = context.enter();
        let _authz = context.disable_authz();
        moqui_core::service::load_definitions().unwrap();
        let flow = Self {
            _env: env,
            factory: Arc::clone(context.factory()),
            facade,
        };
        flow.row(
            "moqui.basic.email.EmailServer",
            &[
                ("emailServerId", "SYSTEM"),
                ("smtpHost", "smtp.example.com"),
                ("smtpPort", "25"),
            ],
        );
        for (id, screen, subject) in [
            ("PASSWORD_RESET", "PasswordReset.xml", "Password Reset"),
            ("SINGLE_USE_CODE", "SingleUseCode.xml", "Single Use Code"),
        ] {
            let location = format!("component://framework/screen/{screen}");
            flow.row(
                "moqui.basic.email.EmailTemplate",
                &[
                    ("emailTemplateId", id),
                    ("emailServerId", "SYSTEM"),
                    ("bodyScreenLocation", &location),
                    ("webappName", "webroot"),
                    ("fromAddress", "system@example.com"),
                    ("subject", subject),
                ],
            );
        }
        flow
    }

    fn row(&self, entity: &str, fields: &[(&str, &str)]) {
        let mut value = self.facade.make_value(entity).unwrap();
        for (name, field) in fields {
            value.set(*name, Value::string(*field));
        }
        value.create(&self.facade).unwrap();
    }

    fn user(&self, username: &str, email: &str) {
        let stored = moqui_core::user::hash_password("Secret1!").unwrap();
        let mut account = self.facade.make_value("moqui.security.UserAccount").unwrap();
        account.set("userId", Value::string(username));
        account.set("username", Value::string(username));
        account.set("emailAddress", Value::string(email));
        account.set("currentPassword", Value::string(stored));
        account.set("passwordHashType", Value::string("argon2"));
        account.create(&self.facade).unwrap();
    }

    /// Run `body` in a context of this factory, with a user logged in when one is named.
    fn as_user<T>(&self, username: Option<&str>, body: impl FnOnce() -> T) -> T {
        let context = self.factory.new_context();
        let _entered = context.enter();
        if let Some(username) = username {
            moqui_core::user::internal_login_user(username).unwrap();
        }
        let out = body();
        moqui_core::user::session::reset_session();
        out
    }

    fn post(&self, path: &str, body: &str, session: &mut Session) -> WebResponse {
        let mut post = request("POST", path);
        post.set_header("content-type", "application/x-www-form-urlencoded");
        post.body = body.as_bytes().to_vec();
        post.session_cookie = session.cookie.clone();
        if let Some(token) = &session.token {
            post.set_header("x-csrf-token", token);
        }
        let response = moqui_core::screen::serve_at(&self.factory, post, &webroot().to_string_lossy());
        session.follow(&response);
        response
    }

    /// Whether any stored `EmailMessage` has `text` in its body or its plain text.
    fn stored_mail_holds(&self, text: &str) -> bool {
        let context = self.factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let rows = self
            .facade
            .find("moqui.basic.email.EmailMessage")
            .unwrap()
            .list()
            .unwrap();
        let holds = rows.iter().any(|row| {
            ["body", "bodyText"].iter().any(|name| {
                row.get(name)
                    .map(to_plain_string)
                    .is_some_and(|body| body.contains(text))
            })
        });
        holds
    }

    fn row_text(&self, entity: &str, key: &str, id: &str, field: &str) -> String {
        let context = self.factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        self.facade
            .find(entity)
            .unwrap()
            .eq(key, Value::string(id))
            .one()
            .unwrap()
            .and_then(|row| row.get(field).map(moqui_lib::object::to_plain_string))
            .unwrap_or_default()
    }
}

/// The session cookie and CSRF token a browser would carry from one response to the next.
#[derive(Default)]
struct Session {
    cookie: Option<String>,
    token: Option<String>,
}

impl Session {
    fn follow(&mut self, response: &WebResponse) {
        if let Some(set_cookie) = response.header("Set-Cookie").map(str::to_string) {
            if let Some(value) = set_cookie
                .split(';')
                .next()
                .and_then(|pair| pair.strip_prefix("moqui.session="))
            {
                self.cookie = Some(value.to_string());
            }
        }
        if let Some(token) = response.header("X-CSRF-Token").map(str::to_string) {
            self.token = Some(token);
        }
    }
}

fn json(response: &WebResponse) -> serde_json::Value {
    serde_json::from_str(&response.body_text()).unwrap_or_else(|err| panic!("{err}: {}", response.body_text()))
}

#[test]
fn rest_login_with_an_email_code_sends_it_and_verify_otp_takes_it_once() {
    let flow = Flow::open();
    flow.user("bob", "bob-otp@example.com");
    flow.row(
        "moqui.security.UserGroup",
        &[("userGroupId", "STRICT"), ("requireAuthcFactor", "Y")],
    );
    let mut member = flow.facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string("STRICT"));
    member.set("userId", Value::string("bob"));
    member.set("fromDate", moqui_core::user::stamp_value(1));
    member.create(&flow.facade).unwrap();

    let mut session = Session::default();
    let response = flow.post("/rest/login", "username=bob&password=Secret1!", &mut session);
    assert_eq!(response.status, 200, "{}", response.body_text());
    let info = json(&response);
    assert_eq!(info["secondFactorRequired"], true, "{info}");
    // No factor of his own, so the code goes to the account email.
    let sendable = &info["sendableFactors"][0];
    assert_eq!(sendable["factorId"], "UserAccountEmail", "{info}");
    assert_eq!(sendable["factorOption"], "b•••@example.com", "{info}");

    let sink = SharedSinkGuard::install();
    let response = flow.post("/rest/sendOtp", "factorId=UserAccountEmail", &mut session);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(
        json(&response)["singleUseFactorId"].is_string(),
        "{}",
        response.body_text()
    );
    assert!(!response.body_text().contains("\"code\""), "{}", response.body_text());
    let sent = sink.wait_for("bob-otp@example.com", MAIL_WAIT);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].subject, "Single Use Code");
    let code = after(&sent[0].body, "Your single use code is: ");
    assert_eq!(code.len(), 6, "{}", sent[0].body);
    drop(sink);
    // the code is mailed and not kept in an EmailMessage body (SEC-MAIL-65)
    assert!(!flow.stored_mail_holds(&code));

    let response = flow.post("/rest/verifyOtp", &format!("code={code}"), &mut session);
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert_eq!(json(&response)["loggedIn"], true);
    let response = flow.post("/rest/logout", "", &mut session);
    assert_eq!(response.body_text(), "successful");

    // The code is single use.
    let mut session = Session::default();
    flow.post("/rest/login", "username=bob&password=Secret1!", &mut session);
    let response = flow.post("/rest/verifyOtp", &format!("code={code}"), &mut session);
    assert_eq!(response.status, 403, "{}", response.body_text());
}

#[test]
fn password_reset_mails_a_reset_password_that_changes_the_password() {
    let flow = Flow::open();
    flow.user("cy", "cy-reset@example.com");
    let sink = SharedSinkGuard::install();
    let messages = flow.as_user(None, || {
        let parameters = BTreeMap::from([("username".to_string(), Value::string("cy"))]);
        moqui_core::service::sync("org.moqui.impl.UserServices.reset#Password", &parameters).unwrap();
        let unknown = BTreeMap::from([("username".to_string(), Value::string("nobody"))]);
        moqui_core::service::sync("org.moqui.impl.UserServices.reset#Password", &unknown).unwrap();
        moqui_core::context::ExecutionContext::with_current(|ec| {
            assert!(ec.message().errors().is_empty(), "{:?}", ec.message().errors());
            ec.message().messages().to_vec()
        })
        .unwrap()
    });
    // The same answer for a known and an unknown user.
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert_eq!(messages[0], messages[1]);
    let sent = sink.wait_for("cy-reset@example.com", MAIL_WAIT);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].subject, "Password Reset");
    let reset = after(&sent[0].body, "Your reset password has been set to: ");
    assert_eq!(reset.len(), 22, "{}", sent[0].body);
    drop(sink);
    // the reset password is mailed and not kept in an EmailMessage body, where it would sign in for 48 hours
    // (SEC-MAIL-65)
    assert!(!flow.stored_mail_holds(&reset));
    let stored = flow.row_text("moqui.security.UserAccount", "userId", "cy", "resetPassword");
    assert!(stored.starts_with("$argon2id$"), "{stored}");

    // The current password still logs in; the reset password does not, it only changes it.
    flow.as_user(None, || {
        moqui_core::user::login_user("cy", &reset).unwrap_err();
        moqui_core::user::login_user("cy", "Secret1!").unwrap();
        moqui_core::user::logout().unwrap();
    });
    let out = flow.as_user(None, || {
        let parameters = BTreeMap::from([
            ("username".to_string(), Value::string("cy")),
            ("oldPassword".to_string(), Value::string(&reset)),
            ("newPassword".to_string(), Value::string("Changed2!")),
            ("newPasswordVerify".to_string(), Value::string("Changed2!")),
        ]);
        let out = moqui_core::service::sync("org.moqui.impl.UserServices.update#Password", &parameters).unwrap();
        let errors = moqui_core::context::ExecutionContext::with_current(|ec| ec.message().errors().to_vec()).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        out
    });
    assert_eq!(out.get("updateSuccessful"), Some(&Value::Bool(true)), "{out:?}");
    assert_eq!(
        flow.row_text("moqui.security.UserAccount", "userId", "cy", "resetPassword"),
        ""
    );
    flow.as_user(None, || {
        moqui_core::user::login_user("cy", "Secret1!").unwrap_err();
        moqui_core::user::login_user("cy", "Changed2!").unwrap();
        assert_eq!(moqui_core::user::current_username().unwrap().as_deref(), Some("cy"));
    });
    // The old password went into the history.
    assert!(!flow
        .row_text("moqui.security.UserPasswordHistory", "userId", "cy", "password")
        .is_empty());
}

/// The text after `marker` in a mail body, up to the next tag or space.
fn after(body: &str, marker: &str) -> String {
    let start = body.find(marker).unwrap_or_else(|| panic!("no {marker:?} in {body}")) + marker.len();
    body[start..]
        .chars()
        .take_while(|ch| !ch.is_whitespace() && *ch != '<')
        .collect()
}
