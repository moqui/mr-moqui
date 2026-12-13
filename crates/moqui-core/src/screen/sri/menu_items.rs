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

//! The menu items of a screen, and whether the user may view a screen.

use std::sync::Arc;

use super::active_def;
use crate::context::{Authz, Error, ExecutionContext, Tarpit};
use crate::screen::definition::{ScreenDef, SubscreensItem};
use crate::screen::render::RenderState;
use crate::screen::url::ScreenUrlInfo;
use crate::{l10n, script, user};

/// One item of a screen's menu: a subscreen with the URL of its minimal path.
#[derive(Clone, Debug, Default)]
pub struct MenuEntry {
    pub name: String,
    /// The subscreen takes parameters, so a list of applications leaves it out.
    pub has_parameters: bool,
    pub has_required_parameters: bool,
    /// The item's `menu-title`, localized (not expanded).
    pub title: String,
    pub url: String,
    pub disabled: bool,
    /// A required parameter of the item's screen path has no value here: Java's `getMenuData` (the browser apps' tabs)
    /// leaves such an item out, as a tab that opens with its record id missing.
    pub parameter_missing: bool,
    pub in_path: bool,
    pub image: String,
    pub image_type: String,
    /// The location of the item's screen.
    pub location: String,
    pub menu_index: Option<i64>,
    /// The component of a `component://` location, which an app list groups a suite's apps by; empty otherwise.
    pub component: String,
    /// The item's `menu-group` (else its screen's `default-menu-group`), localized: the caption the first of a run of
    /// items that share it is drawn under, as the menu data's `group`. Empty for none.
    pub group: String,
}

/// `getMenuSubscreensItems` of the active screen with what the macros ask of each item's URL: the
/// subscreens that appear in the menu, in menu order, that the user may view. An item whose entry fails is logged and
/// left out ([`crate::screen::menu::leave_out`]).
///
/// # Errors
///
/// Returns an error when the path of another screen cannot be resolved.
pub fn menu_items(
    state: &RenderState,
    screen_path: Option<&str>,
    include_non_menu: bool,
) -> Result<Vec<MenuEntry>, Error> {
    let root = state
        .url_info
        .path_defs
        .first()
        .map(|root| root.location.clone())
        .ok_or_else(|| Error::new("no root screen"))?;
    // The items of another screen: the path is resolved from the root, and its items are paths below it. Each item is
    // authorized under the screens from the root down to the screen whose items they are.
    let (def, prefix, mut parents) = match screen_path {
        Some(path) => {
            let names = crate::screen::url::resolve_screen_path(&state.factory, &root, &[], path)?.names;
            let info = ScreenUrlInfo::resolve(&state.factory, &root, &names, 0)?;
            // The screen the path names, not the default subscreen the walk goes on to.
            let named = info.path_defs.get(names.len()).unwrap_or(&info.target_screen);
            let above = info.path_defs[..names.len().min(info.path_defs.len())].to_vec();
            (Arc::clone(named), Some(names), above)
        }
        None => {
            let index = state.screen_path_index.get().min(state.url_info.path_defs.len());
            (active_def(state), None, state.url_info.path_defs[..index].to_vec())
        }
    };
    parents.push(Arc::clone(&def));
    let mut out = Vec::new();
    for item in def.subscreens.sorted().into_iter().filter(|item| {
        item.is_valid_in_current_context()
            && ((include_non_menu && !item.menu_include) || crate::screen::menu::included(&def.location, item))
    }) {
        match menu_entry(state, prefix.as_deref(), &parents, item) {
            Ok(Some(entry)) => out.push(entry),
            Ok(None) => {}
            Err(err) => crate::screen::menu::leave_out(&def.location, item, &err),
        }
    }
    Ok(out)
}

