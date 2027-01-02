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

//! Outbound SMTP and inbound IMAP/POP3 for the email services. `mail` registers [`send_template`], [`send_message`],
//! and [`poll_server`] by those function paths.
//!
//! `send#EmailTemplate` follows `sendEmailTemplate.groovy`. A template with `bodyScreenLocation` renders
//! that screen with `makeRender()` (no socket, its own web slot, so a request in progress is not touched)
//! in `html` for the body and in `text` for the alternative part, with the service parameters, the
//! `bodyParameters` and the template values (`fromAddress`, `subject`, `webappName`, `webHostName`,
//! `emailMessageId` and the rest) in the context, and links built from the conf `webapp` named by
//! `webappName`. A `body` or `bodyText` the caller passed is used instead of that render. Screen
//! attachments render the same way. A screen attachment in `xsl-fo` renders `html-print` and attaches its PDF;
//! when PDF is not available it is skipped with a logged warning, as Java does when the PDF transform fails. A render
//! that fails stops the send with the message `Error sending email: ...`, as the Groovy outer catch did.
//!
//! One call may give its own `subject`, `fromAddress`, `fromName`, `bounceAddress` and `emailServerId` over the
//! template's ([`CallHeaders`]; mr-boss impl-marketing P6, F17): a delivery of a business sending profile goes out from
//! the profile's relay and sender with a bounce address of its own (VERP), with no template per profile. A call's
//! subject is used as it is, never expanded, so text a person wrote cannot run as an expression.

#[cfg(test)]
use std::cell::RefCell;
use std::collections::BTreeMap;
#[cfg(test)]
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::service::util::{field_text, map_text, now_stamp, param_text};

use indexmap::IndexMap;
use moqui_lib::codec::hex_encode;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};
#[cfg(test)]
use moqui_lib::sync::lock;

