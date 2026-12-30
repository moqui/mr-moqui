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

//! URL instances for `sri.buildUrl` and `sri.makeUrlByType`: a screen path or a transition resolved
//! against the screen being rendered, with its parameters.
//!
//! A transition with no condition, actions, or conditional response and a screen-path default response is an alias
//! for that response URL (`UrlInstance.expandTransitionAliasUrl`). `ScreenPathAlias` and `//` paths are resolved in
//! [`super::url::prepare_screen_path`]. `content` URLs are not supported, as in Java.

use std::sync::Arc;

use indexmap::IndexMap;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use super::definition::{ParameterDef, ResponseKind, ScreenDef, TransitionDef};
use super::page_values;
use super::render::parameter_value;
use super::sri::{self, active_screen_path, NodeLit};
use super::url::{encode_path, parse_last_standalone, resolve_screen_path, ScreenUrlInfo};
use super::RenderState;
use crate::context::{Authz, Error, ErrorKind, Tarpit};
use crate::{l10n, script, web};

/// A link path's permission held for the rest of a render ([`UrlInstance::disable_link`]). It holds the path, so its
/// address is not reused while the render runs.
pub struct LinkPermitted {
    _info: Arc<ScreenUrlInfo>,
    user: Option<String>,
    authz_disabled: bool,
    permitted: bool,
}

/// The parameters that say where a list is: its page, its page size and its sort. A menu entry for a screen other than the one shown
/// leaves them out ([`UrlInstance::drop_list_state`]), so a sibling that declares `pageIndex` does not open on the
/// page of the list being shown.
pub const LIST_STATE_PARAMETERS: [&str; 4] = ["pageIndex", "pageSize", "pageNoLimit", "orderByField"];

/// A URL for a link, with the parameters added to it.
#[derive(Clone, Debug, Default)]
pub struct UrlInstance {
    /// Path names from the root, with the default subscreens a plain path leads to.
    pub names: Vec<String>,
    /// Path names as given, without the defaults.
    pub minimal_names: Vec<String>,
    pub base: String,
    /// The path a screen path starts with under the root: a token route's `/<name>/<token>` ([`web::link_prefix`]),
    /// else empty. Not part of a plain URL.
    pub prefix: String,
    /// A url-type plain URL, used as is.
    pub plain: Option<String>,
    pub parameters: IndexMap<String, String>,
    /// False for a transition that is not read-only.
    pub read_only: bool,
    pub exists: bool,
    pub is_transition: bool,
    /// The HTTP method of the transition, lower case, empty for a screen.
    pub transition_method: String,
    /// The parameters the screens of the path declare that have a value of a row, or that a link in a row names
    /// ([`page_values`]).
    pub(super) row_parameters: Vec<String>,
    /// The resolved path, shared with the URL cache: its screens and the transition it ends on, for `getDisableLink`.
    pub info: Option<Arc<ScreenUrlInfo>>,
}

impl UrlInstance {
    /// The screens of the resolved path, empty when the path did not resolve.
    pub fn path_defs(&self) -> &[Arc<ScreenDef>] {
        self.info.as_ref().map_or(&[], |info| info.path_defs.as_slice())
    }

    /// The transition the resolved path ends on.
    pub fn transition(&self) -> Option<&TransitionDef> {
        self.info.as_ref()?.transition(None)
    }

    /// The path with no host. A screen that does not exist is `#`, as Java's `getUrlWithBase`.
    /// A plain URL has no screen path, so this is empty, as Java's `getPath`.
    pub fn path(&self) -> String {
        if self.missing() {
            return "#".to_string();
        }
        match &self.plain {
            Some(_) => String::new(),
            None => format!("{}{}", self.prefix, encode_path(&self.names)),
        }
    }

    /// The URL. A plain value is returned as written, including `mailto:` and a path that starts
    /// with `/`. The base is not prefixed. A screen path is the base plus the encoded names.
    pub fn url(&self) -> String {
        if self.missing() {
            return "#".to_string();
        }
        match &self.plain {
            Some(plain) => plain.clone(),
            None => format!(
                "{}{}{}",
                self.base.trim_end_matches('/'),
                self.prefix,
                encode_path(&self.names)
            ),
        }
    }

    /// The path of the screens only, without a transition or extra path names, as Java's `getScreenOnlyPath`.
    pub fn screen_only_path(&self) -> String {
        if self.missing() {
            return "#".to_string();
        }
        match (&self.plain, &self.info) {
            (Some(plain), _) => plain.clone(),
            (None, Some(info)) => format!("{}{}", self.prefix, encode_path(&info.pre_transition_path)),
            (None, None) => format!("{}{}", self.prefix, encode_path(&self.names)),
        }
    }

    pub fn minimal_path_url(&self) -> String {
        if self.missing() {
            return "#".to_string();
        }
        match &self.plain {
            Some(_) => self.url(),
            None => format!(
                "{}{}{}",
                self.base.trim_end_matches('/'),
                self.prefix,
                encode_path(&self.minimal_names)
            ),
        }
    }

    /// False when this is a plain URL, the screen is missing, or the target transition's default response is
    /// `url-type="plain"`, `type="none"`, or declares a parameter named `renderMode`. Java's `UrlInstance.isScreenUrl`.
    pub fn is_screen_url(&self) -> bool {
        if self.plain.is_some() || !self.exists {
            return false;
        }
        !self
            .transition()
            .is_some_and(|transition| response_leaves_screen(&transition.default_response))
    }

    fn missing(&self) -> bool {
        self.plain.is_none() && !self.exists
    }

    pub fn minimal_path_url_with_params(&self) -> String {
        join_query(self.minimal_path_url(), &self.parameter_string())
    }

