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

//! The malware scan of the mail that comes in: a file it refuses is a note in the message, which is kept, on every way in;
//! while the scanner does not answer no message is taken, and none is lost.

use base64::Engine as _;
use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::resource::malware::stand_in::{eicar, StandIn, FOUND};

use super::super::delivery::{deliver, Envelope, Options, Outcome, Recipients};
use super::super::fake_servers::{FakeImap, FakePop};
use super::super::sync_tests::{
    alice, by_message_id, field, imap_account, install, mail, ok, one, out_number, out_text, pop_log_has, rows,
    setup_with, sync, text, update,
};
use super::*;

const PDF: &[u8] = b"%PDF-1.4\n";

fn conf(scanner: &StandIn) -> String {
    format!(
        r#"<moqui-conf><resource-facade><malware-scan address="{}"/></resource-facade></moqui-conf>"#,
        scanner.address()
    )
}

/// With a scanner that is never done with a file and answers a ping.
fn slow() -> (StandIn, String) {
    let scanner = StandIn::start().unwrap();
    scanner.slow(std::time::Duration::from_secs(3600));
    let conf = conf(&scanner).replace("<malware-scan ", "<malware-scan timeout-seconds=\"1\" ");
    (scanner, conf)
}

fn plain(message_id: &str) -> String {
    mail(message_id, "x@example.com", "alice@example.com", "Plain", "", "1")
}

/// One session of the account's sync, whatever it says.
fn session(account: &str) {
    let _ = super::super::sync_tests::call("sync#EmailAccount", &[("emailAccountId", text(account))]);
    ExecutionContext::with_current(|ec| ec.message().clear());
}

/// The account by which alice reads a POP3 mailbox at `port`, and its server, which is set to delete what is read.
fn pop_account(facade: &EntityFacade, port: u16) -> (String, String) {
    let account = out_text(
        &ok(
            "create#EmailAccount",
            &[
                ("emailAddress", text("alice@example.com")),
                ("storeHost", text("127.0.0.1")),
                ("storePort", text(&port.to_string())),
                ("storeProtocol", text("pop3")),
                ("mailUsername", text("alice")),
                ("mailPassword", text("pop-password")),
            ],
        ),
        "emailAccountId",
    );
    let server = field(
        &one(facade, super::super::sync::ACCOUNT, "emailAccountId", &account),
        "emailServerId",
    );
    update(
        facade,
        "moqui.basic.email.EmailServer",
        ("emailServerId", &server),
        &[("storeDelete", text("Y"))],
    );
    (account, server)
}

/// A message to alice with a text and, for each of `files`, an attachment.
fn with_files(message_id: &str, files: &[(&str, &[u8])]) -> String {
    let mut raw = format!(
        "Message-ID: {message_id}\r\nFrom: Dan <dan@example.org>\r\nTo: alice@example.com\r\nSubject: Files\r\n\
         Date: Mon, 19 Oct 2026 11:00:00 +0000\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"mix\"\r\n\r\n--mix\r\nContent-Type: text/plain\r\n\r\nSee the files.\r\n"
    );
    for (name, content) in files {
        let content = base64::engine::general_purpose::STANDARD.encode(content);
        raw.push_str(&format!(
            "--mix\r\nContent-Type: application/octet-stream; name=\"{name}\"\r\n\
             Content-Disposition: attachment; filename=\"{name}\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{content}\r\n"
        ));
    }
    raw + "--mix--\r\n"
}

/// The files a stored message has, by name, each with its content.
fn files_of(facade: &EntityFacade, account: &str, message_id: &str) -> Vec<(String, String)> {
    let row = by_message_id(facade, account, message_id).unwrap_or_else(|| panic!("{message_id} is stored"));
    let id = field(&row, "emailMessageId");
    let mut files: Vec<(String, String)> = rows(
        facade,
        "moqui.basic.email.EmailMessageAttachment",
        &[("emailMessageId", &id)],
    )
    .iter()
    .map(|file| {
        let location = field(file, "attachmentLocation");
        let bytes = ExecutionContext::with_current(|ec| ec.factory().resource().location_bytes(&location))
            .unwrap()
            .unwrap()
            .unwrap_or_default();
        (field(file, "fileName"), String::from_utf8_lossy(&bytes).into_owned())
    })
    .collect();
    files.sort();
    files
}