use moqui_core::context::{Error, ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::screen::{make_render, PdfRenderer, ScreenFacade};
use moqui_core::transaction::TransactionAttribute;

const TEMPLATE: &str = "moqui.basic.email.EmailTemplate";
pub(super) const SERVER: &str = "moqui.basic.email.EmailServer";
const MESSAGE: &str = "moqui.basic.email.EmailMessage";
const ATTACHMENT: &str = "moqui.basic.email.EmailTemplateAttachment";
const ACCOUNT: &str = "moqui.basic.email.EmailAccount";
const IDENTITY: &str = "moqui.basic.email.EmailIdentity";
const MESSAGE_ATTACHMENT: &str = "moqui.basic.email.EmailMessageAttachment";

pub(super) fn send_template(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if facade.sim_active() {
        return Ok(ids("SIM", ""));
    }
    // Everything before the transport hand-off: a refusal or a failure there sent nothing, so the answer says not-sent
    // (BOSS INS-UI-001), with the error noted by its class (a refusal, or a fault such as a store failure). Only the
    // framework's authorization refusal goes on as an error, as the service call treats it.
    let Ready {
        letter,
        server,
        email_message_id,
    } = match prepare_template(parameters, facade) {
        Ok(Ok(ready)) => ready,
        Ok(Err(mut answer)) => {
            let reason = answer.get("notSentReason").map(to_plain_string).unwrap_or_default();
            // an instance with no mail server, or one that mails only some domains, is set so: no failure
            if ![NO_HOST, NO_RECIPIENT].contains(&reason.as_str()) {
                keep_failed(facade, parameters, &mut answer, &reason, "retryable");
            }
            return Ok(answer);
        }
        Err(err) if moqui_core::context::Error::denied_of(&err).is_some() => return Err(err),
        Err(err) => {
            ExecutionContext::with_current(|ctx| ctx.message().add_caught(&err));
            let text = moqui_core::context::client_text(&err.to_string());
            let mut answer = not_sent("", format!("The email could not be made: {text}"));
            keep_failed(facade, parameters, &mut answer, &text, "retryable");
            return Ok(answer);
        }
    };
    let delivered = match &server {
        Some(server) => deliver(facade, &letter, server, &email_message_id, true),
        // no server is reached only when capturing, which keeps the letter
        None => {
            captured(&letter);
            Ok(())
        }
    };
    if let Err(err) = delivered {
        note_message(format!("Error sending email: {err}"));
        let outcome = server
            .as_ref()
            .map_or("retryable", |server| delivery_outcome(server, &err));
        record_send_failure(facade, &email_message_id, &err, outcome);
        let mut out = ids(&email_message_id, "");
        out.insert("deliveryOutcome".into(), Value::string(outcome));
        keep_failed(facade, parameters, &mut out, err.message(), outcome);
        return Ok(out);
    }
    if !email_message_id.is_empty() {
        update_sent(facade, &email_message_id, &letter.message_id)?;
    }
    Ok(ids(&email_message_id, &letter.message_id))
}

/// A template send made ready for the transport: its letter, its server (none when capturing) and its stored message.
struct Ready {
    letter: Letter,
    server: Option<EntityValue>,
    email_message_id: String,
}

/// The part of [`send_template`] before the transport hand-off: the letter, or the answer of a send refused before it
/// (`Err` of the inner result: not-sent, with its reason), or an error that stops it.
fn prepare_template(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<Result<Ready, BTreeMap<String, Value>>, LibError> {
    moqui_core::entity::fence::check_effect(moqui_core::entity::fence::Effect::Mail, "send#EmailTemplate")?;
    let template_id = param_text(parameters, "emailTemplateId");
    let Some(template) = find_one(facade, TEMPLATE, "emailTemplateId", &template_id)? else {
        return refuse_unsent(format!("No EmailTemplate record found for ID [{template_id}]"), "").map(Err);
    };
    // The script's context: the parameters, then the bodyParameters over them, then the template values.
    let _frame = moqui_core::script::ContextFrame::push();
    for (name, value) in parameters {
        put_context(name, value.clone())?;
    }
    if let Some(map) = body_parameters(parameters) {
        for (name, value) in map {
            put_context(name, value.clone())?;
        }
    }
    let mut cc = param_text(parameters, "ccAddresses");
    let mut bcc = param_text(parameters, "bccAddresses");
    cc = merge_lists(&cc, &field_text(&template, "ccAddresses"));
    bcc = merge_lists(&bcc, &field_text(&template, "bccAddresses"));
    let call = CallHeaders::of(parameters);
    let headers = call.over(expand_headers(&template, body_parameters(parameters))?);
    let server_id = call
        .email_server_id
        .clone()
        .unwrap_or_else(|| field_text(&template, "emailServerId"));
    let supplied_body = param_text(parameters, "body");
    let supplied_text = param_text(parameters, "bodyText");
    let screen = field_text(&template, "bodyScreenLocation");
    if screen.is_empty() && supplied_body.is_empty() && supplied_text.is_empty() {
        return refuse_unsent("email has no body", "").map(Err);
    }
    let server_web_base_url = find_one(facade, SERVER, "emailServerId", &server_id)?
        .map(|server| field_text(&server, "webBaseUrl"))
        .unwrap_or_default();
    let env = RenderEnv::new(&template, &server_web_base_url, parameters);
    let email_type = {
        let given = param_text(parameters, "emailTypeEnumId");
        if given.is_empty() {
            field_text(&template, "emailTypeEnumId")
        } else {
            given
        }
    };
    put_context("emailTypeEnumId", Value::string(&email_type))?;
    put_context("ccAddresses", Value::string(&cc))?;
    put_context("bccAddresses", Value::string(&bcc))?;
    put_context("fromAddress", Value::string(&headers.from_address))?;
    put_context("fromName", Value::string(&headers.from_name))?;
    put_context("subject", Value::string(&headers.subject))?;
    put_context("webappName", Value::string(&env.webapp_name))?;
    put_context("webHostName", Value::string(&env.web_host_name))?;
    let mut email_message_id = String::new();
    if create_message(parameters) {
        email_message_id = insert_draft(facade, parameters, &template, &server_id, &headers, &cc, &bcc)?;
        put_context("emailMessageId", Value::string(&email_message_id))?;
        // the tracking image's `/email/{emailViewKey}.png`: the id with a keyed MAC, so only this mail marks it viewed
        match moqui_core::web::email_view_key(&email_message_id) {
            Ok(key) => put_context("emailViewKey", Value::string(key))?,
            Err(err) => tracing::warn!("no view key for email message {email_message_id}: {err}"),
        }
    }
    let (body, body_text) = match render_bodies(&env, &screen, supplied_body, supplied_text) {
        Ok(pair) => pair,
        Err(err) => return Ok(Err(unsent_error(&err, &email_message_id, &template_id))),
    };
    if !email_message_id.is_empty() {
        update_ready(facade, &email_message_id, &body, &body_text)?;
    }
    // a captured send is captured with no server at all, as through a server with no host
    let server = find_one(facade, SERVER, "emailServerId", &server_id)?;
    if server.is_none() && !capturing() {
        return refuse_unsent(
            format!("No EmailServer record found for EmailTemplate {template_id}"),
            &email_message_id,
        )
        .map(Err);
    }
    if headers.from_address.is_empty() {
        return refuse_unsent(
            format!("From address is empty for EmailTemplate {template_id}"),
            &email_message_id,
        )
        .map(Err);
    }
    let host = server
        .as_ref()
        .map(|server| field_text(server, "smtpHost"))
        .unwrap_or_default();
    if host.is_empty() {
        // a captured send is captured whatever the server (the SYSTEM server has no host): deliver keeps it
        if !capturing() {
            tracing::warn!(
                server = %server_id,
                message = %email_message_id,
                template = %template_id,
                "SMTP Host is empty, not sending email"
            );
            return Ok(Err(not_sent(&email_message_id, NO_HOST)));
        }
    } else if let Err(text) = require_host(&host) {
        return refuse_unsent(text, &email_message_id).map(Err);
    }
    let message_id = match new_message_id(&headers.from_address) {
        Ok(message_id) => message_id,
        Err(text) => return refuse_unsent(text, &email_message_id).map(Err),
    };
    let thread = template_thread_fields(parameters);
    let mut letter = Letter {
        subject: headers.subject.clone(),
        from_address: headers.from_address.clone(),
        from_name: headers.from_name.clone(),
        to: split_addresses(&param_text(parameters, "toAddresses")),
        cc: split_addresses(&cc),
        bcc: split_addresses(&bcc),
        reply_to: thread
            .reply_to
            .clone()
            .unwrap_or_else(|| split_addresses(&field_text(&template, "replyToAddresses"))),
        bounce: call
            .bounce_address
            .clone()
            .unwrap_or_else(|| field_text(&template, "bounceAddress")),
        body,
        body_text,
        attachments: Vec::new(),
        inline: Vec::new(),
        message_id,
        in_reply_to: thread.in_reply_to.clone(),
        references: thread.references.clone(),
        date: None,
        extra_headers: template_extra_headers(parameters),
    };
    if !filter_recipients(
        &mut letter,
        &server
            .as_ref()
            .map(|server| field_text(server, "allowedToDomains"))
            .unwrap_or_default(),
        &email_message_id,
        false,
    ) {
        return Ok(Err(not_sent(&email_message_id, NO_RECIPIENT)));
    }
    letter.attachments = match collect_attachments(facade, parameters, &template_id, &env) {
        Ok(attachments) => attachments,
        Err(err) => return Ok(Err(unsent_error(&err, &email_message_id, &template_id))),
    };
    if let Some(Value::List(items)) = parameters.get("inlineAttachments") {
        for item in items {
            let Value::Map(map) = item else {
                return Ok(Err(unsent_error(
                    &Error::new("inline attachment must be an object"),
                    &email_message_id,
                    &template_id,
                )));
            };
            let content_id = map_text(map, "contentId");
            if content_id.is_empty()
                || content_id.len() > 128
                || !content_id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.@-".contains(&byte))
            {
                return Ok(Err(unsent_error(
                    &Error::new("inline attachment requires a safe Content-ID"),
                    &email_message_id,
                    &template_id,
                )));
            }
            let mut attachments = Vec::new();
            if let Err(error) = push_parameter_attachment(&mut attachments, map, &env) {
                return Ok(Err(unsent_error(&error, &email_message_id, &template_id)));
            }
            for attachment in attachments {
                letter.inline.push((content_id.clone(), attachment));
            }
        }
    }
    // a mailbox or header the message cannot carry fails its build, before any connection: refused here, not sent
    if let Err(err) = check_letter_headers(&letter) {
        return refuse_unsent(err, &email_message_id).map(Err);
    }
    Ok(Ok(Ready {
        letter,
        server,
        email_message_id,
    }))
}

/// `send#EmailMessage`: one stored message, through its `emailServerId`, else the server of its mail client account
/// (`emailAccountId`), so a template's message and a client's draft each go out the way they came. A client message
/// also brings its identity's reply-to, its `EmailMessageAttachment` files (inline ones by Content-ID) and its
/// In-Reply-To and References headers. A delivery that fails is a message, not an error, as Java's, and its text is
/// the `sendError` result, so the mail client can keep it for a retry.
///
/// A client message is the mail client's to keep: whatever stops it after the status checks (no address, no server, a
/// host not allowed, an attachment that cannot be read, the delivery) is its `sendError`, not an error that would roll
/// back the caller, and its Sent status is written in the caller's transaction, where a template's message is written
/// in a new one as Java does. With `markSent` false a client message's status is left to the caller: the mail client's
/// deliver#DraftMessage records it after the session, in a transaction of its own.
///
/// A caller with authorization on sends only a message it may send ([`may_send`], SEC-MAIL-64); any other is answered as
/// one that does not exist.
pub(super) fn send_message(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let email_message_id = param_text(parameters, "emailMessageId");
    if facade.sim_active() {
        return Ok(ids("SIM", ""));
    }
    moqui_core::entity::fence::check_effect(moqui_core::entity::fence::Effect::Mail, "send#EmailMessage")?;
    let Some(message) = find_one(facade, MESSAGE, "emailMessageId", &email_message_id)? else {
        return fail(format!("No EmailMessage record found for ID {email_message_id}"));
    };
    if !may_send(&message)? {
        return fail(format!("No EmailMessage record found for ID {email_message_id}"));
    }
    let status = field_text(&message, "statusId");
    if status == "ES_DRAFT" {
        return fail(format!("Email Message {email_message_id} is in Draft status"));
    }
    if status == "ES_CANCELLED" {
        return fail(format!("Email Message {email_message_id} is Cancelled"));
    }
    let account_id = field_text(&message, "emailAccountId");
    let client = !account_id.is_empty();
    let refuse = |text: String| -> Result<BTreeMap<String, Value>, LibError> {
        if client {
            Ok(send_failed(&email_message_id, &Error::new(text)))
        } else {
            fail(text)
        }
    };
    let body = field_text(&message, "body");
    let body_text = field_text(&message, "bodyText");
    let from_address = field_text(&message, "fromAddress");
    let to_addresses = field_text(&message, "toAddresses");
    if body.is_empty() && body_text.is_empty() {
        return refuse(format!("Email Message {email_message_id} has no body"));
    }
    if from_address.is_empty() {
        return refuse(format!("Email Message {email_message_id} has no from address"));
    }
    // a message may go to Bcc (or Cc) only: its To header is then the empty group (COM-UI-018)
    if to_addresses.is_empty()
        && field_text(&message, "ccAddresses").is_empty()
        && field_text(&message, "bccAddresses").is_empty()
    {
        return refuse(format!("Email Message {email_message_id} has no recipient"));
    }
    let mut server_id = field_text(&message, "emailServerId");
    if server_id.is_empty() {
        if let Some(account) = find_one(facade, ACCOUNT, "emailAccountId", &account_id)? {
            server_id = field_text(&account, "emailServerId");
        }
    }
    // a client message's missing server is the user's to fix, as its server with no host is; any other send is
    // captured with no server at all, as through a server with no host
    let server = find_one(facade, SERVER, "emailServerId", &server_id)?;
    if server.is_none() && (client || !capturing()) {
        return refuse(format!(
            "No Email Server record found for Email Message {email_message_id}"
        ));
    }
    let host = server
        .as_ref()
        .map(|server| field_text(server, "smtpHost"))
        .unwrap_or_default();
    if host.is_empty() {
        // a client message names its own server, so one with no host is the user's to fix; any other send is captured
        // whatever the server (the SYSTEM server has no host): deliver keeps it
        if client {
            tracing::warn!(server = %server_id, message = %email_message_id, "SMTP Host is empty, not sending email");
            return refuse(format!("Email server {server_id} has no SMTP host"));
        }
        if !capturing() {
            tracing::warn!(server = %server_id, message = %email_message_id, "SMTP Host is empty, not sending email");
            return Ok(ids(&email_message_id, ""));
        }
    } else if let Err(text) = require_host(&host) {
        return refuse(text.to_string());
    }
    let template_id = field_text(&message, "emailTemplateId");
    let template = find_one(facade, TEMPLATE, "emailTemplateId", &template_id)?;
    let (mut reply_to, bounce) = match &template {
        Some(row) => (field_text(row, "replyToAddresses"), field_text(row, "bounceAddress")),
        None => (String::new(), String::new()),
    };
    if reply_to.is_empty() {
        if let Some(identity) = find_one(
            facade,
            IDENTITY,
            "emailIdentityId",
            &field_text(&message, "emailIdentityId"),
        )? {
            reply_to = field_text(&identity, "replyToAddress");
        }
    }
    // a client message keeps the Message-ID it has (a draft appended to the server's Drafts, or one synced from there),
    // so its copy in the server's Sent is found by it and the draft's copy is the same message
    let kept_id = if client {
        field_text(&message, "messageId")
    } else {
        String::new()
    };
    let message_id = if kept_id.trim().is_empty() {
        match new_message_id(&from_address) {
            Ok(message_id) => message_id,
            Err(text) => return refuse(text.to_string()),
        }
    } else {
        kept_id.trim().to_string()
    };
    let extra_headers = if client {
        client_headers(&field_text(&message, "headersString"))
    } else {
        // a template message (a list email) sent again keeps the list headers it was made with
        stored_headers(&field_text(&message, "headersString"), &LIST_HEADERS)
    };
    let mut letter = Letter {
        subject: field_text(&message, "subject"),
        from_address,
        from_name: field_text(&message, "fromName"),
        to: split_addresses(&to_addresses),
        cc: split_addresses(&field_text(&message, "ccAddresses")),
        bcc: split_addresses(&field_text(&message, "bccAddresses")),
        reply_to: split_addresses(&reply_to),
        bounce,
        body,
        body_text,
        attachments: Vec::new(),
        inline: Vec::new(),
        message_id,
        in_reply_to: field_text(&message, "inReplyTo"),
        references: field_text(&message, "referencesHeader"),
        date: None,
        extra_headers,
    };
    if !filter_recipients(
        &mut letter,
        &server
            .as_ref()
            .map(|server| field_text(server, "allowedToDomains"))
            .unwrap_or_default(),
        &email_message_id,
        true,
    ) {
        if client {
            return refuse(format!(
                "No To address of email message {email_message_id} is in a domain email server {server_id} allows"
            ));
        }
        return Ok(ids(&email_message_id, ""));
    }
    if let Err(err) = stored_attachments(facade, &email_message_id, &mut letter) {
        return Ok(send_failed(&email_message_id, &err));
    }
    // the send begins here: what was known or concluded of the send before no longer holds for this one
    if !client {
        if let Err(err) = begin_send(facade, &message) {
            return fail(format!(
                "Email Message {email_message_id} was not sent: the start of its send could not be recorded: {err}"
            ));
        }
    }
    // a client message is signed only as its account's own address on an account hosted here (SEC-MAIL-82); system
    // mail as before
    let signs = !client || client_signs(facade, &account_id, &letter.from_address);
    let delivered = match &server {
        Some(server) => deliver(facade, &letter, server, &email_message_id, signs),
        // no server is reached only for a message other than a client's when capturing, which keeps the letter
        None => {
            captured(&letter);
            Ok(())
        }
    };
    if let Err(err) = delivered {
        let outcome = server
            .as_ref()
            .map_or("retryable", |server| delivery_outcome(server, &err));
        // a client message's result is the mail client's to write (record#SendResult, which keeps the outcome too): its
        // row may be locked by the transaction this runs in
        if !client {
            record_send_failure(facade, &email_message_id, &err, outcome);
        }
        let mut out = send_failed(&email_message_id, &err);
        out.insert("deliveryOutcome".into(), Value::string(outcome));
        return Ok(out);
    }
    if status == "ES_READY" || status == "ES_BOUNCED" {
        if client {
            // the mail client's deliver#DraftMessage records the result itself, in a transaction of its own
            if param_text(parameters, "markSent") != "false" {
                mark_sent(facade, &email_message_id, &letter.message_id)?;
            }
        } else {
            update_sent(facade, &email_message_id, &letter.message_id)?;
        }
    }
    Ok(ids(&email_message_id, &letter.message_id))
}

/// A send that did not go out: the message Java adds, and the error as the `sendError` result.
fn send_failed(email_message_id: &str, err: &Error) -> BTreeMap<String, Value> {
    tracing::warn!(email_message = %email_message_id, error = %err, "Error sending email");
    note_message(format!("Error sending email: {err}"));
    let mut out = ids(email_message_id, "");
    out.insert("sendError".into(), Value::string(err.message()));
    out
}

/// The `EmailMessageAttachment` files of a message: an inline one with a Content-ID goes in the related part beside
/// the HTML, the others are attachments. A file that cannot be read stops the send, so nothing goes out without it.
pub(super) fn stored_attachments(
    facade: &EntityFacade,
    email_message_id: &str,
    letter: &mut Letter,
) -> Result<(), Error> {
    let rows = facade
        .find(MESSAGE_ATTACHMENT)
        .and_then(|find| {
            find.eq("emailMessageId", Value::string(email_message_id))
                .order_by("emailMessageAttachmentId", false)
                .list()
        })
        .map_err(|err| Error::new(err.to_string()))?;
    for row in rows.values() {
        let location = field_text(row, "attachmentLocation");
        let mut filename = field_text(row, "fileName");
        if filename.is_empty() {
            filename = location.rsplit('/').next().unwrap_or_default().to_string();
        }
        if location.is_empty() {
            return Err(Error::new(format!("attachment {filename} has no location")));
        }
        let bytes = read_stored(&location, &filename)?;
        let part = AttachmentBytes {
            content_type: fallback_type(&field_text(row, "contentType"), &filename, "application/octet-stream"),
            filename,
            bytes,
        };
        let content_id = field_text(row, "contentId");
        if field_text(row, "isInline") == "Y" && !content_id.is_empty() {
            letter
                .inline
                .push((content_id.trim_matches(['<', '>']).to_string(), part));
        } else {
            letter.attachments.push(part);
        }
    }
    Ok(())
}

/// The bytes of a stored message's file, which the mail store and the apps keep at `dbresource://`. A row that names
/// another place, such as a file of the server's disk, is refused, so nobody who can write one mails that file
/// (`Security.eecas.xml` `EmailMessageAttachmentPlace` refuses the row).
fn read_stored(location: &str, filename: &str) -> Result<Vec<u8>, Error> {
    let kept = location
        .strip_prefix("dbresource://")
        .is_some_and(|path| path.split('/').all(|part| !matches!(part, "." | "..")));
    if !kept {
        tracing::warn!(target: "moqui::security::refused", file = %filename, %location, "mail attachment location refused");
        return Err(Error::new(format!(
            "attachment {filename} has the location {location}: a stored message's file is at dbresource://"
        )));
    }
    let found = ExecutionContext::with_current(|ctx| ctx.factory().resource().get(location))
        .ok_or_else(|| Error::new("no execution context is entered"))?;
    let reference =
        found.map_err(|err| Error::new(format!("could not read attachment {location}: {}", err.message())))?;
    if !reference.exists() {
        return Err(Error::new(format!("attachment {location} is not there")));
    }
    reference
        .read_bytes()
        .map_err(|err| Error::new(format!("could not read attachment {location}: {}", err.message())))
}

struct Expanded {
    from_address: String,
    from_name: String,
    subject: String,
}

/// What one `send#EmailTemplate` call gives over its template (F17): each none when the call leaves it out. A subject's
/// line breaks become spaces; an address or server id with a line break is left out with a warning, as
/// `replyToAddresses` is.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct CallHeaders {
    pub(super) subject: Option<String>,
    pub(super) from_address: Option<String>,
    pub(super) from_name: Option<String>,
    pub(super) bounce_address: Option<String>,
    pub(super) email_server_id: Option<String>,
}

impl CallHeaders {
    pub(super) fn of(parameters: &BTreeMap<String, Value>) -> Self {
        let given = |name: &str| {
            let value = param_text(parameters, name).trim().to_string();
            (!value.is_empty()).then_some(value)
        };
        let one_line = |name: &str| {
            let value = given(name)?;
            if value.contains(['\r', '\n']) {
                tracing::warn!("{name} has a line break, left out");
                return None;
            }
            Some(value)
        };
        let address = |name: &str| {
            let value = one_line(name)?;
            if !value.contains('@') {
                tracing::warn!("{name} is not an address, left out");
                return None;
            }
            Some(value)
        };
        Self {
            subject: given("subject").map(|text| {
                text.split(['\r', '\n'])
                    .filter(|line| !line.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            }),
            from_address: address("fromAddress"),
            from_name: one_line("fromName"),
            bounce_address: address("bounceAddress"),
            email_server_id: one_line("emailServerId"),
        }
    }

    /// The template's expanded headers with this call's in their place.
    fn over(&self, expanded: Expanded) -> Expanded {
        Expanded {
            from_address: self.from_address.clone().unwrap_or(expanded.from_address),
            from_name: self.from_name.clone().unwrap_or(expanded.from_name),
            subject: self.subject.clone().unwrap_or(expanded.subject),
        }
    }
}

fn expand_headers(
    template: &EntityValue,
    parameters: Option<&moqui_lib::object::ValueMap>,
) -> Result<Expanded, LibError> {
    let _frame = moqui_core::script::ContextFrame::push();
    if let Some(map) = parameters {
        for (name, value) in map {
            moqui_core::script::set_context_name(name, value.clone()).map_err(|err| LibError::new(err.message()))?;
        }
    }
    let expand = |text: &str| moqui_core::script::expand(text).map_err(|err| LibError::new(err.message()));
    Ok(Expanded {
        from_address: expand(&field_text(template, "fromAddress"))?,
        from_name: expand(&field_text(template, "fromName"))?,
        subject: expand(&field_text(template, "subject"))?,
    })
}

/// What a screen render for this email needs: the factory, the webapp the links are for, and the
/// `bodyParameters`, which the render also sees as its request parameters.
struct RenderEnv {
    factory: Option<Arc<ExecutionContextFactory>>,
    webapp_name: String,
    web_host_name: String,
    base_url: String,
    parameters: BTreeMap<String, Value>,
}

impl RenderEnv {
    /// The base URL links in the email start with is the first of: `https://` and the template's `webHostName`, the
    /// server's `webBaseUrl`, the conf webapp's root URL. Never a request's host: an email is often sent from a job.
    fn new(template: &EntityValue, server_web_base_url: &str, parameters: &BTreeMap<String, Value>) -> Self {
        let factory = ExecutionContext::with_current(|ctx| Arc::clone(ctx.factory()));
        let webapp_name = {
            let named = field_text(template, "webappName");
            if named.is_empty() {
                "webroot".to_string()
            } else {
                named
            }
        };
        let web_host_name = field_text(template, "webHostName");
        let base_url = if !web_host_name.is_empty() {
            format!("https://{web_host_name}")
        } else if !server_web_base_url.trim().is_empty() {
            server_web_base_url.trim().trim_end_matches('/').to_string()
        } else {
            factory
                .as_ref()
                .map(|factory| factory.webapp_root_url(&webapp_name))
                .unwrap_or_default()
        };
        let parameters = body_parameters(parameters)
            .map(|map| map.iter().map(|(key, value)| (key.clone(), value.clone())).collect())
            .unwrap_or_default();
        Self {
            factory,
            webapp_name,
            web_host_name,
            base_url,
            parameters,
        }
    }

    /// Render `location` as the root screen, or `screen_path` under the default root screen (Java's
    /// `rootScreenFromHost`, which this port has one of) as the last standalone screen, in `mode`.
    fn render(&self, location: &str, screen_path: &str, mode: &str) -> Result<String, Error> {
        self.render_bytes(location, screen_path, mode)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The body of the render, which for a binary mode such as `xlsx` is the document.
    fn render_bytes(&self, location: &str, screen_path: &str, mode: &str) -> Result<Vec<u8>, Error> {
        let Some(factory) = &self.factory else {
            return Err(Error::new("no execution context to render a screen in"));
        };
        let mut parameters = self.parameters.clone();
        let mut render = make_render(factory).base_url(self.base_url.clone()).render_mode(mode);
        if screen_path.is_empty() {
            render = render.root_screen(location);
        } else {
            parameters.insert("lastStandalone".to_string(), Value::string("true"));
            render = render.screen_path(screen_path);
        }
        let shown = if screen_path.is_empty() { location } else { screen_path };
        let output = render
            .parameters(parameters)
            .render()
            .map_err(|err| Error::new(format!("could not render {shown} as {mode}: {}", err.message())))?;
        if output.status != 200 {
            return Err(Error::new(format!(
                "could not render {shown} as {mode}: status {}",
                output.status
            )));
        }
        Ok(output.body)
    }

    fn is_binary(&self, mode: &str) -> bool {
        self.factory
            .as_ref()
            .is_some_and(|factory| ScreenFacade::of(factory).is_render_mode_binary(mode))
    }

    /// True when the screen at `location` has a `text` render, as `render-modes` says.
    fn allows_text(&self, location: &str) -> bool {
        let Some(factory) = &self.factory else {
            return false;
        };
        ScreenFacade::of(factory)
            .screen_def(factory, location)
            .map(|def| def.allows_render_mode("text"))
            .unwrap_or(false)
    }

    fn mime_type(&self, mode: &str) -> Option<String> {
        let factory = self.factory.as_ref()?;
        ScreenFacade::of(factory).mime_type(mode)
    }
}

/// The html body and the text alternative. A part the caller passed wins; the other is rendered from
/// `bodyScreenLocation` (html, and text when the screen has a text render). Blank output is no part. Java renders
/// text whatever `render-modes` says; the screen renderer here refuses a mode it does not list, which would fail the
/// send.
fn render_bodies(env: &RenderEnv, screen: &str, body: String, body_text: String) -> Result<(String, String), Error> {
    if screen.is_empty() {
        return Ok((body, body_text));
    }
    let body = if body.is_empty() {
        blank_to_empty(env.render(screen, "", "html")?)
    } else {
        body
    };
    let body_text = if body_text.is_empty() && env.allows_text(screen) {
        blank_to_empty(env.render(screen, "", "text")?)
    } else {
        body_text
    };
    Ok((body, body_text))
}

fn blank_to_empty(text: String) -> String {
    if text.trim().is_empty() {
        String::new()
    } else {
        text
    }
}

/// The Groovy script's outer catch: log, add a message (not an error), and send nothing. A created
/// `EmailMessage` stays as it was.
fn send_error(err: &Error, email_message_id: &str, template_id: &str) -> BTreeMap<String, Value> {
    tracing::error!(template = %template_id, message = %email_message_id, error = %err, "Error in sendEmailTemplate");
    note_message(format!("Error sending email: {err}"));
    ids(email_message_id, "")
}

/// [`send_error`] for a template send refused before any transport: the answer says it was not sent.
fn unsent_error(err: &Error, email_message_id: &str, template_id: &str) -> BTreeMap<String, Value> {
    let mut out = send_error(err, email_message_id, template_id);
    out.insert("deliveryOutcome".into(), Value::string("not-sent"));
    out.insert(
        "notSentReason".into(),
        Value::string(format!("The email could not be made: {err}")),
    );
    out
}

/// The mailboxes and header fields of `letter` as [`build_lettre`] reads them (From, To, Cc, Bcc, Reply-To, the bounce
/// address and the extra header names): one the message cannot carry fails its build before any connection, so a
/// template send refuses it as not sent rather than answering a transport failure whose outcome is not known.
fn check_letter_headers(letter: &Letter) -> Result<(), Error> {
    mailbox(&letter.from_address, &letter.from_name)?;
    for address in letter
        .to
        .iter()
        .chain(&letter.cc)
        .chain(&letter.bcc)
        .chain(&letter.reply_to)
    {
        mailbox(address, "")?;
    }
    if !letter.bounce.is_empty() {
        letter
            .bounce
            .trim()
            .parse::<lettre::Address>()
            .map_err(|err| Error::new(format!("bounce address {} is not valid: {err}", letter.bounce)))?;
    }
    for name in letter.extra_headers.iter().map(|(name, _)| name) {
        lettre::message::header::HeaderName::new_from_ascii(name.clone())
            .map_err(|err| Error::new(format!("header {name} is not valid: {err}")))?;
    }
    Ok(())
}

/// A template send stopped before the message was handed to any transport: deliveryOutcome `not-sent` and why, so a
/// caller that keeps a ledger knows nothing went out (BOSS INS-UI-001).
fn not_sent(email_message_id: &str, reason: impl std::fmt::Display) -> BTreeMap<String, Value> {
    let mut out = ids(email_message_id, "");
    out.insert("deliveryOutcome".into(), Value::string("not-sent"));
    out.insert("notSentReason".into(), Value::string(reason.to_string()));
    out
}

/// The reasons of a mail not sent because the instance is set so.
const NO_HOST: &str = "SMTP Host is empty, not sending email";
const NO_RECIPIENT: &str = "no To address is in the domains the email server is allowed to send to";

/// With `keepIfFailed`, a mail that did not go and has no stored message (`createEmailMessage` off) is kept as one, for
/// Admin's mail queue: to whom, by which template and server, and why not, with its id in `answer`. Its subject and text, which
/// its sender asked not to store and may hold a code or a link of their moment, are left out, so it is never sent
/// again. What cannot be kept is logged, and the answer stands.
fn keep_failed(
    facade: &EntityFacade,
    parameters: &BTreeMap<String, Value>,
    answer: &mut BTreeMap<String, Value>,
    reason: &str,
    outcome: &str,
) {
    let asked = matches!(parameters.get("keepIfFailed"), Some(Value::Bool(true)));
    if !asked || create_message(parameters) {
        return;
    }
    let kept = force_new(facade, || {
        let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
        let mut row = facade.make_value(MESSAGE)?;
        row.set_sequenced_id_primary(facade)?;
        set_text(&mut row, "statusId", "ES_READY");
        for name in ["toAddresses", "ccAddresses", "bccAddresses", "toUserId"] {
            set_text(&mut row, name, &param_text(parameters, name));
        }
        let mut server_id = param_text(parameters, "emailServerId");
        let mut email_type = param_text(parameters, "emailTypeEnumId");
        if let Some(template) = find_one(
            facade,
            TEMPLATE,
            "emailTemplateId",
            &param_text(parameters, "emailTemplateId"),
        )? {
            set_text(&mut row, "emailTemplateId", &field_text(&template, "emailTemplateId"));
            if server_id.is_empty() {
                server_id = field_text(&template, "emailServerId");
            }
            if email_type.is_empty() {
                email_type = field_text(&template, "emailTypeEnumId");
            }
        }
        if find_one(facade, SERVER, "emailServerId", &server_id)?.is_some() {
            set_text(&mut row, "emailServerId", &server_id);
        }
        set_text(&mut row, "emailTypeEnumId", &email_type);
        set_text(&mut row, "sendOutcome", outcome);
        set_text(&mut row, "sendError", &reason.chars().take(4000).collect::<String>());
        row.create(facade)?;
        Ok(field_text(&row, "emailMessageId"))
    });
    match kept {
        Ok(id) => {
            tracing::warn!(email_message = %id, outcome, "A mail was not sent ({reason}): see the mail queue");
            answer.insert("emailMessageId".into(), Value::string(id));
        }
        Err(err) => tracing::error!(error = %err, "A mail that was not sent could not be kept for the mail queue"),
    }
}

/// A template send refused before any transport: the refusal as an error, and the [`not_sent`] answer.
fn refuse_unsent(text: impl std::fmt::Display, email_message_id: &str) -> Result<BTreeMap<String, Value>, LibError> {
    let text = text.to_string();
    note_error(&text);
    Ok(not_sent(email_message_id, text))
}

fn put_context(name: &str, value: Value) -> Result<(), LibError> {
    moqui_core::script::set_context_name(name, value).map_err(|err| LibError::new(err.message()))
}

fn create_message(parameters: &BTreeMap<String, Value>) -> bool {
    match parameters.get("createEmailMessage") {
        Some(Value::Bool(flag)) => *flag,
        Some(value) if is_empty(value) => false,
        Some(value) => {
            let text = to_plain_string(value).to_ascii_lowercase();
            !matches!(text.as_str(), "false" | "n" | "no" | "0")
        }
        None => true,
    }
}

fn insert_draft(
    facade: &EntityFacade,
    parameters: &BTreeMap<String, Value>,
    template: &EntityValue,
    server_id: &str,
    headers: &Expanded,
    cc: &str,
    bcc: &str,
) -> Result<String, LibError> {
    let email_type = {
        let given = param_text(parameters, "emailTypeEnumId");
        if given.is_empty() {
            field_text(template, "emailTypeEnumId")
        } else {
            given
        }
    };
    let mut from_user = param_text(parameters, "fromUserId");
    if from_user.is_empty() {
        from_user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    }
    let to_user = param_text(parameters, "toUserId");
    let to = param_text(parameters, "toAddresses");
    let template_id = field_text(template, "emailTemplateId");
    force_new(facade, || {
        let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
        let mut row = facade.make_value(MESSAGE)?;
        row.set_sequenced_id_primary(facade)?;
        let id = field_text(&row, "emailMessageId");
        set_text(&mut row, "statusId", "ES_DRAFT");
        set_text(&mut row, "subject", &headers.subject);
        set_text(&mut row, "fromAddress", &headers.from_address);
        set_text(&mut row, "fromName", &headers.from_name);
        set_text(&mut row, "toAddresses", &to);
        set_text(&mut row, "ccAddresses", cc);
        set_text(&mut row, "bccAddresses", bcc);
        set_text(&mut row, "contentType", "text/html");
        set_text(&mut row, "emailTypeEnumId", &email_type);
        set_text(&mut row, "emailTemplateId", &template_id);
        set_text(&mut row, "emailServerId", server_id);
        set_text(&mut row, "fromUserId", &from_user);
        set_text(&mut row, "toUserId", &to_user);
        let extra = template_extra_headers(parameters);
        if !extra.is_empty() {
            set_text(&mut row, "headersString", &header_block(&extra));
        }
        // Kept on the message, so a send again of it threads the same way.
        let thread = template_thread_fields(parameters);
        if !thread.in_reply_to.is_empty() {
            set_text(&mut row, "inReplyTo", &thread.in_reply_to);
        }
        if !thread.references.is_empty() {
            set_text(&mut row, "referencesHeader", &thread.references);
        }
        row.create(facade)?;
        Ok(id)
    })
}

fn update_ready(facade: &EntityFacade, id: &str, body: &str, body_text: &str) -> Result<(), LibError> {
    force_new(facade, || {
        let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
        let mut row = facade.make_value(MESSAGE)?;
        set_text(&mut row, "emailMessageId", id);
        set_text(&mut row, "statusId", "ES_READY");
        set_text(&mut row, "body", body);
        set_text(&mut row, "bodyText", body_text);
        row.update(facade)?;
        Ok(())
    })
}

fn update_sent(facade: &EntityFacade, id: &str, message_id: &str) -> Result<(), LibError> {
    force_new(facade, || mark_sent(facade, id, message_id))
}

/// The message Sent with its Message-ID, in the transaction in place; a mail client send's claim is over.
fn mark_sent(facade: &EntityFacade, id: &str, message_id: &str) -> Result<(), LibError> {
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let mut row = facade.make_value(MESSAGE)?;
    set_text(&mut row, "emailMessageId", id);
    set_text(&mut row, "statusId", "ES_SENT");
    set_text(&mut row, "messageId", message_id);
    row.set("sentDate", now_stamp());
    row.set("sendClaimDate", Value::Null);
    row.set("sendOutcome", Value::Null);
    row.update(facade)?;
    Ok(())
}

/// What a send that begins supersedes on its stored message: `(uncertain, settlement)`, whether its outcome is to be
/// marked uncertain and whether a settlement is to be cleared. The outcome of the send before (retryable or permanent:
/// nothing was sent; none on a bounced message) is not this send's, which may go out: until its result is written the
/// message is uncertain, so a send lost part way never reads as known not sent. A Ready message with no outcome
/// already reads so and is left. A settlement (`sendSettlement`: what a person reported of an uncertain send) was of
/// the send before, whatever the message's status.
fn superseded_by_send(status: &str, outcome: &str, settlement: &str) -> (bool, bool) {
    let known = match status {
        "ES_READY" => outcome == "retryable" || outcome == "permanent",
        "ES_BOUNCED" => outcome != "uncertain",
        _ => false,
    };
    (known, !settlement.is_empty())
}

/// The start of a send of a stored message that is not a mail client's (Admin's mail queue, F179), written in a
/// transaction of its own before the transport is contacted, as [`superseded_by_send`] says: a settlement is cleared
/// (the audit log of `sendSettlement` keeps what was concluded and by whom) and a known outcome becomes uncertain, so
/// that whoever sends the message again (the queue's retry, a screen's resend, any caller of send#EmailMessage) and
/// however the send ends, the row never keeps a conclusion about an earlier send. Nothing is written for a message
/// with neither. A refusal before this (no body, no server, a host not allowed, no recipient allowed, an attachment
/// that cannot be read) is no send: the message is left as it was. A mail client's message is claimed by the mail
/// client (claim#DraftSend), which may hold its row, and is never settled.
fn begin_send(facade: &EntityFacade, message: &EntityValue) -> Result<(), LibError> {
    let (uncertain, settlement) = superseded_by_send(
        &field_text(message, "statusId"),
        &field_text(message, "sendOutcome"),
        &field_text(message, "sendSettlement"),
    );
    if !uncertain && !settlement {
        return Ok(());
    }
    force_new(facade, || {
        let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
        let mut row = facade.make_value(MESSAGE)?;
        set_text(&mut row, "emailMessageId", &field_text(message, "emailMessageId"));
        if uncertain {
            set_text(&mut row, "sendOutcome", "uncertain");
        }
        if settlement {
            for name in [
                "sendSettlement",
                "sendSettledByUserId",
                "sendSettledDate",
                "sendSettledReason",
            ] {
                row.set(name, Value::Null);
            }
        }
        row.update(facade)?;
        Ok(())
    })
}

/// A delivery that failed, kept on the stored message for whoever reconciles it (Admin's mail queue,
/// `org.moqui.admin.OperationServices.find#MailOutcomes`): `sendOutcome` is the `deliveryOutcome` answered (retryable:
/// nothing was sent; permanent: refused for good; uncertain: it may have gone, so it is never sent again on its own),
/// with the error's text as `sendError`. A mail client's message gets both from record#SendResult instead. In a
/// transaction of its own, as the Sent status is; a message with no row, or a write that fails, is logged and the send's
/// answer stands.
fn record_send_failure(facade: &EntityFacade, id: &str, error: &Error, outcome: &str) {
    if id.is_empty() {
        return;
    }
    let written = force_new(facade, || {
        let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
        let mut row = facade.make_value(MESSAGE)?;
        set_text(&mut row, "emailMessageId", id);
        set_text(&mut row, "sendOutcome", outcome);
        let text: String = error.message().chars().take(4000).collect();
        set_text(&mut row, "sendError", &text);
        row.update(facade)?;
        Ok(())
    });
    if let Err(err) = written {
        tracing::error!(email_message = %id, error = %err, "The outcome of a failed send could not be kept on its message");
    }
}

pub(super) fn force_new<T>(facade: &EntityFacade, body: impl FnOnce() -> Result<T, LibError>) -> Result<T, LibError> {
    let tx = facade.transactions_for(MESSAGE)?;
    tx.run(TransactionAttribute::ForceNew, None, body)
}

/// [`force_new`] as a transaction-cache frame (plans/archive/TX-Cache.md): its writes go to the database at the commit, in one
/// batch, and a row it read or wrote is not read again. For a message stored with its attachments and labels, and the
/// change rows every one of those writes makes for the users who keep a cursor.
#[cfg(feature = "imap")]
pub(super) fn force_cache<T>(facade: &EntityFacade, body: impl FnOnce() -> Result<T, LibError>) -> Result<T, LibError> {
    let tx = facade.transactions_for(MESSAGE)?;
    tx.run(TransactionAttribute::ForceCache, None, body)
}

/// Leaves the recipients at the server's allowed domains, and says whether the letter still has one to go to: a To
/// address, or with `any_recipient` (a message of the mail client, which may go to Bcc only) any of To, Cc and Bcc.
fn filter_recipients(letter: &mut Letter, allowed: &str, email_message_id: &str, any_recipient: bool) -> bool {
    let domains: Vec<String> = allowed
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect();
    let has_recipient =
        |letter: &Letter| !letter.to.is_empty() || (any_recipient && (!letter.cc.is_empty() || !letter.bcc.is_empty()));
    if domains.is_empty() {
        for list in [&mut letter.to, &mut letter.cc, &mut letter.bcc] {
            list.retain(|address| !address.trim().is_empty());
        }
        return has_recipient(letter);
    }
    let mut skipped = Vec::new();
    retain_domains(&mut letter.to, &domains, &mut skipped);
    retain_domains(&mut letter.cc, &domains, &mut skipped);
    retain_domains(&mut letter.bcc, &domains, &mut skipped);
    if !has_recipient(letter) {
        tracing::warn!(
            message = %email_message_id,
            skipped = %skipped.join(","),
            "not sending email with no To address; domains were not allowed"
        );
        note_message(format!(
            "Not sending email message with no To Address; address(es) skipped because domain not allowed: {skipped:?}"
        ));
        return false;
    }
    if !skipped.is_empty() {
        tracing::warn!(skipped = %skipped.join(","), "some email addresses were skipped because the domain is not allowed");
    }
    true
}

fn retain_domains(addresses: &mut Vec<String>, domains: &[String], skipped: &mut Vec<String>) {
    addresses.retain(|address| {
        if domain_allowed(address, domains) {
            true
        } else {
            skipped.push(address.clone());
            false
        }
    });
}

/// Whether the address's domain is one of `domains` or below one, case-insensitive: `example.com` allows
/// `mail.example.com` but not `evilexample.com`. Java's `isDomainAllowed` compared the text after the `@` with
/// `endsWith`, which allowed the second and refused `Name <a@example.com>` for its `>`.
fn domain_allowed(address: &str, domains: &[String]) -> bool {
    let address = bare_address(address);
    if address.is_empty() {
        return false;
    }
    if domains.is_empty() {
        return true;
    }
    let Some((_, domain)) = address.rsplit_once('@') else {
        return false;
    };
    let domain = domain.to_ascii_lowercase();
    domains.iter().any(|entry| {
        let entry = entry.trim().trim_start_matches(['@', '.']).to_ascii_lowercase();
        !entry.is_empty() && (domain == entry || domain.ends_with(&format!(".{entry}")))
    })
}

/// The address in `Name <address>`, or the text as it is.
fn bare_address(text: &str) -> &str {
    let text = text.trim();
    // the text between the last `<` and a `>` after it
    match text.rsplit_once('<').and_then(|(_, rest)| rest.rsplit_once('>')) {
        Some((address, _)) => address.trim(),
        None => text,
    }
}

pub(super) fn require_host(host: &str) -> Result<(), Error> {
    // the edge node is this deployment's own; it relays to the internet itself
    if super::edge_mail::is_edge_host(host) || host_allowed(host) {
        Ok(())
    } else {
        Err(Error::new(format!(
            "Email host {host} is not in email-client allowed-hosts"
        )))
    }
}

fn host_allowed(host: &str) -> bool {
    host_in(&super::client_setting("allowed-hosts"), host)
}

/// True when `allowed` (comma-separated hosts and domains) is empty or names `host` or a domain above it.
fn host_in(allowed: &str, host: &str) -> bool {
    if allowed.trim().is_empty() {
        return true;
    }
    let mut name = host.trim().to_ascii_lowercase();
    if name.is_empty() {
        return false;
    }
    if name.ends_with('.') {
        name.pop();
    }
    for part in allowed.split(',') {
        let mut entry = part.trim().to_ascii_lowercase();
        if entry.is_empty() {
            continue;
        }
        if entry.ends_with('.') {
            entry.pop();
        }
        if name == entry {
            return true;
        }
        if dns_suffix(&entry) && name.ends_with(&format!(".{entry}")) {
            return true;
        }
    }
    false
}

fn dns_suffix(entry: &str) -> bool {
    !entry.contains(':') && entry.chars().any(|ch| ch.is_ascii_alphabetic())
}

/// The `attachments` parameter, then the template's `EmailTemplateAttachment` rows. An error is a
/// screen render or an expression that failed, which stops the send.
fn collect_attachments(
    facade: &EntityFacade,
    parameters: &BTreeMap<String, Value>,
    template_id: &str,
    env: &RenderEnv,
) -> Result<Vec<AttachmentBytes>, Error> {
    let mut out = Vec::new();
    if let Some(Value::List(items)) = parameters.get("attachments") {
        for item in items {
            if let Value::Map(map) = item {
                push_parameter_attachment(&mut out, map, env)?;
            }
        }
    }
    let rows = facade
        .find(ATTACHMENT)
        .and_then(|find| find.eq("emailTemplateId", Value::string(template_id)).list())
        .map_err(|err| Error::new(err.to_string()))?;
    for row in rows.iter() {
        push_stored_attachment(&mut out, row, env)?;
    }
    Ok(out)
}

fn push_parameter_attachment(
    out: &mut Vec<AttachmentBytes>,
    map: &moqui_lib::object::ValueMap,
    env: &RenderEnv,
) -> Result<(), Error> {
    // A call's file name is taken as written, never expanded: it can come from a request (emailScreenAsync passes the
    // request's fileName on), and `${}` runs as script (plans/archive/Security-Review.md SEC-MAIL-61). Only an
    // EmailTemplateAttachment row's own name, configured with the template, is a template.
    let filename = map_text(map, "fileName");
    let mode = map_text(map, "screenRenderMode");
    let location = map_text(map, "attachmentLocation");
    let screen_path = map_text(map, "screenPath");
    if let Some(text) = map.get("contentText").filter(|value| !is_empty(value)) {
        let mime = fallback_type(&map_text(map, "contentType"), &filename, "text/plain");
        out.push(AttachmentBytes {
            filename,
            content_type: mime,
            bytes: to_plain_string(text).into_bytes(),
        });
        return Ok(());
    }
    if let Some(Value::Bytes(bytes)) = map.get("contentBytes") {
        let mime = fallback_type(&map_text(map, "contentType"), &filename, "application/octet-stream");
        out.push(AttachmentBytes {
            filename,
            content_type: mime,
            bytes: bytes.clone(),
        });
        return Ok(());
    }
    if !mode.is_empty() && (!location.is_empty() || !screen_path.is_empty()) {
        let screen = ScreenAttachment {
            filename: &filename,
            mode: &mode,
            location: &location,
            screen_path: &screen_path,
            content_type: &map_text(map, "contentType"),
            expand_name: false,
        };
        return render_attachment(out, &screen, env);
    }
    if location.is_empty() {
        tracing::error!(file = %filename, "attachment info is invalid: no content, screen or location");
        return Ok(());
    }
    match read_location(&location, &filename) {
        Ok(bytes) => {
            let mime = fallback_type(&map_text(map, "contentType"), &filename, "application/octet-stream");
            out.push(AttachmentBytes {
                filename,
                content_type: mime,
                bytes,
            });
        }
        Err(err) => note_error(err),
    }
    Ok(())
}

/// One `EmailTemplateAttachment`: skipped when `attachmentCondition` is false; a screen render (one for
/// each entry of `forEachIn`, the entry's fields in the context) when `screenRenderMode` is set; else the
/// bytes at `attachmentLocation`.
fn push_stored_attachment(out: &mut Vec<AttachmentBytes>, row: &EntityValue, env: &RenderEnv) -> Result<(), Error> {
    let mode = field_text(row, "screenRenderMode");
    let location = field_text(row, "attachmentLocation");
    let filename = field_text(row, "fileName");
    let condition = field_text(row, "attachmentCondition");
    if !condition.is_empty() {
        let holds = moqui_core::script::eval_condition(&condition)
            .map_err(|err| Error::new(format!("attachmentCondition of {filename}: {}", err.message())))?;
        if !holds {
            return Ok(());
        }
    }
    if !mode.is_empty() {
        let screen = ScreenAttachment {
            filename: &filename,
            mode: &mode,
            location: &location,
            screen_path: &field_text(row, "screenPath"),
            content_type: "",
            expand_name: true,
        };
        let for_each_in = field_text(row, "forEachIn");
        if for_each_in.is_empty() {
            return render_attachment(out, &screen, env);
        }
        let entries = match moqui_core::script::eval_value(&for_each_in)
            .map_err(|err| Error::new(format!("forEachIn of {filename}: {}", err.message())))?
        {
            Value::List(items) => items,
            Value::Null => Vec::new(),
            other => return Err(Error::new(format!("forEachIn of {filename} is not a list: {other:?}"))),
        };
        for entry in entries {
            let _frame = moqui_core::script::ContextFrame::push();
            match entry {
                Value::Map(map) => {
                    for (name, value) in map {
                        moqui_core::script::set_context_name(&name, value).map_err(|err| Error::new(err.message()))?;
                    }
                }
                other => {
                    moqui_core::script::set_context_name("forEachEntry", other)
                        .map_err(|err| Error::new(err.message()))?;
                }
            }
            render_attachment(out, &screen, env)?;
        }
        return Ok(());
    }
    if location.is_empty() {
        note_error(format!("attachment {filename} has no location"));
        return Ok(());
    }
    match read_location(&location, &filename) {
        Ok(bytes) => out.push(AttachmentBytes {
            filename,
            content_type: mime_from_name(&field_text(row, "fileName")),
            bytes,
        }),
        Err(err) => note_error(err),
    }
    Ok(())
}

struct ScreenAttachment<'a> {
    filename: &'a str,
    mode: &'a str,
    location: &'a str,
    screen_path: &'a str,
    content_type: &'a str,
    /// Whether the file name is a template: a template row's is; a call's is taken as written.
    expand_name: bool,
}

/// `renderScreenAttachment`: the file name defaults to the screen's name with the mode as extension and, for a
/// template row's attachment, is expanded in the context; the content type is the caller's or the mode's; blank output is no
/// attachment. `xsl-fo` renders `html-print` and attaches its PDF; when PDF fails it is logged and skipped, as in Java.
/// A binary mode such as `xlsx` attaches the document it renders.
fn render_attachment(
    out: &mut Vec<AttachmentBytes>,
    screen: &ScreenAttachment<'_>,
    env: &RenderEnv,
) -> Result<(), Error> {
    if screen.screen_path.is_empty() {
        check_attachable(screen.location, screen.filename, true)?;
    }
    let mut filename = screen.filename.to_string();
    if filename.is_empty() {
        // The name less its extension; Java drops 4 characters, the same for a `.xml` screen, and fails on a
        // `screenPath` attachment with no location.
        let extension = if screen.mode == "xsl-fo" { "pdf" } else { screen.mode };
        let source = if screen.location.is_empty() {
            screen.screen_path
        } else {
            screen.location
        };
        let base = source.rsplit('/').next().unwrap_or(source);
        let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
        filename = format!("{stem}.{extension}");
    }
    let filename = if screen.expand_name {
        expand_text(&filename)?
    } else {
        filename
    };
    if env.is_binary(screen.mode) {
        // A binary mode (xlsx) is the document as rendered.
        let bytes = env.render_bytes(screen.location, screen.screen_path, screen.mode)?;
        if bytes.is_empty() {
            return Ok(());
        }
        let content_type = if screen.content_type.is_empty() {
            env.mime_type(screen.mode)
                .unwrap_or_else(|| "application/octet-stream".to_string())
        } else {
            screen.content_type.to_string()
        };
        out.push(AttachmentBytes {
            filename,
            content_type,
            bytes,
        });
        return Ok(());
    }
    let text = env.render(screen.location, screen.screen_path, screen.mode)?;
    if text.trim().is_empty() {
        return Ok(());
    }
    if screen.mode == "xsl-fo" {
        // The html-print document becomes the PDF. A failure is logged and the attachment skipped, as in Java.
        let bytes = match PdfRenderer::render(&text) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(file = %filename, "Error generating PDF from XSL-FO: {}", err.message());
                return Ok(());
            }
        };
        let content_type = if screen.content_type.is_empty() {
            "application/pdf".to_string()
        } else {
            screen.content_type.to_string()
        };
        out.push(AttachmentBytes {
            filename,
            content_type,
            bytes,
        });
        return Ok(());
    }
    let content_type = if screen.content_type.is_empty() {
        env.mime_type(screen.mode)
            .unwrap_or_else(|| "application/octet-stream".to_string())
    } else {
        screen.content_type.to_string()
    };
    out.push(AttachmentBytes {
        filename,
        content_type,
        bytes: text.into_bytes(),
    });
    Ok(())
}