    pub fn parameter_string(&self) -> String {
        let mut out = String::new();
        for (key, value) in &self.parameters {
            if value.is_empty() || key == "moquiSessionToken" {
                continue;
            }
            if !out.is_empty() {
                out.push('&');
            }
            out.push_str(&moqui_lib::string::url_encode(key));
            out.push('=');
            out.push_str(&moqui_lib::string::url_encode(value));
        }
        out
    }

    /// What a link posts to this URL: its parameters, and in a row what the page itself was opened with where a declared
    /// parameter has the row's value ([`page_values`]).
    pub fn post_parameters(&self) -> IndexMap<String, String> {
        let mut out = self.parameters.clone();
        if let Some(said) = self.page_values() {
            out.insert(page_values::PARAMETER.to_string(), said);
        }
        out
    }

    fn page_values(&self) -> Option<String> {
        if self.row_parameters.is_empty() && !script::context_in_row() {
            return None;
        }
        self.on_page(|state, info| page_values::of_link(state, info, &self.row_parameters, &self.parameters))
    }

    /// What a form in a row that posts to this URL says of the page ([`page_values`]), as the value of `moquiPageValues`:
    /// `names` are the form's own fields and hidden parameters. A form that is in no row says nothing, but for the row form of
    /// a list (`of_list`), which a renderer writes the common part of before the rows.
    pub fn form_page_values(&self, names: &[String], of_list: bool) -> Option<String> {
        if !of_list && !script::context_in_row() {
            return None;
        }
        self.on_page(|state, info| {
            let declared = info
                .parameter_items
                .keys()
                .filter(|name| !info.has_page_parameter(name));
            page_values::of_form(state, info, declared, names)
        })
    }

    /// `body` for a post to a transition of the page, or of a screen it is in. A transition of another screen answers with
    /// that screen, which is opened for what is posted.
    fn on_page(&self, body: impl FnOnce(&RenderState, &ScreenUrlInfo) -> Option<String>) -> Option<String> {
        if !self.is_transition || self.transition_method == "get" {
            return None;
        }
        let info = self.info.as_deref()?;
        super::with_current_render(|state| {
            let here = state
                .url_info
                .pre_transition_path
                .starts_with(&info.pre_transition_path);
            here.then(|| body(state, info)).flatten()
        })
        .flatten()
    }

    /// [`Self::url_with_params`] of [`Self::post_parameters`], for a client that posts what the query says.
    pub fn post_url_with_params(&self) -> String {
        let url = self.url_with_params("");
        let Some(said) = self.page_values() else {
            return url;
        };
        let joined = if url.contains('?') { '&' } else { '?' };
        format!(
            "{url}{joined}{}={}",
            page_values::PARAMETER,
            moqui_lib::string::url_encode(&said)
        )
    }

    pub fn path_with_params(&self) -> String {
        join_query(self.path(), &self.parameter_string())
    }

    pub fn url_with_params(&self, extension: &str) -> String {
        let mut url = self.url();
        if !extension.is_empty() {
            url.push('.');
            url.push_str(extension);
        }
        join_query(url, &self.parameter_string())
    }

    /// `getDisableLink`: the path is not a screen or transition, the transition's condition does not hold, or the user may
    /// not use it (Java's `UrlInstance.getDisableLink`).
    ///
    /// # Errors
    ///
    /// Returns an error when the transition's condition fails to run.
    pub fn disable_link(&self) -> Result<bool, Error> {
        if !self.exists {
            return Ok(true);
        }
        if let Some(condition) = self.transition().and_then(|transition| transition.condition.as_ref()) {
            if !super::render::check_condition(condition)? {
                return Ok(true);
            }
        }
        Ok(!self.permitted_in_render())
    }

    /// [`Self::permitted`], decided once a render for each resolved path: a form-list asks it of the same few links on
    /// every row, and html asks twice a link. The answer depends only on the path, its transition, the user and whether
    /// authorization is disabled, so a hit must match the last two. The transition's condition is not part of it.
    fn permitted_in_render(&self) -> bool {
        let Some(info) = &self.info else {
            return self.permitted();
        };
        let key = Arc::as_ptr(info) as usize;
        let user = crate::user::current_user_id().ok().flatten();
        let authz_disabled = crate::context::ExecutionContext::with_current(|ec| ec.authz_disabled()).unwrap_or(false);
        let found = super::with_current_render(|state| {
            state
                .link_permitted
                .borrow()
                .get(&key)
                .filter(|held| held.user == user && held.authz_disabled == authz_disabled)
                .map(|held| held.permitted)
        });
        match found {
            Some(Some(permitted)) => permitted,
            // no render: decide each time
            None => self.permitted(),
            Some(None) => {
                let permitted = self.permitted();
                super::with_current_render(|state| {
                    state.link_permitted.borrow_mut().insert(
                        key,
                        LinkPermitted {
                            _info: Arc::clone(info),
                            user,
                            authz_disabled,
                            permitted,
                        },
                    );
                });
                permitted
            }
        }
    }

    /// `isPermitted`: each screen of the path with its parents on the artifact stack, the single service of a transition
    /// that is not read-only, and the transition with its action. The frames are a check on a fresh stack, not artifact
    /// hits ([`super::render::Frames::check`]).
    fn permitted(&self) -> bool {
        self.decision() == PathDecision::Permitted
    }

