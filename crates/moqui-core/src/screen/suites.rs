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

//! Suites of apps on one server (docs/ui/Qvt-Client.md, "Suites"): an app root says with `suite` on its `shell-providers` which it
//! is of, and a root that says none is of every one. One root of a suite may declare the suite's own shell (`shell-suite`): the
//! screens of its tray and buttons, and its counts. A suite without one has the shell of the user's theme.
//!
//! The suite of a page is that of the app root its path is under. A request under no root that says one (the palette's search, REST, an
//! app of every suite) names in [`SUITE_HEADER`] the suite its page is of, the one the person came from. That is the caller's
//! word, so it only chooses among what the user has: a suite none of whose apps the user may open is no suite, no right,
//! filter or organization follows from it, and what it leaves out are other providers of the user's own. Of a hook whose
//! providers refuse, `service/shell.rs` says what it may leave out ([`super::shell::REFUSAL_HOOKS`]).
//!
//! The suite is kept with the execution context ([`ExecutionContext::page_suite`]), so a job, a socket or work done as another user
//! has none.

use std::collections::BTreeSet;
use std::sync::Arc;

use moqui_lib::node::MNode;

use super::definition::ScreenDef;
use super::shell::App;
use super::url::ScreenUrlInfo;
use crate::context::{ExecutionContext, ExecutionContextFactory, PageSuiteScope};
use crate::web::WebRequest;

/// The suite of the page a request is of, for a path that does not say it.
pub const SUITE_HEADER: &str = "X-Moqui-Suite";

/// The attributes of a `shell-suite` that name a screen, and their `shell` keys in the shell data.
const SCREENS: [(&str, &str); 8] = [
    ("tray-today", "trayToday"),
    ("tray-chat", "trayChat"),
    ("tray-notifications", "trayNotifications"),
    ("tray-dialer", "trayDialer"),
    ("quick-create", "quickCreate"),
    ("mail-screen", "mailScreen"),
    ("messages-screen", "messagesScreen"),
    ("calls-screen", "callsScreen"),
];

/// A `shell-suite`: the shell of a suite, in place of the theme's values.
#[derive(Clone, Debug, Default)]
pub struct ShellSuite {
    /// By `shell` key, the paths under the apps root it names.
    screens: Vec<(&'static str, String)>,
    /// The service of its badge counts, called as the theme's `STRT_SHELL_COUNTS_SERVICE` is; empty for none.
    pub counts_service: String,
}

impl ShellSuite {
    pub(super) fn of(node: &MNode) -> Self {
        let text = |name: &str| node.attribute(name).unwrap_or_default().trim().to_string();
        Self {
            screens: SCREENS
                .iter()
                .map(|(attribute, key)| (*key, text(attribute)))
                .filter(|(_, path)| !path.is_empty())
                .collect(),
            counts_service: text("counts-service"),
        }
    }

    /// The path under the apps root of the screen of a `shell` key.
    pub fn screen(&self, key: &str) -> Option<&str> {
        self.screens
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, path)| path.as_str())
    }
}

/// The suite an app root says it is of, empty for none.
pub(super) fn suite_of(root: &ScreenDef) -> &str {
    root.shell_providers
        .as_ref()
        .map_or("", |providers| providers.suite.as_str())
}

/// The shell an app root declares for its suite.
pub(super) fn shell_of(root: &ScreenDef) -> Option<&ShellSuite> {
    root.shell_providers.as_ref()?.shell_suite.as_ref()
}

/// Settle the suite of the page at `info` until the guard drops: its app root's, else the one `request` names, else none (empty).
/// A render within another that neither says one of stays of that one's page.
pub(super) fn enter_page(info: &ScreenUrlInfo, request: Option<&WebRequest>) -> Option<PageSuiteScope> {
    let mut suite = info.app_root().map_or("", |root| suite_of(root));
    if suite.is_empty() {
        suite = request
            .and_then(|request| request.header(SUITE_HEADER))
            .unwrap_or_default()
            .trim();
    }
    if suite.is_empty() && page_suite().is_some() {
        return None;
    }
    ExecutionContext::with_current(|ec| ec.enter_page_suite(Some(suite.to_string())))
}

/// Run `body`, which counts for the shell of `suite` (empty for the theme's), as a page of it: with nothing in the user context
/// that a page of another suite set.
pub(crate) fn counting_for<T>(suite: &str, own_shells: &[(String, String)], body: impl FnOnce() -> T) -> T {
    let page = page_suite().unwrap_or_default();
    let page_shell = if own_shells.iter().any(|(own, _)| *own == page) {
        page.as_str()
    } else {
        ""
    };
    let _user = ExecutionContext::with_current(ExecutionContext::keep_user_context);
    if page_shell != suite {
        ExecutionContext::with_current(|ec| ec.user_context().clear());
    }
    let _page = ExecutionContext::with_current(|ec| ec.enter_page_suite(Some(suite.to_string())));
    body()
}