fn expand_text(text: &str) -> Result<String, Error> {
    moqui_core::script::expand(text).map_err(|err| Error::new(err.message()))
}

/// Refuses an attachment `location` that is not a component's: a screen to render is any `component://<name>/...`
/// (or `classpath://...`, the framework's) screen, a file sent as it is one under the component's `template` or
/// `screen` folder. A mail goes out of the server, and whoever writes an `EmailTemplateAttachment` or gives a call its
/// `attachments` need not be someone who may read the server's disk: a `file:` or plain path, a place under `runtime:`
/// (its `.env`, its seal, a snapshot), a component's conf and a name that starts with a dot are never attached. Files made
/// for one mail are given as `contentBytes` or `contentText`.
fn check_attachable(location: &str, filename: &str, is_screen: bool) -> Result<(), Error> {
    let in_component = match location.strip_prefix("component://") {
        Some(rest) => rest.split_once('/').and_then(|(name, path)| {
            let named = !name.is_empty() && !name.starts_with('.');
            named.then_some(path)
        }),
        None => location.strip_prefix("classpath://"),
    };
    let allowed = in_component.is_some_and(|path| {
        let plain = path
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', '#', '%']));
        plain && (is_screen || path.starts_with("template/") || path.starts_with("screen/"))
    });
    if allowed {
        return Ok(());
    }
    tracing::warn!(target: "moqui::security::refused", file = %filename, %location, "mail attachment location refused");
    let rule = if is_screen {
        "a screen a mail renders is a component's (component://...)"
    } else {
        "a file a mail sends is in a component's template or screen folder (component://<name>/template/...)"
    };
    Err(Error::new(format!(
        "attachment {filename} has the location {location}: {rule}"
    )))
}

