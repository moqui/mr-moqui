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

//! The screen index: every screen under a path of a root, with its title, the titles above it and the transitions
//! that run something, for the agent's discovery (plans: assist agent security granularity, phase 4). It reads the
//! definitions only; whether a user may open a screen or run a transition is [`super::path_decision`]'s to say, and
//! whether a subscreens item's user group lets the user reach it is the caller's to ask
//! ([`IndexedScreen::user_groups`]).
//!
//! An index is kept for its root and path while every definition it was read from is current (the screen files'
//! modified times and the `SubscreensItem` rows, [`ScreenFacade::is_current`]), so a reload or a new mount builds it
//! again. A subscreen that did not load is tried again by a new index once [`FAILED_RETRY`] has passed, so a fix shows
//! without a reload of its parent. A dev preview overlay's screens are its own, so an index is not kept while one is
//! active.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::sync::lock;

use super::cache::ScreenFacade;
use super::definition::{Implicit, ScreenDef, SubscreensItem};
use crate::context::{Error, ExecutionContextFactory};

/// How deep the walk goes below its top, against a screen that mounts an ancestor.
const MAX_DEPTH: usize = 16;
/// The most screens one index holds.
const MAX_SCREENS: usize = 20_000;
/// How long an index with a subscreen that did not load is kept before it is built again.
pub const FAILED_RETRY: Duration = Duration::from_secs(10);

/// The screens under a path of a root, in menu order, each after its parent.
#[derive(Debug)]
pub struct ScreenIndex {
    pub screens: Vec<IndexedScreen>,
    /// Each definition it was read from, once.
    defs: Vec<Arc<ScreenDef>>,
    /// The locations of the subscreens that did not load.
    failed: Vec<String>,
    built: Instant,
}

/// A screen of the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedScreen {
    /// From the root, `/apps/system/Security/UserAccount`.
    pub path: String,
    pub location: String,
    /// The subscreens item's menu title, else the screen's default menu title, else its name.
    pub title: String,
    /// The titles of the screens above it, below the top of the index (`System › Security`).
    pub trail: String,
    /// Whether its subscreens item puts it in the menu.
    pub in_menu: bool,
    /// The user groups the subscreens items of its path are limited to (`SubscreensItem.userGroupId`, other than
    /// `ALL_USERS`): a user outside any of them may not reach it, as a render refuses it.
    pub user_groups: Vec<String>,
    /// The transitions that run actions or a service ([`IndexedTransition`]); the implicit ones and those that only
    /// go somewhere are left out.
    pub transitions: Vec<IndexedTransition>,
    /// The tools it defines for agents ([`super::agent_tools`]); none for a screen that offers none, as one below a
    /// screen with `ai-opt-out`.
    pub tools: Vec<IndexedTool>,
}

/// A tool for agents of an indexed screen. Whether the user may run it, and its parameters, are
/// [`super::agent_tools::screen_tools`]'s to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedTool {
    pub name: String,
    pub title: String,
    pub description: String,
    pub read_only: bool,
}

/// A transition of an indexed screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedTransition {
    pub name: String,
    /// Lowercase HTTP method, or `any`.
    pub method: String,
    /// Its single service, when it calls one.
    pub service: Option<String>,
    /// It may change data: it runs actions and is not `read-only` (the agent's writes are held for approval).
    pub writes: bool,
    /// The action its `AT_XML_SCREEN_TRANS` frame is checked for.
    pub authz_action: String,
}

impl ScreenIndex {
    /// Whether every definition it was read from is current, and a subscreen that did not load is not due to be
    /// tried again.
    fn current(&self, factory: &ExecutionContextFactory, facade: &ScreenFacade) -> bool {
        (self.failed.is_empty() || self.built.elapsed() < FAILED_RETRY)
            && self.defs.iter().all(|def| facade.is_current(factory, def))
    }

    /// The locations of the subscreens that did not load when it was built.
    pub fn failed(&self) -> &[String] {
        &self.failed
    }
}

type Kept = Mutex<HashMap<String, Arc<ScreenIndex>>>;