    /// [`Self::permitted`], with the first frame that refuses.
    fn decision(&self) -> PathDecision {
        let path_defs = self.path_defs();
        let Some(last) = path_defs.len().checked_sub(1) else {
            return PathDecision::Permitted;
        };
        let screen_refused = |def: &ScreenDef, error: &crate::context::Error| {
            PathDecision::Refused(PathRefusal {
                artifact_type: "AT_XML_SCREEN".to_string(),
                name: def.location.clone(),
                action: "view".to_string(),
                denied_by_record: crate::user::denied_by_record(error),
            })
        };
        let transition = self.transition();
        let mut frames = super::render::Frames::check();
        for (index, def) in path_defs.iter().enumerate() {
            if index == last && transition.is_none() {
                return match sri::screen_check(def) {
                    Ok(()) => PathDecision::Permitted,
                    Err(error) => screen_refused(def, &error),
                };
            }
            if let Err(error) = frames.push_screen(def, false) {
                return screen_refused(def, &error);
            }
        }
        let Some(transition) = transition else {
            return PathDecision::Permitted;
        };
        let target = &path_defs[last];
        let required = target.authentication == super::definition::Authentication::Required;
        let name = format!("{}/{}", target.location, transition.name);
        let action = super::render::transition_authz_action(transition);
        if required && crate::user::current_username().ok().flatten().is_none() {
            return PathDecision::Refused(PathRefusal {
                artifact_type: "AT_XML_SCREEN_TRANS".to_string(),
                name,
                action,
                denied_by_record: false,
            });
        }
        if let Some(service) = transition.single_service.as_deref().filter(|name| !name.is_empty()) {
            if !transition.read_only {
                if let Err(error) = service_check(target, service) {
                    return PathDecision::Refused(PathRefusal {
                        artifact_type: "AT_SERVICE".to_string(),
                        name: service.to_string(),
                        action: crate::service::call::service_authz_action(service),
                        denied_by_record: crate::user::denied_by_record(&error),
                    });
                }
            }
        }
        match frames.push(
            "AT_XML_SCREEN_TRANS",
            &name,
            &action,
            Authz::required_if(required),
            Tarpit::Skip,
        ) {
            Ok(()) => PathDecision::Permitted,
            Err(error) => PathDecision::Refused(PathRefusal {
                artifact_type: "AT_XML_SCREEN_TRANS".to_string(),
                name,
                action,
                denied_by_record: crate::user::denied_by_record(&error),
            }),
        }
    }

    pub fn add_parameter(&mut self, name: &str, value: &Value) {
        if name.is_empty() || value.is_null() {
            return;
        }
        self.parameters.insert(name.to_string(), l10n::sent_text(value));
    }

    /// A link in a row names `name`: for the transition, as an implicit one is, so the page keeps its own ([`page_values`]).
    fn named_in_row(&mut self, name: &str) {
        let declared = self
            .info
            .as_deref()
            .is_some_and(|info| info.parameter_items.contains_key(name) && !info.has_page_parameter(name));
        if declared && script::context_in_row() && !self.row_parameters.iter().any(|given| given == name) {
            self.row_parameters.push(name.to_string());
        }
    }

    pub fn remove_parameter(&mut self, name: &str) {
        self.parameters.shift_remove(name);
    }

    /// An entry of a link's `parameter-map`: a null takes off what the parameter would have from the context, so that a link
    /// leaves a record or a filter behind. (Java's `addParameter` ignores a null, and the link keeps it.) What the page is of
    /// ([`Self::page_parameters`]) stays, as the browser puts it in a URL that names none.
    fn set_mapped(&mut self, name: &str, value: &Value) {
        if !value.is_null() {
            self.add_parameter(name, value);
        } else if !self.info.as_deref().is_some_and(|info| info.has_page_parameter(name)) {
            self.remove_parameter(name);
        }
    }

    /// Leave out the page, page size and sort of a list ([`LIST_STATE_PARAMETERS`]), which belong to the screen being shown.
    pub fn drop_list_state(&mut self) {
        for name in LIST_STATE_PARAMETERS {
            self.parameters.shift_remove(name);
        }
    }

    /// The page parameters of the app root the path is under, with their values ([`super::root_parameters`]): what a form
    /// or a link without the URL's other parameters still has to name.
    pub fn page_parameters(&self) -> IndexMap<String, String> {
        let Some(info) = self.info.as_deref() else {
            return IndexMap::default();
        };
        info.page_parameters()
            .filter_map(|parameter| {
                let value = self.parameters.get(&parameter.name).filter(|value| !value.is_empty())?;
                Some((parameter.name.clone(), value.clone()))
            })
            .collect()
    }

    /// The parameters without the ones that belong to one request.
    pub fn pass_through_parameters(&self) -> IndexMap<String, String> {
        let mut map = self.parameters.clone();
        for name in [
            "moquiFormName",
            super::list_rows::PARAMETER,
            "moquiSessionToken",
            "lastStandalone",
            "formListFindId",
            "moquiRequestStartTime",
            "webrootTT",
        ] {
            map.shift_remove(name);
        }
        map
    }
}

/// The artifact frame that refused a screen path ([`path_decision`]): its type (`AT_XML_SCREEN`,
/// `AT_XML_SCREEN_TRANS` or `AT_SERVICE`, a transition's single service), its name (a screen's location, a
/// transition's `location/name`, a service name) and the action it was checked for. A screen or transition that needs
/// a login and has no user refuses on its own frame too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathRefusal {
    pub artifact_type: String,
    pub name: String,
    pub action: String,
    /// A deny record matched the frame: a group that would allow it does not help.
    pub denied_by_record: bool,
}

/// Whether the current user may use a screen path, and if not, the first frame that refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathDecision {
    Permitted,
    Refused(PathRefusal),
}

/// Whether the current user may use the screen or transition `info` resolves to, as its link would be enabled
/// ([`UrlInstance::disable_link`] without the condition): the screens of its path with their parents on the artifact
/// stack, the single service of a transition that is not read-only, and the transition with its action.
pub(crate) fn path_permitted(info: Arc<ScreenUrlInfo>) -> bool {
    path_decision(info) == PathDecision::Permitted
}

