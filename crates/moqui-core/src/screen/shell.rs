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

//! The suite shell of `/qapps` beyond the menu of one path (no Java counterpart). `sri.getShellData` answers the
//! `shellData` transition of the root screen, which the shell fetches once per page load: the apps the user may open
//! with their menus to depth two and their `<shell-providers>`, the shell's theme values and the first badge counts.
//! `sri.getShellSearch` answers `shellSearch`, the palette groups of the `palette-source` providers.
//!
//! The apps are the subscreens of the apps root in the set and order of the app list, each authorized as the menu
//! data authorizes a subscreen; the palette runs only the source services those apps register, never a name from the
//! request. An app root that does not load, or whose providers fail, is logged and left out, and a palette source that
//! fails is logged and its group left out (AGENTS.md failure tolerance). The JSON is described in
//! `docs/ui/Qvt-Client.md` ("Shell data and providers").

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use moqui_lib::node::MNode;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_lib::string::url_encode;

use super::definition::{ScreenDef, SubscreensItem};
use super::menu;
use super::render::RenderState;
use super::sri::{self, DEFAULT_QUASAR_THEME, QUASAR_THEME_TYPE};
use super::suites::{self, ShellSuite};
use super::url::ScreenUrlInfo;
use crate::context::{Authz, Error, ErrorKind, ExecutionContext, Tarpit};
use crate::{l10n, user, web};

type Item = moqui_lib::object::ValueMap;

/// The apps root under the root screen, and the link base of the `/qapps` page.
const APPS_PATH: &str = super::root_parameters::APPS_NAME;
const LINK_BASE: &str = "/qapps";
/// The menu depth below an app root that the shell data lists (the palette's Screens group).
const MENU_DEPTH: usize = 2;
/// Rows of a palette group when the request gives no limit, and the most it may ask for.
const DEFAULT_LIMIT: usize = 5;
const MAX_LIMIT: usize = 50;

/// The `shell` keys and the theme value types of the user's qapps theme behind them. A screen path (true) goes to the
/// client as a link the user may open, or null; a subscreen name (false) as it is written, and per app as a
/// `recordScreens` entry ([`RECORD_SCREENS`]).
const SHELL_VALUES: [(&str, &str, bool); 10] = [
    ("trayToday", "STRT_TRAY_TODAY", true),
    ("trayChat", "STRT_TRAY_CHAT", true),
    ("trayNotifications", "STRT_TRAY_NOTIFICATIONS", true),
    ("trayDialer", "STRT_TRAY_DIALER", true),
    ("quickCreate", "STRT_QUICK_CREATE", true),
    ("mailScreen", "STRT_MAIL_SCREEN", true),
    ("messagesScreen", "STRT_MESSAGES_SCREEN", true),
    ("callsScreen", "STRT_CALLS_SCREEN", true),
    ("chatterScreen", "STRT_CHATTER_SCREEN", false),
    ("recordFilesScreen", "STRT_RECORD_FILES_SCREEN", false),
];

/// The keys of an app's `recordScreens` and the theme value types that name the subscreen every app root mounts for
/// them (R5): the `chatter` and `record-files` elements load it under the current app root.
const RECORD_SCREENS: [(&str, &str); 2] = [
    ("chatter", "STRT_CHATTER_SCREEN"),
    ("recordFiles", "STRT_RECORD_FILES_SCREEN"),
];

// ---- the element ----

/// A provider that opens a screen: a `quick-create` kind, a `palette-action`, an `account-menu-item`, a `file-opener`.
#[derive(Clone, Debug, Default)]
pub struct ShellLink {
    /// The `kind` of a `quick-create`, the `name` of a `file-opener`.
    pub kind: String,
    pub label: String,
    pub icon: String,
    /// A path under the apps root with an optional query string. Empty on a quick-create kind that opens the theme's
    /// `STRT_QUICK_CREATE` screen with `kind` as a parameter.
    pub screen: String,
    /// The `parameter` children: `name` and `value` as written.
    pub parameters: Vec<(String, String)>,
    pub sequence: Option<i64>,
    /// `requires-record` of a quick-create kind: offered only while a record is in the screen context.
    pub requires_record: bool,
    /// `condition-service` of a quick-create kind or a file-opener: a service asked, as the app root that declares it,
    /// whether to offer it to the current user (its `offer` out-parameter); empty for one offered by its screen's grant
    /// alone.
    pub condition_service: String,
    /// `extensions` of a file-opener: those of the file names it is offered for, in lower case without the dot.
    pub extensions: Vec<String>,
    /// `dialog` of a file-opener: its screen opens in the shell's dialog and not as the page.
    pub dialog: bool,
}

/// A `today-source`: a service the Today panel calls.
#[derive(Clone, Debug, Default)]
pub struct TodaySource {
    pub service: String,
    pub label: String,
}

/// A `palette-source`: a palette group answered by a service, which stays on the server.
#[derive(Clone, Debug, Default)]
pub struct PaletteSource {
    pub group: String,
    pub label: String,
    pub icon: String,
    pub service: String,
    pub prefix: String,
    /// A regular expression the whole search text must match for the source to run, then with `idMatch`.
    pub id_pattern: String,
    pub sequence: Option<i64>,
}

/// A `key` of a `keymap`: the keys, what the help overlay shows, and the screen it opens or the client action it runs.
#[derive(Clone, Debug, Default)]
pub struct ShellKey {
    pub keys: String,
    pub label: String,
    pub screen: String,
    pub action: String,
}

#[derive(Clone, Debug, Default)]
pub struct Keymap {
    pub scope: String,
    pub keys: Vec<ShellKey>,
}

/// An `assist-prompt`: a suggested prompt of the Assist drawer (plans/archive/LLM-A2A-Assist.md 4.11) on the app's pages, or
/// on `screen` and below it, for records of `entity` when it is set; `send` sends it at once, else it fills the composer.
#[derive(Clone, Debug, Default)]
pub struct AssistPrompt {
    pub label: String,
    pub text: String,
    pub send: bool,
    pub entity: String,
    pub screen: String,
    pub sequence: Option<i64>,
}

/// A `response-action`: an action on an Assist answer (plans/archive/LLM-A2A-Assist.md 4.11), a screen opened in the
/// quick-create frame with the answer's text in `text-parameter` (and the page's record when `requires-record`).
#[derive(Clone, Debug, Default)]
pub struct ResponseAction {
    pub label: String,
    pub icon: String,
    pub screen: String,
    pub text_parameter: String,
    pub requires_record: bool,
    pub sequence: Option<i64>,
}

/// A `page-action`: an action the Assist drawer offers on every app page of a user who may open the app (the dev-aide's
/// "Customize this screen", plans/archive/design-dev-aide.md 3.5): it opens the drawer with `agent` and its prompts for the page,
/// or, with `screen`, opens that screen of the app with the page's path and query as `page` (the screen builder's "Open
/// in screen builder", 11.2).
#[derive(Clone, Debug, Default)]
pub struct PageAction {
    pub label: String,
    pub icon: String,
    pub agent: String,
    pub screen: String,
    pub sequence: Option<i64>,
}

/// The provider hooks an app root's `shell-providers` may declare (plans/archive/Comms-Framework.md §3.3): services the framework
/// calls through [`crate::service`]'s `call#Providers` and combines, so several apps answer one hook. Each is declared
/// with a provider-qualified `name`, a `service` and a `sequence`, and merged by `name` in a screen-extend.
pub const PROVIDER_HOOKS: [&str; 21] = [
    "inbox-source",
    "recipient-source",
    "record-lookup",
    "record-link",
    "create-from",
    "invitation",
    "contact-card",
    "meetings-source",
    "call-context",
    "home-source",
    "external-conversation",
    // C4-SMS: whether a promotional text may go to a number (SmsServices check#SmsSend)
    "sms-consent",
    // whether the current user may call, transfer a call to or add a user (CallTransfers.js, Calls.js refusedTargets)
    "call-target",
    // whether the current user may find, message or add a user to a chat room (ChatServices get#RefusedUsers)
    "chat-target",
    // a chat event's calendar entry (ChatCal.js; plans/archive/Comms-Messaging.md §18.3 phase 19)
    "chat-calendar",
    // the status chips of the shell's app bar for the current user (moqui.shellIndicators, the /shellIndicators
    // transition; Maps' live location, plans/archive/Location-Sharing.md §3.3)
    "shell-indicator",
    // a person's details for a form of a web page: the user's own and the contacts they may see (ShellServices
    // get#FillRecords, the desktop's "Fill from a contact"; plans/archive/Autofill-Tools.md §3.8)
    "fill-source",
    // the screens whose custom fields the current user manages (CustomFieldServices store#CustomField)
    "custom-field-screens",
    // which users are of the current user's organization, so their full names are shown (WatchServices get#People)
    "same-organization",
    // a reading of the app's data for a place outside the app's own screens (mr-three's village)
    "world-source",
    // an act on the app's data from such a place, one at a time and always as a change
    "world-act",
];

/// The hooks whose providers name the screen that guards them (`screen`, a path under the apps root, in the app that
/// declares the provider): one that names none is refused, one whose screen the user may not view is left out, and the
/// others run in that screen's frame ([`run_in_provider`]). They are asked for from outside the app, by a caller whose own
/// grant says nothing of it.
///
/// Reading and acting are two of them, so that neither passes for the other: `call#Providers` never calls a `world-source`
/// as a `mutation`, and an [`ACT_HOOK`] only as one, by its name.
pub const GUARDED_HOOKS: [&str; 2] = [READING_HOOK, ACT_HOOK];
/// The guarded hook whose providers only read.
pub const READING_HOOK: &str = "world-source";
/// The guarded hook whose providers change something.
pub const ACT_HOOK: &str = "world-act";

/// The hooks whose providers say whom the current user may not reach (`refusedUserIdList` of the `userIdList` asked), which
/// `call#Providers` combines by suite (docs/ui/Qvt-Client.md, "Suites"). A page of a suite asks that suite's alone, but only where
/// the suite has one: else every one is asked, as with no page, so naming a suite never takes a refusal away.
pub const REFUSAL_HOOKS: [&str; 2] = ["call-target", "chat-target"];

/// The hooks every provider of which is asked whatever suite the page is of: what a number's owner agreed to is the same in each.
const HOOKS_OF_EVERY_SUITE: [&str; 1] = ["sms-consent"];

/// The hooks a component may also answer from its `MoquiConf.xml`, apart from any app root
/// (`screen-facade/shell-providers`, [`conf_providers`]): checks the framework makes for whoever acts, the system with
/// no user included, so a component with no screen (Mantle's consent records) can answer them (docs/tools/Comms.md
/// "Provider hooks"; mr-boss plan/impl-marketing.md P22, F72).
///
/// `shell-indicator` too, so an indicator is the same for every signed-in user whatever apps they may open: the
/// framework's conf answers live location's "Sharing location" (plans/archive/Location-Sharing.md §3.3), a provider that reads
/// only the caller's own rows, as a conf's provider must, since it runs with authorization disabled. And
/// `same-organization`, which is asked for a user whatever apps they may open.
///
/// [`ROOM_HOOK`] is one of them too, and alone among them runs as the user with authorization on ([`ask_room`]).
pub const CONF_PROVIDER_HOOKS: [&str; 4] = ["sms-consent", "shell-indicator", "same-organization", ROOM_HOOK];

