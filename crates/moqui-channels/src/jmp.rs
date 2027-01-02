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

//! A JMP personal number (plans/archive/JMP-Chat.md §4.3, J3): a `ChatBridge` of type `CbtSms` with adapter `sms-jmp`, one a
//! number, whose texts are XMPP messages between the number's JID on this server (`+15551234567@<domain>`, which the
//! person registers at JMP by `change jabber id`) and the outside numbers' JIDs at JMP's gateway
//! (`+15557654321@cheogram.com`), over federation (`moqui_core::comms::XmppLink`, the host's s2s).
//!
//! - **Config** (`configJson`): `number` (E.164, the bridge's one `PhoneNumber`), `gateway` (`cheogram.com`), and the SMS
//!   core's limits (`maxTextLength`, `maxMediaCount`, `maxMediaBytes`, `maxInboundMediaBytes`, `allowInternalAddresses`).
//! - **In** ([`receive_jmp_stanza`], `org.moqui.call.SmsServices.receive#JmpStanza`, the host's federation router for a
//!   number's JID): only from the gateway's domain (the stream authenticated it). A message from an outside number is
//!   the SMS core's text (its pair room, keywords, the spam judge, `ingest#Event` under the bridge's mark), its file
//!   links (XEP-0066) the text's media, a group text's other numbers from its XEP-0033 addresses; a receipt (XEP-0184)
//!   marks the delivery it answers, and an error answering a sent text (`type='error'`, its id the delivery's) fails
//!   it with its condition; a message from the gateway itself (JMP's bot) goes to the number's bot room.
//! - **Out** ([`JmpAdapter::deliver`]): the SMS core's preflight (`check#SmsSend`: grants, limits, opt-out), then a
//!   `chat` message from the number's JID asking for a receipt, each file after it as a link to its signed URL. Group
//!   texts are not sent yet (their form at JMP is J0's to settle). The bot room's messages go to the gateway.
//! - **No automation** (D-J6): the rules are the framework's (Voice.js, Sms.js, store#Bridge): never the system's text
//!   sender, no rooms' text members, no system texts.

use std::collections::BTreeMap;
use std::time::Duration;

use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::{
    BridgeInfo, Capabilities, ChatBridgeAdapter, DeliveryOutcome, DeliveryRequest, Encryption, FetchedMedia,
};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::Value as Json;

use moqui_core::extension::RustServiceFn;

use crate::sms::events::{self, Handover};
use crate::sms::{preflight, Defaults, Inbound, InboundMedia, Receipt, ReceiptStatus, Settings, SmsEvent};

/// The adapter's name, which a `ChatBridge` row names.
pub const ADAPTER: &str = "sms-jmp";
/// JMP's gateway, where the outside numbers' JIDs are.
pub const DEFAULT_GATEWAY: &str = "cheogram.com";
/// The bot room's `externalRoomId`: the conversation with the gateway itself (JMP's bot).
pub const BOT_ROOM: &str = "bot";

const DEFAULTS: Defaults = Defaults {
    api_base_url: "",
    max_text_length: 10_000,
    max_media_count: 10,
    max_media_bytes: 20 * 1024 * 1024,
    max_inbound_media_bytes: 20 * 1024 * 1024,
};

/// The longest a file fetch may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);

/// The adapter of a JMP number's bridge.
#[derive(Default)]
pub struct JmpAdapter;

/// A bridge's number and gateway, from its config.
pub(crate) struct Account {
    pub(crate) number: String,
    pub(crate) gateway: String,
}