/// [`path_permitted`], naming the first frame that refuses, so discovery can say what grants it
/// ([`crate::user::withhold::granting_groups`]).
pub(crate) fn path_decision(info: Arc<ScreenUrlInfo>) -> PathDecision {
    UrlInstance {
        exists: true,
        info: Some(info),
        ..UrlInstance::default()
    }
    .decision()
}

/// Whether the user may call a transition's single service, and the refusal when not, as `ScreenUrlInfo.isPermitted`
/// checks it: with the service's authorization action, inheriting from the last screen, and with no allow record needed when that screen or the
/// service is anonymous for the action. The frame is popped before the transition's own is pushed, as Java does not
/// stack the transition.
pub(super) fn service_check(target: &ScreenDef, service: &str) -> Result<(), crate::context::Error> {
    use super::definition::Authentication;
    use crate::service::define::Authenticate;
    let action = crate::service::call::service_authz_action(service);
    let authenticate = crate::service::call::service_authenticate(service);
    let allowed = match action.as_str() {
        "view" => {
            target.authentication == Authentication::AnonymousView
                || matches!(
                    authenticate,
                    Some(Authenticate::AnonymousView | Authenticate::AnonymousAll)
                )
        }
        "all" | "create" | "update" | "delete" => {
            target.authentication == Authentication::AnonymousAll || authenticate == Some(Authenticate::AnonymousAll)
        }
        _ => false,
    };
    let mut frames = super::render::Frames::untracked();
    frames.push(
        "AT_SERVICE",
        service,
        &action,
        Authz::required_if(!allowed),
        Tarpit::Skip,
    )
}

fn join_query(mut base: String, query: &str) -> String {
    if !query.is_empty() {
        base.push('?');
        base.push_str(query);
    }
    base
}

/// `sri.assetVersion(path)`: the `?v=` of a static file of this site at `path` (`/js/WebrootVue.qvt.js`, from the render's
/// root screen), its [`content_version`](super::static_files::content_version), or empty for a path that is not one (another
/// site's, one with a query, a screen, nothing there), so a page's links change with the files' content.
///
/// # Errors
///
/// Returns an error when the file cannot be read.
pub fn asset_version(state: &RenderState, path: &str) -> Result<String, Error> {
    if !path.starts_with('/') || path.starts_with("//") || path.contains(['?', '#']) {
        return Ok(String::new());
    }
    let Some(root) = state.url_info.path_defs.first().map(|def| def.location.as_str()) else {
        return Ok(String::new());
    };
    let names: Vec<String> = path
        .split('/')
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    let file = match ScreenUrlInfo::resolve(&state.factory, root, &names, 0) {
        Ok(info) => info.file_resource.clone(),
        Err(_) => None,
    };
    match file {
        Some(location) => Ok(super::static_files::content_version(&state.factory, &location)?.unwrap_or_default()),
        None => Ok(String::new()),
    }
}

/// `sri.buildUrl(subscreenPath)`: a path from the active screen, a text as it is: a script writes its own template literals.
///
/// # Errors
///
/// Returns an error when the path cannot be resolved for a reason other than a missing screen.
pub fn build_url(state: &RenderState, subscreen_path: &str) -> Result<UrlInstance, Error> {
    build_url_inline(state, subscreen_path).map(|(url, _)| url)
}

/// [`build_url`] and the inline `?` and `~` parameters of the path, which a transition alias carries to its target.
fn build_url_inline(state: &RenderState, subscreen_path: &str) -> Result<(UrlInstance, Vec<(String, String)>), Error> {
    if is_external(subscreen_path) {
        return Ok((plain_url(subscreen_path.to_string()), Vec::new()));
    }
    let prepared = match resolve_path(state, &active_screen_path(state), subscreen_path) {
        Ok(prepared) => prepared,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok((missing_url(), Vec::new())),
        Err(err) => return Err(err),
    };
    let mut url = resolve_names_at(state, prepared.names, 0, prepared.cache)?;
    // Inline `?` and `~` parameters override screen parameters. Link parameters are added after this.
    let mut inline = Vec::new();
    for (name, value) in prepared.inline {
        if !value.is_empty() {
            url.parameters.insert(name.clone(), value.clone());
            inline.push((name, value));
        }
    }
    Ok((url, inline))
}

/// A URL for path names from the root.
///
/// # Errors
///
/// Returns an error when the names cannot be resolved for a reason other than a missing screen.
pub fn build_url_names(state: &RenderState, names: Vec<String>) -> Result<UrlInstance, Error> {
    resolve_names_at(state, names, 0, true)
}

/// `sri.buildUrlFromTarget`: a path from the target screen of the request, a text as it is ([`build_url`]).
///
/// # Errors
///
/// Same as [`build_url`].
pub fn build_url_from_target(state: &RenderState, subscreen_path: &str) -> Result<UrlInstance, Error> {
    if is_external(subscreen_path) {
        return Ok(plain_url(subscreen_path.to_string()));
    }
    let prepared = match resolve_path(state, &state.url_info.pre_transition_path, subscreen_path) {
        Ok(prepared) => prepared,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(missing_url()),
        Err(err) => return Err(err),
    };
    let mut url = resolve_names_at(state, prepared.names, 0, prepared.cache)?;
    for (name, value) in prepared.inline {
        if !value.is_empty() {
            url.parameters.insert(name, value);
        }
    }
    Ok(url)
}

