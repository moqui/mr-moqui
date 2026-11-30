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
//! definitions only; whether a user may open a screen or run a transition is [`super::path_decision`]'s to say.
//!
//! An index is kept for its root and path while every definition it was read from is current (the screen files'
//! modified times and the `SubscreensItem` rows, [`ScreenFacade::is_current`]), so a reload or a new mount builds it
//! again. A dev preview overlay's screens are its own, so an index is not kept while one is active.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use moqui_lib::sync::lock;

use super::cache::ScreenFacade;
use super::definition::{Implicit, ScreenDef};
use crate::context::{Error, ExecutionContextFactory};

/// How deep the walk goes below its top, against a screen that mounts an ancestor.
const MAX_DEPTH: usize = 16;
/// The most screens one index holds.
const MAX_SCREENS: usize = 20_000;

/// The screens under a path of a root, in menu order, each after its parent.
#[derive(Debug, Default)]
pub struct ScreenIndex {
    pub screens: Vec<IndexedScreen>,
    defs: Vec<Arc<ScreenDef>>,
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
    /// The transitions that run actions or a service ([`IndexedTransition`]); the implicit ones and those that only
    /// go somewhere are left out.
    pub transitions: Vec<IndexedTransition>,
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
    /// Whether every definition it was read from is current.
    fn current(&self, factory: &ExecutionContextFactory, facade: &ScreenFacade) -> bool {
        self.defs.iter().all(|def| facade.is_current(factory, def))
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
    if keep {
        let found = lock(&kept).get(&key).cloned();
        if let Some(index) = found.filter(|index| index.current(factory, &facade)) {
            return Ok(index);
        }
    }
    let index = Arc::new(build(factory, &facade, root, top)?);
    if keep {
        lock(&kept).insert(key, Arc::clone(&index));
    }
    Ok(index)
}

fn build(
    factory: &ExecutionContextFactory,
    facade: &ScreenFacade,
    root: &str,
    top: &str,
) -> Result<ScreenIndex, Error> {
    let mut def = facade.screen_def(factory, root)?;
    let mut index = ScreenIndex {
        screens: Vec::new(),
        defs: vec![Arc::clone(&def)],
    };
    let mut path = String::new();
    let mut title = titled("", &def.default_menu_title, &def.screen_name);
    let mut in_menu = true;
    for name in top.split('/').filter(|name| !name.is_empty()) {
        let item = def
            .subscreens
            .get(name)
            .ok_or_else(|| Error::new(format!("{top} names no subscreen of {root}")))?;
        title = titled(&item.menu_title, &def_title_of(facade, factory, &item.location)?, name);
        in_menu = item.menu_include;
        def = facade.screen_def(factory, &item.location)?;
        index.defs.push(Arc::clone(&def));
        path.push('/');
        path.push_str(name);
    }
    let mut ancestors = vec![def.location.clone()];
    walk(
        factory,
        facade,
        &mut index,
        &def,
        Place {
            path,
            title,
            trail: Vec::new(),
            in_menu,
        },
        &mut ancestors,
    );
    Ok(index)
}

/// Where a screen is: its path, title, the titles above it, whether its item is in the menu.
struct Place {
    path: String,
    title: String,
    trail: Vec<String>,
    in_menu: bool,
}

fn walk(
    factory: &ExecutionContextFactory,
    facade: &ScreenFacade,
    index: &mut ScreenIndex,
    def: &Arc<ScreenDef>,
    place: Place,
    ancestors: &mut Vec<String>,
) {
    if index.screens.len() >= MAX_SCREENS {
        return;
    }
    index.screens.push(IndexedScreen {
        path: if place.path.is_empty() {
            "/".to_string()
        } else {
            place.path.clone()
        },
        location: def.location.clone(),
        title: place.title.clone(),
        trail: place.trail.join(" › "),
        in_menu: place.in_menu,
        transitions: transitions_of(def),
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
        let child = match facade.screen_def(factory, &item.location) {
            Ok(child) => child,
            Err(err) => {
                tracing::info!(screen = %item.location, error = %err, "a screen is left out of the screen index");
                continue;
            }
        };
        index.defs.push(Arc::clone(&child));
        ancestors.push(item.location.clone());
        walk(
            factory,
            facade,
            index,
            &child,
            Place {
                path: format!("{}/{}", place.path, item.name),
                title: titled(&item.menu_title, &child.default_menu_title, &item.name),
                trail: trail.clone(),
                in_menu: place.in_menu && item.menu_include,
            },
            ancestors,
        );
        ancestors.pop();
    }
}

fn def_title_of(facade: &ScreenFacade, factory: &ExecutionContextFactory, location: &str) -> Result<String, Error> {
    Ok(facade.screen_def(factory, location)?.default_menu_title.clone())
}

fn titled(menu_title: &str, default_title: &str, name: &str) -> String {
    [menu_title, default_title]
        .into_iter()
        .map(str::trim)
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

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;