fn read_location(location: &str, filename: &str) -> Result<Vec<u8>, Error> {
    check_attachable(location, filename, false)?;
    let path = moqui_core::context::locate(location).map_err(|err| Error::new(err.message()))?;
    moqui_lib::vfs::read(&path).map_err(|err| Error::new(format!("could not read attachment {location}: {err}")))
}

fn fallback_type(given: &str, filename: &str, default: &str) -> String {
    if !given.is_empty() {
        given.to_string()
    } else if filename.is_empty() {
        default.to_string()
    } else {
        mime_from_name(filename)
    }
}

fn mime_from_name(filename: &str) -> String {
    match filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("html" | "htm") => "text/html",
        Some("txt") => "text/plain",
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("csv") => "text/csv",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("xml") => "application/xml",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
    .to_string()
}

#[derive(Clone, Debug)]
pub(super) struct AttachmentBytes {
    pub(super) filename: String,
    pub(super) content_type: String,
    pub(super) bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub(super) struct Letter {
    pub(super) subject: String,
    pub(super) from_address: String,
    pub(super) from_name: String,
    pub(super) to: Vec<String>,
    pub(super) cc: Vec<String>,
    pub(super) bcc: Vec<String>,
    pub(super) reply_to: Vec<String>,
    pub(super) bounce: String,
    pub(super) body: String,
    pub(super) body_text: String,
    pub(super) attachments: Vec<AttachmentBytes>,
    /// Parts the HTML refers to by `cid:`, each with its Content-ID.
    pub(super) inline: Vec<(String, AttachmentBytes)>,
    pub(super) message_id: String,
    /// The In-Reply-To and References headers of a reply, empty for none.
    pub(super) in_reply_to: String,
    pub(super) references: String,
    /// The Date header in epoch milliseconds; now when None. The copy of sent mail the sync appends to Sent has the
    /// time it was sent.
    pub(super) date: Option<i64>,
    /// Headers a client message carries in its `headersString` that go out with it ([`CLIENT_HEADERS`]): the
    /// automatic reply's `Auto-Submitted: auto-replied` (RFC 3834) and its loop guards.
    pub(super) extra_headers: Vec<(String, String)>,
}

/// The headers of a client message's `headersString` that are sent: an automatic reply's (RFC 3834 and the Microsoft
/// and list conventions), so the mail it answers is not answered back. Any other header there is the received mail's.
pub(super) const CLIENT_HEADERS: [&str; 3] = ["Auto-Submitted", "X-Auto-Response-Suppress", "Precedence"];

/// The headers of a template message's `headersString` that go out again when it is sent again: a list email's
/// (RFC 2369, RFC 8058).
pub(super) const LIST_HEADERS: [&str; 3] = ["List-Unsubscribe", "List-Unsubscribe-Post", "List-Id"];

/// Headers the letter's own fields write, which `extraHeaders` cannot set (lower case).
const LETTER_HEADERS: [&str; 16] = [
    "from",
    "sender",
    "to",
    "cc",
    "bcc",
    "reply-to",
    "subject",
    "date",
    "message-id",
    "in-reply-to",
    "references",
    "return-path",
    "mime-version",
    "content-type",
    "content-transfer-encoding",
    "content-disposition",
];

/// The `extraHeaders` map of `send#EmailTemplate` (a list email's List-Unsubscribe and List-Unsubscribe-Post): each name a
/// header field name (letters, digits and `-`) that is not one the letter writes itself, each value one line of under
/// 998 characters with no line breaks (so a value cannot add a header). Anything else is logged and left out.
pub(super) fn template_extra_headers(parameters: &BTreeMap<String, Value>) -> Vec<(String, String)> {
    let Some(Value::Map(map)) = parameters.get("extraHeaders") else {
        return Vec::new();
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for (name, value) in map {
        let name = name.trim();
        let value = to_plain_string(value).trim().to_string();
        let name_ok = !name.is_empty()
            && name.len() <= 76
            && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !LETTER_HEADERS.contains(&name.to_ascii_lowercase().as_str());
        let value_ok = !value.is_empty() && value.len() < 998 && !value.contains(['\r', '\n']);
        if !name_ok || !value_ok {
            tracing::warn!(header = %name, "extraHeaders: {name} is not a header this send may add, left out");
            continue;
        }
        if out.iter().any(|(kept, _)| kept.eq_ignore_ascii_case(name)) {
            continue;
        }
        out.push((name.to_string(), value));
    }
    out
}

/// The threading and reply fields a template send may set: `inReplyTo` (one message ID), `references` (message IDs
/// separated by spaces, the oldest dropped first to fit one line) and `replyToAddresses` (replacing the template's).
/// A value that is not a well-formed message ID or address list is logged and left out, like an unsafe extra header.
pub(super) struct ThreadFields {
    pub in_reply_to: String,
    pub references: String,
    pub reply_to: Option<Vec<String>>,
}

fn is_message_id(value: &str) -> bool {
    let Some(inside) = value.strip_prefix('<').and_then(|rest| rest.strip_suffix('>')) else {
        return false;
    };
    value.len() > 4
        && value.len() < 250
        && inside.contains('@')
        && inside
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !b"<>\\\",:;[]".contains(&byte))
}

pub(super) fn template_thread_fields(parameters: &BTreeMap<String, Value>) -> ThreadFields {
    let in_reply_to = param_text(parameters, "inReplyTo").trim().to_string();
    let in_reply_to = if in_reply_to.is_empty() || is_message_id(&in_reply_to) {
        in_reply_to
    } else {
        tracing::warn!("inReplyTo is not a message ID, left out");
        String::new()
    };
    let given = param_text(parameters, "references");
    let mut ids: Vec<&str> = given.split_whitespace().collect();
    if ids.iter().any(|id| !is_message_id(id)) {
        tracing::warn!("references has a value that is not a message ID, left out");
        ids.clear();
    }
    while ids.iter().map(|id| id.len() + 1).sum::<usize>() > 900 {
        ids.remove(0);
    }
    let reply = param_text(parameters, "replyToAddresses");
    let reply_to = if reply.trim().is_empty() {
        None
    } else {
        let list = split_addresses(&reply);
        if reply.contains(['\r', '\n']) || list.iter().any(|address| !address.contains('@')) {
            tracing::warn!("replyToAddresses is not an address list, left out");
            None
        } else {
            Some(list)
        }
    };
    ThreadFields {
        in_reply_to,
        references: ids.join(" "),
        reply_to,
    }
}

/// A header block of `headers` for `EmailMessage.headersString`, a line each.
fn header_block(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect()
}

/// The [`CLIENT_HEADERS`] of a stored header block, in order, each once.
pub(super) fn client_headers(headers: &str) -> Vec<(String, String)> {
    stored_headers(headers, &CLIENT_HEADERS)
}

/// The `names` of a stored header block that are sent, in order, each once.
pub(super) fn stored_headers(headers: &str, names: &[&str]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for name in names {
        let value = header_value(headers, name);
        let value = value.trim();
        // a header value is one line of printable text
        if !value.is_empty() && !value.contains(['\r', '\n']) && value.len() < 998 {
            out.push((name.to_string(), value.to_string()));
        }
    }
    out
}

/// The unfolded value of the first header `name` in a raw header block.
pub(super) fn header_value(headers: &str, name: &str) -> String {
    let mut found: Option<String> = None;
    for line in headers.split('\n') {
        let line = line.trim_end_matches('\r');
        if let Some(value) = found.as_mut() {
            if line.starts_with([' ', '\t']) {
                value.push(' ');
                value.push_str(line.trim());
                continue;
            }
            break;
        }
        if let Some((field, value)) = line.split_once(':') {
            if field.trim().eq_ignore_ascii_case(name) {
                found = Some(value.trim().to_string());
            }
        }
    }
    found.unwrap_or_default()
}

/// Send `letter` (of message `email_message_id`, when it has a row) through `server`: by SMTP, or through the edge
/// node for a server whose `smtpHost` is `edge:` (queued, in the caller's transaction; the edge node's answer comes
/// back to the row, `edge_mail.rs`). `signs`: whether the sender may have the node's DKIM signature on its From
/// ([`client_signs`]); the edge node signs what it is given for the hosted domains, so a message that may not be
/// signed is not given to it.
fn deliver(
    facade: &EntityFacade,
    letter: &Letter,
    server: &EntityValue,
    email_message_id: &str,
    signs: bool,
) -> Result<(), Error> {
    if captured(letter) {
        return Ok(());
    }
    if super::edge_mail::is_edge_host(&field_text(server, "smtpHost")) {
        if !signs {
            return Err(Error::new(format!(
                "{} is not this account's own address or one of its identities: it is not sent through the edge node",
                letter.from_address
            )));
        }
        let message = build_lettre(letter)?;
        let to: Vec<String> = message.envelope().to().iter().map(ToString::to_string).collect();
        let from = message.envelope().from().map(ToString::to_string).unwrap_or_default();
        return super::edge_mail::enqueue_outbound(
            facade,
            email_message_id,
            &letter.message_id,
            &from,
            &to,
            message.formatted(),
        );
    }
    lettre_send(facade, letter, server, signs)
}

/// Whether the node's DKIM signature may go on a mail client message of account `account_id` From `from`
/// (plans/archive/Security-Review-Medium.md SEC-MAIL-82): only when the account is delivered here (hosted or shared, its server
/// with no incoming host, which only a mail administrator makes, SEC-MAIL-01) and `from` is its own address or the
/// address of one of its identities (one of a hosted domain is a mail administrator's to make). An account of another
/// server is the user's, whose From the node does not vouch for: its mail goes out unsigned. Read with authorization
/// off, as the decision is the node's; an account that cannot be read signs nothing.
fn client_signs(facade: &EntityFacade, account_id: &str, from: &str) -> bool {
    let read = || -> Result<bool, LibError> {
        let Some(account) = facade
            .find(ACCOUNT)?
            .eq("emailAccountId", Value::string(account_id))
            .disable_authz()
            .one()?
        else {
            return Ok(false);
        };
        if !matches!(
            field_text(&account, "accountKindEnumId").as_str(),
            "EakHosted" | "EakShared"
        ) {
            return Ok(false);
        }
        let server_id = field_text(&account, "emailServerId");
        if !server_id.is_empty() {
            let server = facade
                .find(SERVER)?
                .eq("emailServerId", Value::string(&server_id))
                .disable_authz()
                .one()?;
            if server.is_some_and(|server| !field_text(&server, "storeHost").trim().is_empty()) {
                return Ok(false);
            }
        }
        let from = from.trim();
        if field_text(&account, "emailAddress").trim().eq_ignore_ascii_case(from) {
            return Ok(true);
        }
        let identities = facade
            .find(IDENTITY)?
            .eq("emailAccountId", Value::string(account_id))
            .disable_authz()
            .list()?;
        Ok(identities
            .values()
            .iter()
            .any(|identity| field_text(identity, "emailAddress").trim().eq_ignore_ascii_case(from)))
    };
    read().unwrap_or_else(|err| {
        tracing::warn!(account = %account_id, "The mail account was not read to sign its message: {err}");
        false
    })
}

/// A message built whole (the SMTP listener's delivered notice, `delivery.rs`), sent from the null reverse path to
/// `to` through the SMTP of server `server_id`, within half a minute. A test sink or `email-client@capture-sends` keeps it as
/// a letter with the message as its text.
#[cfg(feature = "imap")]
pub(super) fn send_built(
    facade: &EntityFacade,
    server_id: &str,
    from: &str,
    to: &str,
    subject: &str,
    raw: &[u8],
) -> Result<(), Error> {
    let letter = Letter {
        subject: subject.to_string(),
        from_address: from.to_string(),
        from_name: String::new(),
        to: vec![to.to_string()],
        cc: Vec::new(),
        bcc: Vec::new(),
        reply_to: Vec::new(),
        bounce: String::new(),
        body: String::new(),
        body_text: String::from_utf8_lossy(raw).into_owned(),
        attachments: Vec::new(),
        inline: Vec::new(),
        message_id: String::new(),
        in_reply_to: String::new(),
        references: String::new(),
        date: None,
        extra_headers: Vec::new(),
    };
    if captured(&letter) {
        return Ok(());
    }
    let server = find_one(facade, SERVER, "emailServerId", server_id)
        .map_err(|err| Error::new(err.to_string()))?
        .ok_or_else(|| Error::new(format!("no email server {server_id}")))?;
    let host = field_text(&server, "smtpHost");
    if host.is_empty() {
        return Err(Error::new(format!("email server {server_id} has no SMTP host")));
    }
    if super::edge_mail::is_edge_host(&host) {
        return super::edge_mail::enqueue_outbound(facade, "", "", "", &[to.to_string()], raw.to_vec());
    }
    require_host(&host)?;
    let recipient = to
        .parse::<lettre::Address>()
        .map_err(|err| Error::new(format!("{to} is not an address: {err}")))?;
    let envelope = lettre::address::Envelope::new(None, vec![recipient]).map_err(|err| Error::new(err.to_string()))?;
    smtp_send_retry(
        facade,
        &server,
        Some(Duration::from_secs(30)),
        Payload::Raw(envelope, raw.to_vec()),
    )
}

/// Whether `email-client@capture-sends` keeps a send now ([`captured`]), so a server with no SMTP host does not skip it. A Rust
/// test's sink stands for the SMTP server instead: a send it would not reach is still skipped.
fn capturing() -> bool {
    moqui_core::service::mail_capture::enabled()
}

/// Whether a test sink or `email-client@capture-sends` kept `letter` instead of sending it.
fn captured(letter: &Letter) -> bool {
    #[cfg(test)]
    if push_sink(letter) {
        return true;
    }
    // email-client@capture-sends (moqui test): kept for the spec instead of sent (service/mail_capture.rs)
    if moqui_core::service::mail_capture::enabled() {
        moqui_core::service::mail_capture::record(moqui_core::service::mail_capture::CapturedMail {
            subject: letter.subject.clone(),
            from_address: letter.from_address.clone(),
            from_name: letter.from_name.clone(),
            to: letter.to.clone(),
            cc: letter.cc.clone(),
            bcc: letter.bcc.clone(),
            reply_to: letter.reply_to.clone(),
            bounce_address: letter.bounce.clone(),
            body: letter.body.clone(),
            body_text: letter.body_text.clone(),
            message_id: letter.message_id.clone(),
            in_reply_to: letter.in_reply_to.clone(),
            references: letter.references.clone(),
            attachment_names: letter.attachments.iter().map(|part| part.filename.clone()).collect(),
            headers: letter.extra_headers.clone(),
        });
        return true;
    }
    false
}

/// Send `letter` by SMTP through `server`, DKIM-signed with the node's key when `signs` (the sender may be signed for,
/// [`client_signs`]) and its From domain is a hosted account's
/// (or one of `mail-delivery/dkim@domains`: `auth.rs`), so mail between the hosted accounts carries the same signature as mail
/// out (plans/archive/Edge-Node.md §5.4, "the same standards inside"). Only when the key is configured (so its record can be
/// published), or when the server is this node's own SMTP listener, where the node verifies its own key: a node that
/// sends through another provider's server sends no signature of a key nobody published.
fn lettre_send(facade: &EntityFacade, letter: &Letter, server: &EntityValue, signs: bool) -> Result<(), Error> {
    let message = build_lettre(letter)?;
    #[cfg(not(feature = "imap"))]
    let _ = signs;
    #[cfg(feature = "imap")]
    if signs && (super::auth::key_configured() || own_listener(server)) {
        let formatted = message.formatted();
        let signed = super::auth::sign_for(formatted.clone(), |domain| {
            super::auth::is_hosted_domain(facade, domain)
        });
        if signed.len() != formatted.len() {
            return smtp_send_retry(facade, server, None, Payload::Raw(message.envelope().clone(), signed));
        }
    }
    smtp_send_retry(facade, server, None, Payload::Message(message))
}

/// Whether `server` is this node's own SMTP listener: a loopback host at a port the listener is bound to
/// ([`super::auth::note_own_listener`]).
#[cfg(feature = "imap")]
fn own_listener(server: &EntityValue) -> bool {
    let host = field_text(server, "smtpHost");
    let host = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    let loopback = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    let port: Option<u16> = field_text(server, "smtpPort").trim().parse().ok();
    loopback && port.is_some_and(super::auth::is_own_listener)
}

/// What an SMTP session sends: a message lettre formats, or one formatted already (DKIM-signed, a built notice).
enum Payload {
    Message(lettre::Message),
    /// Built only by the inbound half: a DKIM-signed message, a delivery notice.
    #[cfg(feature = "imap")]
    Raw(lettre::address::Envelope, Vec<u8>),
}

impl Payload {
    fn send(&self, transport: &lettre::SmtpTransport) -> Result<(), lettre::transport::smtp::Error> {
        match self {
            Self::Message(message) => lettre::Transport::send(transport, message).map(|_| ()),
            #[cfg(feature = "imap")]
            Self::Raw(envelope, raw) => lettre::Transport::send_raw(transport, envelope, raw).map(|_| ()),
        }
    }
}

/// The most an SMTP session (with its one retry) takes, beyond lettre's timeout of each command, so a server that
/// keeps answering slowly does not hold a send, and the sends after it, without end (High-Level-Review HL-028).
const SMTP_SESSION_LIMIT: Duration = Duration::from_secs(120);

#[cfg(test)]
thread_local! {
    static SESSION_LIMIT: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

/// A shorter SMTP session limit for the sends of this thread while the guard lives.
#[cfg(all(test, feature = "imap"))]
pub(crate) struct SessionLimitGuard(Option<Duration>);

#[cfg(all(test, feature = "imap"))]
impl SessionLimitGuard {
    pub(crate) fn set(limit: Duration) -> Self {
        Self(SESSION_LIMIT.with(|slot| slot.replace(Some(limit))))
    }
}

#[cfg(all(test, feature = "imap"))]
impl Drop for SessionLimitGuard {
    fn drop(&mut self) {
        SESSION_LIMIT.with(|slot| slot.set(self.0));
    }
}

fn session_limit() -> Duration {
    #[cfg(test)]
    if let Some(limit) = SESSION_LIMIT.with(std::cell::Cell::get) {
        return limit;
    }
    SMTP_SESSION_LIMIT
}

/// Why a session did not send: the server's answer, or a session that did not end in time or stopped.
enum SessionError {
    Smtp(lettre::transport::smtp::Error),
    Deadline,
    Stopped(Error),
}

impl From<SessionError> for Error {
    fn from(err: SessionError) -> Self {
        match err {
            SessionError::Smtp(err) => Error::new(err.to_string()).with_source(err),
            SessionError::Deadline => Error::new(format!(
                "The SMTP session did not end within {} seconds; the message may have been sent",
                session_limit().as_secs()
            )),
            SessionError::Stopped(err) => err,
        }
    }
}

/// Lettre may see EOF from the relay's deadline before the caller's own wait times out.
/// A positive or negative SMTP reply already received still decides the outcome.
fn send_via_relay(
    transport: &lettre::SmtpTransport,
    relay: &crate::relay::Relay,
    payload: &Payload,
) -> Result<(), SessionError> {
    match payload.send(transport) {
        Err(err) if relay.deadline_reached() && err.status().is_none() && !not_reached(&err) => {
            Err(SessionError::Deadline)
        }
        sent => sent.map_err(SessionError::Smtp),
    }
}

/// Run one SMTP session on a thread of its own, through its relay ([`SmtpSession::open`]), waiting for it until
/// `deadline`. At the deadline the relay closes the session's sockets, so its thread ends with a failed read; a
/// session past the deadline is an error with no SMTP answer, so its outcome is uncertain: the message may have gone.
fn send_within(
    session: &SmtpSession,
    payload: &Arc<Payload>,
    deadline: std::time::Instant,
) -> Result<(), SessionError> {
    let (transport, relay) = session.open(deadline).map_err(SessionError::Stopped)?;
    let (done, result) = std::sync::mpsc::sync_channel(1);
    let payload = Arc::clone(payload);
    std::thread::Builder::new()
        .name("smtp-session".to_string())
        .spawn(move || {
            let _ = done.send(send_via_relay(&transport, &relay, &payload));
            // the session's end shuts the relay, which ends its thread
            drop(relay);
        })
        .map_err(|err| SessionError::Stopped(Error::new(format!("could not start the SMTP session: {err}"))))?;
    let wait = deadline.saturating_duration_since(std::time::Instant::now());
    match result.recv_timeout(wait) {
        Ok(sent) => sent,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(SessionError::Deadline),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(SessionError::Stopped(Error::new(
            "The SMTP session stopped before its end; the message may have been sent",
        ))),
    }
}

/// Send `payload` through `server` within [`SMTP_SESSION_LIMIT`]. Authentication refusal happens before SMTP accepts
/// the message, so only that failure is safe to retry.
fn smtp_send_retry(
    facade: &EntityFacade,
    server: &EntityValue,
    timeout: Option<Duration>,
    payload: Payload,
) -> Result<(), Error> {
    let deadline = std::time::Instant::now() + session_limit();
    let payload = Arc::new(payload);
    let auth = smtp_auth(facade, server, None)?;
    let session = smtp_transport(server, &auth, timeout)?;
    match send_within(&session, &payload, deadline) {
        Ok(()) => Ok(()),
        Err(SessionError::Smtp(err)) if matches!(auth, SmtpAuth::OAuth(..)) && smtp_auth_refused(&err) => {
            let SmtpAuth::OAuth(_, rejected) = &auth else {
                unreachable!()
            };
            let fresh = smtp_auth(facade, server, Some(rejected))?;
            if matches!(&fresh, SmtpAuth::OAuth(_, token) if token == rejected) {
                return Err(SessionError::Smtp(err).into());
            }
            let session = smtp_transport(server, &fresh, timeout)?;
            send_within(&session, &payload, deadline).map_err(Error::from)
        }
        Err(err) => Err(err.into()),
    }
}

/// The `deliveryOutcome` of a send through `server` that failed with `error`: through the edge node it was not queued
/// (not paired, the kind not listed), so nothing was sent and it is retryable; else as [`smtp_delivery_outcome`].
fn delivery_outcome(server: &EntityValue, error: &Error) -> &'static str {
    if super::edge_mail::is_edge_host(&field_text(server, "smtpHost")) || refused_before_connecting(server, error) {
        "retryable"
    } else {
        smtp_delivery_outcome(error)
    }
}

/// [`smtp_transport`] refused the server before any connection (it is disabled until a test of it passes, or it may not
/// use the private network and its address is internal or was not found, or it is not on the deployer's list): nothing
/// was sent, so the message is tried again once the server is tested or allowed, never left as possibly sent.
fn refused_before_connecting(server: &EntityValue, error: &Error) -> bool {
    let text = error.to_string();
    (field_text(server, "disabled") == "Y" && text.contains(DISABLED_SERVER))
        || text.contains(INTERNAL_SERVER)
        || text.contains(LIST_SETTING)
        || (private_network_denied(server) && text.contains(SERVER_NOT_FOUND))
        || text.contains(SERVER_NOT_REACHED)
}

const DISABLED_SERVER: &str = "is disabled until a test of it passes";
/// The setting a refusal by the deployer's list names (`moqui_lib::net::outbound_refusal`).
const LIST_SETTING: &str = "resource-facade@outbound-hosts";
pub(super) const INTERNAL_SERVER: &str = "is an internal address, which this server may not use";
const SERVER_NOT_FOUND: &str = "could not be looked up";
/// A session's server not reached: not resolved or not connected to, before any command ([`SmtpSession::open`]).
const SERVER_NOT_REACHED: &str = "could not be reached";
/// How long a connection takes at most when the server row sets no timeout: lettre's own default.
const SMTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(60);

/// Whether a server row's connections reach public addresses only: its `allowPrivateNetwork` N, or anything but Y on a
/// production instance (`moqui_core::outbound::deny_private_network`): SMTP, IMAP and POP alike. A mail account's
/// server is never given Y by the account's own services, so on production it reaches no internal address unless an
/// administrator allows it (SEC-MAIL-02).
pub(super) fn private_network_denied(server: &EntityValue) -> bool {
    moqui_core::outbound::deny_private_network(&field_text(server, "allowPrivateNetwork"))
}

/// An explicit SMTP rejection may be retried or treated as permanent, and so may a server that was not reached
/// (refused, not resolved, the connect timed out): nothing was sent. A connection lost after
/// it was made is ambiguous: the provider may already have accepted DATA, so a caller must not automatically send it
/// again.
fn smtp_delivery_outcome(error: &Error) -> &'static str {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(source) = current {
        if let Some(smtp) = source.downcast_ref::<lettre::transport::smtp::Error>() {
            return if smtp.is_transient() || not_reached(smtp) {
                "retryable"
            } else if smtp.is_permanent() {
                "permanent"
            } else {
                "uncertain"
            };
        }
        current = source.source();
    }
    "uncertain"
}