impl Account {
    pub(crate) fn of(bridge: &BridgeInfo) -> Result<Account, String> {
        let text = |key: &str| {
            bridge
                .config
                .get(key)
                .and_then(Json::as_str)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let number = text("number");
        if !number.starts_with('+') || number.len() < 8 || !number[1..].bytes().all(|b| b.is_ascii_digit()) {
            return Err("a JMP bridge's config names its number in E.164 (+15551234567)".to_string());
        }
        let gateway = match text("gateway").to_lowercase() {
            gateway if gateway.is_empty() => DEFAULT_GATEWAY.to_string(),
            gateway => gateway,
        };
        Ok(Account { number, gateway })
    }
}

fn settings(bridge: &BridgeInfo) -> Settings {
    Settings::of(&bridge.config, &DEFAULTS)
}

/// This server's XMPP domain, the numbers' JIDs' domain; empty while XMPP is off.
fn local_domain() -> String {
    moqui_core::comms::xmpp_domain_by(&moqui_core::context::conf_env::setting)
        .unwrap_or_default()
        .to_lowercase()
}

/// `text` escaped for XML text and attribute values.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // the characters XML 1.0 refuses
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// A `chat` message from `from` to `to` with `id`: its text, or a file's link (the body the link, XEP-0066), asking for
/// a receipt (XEP-0184).
pub(crate) fn message_xml(id: &str, from: &str, to: &str, body: &str, link: bool) -> String {
    let oob = if link {
        format!("<x xmlns='jabber:x:oob'><url>{}</url></x>", escape(body))
    } else {
        String::new()
    };
    format!(
        "<message xmlns='jabber:client' type='chat' id='{}' from='{}' to='{}'><body>{}</body>{oob}<request xmlns='urn:xmpp:receipts'/></message>",
        escape(id),
        escape(from),
        escape(to),
        escape(body)
    )
}

/// The signed URLs of the files of the event `request` sends (`XmppServices.get#BridgeAttachmentUrls`).
fn file_links(request: &DeliveryRequest) -> Result<Vec<String>, String> {
    let parameters = BTreeMap::from([
        ("chatRoomId".to_string(), Value::string(&request.chat_room_id)),
        ("eventSeq".to_string(), Value::I64(request.event_seq)),
    ]);
    let out = crate::call("org.moqui.chat.XmppServices.get#BridgeAttachmentUrls", parameters)?;
    Ok(match out.get("urlList") {
        Some(Value::List(urls)) => urls.iter().filter_map(|url| url.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    })
}

/// Send `stanzas` through the host's federation; the first one's id is the delivery's.
fn send_all(stanzas: &[String], id: &str) -> DeliveryOutcome {
    let Some(link) = moqui_core::comms::xmpp_link() else {
        return DeliveryOutcome::Retry {
            error: "XMPP federation is off (xmpp-server@s2s-enabled)".to_string(),
            not_connected: true,
        };
    };
    for stanza in stanzas {
        if let Err(error) = link.send(stanza) {
            return DeliveryOutcome::Retry {
                error,
                not_connected: false,
            };
        }
    }
    DeliveryOutcome::Accepted {
        remote_event_id: id.to_string(),
    }
}

impl ChatBridgeAdapter for JmpAdapter {
    fn name(&self) -> &str {
        ADAPTER
    }

    fn capabilities(&self, bridge: &BridgeInfo) -> Capabilities {
        capabilities(bridge)
    }

    fn start(&self, bridge: &BridgeInfo) -> Result<(), String> {
        Account::of(bridge).map(|_| ())
    }

    fn deliver(&self, bridge: &BridgeInfo, request: &DeliveryRequest) -> DeliveryOutcome {
        let account = match Account::of(bridge) {
            Ok(account) => account,
            Err(error) => {
                return DeliveryOutcome::Failed {
                    reason_code: "badBridge".to_string(),
                    error,
                }
            }
        };
        let domain = local_domain();
        if domain.is_empty() {
            return DeliveryOutcome::Retry {
                error: "XMPP is off: the number has no JID".to_string(),
                not_connected: true,
            };
        }
        let from = format!("{}@{domain}", account.number);
        deliver_from(bridge, request, &account, &from, file_links, send_all)
    }

    fn fetch_media(&self, bridge: &BridgeInfo, url: &str, max_bytes: u64) -> Result<FetchedMedia, String> {
        fetch(bridge, url, max_bytes)
    }
}

/// What a JMP number's bridge supports: texts and files, no group sends yet, no end-to-end encryption.
pub(crate) fn capabilities(bridge: &BridgeInfo) -> Capabilities {
    let settings = settings(bridge);
    Capabilities {
        idempotent: false,
        sends_per_minute: 0,
        encryption: Encryption::None,
        group_max: 0,
        media_max_bytes: settings.max_media_bytes,
        ..Capabilities::default()
    }
}

/// Whether number `number` is routed to user `user_id`.
#[cfg(feature = "jmp-client")]
pub(crate) fn routed_to(facade: &EntityFacade, number: &str, user_id: &str) -> Result<bool, LibError> {
    Ok(routing_of(facade, number)?.0.is_some_and(|routed| routed == user_id))
}

/// The user number `number` is routed to, and the bridge its texts go through.
fn routing_of(facade: &EntityFacade, number: &str) -> Result<(Option<String>, Option<String>), LibError> {
    let row = facade
        .find("moqui.call.PhoneNumber")?
        .eq("phoneNumber", Value::string(number))
        .disable_authz()
        .one()?;
    let text = |name: &str| row.as_ref().and_then(|row| row.get(name)).map(to_plain_string);
    let user = text("routeId").filter(|user| !user.is_empty() && text("routeTypeEnumId").as_deref() == Some("PnrUser"));
    Ok((user, text("messagingBridgeId")))
}

/// The person JMP's bot hears on `bridge`: the user its number is routed to while the number texts through the bridge,
/// who is the bridge's owner when it has one; an empty one when there is none. None outside a context.
fn holder_of(bridge: &BridgeInfo, number: &str) -> Result<Option<String>, LibError> {
    let facade = moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().entity()).flatten();
    let Some(facade) = facade else { return Ok(None) };
    let row = facade
        .find("moqui.chat.ChatBridge")?
        .eq("chatBridgeId", Value::string(&bridge.chat_bridge_id))
        .select_field("ownerUserId")
        .disable_authz()
        .one()?;
    let owner = row
        .and_then(|row| row.get("ownerUserId").map(to_plain_string))
        .filter(|owner| !owner.is_empty());
    let (routed, texts_through) = routing_of(&facade, number)?;
    let holder = routed
        .filter(|_| texts_through.as_deref() == Some(bridge.chat_bridge_id.as_str()))
        .filter(|routed| owner.as_ref().is_none_or(|owner| owner == routed));
    Ok(Some(holder.unwrap_or_default()))
}

/// Deliver `request` of `account`'s bridge as messages from JID `from` (the number's here, or the account's elsewhere,
/// J6), each sent by `send` (stanzas, the delivery's id): the bot room's to the gateway itself, a pair room's after the
/// SMS core's checks, its files as the links `links` gives (this server's signed URLs, or the account's HTTP upload).
pub(crate) fn deliver_from(
    bridge: &BridgeInfo,
    request: &DeliveryRequest,
    account: &Account,
    from: &str,
    links: impl FnOnce(&DeliveryRequest) -> Result<Vec<String>, String>,
    send: impl FnOnce(&[String], &str) -> DeliveryOutcome,
) -> DeliveryOutcome {
    // a direct send has no delivery: its idempotency key is its own
    let id = if request.chat_bridge_delivery_id.is_empty() {
        request.idempotency_key.clone()
    } else {
        format!("moqui-{}", request.chat_bridge_delivery_id)
    };
    // the bot room: commands to JMP's bot, the gateway itself, which takes them as the number's person's
    if request.external_room_id == BOT_ROOM {
        match holder_of(bridge, &account.number) {
            Ok(holder) if holder.is_none() || holder == request.sender_user_id => {}
            Ok(_) => {
                return DeliveryOutcome::Failed {
                    reason_code: "notBridgeOwner".to_string(),
                    error: "JMP's bot hears only the person whose number it is".to_string(),
                };
            }
            Err(error) => {
                return DeliveryOutcome::Retry {
                    error: format!("the number's person was not read: {error}"),
                    not_connected: false,
                };
            }
        }
        let text = request.text.as_deref().unwrap_or("").trim();
        if text.is_empty() {
            return DeliveryOutcome::Failed {
                reason_code: "bridgeUnsupported".to_string(),
                error: "JMP's bot takes text".to_string(),
            };
        }
        return send(&[message_xml(&id, from, &account.gateway, text, false)], &id);
    }
    let settings = settings(bridge);
    preflight::deliver_checked(bridge, request, "JMP", 0, &settings, |request, _ours, theirs| {
        let Some(to) = theirs.first().map(|their| format!("{their}@{}", account.gateway)) else {
            return DeliveryOutcome::Failed {
                reason_code: "badMapping".to_string(),
                error: "no outside number".to_string(),
            };
        };
        let text = request.text.as_deref().unwrap_or("").trim().to_string();
        let links = match if request.attachments.is_empty() {
            Ok(Vec::new())
        } else {
            links(request)
        } {
            Ok(links) => links,
            Err(error) => {
                return DeliveryOutcome::Retry {
                    error: format!("the files' links: {error}"),
                    not_connected: false,
                }
            }
        };
        if text.is_empty() && links.is_empty() {
            return DeliveryOutcome::Failed {
                reason_code: "bridgeUnsupported".to_string(),
                error: "nothing to text: no words, and no file with a link".to_string(),
            };
        }
        if text.chars().count() > settings.max_text_length {
            return DeliveryOutcome::Failed {
                reason_code: "tooLong".to_string(),
                error: format!("A text is at most {} characters", settings.max_text_length),
            };
        }
        let mut stanzas = Vec::new();
        if !text.is_empty() {
            stanzas.push(message_xml(&id, from, &to, &text, false));
        }
        for (index, link) in links.iter().enumerate() {
            let file_id = if stanzas.is_empty() {
                id.clone()
            } else {
                format!("{id}-{index}")
            };
            stanzas.push(message_xml(&file_id, from, &to, link, true));
        }
        send(&stanzas, &id)
    })
}

/// A file of JMP's (an inbound text's), fetched within the bridge's limits.
pub(crate) fn fetch(bridge: &BridgeInfo, url: &str, max_bytes: u64) -> Result<FetchedMedia, String> {
    let settings = settings(bridge);
    let max = max_bytes.min(settings.max_inbound_media_bytes);
    // JMP's file store, named by its message: public addresses over https only, unless the bridge's
    // allowInternalAddresses (a test's)
    let deny = !settings.allow_internal;
    let response = moqui_lib::http::RestClient::new()
        .timeout(FETCH_TIMEOUT)
        .connect_timeout(Duration::from_secs(10))
        .max_response_bytes(max)
        .redirects(3, true)
        .deny_internal_addresses(deny)
        .https_only(deny)
        .get(url)
        .send(false)
        .map_err(|error| {
            if error.message().contains("larger than the limit") {
                format!("the file is over {max} bytes")
            } else {
                error.message().to_string()
            }
        })?;
    if response.status() != 200 {
        return Err(format!("the file's address answered {}", response.status()));
    }
    if u64::try_from(response.bytes().len()).unwrap_or(u64::MAX) > max {
        return Err(format!("the file is over {max} bytes"));
    }
    let content_type = response
        .response_headers()
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.clone());
    Ok(FetchedMedia {
        bytes: response.bytes().to_vec(),
        content_type,
    })
}

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, receive_jmp_stanza)
}