/// Who may be in a room of the notification socket, where, and what they see there (moqui-host `notws/room.rs`,
/// docs/tools/Comms.md "Rooms"). Only a conf answers it, and only the socket asks it: it is none of the
/// [`PROVIDER_HOOKS`], so no app root declares it and `call#Providers` does not call it.
pub const ROOM_HOOK: &str = "socket-room";

/// A provider of one of the [`PROVIDER_HOOKS`].
#[derive(Clone, Debug, Default)]
pub struct ProviderDecl {
    pub hook: String,
    /// Provider-qualified (`boss.internal`): the `sourceId` of what it answers, and its key in a screen-extend.
    pub name: String,
    pub service: String,
    /// The screen that guards it, for one of the [`GUARDED_HOOKS`]; empty for another hook's.
    pub screen: String,
    pub sequence: Option<i64>,
}

/// The `shell-providers` element of an app root, read with the screen definition. Each list is in `sequence` order (one
/// without a sequence counts as 0, and ties keep the order written). Labels are localized and links made when the shell
/// data is.
#[derive(Clone, Debug, Default)]
pub struct ShellProviders {
    /// The suite the app is of, empty for one of every suite (`suites.rs`).
    pub suite: String,
    /// The app is a Comms app: it mounts the BasicComms screens under their own names (`comms_roots.rs`).
    pub comms: bool,
    /// The shell of that suite, on the one root that declares it.
    pub shell_suite: Option<ShellSuite>,
    /// The service called before each provider of this root, which sets what the provider is of ([`run_in_app`]); empty for none.
    pub context_service: String,
    pub quick_create: Vec<ShellLink>,
    pub today_sources: Vec<TodaySource>,
    pub palette_actions: Vec<ShellLink>,
    pub palette_types: Vec<String>,
    pub palette_sources: Vec<PaletteSource>,
    pub notification_topics: Vec<String>,
    pub keymaps: Vec<Keymap>,
    pub account_menu_items: Vec<ShellLink>,
    pub assist_prompts: Vec<AssistPrompt>,
    pub response_actions: Vec<ResponseAction>,
    pub page_actions: Vec<PageAction>,
    pub file_openers: Vec<ShellLink>,
    /// The providers of [`PROVIDER_HOOKS`], in `sequence` order.
    pub providers: Vec<ProviderDecl>,
}