/// The server was not reached: lettre's connection error, which it raises only while it resolves the name and
/// connects, before a command is sent (a TLS handshake that fails is its network error, left uncertain). lettre has no
/// test for it but its text, which `a_server_not_reached_is_retryable` pins.
fn not_reached(error: &lettre::transport::smtp::Error) -> bool {
    error.to_string().starts_with("Connection error")
}

/// How SMTP signs in: not at all (no `mailUsername`), with the password, or for an EatOAuth2 server with XOAUTH2 and
/// an access token (user and token).
enum SmtpAuth {
    None,
    Password(String, String),
    #[cfg_attr(not(feature = "imap"), allow(dead_code))]
    OAuth(String, String),
}

/// The user SMTP signs in as: `smtpUsername` when the server has its own SMTP sign-in, else `mailUsername`.
pub(super) fn smtp_user(server: &EntityValue) -> String {
    let own = field_text(server, "smtpUsername");
    if own.trim().is_empty() {
        field_text(server, "mailUsername")
    } else {
        own
    }
}

/// The SMTP password: with an SMTP user of its own only `smtpPassword`, else `mailPassword`. Never the store's password
/// for another user: `update#EmailAccount` clears `smtpPassword` when the SMTP side moves, and the store's password
/// would otherwise go to the new SMTP host (plans/archive/Security-Review-Medium.md SEC-MAIL-84).
///
/// # Errors
///
/// The password could not be decrypted.
pub(super) fn smtp_password(server: &EntityValue) -> Result<String, LibError> {
    let name = if field_text(server, "smtpUsername").trim().is_empty() {
        "mailPassword"
    } else {
        "smtpPassword"
    };
    Ok(server.secret_text(name)?.unwrap_or_default())
}