/// The index of the screens at and under `top` (a path from `root` such as `/apps`; empty for the whole tree), kept
/// while its definitions are current. A screen below the top that does not load is logged and left out, with the
/// screens under it.
///
/// # Errors
///
/// Returns an error when the root or a screen of `top` does not load, or `top` names no subscreen.
pub fn screen_index(factory: &ExecutionContextFactory, root: &str, top: &str) -> Result<Arc<ScreenIndex>, Error> {
    let facade = ScreenFacade::of(factory);
    let key = format!("{root}\n{top}");
    let keep = !super::overlay::active();
    let kept = factory.extension::<Kept>(|_| Mutex::new(HashMap::new()));
    // a screen that failed before and is tried again is logged once, at its first failure
    let mut known_failed: Vec<String> = Vec::new();
    if keep {
        let found = lock(&kept).get(&key).cloned();
        match found {
            Some(index) if index.current(factory, &facade) => return Ok(index),
            Some(index) => known_failed.clone_from(&index.failed),
            None => {}
        }
    }
    let index = Arc::new(build(factory, &facade, root, top, &known_failed)?);
    if keep {
        lock(&kept).insert(key, Arc::clone(&index));
    }
    Ok(index)
}

/// Whether [`screen_index`] was built here before for `root` and `top`. The first one reads every screen, which takes seconds;
/// a later one only those that changed.
pub fn is_built(factory: &ExecutionContextFactory, root: &str, top: &str) -> bool {
    let kept = factory.extension::<Kept>(|_| Mutex::new(HashMap::new()));
    let built = lock(&kept).contains_key(&format!("{root}\n{top}"));
    built
}

/// What a build gathers beside the screens.
struct Building<'a> {
    factory: &'a ExecutionContextFactory,
    facade: &'a ScreenFacade,
    index: ScreenIndex,
    seen: HashSet<String>,
    full: bool,
    /// The subscreens that did not load in the index this one replaces, logged then.
    known_failed: &'a [String],
}

impl Building<'_> {
    fn keep_def(&mut self, def: &Arc<ScreenDef>) {
        if self.seen.insert(def.location.clone()) {
            self.index.defs.push(Arc::clone(def));
        }
    }
}

fn build(
    factory: &ExecutionContextFactory,
    facade: &ScreenFacade,
    root: &str,
    top: &str,
    known_failed: &[String],
) -> Result<ScreenIndex, Error> {
    let mut def = facade.screen_def(factory, root)?;
    let mut building = Building {
        factory,
        facade,
        index: ScreenIndex {
            screens: Vec::new(),
            defs: Vec::new(),
            failed: Vec::new(),
            built: Instant::now(),
        },
        seen: HashSet::new(),
        full: false,
        known_failed,
    };
    building.keep_def(&def);
    let mut path = String::new();
    let mut title = titled("", &def.default_menu_title, &def.screen_name);
    let mut in_menu = true;
    let mut user_groups = Vec::new();
    let mut opted_out = def.ai_opt_out;
    for name in top.split('/').filter(|name| !name.is_empty()) {
        let item = def
            .subscreens
            .get(name)
            .ok_or_else(|| Error::new(format!("{top} names no subscreen of {root}")))?;
        let child = facade.screen_def(factory, &item.location)?;
        title = titled(&item.menu_title, &child.default_menu_title, name);
        in_menu = item.menu_include;
        add_group(&mut user_groups, item);
        def = child;
        opted_out |= def.ai_opt_out;
        building.keep_def(&def);
        path.push('/');
        path.push_str(name);
    }
    let mut ancestors = vec![def.location.clone()];
    walk(
        &mut building,
        &def,
        Place {
            path,
            title,
            trail: Vec::new(),
            in_menu,
            user_groups,
            opted_out,
        },
        &mut ancestors,
    );
    Ok(building.index)
}

/// Where a screen is: its path, title, the titles above it, whether its item is in the menu, the user groups of the
/// items of its path.
struct Place {
    path: String,
    title: String,
    trail: Vec<String>,
    in_menu: bool,
    user_groups: Vec<String>,
    /// A screen of the path, this one among them, is kept from agents (`ai-opt-out`).
    opted_out: bool,
}