fn attr(node: &MNode, name: &str) -> String {
    node.attribute(name)
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

fn sequence_of(node: &MNode) -> Option<i64> {
    node.attribute("sequence").and_then(|text| text.trim().parse().ok())
}

fn by_sequence<T>(list: &mut [T], sequence: impl Fn(&T) -> Option<i64>) {
    list.sort_by_key(|item| sequence(item).unwrap_or(0));
}

impl ShellLink {
    fn of(node: &MNode) -> Self {
        Self {
            kind: attr(
                node,
                if &*node.name_rc() == "file-opener" {
                    "name"
                } else {
                    "kind"
                },
            ),
            label: attr(node, "label"),
            icon: attr(node, "icon"),
            screen: attr(node, "screen"),
            parameters: node
                .children_named("parameter")
                .iter()
                .map(|parameter| (attr(parameter, "name"), attr(parameter, "value")))
                .filter(|(name, _)| !name.is_empty())
                .collect(),
            sequence: sequence_of(node),
            requires_record: attr(node, "requires-record") == "true",
            condition_service: attr(node, "condition-service"),
            extensions: attr(node, "extensions")
                .split(',')
                .map(|name| name.trim().trim_start_matches('.').to_lowercase())
                .filter(|name| !name.is_empty())
                .collect(),
            dialog: attr(node, "dialog") == "true",
        }
    }
}

impl ShellProviders {
    /// The `shell-providers` of `screen`, or None without one. An element it does not know, and a palette source with
    /// no group or service, are logged with the screen's location and skipped.
    pub(super) fn of(screen: &MNode, location: &str) -> Option<Self> {
        let element = screen.first_named("shell-providers")?;
        let mut out = Self {
            suite: attr(&element, "suite"),
            comms: attr(&element, "comms") == "true",
            context_service: attr(&element, "context-service"),
            ..Self::default()
        };
        for child in element.children() {
            match &*child.name_rc() {
                "shell-suite" if out.suite.is_empty() => {
                    tracing::error!("{location}: a shell-suite needs the suite of its shell-providers; skipped");
                }
                "shell-suite" => out.shell_suite = Some(ShellSuite::of(&child)),
                "quick-create" => out.quick_create.push(ShellLink::of(&child)),
                "today-source" => out.today_sources.push(TodaySource {
                    service: attr(&child, "service"),
                    label: attr(&child, "label"),
                }),
                "palette-action" => out.palette_actions.push(ShellLink::of(&child)),
                "palette-type" => {
                    let doc_type = attr(&child, "doc-type");
                    if !doc_type.is_empty() && !out.palette_types.contains(&doc_type) {
                        out.palette_types.push(doc_type);
                    }
                }
                "palette-source" => {
                    let source = PaletteSource {
                        group: attr(&child, "group"),
                        label: attr(&child, "label"),
                        icon: attr(&child, "icon"),
                        service: attr(&child, "service"),
                        prefix: attr(&child, "prefix"),
                        id_pattern: attr(&child, "id-pattern"),
                        sequence: sequence_of(&child),
                    };
                    if source.group.is_empty() || source.service.is_empty() {
                        tracing::error!("{location}: a palette-source needs a group and a service; skipped");
                    } else {
                        out.palette_sources.push(source);
                    }
                }
                "notification-topic" => {
                    let topic = attr(&child, "topic");
                    if !topic.is_empty() {
                        out.notification_topics.push(topic);
                    }
                }
                "keymap" => out.keymaps.push(Keymap {
                    scope: attr(&child, "scope"),
                    keys: child
                        .children_named("key")
                        .iter()
                        .map(|key| ShellKey {
                            keys: attr(key, "keys"),
                            label: attr(key, "label"),
                            screen: attr(key, "screen"),
                            action: attr(key, "action"),
                        })
                        .filter(|key| !key.keys.is_empty())
                        .collect(),
                }),
                "account-menu-item" => out.account_menu_items.push(ShellLink::of(&child)),
                "assist-prompt" => {
                    let prompt = AssistPrompt {
                        label: attr(&child, "label"),
                        text: attr(&child, "text"),
                        send: attr(&child, "send") == "true",
                        entity: attr(&child, "entity"),
                        screen: attr(&child, "screen"),
                        sequence: sequence_of(&child),
                    };
                    if prompt.label.is_empty() || prompt.text.is_empty() {
                        tracing::error!("{location}: an assist-prompt needs a label and a text; skipped");
                    } else {
                        out.assist_prompts.push(prompt);
                    }
                }
                "response-action" => {
                    let action = ResponseAction {
                        label: attr(&child, "label"),
                        icon: attr(&child, "icon"),
                        screen: attr(&child, "screen"),
                        text_parameter: attr(&child, "text-parameter"),
                        requires_record: attr(&child, "requires-record") == "true",
                        sequence: sequence_of(&child),
                    };
                    if action.label.is_empty() || action.screen.is_empty() || action.text_parameter.is_empty() {
                        tracing::error!(
                            "{location}: a response-action needs a label, a screen and a text-parameter; skipped"
                        );
                    } else {
                        out.response_actions.push(action);
                    }
                }
                "page-action" => {
                    let action = PageAction {
                        label: attr(&child, "label"),
                        icon: attr(&child, "icon"),
                        agent: attr(&child, "agent"),
                        screen: attr(&child, "screen"),
                        sequence: sequence_of(&child),
                    };
                    if action.label.is_empty() || (action.agent.is_empty() && action.screen.is_empty()) {
                        tracing::error!("{location}: a page-action needs a label and an agent or a screen; skipped");
                    } else {
                        out.page_actions.push(action);
                    }
                }
                "file-opener" => {
                    let opener = ShellLink::of(&child);
                    if opener.kind.is_empty()
                        || opener.label.is_empty()
                        || opener.screen.is_empty()
                        || opener.extensions.is_empty()
                    {
                        tracing::error!(
                            "{location}: a file-opener needs a name, a label, a screen and extensions; skipped"
                        );
                    } else {
                        out.file_openers.push(opener);
                    }
                }
                hook if PROVIDER_HOOKS.contains(&hook) => {
                    let guarded = GUARDED_HOOKS.contains(&hook);
                    let provider = ProviderDecl {
                        hook: hook.to_string(),
                        name: attr(&child, "name"),
                        service: attr(&child, "service"),
                        screen: if guarded { attr(&child, "screen") } else { String::new() },
                        sequence: sequence_of(&child),
                    };
                    if provider.name.is_empty() || provider.service.is_empty() {
                        tracing::error!("{location}: a {hook} needs a name and a service; skipped");
                    } else if guarded && provider.screen.is_empty() {
                        tracing::error!(
                            "{location}: {hook} {} names no screen that guards it; skipped",
                            provider.name
                        );
                    } else {
                        out.providers.push(provider);
                    }
                }
                other => tracing::error!("{location}: shell-providers has no element {other}; skipped"),
            }
        }
        by_sequence(&mut out.quick_create, |link| link.sequence);
        by_sequence(&mut out.palette_actions, |link| link.sequence);
        by_sequence(&mut out.palette_sources, |source| source.sequence);
        by_sequence(&mut out.account_menu_items, |link| link.sequence);
        by_sequence(&mut out.assist_prompts, |prompt| prompt.sequence);
        by_sequence(&mut out.response_actions, |action| action.sequence);
        by_sequence(&mut out.page_actions, |action| action.sequence);
        by_sequence(&mut out.file_openers, |opener| opener.sequence);
        by_sequence(&mut out.providers, |provider| provider.sequence);
        Some(out)
    }
}

/// The providers a merged conf's `screen-facade` registers in its `shell-providers` (one element per hook, as an app
/// root declares them), in `sequence` order. Only the [`CONF_PROVIDER_HOOKS`]: another hook there, and a provider with
/// no name or service, is logged and left out, so a conf never adds a provider that reaches past a user's apps.
pub(super) fn conf_providers_of(facade: &MNode) -> Vec<ProviderDecl> {
    let mut out = Vec::new();
    for element in facade.children_named("shell-providers") {
        for child in element.children() {
            let hook = child.name();
            if !CONF_PROVIDER_HOOKS.contains(&hook.as_str()) {
                tracing::error!("screen-facade shell-providers: {hook} is not a hook a conf may answer; left out");
                continue;
            }
            let provider = ProviderDecl {
                hook: hook.to_string(),
                name: attr(&child, "name"),
                service: attr(&child, "service"),
                screen: String::new(),
                sequence: sequence_of(&child),
            };
            if provider.name.is_empty() || provider.service.is_empty() {
                tracing::error!("screen-facade shell-providers: a {hook} needs a name and a service; left out");
            } else {
                out.push(provider);
            }
        }
    }
    by_sequence(&mut out, |provider| provider.sequence);
    out
}

/// The providers of `hook` the merged conf registers ([`conf_providers_of`]): asked for every caller, with no app and
/// whoever the user is (none for the system), beside those of the apps the user may open ([`declared_providers`]).
#[must_use]
pub fn conf_providers(factory: &crate::context::ExecutionContextFactory, hook: &str) -> Vec<ProviderDecl> {
    super::ScreenFacade::of(factory)
        .conf()
        .providers
        .iter()
        .filter(|provider| provider.hook == hook)
        .cloned()
        .collect()
}

/// Ask the conf's [`ROOM_HOOK`] provider `name` whether `user_id` may be in a room, with `parameters`. Unlike the other hooks
/// a conf answers it runs as that user, in a context of its own with authorization on: what it answers is what the user may
/// see, so the service and all it reads are held to their grants and filters. None when no conf has the provider, the account
/// is closed, or the user lacks a grant: a refusal, as one the service answers, and no failure of it.
///
/// The parameters name a place and the errors may, with the person, so the call is not recorded
/// ([`crate::telemetry::unrecorded`]): it has no span, and what the service, the framework for it, or a failure writes to the
/// log is at debug.
///
/// # Errors
///
/// Returns the service's error, or the errors it recorded.
pub fn ask_room(
    name: &str,
    user_id: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<Option<BTreeMap<String, Value>>, Error> {
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return Ok(None);
    };
    let Some(provider) = conf_providers(&factory, ROOM_HOOK)
        .into_iter()
        .find(|provider| provider.name == name)
    else {
        return Ok(None);
    };
    let options = crate::service::call::CallOptions {
        require_new_transaction: Some(true),
        ..Default::default()
    };
    let answer = crate::user::as_user(user_id, || {
        let _unrecorded = crate::telemetry::unrecorded();
        crate::service::shell::call_tolerant_with(&provider.service, parameters, &options)
    });
    match answer {
        Some(Err(err)) if err.kind() == ErrorKind::Unauthorized => Ok(None),
        answer => answer.transpose(),
    }
}

// ---- screen-extend ----

/// The key a `shell-providers` child is merged by in a screen-extend: a later extension's child with the same element and
/// key replaces the earlier one in place, and one with a new key is added. Labels never identify an entry. None for an
/// element with no key (it is added).
fn provider_key(child: &MNode) -> Option<String> {
    let name = child.name();
    let key = match name.as_str() {
        "quick-create" => {
            let kind = attr(child, "kind");
            if kind.is_empty() {
                attr(child, "screen")
            } else {
                kind
            }
        }
        "palette-source" => attr(child, "group"),
        "today-source" => attr(child, "service"),
        "palette-type" => attr(child, "doc-type"),
        "notification-topic" => attr(child, "topic"),
        "keymap" => attr(child, "scope"),
        "palette-action" | "account-menu-item" => attr(child, "screen"),
        // a root has one
        "shell-suite" => String::new(),
        "response-action" => format!("{}|{}", attr(child, "screen"), attr(child, "text-parameter")),
        "page-action" => format!("{}|{}", attr(child, "screen"), attr(child, "agent")),
        "assist-prompt" => format!(
            "{}|{}|{}",
            attr(child, "screen"),
            attr(child, "entity"),
            attr(child, "text")
        ),
        "file-opener" => attr(child, "name"),
        hook if PROVIDER_HOOKS.contains(&hook) => attr(child, "name"),
        _ => return None,
    };
    Some(key)
}

/// Merge the `shell-providers` of a screen-extend (`over`) into the screen's (`base`), by [`provider_key`]: an equal
/// key is replaced where it was, so its order holds; a new one goes at the end. A `keymap` of the same scope merges its
/// `key` children by `keys`. A `suite`, `comms` or `context-service` the extension says is the screen's from then on.
pub(super) fn merge_extend(base: &MNode, over: &MNode) {
    for name in ["suite", "comms", "context-service"] {
        if let Some(text) = over.attribute(name).filter(|text| !text.trim().is_empty()) {
            base.set_attribute(name, text);
        }
    }
    for child in over.children() {
        let name = child.name();
        let Some(key) = provider_key(&child) else {
            base.append_node(child.deep_copy());
            continue;
        };
        let existing = base
            .children()
            .into_iter()
            .find(|candidate| candidate.name() == name && provider_key(candidate).as_deref() == Some(key.as_str()));
        match existing {
            Some(found) if name == "keymap" => {
                for key_node in child.children_named("key") {
                    let keys = attr(&key_node, "keys");
                    match found
                        .children()
                        .into_iter()
                        .find(|candidate| candidate.name() == "key" && attr(candidate, "keys") == keys)
                        .and_then(|candidate| found.index_of(&candidate))
                    {
                        Some(index) => {
                            let _ = found.replace_child(index, key_node.deep_copy());
                        }
                        None => found.append_node(key_node.deep_copy()),
                    }
                }
            }
            Some(found) => match base.index_of(&found) {
                Some(index) => {
                    let _ = base.replace_child(index, child.deep_copy());
                }
                None => base.append_node(child.deep_copy()),
            },
            None => base.append_node(child.deep_copy()),
        }
    }
}

// ---- the app roots ----

/// The app roots the user may open under the apps root `apps_names` of `root`: see [`Shell::apps`].
fn apps_under(
    factory: &Arc<crate::context::ExecutionContextFactory>,
    facade: &super::ScreenFacade,
    root: &str,
    apps_names: &[String],
) -> Vec<App> {
    let mut apps = mounted_under(factory, facade, root, apps_names);
    apps.retain(App::is_permitted);
    apps
}

/// The app roots in the menu under the apps root `apps_names` of `root`, whoever may open them.
fn mounted_under(
    factory: &Arc<crate::context::ExecutionContextFactory>,
    facade: &super::ScreenFacade,
    root: &str,
    apps_names: &[String],
) -> Vec<App> {
    mounted_where(factory, facade, root, apps_names, |parent, item| {
        item.is_valid_in_current_context() && menu::included(parent, item)
    })
}

/// The app roots under the apps root `apps_names` of `root` whose item, below the screen at the location given with it, is `wanted`.
fn mounted_where(
    factory: &Arc<crate::context::ExecutionContextFactory>,
    facade: &super::ScreenFacade,
    root: &str,
    apps_names: &[String],
    wanted: impl Fn(&str, &SubscreensItem) -> bool,
) -> Vec<App> {
    let parents = match ScreenUrlInfo::resolve(factory, root, apps_names, 0) {
        Ok(info) if info.path_defs.len() > apps_names.len() => info.path_defs[..=apps_names.len()].to_vec(),
        Ok(_) => {
            tracing::error!("No apps root at /{} for the shell", apps_names.join("/"));
            return Vec::new();
        }
        Err(err) => {
            tracing::error!("No apps root at /{} for the shell: {err}", apps_names.join("/"));
            return Vec::new();
        }
    };
    let apps_def = Arc::clone(&parents[parents.len() - 1]);
    let mut out = Vec::new();
    for item in apps_def.subscreens.sorted() {
        if !wanted(&apps_def.location, item) {
            continue;
        }
        match facade.screen_def(factory, &item.location) {
            Ok(def) => {
                // an app that cannot open without a value is not one to open from the launcher; one that takes a value is
                if def.parameters.iter().any(|parameter| parameter.required) {
                    continue;
                }
                let mut defs = parents.clone();
                defs.push(Arc::clone(&def));
                let mut names = apps_names.to_vec();
                names.push(item.name.clone());
                out.push(App {
                    item: item.clone(),
                    def,
                    defs,
                    names,
                });
            }
            Err(err) => leave_app_out(&item.name, &item.location, &err),
        }
    }
    out
}

/// The app root a provider runs as ([`run_in_app`]).
#[derive(Clone, Debug, Default)]
pub struct ProviderApp {
    /// Its name under the apps root.
    pub name: String,
    /// Its screen location, the artifact the provider runs under.
    pub location: String,
    pub requires_authentication: bool,
    /// The suite it is of, empty for every one.
    pub suite: String,
    /// The service that sets what its providers are of; empty for none.
    pub context_service: String,
    /// The names of the page parameters it declares.
    pub page_parameters: Vec<String>,
}

/// A provider an app root the user may open declares.
#[derive(Clone, Debug)]
pub struct DeclaredProvider {
    pub app: ProviderApp,
    /// The screens below the app root down to the one that guards the provider, each its location and whether it requires
    /// authentication. Empty when the app root itself guards it, and for a hook that is not one of the [`GUARDED_HOOKS`].
    pub guards: Vec<(String, bool)>,
    pub provider: ProviderDecl,
}

/// The screens below the root of `app` down to `screen`, a path under the apps root: [`DeclaredProvider::guards`]. None when
/// the user may not view that screen, decided as a link to it is ([`Shell::link`]).
///
/// # Errors
///
/// Returns an error when the path is not a screen of the app, or a screen of it does not load.
fn guards_of(
    factory: &Arc<crate::context::ExecutionContextFactory>,
    root: &str,
    app: &App,
    screen: &str,
) -> Result<Option<Vec<(String, bool)>>, Error> {
    let segments: Vec<String> = screen
        .split('/')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(ToString::to_string)
        .collect();
    if segments.first() != Some(&app.item.name) {
        return Err(Error::new("it is not a screen of the app that declares the provider"));
    }
    let mut names = app.names[..app.names.len() - 1].to_vec();
    names.extend(segments);
    let info = ScreenUrlInfo::resolve(factory, root, &names, 0)?;
    // path_defs has the root, then a screen for each name of the walked path, then the default subscreens
    let at = info.minimal_path.len();
    let root_at = app.defs.len() - 1;
    if info.file_resource.is_some()
        || !info.extra_path.is_empty()
        || info.path_defs.len() <= at
        || at < root_at
        || info.path_defs[root_at].location != app.def.location
    {
        return Err(Error::new("the path names no screen of the app"));
    }
    if !menu::permitted_under(&info.path_defs[..at], &info.path_defs[at]) {
        return Ok(None);
    }
    Ok(Some(
        info.path_defs[root_at + 1..=at]
            .iter()
            .map(|def| {
                (
                    def.location.clone(),
                    def.authentication == crate::screen::definition::Authentication::Required,
                )
            })
            .collect(),
    ))
}

/// The root screen whose apps root the shell reads, in a render or outside one: the render's root screen, else the `webroot`
/// webapp's default one (a wrapper root of a host has the default root's apps, plans/archive/Edge-Node2.md §4.2).
fn root_with_apps(
    factory: &Arc<crate::context::ExecutionContextFactory>,
    facade: &super::ScreenFacade,
) -> Option<String> {
    let has_apps = |root: &str| {
        facade
            .screen_def(factory, root)
            .is_ok_and(|def| def.subscreens.get(APPS_PATH).is_some())
    };
    // the render's root when it has the apps root (a request under webroot), else the webroot webapp's (a service, a job,
    // or a screen test rendered from an app root)
    let render_root =
        super::with_current_render(|state| state.url_info.path_defs.first().map(|def| def.location.clone())).flatten();
    let conf_root = super::info::default_root(factory);
    render_root.into_iter().chain([conf_root]).find(|root| has_apps(root))
}

/// The app roots of the menu, whoever may open them, from [`root_with_apps`].
pub(super) fn mounted(factory: &Arc<crate::context::ExecutionContextFactory>) -> Vec<App> {
    let facade = super::ScreenFacade::of(factory);
    root_with_apps(factory, &facade)
        .map(|root| mounted_under(factory, &facade, &root, &[APPS_PATH.to_string()]))
        .unwrap_or_default()
}

/// The app roots that say they are a Comms app (`comms`), each its name and its suite, whoever may open them: also those the launcher
/// hides, whose pages open all the same, after the ones it offers.
pub(super) fn comms_apps(factory: &Arc<crate::context::ExecutionContextFactory>) -> Vec<(String, String)> {
    let facade = super::ScreenFacade::of(factory);
    let Some(root) = root_with_apps(factory, &facade) else {
        return Vec::new();
    };
    let apps_names = [APPS_PATH.to_string()];
    let mut apps = mounted_under(factory, &facade, &root, &apps_names);
    let hidden = mounted_where(factory, &facade, &root, &apps_names, |_, _| true);
    apps.extend(hidden);
    let mut seen = std::collections::HashSet::new();
    apps.retain(|app| seen.insert(app.item.name.clone()));
    apps.iter()
        .filter(|app| {
            app.def
                .shell_providers
                .as_ref()
                .is_some_and(|providers| providers.comms)
        })
        .map(|app| (app.item.name.clone(), suites::suite_of(&app.def).to_string()))
        .collect()
}

/// The providers of `hook` that the app roots the current user may open declare ([`root_with_apps`]), in `sequence` order (ties in
/// the apps' menu order). On a page of a suite only those of the suite and of the apps of no suite ([`suites::of_page`]), or with
/// `every_suite` all, but for a hook that refuses: whom a page may reach is its suite's to say. Of a
/// [`REFUSAL_HOOKS`] hook that the suite has no provider of, every one. A provider of the same `name` declared by two apps is
/// the first app's; of a refusal hook, and where every suite is asked, the first app's in each suite, so that none stands in for
/// another suite's. Empty when there is no apps root or no provider.
#[must_use]
pub fn declared_providers(
    factory: &Arc<crate::context::ExecutionContextFactory>,
    hook: &str,
    every_suite: bool,
) -> Vec<DeclaredProvider> {
    let facade = super::ScreenFacade::of(factory);
    let Some(root) = root_with_apps(factory, &facade) else {
        return Vec::new();
    };
    let apps = apps_under(factory, &facade, &root, &[APPS_PATH.to_string()]);
    let refuses = REFUSAL_HOOKS.contains(&hook);
    let asks_all = !refuses && (every_suite || HOOKS_OF_EVERY_SUITE.contains(&hook));
    let answers = |app: &App| {
        app.def
            .shell_providers
            .as_ref()
            .is_some_and(|providers| providers.providers.iter().any(|provider| provider.hook == hook))
    };
    let page = suites::of_page(apps.iter().map(|app| suites::suite_of(&app.def)))
        .filter(|_| !asks_all)
        .filter(|page| {
            !refuses
                || apps
                    .iter()
                    .any(|app| suites::suite_of(&app.def) == page.as_str() && answers(app))
        });
    let mut out: Vec<DeclaredProvider> = Vec::new();
    for app in apps {
        let Some(providers) = app.def.shell_providers.as_ref() else {
            continue;
        };
        if !suites::is_for(page.as_deref(), &providers.suite) {
            continue;
        }
        for provider in providers.providers.iter().filter(|provider| provider.hook == hook) {
            let by_suite = refuses || asks_all;
            if out
                .iter()
                .any(|known| known.provider.name == provider.name && (!by_suite || known.app.suite == providers.suite))
            {
                continue;
            }
            let guards = if provider.screen.is_empty() {
                Vec::new()
            } else {
                match guards_of(factory, &root, &app, &provider.screen) {
                    Ok(Some(guards)) => guards,
                    Ok(None) => continue,
                    Err(err) => {
                        tracing::error!(
                            "Leaving out {hook} {} of {}: its screen {}: {err}",
                            provider.name,
                            app.item.name,
                            provider.screen
                        );
                        continue;
                    }
                }
            };
            out.push(DeclaredProvider {
                app: app.runs_as(),
                guards,
                provider: provider.clone(),
            });
        }
    }
    out.sort_by_key(|declared| declared.provider.sequence.unwrap_or(0));
    out
}

/// An app root of the menu, one the user may open but in [`mounted`].
pub(super) struct App {
    item: SubscreensItem,
    pub(super) def: Arc<ScreenDef>,
    /// The screens from the root screen down to the app root.
    defs: Vec<Arc<ScreenDef>>,
    /// The path names of the app root from the root screen.
    names: Vec<String>,
}

impl App {
    pub(super) fn name(&self) -> &str {
        &self.item.name
    }

    /// Whether which of its quick-create kinds and file openers are offered follows the page parameters of the page: one has a
    /// condition, which is asked with what the root's context service sets by them.
    fn follows_page(&self) -> bool {
        self.def.shell_providers.as_ref().is_some_and(|providers| {
            !providers.context_service.is_empty()
                && providers
                    .quick_create
                    .iter()
                    .chain(&providers.file_openers)
                    .any(|link| !link.condition_service.is_empty())
        }) && super::root_parameters::declared_by(&self.def).next().is_some()
    }

    /// Whether the current user may open it.
    pub(super) fn is_permitted(&self) -> bool {
        let parents = self.defs.len().saturating_sub(1);
        menu::permitted_under(&self.defs[..parents], &self.def)
    }

    fn runs_as(&self) -> ProviderApp {
        ProviderApp {
            name: self.item.name.clone(),
            location: self.def.location.clone(),
            requires_authentication: self.def.authentication == crate::screen::definition::Authentication::Required,
            suite: suites::suite_of(&self.def).to_string(),
            context_service: self
                .def
                .shell_providers
                .as_ref()
                .map(|providers| providers.context_service.clone())
                .unwrap_or_default(),
            page_parameters: super::root_parameters::declared_by(&self.def)
                .map(|parameter| parameter.name.clone())
                .collect(),
        }
    }
}

/// What the shell reads under the root screen of the request.
struct Shell<'a> {
    state: &'a RenderState,
    root: String,
    /// The path names of the apps root.
    apps_names: Vec<String>,
    link_base: String,
    /// The root screen has an apps root. A render from another root (a screen test from an app's own screen) has no apps
    /// and no shell links, which is not an error.
    has_apps_root: bool,
    /// What the context services set for the kinds asked for.
    contexts: AppContexts,
}