/// `sri.getScreenUrlInstance`/`getCurrentScreenUrl`: the URL of the request being rendered.
///
/// # Errors
///
/// Returns an error when the request's path cannot be resolved again.
pub fn current_url(state: &RenderState) -> Result<UrlInstance, Error> {
    let mut url = resolve_names_at(
        state,
        state.url_info.full_path.clone(),
        state.url_info.last_standalone,
        true,
    )?;
    // The request's own parameters (a find's filters), as Java's `screenUrlInstance.addParameters(web.requestParameters)`:
    // the current URL's pass-through parameters carry them, other URLs do not. Only values that have a text of their own.
    for (name, value) in web::parameters() {
        if matches!(
            value,
            Value::Map(_) | Value::List(_) | Value::Object(_) | Value::Bytes(_) | Value::Null
        ) {
            continue;
        }
        let text = to_plain_string(&value);
        // a page parameter has the value the root's always-actions settled on, whatever was asked for
        if !text.is_empty() && !(state.url_info.has_page_parameter(&name) && url.parameters.contains_key(&name)) {
            url.parameters.insert(name, text);
        }
    }
    Ok(url)
}

/// A URL for path names from the root, resolved with `last_standalone`. That only changes which screens render, so
/// the URL is the same for any value. A built URL (`build_url`, `build_url_names`, `build_url_from_target`) resolves
/// with 0: the request's value would change the walk's `menu_image`, which the menu reads;
/// only [`current_url`] keeps the request's.
pub(super) fn resolve_names_at(
    state: &RenderState,
    names: Vec<String>,
    last_standalone: i32,
    cache: bool,
) -> Result<UrlInstance, Error> {
    let root = state
        .url_info
        .path_defs
        .first()
        .map(|def| def.location.as_str())
        .ok_or_else(|| Error::new("no root screen"))?;
    let resolved = ScreenUrlInfo::resolve_cached(&state.factory, root, &names, last_standalone, cache);
    let mut url = UrlInstance {
        minimal_names: names.clone(),
        names,
        base: web::base_url(),
        prefix: web::link_prefix(),
        exists: true,
        read_only: true,
        ..UrlInstance::default()
    };
    match resolved {
        Ok(info) => {
            url.names = info.full_path.clone();
            url.minimal_names = if info.always_use_full_path {
                info.full_path.clone()
            } else {
                info.minimal_path.clone()
            };
            let in_record = script::context_in_record();
            for item in info.parameter_items.values() {
                if in_record && is_rows(item) && !info.has_page_parameter(&item.name) {
                    url.row_parameters.push(item.name.clone());
                }
                if let Some(value) = parameter_value(item)? {
                    let text = l10n::sent_text(&value);
                    if !text.is_empty() {
                        url.parameters.insert(item.name.clone(), text);
                    }
                }
            }
            if let Some(transition) = info.transition(None) {
                url.is_transition = true;
                url.transition_method = transition.method.to_ascii_lowercase();
                url.read_only = transition.read_only;
                for item in &transition.parameters {
                    if let Some(value) = parameter_value(item)? {
                        let text = l10n::sent_text(&value);
                        if !text.is_empty() {
                            url.parameters.insert(item.name.clone(), text);
                        }
                    }
                }
                // The in-parameters of the transition's one service from the context, so a link to a transition such
                // as `deleteItem` in a form-list row carries that row's keys (Java's `UrlInstance.getParameterMap`).
                if let Some(service) = &transition.single_service {
                    for name in service_parameter_names(service) {
                        // Only a value that has a text of its own: an entity value or a map (the `acctgTrans` a screen
                        // loads for create#AcctgTransEntry) is not a request parameter.
                        let value = script::context_value(&name)
                            .filter(|value| !is_empty(value))
                            .filter(|value| {
                                !matches!(
                                    value,
                                    Value::Map(_) | Value::List(_) | Value::Object(_) | Value::Bytes(_)
                                )
                            })
                            .or_else(|| web::parameter(&name));
                        if let Some(value) = value {
                            let text = l10n::sent_text(&value);
                            if !text.is_empty() {
                                url.parameters.insert(name, text);
                            }
                        }
                    }
                }
            } else if info.target_transition_name.is_some() {
                url.is_transition = true;
                url.read_only = false;
            }
            url.info = Some(info);
        }
        Err(err) if err.kind() == ErrorKind::NotFound => url.exists = false,
        Err(err) => return Err(err),
    }
    Ok(url)
}

/// Whether a link in a row gets the value of a declared parameter from the row: its name is the row's, or its `from` is
/// evaluated there.
fn is_rows(item: &ParameterDef) -> bool {
    match (&item.from, &item.value) {
        (Some(_), _) => true,
        (None, Some(_)) => false,
        (None, None) => script::context_from_row(&item.name),
    }
}

/// The in-parameter names of a service, or the primary key fields of the entity of an implicit entity-auto service.
fn service_parameter_names(service: &str) -> Vec<String> {
    if let Some(names) = crate::service::call::service_in_parameter_names(service) {
        return names;
    }
    crate::service::call::entity_auto_noun(service)
        .and_then(|entity| super::form::entity_shape(&entity).ok())
        .map(|shape| shape.pk_fields.clone())
        .unwrap_or_default()
}