/// The bad file of [`with_files`]'s message is a note, and the good one is as it was sent.
fn assert_kept_with_a_note(facade: &EntityFacade, account: &str, message_id: &str) {
    let files = files_of(facade, account, message_id);
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["good.pdf", "tool \u{e9}.exe.txt"]);
    assert_eq!(files[0].1.as_bytes(), PDF);
    assert!(files[1].1.contains("check for malware found something"), "{files:?}");
    assert!(
        !files[1].1.contains(FOUND),
        "the sender's file is not described: {files:?}"
    );
    let row = by_message_id(facade, account, message_id).unwrap();
    assert!(field(&row, "bodyText").contains("See the files."));
}

fn bad_and_good(message_id: &str) -> String {
    with_files(
        message_id,
        &[("tool \u{e9}.exe", eicar().as_bytes()), ("good.pdf", PDF)],
    )
}

/// SMTP: the message is stored with the note, and the finding names its sender; while the scanner does not
/// answer the delivery fails, so the sending server keeps the message.
#[test]
fn a_delivered_message_keeps_a_note_in_place_of_a_refused_file() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let scanner = StandIn::start().unwrap();
    let (ctx, facade) = setup_with(&conf(&scanner));
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let account = out_text(
        &ok(
            "create#EmailAccount",
            &[
                ("accountKindEnumId", text("EakHosted")),
                ("emailAddress", text("alice@example.com")),
            ],
        ),
        "emailAccountId",
    );
    let receive = |message_id: &str| {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let to = Recipients {
            email_account_id: account.clone(),
            addresses: vec!["alice@example.com".to_string()],
            ..Recipients::default()
        };
        let envelope = Envelope {
            mail_from: "dan@example.org".to_string(),
            ..Envelope::default()
        };
        let raw = bad_and_good(message_id);
        let mut report = deliver(&facade, raw.as_bytes(), &envelope, &[to], &Options::default()).unwrap();
        report.deliveries.remove(0).result
    };
    scanner.stop(true);
    let refused = receive("<one@example.org>");
    assert!(refused.is_err(), "{refused:?}");
    assert!(by_message_id(&facade, &account, "<one@example.org>").is_none());

    scanner.stop(false);
    let stored = receive("<one@example.org>");
    assert!(matches!(stored, Ok(Outcome::Stored { .. })), "{stored:?}");
    assert_kept_with_a_note(&facade, &account, "<one@example.org>");
    let findings = rows(&facade, "moqui.security.MalwareFinding", &[]);
    assert_eq!(findings.len(), 1);
    assert_eq!(field(&findings[0], "foundName"), FOUND);
    assert_eq!(field(&findings[0], "fileName"), "tool \u{e9}.exe");
    // who sent it, not whose mailbox it came to
    assert_eq!(field(&findings[0], "userId"), "");
    assert_eq!(field(&findings[0], "sender"), "dan@example.org");
    assert!(field(&findings[0], "place").contains(&account));
}

/// IMAP: a session with no answer of the scanner stores nothing and counts no failure of the message; the next one reads
/// it, with the note.
#[test]
fn an_imap_sync_waits_for_the_scanner_and_keeps_the_note() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let scanner = StandIn::start().unwrap();
    let (ctx, facade) = setup_with(&conf(&scanner));
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let imap = FakeImap::start(&["UIDPLUS"]);
    imap.add("INBOX", &plain("<plain@example.com>"), &[]);
    imap.add("INBOX", &bad_and_good("<files@example.org>"), &[]);
    let account = imap_account(imap.port, "app-password");
    scanner.stop(true);
    for _ in 0..6 {
        session(&account);
    }
    assert!(by_message_id(&facade, &account, "<files@example.org>").is_none());
    scanner.stop(false);
    sync(&account);
    assert!(by_message_id(&facade, &account, "<plain@example.com>").is_some());
    assert_kept_with_a_note(&facade, &account, "<files@example.org>");
}

/// POP3, on a server set to delete: a message not scanned stays there, and is stored with the note once it is.
#[test]
fn a_pop3_message_stays_on_its_server_until_it_is_scanned() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let scanner = StandIn::start().unwrap();
    let (ctx, facade) = setup_with(&conf(&scanner));
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let pop = FakePop::start();
    pop.add("u1", &bad_and_good("<files@example.org>"));
    let (account, _) = pop_account(&facade, pop.port);
    scanner.stop(true);
    session(&account);
    assert!(!pop_log_has(&pop, "DELE 1"));
    assert_eq!(pop.uidls(), ["u1".to_string()]);
    scanner.stop(false);
    assert_eq!(out_number(&sync(&account), "newCount"), 1);
    assert_kept_with_a_note(&facade, &account, "<files@example.org>");
}