fn leave_app_out(name: &str, location: &str, err: &Error) {
    if !sri::is_security(err) {
        tracing::error!("Leaving app {name} [{location}] out of the shell: {err}");
    }
}

fn text_or_null(text: &str) -> Value {
    if text.is_empty() {
        Value::Null
    } else {
        Value::string(text)
    }
}

fn number_or_null(number: Option<i64>) -> Value {
    number.map_or(Value::Null, Value::I64)
}

fn encoded_path(segments: &[String]) -> String {
    segments
        .iter()
        .map(|name| super::url::encode_path_name(name))
        .collect::<Vec<_>>()
        .join("/")
}

impl<'a> Shell<'a> {
    fn new(state: &'a RenderState) -> Result<Self, Error> {
        let root = state
            .url_info
            .path_defs
            .first()
            .map(|def| def.location.clone())
            .ok_or_else(|| Error::new("no root screen"))?;
        let has_apps_root = state
            .url_info
            .path_defs
            .first()
            .is_some_and(|def| def.subscreens.get(APPS_PATH).is_some());
        if !has_apps_root {
            tracing::debug!("No apps root at /{APPS_PATH} under {root}: the shell has no apps or links");
        }
        Ok(Self {
            state,
            root,
            apps_names: vec![APPS_PATH.to_string()],
            link_base: LINK_BASE.to_string(),
            has_apps_root,
            contexts: AppContexts::default(),
        })
    }

    /// The app roots the user may open, in menu order: the subscreens of the apps root that are in its menu, need no
    /// parameter and that the user may view under it, as the app list shows them. One that does not load is logged and
    /// left out; without an apps root there are none.
    fn apps(&self) -> Vec<App> {
        if !self.has_apps_root {
            return Vec::new();
        }
        apps_under(&self.state.factory, &self.state.facade, &self.root, &self.apps_names)
    }

    /// The `/qapps` link of `screen`, a path under the apps root with an optional query string, with `parameters`
    /// added to the query; None when the user may not view that screen. One that names no screen is logged as `what`
    /// of `owner` and left out.
    fn link(&self, owner: &str, what: &str, screen: &str, parameters: &[(String, String)]) -> Option<String> {
        if !self.has_apps_root {
            return None;
        }
        match self.try_link(screen, parameters) {
            Ok(found) => found,
            Err(err) => {
                if !sri::is_security(&err) {
                    tracing::error!("Leaving {what} {screen} of {owner} out of the shell: {err}");
                }
                None
            }
        }
    }

    fn try_link(&self, screen: &str, parameters: &[(String, String)]) -> Result<Option<String>, Error> {
        let (path, query) = screen.split_once('?').unwrap_or((screen, ""));
        let segments: Vec<String> = path
            .split('/')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(ToString::to_string)
            .collect();
        if segments.is_empty() {
            return Err(Error::new("the screen path is empty"));
        }
        let mut names = self.apps_names.clone();
        names.extend(segments.iter().cloned());
        let info = ScreenUrlInfo::resolve(&self.state.factory, &self.root, &names, 0)?;
        // The screen the path names (not a default subscreen below it), under the screens above it.
        let at = names.len().min(info.path_defs.len() - 1);
        if !menu::permitted_under(&info.path_defs[..at], &info.path_defs[at]) {
            return Ok(None);
        }
        let mut query = query.to_string();
        for (name, value) in parameters {
            if !query.is_empty() {
                query.push('&');
            }
            query.push_str(&url_encode(name));
            query.push('=');
            query.push_str(&url_encode(value));
        }
        let mut url = format!("{}/{}", self.link_base, encoded_path(&segments));
        if !query.is_empty() {
            url.push('?');
            url.push_str(&query);
        }
        Ok(Some(url))
    }

    /// The first value of a theme value type, None when the theme has none or it cannot be read (logged).
    fn theme_value(theme: &str, resource_type: &str) -> Option<String> {
        match sri::theme_resource_values(theme, resource_type) {
            Ok(values) => values.into_iter().next(),
            Err(err) => {
                tracing::error!("Could not read {resource_type} of theme {theme} for the shell: {err}");
                None
            }
        }
    }

    /// The `shell` theme values: links for the screen paths, the subscreen names as written, null when not set.
    fn shell_values(&self, theme: &str) -> Value {
        let mut out = Item::default();
        for (key, resource_type, is_path) in SHELL_VALUES {
            let value = match Self::theme_value(theme, resource_type) {
                None => Value::Null,
                Some(path) if is_path => self
                    .link(&format!("theme {theme}"), resource_type, &path, &[])
                    .map_or(Value::Null, Value::String),
                Some(name) => Value::String(name),
            };
            out.insert(key.to_string(), value);
        }
        Value::Map(out)
    }

