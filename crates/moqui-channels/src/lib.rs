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

//! Business messaging channels (plans/archive/Comms-Framework.md §4.3 "Business channels"): network adapters of the chat bridge
//! layer ([`moqui_core::service::chat_bridge`]). C4-SMS adds the first: SMS and MMS through a provider's messaging API
//! (docs/interfaces/SMS.md), one adapter for each provider.
//!
//! - [`sms`]: the provider-neutral adapter, [`sms::SmsAdapter`], and the [`sms::SmsProvider`] trait of what differs.
//!   Out: a text a user writes in a number pair's room goes through the delivery worker to
//!   [`deliver`](moqui_core::service::chat_bridge::ChatBridgeAdapter::deliver), which asks
//!   `org.moqui.call.SmsServices.check#SmsSend` (grants, the destination's class, the person's opt-out, the day's limits)
//!   before it sends, with its files as addresses the provider fetches
//!   ([`moqui_core::service::chat_bridge::media_url`]). No provider dedupes a send, so an answer lost in flight is
//!   `Uncertain`, never sent again on its own. In: the host's `/channels/{chatBridgeId}/webhook` hands the raw body to
//!   the adapter: the provider's signature, a replay window and cache, then `SmsServices.receive#Sms` for a text (the
//!   pair room, then `ingest#Event`) and `ChatBridgeServices.note#DeliveryReceipt` for a delivery receipt.
//! - [`providers`]: one module a provider. [`providers::telnyx`] is the `sms` adapter's, on the Telnyx Messaging API
//!   v2; [`providers::sinch`] is `sms-sinch`'s, on the Sinch Conversation API.
//! - [`groupme`]: one person's GroupMe account (docs/interfaces/GroupMe.md).
//! - `bluebubbles` (feature `imessage`): one person's iMessage, through BlueBubbles Server on their Mac
//!   (docs/interfaces/iMessage.md).
//! - [`sim`]: a phone's SIM texts, synced by the phone APK (plans/archive/Comms-Messaging2.md §2, docs/interfaces/SIM.md): no
//!   network of its own; a send waits for the phone, which is pushed to take it.
//! - [`jmp`]: a JMP personal number, `sms-jmp`, its texts as XMPP messages through the host's federation
//!   (plans/archive/JMP-Chat.md, docs/interfaces/SMS.md); `jmp_client` (feature `jmp-client`), `sms-jmp-client`, the same
//!   number with its JID kept on another server, signed in to as an XMPP app.
//! - `mesh` (feature `mesh`): a mesh radio attached to the server, `meshcore` (plans/archive/Chat-Mesh.md §4.3,
//!   docs/interfaces/Chat-Mesh.md), on moqui-mesh. [`lease`] holds one node's claim on each of these connections.
//! - Business RCS (plans/archive/Comms-Messaging.md §16, docs/interfaces/RCS.md) is the same adapter on an RCS provider
//!   ([`sms::Channel::Rcs`]): `rcs-twilio` ([`providers::twilio::Twilio::rcs`]) and `rcs-sinch`
//!   ([`providers::sinch::Sinch::rcs`]), bridges of type `CbtRcs`, with SMS and MMS from our number as the fallback and
//!   each sent message's path (RCS, SMS or MMS) kept on its delivery.
//!
//! The crate is on moqui-core (plans/archive/Crate-Split.md), which reaches it only through the
//! [`moqui_core::extension`] entry below. moqui-host links it under its `channels` feature (Enterprise and Maximal);
//! without it no SMS adapter is registered, so an SMS bridge stays not connected and its webhook answers 401, as an
//! unknown bridge's does.

// iMessage through BlueBubbles Server on the user's Mac (plans/archive/Comms-Messaging2.md §5), under the imessage feature
#[cfg(feature = "imessage")]
pub mod bluebubbles;
pub mod groupme;
pub mod jmp;
#[cfg(feature = "jmp-client")]
pub mod jmp_client;
#[cfg(feature = "jmp-client")]
pub mod jmp_commands;
pub mod lease;
#[cfg(feature = "mesh")]
pub mod mesh;
pub mod providers;
pub mod sim;
pub mod sms;

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_core::context::ExecutionContext;
use moqui_core::service::call::{sync_checked, CallOptions};
use moqui_core::service::chat_bridge::ChatBridgeAdapter;
use moqui_lib::object::Value;

/// The build features the crate is: `channels`, and `imessage` with the iMessage adapter.
#[cfg(feature = "imessage")]
const FEATURES: &[&str] = &["channels", "imessage"];
#[cfg(not(feature = "imessage"))]
const FEATURES: &[&str] = &["channels"];

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        features: FEATURES,
        chat_bridge_adapters: adapters,
        register_services,
        ..moqui_core::extension::Extension::EMPTY
    }
}

/// The adapters of this crate, by their adapter names: one for each SMS provider, and the RCS ones of Twilio and Sinch.
pub fn adapters() -> Vec<Arc<dyn ChatBridgeAdapter>> {
    vec![
        Arc::new(sms::SmsAdapter::new(providers::telnyx::Telnyx)),
        Arc::new(sms::SmsAdapter::new(providers::twilio::Twilio::default())),
        Arc::new(sms::SmsAdapter::new(providers::sinch::Sinch::default())),
        // business RCS on the same providers (docs/interfaces/RCS.md)
        Arc::new(sms::SmsAdapter::new(providers::twilio::Twilio::rcs())),
        Arc::new(sms::SmsAdapter::new(providers::sinch::Sinch::rcs())),
        Arc::new(groupme::GroupMeAdapter::default()),
        // a phone's SIM texts, through the phone APK (plans/archive/Comms-Messaging2.md §2)
        Arc::new(sim::SimAdapter::default()),
        // iMessage through BlueBubbles Server on the user's Mac (plans/archive/Comms-Messaging2.md §5)
        #[cfg(feature = "imessage")]
        Arc::new(bluebubbles::BlueBubblesAdapter::default()),
        // a JMP personal number, its texts over XMPP federation (plans/archive/JMP-Chat.md §4.3)
        Arc::new(jmp::JmpAdapter),
        // the same number with its JID kept on another server (J6)
        #[cfg(feature = "jmp-client")]
        Arc::new(jmp_client::JmpClientAdapter::default()),
        #[cfg(feature = "mesh")]
        Arc::new(mesh::MeshAdapter::default()),
        // a radio running Meshtastic, through the helper the operator installed (CM11b)
        #[cfg(feature = "mesh")]
        Arc::new(mesh::MeshAdapter::new(&mesh::drivers::meshtastic::MESHTASTIC)),
    ]
}

/// The crate's Rust services: a JMP number's inbound stanzas, and the iMessage adapter's check of a Mac.
fn register_services(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    jmp::register(map)?;
    #[cfg(feature = "imessage")]
    bluebubbles::register(map)?;
    // JMP's account commands (J7)
    #[cfg(feature = "jmp-client")]
    jmp_commands::register(map)?;
    Ok(())
}

/// Call a framework service with authorization off (the adapters' internal calls), its recorded errors an error here and
/// taken back out of the message facade.
pub(crate) fn call(name: &str, parameters: BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, String> {
    let options = CallOptions {
        disable_authz: true,
        ..CallOptions::default()
    };
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let result = sync_checked(name, &parameters, &options).map_err(|error| error.message().to_string());
    if let Some(mark) = mark {
        let _ = ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark));
    }
    result
}

#[cfg(test)]
mod tests;