/// The entry of `item`, or None when its screen does not exist or the user may not view it below `parents`
/// ([`crate::screen::menu::permitted_under`]). `prefix` is the path of another screen whose items these are.
fn menu_entry(
    state: &RenderState,
    prefix: Option<&[String]>,
    parents: &[Arc<ScreenDef>],
    item: &SubscreensItem,
) -> Result<Option<MenuEntry>, Error> {
    let mut url = match prefix {
        Some(names) => {
            let mut full = names.to_vec();
            full.push(item.name.clone());
            crate::screen::urls::build_url_names(state, full)?
        }
        None => crate::screen::urls::build_url(state, &item.name)?,
    };
    if !url.exists {
        return Ok(None);
    }
    // on the page's path for a tui parent level loaded for a page below it, whose leaf its own path does not name
    let in_path = state.in_path_names().starts_with(&url.minimal_names);
    // The page and sort of the list being shown are not another screen's (a link or the current URL keeps them).
    if !in_path {
        url.drop_list_state();
    }
    let target = state.facade.screen_def(&state.factory, &item.location)?;
    if !crate::screen::menu::permitted_under(parents, &target) {
        return Ok(None);
    }
    // the screen's own condition, in the context the parent renders with (the path's always-actions and the parents'
    // actions have run)
    let parent = parents.last().map_or("", |def| def.location.as_str());
    if !crate::screen::menu::offered(parent, item, &target) {
        return Ok(None);
    }
    let disabled = match &item.disable_when {
        Some(expression) => script::eval_condition(expression)?,
        None => false,
    };
    let parameter_missing = url.info.as_ref().is_some_and(|info| {
        info.parameter_items
            .values()
            .any(|parameter| parameter.required && url.parameters.get(&parameter.name).is_none_or(String::is_empty))
    });
    // The image of the walk the URL was built from: resolving the full path again would count its default
    // subscreens as explicit, so a default's image would replace the item's own.
    let image = url
        .info
        .as_ref()
        .and_then(|info| info.menu_image.clone())
        .unwrap_or_default();
    Ok(Some(MenuEntry {
        name: item.name.clone(),
        has_parameters: !target.parameters.is_empty(),
        has_required_parameters: target.parameters.iter().any(|parameter| parameter.required),
        // localized here, so every template shows the words and not a `##` key; the templates expand it
        title: l10n::localize(&item.menu_title)?,
        url: url.minimal_path_url_with_params(),
        disabled,
        parameter_missing,
        in_path,
        image: image.0,
        image_type: image.1,
        location: item.location.clone(),
        menu_index: item.menu_index,
        component: item
            .location
            .strip_prefix("component://")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_default()
            .to_string(),
        group: if item.menu_group.is_empty() {
            String::new()
        } else {
            l10n::localize(&item.menu_group)?
        },
    }))
}

/// Whether the user may view a screen: a screen that requires authentication needs a user and
/// an authorization record. Without an execution context nothing is permitted.
pub(in crate::screen) fn screen_permitted(def: &ScreenDef) -> bool {
    screen_check(def).is_ok()
}

/// [`screen_permitted`], with the refusal: the push's error, or one of its own for a screen that wants a login and has
/// no user, or no execution context.
pub(in crate::screen) fn screen_check(def: &ScreenDef) -> Result<(), crate::context::Error> {
    let required = def.authentication == crate::screen::definition::Authentication::Required;
    if required && user::current_username().ok().flatten().is_none() {
        return Err(crate::context::Error::of_kind(
            crate::context::ErrorKind::AuthenticationRequired,
            "the screen requires a login",
        ));
    }
    ExecutionContext::with_current(|ec| {
        ec.push_checked(
            "AT_XML_SCREEN",
            &def.location,
            "view",
            Authz::required_if(required),
            Tarpit::Skip,
            None,
        )?;
        // A check, not an access: Java's isPermitted, which is not counted as a hit.
        ec.untrack_hit();
        let _ = ec.pop();
        Ok(())
    })
    .unwrap_or_else(|| Err(crate::context::Error::new("no execution context is entered")))
}