    /// The `shell` values of a suite with a shell of its own: its links in place of the theme's, and the theme's subscreen names,
    /// which every app root mounts under the same name.
    fn suite_values(&self, suite: &str, shell: &ShellSuite, theme: &str) -> Value {
        let mut out = Item::default();
        for (key, resource_type, is_path) in SHELL_VALUES {
            let value = if is_path {
                shell
                    .screen(key)
                    .and_then(|path| self.link(&format!("suite {suite}"), key, path, &[]))
            } else {
                Self::theme_value(theme, resource_type)
            };
            out.insert(key.to_string(), value.map_or(Value::Null, Value::String));
        }
        Value::Map(out)
    }

    /// The record screens of an app (R5): for each of [`RECORD_SCREENS`] whose theme value names a subscreen that this
    /// app root mounts and the user may view there, its link and the render modes the client loads it in (a `.qvue`
    /// panel is asked for as one); null otherwise. An app without the subscreen is not an error (the tools have no
    /// Chatter); one whose screen does not load is logged and gets null.
    fn record_screens(&self, app: &App, names: &[(&str, Option<String>)]) -> Value {
        let mut out = Item::default();
        for (key, name) in names {
            let entry = name.as_deref().and_then(|name| self.record_screen(app, name));
            out.insert((*key).to_string(), entry.unwrap_or(Value::Null));
        }
        Value::Map(out)
    }

    fn record_screen(&self, app: &App, name: &str) -> Option<Value> {
        let item = app.def.subscreens.get(name)?;
        if !item.is_valid_in_current_context() {
            return None;
        }
        let def = match self.state.facade.screen_def(&self.state.factory, &item.location) {
            Ok(def) => def,
            Err(err) => {
                if !sri::is_security(&err) {
                    tracing::error!(
                        "Leaving record screen {name} [{}] of app {} out of the shell: {err}",
                        item.location,
                        app.item.name
                    );
                }
                return None;
            }
        };
        if !menu::permitted_under(&app.defs, &def) {
            return None;
        }
        let mut segments = app.names[self.apps_names.len()..].to_vec();
        segments.push(name.to_string());
        let mut entry = Item::default();
        entry.insert(
            "url".to_string(),
            Value::String(format!("{}/{}", self.link_base, encoded_path(&segments))),
        );
        entry.insert(
            "renderModes".to_string(),
            Value::List(def.render_modes.iter().map(Value::string).collect()),
        );
        Some(Value::Map(entry))
    }

    /// The entry of an app: the menu entry of its root with its menu to depth two, its providers and its record screens,
    /// or None when it is disabled or a required parameter is missing.
    fn app_entry(
        &self,
        app: &App,
        quick_create: Option<&str>,
        record_names: &[(&str, Option<String>)],
    ) -> Result<Option<Value>, Error> {
        let Some(mut out) = self.app_head(app)? else {
            return Ok(None);
        };
        out.insert("suite".to_string(), text_or_null(suites::suite_of(&app.def)));
        let path = out.get("path").map(to_plain_string).unwrap_or_default();
        let mut menu = Vec::new();
        self.menu_level(&app.defs, &app.names, &path, 1, &mut menu);
        out.insert("menu".to_string(), Value::List(menu));
        out.insert("providers".to_string(), self.providers(app, quick_create)?);
        out.insert("recordScreens".to_string(), self.record_screens(app, record_names));
        // the names a page of the app is opened with, which the client adds to a link of its own to the app
        let names: Vec<Value> = super::root_parameters::declared_by(&app.def)
            .map(|parameter| Value::string(&parameter.name))
            .collect();
        if !names.is_empty() {
            out.insert("pageParameters".to_string(), Value::List(names));
        }
        if app.follows_page() {
            // the client asks again once its page has other values
            out.insert("followsPage".to_string(), Value::Bool(true));
        }
        Ok(Some(Value::Map(out)))
    }

    /// The name, title, image and path of an app as its menu entry gives them, or None when it is disabled or a required
    /// parameter is missing.
    fn app_head(&self, app: &App) -> Result<Option<Item>, Error> {
        let Some((_, parents)) = app.defs.split_last() else {
            return Ok(None);
        };
        let Some(Value::Map(entry)) = menu::subscreen_entry(
            self.state,
            parents,
            &self.apps_names,
            &self.link_base,
            &app.item,
            "",
            true,
        )?
        else {
            return Ok(None);
        };
        if entry.get("disableLink") == Some(&Value::Bool(true)) {
            return Ok(None);
        }
        let mut out = Item::default();
        for key in ["name", "title", "image", "imageType", "path"] {
            out.insert(key.to_string(), entry.get(key).cloned().unwrap_or(Value::Null));
        }
        Ok(Some(out))
    }

    /// The menu entries below the last of `parents`, each followed by its own to [`MENU_DEPTH`], as the menu data lists
    /// a screen's subscreens. One that fails is logged and left out, and a disabled one is left out.
    fn menu_level(&self, parents: &[Arc<ScreenDef>], names: &[String], path: &str, depth: usize, out: &mut Vec<Value>) {
        let Some(def) = parents.last() else {
            return;
        };
        for item in def.subscreens.sorted() {
            if !item.is_valid_in_current_context() || !menu::included(&def.location, item) {
                continue;
            }
            let entry = match menu::subscreen_entry(self.state, parents, names, path, item, "", true) {
                Ok(Some(Value::Map(entry))) => entry,
                Ok(_) => continue,
                Err(err) => {
                    menu::leave_out(&def.location, item, &err);
                    continue;
                }
            };
            if entry.get("disableLink") == Some(&Value::Bool(true)) {
                continue;
            }
            let item_path = entry.get("path").map(to_plain_string).unwrap_or_default();
            let mut row = Item::default();
            for key in ["title", "path", "image", "imageType"] {
                row.insert(key.to_string(), entry.get(key).cloned().unwrap_or(Value::Null));
            }
            row.insert(
                "depth".to_string(),
                Value::I64(i64::try_from(depth).unwrap_or(i64::MAX)),
            );
            out.push(Value::Map(row));
            if depth >= MENU_DEPTH {
                continue;
            }
            match self.state.facade.screen_def(&self.state.factory, &item.location) {
                Ok(child) => {
                    let mut defs = parents.to_vec();
                    defs.push(child);
                    let mut child_names = names.to_vec();
                    child_names.push(item.name.clone());
                    self.menu_level(&defs, &child_names, &item_path, depth + 1, out);
                }
                Err(err) => menu::leave_out(&def.location, item, &err),
            }
        }
    }

    /// A link provider as JSON with its `url`, or None when it opens nothing the user may view.
    fn link_entry(
        &self,
        app: &App,
        what: &str,
        link: &ShellLink,
        quick_create: Option<&str>,
    ) -> Result<Option<Item>, Error> {
        let owner = format!("app {}", app.item.name);
        let url = if link.screen.is_empty() {
            // A quick-create kind without a screen opens the theme's quick-create screen for its kind.
            let Some(screen) = quick_create.filter(|_| what == "quick-create" && !link.kind.is_empty()) else {
                return Ok(None);
            };
            let mut parameters = vec![("kind".to_string(), link.kind.clone())];
            parameters.extend(link.parameters.iter().cloned());
            self.link(&owner, what, screen, &parameters)
        } else {
            self.link(&owner, what, &link.screen, &link.parameters)
        };
        let Some(url) = url else {
            return Ok(None);
        };
        if !link.condition_service.is_empty() && !self.offered(app, what, link) {
            return Ok(None);
        }
        let mut out = Item::default();
        if what == "quick-create" {
            out.insert("kind".to_string(), text_or_null(&link.kind));
        } else if what == "file-opener" {
            out.insert("name".to_string(), Value::string(&link.kind));
        }
        out.insert("label".to_string(), Value::string(l10n::localize(&link.label)?));
        out.insert("icon".to_string(), text_or_null(&link.icon));
        out.insert("url".to_string(), Value::String(url));
        if what == "quick-create" {
            out.insert("requiresRecord".to_string(), Value::Bool(link.requires_record));
        } else if what == "file-opener" {
            let extensions = link.extensions.iter().map(Value::string).collect();
            out.insert("extensions".to_string(), Value::List(extensions));
            out.insert("dialog".to_string(), Value::Bool(link.dialog));
        }
        out.insert("sequence".to_string(), number_or_null(link.sequence));
        Ok(Some(out))
    }

    /// Whether a quick-create kind or a file-opener (`what`) with a `condition-service` is offered to the current user:
    /// the service, called in a transaction of its own as the app root that declares it (its authorization and entity
    /// filters) with `kind`, its kind or name, answers `offer` true. False, no answer, or a service that fails or is
    /// missing leaves out this one alone; a failure is logged with the app, the kind and the service (AGENTS.md failure
    /// tolerance).
    fn offered(&self, app: &App, what: &str, link: &ShellLink) -> bool {
        let parameters = BTreeMap::from([("kind".to_string(), Value::string(&link.kind))]);
        let options = crate::service::call::CallOptions {
            require_new_transaction: Some(true),
            ..Default::default()
        };
        let answer = run_in_app(&app.runs_as(), &self.contexts, || {
            crate::service::shell::call_tolerant_with(&link.condition_service, &parameters, &options)
        });
        match answer {
            Ok(None) => false,
            Ok(Some(out)) => out
                .get("offer")
                .is_some_and(|offer| matches!(offer, Value::Bool(true)) || to_plain_string(offer) == "true"),
            Err(err) => {
                tracing::error!(
                    "App {}: the condition service {} of {what} {} failed; it is left out: {err}",
                    app.item.name,
                    link.condition_service,
                    link.kind
                );
                false
            }
        }
    }

    fn link_list(
        &self,
        app: &App,
        what: &str,
        links: &[ShellLink],
        quick_create: Option<&str>,
    ) -> Result<Value, Error> {
        let mut out = Vec::new();
        for link in links {
            if let Some(entry) = self.link_entry(app, what, link, quick_create)? {
                out.push(Value::Map(entry));
            }
        }
        Ok(Value::List(out))
    }

