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

//! The framework crates on top of this one (moqui-git, moqui-mail, moqui-report, moqui-collab, moqui-dav, moqui-devkit,
//! plans/archive/Crate-Split.md). Each submits one [`Extension`], which the framework calls to register the crate's
//! Rust services and native implementations. A binary that does not link a crate has no entry for it: a service at one
//! of its locations still loads, and a call reports that the feature is not built into this host ([`missing_feature`]).

use std::collections::BTreeMap;

pub use inventory::submit;

use crate::context::{Error, ExecutionContextFactory};
use crate::native::NativeRegistry;
pub use crate::service::rust_services::RustServiceFn;

/// What the framework calls in a framework crate. Start from [`Extension::EMPTY`] and set what the crate has:
///
/// ```ignore
/// moqui_core::extension::submit! {
///     moqui_core::extension::Extension { features: &["git"], register_services, ..moqui_core::extension::Extension::EMPTY }
/// }
/// ```
pub struct Extension {
    /// The build features the crate is, as `moqui version` lists them and a spec's `requires` names them.
    pub features: &'static [&'static str],
    /// Add the crate's Rust services (`rust_service!` locations) to the registry.
    pub register_services: fn(&mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String>,
    /// Add the crate's tools, resource providers, runners and template renderers.
    pub register_native: fn(&mut NativeRegistry) -> Result<(), Error>,
    /// Start what the crate needs once the factory is up, after its native registrations are configured: the shipped
    /// report definitions. A failure is the crate's to log.
    pub after_boot: fn(&ExecutionContextFactory),
    /// Start what needs this member's cluster id, once `crate::cluster::start` has set it: the vault's lease registry,
    /// which names its member in each lease and ends that member's leases left open at a restart.
    pub after_cluster_start: fn(&ExecutionContextFactory),
    /// Stop what the crate runs, at the start of the factory's shutdown, before the service workers stop.
    pub before_shutdown: fn(&ExecutionContextFactory),
    /// Read again what the crate read from the components' files, after a component was loaded on a running server
    /// (plans/archive/Component-Deploy.md): the shipped report definitions.
    pub after_artifacts_changed: fn(&ExecutionContextFactory),
    /// The crate's chat bridge adapters (plans/archive/Comms-Framework.md §4.3), each serving the `ChatBridge` rows that name it
    /// ([`crate::service::chat_bridge`]).
    pub chat_bridge_adapters: fn() -> Vec<std::sync::Arc<dyn crate::service::chat_bridge::ChatBridgeAdapter>>,
    /// The crate's policies for the browser terminal's `thread` kind (plans/archive/Terminal-Fancy2.md §4.7,
    /// [`crate::terminal`]): Agent Code's, who may open a thread terminal and how.
    pub terminal_policies: fn() -> Vec<std::sync::Arc<dyn crate::terminal::ThreadTerminalPolicy>>,
    /// The host's runner of the `moqui>` command line's commands for chat commands (plans/archive/Chat-Mesh.md §4.5,
    /// [`crate::service::chat_command`]): moqui-host's, with the prompt's gates and audit. None in every other crate; a
    /// build without it refuses those commands in chat.
    pub chat_command_line: Option<crate::service::chat_command::CommandLineFn>,
    /// The host's `moqui>` place rule for a chat command's line, asked when the message is sent (this machine, or
    /// `terminal@remote` with HTTPS and a recent sign-in). None in every other crate: the command line is then closed to
    /// chat.
    pub chat_command_place: Option<crate::service::chat_command::CommandLinePlaceFn>,
}
inventory::collect!(Extension);

impl Extension {
    /// No features and nothing to register.
    pub const EMPTY: Self = Self {
        features: &[],
        register_services: |_| Ok(()),
        register_native: |_| Ok(()),
        after_boot: |_| {},
        after_cluster_start: |_| {},
        before_shutdown: |_| {},
        after_artifacts_changed: |_| {},
        chat_bridge_adapters: Vec::new,
        terminal_policies: Vec::new,
        chat_command_line: None,
        chat_command_place: None,
    };
}