/// A link target for a server-static template: where it goes and what it is. The template evaluates the parameters, so they
/// are the definitions, not values.
#[derive(Clone, Debug, Default)]
pub struct StaticUrl {
    pub path: String,
    pub inline_parameters: Vec<(String, String)>,
    pub screen_inline_parameters: Vec<(String, String)>,
    /// The path leads to a screen or transition of this server.
    pub exists: bool,
    pub is_transition: bool,
    /// A screen, not a transition (and not a URL of another kind).
    pub is_screen: bool,
    pub read_only: bool,
    /// The HTTP method of the transition, lower case.
    pub method: String,
    /// Where an alias transition sends a navigation. Empty when the target is not an alias, so a form still posts `path`.
    pub screen_path: String,
    /// Java's `isScreenUrl` for this target. False for a `type="none"` or plain-response transition, and for a missing
    /// screen, so a static anchor is `<a>` and the client does not `setUrl` it.
    pub screen_url: bool,
    /// The parameters the target gives a link to `path`, as the server render reads them for a [`UrlInstance`]: each
    /// screen's on the path, the transition's, and the in-parameters of its one service. A parameter with no `from` or
    /// `value` is read by its name.
    pub parameters: Vec<ParameterDef>,
    /// The parameters of a link to `screen_path`: the screens' the alias names, then its response's own.
    pub screen_parameters: Vec<ParameterDef>,
}