fn add_group(groups: &mut Vec<String>, item: &SubscreensItem) {
    if let Some(group) = item
        .user_group_id
        .as_deref()
        .filter(|group| !group.is_empty() && *group != "ALL_USERS")
    {
        if !groups.iter().any(|known| known == group) {
            groups.push(group.to_string());
        }
    }
}

fn walk(building: &mut Building<'_>, def: &Arc<ScreenDef>, place: Place, ancestors: &mut Vec<String>) {
    if building.index.screens.len() >= MAX_SCREENS {
        if !building.full {
            building.full = true;
            tracing::error!(
                max = MAX_SCREENS,
                "the screen index is full; the screens past it are left out of discovery"
            );
        }
        return;
    }
    building.index.screens.push(IndexedScreen {
        path: if place.path.is_empty() {
            "/".to_string()
        } else {
            place.path.clone()
        },
        location: def.location.clone(),
        title: place.title.clone(),
        trail: place.trail.join(" › "),
        in_menu: place.in_menu,
        user_groups: place.user_groups.clone(),
        transitions: transitions_of(def),
        tools: if place.opted_out { Vec::new() } else { tools_of(def) },
    });
    if ancestors.len() > MAX_DEPTH {
        return;
    }
    // the titles under the top: the top's own is not in its screens' trails
    let mut trail = place.trail;
    if ancestors.len() > 1 {
        trail.push(place.title);
    }
    for item in def.subscreens.sorted() {
        if ancestors.contains(&item.location) {
            continue;
        }
        let child = match building.facade.screen_def(building.factory, &item.location) {
            Ok(child) => child,
            Err(err) => {
                if building.known_failed.contains(&item.location) {
                    tracing::debug!(screen = %item.location, error = %err, "a screen is still left out of the screen index");
                } else {
                    tracing::info!(screen = %item.location, error = %err, "a screen is left out of the screen index");
                }
                building.index.failed.push(item.location.clone());
                continue;
            }
        };
        building.keep_def(&child);
        let mut user_groups = place.user_groups.clone();
        add_group(&mut user_groups, item);
        ancestors.push(item.location.clone());
        walk(
            building,
            &child,
            Place {
                path: format!("{}/{}", place.path, item.name),
                title: titled(&item.menu_title, &child.default_menu_title, &item.name),
                trail: trail.clone(),
                in_menu: place.in_menu && item.menu_include,
                user_groups,
                opted_out: place.opted_out || child.ai_opt_out,
            },
            ancestors,
        );
        ancestors.pop();
    }
}

/// The first title that is set, without a `##` suffix (an index is kept for every user, so it is not localized).
fn titled(menu_title: &str, default_title: &str, name: &str) -> String {
    [menu_title, default_title]
        .into_iter()
        .map(|title| crate::l10n::without_suffix(title.trim()).trim())
        .find(|title| !title.is_empty())
        .unwrap_or(name)
        .to_string()
}

/// The transitions of `def` that run something, in their order: not an implicit one, and with actions or a service.
fn transitions_of(def: &ScreenDef) -> Vec<IndexedTransition> {
    def.transitions
        .iter()
        .filter(|transition| transition.implicit == Implicit::None && super::render::runs_actions(transition))
        .map(|transition| IndexedTransition {
            name: transition.name.clone(),
            method: transition.method.clone(),
            service: transition.single_service.clone().filter(|service| !service.is_empty()),
            writes: !transition.read_only,
            authz_action: super::render::transition_authz_action(transition),
        })
        .collect()
}

fn tools_of(def: &ScreenDef) -> Vec<IndexedTool> {
    if !super::agent_tools::offers(def) {
        return Vec::new();
    }
    def.agent_tools
        .iter()
        .map(|tool| IndexedTool {
            name: tool.name.clone(),
            title: tool.title.clone(),
            description: tool.description.clone(),
            read_only: tool.read_only(),
        })
        .collect()
}

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;