fn text_param(parameters: &BTreeMap<String, Value>, name: &str) -> String {
    parameters
        .get(name)
        .map(to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn list_param(parameters: &BTreeMap<String, Value>, name: &str) -> Vec<String> {
    match parameters.get(name) {
        Some(Value::List(items)) => items
            .iter()
            .map(to_plain_string)
            .filter(|item| !item.trim().is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

/// The bare JID of `jid`, in lower case.
fn bare(jid: &str) -> String {
    jid.split('/').next().unwrap_or("").trim().to_lowercase()
}

fn outcome(outcome: &str, reason: Option<&str>) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::from([("outcome".to_string(), Value::string(outcome))]);
    if let Some(reason) = reason {
        out.insert("reasonCode".to_string(), Value::string(reason));
    }
    out
}

/// `org.moqui.call.SmsServices.receive#JmpStanza`: a message from JMP's gateway to a number's JID, from the host's
/// federation router (its `domain` the stream authenticated). See the module notes. outcome: accepted, or refused with
/// reasonCode (notFound: no JMP bridge has the number, or its bridge is disabled; badDomain: not from its gateway;
/// notTaken).
///
/// # Errors
///
/// Returns why the number or its bridge could not be read.
pub fn receive_jmp_stanza(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let number = text_param(parameters, "number");
    let domain = text_param(parameters, "domain").to_lowercase();
    let _authz =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
    let row = facade
        .find("moqui.call.PhoneNumber")?
        .eq("phoneNumber", Value::string(&number))
        .one()?;
    let bridge_id = row
        .as_ref()
        .and_then(|row| row.get("messagingBridgeId").map(to_plain_string))
        .unwrap_or_default();
    let Some((bridge, status)) = (!bridge_id.is_empty())
        .then(|| moqui_core::service::chat_bridge::bridge_row(facade, &bridge_id))
        .transpose()?
        .flatten()
    else {
        return Ok(outcome("refused", Some("notFound")));
    };
    let Ok(account) = Account::of(&bridge) else {
        return Ok(outcome("refused", Some("notFound")));
    };
    // a disconnected number's bridge takes nothing
    if bridge.adapter_name != ADAPTER || account.number != number || status == "CbsDisabled" {
        return Ok(outcome("refused", Some("notFound")));
    }
    if text_param(parameters, "stanza") != "message" {
        return Ok(outcome("refused", Some("notTaken")));
    }
    let stanza = Stanza {
        domain,
        from: text_param(parameters, "from"),
        kind: text_param(parameters, "type"),
        id: text_param(parameters, "id"),
        body: text_param(parameters, "body"),
        links: list_param(parameters, "oobList"),
        receipt: text_param(parameters, "receivedId"),
        addresses: list_param(parameters, "addressList"),
        error: text_param(parameters, "errorCondition"),
        owner_echo: false,
        origin_millis: None,
    };
    take(facade, &bridge, &account, &stanza)
}

/// A message from JMP's gateway, as `receive#JmpStanza` or the client adapter's stream (J6) has it.
pub(crate) struct Stanza {
    /// The domain it came from: the federation stream's authenticated one, or its `from`'s on a client's stream.
    pub(crate) domain: String,
    pub(crate) from: String,
    pub(crate) kind: String,
    pub(crate) id: String,
    pub(crate) body: String,
    /// Its files' links (XEP-0066).
    pub(crate) links: Vec<String>,
    /// The id a receipt (XEP-0184) answers.
    pub(crate) receipt: String,
    /// A group text's JIDs (XEP-0033).
    pub(crate) addresses: Vec<String>,
    /// An error message's condition (`type='error'`: a sent text refused).
    pub(crate) error: String,
    /// A message the number's owner sent from another app of theirs (a `sent` carbon on the client's stream, J6): its
    /// `from` is the outside number's JID it went to.
    pub(crate) owner_echo: bool,
    /// When it was sent, of one the account's archive gave (J6).
    pub(crate) origin_millis: Option<i64>,
}

/// The delivery id a message's id names: a file's message (`moqui-<delivery>-<n>`) is its text's delivery.
fn delivery_of(id: &str) -> String {
    let id = id.trim();
    if let Some(rest) = id.strip_prefix("moqui-") {
        if let Some((delivery, n)) = rest.rsplit_once('-') {
            if !delivery.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
                return format!("moqui-{delivery}");
            }
        }
    }
    id.to_string()
}

/// The outside number whose JID at `account`'s gateway `from` is (a bare one).
fn number_of<'a>(from: &'a str, account: &Account) -> Option<&'a str> {
    from.strip_suffix(account.gateway.as_str())?
        .strip_suffix('@')
        .filter(|their| their.starts_with('+') && their.len() > 1)
}

/// The external room id of `account`'s pair room with `theirs` ([`crate::sms::pair_of`]).
fn pair_room(account: &Account, theirs: &str) -> String {
    format!("{}/{theirs}", account.number)
}

/// Take `stanza` for `account`'s bridge: only from its gateway; a text from an outside number (its pair room, through
/// the SMS core), a receipt, or the bot's message (the bot room). outcome accepted, or refused with reasonCode.
///
/// # Errors
///
/// Returns why the bot room could not be made.
pub(crate) fn take(
    _facade: &EntityFacade,
    bridge: &BridgeInfo,
    account: &Account,
    stanza: &Stanza,
) -> Result<BTreeMap<String, Value>, LibError> {
    if stanza.domain.to_lowercase() != account.gateway {
        return Ok(outcome("refused", Some("badDomain")));
    }
    let from = bare(&stanza.from);
    let kind = stanza.kind.as_str();
    if kind == "groupchat" {
        return Ok(outcome("refused", Some("notTaken")));
    }
    let settings = settings(bridge);
    // a sent text refused: its delivery fails with the error's condition
    if kind == "error" {
        if stanza.owner_echo || stanza.id.trim().is_empty() {
            return Ok(outcome("refused", Some("notTaken")));
        }
        let condition = match stanza.error.trim() {
            "" => "undefined-condition",
            condition => condition,
        };
        // the gateway's own may be of any text, also one to its bot; a number's only of a text to that number
        let external_room_id = if from == account.gateway {
            None
        } else {
            match number_of(&from, account) {
                Some(theirs) => Some(pair_room(account, theirs)),
                None => return Ok(outcome("refused", Some("notTaken"))),
            }
        };
        let event = SmsEvent::Receipt(Receipt {
            remote_event_id: delivery_of(&stanza.id),
            status: ReceiptStatus::Failed,
            error: Some(format!("JMP refused the text: {condition}")),
            recipient_number: None,
            other_remote_event_id: None,
            external_room_id,
            receipt_millis: None,
            opt_signal: None,
            path: None,
        });
        events::with_mark(&bridge.chat_bridge_id, || {
            events::work(bridge, &settings, event, |_| Handover::Here, |_, _| {});
        });
        return Ok(outcome("accepted", None));
    }
    let id = stanza.id.trim().to_string();
    let body = stanza.body.trim().to_string();
    let links: Vec<String> = stanza
        .links
        .iter()
        .map(|url| url.trim().to_string())
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
        .take(10)
        .collect();
    // JMP's bot: the gateway itself
    if from == account.gateway {
        if body.is_empty() {
            return Ok(outcome("refused", Some("notTaken")));
        }
        return to_bot_room(bridge, account, &id, &body, stanza).map(|()| outcome("accepted", None));
    }
    let Some(theirs) = number_of(&from, account) else {
        return Ok(outcome("refused", Some("notTaken")));
    };
    // a receipt the owner's other app sent is not this server's delivery's
    let receipt = if stanza.owner_echo {
        String::new()
    } else {
        stanza.receipt.trim().to_string()
    };
    events::with_mark(&bridge.chat_bridge_id, || {
        if !receipt.is_empty() {
            let event = SmsEvent::Receipt(Receipt {
                remote_event_id: delivery_of(&receipt),
                status: ReceiptStatus::Delivered,
                error: None,
                recipient_number: None,
                other_remote_event_id: None,
                external_room_id: Some(pair_room(account, theirs)),
                receipt_millis: None,
                opt_signal: None,
                path: None,
            });
            events::work(bridge, &settings, event, |_| Handover::Here, |_, _| {});
        }
        // a body that is only its file's link is no text, as XMPP apps send a file
        let text = (!body.is_empty() && !links.contains(&body)).then(|| body.clone());
        if text.is_some() || !links.is_empty() {
            let message_id = if id.is_empty() {
                format!("jmp-{}", now_millis())
            } else {
                id.clone()
            };
            // a group text's other numbers (XEP-0033), ours among them
            let mut recipients: Vec<String> = stanza
                .addresses
                .iter()
                .filter_map(|jid| {
                    bare(jid)
                        .strip_suffix(&format!("@{}", account.gateway))
                        .map(str::to_string)
                })
                .filter(|their| their.starts_with('+'))
                .collect();
            if !recipients.is_empty() {
                recipients.push(account.number.clone());
            }
            let event = SmsEvent::Inbound(Inbound {
                // the ingest transaction: letters, digits and _ . : - only
                event_id: format!(
                    "{}:{}:{message_id}",
                    if stanza.owner_echo { "jmp-own" } else { "jmp" },
                    &theirs[1..]
                )
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || "_.:-".contains(*c))
                .take(128)
                .collect(),
                message_id,
                our_number: account.number.clone(),
                their_number: theirs.to_string(),
                text,
                media: links
                    .iter()
                    .map(|url| InboundMedia {
                        url: url.clone(),
                        content_type: None,
                    })
                    .collect(),
                recipients,
                origin_millis: stanza.origin_millis,
                thread_id: None,
                location: None,
                postback: None,
                account: None,
                owner_echo: stanza.owner_echo,
                archived: stanza.origin_millis.is_some(),
                to_agent: false,
            });
            events::work(bridge, &settings, event, |_| Handover::Here, |_, _| {});
        }
    });
    Ok(outcome("accepted", None))
}

