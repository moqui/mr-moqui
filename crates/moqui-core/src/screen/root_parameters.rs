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

//! The parameters an app root declares (docs/ui/Qvt-Client.md, "Page parameters"): what a page of that app is opened for,
//! such as one organization of several, so two tabs on two of them each stay on theirs.
//!
//! An app root is a screen right under the apps root (`/apps/<name>`). The `<parameter>` elements it declares with no `from`
//! or `value` are its page parameters. The links the server builds have them, as those of any screen of a path, and so do its
//! forms. What a page asks for itself (a `.qvue` screen's fetch, an upload) names them in [`PAGE_PARAMETERS_HEADER`], which
//! counts only for a path under a root that declares the name, and only where the request does not name it itself. What a
//! response saved in the session for the next request never counts: that request may be another tab's. A web page learns their values from the same header of the menu data's answer, the terminal client from that of a screen's.
//!
//! A root that says `required-on-write` on one refuses a write that names two values that differ, before anything of its
//! path runs, and once the path's always-actions ran one that names none, or one they settled otherwise: a write is never
//! of another value than its page shows.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::string::url_encode;

use super::definition::{ParameterDef, ScreenDef};
use super::render::Job;
use super::url::ScreenUrlInfo;
use crate::context::{Error, ExecutionContext};
use crate::web::{self, WebRequest};
use crate::{l10n, script};

/// The page parameters of the page a request is of, and in an answer those of the page asked for, as a query string
/// (`householdPartyId=100001`). A name with no value in an answer: the root declares it, and it has none.
pub const PAGE_PARAMETERS_HEADER: &str = "X-Moqui-Page-Parameters";

/// The name of the apps root under the root screen.
pub(super) const APPS_NAME: &str = "apps";

/// The page parameters a screen declares as an app root.
pub(super) fn declared_by(root: &ScreenDef) -> impl Iterator<Item = &ParameterDef> {
    root.parameters.iter().filter(|parameter| {
        parameter.from.is_none() && parameter.value.is_none() && !super::url::is_never_carried(&parameter.name)
    })
}

impl ScreenUrlInfo {
    /// The app root of the path, the screen right under the apps root; none for any other path.
    pub fn app_root(&self) -> Option<&Arc<ScreenDef>> {
        let apps = self.path_defs.first()?.subscreens.get(APPS_NAME)?;
        self.path_defs.get(1).filter(|def| def.location == apps.location)?;
        self.path_defs.get(2)
    }

    /// The name of [`Self::app_root`] in the path (`Comms`), as the apps root mounts it.
    pub fn app_root_name(&self) -> Option<&str> {
        self.app_root()?;
        self.full_path.get(1).map(String::as_str)
    }

    /// The page parameters of the path's app root, none for a path under no app root.
    pub fn page_parameters(&self) -> impl Iterator<Item = &ParameterDef> {
        self.app_root().into_iter().flat_map(|root| declared_by(root))
    }

    /// Whether `name` is one of [`Self::page_parameters`].
    pub fn has_page_parameter(&self, name: &str) -> bool {
        self.page_parameters().any(|parameter| parameter.name == name)
    }
}

/// The page parameters a request's header names.
pub(super) fn named_in(request: &WebRequest) -> Vec<(String, String)> {
    let mut named = web::form_pairs(request.header(PAGE_PARAMETERS_HEADER).unwrap_or_default());
    named.retain(|(name, value)| !name.is_empty() && !value.trim().is_empty());
    named
}

/// The parameters of `job` with the page parameters its header names that the path's app root declares and the request does
/// not name itself, and without those only its session kept; none when that changes nothing.
pub(super) fn filled(job: &Job<'_>, info: &ScreenUrlInfo) -> Option<BTreeMap<String, Value>> {
    let named = named_in(job.request);
    let mut out: Option<BTreeMap<String, Value>> = None;
    for parameter in info.page_parameters() {
        let name = &parameter.name;
        let kept = web::own_page_parameter(name);
        if kept {
            out.get_or_insert_with(|| job.parameters.clone()).remove(name);
        }
        let own = (!kept && job.parameters.get(name).is_some_and(|value| !texts(value).is_empty()))
            || info.inline_parameters.get(name).is_some_and(|value| !value.is_empty());
        if own {
            continue;
        }
        let Some((_, value)) = named.iter().find(|(given, _)| given == name) else {
            continue;
        };
        out.get_or_insert_with(|| job.parameters.clone())
            .insert(name.clone(), Value::string(value));
        web::set_parameter(name, Value::string(value));
    }
    out
}