/// The files stored of the message with one that the scanner was never done with.
fn assert_stored_with_a_note_for_the_slow_file(facade: &EntityFacade, account: &str) {
    let files = files_of(facade, account, "<slow@example.org>");
    assert!(
        matches!(&files[..], [(name, note)] if name == "slow.zip.txt" && note.contains("could not be read to check it")),
        "{files:?}"
    );
}

/// IMAP: a file that the scanner is never done with, which anyone can send, holds up its own message and no other, and for
/// two sessions; in the third the message is taken with a note for the file, which is not let in.
#[test]
fn a_file_that_outlasts_the_scanner_does_not_stop_an_imap_sync() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (scanner, conf) = slow();
    let (ctx, facade) = setup_with(&conf);
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let imap = FakeImap::start(&["UIDPLUS"]);
    imap.add("INBOX", &with_files("<slow@example.org>", &[("slow.zip", b"PK")]), &[]);
    imap.add("INBOX", &plain("<plain@example.com>"), &[]);
    let account = imap_account(imap.port, "app-password");
    for count in ["1", "2"] {
        session(&account);
        assert!(by_message_id(&facade, &account, "<slow@example.org>").is_none());
        assert!(by_message_id(&facade, &account, "<plain@example.com>").is_some());
        let folders = rows(
            &facade,
            "moqui.basic.email.EmailFolder",
            &[("emailAccountId", &account)],
        );
        let counts: Vec<String> = folders.iter().map(|row| field(row, "storeFailCount")).collect();
        assert!(counts.iter().any(|kept| kept == count), "{count}: {counts:?}");
        // a session with no scanner in between counts nothing and forgets nothing
        scanner.stop(true);
        session(&account);
        scanner.stop(false);
    }
    session(&account);
    assert_stored_with_a_note_for_the_slow_file(&facade, &account);

    // a copy of it that shows up in another folder is stored so in one session
    imap.add(
        "Archive",
        &with_files("<slow@example.org>", &[("slow.zip", b"PK")]),
        &[],
    );
    session(&account);
    let copies = rows(
        &facade,
        "moqui.basic.email.EmailMessage",
        &[("messageId", "<slow@example.org>")],
    );
    assert_eq!(copies.len(), 2);
    let files = rows(&facade, "moqui.basic.email.EmailMessageAttachment", &[]);
    assert!(
        files.iter().all(|file| field(file, "fileName") == "slow.zip.txt"),
        "{files:?}"
    );
}

/// POP3, as the IMAP sync above; the count is the server's own, by message.
#[test]
fn a_file_that_outlasts_the_scanner_does_not_stop_a_pop3_sync() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (_scanner, conf) = slow();
    let (ctx, facade) = setup_with(&conf);
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let pop = FakePop::start();
    pop.add("u1", &plain("<plain@example.com>"));
    // the newest is read first
    pop.add("u2", &with_files("<slow@example.org>", &[("slow.zip", b"PK")]));
    let (account, _) = pop_account(&facade, pop.port);
    for _ in 0..2 {
        session(&account);
        assert!(by_message_id(&facade, &account, "<slow@example.org>").is_none());
        assert!(by_message_id(&facade, &account, "<plain@example.com>").is_some());
        assert_eq!(pop.uidls(), ["u2".to_string()]);
    }
    session(&account);
    assert_stored_with_a_note_for_the_slow_file(&facade, &account);
    // nobody knows whether the file is bad, so the only copy of it is not deleted; and the message is not read again
    assert_eq!(pop.uidls(), ["u2".to_string()]);
    assert_eq!(out_number(&sync(&account), "newCount"), 0);
}

/// The time of a session in the tests below, and the messages they read: [`PIECES`] files, each found bad by a scanner that
/// takes [`EACH`] over it (as clamd is with one that runs into its MaxScanTime), so together longer than the session.
const SESSION: Duration = Duration::from_secs(4);
const EACH: Duration = Duration::from_millis(400);
const PIECES: usize = 12;