    /// The providers of an app as the client gets them: labels localized, screens as links, no palette-source service.
    fn providers(&self, app: &App, quick_create: Option<&str>) -> Result<Value, Error> {
        let empty = ShellProviders::default();
        let providers = app.def.shell_providers.as_ref().unwrap_or(&empty);
        let owner = format!("app {}", app.item.name);
        let mut out = Item::default();
        out.insert(
            "quickCreate".to_string(),
            self.link_list(app, "quick-create", &providers.quick_create, quick_create)?,
        );
        let mut today = Vec::new();
        for source in providers
            .today_sources
            .iter()
            .filter(|source| !source.service.is_empty())
        {
            let mut entry = Item::default();
            entry.insert("service".to_string(), Value::string(&source.service));
            entry.insert("label".to_string(), Value::string(l10n::localize(&source.label)?));
            today.push(Value::Map(entry));
        }
        out.insert("todaySources".to_string(), Value::List(today));
        out.insert(
            "paletteActions".to_string(),
            self.link_list(app, "palette-action", &providers.palette_actions, None)?,
        );
        out.insert(
            "paletteTypes".to_string(),
            Value::List(providers.palette_types.iter().map(Value::string).collect()),
        );
        let mut sources = Vec::new();
        for source in &providers.palette_sources {
            let mut entry = Item::default();
            entry.insert("group".to_string(), Value::string(&source.group));
            entry.insert("label".to_string(), Value::string(source_label(source)?));
            entry.insert("icon".to_string(), text_or_null(&source.icon));
            entry.insert("prefix".to_string(), text_or_null(&source.prefix));
            entry.insert("idPattern".to_string(), text_or_null(&source.id_pattern));
            entry.insert("sequence".to_string(), number_or_null(source.sequence));
            sources.push(Value::Map(entry));
        }
        out.insert("paletteSources".to_string(), Value::List(sources));
        out.insert(
            "notificationTopics".to_string(),
            Value::List(providers.notification_topics.iter().map(Value::string).collect()),
        );
        let mut keymaps = Vec::new();
        for keymap in &providers.keymaps {
            let mut keys = Vec::new();
            for key in &keymap.keys {
                let url = if key.screen.is_empty() {
                    None
                } else {
                    match self.link(&owner, "key", &key.screen, &[]) {
                        Some(url) => Some(url),
                        // a key to a screen the user may not open is left out
                        None => continue,
                    }
                };
                let mut entry = Item::default();
                entry.insert("keys".to_string(), Value::string(&key.keys));
                entry.insert("label".to_string(), Value::string(l10n::localize(&key.label)?));
                entry.insert("url".to_string(), url.map_or(Value::Null, Value::String));
                entry.insert("action".to_string(), text_or_null(&key.action));
                keys.push(Value::Map(entry));
            }
            let mut entry = Item::default();
            entry.insert("scope".to_string(), Value::string(&keymap.scope));
            entry.insert("keys".to_string(), Value::List(keys));
            keymaps.push(Value::Map(entry));
        }
        out.insert("keymaps".to_string(), Value::List(keymaps));
        out.insert(
            "accountMenuItems".to_string(),
            self.link_list(app, "account-menu-item", &providers.account_menu_items, None)?,
        );
        // the Assist drawer's providers: a prompt names the page it applies to (the app's root when it names none)
        let app_url = format!(
            "{}/{}",
            self.link_base,
            encoded_path(app.names.get(self.apps_names.len()..).unwrap_or_default())
        );
        let mut prompts = Vec::new();
        for prompt in &providers.assist_prompts {
            let url = if prompt.screen.is_empty() {
                app_url.clone()
            } else {
                match self.link(&owner, "assist-prompt", &prompt.screen, &[]) {
                    Some(url) => url,
                    None => continue,
                }
            };
            let mut entry = Item::default();
            entry.insert("label".to_string(), Value::string(l10n::localize(&prompt.label)?));
            entry.insert("text".to_string(), Value::string(l10n::localize(&prompt.text)?));
            entry.insert("send".to_string(), Value::Bool(prompt.send));
            entry.insert("entity".to_string(), text_or_null(&prompt.entity));
            entry.insert("url".to_string(), Value::String(url));
            entry.insert("sequence".to_string(), number_or_null(prompt.sequence));
            prompts.push(Value::Map(entry));
        }
        out.insert("assistPrompts".to_string(), Value::List(prompts));
        let mut actions = Vec::new();
        for action in &providers.response_actions {
            let Some(url) = self.link(&owner, "response-action", &action.screen, &[]) else {
                continue;
            };
            let mut entry = Item::default();
            entry.insert("label".to_string(), Value::string(l10n::localize(&action.label)?));
            entry.insert("icon".to_string(), text_or_null(&action.icon));
            entry.insert("url".to_string(), Value::String(url));
            entry.insert("textParameter".to_string(), Value::string(&action.text_parameter));
            entry.insert("requiresRecord".to_string(), Value::Bool(action.requires_record));
            entry.insert("sequence".to_string(), number_or_null(action.sequence));
            actions.push(Value::Map(entry));
        }
        out.insert("responseActions".to_string(), Value::List(actions));
        let mut page_actions = Vec::new();
        for action in &providers.page_actions {
            let mut entry = Item::default();
            entry.insert("label".to_string(), Value::string(l10n::localize(&action.label)?));
            entry.insert("icon".to_string(), text_or_null(&action.icon));
            entry.insert("agent".to_string(), text_or_null(&action.agent));
            entry.insert("screen".to_string(), text_or_null(&action.screen));
            entry.insert("sequence".to_string(), number_or_null(action.sequence));
            page_actions.push(Value::Map(entry));
        }
        out.insert("pageActions".to_string(), Value::List(page_actions));
        out.insert(
            "fileOpeners".to_string(),
            self.link_list(app, "file-opener", &providers.file_openers, None)?,
        );
        Ok(Value::Map(out))
    }
}

/// The localized label of a palette source, its group name when it has none.
fn source_label(source: &PaletteSource) -> Result<String, Error> {
    l10n::localize(if source.label.is_empty() {
        &source.group
    } else {
        &source.label
    })
}

/// `sri.getShellData()`: the shell data of the `shellData` transition, or None when a 401 was sent for a request with
/// no user. `apps` are the app roots the user may open with their menus and providers, `shell` the shell's theme values
/// of the user's qapps theme (`DEFAULT_QUASAR` when none is set for the user), and `counts` those of
/// `org.moqui.ui.ShellServices.get#ShellCounts` for the user, null without a counts service. `suites` has the same two of each
/// suite with a shell of its own, by name. The transition of the root screen lists every app, with its suite, for a page that
/// moves between them; a screen of an app that asks gets those of its own suite and of none (`suites.rs`).
///
/// # Errors
///
/// Returns an error when the root screen of the request is not known.
pub fn shell_data(state: &RenderState) -> Result<Option<Value>, Error> {
    let Some(user_id) = user::current_user_id()?.filter(|id| !id.is_empty()) else {
        web::send_json_error(401, "Authentication required");
        return Ok(None);
    };
    let shell = Shell::new(state)?;
    let theme = sri::user_theme_id(Some(&user_id), QUASAR_THEME_TYPE, DEFAULT_QUASAR_THEME);
    let quick_create = Shell::theme_value(&theme, "STRT_QUICK_CREATE");
    let record_names: Vec<(&str, Option<String>)> = RECORD_SCREENS
        .iter()
        .map(|(key, resource_type)| {
            let name = Shell::theme_value(&theme, resource_type).filter(|name| !name.trim().is_empty());
            (*key, name.map(|name| name.trim().to_string()))
        })
        .collect();
    let mut opened = shell.apps();
    let mut own_shells = Item::default();
    let mut own_counts = Vec::new();
    let mut own_creates: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (suite, declared) in suites::shells(&opened) {
        let mut values = Item::default();
        values.insert("shell".to_string(), shell.suite_values(suite, declared, &theme));
        own_shells.insert(suite.to_string(), Value::Map(values));
        own_counts.push((suite.to_string(), declared.counts_service.clone()));
        own_creates.insert(suite.to_string(), declared.screen("quickCreate").map(str::to_string));
    }
    if state.url_info.app_root().is_some() {
        let page = suites::of_page(opened.iter().map(|app| suites::suite_of(&app.def)));
        opened.retain(|app| suites::is_for(page.as_deref(), suites::suite_of(&app.def)));
    }
    let mut apps = Vec::new();
    for app in opened {
        // a kind with no screen opens the quick-create screen of its app's own suite
        let create = own_creates.get(suites::suite_of(&app.def)).unwrap_or(&quick_create);
        match shell.app_entry(&app, create.as_deref(), &record_names) {
            Ok(Some(entry)) => apps.push(entry),
            Ok(None) => {}
            Err(err) => leave_app_out(&app.item.name, &app.item.location, &err),
        }
    }
    let mut out = Item::default();
    out.insert("apps".to_string(), Value::List(apps));
    out.insert("shell".to_string(), shell.shell_values(&theme));
    out.insert("tui".to_string(), tui_values(&theme));
    let counts = crate::service::shell::counts_with(&user_id, &own_counts);
    out.insert("counts".to_string(), counts.theme.map_or(Value::Null, Value::Map));
    for (suite, values) in &mut own_shells {
        if let Value::Map(values) = values {
            values.insert(
                "counts".to_string(),
                counts.suites.get(suite).cloned().unwrap_or(Value::Null),
            );
        }
    }
    out.insert("suites".to_string(), Value::Map(own_shells));
    Ok(Some(Value::Map(out)))
}