/// The target of a link written into a static template: the name resolved against the screen being rendered.
///
/// A screen that is not mounted in the tree has no path from the root. A name that is a transition of the active screen is still
/// found, so the compatibility report can check a screen file by itself.
///
/// # Errors
///
/// Returns an error when the names resolve for a reason other than a missing screen.
pub fn static_url(state: &RenderState, text: &str, url_type: &str) -> Result<StaticUrl, Error> {
    if text.contains("${") || !matches!(url_type, "transition" | "screen") {
        return Ok(StaticUrl {
            path: text.to_string(),
            read_only: true,
            // The target is not known yet. The template keeps an m-link, as it did before isScreenUrl.
            screen_url: true,
            ..StaticUrl::default()
        });
    }
    if is_external(text) {
        return Ok(StaticUrl {
            path: text.to_string(),
            exists: true,
            read_only: true,
            ..StaticUrl::default()
        });
    }
    let active = active_screen_path(state);
    let prepared = match resolve_path(state, &active, text) {
        Ok(prepared) => prepared,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Ok(StaticUrl {
                path: "#".to_string(),
                read_only: true,
                ..StaticUrl::default()
            })
        }
        Err(err) => return Err(err),
    };
    let names = prepared.names;
    let root = state
        .url_info
        .path_defs
        .first()
        .map(|def| def.location.clone())
        .ok_or_else(|| Error::new("no root screen"))?;
    match ScreenUrlInfo::resolve_cached(
        &state.factory,
        &root,
        &names,
        state.url_info.last_standalone,
        prepared.cache,
    ) {
        Ok(info) => {
            let alias = alias_url(state, &info)?;
            let (screen_path, screen_url) = match &alias {
                Some(alias) => (alias.path(), alias.is_screen_url()),
                None => (String::new(), info_is_screen_url(&info)),
            };
            let transition = info.transition(None);
            let parameters = link_parameters(info.parameter_items.values(), transition, &[]);
            let screen_parameters = match alias.as_ref().and_then(|alias| alias.info.as_deref()) {
                Some(target) => {
                    let response = transition.map(|item| item.default_response.parameters.as_slice());
                    link_parameters(target.parameter_items.values(), None, response.unwrap_or_default())
                }
                None => Vec::new(),
            };
            let screen_inline_parameters = if alias.is_some() {
                transition
                    .filter(|transition| !transition.default_response.url.contains("${"))
                    .and_then(|transition| {
                        resolve_path(state, &info.pre_transition_path, &transition.default_response.url)
                            .ok()
                            .map(|prepared| (transition, prepared))
                    })
                    .map(|(transition, prepared)| {
                        prepared
                            .inline
                            .into_iter()
                            .filter(|(name, value)| {
                                !value.is_empty()
                                    && !transition
                                        .default_response
                                        .parameters
                                        .iter()
                                        .any(|parameter| parameter.name == *name)
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let is_transition = transition.is_some() || info.target_transition_name.is_some();
            Ok(StaticUrl {
                path: encode_path(&info.full_path),
                screen_inline_parameters,
                inline_parameters: prepared
                    .inline
                    .into_iter()
                    .filter(|(_, value)| !value.is_empty())
                    .collect(),
                exists: true,
                is_transition,
                is_screen: !is_transition,
                read_only: transition.map_or(info.target_transition_name.is_none(), |item| item.read_only),
                method: transition
                    .map(|item| item.method.to_ascii_lowercase())
                    .unwrap_or_default(),
                screen_path,
                screen_url,
                parameters,
                screen_parameters,
            })
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            let def = sri::active_def(state);
            let local = names
                .strip_prefix(active.as_slice())
                .and_then(|rest| match rest {
                    [name] => Some(name.clone()),
                    _ => None,
                })
                .and_then(|name| def.transition(&name, None).cloned());
            let screen_url = local
                .as_ref()
                .is_some_and(|item| !response_leaves_screen(&item.default_response));
            let parameters = local
                .as_ref()
                .map(|item| link_parameters(def.parameters.iter(), Some(item), &[]))
                .unwrap_or_default();
            Ok(StaticUrl {
                path: encode_path(&names),
                screen_inline_parameters: Vec::new(),
                inline_parameters: prepared
                    .inline
                    .into_iter()
                    .filter(|(_, value)| !value.is_empty())
                    .collect(),
                exists: local.is_some(),
                is_transition: local.is_some(),
                is_screen: false,
                read_only: local.as_ref().is_none_or(|item| item.read_only),
                method: local.map(|item| item.method.to_ascii_lowercase()).unwrap_or_default(),
                screen_path: String::new(),
                screen_url,
                parameters,
                screen_parameters: Vec::new(),
            })
        }
        Err(err) => Err(err),
    }
}

/// The parameter definitions of a link target, in the order the server render adds them (a later one with a name replaces
/// the earlier): the screens', the transition's, the in-parameters of the transition's one service, then `extra`.
fn link_parameters<'a>(
    screens: impl Iterator<Item = &'a ParameterDef>,
    transition: Option<&TransitionDef>,
    extra: &[ParameterDef],
) -> Vec<ParameterDef> {
    let mut out: IndexMap<String, ParameterDef> = IndexMap::new();
    let add = |out: &mut IndexMap<String, ParameterDef>, parameter: &ParameterDef| {
        out.insert(parameter.name.clone(), parameter.clone());
    };
    for parameter in screens {
        add(&mut out, parameter);
    }
    if let Some(transition) = transition {
        for parameter in &transition.parameters {
            add(&mut out, parameter);
        }
        if let Some(service) = &transition.single_service {
            for name in service_parameter_names(service) {
                out.entry(name.clone()).or_insert(ParameterDef {
                    name,
                    required: false,
                    from: None,
                    value: None,
                    required_on_write: None,
                });
            }
        }
    }
    for parameter in extra {
        add(&mut out, parameter);
    }
    out.into_values().collect()
}

/// A url or transition attribute as its screen writes it, its expressions expanded.
///
/// # Errors
///
/// Returns an error when an expression does not expand.
pub fn url_attribute(text: &str) -> Result<String, Error> {
    if text.contains("${") {
        script::expand_localized_url(text)
    } else {
        Ok(text.to_string())
    }
}

/// `sri.makeUrlByType(url, urlType, parameterParent, expandTransitionUrl)`: `orig_url` is an attribute of a screen, so its
/// expressions are expanded ([`url_attribute`]). A path made from anything else goes to [`build_url`].
///
/// # Errors
///
/// Returns an error for a `content` URL, or when an expression fails.
pub fn make_url_by_type(
    state: &RenderState,
    orig_url: &str,
    url_type: &str,
    parameter_parent: Option<&NodeLit>,
    expand_transition_url: bool,
) -> Result<UrlInstance, Error> {
    let kind = url_type_of(state, url_type)?;
    let mut inline = Vec::new();
    let mut url = match kind.as_str() {
        "transition" | "screen" => {
            let (url, parameters) = build_url_inline(state, &url_attribute(orig_url)?)?;
            inline = parameters;
            url
        }
        "content" => return Err(Error::new("The url-type of content is not yet supported")),
        _ => {
            let plain = script::expand_localized_url(orig_url)?;
            if runs_script(&plain) {
                tracing::warn!("A link with url-type {kind} runs script or carries a document, so it goes nowhere");
                missing_url()
            } else {
                plain_url(plain)
            }
        }
    };
    // Before the link's own parameters, so those still override the alias response.
    if expand_transition_url {
        if let Some(info) = url.info.clone() {
            if let Some(mut alias) = alias_url(state, &info)? {
                // The url's own query (`list?enumTypeId=X`) goes to the screen the alias names, as it went to the
                // transition; it was lost with the transition's url.
                for (name, value) in inline.drain(..) {
                    alias.parameters.insert(name, value);
                }
                url = alias;
            }
        }
    }
    for (name, _) in &inline {
        url.named_in_row(name);
    }
    if let Some(parent) = parameter_parent {
        let map_expr = parent.attr("parameter-map");
        if !map_expr.is_empty() {
            if let Some(map) = script::value_map(&script::eval_value(map_expr)?) {
                for (key, value) in map {
                    if key != "context" {
                        url.set_mapped(&key, &value);
                        if !value.is_null() {
                            url.named_in_row(&key);
                        }
                    }
                }
            }
        }
        for parameter in parent.children.iter().filter(|child| child.name == "parameter") {
            let name = parameter.attr("name");
            let from = if parameter.attr("from").is_empty() {
                name
            } else {
                parameter.attr("from")
            };
            let value = sri::context_value(from, parameter.attr("value"))?;
            if !is_empty(&value) || !value.is_null() {
                url.add_parameter(name, &value);
            }
            url.named_in_row(name);
        }
    }
    Ok(url)
}

/// A link's url-type, expanded and localized as Java's `makeUrlByType` does. A text with no `${` cannot change within a
/// render, so it is localized once.
fn url_type_of(state: &RenderState, url_type: &str) -> Result<String, Error> {
    if url_type.contains("${") {
        return script::expand_localized_url(url_type);
    }
    if let Some(kind) = state.url_types.borrow().get(url_type) {
        return Ok(kind.clone());
    }
    let kind = script::expand_localized_url(url_type)?;
    state.url_types.borrow_mut().insert(url_type.to_string(), kind.clone());
    Ok(kind)
}

/// A transition that only names another screen. Java's `expandTransitionAliasUrl` rewrites a link to that screen
/// instead of leaving it on the transition, which a client router would try to open as a subscreen.
fn is_transition_alias(transition: &TransitionDef) -> bool {
    let response = &transition.default_response;
    transition.condition.is_none()
        && transition.service_actions.is_none()
        && transition.actions.is_none()
        && transition.actions_error.is_none()
        && transition.single_service.is_none()
        && transition.conditional_responses.is_empty()
        && response.kind == ResponseKind::Url
        && response.url_type == "screen-path"
}

/// The screen URL an alias transition stands for, or nothing when `info` does not end on one.
fn alias_url(state: &RenderState, info: &ScreenUrlInfo) -> Result<Option<UrlInstance>, Error> {
    let Some(transition) = info.transition(None).cloned() else {
        return Ok(None);
    };
    if !is_transition_alias(&transition) {
        return Ok(None);
    }
    // The extra path names become the transition's path-parameter values before the response parameters are read,
    // and they stay in the context, as Java's `setAllParameters`.
    for (name, value) in transition.path_parameters.iter().zip(info.extra_path.iter()) {
        script::set_context_name(name, Value::string(value))?;
    }
    let response = &transition.default_response;
    let target = script::expand(&response.url)?;
    let mut parameters: IndexMap<String, String> = IndexMap::new();
    for parameter in &response.parameters {
        if let Some(value) = parameter_value(parameter)? {
            let text = l10n::sent_text(&value);
            if !text.is_empty() {
                parameters.insert(parameter.name.clone(), text);
            }
        }
    }
    // the names the map has null take the parameter off, as in the answer the transition would send
    let mut nulls = Vec::new();
    if let Some(expression) = &response.parameter_map {
        for (name, value) in script::eval_map(expression)? {
            let text = l10n::sent_text(&value);
            if value.is_null() {
                parameters.shift_remove(&name);
                nulls.push(name);
            } else if !text.is_empty() {
                parameters.insert(name, text);
            }
        }
    }
    if is_external(&target) {
        let mut url = plain_url(target);
        for (name, value) in parameters {
            url.parameters.insert(name, value);
        }
        return Ok(Some(url));
    }
    let standalone = parameters
        .get("lastStandalone")
        .map(|text| parse_last_standalone(text, info.last_standalone))
        .unwrap_or(info.last_standalone);
    let prepared = match resolve_path(state, &info.pre_transition_path, &target) {
        Ok(prepared) => prepared,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Some(missing_url())),
        Err(err) => return Err(err),
    };
    let mut url = resolve_names_at(state, prepared.names, standalone, prepared.cache)?;
    // The destination's own `?` and `~` parameters override its screen parameters. The response parameters win.
    for (name, value) in prepared.inline {
        if !value.is_empty() {
            url.parameters.entry(name).or_insert(value);
        }
    }
    for name in nulls {
        url.set_mapped(&name, &Value::Null);
    }
    for (name, value) in parameters {
        url.parameters.insert(name, value);
    }
    Ok(Some(url))
}

fn response_leaves_screen(response: &super::definition::ResponseDef) -> bool {
    response.url_type == "plain"
        || response.kind == ResponseKind::None
        || response
            .parameters
            .iter()
            .any(|parameter| parameter.name == "renderMode")
}

pub(super) fn info_is_screen_url(info: &ScreenUrlInfo) -> bool {
    !info
        .transition(None)
        .is_some_and(|transition| response_leaves_screen(&transition.default_response))
}

fn is_external(url: &str) -> bool {
    url.starts_with("http:") || url.starts_with("https:")
}

/// Whether a plain URL is one that runs script or carries a document of its own (`javascript:`, `vbscript:`, `data:`),
/// read as a browser reads it: tabs and line breaks dropped, leading controls and spaces cut, in any case (ASVS 1.2.2).
/// A `data:image/` one is an image's source, and no browser opens it as a page.
fn runs_script(url: &str) -> bool {
    let read: String = url
        .chars()
        .skip_while(|ch| *ch <= ' ')
        .filter(|ch| !matches!(ch, '\t' | '\n' | '\r'))
        .take("data:image/".len())
        .collect::<String>()
        .to_ascii_lowercase();
    read.starts_with("javascript:")
        || read.starts_with("vbscript:")
        || (read.starts_with("data:") && !read.starts_with("data:image/"))
}

fn plain_url(text: String) -> UrlInstance {
    UrlInstance {
        plain: Some(text),
        base: web::base_url(),
        exists: true,
        read_only: true,
        ..UrlInstance::default()
    }
}

fn missing_url() -> UrlInstance {
    UrlInstance {
        base: web::base_url(),
        exists: false,
        read_only: true,
        ..UrlInstance::default()
    }
}

/// A path is resolved once a render for each screen path and text: a form-list's links are the same on every row, and
/// each resolve reads `ScreenPathAlias`. A failure is not kept.
fn resolve_path(state: &RenderState, from: &[String], url: &str) -> Result<super::url::ScreenPath, Error> {
    let mut key = String::with_capacity(url.len() + 64);
    for name in from {
        key.push_str(name);
        key.push('/');
    }
    key.push('\u{1}');
    key.push_str(url);
    if let Some(held) = state.resolved_paths.borrow().get(&key) {
        return Ok(held.clone());
    }
    let root = state
        .url_info
        .path_defs
        .first()
        .map(|def| def.location.as_str())
        .ok_or_else(|| Error::new("no root screen"))?;
    let resolved = resolve_screen_path(&state.factory, root, from, url)?;
    state.resolved_paths.borrow_mut().insert(key, resolved.clone());
    Ok(resolved)
}

/// `sri.isAnchorLink(linkNode, urlInstance)`.
///
/// `read-only="true"` overrides `hasActions()`: a transition that has actions and says it is
/// read-only is a GET anchor. Java's html macros (`DefaultScreenMacros.html.ftl` `linkFormLink`
/// and `linkFormForm`) follow `hasActions` and POST that transition. Parity-Diffs P3-03.
pub fn is_anchor_link(link: &NodeLit, url: &UrlInstance) -> bool {
    let link_type = link.attr("link-type");
    let url_type = link.attr("url-type");
    link_type == "anchor"
        || link_type == "anchor-button"
        || ((link_type.is_empty() || link_type == "auto")
            && ((!url_type.is_empty() && url_type != "transition") || url.read_only))
}

/// `sri.activeInCurrentMenu`: whether a subscreen of the active screen that appears in the menu is
/// on the path of the request.
pub fn active_in_current_menu(state: &RenderState) -> bool {
    let def = sri::active_def(state);
    let path = state.in_path_names();
    def.subscreens
        .items
        .iter()
        .filter(|item| super::menu::included(&def.location, item))
        .any(|item| {
            let mut names = active_screen_path(state);
            names.push(item.name.clone());
            path.starts_with(&names)
        })
}