/// The audit of a table check (`EntityFacade::check_tables_forced`) run from a script, `ec.entity.checkTables`: moqui-tools
/// writes the `DbaTableCheck` row its `check#Tables` service writes. Submitted on its own, beside a crate's
/// [`Extension`].
pub struct TableCheckAudit {
    /// Record the check of `entities` entity names in the entity groups `groups` (all when empty).
    pub record: fn(&crate::entity::EntityFacade, &[String], usize, &crate::entity::ForcedCheck),
}
inventory::collect!(TableCheckAudit);

/// Have each linked crate that audits table checks record `check` ([`TableCheckAudit`]).
pub fn table_check_audited(
    facade: &crate::entity::EntityFacade,
    groups: &[String],
    entities: usize,
    check: &crate::entity::ForcedCheck,
) {
    for audit in inventory::iter::<TableCheckAudit> {
        (audit.record)(facade, groups, entities, check);
    }
}

/// Have each linked crate start what needs this member's cluster id: `crate::cluster::start` calls it at its end. A crate
/// that fails logs it.
pub fn cluster_started(factory: &ExecutionContextFactory) {
    for extension in linked() {
        (extension.after_cluster_start)(factory);
    }
}

/// Have each linked crate read again what it read from the components' files: after a component was loaded on a
/// running server (plans/archive/Component-Deploy.md). A crate that fails logs it.
pub fn artifacts_changed(factory: &ExecutionContextFactory) {
    for extension in linked() {
        (extension.after_artifacts_changed)(factory);
    }
}

/// The framework crates' service locations by path prefix, with the feature each is; the first prefix that matches
/// decides. moqui-mail is `smtp`, with the receive half under its `imap` feature.
const LOCATIONS: &[(&str, &str)] = &[
    ("moqui_git::", "git"),
    ("moqui_collab::", "collab"),
    // the iMessage adapter's check of a Mac (crates/moqui-channels src/bluebubbles), the host's imessage feature
    ("moqui_channels::bluebubbles::", "imessage"),
    // a JMP number's stanzas (crates/moqui-channels), the host's channels feature
    ("moqui_channels::", "channels"),
    ("moqui_tools::", "tools"),
    // CalcGrid (crates/moqui-calc), linked under the host's xlsx feature
    ("moqui_calc::", "calc"),
    // Optional Overture data for Maps (crates/moqui-maps), linked under the host's overture feature
    ("moqui_maps::", "overture"),
    ("moqui_dav::", "dav"),
    // Agent Code (crates/moqui-code), the host's code feature
    ("moqui_code::", "code"),
    ("moqui_vault_server::", "vault"),
    ("moqui_instance::", "instances"),
    ("moqui_devkit::", "devkit"),
    ("moqui_mail::send_template", "smtp"),
    ("moqui_mail::send_message", "smtp"),
    ("moqui_mail::test_server", "smtp"),
    ("moqui_mail::push_remote_changes", "smtp"),
    ("moqui_mail::", "imap"),
    // XMPP federation through an edge node (moqui-host src/xmpp/wire.rs), the xmpp feature
    ("moqui_host::xmpp::", "xmpp"),
    // the host's SIP engine (moqui-host src/sip/audio.rs), the sip feature
    ("moqui_host::sip::", "sip"),
    // the media of chat files (moqui-host src/chat_media), in every host build
    ("moqui_host::chat_media::", "chat-media"),
    // the host's load runs from Tools (moqui-host src/load_runner), the test-client feature
    ("moqui_host::load_runner::", "test-client"),
];

/// The linked framework crates.
pub fn linked() -> impl Iterator<Item = &'static Extension> {
    inventory::iter::<Extension>.into_iter()
}

/// The features of the linked framework crates.
pub fn features() -> impl Iterator<Item = &'static str> {
    linked().flat_map(|extension| extension.features.iter().copied())
}

/// The feature `location` belongs to when this binary does not link the crate that is it.
pub(crate) fn missing_feature(location: &str) -> Option<&'static str> {
    let (_, feature) = LOCATIONS.iter().find(|(prefix, _)| location.starts_with(prefix))?;
    (!features().any(|linked| linked == *feature)).then_some(*feature)
}