/// The SMTP sign-in of a server row ([`smtp_user`]); for EatOAuth2 a current access token (`rejected` is one the
/// server just refused). The provider sign-in is part of `imap`; a build without it refuses an EatOAuth2 server.
#[cfg_attr(not(feature = "imap"), allow(unused_variables))]
fn smtp_auth(facade: &EntityFacade, server: &EntityValue, rejected: Option<&str>) -> Result<SmtpAuth, Error> {
    let user = smtp_user(server);
    if field_text(server, "authTypeEnumId") == "EatOAuth2" {
        #[cfg(feature = "imap")]
        {
            let token = super::oauth::access_token(facade, &field_text(server, "emailServerId"), rejected)
                .map_err(|err| Error::new(err.to_string()))?;
            return Ok(SmtpAuth::OAuth(user, token));
        }
        #[cfg(not(feature = "imap"))]
        return Err(Error::new(
            "the OAuth sign-in of mail accounts (imap) is not built into this host",
        ));
    }
    if user.is_empty() {
        return Ok(SmtpAuth::None);
    }
    Ok(SmtpAuth::Password(user, smtp_password(server)?))
}

/// A refusal of the sign-in: 530, 534, 535 or 454, or Gmail's XOAUTH2 error challenge, which lettre cannot answer.
fn smtp_auth_refused(err: &lettre::transport::smtp::Error) -> bool {
    let code = err.status().map(u16::from);
    matches!(code, Some(454 | 530 | 534 | 535)) || (code.is_none() && err.to_string().contains("challenge"))
}

/// An SMTP session of a server row, checked and ready to open ([`smtp_transport`]): where it connects and how it signs
/// in. Nothing is connected until [`SmtpSession::open`].
struct SmtpSession {
    host: String,
    /// What is connected to: the address found for a server that may not use the private network, else the host.
    connect_host: String,
    port: u16,
    tls: Option<lettre::transport::smtp::client::Tls>,
    timeout: Option<Duration>,
    credentials: Option<(
        lettre::transport::smtp::authentication::Credentials,
        Vec<lettre::transport::smtp::authentication::Mechanism>,
    )>,
}

impl SmtpSession {
    /// Connect to the server through a relay that ends the session at `deadline` and once the server has sent more
    /// than `relay::MAX_REPLIES` bytes (SEC-MAIL-83): lettre reads a reply line to its end with a timeout of one read,
    /// so a server that sends a byte now and then, or a line with no end, would hold the session's thread or fill its
    /// memory. TLS is to the server's name, through the relay.
    ///
    /// # Errors
    ///
    /// The server was not resolved or not connected to ([`SERVER_NOT_REACHED`]: nothing was sent).
    fn open(&self, deadline: std::time::Instant) -> Result<(lettre::SmtpTransport, crate::relay::Relay), Error> {
        let not_reached = |why: String| Error::new(format!("{}:{} {SERVER_NOT_REACHED}: {why}", self.host, self.port));
        let addresses: Vec<std::net::SocketAddr> = match self.connect_host.parse::<std::net::IpAddr>() {
            Ok(ip) => vec![std::net::SocketAddr::new(ip, self.port)],
            Err(_) => moqui_lib::net::non_link_local_addresses(&self.connect_host, self.port)
                .map_err(|err| not_reached(err.to_string()))?,
        };
        let relay = crate::relay::Relay::start(
            &addresses,
            self.timeout.unwrap_or(SMTP_CONNECT_TIMEOUT),
            deadline,
            crate::relay::MAX_REPLIES,
            &format!("{}:{}", self.host, self.port),
        )
        .map_err(not_reached)?;
        let mut builder =
            lettre::SmtpTransport::builder_dangerous(relay.local.ip().to_string()).port(relay.local.port());
        if let Some(tls) = &self.tls {
            builder = builder.tls(tls.clone());
        }
        if self.timeout.is_some() {
            builder = builder.timeout(self.timeout);
        }
        if let Some((credentials, mechanisms)) = &self.credentials {
            builder = builder.credentials(credentials.clone());
            if !mechanisms.is_empty() {
                builder = builder.authentication(mechanisms.clone());
            }
        }
        Ok((builder.build(), relay))
    }
}

/// The SMTP session of a server row, signing in as `auth` says. `timeout` replaces lettre's default of a minute.
fn smtp_transport(server: &EntityValue, auth: &SmtpAuth, timeout: Option<Duration>) -> Result<SmtpSession, Error> {
    let host = field_text(server, "smtpHost");
    // Every SMTP connection starts here, so nothing reaches a mail server under the read fence.
    moqui_core::entity::fence::check_effect(moqui_core::entity::fence::Effect::Mail, &host)?;
    let port = parse_port(&field_text(server, "smtpPort"), 25)?;
    // A server an administrator disabled, or whose host, port or sign-in changed and has not passed a test since
    // (org.moqui.admin.ConfigurationServices store#Connection), sends nothing; test#EmailServer tries it all the same.
    if field_text(server, "disabled") == "Y" {
        return Err(Error::new(format!(
            "Email server {} {DISABLED_SERVER}",
            field_text(server, "emailServerId")
        )));
    }
    // A server that may not use the private network (allowPrivateNetwork N, or not Y on a production instance) is
    // looked up once here, refused when any of its addresses is internal, and connected to at the address found, so a
    // second lookup cannot answer another; TLS still verifies the host's name. Any other server is refused a link-local
    // or metadata address.
    check_listed(&host, port)?;
    let connect_host = if private_network_denied(server) {
        public_address(&host, port)?
    } else {
        not_link_local(&host, port)?;
        host.clone()
    };
    // smtpSsl is TLS from the start. Without credentials smtpStartTls upgrades when the server offers it, as Java's
    // setStartTLSEnabled (not required), so a relay without STARTTLS still takes the mail. With credentials (a
    // password or an OAuth token) STARTTLS is required whatever smtpStartTls says, so they never go out in clear text,
    // except to a server on this machine (smtp_tls_mode). All trust `email-client` `tls-ca-file` too.
    use lettre::transport::smtp::authentication::{Credentials, Mechanism};
    use lettre::transport::smtp::client::Tls;
    let tls = match smtp_tls_mode(server, !matches!(auth, SmtpAuth::None)) {
        SmtpTlsMode::Wrapper => Some(Tls::Wrapper(smtp_tls(&host)?)),
        SmtpTlsMode::Required => Some(Tls::Required(smtp_tls(&host)?)),
        SmtpTlsMode::Opportunistic => Some(Tls::Opportunistic(smtp_tls(&host)?)),
        SmtpTlsMode::None => None,
    };
    let credentials = match auth {
        SmtpAuth::None => None,
        SmtpAuth::Password(user, password) => Some((Credentials::new(user.clone(), password.clone()), Vec::new())),
        SmtpAuth::OAuth(user, token) => Some((Credentials::new(user.clone(), token.clone()), vec![Mechanism::Xoauth2])),
    };
    Ok(SmtpSession {
        host,
        connect_host,
        port,
        tls,
        timeout,
        credentials,
    })
}