fn many_slow_files(message_id: &str) -> String {
    let names: Vec<String> = (0..PIECES).map(|at| format!("piece{at:02}.zip")).collect();
    let bad = eicar();
    let files: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), bad.as_bytes())).collect();
    with_files(message_id, &files)
}

/// With a scanner that takes [`EACH`] over a file.
fn unhurried() -> (StandIn, String) {
    let (scanner, conf) = slow();
    scanner.slow(EACH);
    (scanner, conf)
}

/// One session of the account's sync with a lease of [`SESSION`], which comes to its end.
fn short_session(facade: &EntityFacade, account: &str) -> super::super::sync::SyncReport {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let options = super::super::sync::SyncOptions {
        lease_millis: Some(i64::try_from(SESSION.as_millis()).unwrap()),
        ..super::super::sync::SyncOptions::default()
    };
    let report = super::super::sync::run_sync(facade, account, &options);
    assert_eq!(report.outcome, "synced", "{}", report.message);
    report
}

/// The message [`many_slow_files`] is kept with a note for each file: those there was time for were found bad, and nobody
/// has looked at the others.
fn assert_stored_with_notes_for_all(facade: &EntityFacade, account: &str) {
    let files = files_of(facade, account, "<slow@example.org>");
    assert_eq!(files.len(), PIECES);
    assert!(files[0].1.contains("check for malware found something"), "{files:?}");
    assert!(
        files[PIECES - 1].1.contains("could not be read to check it"),
        "{files:?}"
    );
}

fn fail_counts(facade: &EntityFacade, account: &str) -> BTreeMap<String, String> {
    rows(facade, "moqui.basic.email.EmailFolder", &[("emailAccountId", account)])
        .iter()
        .map(|row| (field(row, "folderKindEnumId"), field(row, "storeFailCount")))
        .collect()
}

/// IMAP: the files of a message have a time limit together, so one with many slow files is passed over as one with a file
/// that outlasts the scanner is, before the session's lease is over, and is taken in the third session.
#[test]
fn many_slow_files_of_a_message_do_not_stop_an_imap_sync() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (_scanner, conf) = unhurried();
    let (ctx, facade) = setup_with(&conf);
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let imap = FakeImap::start(&["UIDPLUS"]);
    imap.add("INBOX", &many_slow_files("<slow@example.org>"), &[]);
    imap.add("INBOX", &plain("<plain@example.com>"), &[]);
    let account = imap_account(imap.port, "app-password");
    for count in ["1", "2"] {
        let report = short_session(&facade, &account);
        assert!(report.folder_errors[0].contains("could not be checked for malware"));
        assert_eq!((report.waiting_messages, report.skipped_messages), (1, 0));
        assert!(by_message_id(&facade, &account, "<slow@example.org>").is_none());
        assert!(by_message_id(&facade, &account, "<plain@example.com>").is_some());
        assert_eq!(fail_counts(&facade, &account)["EfkInbox"], count);
    }
    assert!(short_session(&facade, &account).folder_errors.is_empty());
    assert_stored_with_notes_for_all(&facade, &account);
}

/// IMAP: several such messages do not take a session past its end either. Once half of it went by in scans a message with a
/// file is passed over, which is no failure of that message: it is not counted, and read in the next session.
#[test]
fn many_slow_messages_do_not_stop_an_imap_sync() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (scanner, conf) = unhurried();
    let (ctx, facade) = setup_with(&conf);
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let imap = FakeImap::start(&["UIDPLUS"]);
    for at in 0..6 {
        imap.add("INBOX", &many_slow_files(&format!("<slow{at}@example.org>")), &[]);
    }
    let good = |message_id: &str| with_files(message_id, &[("good.pdf", PDF)]);
    imap.add("INBOX", &good("<good@example.org>"), &[]);
    imap.add("INBOX", &plain("<plain@example.com>"), &[]);
    imap.add("Archive", &good("<archived@example.org>"), &[]);
    let account = imap_account(imap.port, "app-password");
    let report = short_session(&facade, &account);
    assert_eq!(report.new_count, 1);
    assert_eq!((report.waiting_messages, report.skipped_messages), (8, 0));
    assert!(by_message_id(&facade, &account, "<plain@example.com>").is_some());
    let counts = fail_counts(&facade, &account);
    assert_eq!((&*counts["EfkInbox"], &*counts["EfkArchive"]), ("1", ""));

    scanner.slow(Duration::ZERO);
    assert_eq!(short_session(&facade, &account).new_count, 8);
    for message_id in ["<good@example.org>", "<archived@example.org>"] {
        let files = files_of(&facade, &account, message_id);
        assert_eq!(
            files,
            [("good.pdf".to_string(), String::from_utf8_lossy(PDF).into_owned())]
        );
    }
    assert_eq!(fail_counts(&facade, &account)["EfkInbox"], "");
}