/// `stanza`, a message of JMP's bot to the number's bot room (`JmpServices.ensure#BotRoom`), stored as the bot's; or one
/// the number's owner sent the bot from another app of theirs, stored as the owner's. One the account's archive gave keeps its own time.
fn to_bot_room(bridge: &BridgeInfo, account: &Account, id: &str, body: &str, stanza: &Stanza) -> Result<(), LibError> {
    let room = crate::call(
        "org.moqui.chat.JmpServices.ensure#BotRoom",
        BTreeMap::from([("chatBridgeId".to_string(), Value::string(&bridge.chat_bridge_id))]),
    )
    .map_err(LibError::new)?;
    if room
        .get("chatRoomId")
        .map(to_plain_string)
        .unwrap_or_default()
        .is_empty()
    {
        return Err(LibError::new("the number's bot room was not made"));
    }
    let event_id = if id.is_empty() {
        format!("bot-{}", now_millis())
    } else {
        id.to_string()
    };
    let mut item = if stanza.owner_echo {
        serde_json::json!({
            "itemId": "b", "type": "message", "externalRoomId": BOT_ROOM, "externalEventId": event_id,
            "externalUserId": account.number, "displayName": account.number, "text": body, "ownerEcho": true,
        })
    } else {
        serde_json::json!({
            "itemId": "b", "type": "message", "externalRoomId": BOT_ROOM, "externalEventId": event_id,
            "externalUserId": "jmp-bot", "displayName": "JMP", "text": body,
        })
    };
    if let Some(at) = stanza.origin_millis {
        item["originDate"] = at.into();
        item["archived"] = true.into();
    }
    let item = moqui_lib::json::from_json(&item);
    events::with_mark(&bridge.chat_bridge_id, || {
        crate::call(
            "org.moqui.chat.ChatBridgeServices.ingest#Event",
            BTreeMap::from([
                ("chatBridgeId".to_string(), Value::string(&bridge.chat_bridge_id)),
                (
                    "transactionId".to_string(),
                    Value::string(
                        format!(
                            "{}:{event_id}",
                            if stanza.owner_echo { "jmp-bot-own" } else { "jmp-bot" }
                        )
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || "_.:-".contains(*c))
                        .take(128)
                        .collect::<String>(),
                    ),
                ),
                ("transportVerified".to_string(), Value::Bool(true)),
                ("itemList".to_string(), Value::List(vec![item])),
            ]),
        )
        .map(|_| ())
        .map_err(LibError::new)
    })
}

#[cfg(test)]
#[path = "jmp_tests.rs"]
mod tests;