/// The `tui` theme values for the terminal client: `breakpoints` (name to columns), `colors` (role to color) and `keys`
/// (action to chords), each from the `name = value` rows of its resource type in sequence; a later row of a name wins.
/// A row that does not read is logged and left out, so the client keeps its default.
fn tui_values(theme: &str) -> Value {
    let rows = |resource_type: &str| match sri::theme_resource_values(theme, resource_type) {
        Ok(values) => values,
        Err(err) => {
            tracing::error!("Could not read {resource_type} of theme {theme} for the shell: {err}");
            Vec::new()
        }
    };
    let pairs = |resource_type: &str| {
        rows(resource_type)
            .into_iter()
            .filter_map(|row| match row.split_once('=') {
                Some((name, value)) if !name.trim().is_empty() && !value.trim().is_empty() => {
                    Some((name.trim().to_string(), value.trim().to_string()))
                }
                _ => {
                    tracing::warn!("Theme {theme} {resource_type} value [{row}] is not name = value; it is left out");
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    let mut breakpoints = Item::default();
    for (name, value) in pairs("STRT_TUI_BREAKPOINTS") {
        match value.parse::<i64>() {
            Ok(columns) if columns > 0 => {
                breakpoints.insert(name, Value::I64(columns));
            }
            _ => tracing::warn!("Theme {theme} TUI breakpoint {name} = {value} is not a column count; it is left out"),
        }
    }
    let map = |resource_type: &str| {
        Value::Map(
            pairs(resource_type)
                .into_iter()
                .map(|(name, value)| (name, Value::string(value)))
                .collect(),
        )
    };
    // The browser's brand colors (STRT_QUASAR_CONFIG `brand`, as qapps.xml merges it) are the roles' colors too,
    // under the theme's own STRT_TUI_COLORS, which win.
    let mut colors = Item::default();
    for text in rows("STRT_QUASAR_CONFIG") {
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(config) => {
                let brand = config.get("brand").and_then(serde_json::Value::as_object);
                for (name, value) in brand.into_iter().flatten() {
                    let role =
                        ["primary", "secondary", "positive", "negative", "warning", "info"].contains(&name.as_str());
                    if let (true, Some(color)) = (role, value.as_str()) {
                        colors.insert(name.clone(), Value::string(color));
                    }
                }
            }
            Err(err) => tracing::error!("Theme {theme} STRT_QUASAR_CONFIG is not JSON: {err}"),
        }
    }
    for (name, value) in pairs("STRT_TUI_COLORS") {
        colors.insert(name, Value::string(value));
    }
    let mut out = Item::default();
    out.insert("breakpoints".to_string(), Value::Map(breakpoints));
    out.insert("colors".to_string(), Value::Map(colors));
    out.insert("keys".to_string(), map("STRT_TUI_KEYS"));
    out.insert("drawerOpen".to_string(), flag_preference("TUI_DRAWER_OPEN"));
    out.insert("mouse".to_string(), flag_preference("TUI_MOUSE"));
    out.insert("keyScheme".to_string(), key_scheme(theme, &rows("STRT_TUI_KEY_SCHEME")));
    out.insert("entityWatch".to_string(), Value::Bool(entity_watch()));
    // how the user's numbers and times are written, for a form filled in with others
    out.insert("locale".to_string(), Value::string(l10n::locale()));
    let zone = l10n::time_zone();
    let zone = zone.iana_name().map(str::to_string);
    out.insert(
        "timeZone".to_string(),
        Value::string(zone.unwrap_or_else(l10n::server_time_zone_name)),
    );
    Value::Map(out)
}

/// Whether the user is told of changes to what a screen shows: the server has it on, and the user (or a group of theirs)
/// left it on, as for the browser (`QvtConfig.js`).
fn entity_watch() -> bool {
    let on = ExecutionContext::with_current(|ec| ec.factory().entity())
        .flatten()
        .is_some_and(|facade| facade.watches().enabled());
    on && flag_preference("ENTITY_WATCH") != Value::Bool(false)
}

/// The key schemes of the terminal client (`moqui_tui::KeyScheme`'s names).
const TUI_KEY_SCHEMES: [&str; 2] = ["modern", "classic"];

/// The terminal client's key scheme: the user's `TUI_KEYS` preference, else the theme's `STRT_TUI_KEY_SCHEME`; null for
/// neither, and the client uses Modern. A value that is not a scheme is logged and passed over.
fn key_scheme(theme: &str, theme_rows: &[String]) -> Value {
    let known = |text: &str| {
        let name = text.trim().to_ascii_lowercase();
        TUI_KEY_SCHEMES.contains(&name.as_str()).then_some(name)
    };
    match user::get_preference("TUI_KEYS") {
        Ok(Some(text)) if !text.trim().is_empty() => match known(&text) {
            Some(name) => return Value::string(name),
            None => tracing::warn!("Preference TUI_KEYS [{text}] is not modern or classic; it is left unset"),
        },
        Ok(_) => {}
        Err(err) => tracing::error!("Could not read preference TUI_KEYS for the shell: {err}"),
    }
    for row in theme_rows {
        match known(row) {
            Some(name) => return Value::string(name),
            None => {
                tracing::warn!("Theme {theme} STRT_TUI_KEY_SCHEME [{row}] is not modern or classic; it is left out")
            }
        }
    }
    Value::Null
}

/// A true or false preference of the user's terminal client: `TUI_DRAWER_OPEN` (F9's choice) and `TUI_MOUSE` (Alt+P's);
/// null when it is not set or not a boolean.
fn flag_preference(key: &str) -> Value {
    match user::get_preference(key) {
        Ok(Some(text)) => match text.trim() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            "" => Value::Null,
            other => {
                tracing::warn!("Preference {key} [{other}] is not true or false; it is left unset");
                Value::Null
            }
        },
        Ok(None) => Value::Null,
        Err(err) => {
            tracing::error!("Could not read preference {key} for the shell: {err}");
            Value::Null
        }
    }
}

/// The provider kinds of [`shell_providers`]: the keys of an app's `providers` in the shell data.
pub const PROVIDER_KINDS: [&str; 12] = [
    "quickCreate",
    "todaySources",
    "paletteActions",
    "paletteTypes",
    "paletteSources",
    "notificationTopics",
    "keymaps",
    "accountMenuItems",
    "assistPrompts",
    "responseActions",
    "pageActions",
    "fileOpeners",
];

/// `sri.getShellProviders(kind, everySuite)`: the providers of the apps the user may open, as `getShellData` gives them but without
/// the menus, record screens and counts, `{apps: [{name, title, image, imageType, path, providers: {<kind>: [...]}}]}`;
/// with a `kind` (one of [`PROVIDER_KINDS`]) only that list in each app's `providers`. A screen that reads the providers
/// (the tray's Today and Notifications panels) asks for this on each load. On a page of a suite only the apps of the suite and of
/// none are listed (`suites.rs`), but with `every_suite` those of all, as the launcher lists them. What all the user's apps
/// offer is kept per session (visit), user, locale and theme, and by the page parameters the request names where an app's
/// kinds follow them ([`App::follows_page`]), while the screens it was read from are current (a screen file that changes in
/// development, an app root added) for up to ten minutes, and dropped on a login or logout in the session. No user: no apps.
///
/// # Errors
///
/// Returns an error for a kind that is not a provider kind, or when the root screen of the request is not known.
pub fn shell_providers(state: &RenderState, kind: Option<&str>, every_suite: bool) -> Result<Value, Error> {
    let kind = kind.map(str::trim).filter(|kind| !kind.is_empty());
    if let Some(kind) = kind {
        if !PROVIDER_KINDS.contains(&kind) {
            return Err(Error::new(format!(
                "Shell provider kind {kind} is not one of {}",
                PROVIDER_KINDS.join(", ")
            )));
        }
    }
    let empty = || {
        let mut out = Item::default();
        out.insert("apps".to_string(), Value::List(Vec::new()));
        Value::Map(out)
    };
    let Some(user_id) = user::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Ok(empty());
    };
    let theme = sri::user_theme_id(Some(&user_id), QUASAR_THEME_TYPE, DEFAULT_QUASAR_THEME);
    let key = format!(
        "{}{user_id}\u{1}{}\u{1}{theme}",
        shell_providers_prefix(user::session::session_key().as_deref()),
        l10n::locale()
    );
    // a narrowed session (an agent's, Assist settings) sees fewer apps than the user's own: it neither reads nor keeps
    // the visit's entry
    let narrowed = crate::user::withhold::withheld().is_some();
    let page_key = format!("{key}\u{1}{}", web::named_page_parameters());
    let cached = if narrowed {
        None
    } else {
        let kept = |key: &str| state.facade.cached_shell_providers(&state.factory, key);
        kept(&key).or_else(|| kept(&page_key))
    };
    let all = match cached {
        Some(found) => found,
        None => {
            let shell = Shell::new(state)?;
            let quick_create = Shell::theme_value(&theme, "STRT_QUICK_CREATE");
            let mut apps = Vec::new();
            let mut defs: Vec<Arc<ScreenDef>> = Vec::new();
            let opened = shell.apps();
            let own_shells = suites::shells(&opened);
            for app in &opened {
                let suite = suites::suite_of(&app.def);
                let own = own_shells.iter().find(|(name, _)| *name == suite);
                let quick_create = match own {
                    Some((_, declared)) => declared.screen("quickCreate"),
                    None => quick_create.as_deref(),
                };
                for def in &app.defs {
                    if !defs.iter().any(|kept| Arc::ptr_eq(kept, def)) {
                        defs.push(Arc::clone(def));
                    }
                }
                let entry = shell.app_head(app).and_then(|head| {
                    head.map(|mut head| {
                        head.insert("suite".to_string(), text_or_null(suite));
                        shell.providers(app, quick_create).map(|providers| {
                            head.insert("providers".to_string(), providers);
                            head
                        })
                    })
                    .transpose()
                });
                match entry {
                    Ok(Some(entry)) => apps.push(Value::Map(entry)),
                    Ok(None) => {}
                    Err(err) => leave_app_out(&app.item.name, &app.item.location, &err),
                }
            }
            let mut out = Item::default();
            out.insert("apps".to_string(), Value::List(apps));
            let value = Value::Map(out);
            // read with authorization disabled, every app counts as permitted: never kept for the user's shell
            let unchecked = crate::context::ExecutionContext::with_current(|ec| ec.authz_disabled()).unwrap_or(false);
            if !unchecked && !narrowed {
                let key = if opened.iter().any(App::follows_page) {
                    page_key
                } else {
                    key
                };
                state.facade.put_shell_providers(key, value.clone(), defs);
            }
            value
        }
    };
    let Value::Map(mut out) = all else {
        return Ok(empty());
    };
    if let Some(Value::List(apps)) = out.get_mut("apps") {
        let suite_in = |app: &Value| match app {
            Value::Map(app) => app
                .get("suite")
                .filter(|suite| !is_empty(suite))
                .map(to_plain_string)
                .unwrap_or_default(),
            _ => String::new(),
        };
        if !every_suite {
            let names: Vec<String> = apps.iter().map(suite_in).collect();
            if let Some(page) = suites::of_page(names.iter().map(String::as_str)) {
                apps.retain(|app| suites::is_for(Some(&page), &suite_in(app)));
            }
        }
        // only the kind asked for in each app's providers
        let Some(kind) = kind else {
            return Ok(Value::Map(out));
        };
        for app in apps.iter_mut() {
            if let Value::Map(app) = app {
                if let Some(Value::Map(providers)) = app.get_mut("providers") {
                    providers.retain(|name, _| name == kind);
                }
            }
        }
    }
    Ok(Value::Map(out))
}

/// The start of the keys of [`shell_providers`] for a session (its visit; none outside a web request).
fn shell_providers_prefix(visit_id: Option<&str>) -> String {
    format!("{}\u{1}", visit_id.unwrap_or(""))
}

/// Drop the providers kept for the session of `visit_id`: a login or logout in it changes what the user may open.
pub(crate) fn forget_shell_providers(factory: &crate::context::ExecutionContextFactory, visit_id: Option<&str>) {
    super::ScreenFacade::of(factory).forget_shell_providers(&shell_providers_prefix(visit_id));
}

// ---- the palette search ----

/// A row of a source's answer with the keys the palette reads, as text or null.
fn row_of(row: &Value) -> Option<Value> {
    let Value::Map(row) = row else {
        return None;
    };
    let mut out = Item::default();
    for key in ["title", "subtitle", "icon", "url"] {
        let value = row
            .get(key)
            .filter(|value| !is_empty(value))
            .map_or(Value::Null, |value| Value::String(to_plain_string(value)));
        out.insert(key.to_string(), value);
    }
    Some(Value::Map(out))
}

/// Run one palette source: its group with up to `limit` rows, None when it answers none.
/// [`run_source`] as the app root that registered the source: its screen is pushed as the artifact the call runs
/// under, so the app's authorization record and its entity filters (the organization and personal contact filters of
/// the IronStone apps) apply to the source's finds, as they would in a screen of that app, and not those of the webroot
/// transition the search runs in.
fn run_source_in_app(
    app: &App,
    contexts: &AppContexts,
    source: &PaletteSource,
    text: &str,
    limit: usize,
    doc_types: &[String],
    id_match: bool,
) -> Result<Option<Value>, Error> {
    let found = run_in_app(&app.runs_as(), contexts, || {
        run_source(source, text, limit, doc_types, id_match)
    })?;
    Ok(found.flatten())
}

/// What the `context-service` of each app root set, for the providers of one search or call: it is called once for each app.
#[derive(Default)]
pub struct AppContexts(std::cell::RefCell<BTreeMap<String, Option<BTreeMap<String, Value>>>>);

/// Set what a provider of `app` is of, in the app's frame, by its root's `context-service`: a service called with `appName` and what the
/// request's header says of the page parameters the root declares, which leaves it in `ec.user.context`. False when it
/// answers `available` false: the app has nothing for this user now, and its providers are left out.
fn enter_context(app: &ProviderApp, contexts: &AppContexts) -> Result<bool, Error> {
    if app.context_service.is_empty() {
        return Ok(true);
    }
    let known = contexts.0.borrow().get(&app.name).cloned();
    if let Some(kept) = known {
        let is_available = kept.is_some();
        if let Some(kept) = kept {
            ExecutionContext::with_current(|ec| *ec.user_context() = kept);
        }
        return Ok(is_available);
    }
    let mut parameters = BTreeMap::from([("appName".to_string(), Value::string(&app.name))]);
    // the request is the page's only while this context works for one (not for work done as another user)
    if ExecutionContext::with_current(ExecutionContext::page_suite)
        .flatten()
        .is_some()
    {
        for name in &app.page_parameters {
            if let Some(value) = web::page_parameter(name) {
                parameters.insert(name.clone(), Value::string(value));
            }
        }
    }
    let options = crate::service::call::CallOptions {
        require_new_transaction: Some(true),
        ..Default::default()
    };
    let answer = crate::service::shell::call_tolerant_with(&app.context_service, &parameters, &options)?;
    let is_available = answer
        .get("available")
        .is_none_or(|available| is_empty(available) || to_plain_string(available) != "false");
    let set = is_available
        .then(|| ExecutionContext::with_current(|ec| ec.user_context().clone()))
        .flatten();
    contexts.0.borrow_mut().insert(app.name.clone(), set);
    Ok(is_available)
}

/// Run `body` as the app root `app`: its screen is pushed as the artifact the call runs under, so the app's
/// authorization record and entity filters apply, then popped. The app's frame is a check, not a hit: untracked
/// before the body runs, so the body's spans are children of the request's.
///
/// The body's authorization toggles end with it, as its frame does, however it ends (a return, an error, a panic that
/// unwinds through it): a `disableAuthz()` or `enableAuthz()` of its scripts, or of a service it calls, never reaches
/// the caller or the next provider ([`ExecutionContext::keep_authz`]). So does what it sets in `ec.user.context`, such as the
/// organization the entity filters hold it to ([`ExecutionContext::keep_user_context`]).
///
/// The body begins with the caller's user context, what the page is of. An app of another suite than the page's begins with an empty
/// one, as with no page: what the page set is of its own suite. Then the root's `context-service` runs ([`enter_context`]);
/// None when it says that the app has nothing for this user.
///
/// # Errors
///
/// Returns an error when the user may not view the app root, the context service's error, or the body's.
pub fn run_in_app<T>(
    app: &ProviderApp,
    contexts: &AppContexts,
    body: impl FnOnce() -> Result<T, Error>,
) -> Result<Option<T>, Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::keep_authz);
    let _user = ExecutionContext::with_current(ExecutionContext::keep_user_context);
    ExecutionContext::with_current(|ec| {
        let page = ec.page_suite().unwrap_or_default();
        if !page.is_empty() && !app.suite.is_empty() && page != app.suite {
            ec.user_context().clear();
        }
    });
    ExecutionContext::with_current(|ec| {
        // The app's frame is decided by the user's own authorization records, as the shell decides the apps the user may
        // open, not inherited from the caller: an inheritable always-allow below it (a service group's, such as the XMPP
        // client services that add#Member is one of) would authorize it with that record, and the body would run with
        // none of the app's entity filters (DC-UI-043). What the body calls then inherits from the app's frame.
        let base = ec.begin_isolated_check();
        let pushed = ec.push_checked(
            "AT_XML_SCREEN",
            &app.location,
            "view",
            Authz::required_if(app.requires_authentication),
            Tarpit::Skip,
            None,
        );
        ec.end_isolated_check(base);
        pushed?;
        ec.untrack_hit();
        Ok::<(), crate::context::Error>(())
    })
    .unwrap_or(Ok(()))?;
    let frame = AppFrame { pushed: true };
    let answer = match enter_context(app, contexts) {
        Ok(true) => body().map(Some),
        Ok(false) => Ok(None),
        Err(err) => Err(err),
    };
    frame.pop()?;
    answer
}