/// POP3, as [`many_slow_files_of_a_message_do_not_stop_an_imap_sync`]: the older mail behind it is read.
#[test]
fn many_slow_files_of_a_message_do_not_stop_a_pop3_sync() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (_scanner, conf) = unhurried();
    let (ctx, facade) = setup_with(&conf);
    let _entered = ctx.enter();
    install();
    alice(&facade);
    let pop = FakePop::start();
    pop.add("u1", &plain("<plain@example.com>"));
    pop.add("u2", &many_slow_files("<slow@example.org>"));
    let (account, _) = pop_account(&facade, pop.port);
    for _ in 0..2 {
        short_session(&facade, &account);
        assert!(by_message_id(&facade, &account, "<slow@example.org>").is_none());
        assert!(by_message_id(&facade, &account, "<plain@example.com>").is_some());
    }
    assert!(short_session(&facade, &account).folder_errors.is_empty());
    assert_stored_with_notes_for_all(&facade, &account);
}

/// A mail server's own mailbox read by `poll#EmailServer`, on a server set to delete what is read.
fn poll_server(facade: &EntityFacade, port: u16) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut server = facade.make_value("moqui.basic.email.EmailServer").unwrap();
    for (name, value) in [
        ("emailServerId", "SCAN_POLL"),
        ("storeHost", "127.0.0.1"),
        ("storePort", &port.to_string()),
        ("storeProtocol", "pop3"),
        ("storeDelete", "Y"),
        ("mailUsername", "alice"),
        ("mailPassword", "pop-password"),
    ] {
        server.set(name, text(value));
    }
    server.create(facade).unwrap();
}

/// A poll, as the IMAP sync above, in a transaction of [`SESSION`].
#[test]
fn many_slow_files_of_a_message_do_not_stop_a_poll() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (_scanner, conf) = unhurried();
    let (ctx, facade) = setup_with(&conf);
    let _entered = ctx.enter();
    install();
    let pop = FakePop::start();
    pop.add("u1", &many_slow_files("<slow@example.org>"));
    pop.add("u2", &plain("<plain@example.com>"));
    poll_server(&facade, pop.port);
    let transactions = facade.transactions_for("moqui.basic.email.EmailServer").unwrap();
    for left in [&["u1"][..], &["u1"], &[]] {
        let _authz = ctx.disable_authz();
        let parameters = BTreeMap::from([("emailServerId".to_string(), text("SCAN_POLL"))]);
        let new = moqui_core::transaction::TransactionAttribute::ForceNew;
        let polled = transactions.run(new, Some(SESSION), || {
            Ok(moqui_core::service::sync(
                "org.moqui.mail.EmailServices.poll#EmailServer",
                &parameters,
            )?)
        });
        let errors = ctx.message().errors().join("; ");
        ctx.message().clear();
        assert_eq!(pop.uidls(), left, "{polled:?} {errors}");
    }
}

/// A mail server's own mailbox, read by `poll#EmailServer`: the message with such a file is given to the rules, with the
/// note, in the third poll, and those after it in the first.
#[test]
fn a_file_that_outlasts_the_scanner_does_not_stop_a_poll() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let (_scanner, conf) = slow();
    let (ctx, facade) = setup_with(&conf);
    let _entered = ctx.enter();
    install();
    let pop = FakePop::start();
    pop.add("u1", &with_files("<slow@example.org>", &[("slow.zip", b"PK")]));
    pop.add("u2", &plain("<plain@example.com>"));
    poll_server(&facade, pop.port);
    for left in [&["u1"][..], &["u1"], &[]] {
        let _authz = ctx.disable_authz();
        let parameters = BTreeMap::from([("emailServerId".to_string(), text("SCAN_POLL"))]);
        let polled = moqui_core::service::sync("org.moqui.mail.EmailServices.poll#EmailServer", &parameters);
        let errors = ctx.message().errors().join("; ");
        ctx.message().clear();
        assert_eq!(pop.uidls(), left, "{polled:?} {errors}");
        assert_eq!(
            errors.contains("could not be checked for malware"),
            !left.is_empty(),
            "{errors}"
        );
    }
}

