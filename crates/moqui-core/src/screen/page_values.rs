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

//! What a page is opened with, kept over a post of a row's link or form (docs/dev/Practices-App-Dev.md, "A link or a form in a
//! row").
//!
//! A link has the parameters its target's screens declare, from the context. In a row (a list's, a card's, an entry of a
//! section-iterate) that context is the row's: a link to a transition of a page that declares `statusId` posts the row's
//! status, which the transition may read. An answer `url="."` then named the row's values as the page's, so the list was
//! limited to that row's status, or a detail page opened another record.
//!
//! So such a link says what the page itself was opened with, for each declared parameter where that is another value, also
//! for one that the link names: it names what its transition needs, not where to go. [`PARAMETER`] is a query string of them,
//! a name with no value for one the page had none of. The answer `url="."` has the page's own value where the transition left
//! the row's as it was and the response does not name the parameter ([`own`]). A link to a transition of a screen that is not
//! on the page's path says nothing: its answer is that other screen, opened for what the link posts.
//!
//! A form in a row (a list's row form, a form in a cell or in a row's dialog) says the same of each declared parameter that it
//! has a field for, whatever the field's value, as the user may change it. It posts its fields alone, so it also says the others that
//! the page has: they are the page's as they were, unless the transition set them ([`of_form`]). A form that is in
//! no row says nothing: what the page's own form posts is what the page is then opened for.
//!
//! The name is taken out of the request where it is read ([`take`]), so it is no parameter of anything: no script,
//! service, saved find, history or log has it. Anybody may send one. All it does is choose what the answer's own address
//! says of a parameter the screen declares, as anybody may write it into the address.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::string::url_encode;

use super::render::RenderState;
use crate::{l10n, script, web};

/// The field a row's link or form posts.
pub(crate) const PARAMETER: &str = "moquiPageValues";

/// Take the field out of `parameters`. One of an address (`query`) says nothing: no link writes one there.
pub(crate) fn take(parameters: &mut BTreeMap<String, Value>, query: &[(String, String)]) -> Vec<(String, String)> {
    let Some(value) = parameters.remove(PARAMETER) else {
        return Vec::new();
    };
    if query.iter().any(|(name, _)| name == PARAMETER) {
        return Vec::new();
    }
    web::form_pairs(&to_plain_string(&value))
}

/// What a post of a link carries of the page for the declared parameters `names` of a row, `posted` being the link's
/// parameters. `None` where the page has the same values.
pub(super) fn of_link(state: &RenderState, names: &[String], posted: &IndexMap<String, String>) -> Option<String> {
    let said: Vec<String> = names
        .iter()
        .filter_map(|name| {
            let own = of_page(state, name);
            let differs = posted.get(name).map_or("", String::as_str) != own;
            differs.then(|| say(name, &own))
        })
        .collect();
    (!said.is_empty()).then(|| said.join("&"))
}

/// What a post of a form in a row carries of the page, `declared` being the parameters that the page's screens declare: those
/// `given` by the form, and of the others those that the page has.
pub(super) fn of_form<'a>(
    state: &RenderState,
    declared: impl Iterator<Item = &'a String>,
    given: &[String],
) -> Option<String> {
    let said: Vec<String> = declared
        .filter_map(|name| {
            let own = of_page(state, name);
            (given.contains(name) || !own.is_empty()).then(|| say(name, &own))
        })
        .collect();
    (!said.is_empty()).then(|| said.join("&"))
}

/// The value the page was opened with, empty for none.
fn of_page(state: &RenderState, name: &str) -> String {
    web::address_parameter(name)
        .map(|value| l10n::sent_text(&value))
        .filter(|value| !value.is_empty())
        .or_else(|| state.url_info.inline_parameters.get(name).cloned())
        .unwrap_or_default()
}

fn say(name: &str, own: &str) -> String {
    format!("{}={}", url_encode(name), url_encode(own))
}

/// The value the answer `url="."` has of a declared parameter that the response does not name, `value` being the context's:
/// the page's own, empty for none, where the context still has what was posted, or nothing where nothing was. `None` where the
/// link or form said nothing of it, or the transition changed it, also to nothing.
pub(super) fn own(name: &str, value: &str) -> Option<String> {
    let page = web::page_value(name)?;
    let as_posted = match web::parameter(name) {
        Some(posted) => to_plain_string(&posted) == value,
        // a value of nothing is one that the transition set
        None => value.is_empty() && script::context_value(name).is_none(),
    };
    as_posted.then_some(page)
}