/// The page parameters of `info` that the current request's header names and the context has no value of, set in the context:
/// for a request about the page at `info` that is not of its path (the menu data).
pub(super) fn set_from_header(info: &ScreenUrlInfo) -> Result<(), Error> {
    for parameter in info.page_parameters() {
        if web::own_page_parameter(&parameter.name) {
            script::set_context_name(&parameter.name, Value::Null)?;
        }
        let empty = script::context_value(&parameter.name).is_none_or(|value| moqui_lib::object::is_empty(&value));
        if let Some(value) = web::page_parameter(&parameter.name).filter(|_| empty) {
            script::set_context_name(&parameter.name, Value::string(value))?;
        }
    }
    Ok(())
}

/// The value of a page parameter as the always-actions of the path left it, blank for none.
fn settled(parameter: &ParameterDef) -> String {
    script::context_value(&parameter.name)
        .map(|value| l10n::sent_text(&value))
        .unwrap_or_default()
}

/// The page parameters of `info` that have a value now, as a query string: what a later render of the page is given
/// (`ScreenScheduled.pageParameters`).
pub(super) fn query(info: &ScreenUrlInfo) -> String {
    let named: Vec<String> = info
        .page_parameters()
        .map(|parameter| (&parameter.name, settled(parameter)))
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| format!("{}={}", url_encode(name), url_encode(&value)))
        .collect();
    named.join("&")
}

/// Keep what the page rendered is of on the shared map, as `_pageParameters`: a render for a value asked earlier (a
/// scheduled find's) reads there whether the root still took it.
pub(super) fn note(info: &ScreenUrlInfo) {
    let mut values = moqui_lib::object::ValueMap::default();
    for parameter in info.page_parameters() {
        values.insert(parameter.name.clone(), Value::string(settled(parameter)));
    }
    if !values.is_empty() {
        let _ = ExecutionContext::with_current(|ec| {
            ec.shared_map()
                .insert("_pageParameters".to_string(), Value::Map(values));
        });
    }
}

/// Tell the client the page parameters of `info` and their values now, in the answer's header, when its app root declares any.
pub(super) fn tell(info: &ScreenUrlInfo) {
    let told: Vec<String> = info
        .page_parameters()
        .map(|parameter| format!("{}={}", url_encode(&parameter.name), url_encode(&settled(parameter))))
        .collect();
    if !told.is_empty() {
        web::set_header(PAGE_PARAMETERS_HEADER, Some(&told.join("&")));
    }
}

/// The values of `parameter` the request names: in its header, its query, its path or its body, a field sent twice as two.
fn sent(job: &Job<'_>, info: &ScreenUrlInfo, parameter: &ParameterDef) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = named_in(job.request)
        .into_iter()
        .filter(|(name, _)| *name == parameter.name)
        .map(|(_, value)| value.trim().to_string())
        .collect();
    out.extend(job.parameters.get(&parameter.name).map(texts).unwrap_or_default());
    out.extend(
        info.inline_parameters
            .get(&parameter.name)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
    );
    out
}

/// The texts of a request value that are not blank: a list's each.
fn texts(value: &Value) -> Vec<String> {
    match value {
        Value::List(items) => items.iter().flat_map(texts).collect(),
        value => Some(to_plain_string(value).trim().to_string())
            .filter(|text| !text.is_empty())
            .into_iter()
            .collect(),
    }
}

/// The page parameters a write has to name ([`ParameterDef::required_on_write`]).
fn checked(info: &ScreenUrlInfo) -> impl Iterator<Item = (&ParameterDef, &str)> {
    info.page_parameters().filter_map(|parameter| {
        let holds = parameter.required_on_write.as_deref()?;
        (holds != "false").then_some((parameter, holds))
    })
}

/// Whether a write names two values that differ of a page parameter its root checks: a form of one page sent from another.
pub(super) fn write_differs(job: &Job<'_>, info: &ScreenUrlInfo) -> bool {
    checked(info).any(|(parameter, _)| sent(job, info, parameter).len() > 1)
}

/// Whether a write names no value of a page parameter its root wants named, or one that is not what the root settled on (it
/// is no more the user's), which would write for another than the page shows. Asked once the always-actions of the path
/// ran, which the condition reads.
pub(super) fn write_refused(job: &Job<'_>, info: &ScreenUrlInfo) -> Result<bool, Error> {
    for (parameter, holds) in checked(info) {
        let refused = match sent(job, info, parameter).first() {
            Some(named) => settled(parameter).trim() != named,
            None => script::eval_condition(holds)?,
        };
        if refused {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What the person whose write was refused is told.
pub(super) fn open_again() -> String {
    const WORDS: &str = "Nothing was saved. Open this page again and try once more.";
    l10n::localize(WORDS).unwrap_or_else(|_| WORDS.to_string())
}