/// A message that is one file and nothing else keeps its own fields, and one with nothing to refuse is the same text.
#[test]
fn a_message_that_is_a_file_keeps_its_header_fields() {
    let scanner = StandIn::start().unwrap();
    let (ctx, _facade) = setup_with(&conf(&scanner));
    let _entered = ctx.enter();
    let alone = |content: &str| {
        format!(
            "From: x@example.org\r\nSubject: One file\r\nContent-Type: application/zip; name=\"a.zip\"\r\n\
             Content-Disposition: attachment; filename=\"a.zip\"\r\n\r\n{content}\r\n"
        )
    };
    let bad = alone(&eicar());
    let clean = without_refused(bad.as_bytes(), "").unwrap();
    let clean = String::from_utf8(clean.into_owned()).unwrap();
    assert!(
        clean.starts_with("From: x@example.org\r\nSubject: One file\r\nContent-Type: text/plain"),
        "{clean}"
    );
    assert!(clean.contains("filename*=utf-8''a.zip.txt"), "{clean}");
    assert!(!clean.contains("EICAR"), "{clean}");
    let good = alone("PK");
    assert!(matches!(
        without_refused(good.as_bytes(), ""),
        Ok(Cow::Borrowed(raw)) if raw == good.as_bytes()
    ));
}

/// With no scanner set nothing is contacted, and a message is as it came.
#[test]
fn mail_is_not_scanned_with_no_scanner_set() {
    let scanner = StandIn::start().unwrap();
    let (ctx, _facade) = setup_with("");
    let _entered = ctx.enter();
    let raw = bad_and_good("<a@example.org>");
    assert!(matches!(without_refused(raw.as_bytes(), ""), Ok(Cow::Borrowed(_))));
    assert_eq!(scanner.connections(), 0);
}

/// `raw` as the attachment `name` of a message.
fn forwarded(name: &str, raw: &str) -> String {
    format!(
        "From: Dan <dan@example.org>\r\nTo: alice@example.com\r\nSubject: Fwd\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"{name}\"\r\n\r\n--{name}\r\nContent-Type: text/plain\r\n\r\nSee below.\r\n\
         --{name}\r\nContent-Type: message/rfc822; name=\"{name}\"\r\n\
         Content-Disposition: attachment; filename=\"{name}\"\r\n\r\n{raw}\r\n--{name}--\r\n"
    )
}

/// The files of a message attached to one are files too, as deep as [`DEPTH`]: the message with one that is refused goes
/// whole, and one that is nested deeper is refused, since nobody has looked at what is in it.
#[test]
fn the_files_of_an_attached_message_are_scanned() {
    let scanner = StandIn::start().unwrap();
    let (ctx, facade) = setup_with(&conf(&scanner));
    let _entered = ctx.enter();
    let bad = forwarded("fwd.eml", &bad_and_good("<inner@example.org>"));
    let clean = String::from_utf8(without_refused(bad.as_bytes(), "").unwrap().into_owned()).unwrap();
    assert!(clean.contains("See below.") && clean.contains("fwd.eml.txt"), "{clean}");
    assert!(!clean.contains("<inner@example.org>"), "{clean}");
    let findings = rows(&facade, "moqui.security.MalwareFinding", &[]);
    assert_eq!(findings.len(), 1);
    assert_eq!(field(&findings[0], "fileName"), "tool \u{e9}.exe");

    let nested = |deep: usize| {
        let inner = with_files("<inner@example.org>", &[("good.pdf", PDF)]);
        (0..deep).fold(inner, |raw, at| forwarded(&format!("level{at}.eml"), &raw))
    };
    let raw = nested(DEPTH);
    assert!(matches!(without_refused(raw.as_bytes(), ""), Ok(Cow::Borrowed(_))));
    let raw = nested(DEPTH + 1);
    let clean = String::from_utf8(without_refused(raw.as_bytes(), "").unwrap().into_owned()).unwrap();
    assert!(clean.contains("could not be read to check it for malware"), "{clean}");
    assert!(!clean.contains("good.pdf"), "{clean}");
}