/// [`run_in_app`] for a provider: under its app root and then the screens down to the one that guards it, each pushed as a
/// render of that screen pushes them, so a section's own record decides and gives the entity filters, as the app root's does
/// where the section has none.
///
/// # Errors
///
/// Returns an error when the user may not view one of the screens, or the body's error.
pub fn run_in_provider<T>(
    declared: &DeclaredProvider,
    contexts: &AppContexts,
    body: impl FnOnce() -> Result<T, Error>,
) -> Result<Option<T>, Error> {
    run_in_app(&declared.app, contexts, || {
        let mut frames = Vec::with_capacity(declared.guards.len());
        for (at, (location, requires_authentication)) in declared.guards.iter().enumerate() {
            let required = *requires_authentication && at + 1 == declared.guards.len();
            ExecutionContext::with_current(|ec| {
                ec.push_checked(
                    "AT_XML_SCREEN",
                    location,
                    "view",
                    Authz::required_if(required),
                    Tarpit::Skip,
                    None,
                )?;
                ec.untrack_hit();
                Ok::<(), crate::context::Error>(())
            })
            .unwrap_or(Ok(()))?;
            frames.push(AppFrame { pushed: true });
        }
        let answer = body();
        while let Some(frame) = frames.pop() {
            frame.pop()?;
        }
        answer
    })
}

/// The app's frame of [`run_in_app`]: popped by [`AppFrame::pop`] after the body, or when a panic unwinds through it.
struct AppFrame {
    pushed: bool,
}

impl AppFrame {
    fn pop(mut self) -> Result<(), Error> {
        self.pushed = false;
        ExecutionContext::with_current(ExecutionContext::pop).unwrap_or(Ok(()))
    }
}

impl Drop for AppFrame {
    fn drop(&mut self) {
        if self.pushed {
            if let Some(Err(err)) = ExecutionContext::with_current(ExecutionContext::pop) {
                tracing::warn!(error = %err, "Could not pop an app's frame after its body panicked");
            }
        }
    }
}

fn run_source(
    source: &PaletteSource,
    text: &str,
    limit: usize,
    doc_types: &[String],
    id_match: bool,
) -> Result<Option<Value>, Error> {
    let mut parameters = BTreeMap::new();
    parameters.insert("text".to_string(), Value::string(text));
    parameters.insert("limit".to_string(), Value::I64(i64::try_from(limit).unwrap_or(5)));
    parameters.insert(
        "docTypes".to_string(),
        Value::List(doc_types.iter().map(Value::string).collect()),
    );
    if id_match {
        parameters.insert("idMatch".to_string(), Value::Bool(true));
    }
    let answer = crate::service::shell::call_tolerant(&source.service, &parameters)?;
    let rows: Vec<Value> = match answer.get("rows") {
        Some(Value::List(rows)) => rows.iter().filter_map(row_of).take(limit).collect(),
        Some(value) if !is_empty(value) => return Err(Error::new("its rows are not a list")),
        _ => Vec::new(),
    };
    if rows.is_empty() {
        return Ok(None);
    }
    let mut out = Item::default();
    out.insert("group".to_string(), Value::string(&source.group));
    out.insert("label".to_string(), Value::string(source_label(source)?));
    out.insert("icon".to_string(), text_or_null(&source.icon));
    out.insert("prefix".to_string(), text_or_null(&source.prefix));
    out.insert("rows".to_string(), Value::List(rows));
    out.insert(
        "moreUrl".to_string(),
        answer
            .get("moreUrl")
            .filter(|value| !is_empty(value))
            .map_or(Value::Null, |value| Value::String(to_plain_string(value))),
    );
    Ok(Some(Value::Map(out)))
}

/// `sri.getShellSearch(text, groups, limit)`: the palette groups of the `shellSearch` transition, or None when a 401
/// was sent for a request with no user. The sources are the `palette-source` providers of the app roots the user may
/// open, in sequence order, narrowed to `groups` (a comma list of group names) when given. Each gets the text, the
/// limit (default 5) and the union of those apps' `palette-type` document types; one with an `id-pattern` runs only
/// when the whole text matches it, with `idMatch`. On a page of a suite only the apps of the suite and of none are asked, before a source
/// that two apps register is taken once. A source that fails is logged by group and service and left out,
/// and so is one that answers no rows. An empty text runs nothing.
///
/// # Errors
///
/// Returns an error when the root screen of the request is not known.
pub fn shell_search(state: &RenderState, text: &str, groups: &str, limit: &str) -> Result<Option<Value>, Error> {
    if user::current_username()?.is_none() {
        web::send_json_error(401, "Authentication required");
        return Ok(None);
    }
    let text = text.trim();
    let limit = limit
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|count| *count > 0)
        .map_or(DEFAULT_LIMIT, |count| count.min(MAX_LIMIT));
    let wanted: BTreeSet<&str> = groups
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    let mut out_groups = Vec::new();
    if !text.is_empty() {
        let shell = Shell::new(state)?;
        let mut apps = shell.apps();
        let page = suites::of_page(apps.iter().map(|app| suites::suite_of(&app.def)));
        apps.retain(|app| suites::is_for(page.as_deref(), suites::suite_of(&app.def)));
        let contexts = AppContexts::default();
        let mut doc_types: Vec<String> = Vec::new();
        let mut sources: Vec<(&App, &PaletteSource)> = Vec::new();
        for app in &apps {
            let Some(providers) = app.def.shell_providers.as_ref() else {
                continue;
            };
            for doc_type in &providers.palette_types {
                if !doc_types.contains(doc_type) {
                    doc_types.push(doc_type.clone());
                }
            }
            for source in &providers.palette_sources {
                // the same source registered by two apps runs once
                if !sources
                    .iter()
                    .any(|(_, other)| other.group == source.group && other.service == source.service)
                {
                    sources.push((app, source));
                }
            }
        }
        sources.sort_by_key(|(_, source)| source.sequence.unwrap_or(0));
        for (app_root, source) in sources {
            let app = app_root.item.name.as_str();
            if !wanted.is_empty() && !wanted.contains(source.group.as_str()) {
                continue;
            }
            let id_match = !source.id_pattern.is_empty();
            if id_match {
                match moqui_lib::object::regex_full_match(text, &source.id_pattern) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(err) => {
                        tracing::error!(
                            "Palette source {} ({}) of app {app} has an id-pattern that is not a regular expression: {err}",
                            source.group,
                            source.service
                        );
                        continue;
                    }
                }
            }
            match run_source_in_app(app_root, &contexts, source, text, limit, &doc_types, id_match) {
                Ok(Some(group)) => out_groups.push(group),
                Ok(None) => {}
                Err(err) => tracing::error!(
                    "Leaving palette group {} ({}) of app {app} out of the search: {err}",
                    source.group,
                    source.service
                ),
            }
        }
    }
    let mut out = Item::default();
    out.insert("groups".to_string(), Value::List(out_groups));
    Ok(Some(Value::Map(out)))
}