/// The suite of the page, when one of `suites` (those of the apps the user may open) is it. None for no page, a page of no suite,
/// and a suite the user has no app of: then nothing is left out.
pub(super) fn of_page<'a>(mut suites: impl Iterator<Item = &'a str>) -> Option<String> {
    let page = page_suite().filter(|page| !page.is_empty())?;
    suites.any(|suite| suite == page).then_some(page)
}

fn page_suite() -> Option<String> {
    ExecutionContext::with_current(ExecutionContext::page_suite).flatten()
}

/// Whether what an app of `suite` offers is for a page of `page` ([`of_page`]).
pub(super) fn is_for(page: Option<&str>, suite: &str) -> bool {
    suite.is_empty() || page.is_none_or(|page| page == suite)
}

/// The suites with a shell of their own that `apps` declare, the first app's of each.
pub(super) fn shells(apps: &[App]) -> Vec<(&str, &ShellSuite)> {
    let mut out: Vec<(&str, &ShellSuite)> = Vec::new();
    for app in apps {
        let suite = suite_of(&app.def);
        if let Some(shell) = shell_of(&app.def).filter(|_| out.iter().all(|(known, _)| *known != suite)) {
            out.push((suite, shell));
        }
    }
    out
}

/// The app roots of `mounted` that `user_id` may open, asked as that user whoever the caller is; none for a closed account.
fn opened_by(user_id: &str, mounted: Vec<App>) -> Vec<App> {
    crate::user::as_user(user_id, || {
        mounted.into_iter().filter(App::is_permitted).collect::<Vec<_>>()
    })
    .unwrap_or_default()
}

/// The suites with a shell of their own that `user_id` has, each with its counts service (empty for none). Only the roots that
/// declare one are looked at, so a server with none asks nothing of the user.
pub(crate) fn shells_for(factory: &Arc<ExecutionContextFactory>, user_id: &str) -> Vec<(String, String)> {
    let declaring: Vec<App> = super::shell::mounted(factory)
        .into_iter()
        .filter(|app| shell_of(&app.def).is_some())
        .collect();
    if declaring.is_empty() {
        return Vec::new();
    }
    shells(&opened_by(user_id, declaring))
        .into_iter()
        .map(|(suite, shell)| (suite.to_string(), shell.counts_service.clone()))
        .collect()
}

/// The names under the apps root of the current user's apps that are of another suite than the page's ([`of_page`]).
pub(crate) fn apps_of_others(factory: &Arc<ExecutionContextFactory>) -> Vec<String> {
    if page_suite().is_none_or(|page| page.is_empty()) {
        return Vec::new();
    }
    // by what the user may open, also for a service that asks with authorization disabled
    let _checked = ExecutionContext::with_current(|ec| ec.require_authz());
    let mut apps = super::shell::mounted(factory);
    apps.retain(|app| !suite_of(&app.def).is_empty() && app.is_permitted());
    let page = of_page(apps.iter().map(|app| suite_of(&app.def)));
    apps.retain(|app| !is_for(page.as_deref(), suite_of(&app.def)));
    apps.iter().map(|app| app.name().to_string()).collect()
}

/// The notification topics that belong to another shell than the page's: the user finds them there, so this one neither lists nor counts
/// them. A topic belongs to the shells of the suites whose apps register it, one that an app of no suite registers to every one, and
/// one of an app the user may not open to nobody's. None with no page, and where the user has the theme's shell alone.
pub(crate) fn topics_of_others(factory: &Arc<ExecutionContextFactory>, user_id: &str) -> Vec<String> {
    let Some(page) = page_suite() else {
        return Vec::new();
    };
    let own: BTreeSet<String> = shells_for(factory, user_id)
        .into_iter()
        .map(|(suite, _)| suite)
        .collect();
    if own.is_empty() {
        return Vec::new();
    }
    let shell_name = |suite: &str| {
        if own.contains(suite) {
            suite.to_string()
        } else {
            String::new()
        }
    };
    let page = shell_name(&page);
    let mut here: BTreeSet<String> = BTreeSet::new();
    let mut elsewhere: Vec<App> = Vec::new();
    for app in super::shell::mounted(factory) {
        let Some(providers) = app.def.shell_providers.as_ref() else {
            continue;
        };
        if providers.notification_topics.is_empty() {
            continue;
        }
        if providers.suite.is_empty() || shell_name(&providers.suite) == page {
            here.extend(providers.notification_topics.iter().cloned());
        } else {
            elsewhere.push(app);
        }
    }
    let others: BTreeSet<String> = opened_by(user_id, elsewhere)
        .iter()
        .filter_map(|app| app.def.shell_providers.as_ref())
        .flat_map(|providers| providers.notification_topics.iter().cloned())
        .filter(|topic| !here.contains(topic))
        .collect();
    others.into_iter().collect()
}