/// How an SMTP session of a server row uses TLS ([`smtp_transport`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SmtpTlsMode {
    /// TLS from the start (smtpSsl).
    Wrapper,
    /// STARTTLS, and no session without it.
    Required,
    /// STARTTLS when the server offers it.
    Opportunistic,
    None,
}

/// smtpSsl is TLS from the start. A session that signs in (`signs_in`: a password or an OAuth token) requires STARTTLS
/// unless the server is on this machine; one that does not upgrades with smtpStartTls when the server offers it, and
/// stays in clear text without it (SEC-OUT-01).
fn smtp_tls_mode(server: &EntityValue, signs_in: bool) -> SmtpTlsMode {
    if field_text(server, "smtpSsl") == "Y" {
        SmtpTlsMode::Wrapper
    } else if signs_in && !loopback_host(&field_text(server, "smtpHost")) {
        SmtpTlsMode::Required
    } else if field_text(server, "smtpStartTls") == "Y" {
        SmtpTlsMode::Opportunistic
    } else {
        SmtpTlsMode::None
    }
}

/// Whether `host` is this machine: `localhost` or a loopback address, where credentials may go without TLS.
fn loopback_host(host: &str) -> bool {
    let name = host.trim().trim_start_matches('[').trim_end_matches(']');
    name.eq_ignore_ascii_case("localhost")
        || name
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// An error when `host` is not on the deployer's list (`resource-facade@outbound-hosts`), which holds for every mail
/// server's row, one that may use the private network too.
pub(super) fn check_listed(host: &str, port: u16) -> Result<(), Error> {
    moqui_lib::net::outbound_refusal(host, port, None).map_or(Ok(()), |refusal| Err(Error::new(refusal)))
}

/// An error when `host` resolves to a link-local or cloud metadata address, which no mail server connection reaches.
/// A name that does not resolve is left to the connect, which reports it.
fn not_link_local(host: &str, port: u16) -> Result<(), Error> {
    match moqui_lib::net::non_link_local_addresses(host, port) {
        Err(err) if err.to_string().contains("link-local address") => {
            Err(Error::new(format!("{host} {INTERNAL_SERVER}")))
        }
        _ => Ok(()),
    }
}

/// The address to connect to for `host`, a server that may not use the private network: an error when the name does
/// not resolve or any of its addresses is loopback, private, link-local or otherwise internal.
fn public_address(host: &str, port: u16) -> Result<String, Error> {
    let refused = || Error::new(format!("{host} {INTERNAL_SERVER}"));
    let addresses = moqui_lib::net::public_addresses(host, port).map_err(|err| {
        if err.to_string().contains("internal address") {
            refused()
        } else {
            Error::new(format!("{host} {SERVER_NOT_FOUND}"))
        }
    })?;
    addresses
        .first()
        .map(|address| address.ip().to_string())
        .ok_or_else(|| Error::new(format!("{host} has no address")))
}

pub(super) fn build_lettre(letter: &Letter) -> Result<lettre::Message, Error> {
    let from = mailbox(&letter.from_address, &letter.from_name)?;
    let mut builder = lettre::Message::builder()
        .from(from)
        .message_id(Some(letter.message_id.clone()));
    if let Some(millis) = letter.date.and_then(|millis| u64::try_from(millis).ok()) {
        builder = builder.date(std::time::UNIX_EPOCH + Duration::from_millis(millis));
    }
    // As commons-email, which sets the header only for a subject that is not empty.
    if !letter.subject.is_empty() {
        builder = builder.subject(letter.subject.clone());
    }
    if !letter.in_reply_to.trim().is_empty() {
        builder = builder.in_reply_to(letter.in_reply_to.trim().to_string());
    }
    if !letter.references.trim().is_empty() {
        builder = builder.references(letter.references.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    for (name, value) in &letter.extra_headers {
        let header = lettre::message::header::HeaderName::new_from_ascii(name.clone())
            .map_err(|err| Error::new(format!("header {name} is not valid: {err}")))?;
        builder = builder.raw_header(lettre::message::header::HeaderValue::new(header, value.clone()));
    }
    let mut recipients = Vec::new();
    for address in letter.to.iter().chain(letter.cc.iter()).chain(letter.bcc.iter()) {
        let parsed = mailbox(address, "")?;
        recipients.push(parsed.email.clone());
    }
    for address in &letter.to {
        builder = builder.to(mailbox(address, "")?);
    }
    for address in &letter.cc {
        builder = builder.cc(mailbox(address, "")?);
    }
    for address in &letter.bcc {
        builder = builder.bcc(mailbox(address, "")?);
    }
    for address in &letter.reply_to {
        builder = builder.reply_to(mailbox(address, "")?);
    }
    // a message to Bcc only says so in its To, as mail clients do (RFC 5322's empty group); its envelope is set here,
    // since lettre takes one from the To, Cc and Bcc headers and does not read a group (COM-UI-018)
    let undisclosed = letter.to.is_empty() && letter.cc.is_empty();
    if undisclosed {
        let header = lettre::message::header::HeaderName::new_from_ascii_str("To");
        builder = builder.raw_header(lettre::message::header::HeaderValue::new(
            header,
            "undisclosed-recipients:;".to_string(),
        ));
    }
    if !letter.bounce.is_empty() || undisclosed {
        let sender = if letter.bounce.is_empty() {
            mailbox(&letter.from_address, "")?.email
        } else {
            letter
                .bounce
                .trim()
                .parse()
                .map_err(|err| Error::new(format!("bounce address {} is not valid: {err}", letter.bounce)))?
        };
        let envelope =
            lettre::address::Envelope::new(Some(sender), recipients).map_err(|err| Error::new(err.to_string()))?;
        builder = builder.envelope(envelope);
    }
    let message = if letter.attachments.is_empty() && letter.inline.is_empty() {
        finish_body(builder, letter)?
    } else {
        builder
            .multipart(with_attachments(letter)?)
            .map_err(|err| Error::new(err.to_string()))?
    };
    Ok(message)
}

fn finish_body(builder: lettre::message::MessageBuilder, letter: &Letter) -> Result<lettre::Message, Error> {
    if !letter.body.is_empty() && !letter.body_text.is_empty() {
        return builder
            .multipart(lettre::message::MultiPart::alternative_plain_html(
                letter.body_text.clone(),
                letter.body.clone(),
            ))
            .map_err(|err| Error::new(err.to_string()));
    }
    if !letter.body.is_empty() {
        return builder
            .header(lettre::message::header::ContentType::TEXT_HTML)
            .body(letter.body.clone())
            .map_err(|err| Error::new(err.to_string()));
    }
    builder
        .header(lettre::message::header::ContentType::TEXT_PLAIN)
        .body(letter.body_text.clone())
        .map_err(|err| Error::new(err.to_string()))
}

fn with_attachments(letter: &Letter) -> Result<lettre::message::MultiPart, Error> {
    let mut mixed = if letter.inline.is_empty() {
        with_body(lettre::message::MultiPart::mixed(), letter)
    } else {
        // multipart/related: the body, then the parts it refers to by cid:
        let mut related = with_body(lettre::message::MultiPart::related(), letter);
        for (content_id, part) in &letter.inline {
            related = related.singlepart(
                lettre::message::Attachment::new_inline(content_id.clone())
                    .body(part.bytes.clone(), content_type(&part.content_type)),
            );
        }
        lettre::message::MultiPart::mixed().multipart(related)
    };
    for attachment in &letter.attachments {
        let part = lettre::message::Attachment::new(attachment.filename.clone())
            .body(attachment.bytes.clone(), content_type(&attachment.content_type));
        mixed = mixed.singlepart(part);
    }
    Ok(mixed)
}

/// `parts` with the body added: plain and HTML as alternatives when there are both.
fn with_body(parts: lettre::message::MultiPartBuilder, letter: &Letter) -> lettre::message::MultiPart {
    if !letter.body.is_empty() && !letter.body_text.is_empty() {
        parts.multipart(lettre::message::MultiPart::alternative_plain_html(
            letter.body_text.clone(),
            letter.body.clone(),
        ))
    } else if !letter.body.is_empty() {
        parts.singlepart(lettre::message::SinglePart::html(letter.body.clone()))
    } else {
        parts.singlepart(lettre::message::SinglePart::plain(letter.body_text.clone()))
    }
}

fn content_type(name: &str) -> lettre::message::header::ContentType {
    lettre::message::header::ContentType::parse(name).unwrap_or(lettre::message::header::ContentType::TEXT_PLAIN)
}

/// An address as Java's `addTo` takes it: `a@example.com` or `Name <a@example.com>`. A `name` given separately wins.
fn mailbox(address: &str, name: &str) -> Result<lettre::message::Mailbox, Error> {
    let address = address.trim();
    let parsed: lettre::message::Mailbox = address
        .parse()
        .map_err(|err| Error::new(format!("email address {address} is not valid: {err}")))?;
    let name = name.trim();
    if name.is_empty() {
        Ok(parsed)
    } else {
        Ok(lettre::message::Mailbox::new(Some(name.to_string()), parsed.email))
    }
}

/// A random `<hex@host>` Message-ID, the host the domain of the from address.
pub(super) fn new_message_id(from: &str) -> Result<String, Error> {
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes).map_err(|err| Error::new(format!("could not make a Message-ID: {err}")))?;
    let host = mailbox(from, "")
        .map(|parsed| parsed.email.domain().to_string())
        .ok()
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| "localhost".to_string());
    Ok(format!("<{}@{host}>", hex_encode(&bytes)))
}

#[cfg(test)]
thread_local! {
    static SINK: RefCell<Option<Rc<RefCell<Vec<Letter>>>>> = const { RefCell::new(None) };
}

/// Keep `letter` in the installed test sink, if any: this thread's, else the shared one.
#[cfg(test)]
fn push_sink(letter: &Letter) -> bool {
    let kept = SINK.with(|slot| {
        let Some(sink) = slot.borrow().clone() else {
            return false;
        };
        sink.borrow_mut().push(letter.clone());
        true
    });
    kept || push_shared_sink(letter)
}

/// The sink of [`SharedSinkGuard`], for a send on a service worker thread.
#[cfg(test)]
static SHARED_SINK: std::sync::Mutex<Option<Arc<std::sync::Mutex<Vec<Letter>>>>> = std::sync::Mutex::new(None);

#[cfg(test)]
fn push_shared_sink(letter: &Letter) -> bool {
    let shared = lock(&SHARED_SINK).clone();
    let Some(shared) = shared else {
        return false;
    };
    lock(&shared).push(letter.clone());
    true
}

/// The test sink: while installed, a send on this thread is kept here instead of going to SMTP.
#[cfg(test)]
pub(crate) struct SinkGuard {
    previous: Option<Rc<RefCell<Vec<Letter>>>>,
    current: Rc<RefCell<Vec<Letter>>>,
}

/// A mail the sink kept, with the MIME text lettre would send.
#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct SentMail {
    pub subject: String,
    pub to: Vec<String>,
    pub body: String,
    pub body_text: String,
    /// File name, content type and bytes.
    pub attachments: Vec<(String, String, Vec<u8>)>,
    pub mime: String,
}

#[cfg(test)]
impl SinkGuard {
    pub(crate) fn install() -> Self {
        let current = Rc::new(RefCell::new(Vec::new()));
        let previous = SINK.with(|slot| slot.borrow_mut().replace(Rc::clone(&current)));
        Self { previous, current }
    }

    fn messages(&self) -> Vec<Letter> {
        self.current.borrow().clone()
    }

    pub(crate) fn sent(&self) -> Vec<SentMail> {
        self.messages().into_iter().map(sent_mail).collect()
    }
}

#[cfg(test)]
fn sent_mail(letter: Letter) -> SentMail {
    SentMail {
        mime: build_lettre(&letter)
            .map(|message| String::from_utf8_lossy(&message.formatted()).into_owned())
            .unwrap_or_else(|err| format!("not a message: {err}")),
        subject: letter.subject,
        to: letter.to,
        body: letter.body,
        body_text: letter.body_text,
        attachments: letter
            .attachments
            .into_iter()
            .map(|part| (part.filename, part.content_type, part.bytes))
            .collect(),
    }
}

/// A test sink for sends on any thread that has no [`SinkGuard`] of its own, so mail an async
/// service sends from a worker is kept. One is installed at a time; a second waits.
#[cfg(test)]
pub(crate) struct SharedSinkGuard {
    current: Arc<std::sync::Mutex<Vec<Letter>>>,
    _turn: moqui_lib::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl SharedSinkGuard {
    pub(crate) fn install() -> Self {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let turn = lock(&TURN);
        let current = Arc::new(std::sync::Mutex::new(Vec::new()));
        *lock(&SHARED_SINK) = Some(Arc::clone(&current));
        Self { current, _turn: turn }
    }

    /// The mail kept so far to `address`.
    pub(crate) fn sent_to(&self, address: &str) -> Vec<SentMail> {
        let letters = lock(&self.current).clone();
        letters
            .into_iter()
            .filter(|letter| letter.to.iter().any(|to| to == address))
            .map(sent_mail)
            .collect()
    }

    /// Wait up to `timeout` for mail to `address`, as a worker sends it after the caller returns.
    pub(crate) fn wait_for(&self, address: &str, timeout: Duration) -> Vec<SentMail> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let sent = self.sent_to(address);
            if !sent.is_empty() || std::time::Instant::now() > deadline {
                return sent;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
impl Drop for SharedSinkGuard {
    fn drop(&mut self) {
        *lock(&SHARED_SINK) = None;
    }
}

#[cfg(test)]
impl Drop for SinkGuard {
    fn drop(&mut self) {
        SINK.with(|slot| *slot.borrow_mut() = self.previous.take());
    }
}

/// One step of `test#EmailServer`: its name, whether it worked, and what it found or why it failed.
pub(super) struct TestStep {
    step: &'static str,
    ok: bool,
    message: String,
}

impl TestStep {
    pub(super) fn passed(step: &'static str, message: String) -> Self {
        Self {
            step,
            ok: true,
            message,
        }
    }

    pub(super) fn failed(step: &'static str, message: String) -> Self {
        Self {
            step,
            ok: false,
            message,
        }
    }
}

/// `test#EmailServer`: whether a server's settings work, step by step, for the mail account wizard. SMTP connects,
/// upgrades to TLS as configured and signs in (then QUIT); the store connects and signs in, and IMAP lists its folders
/// with their special-use attributes and the folder kind each maps to. Each step is `{step, ok, message}`; a step that
/// fails ends its protocol's steps, and the other protocol is still tried. Nothing is changed.
pub(super) fn test_server(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if facade.sim_active() {
        return fail("Email server test is disabled in LLM sim session");
    }
    moqui_core::entity::fence::check_effect(moqui_core::entity::fence::Effect::Mail, "test#EmailServer")?;
    let server_id = param_text(parameters, "emailServerId");
    let Some(mut server) = find_one(facade, SERVER, "emailServerId", &server_id)? else {
        return fail(format!("No EmailServer found for ID [{server_id}]"));
    };
    // a server that is disabled until a test of it passes is tried all the same: this is the test
    server.set("disabled", Value::Null);
    // an SMTP sign-in to try before it is stored: smtpUsername as given (empty for the store's), smtpPassword when given
    if let Some(user) = parameters.get("smtpUsername").filter(|value| !value.is_null()) {
        server.set("smtpUsername", Value::string(to_plain_string(user).trim()));
    }
    let password = param_text(parameters, "smtpPassword");
    if !password.is_empty() {
        server.set("smtpPassword", Value::string(password));
    }
    let wanted = |name: &str| match parameters.get(name) {
        Some(Value::Bool(flag)) => *flag,
        Some(value) if !is_empty(value) => {
            !matches!(to_plain_string(value).to_ascii_lowercase().as_str(), "false" | "n")
        }
        _ => true,
    };
    let mut steps = Vec::new();
    #[cfg_attr(not(feature = "imap"), allow(unused_mut))]
    let mut folders = Vec::new();
    if wanted("testSmtp") {
        steps.push(smtp_step(facade, &server));
    }
    if wanted("testStore") && !field_text(&server, "storeHost").is_empty() {
        #[cfg(feature = "imap")]
        super::inbound::store_steps(facade, &server, &mut steps, &mut folders);
        #[cfg(not(feature = "imap"))]
        steps.push(TestStep::failed(
            "store",
            "imap is not built into this host".to_string(),
        ));
    }
    let success = !steps.is_empty() && steps.iter().all(|step| step.ok);
    let mut out = BTreeMap::new();
    out.insert(
        "stepList".into(),
        Value::List(
            steps
                .into_iter()
                .map(|TestStep { step, ok, message }| {
                    let mut map = IndexMap::default();
                    map.insert("step".to_string(), Value::string(step));
                    map.insert("ok".to_string(), Value::Bool(ok));
                    map.insert("message".to_string(), Value::string(message));
                    Value::Map(map)
                })
                .collect(),
        ),
    );
    out.insert("folderList".into(), Value::List(folders));
    out.insert("success".into(), Value::Bool(success));
    Ok(out)
}

const TEST_TIMEOUT: Duration = Duration::from_secs(20);

fn smtp_step(facade: &EntityFacade, server: &EntityValue) -> TestStep {
    let host = field_text(server, "smtpHost");
    if host.is_empty() {
        return TestStep::failed("smtp", "The server has no SMTP host".to_string());
    }
    if super::edge_mail::is_edge_host(&host) {
        return TestStep::passed("smtp", "Mail goes out through the edge node's queue".to_string());
    }
    let port = field_text(server, "smtpPort");
    let place = if port.is_empty() {
        host.clone()
    } else {
        format!("{host}:{port}")
    };
    let connect = |auth: &SmtpAuth| {
        smtp_transport(server, auth, Some(TEST_TIMEOUT))
            .and_then(|session| session.open(std::time::Instant::now() + session_limit()))
            .and_then(|(transport, _relay)| transport.test_connection().map_err(|err| Error::new(err.to_string())))
    };
    let checked = require_host(&host)
        .and_then(|()| smtp_auth(facade, server, None))
        .and_then(|auth| match (connect(&auth), &auth) {
            // an access token refused: once more with a new one, as a send does
            (Err(_), SmtpAuth::OAuth(_, rejected)) => connect(&smtp_auth(facade, server, Some(rejected))?),
            (result, _) => result,
        });
    let user = smtp_user(server);
    match checked {
        Ok(true) if !user.is_empty() => {
            TestStep::passed("smtp", format!("Connected to {place} and signed in as {user}"))
        }
        Ok(true) => TestStep::passed("smtp", format!("Connected to {place}")),
        Ok(false) => TestStep::failed("smtp", format!("{place} closed the connection")),
        Err(err) => {
            let kind = test_failure("smtp", &place, &err.to_string(), &[]);
            TestStep::failed("smtp", format!("SMTP {place}: {kind}"))
        }
    }
}

/// What a failed step of `test#EmailServer` tells its caller: this server's own refusals as they are (an address or
/// host it may not use, a sign-in it does not send in clear text), and anything the peer answered or the network did as
/// one of a fixed list of kinds, so the test does not map the network or read another service's banner (SEC-MAIL-02).
/// The whole text goes to the log.
pub(super) fn test_failure(step: &str, place: &str, text: &str, own: &[String]) -> String {
    shown_failure(step, place, text, own, test_failure_kind(text))
}

/// [`test_failure`] for a step whose sign-in the server refused (`SyncFailure::Auth`): that kind whatever words its
/// text holds, so a refused password is never shown as a refused connection or a TLS failure (COM-UI-040).
#[cfg_attr(not(feature = "imap"), allow(dead_code))]
pub(super) fn sign_in_failure(step: &str, place: &str, text: &str, own: &[String]) -> String {
    shown_failure(step, place, text, own, SIGN_IN_REFUSED)
}

/// The kind a refused sign-in is shown as. basic-comms' `test#MailAccount` matches this phrase for its advice.
const SIGN_IN_REFUSED: &str = "the sign-in was refused";

fn shown_failure(step: &str, place: &str, text: &str, own: &[String], kind: &str) -> String {
    tracing::info!(step, place, error = text, "email server test step failed");
    // a refusal of this server's own, such as a store with no TLS it will not sign in to, with how to allow it
    if let Some(own) = own.iter().find(|own| text.contains(own.as_str())) {
        return own.clone();
    }
    // the server's response code, one of a fixed list, is a word the user can act on; its free text is not shown
    match response_code(text) {
        Some(code) => format!("{kind} ({code})"),
        None => kind.to_string(),
    }
}

/// The IMAP response codes (RFC 3501, RFC 5530) a failure may name to its user: each a fixed word, so the server's own
/// text never reaches them (SEC-MAIL-94).
const RESPONSE_CODES: [&str; 14] = [
    "ALERT",
    "AUTHENTICATIONFAILED",
    "AUTHORIZATIONFAILED",
    "EXPIRED",
    "PRIVACYREQUIRED",
    "CONTACTADMIN",
    "NOPERM",
    "INUSE",
    "LIMIT",
    "OVERQUOTA",
    "UNAVAILABLE",
    "SERVERBUG",
    "CLIENTBUG",
    "CANNOT",
];

/// The first bracketed response code of `text` that is one of [`RESPONSE_CODES`], or none.
pub(super) fn response_code(text: &str) -> Option<&'static str> {
    text.split('[').skip(1).find_map(|rest| {
        let word = rest.split([']', ' ']).next().unwrap_or_default();
        RESPONSE_CODES
            .iter()
            .copied()
            .find(|code| code.eq_ignore_ascii_case(word))
    })
}

pub(super) fn test_failure_kind(text: &str) -> &'static str {
    // the words are read without the host names, so a host named ssl.example.com is not a TLS failure (COM-UI-040)
    let lower = without_host_names(&text.to_ascii_lowercase());
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let code = response_code(text);
    if matches!(code, Some("UNAVAILABLE" | "SERVERBUG")) {
        return "the mail server is not available now";
    }
    if matches!(code, Some("AUTHENTICATIONFAILED" | "AUTHORIZATIONFAILED" | "EXPIRED")) {
        return SIGN_IN_REFUSED;
    }
    // a refused sign-in says "refused" too (the POP3 and IMAP texts of SyncFailure::Auth), and an SMTP reply code of a
    // refused sign-in comes with other words: read them before the network words (COM-UI-040). Not 530, which is also
    // "Must issue a STARTTLS command first", a TLS failure; a 530 that asks for a sign-in is one by its words below.
    if has(&["refused the sign-in", "authentication failed", "(535)", "(534)"]) {
        return SIGN_IN_REFUSED;
    }
    if has(&["allowed-hosts"]) {
        "the host is not in email-client allowed-hosts"
    } else if text.contains(LIST_SETTING) {
        "the host is not in resource-facade outbound-hosts"
    } else if lower.contains(INTERNAL_SERVER) || has(&["link-local address", "internal address"]) {
        "the host is an internal address, which this server may not use"
    } else if has(&["resolve", "looked up", "lookup", "not known", "no address"]) {
        "the host name was not found"
    } else if has(&["tls", "certificate", "handshake", "ssl"]) {
        "TLS failed"
    } else if has(&["refused", "unreachable", "reset by peer"]) {
        "the connection was refused"
    } else if has(&["timed out", "timeout", "would block"]) {
        "the connection timed out"
    } else if has(&[
        "auth",
        "login",
        "credential",
        "password",
        "535",
        "534",
        "530",
        "454",
        "invalid",
    ]) {
        SIGN_IN_REFUSED
    } else {
        "the server did not answer as a mail server"
    }
}

/// `lower` without the words that are host names (a dot and a letter, such as `ssl.example.com:995`), whose parts would
/// otherwise read as what went wrong.
fn without_host_names(lower: &str) -> String {
    let words: Vec<&str> = lower.split_whitespace().filter(|word| !is_host_name(word)).collect();
    words.join(" ")
}

fn is_host_name(word: &str) -> bool {
    let name = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    name.contains('.')
        && name.chars().any(|c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
}

/// The certificates of the PEM file `email-client` `tls-ca-file` names, for a mail server with its own CA. Empty when
/// unset.
pub(super) fn extra_ca_certificates() -> Result<Vec<rustls::pki_types::CertificateDer<'static>>, Error> {
    use rustls::pki_types::pem::PemObject;
    let location = super::client_setting("tls-ca-file");
    if location.trim().is_empty() {
        return Ok(Vec::new());
    }
    let pem = std::fs::read(location.trim())
        .map_err(|err| Error::new(format!("could not read tls-ca-file {location}: {err}")))?;
    rustls::pki_types::CertificateDer::pem_slice_iter(&pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| Error::new(format!("tls-ca-file {location} is not PEM certificates: {err}")))
}

fn smtp_tls(host: &str) -> Result<lettre::transport::smtp::client::TlsParameters, Error> {
    let mut builder = lettre::transport::smtp::client::TlsParameters::builder(host.to_string());
    for der in extra_ca_certificates()? {
        let certificate = lettre::transport::smtp::client::Certificate::from_der(der.to_vec())
            .map_err(|err| Error::new(err.to_string()))?;
        builder = builder.add_root_certificate(certificate);
    }
    builder.build().map_err(|err| Error::new(err.to_string()))
}

/// Whether the caller may send a stored message (SEC-MAIL-64): internal work (authorization disabled: the queue, its
/// retries, the mail client's delivery) sends any; a user sends system mail (no `emailAccountId`) that is Ready or
/// Bounced, or any as an administrator (ADMIN, the message page's Resend), and a mail client account's message that is
/// Ready or Bounced only with send level on that account (`get#EmailAccountAccess` `canSend`, as the mail client's own
/// send asks). So another user's Sent mail, a received message, or old system mail is not sent again by a caller.
fn may_send(message: &EntityValue) -> Result<bool, LibError> {
    if ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false) {
        return Ok(true);
    }
    let status = field_text(message, "statusId");
    let ready = status == "ES_READY" || status == "ES_BOUNCED";
    let account_id = field_text(message, "emailAccountId");
    if account_id.is_empty() {
        return Ok(ready || moqui_core::user::is_in_group("ADMIN").unwrap_or(false));
    }
    if !ready {
        return Ok(false);
    }
    let access_in = BTreeMap::from([("emailAccountId".to_string(), Value::string(&account_id))]);
    let access = moqui_core::service::sync("org.moqui.mail.EmailClientServices.get#EmailAccountAccess", &access_in)
        .map_err(|err| LibError::new(err.message()))?;
    if moqui_core::service::util::has_error() {
        return Ok(false);
    }
    Ok(match access.get("account") {
        Some(Value::Map(account)) => account
            .get("canSend")
            .is_some_and(|value| to_plain_string(value) == "true"),
        _ => false,
    })
}

pub(super) fn find_one(
    facade: &EntityFacade,
    entity: &str,
    field: &str,
    value: &str,
) -> Result<Option<EntityValue>, LibError> {
    if value.is_empty() {
        return Ok(None);
    }
    facade.find(entity)?.eq(field, Value::string(value)).one()
}

fn body_parameters(parameters: &BTreeMap<String, Value>) -> Option<&moqui_lib::object::ValueMap> {
    match parameters.get("bodyParameters") {
        Some(Value::Map(map)) => Some(map),
        _ => None,
    }
}

fn set_text(row: &mut EntityValue, name: &str, value: &str) {
    if !value.is_empty() {
        row.set(name, Value::string(value));
    }
}

fn merge_lists(given: &str, template: &str) -> String {
    if !given.is_empty() {
        if template.is_empty() {
            given.to_string()
        } else {
            format!("{given},{template}")
        }
    } else {
        template.to_string()
    }
}

/// The addresses of a comma separated list. A comma inside quotes or `<>` does not split, where Java splits on
/// every comma and so breaks `"Doe, Jane" <jane@example.com>` in two; an empty item is left out.
pub(super) fn split_addresses(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut angle = 0i32;
    let mut quote = false;
    for ch in value.chars() {
        match ch {
            '"' => quote = !quote,
            '<' if !quote => angle += 1,
            '>' if !quote && angle > 0 => angle -= 1,
            ',' if !quote && angle == 0 => {
                let trimmed = current.trim().to_string();
                if !trimmed.is_empty() {
                    out.push(trimmed);
                }
                current.clear();
                continue;
            }
            _ => {}
        }
        current.push(ch);
    }
    let trimmed = current.trim().to_string();
    if !trimmed.is_empty() {
        out.push(trimmed);
    }
    out
}

pub(super) fn parse_port(text: &str, default: u16) -> Result<u16, Error> {
    if text.trim().is_empty() {
        return Ok(default);
    }
    text.trim()
        .parse()
        .map_err(|_| Error::new(format!("port {text} is not a number")))
}

fn ids(email_message_id: &str, message_id: &str) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    if !email_message_id.is_empty() {
        out.insert("emailMessageId".into(), Value::string(email_message_id));
    }
    if !message_id.is_empty() {
        out.insert("messageId".into(), Value::string(message_id));
    }
    out
}

pub(super) fn fail(text: impl std::fmt::Display) -> Result<BTreeMap<String, Value>, LibError> {
    note_error(text);
    Ok(BTreeMap::new())
}

pub(super) fn note_error(text: impl std::fmt::Display) {
    let text = text.to_string();
    ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
}

/// A failure, not a refusal: the mail server did not answer or the store failed, so a web answer with it is a 500 that
/// a client tries again (mr-moqui MD5-5). Only the inbound and sync paths, which the `imap` feature builds, call it.
#[cfg(feature = "imap")]
pub(super) fn note_fault(text: impl std::fmt::Display) {
    let text = text.to_string();
    ExecutionContext::with_current(|ctx| ctx.message().add_fault(text));
}

pub(super) fn note_message(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ctx| ctx.message().add_message(text));
}

#[cfg(test)]
#[path = "implementation_tests.rs"]
mod tests;
