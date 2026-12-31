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

//! Entity Watch at a web request (docs/logic/Entity-Watch.md): which browser tab a request is of, and the records its render
//! reads, registered as the watches of the part of the page it is for. The registry is the entity facade's
//! ([`moqui_entity::entity::watch`]).

pub(crate) mod check;
pub use check::CHECK_HEADER;
pub mod cluster;
pub mod names;

use std::cell::RefCell;
use std::sync::Arc;

use moqui_db::model::EntityDefinition;
use moqui_lib::object::{to_plain_string, Value};
use moqui_vault::keys::Key32;

pub use moqui_entity::entity::watch::*;

use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::{EntityFacade, FieldMap};
use crate::screen::{self, RenderOrigin};
use crate::{user, web};

/// The request header that names the tab a request is of: `<tab>;<member>;<scope>;<load>`. The tab is the id its page
/// made up; the member is the cluster member its socket is with, empty when not known; the scope is the part of the
/// page the request loads and the load its number, both left out for a request that loads none.
pub const TAB_HEADER: &str = "X-Moqui-Tab";

/// The response header of a request whose reads are watched: `1`; `once` when the page shows something the session gave
/// it once (a saved message, the values of a failed form), which reading it again would not show; or `refused` for a
/// check of a page that writes as it is made, whose answer is not the page.
pub const WATCHED_HEADER: &str = "X-Moqui-Watch";

/// The service that says whether the user sees a record, by the app's own rule.
const RECORD_VISIBLE: &str = "org.moqui.chat.ChatServices.check#RecordVisible";

/// The label of the key the records are hashed with, derived from the session cookie's, which a cluster shares.
const HASH_LABEL: &str = "moqui entity watch v1";
/// So of the key that the keys of rows are sealed with for the other members.
const SEAL_LABEL: &str = "moqui entity watch row keys v1";

/// A request's tab, as its header says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab<'a> {
    pub tab: &'a str,
    pub member: &'a str,
    /// The part of the page the request loads, and which load of it.
    pub part: Option<(&'a str, u64)>,
}

impl<'a> Tab<'a> {
    /// The tab `text` names; none for anything not in the form the client writes.
    #[must_use]
    pub fn parse(text: &'a str) -> Option<Self> {
        let mut parts = text.split(';');
        let tab = parts.next().filter(|tab| valid_tab(tab))?;
        let member = parts.next().unwrap_or("");
        let scope = parts.next().unwrap_or("");
        let load = parts.next();
        if parts.next().is_some() || !(member.is_empty() || valid_tab(member)) {
            return None;
        }
        let part = match (scope, load) {
            ("", _) => None,
            (scope, Some(load)) if valid_scope(scope) => Some((scope, load.parse().ok()?)),
            _ => return None,
        };
        Some(Self { tab, member, part })
    }
}

/// The form of a tab's id, which its page makes at random, and of a cluster member's.
#[must_use]
pub fn valid_tab(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// The form of a scope: printable ASCII with none of the header's own marks.
#[must_use]
pub fn valid_scope(text: &str) -> bool {
    (1..=200).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_graphic() && byte != b';')
}

/// Set up the registry of the facade the factory is given: the memory its limit is a share of.
pub(crate) fn attached(factory: &ExecutionContextFactory, facade: &EntityFacade) {
    let limit = crate::context::resources::readings(factory).memory_limit();
    facade.watches().set_memory_limit(limit.map(|(bytes, _)| bytes));
}

/// Hash the records with the key every member of the cluster works out, as this one starts in it and before a page can
/// open. Not as the facade is attached: the session cookie key it is made of may be a row of the database
/// (`moqui.security.SecretValue`), which cannot be read before. A server that never starts in a cluster (`moqui test`)
/// keeps the random key of its process.
pub(crate) fn share_hash_key(facade: &EntityFacade) {
    match user::session::derived_cookie_key(HASH_LABEL) {
        Ok(key) if facade.watches().set_hash_key(HashKey::of_secret(&key)) => {}
        Ok(_) => tracing::error!("Entity Watch works on this server alone: records were hashed before it started"),
        Err(err) => tracing::warn!("Entity Watch works on this server alone: {err}"),
    }
    let seal_key = user::session::derived_cookie_key(SEAL_LABEL);
    if let Some(key) = seal_key.ok().and_then(|key| Key32::from_slice(&key).ok()) {
        facade.watches().set_seal_key(key);
    }
}

/// What signed the request on this thread in, which its tab's watches end with. None for one with neither a session
/// that is kept nor a login key.
fn credential() -> Option<Credential> {
    if let Some(link) = LINK.with(|link| link.borrow().clone()) {
        return Some(Credential::Link(link));
    }
    if let Some(key) = user::login_key_id() {
        return Some(Credential::LoginKey(Arc::from(key)));
    }
    user::session::bound_session_id().map(|id| Credential::Session(Arc::from(id)))
}

thread_local! {
    /// The link of the terminal client the request on this thread is of ([`of_link`]).
    static LINK: RefCell<Option<Arc<str>>> = const { RefCell::new(None) };
}

/// The request on this thread is one of a terminal client in this process, until this is dropped ([`of_link`]).
#[must_use = "the request is the link's only while this lives"]
pub struct LinkRequest {
    check: Option<check::Check>,
    _rights: Option<read::Request>,
}

/// The render on this thread from here on is a request of the terminal client with the link `link`: what it reads is noted
/// for the tab its header names, as a browser's request is, though it has no web session and no login key. `checks`: it only
/// looks whether something changed (`watch/check.rs`), so it leaves nothing behind. Its user is signed in already, and nothing of
/// what they may see is read yet.
pub fn of_link(facade: Option<&EntityFacade>, link: &Arc<str>, checks: bool) -> LinkRequest {
    LINK.with(|held| *held.borrow_mut() = Some(Arc::clone(link)));
    LinkRequest {
        check: checks.then(check::start),
        _rights: facade.map(read::begin_request),
    }
}

impl LinkRequest {
    /// Whether it asked for something a check may not do, so what it answers is not the screen.
    #[must_use]
    pub fn refused(&self) -> bool {
        self.check.is_some() && check::refused()
    }
}

impl Drop for LinkRequest {
    fn drop(&mut self) {
        LINK.with(|held| *held.borrow_mut() = None);
    }
}

/// Whether the request on this thread is of such a link.
pub(crate) fn link_request() -> bool {
    LINK.with(|link| link.borrow().is_some())
}

/// Whether what `origin` renders is a page of the tab its request names: a browser's, or that of a terminal client.
fn of_a_tab(origin: &RenderOrigin) -> bool {
    match origin {
        RenderOrigin::Browser => true,
        RenderOrigin::Terminal => link_request(),
        _ => false,
    }
}

/// The credential the work on this thread signed in with, that is not a session's ([`Origin::login_key`]).
pub fn signed_in_by() -> Option<Arc<str>> {
    let app_password = || user::app_password_id().map(|id| format!("app:{id}"));
    user::login_key_id().or_else(app_password).map(Arc::from)
}

/// Who writes on this thread, for the change a commit leaves for the tabs that show the record.
pub(crate) fn origin() -> Origin {
    let user = user::current_user_id().ok().flatten().map(Arc::from);
    let tab = web::current_request()
        .and_then(|request| {
            let header = request.header(TAB_HEADER)?;
            Tab::parse(header).map(|tab| Arc::from(tab.tab))
        })
        // an agent's or a job's own work inside a request is not the tab's
        .filter(|_| screen::current_origin().is_none_or(|origin| of_a_tab(&origin)));
    Origin {
        user,
        tab,
        document: SAVED.with(|saved| saved.borrow().clone()),
        run: agent_run(),
        login_key: signed_in_by(),
    }
}

/// Run `work` and answer the records and the lists it read too: those of a render with
/// [`crate::screen::RenderOptions::noted`], for a watch that stands with no tab. None when watching is off.
pub fn noted<T>(facade: &EntityFacade, work: impl FnOnce() -> T) -> (T, Option<read::Seen>) {
    let _primary = read::primary_only();
    let reader = read::start_page(facade);
    let out = work();
    (out, reader.map(read::Reader::finish))
}

/// How the `triggerRef` of the run of a call from an agent of another program begins; the rest is what that calls itself.
pub const OUTSIDE_CLIENT: &str = "client:";

/// The entity of the pages that are edited together, and its key field.
const PAGE: (&str, &str) = ("moqui.resource.wiki.WikiPage", "wikiPageId");

/// `editor` (a user id, or [`screen::agent_tools::ASSIST_EDITOR`] and the user an agent works for) edited the document
/// `key` (`WikiPage:100023`), which is open on this server: told to the watches that stand on its page, long before a
/// version is saved. The run is the one on this thread, if any.
pub fn document_changed(facade: &EntityFacade, key: &str, editor: &str) {
    let watches = facade.watches();
    let Some(page_id) = key.strip_prefix("WikiPage:").filter(|_| watches.any_standing()) else {
        return;
    };
    let values = FieldMap::from([(Arc::from(PAGE.1), Value::string(page_id))]);
    match record_key(facade, PAGE.0, &values) {
        Ok(Some(record)) => {
            let user = editor
                .strip_prefix(screen::agent_tools::ASSIST_EDITOR)
                .unwrap_or(editor);
            let change = Change {
                origin: Origin {
                    user: Some(Arc::from(user)),
                    run: agent_run(),
                    login_key: signed_in_by(),
                    ..Origin::default()
                },
                fields: Vec::new(),
            };
            watches.changed_live(record, &Arc::new(change));
        }
        Ok(None) => {}
        Err(err) => tracing::warn!("The watches of {key} were not told of an edit: {err}"),
    }
}

/// How what stands for an agent among the users at a record begins ([`agent_at`]); its key there follows, and after another
/// colon the part it works on.
pub const AGENT_AT: &str = "agent:";

/// The agent with the key `agent` of `moqui_collab::agents` works on the document `key` for `millis` milliseconds more, on the
/// part known as `part`, and edits it for `edits` of them: those who have its page open are told that it is there, and when it
/// goes on to another part.
pub fn agent_at(facade: &EntityFacade, key: &str, (agent, part): (&str, &str), (millis, edits): (i64, i64)) {
    let watches = facade.watches();
    let Some(page_id) = key.strip_prefix("WikiPage:").filter(|_| watches.settings().enabled) else {
        return;
    };
    let values = FieldMap::from([(Arc::from(PAGE.1), Value::string(page_id))]);
    match record_key(facade, PAGE.0, &values) {
        Ok(Some(record)) => {
            let span = |millis: i64| u64::try_from(millis).unwrap_or(0);
            let agent = format!("{AGENT_AT}{agent}");
            watches.agent_at(record, (&agent, part), span(millis), span(edits));
        }
        Ok(None) => {}
        Err(err) => tracing::warn!("Those at {key} were not told of an agent there: {err}"),
    }
}

/// The agent run this thread works for.
fn agent_run() -> Option<Arc<str>> {
    ExecutionContext::with_current(ExecutionContext::agent_origin)
        .flatten()
        .and_then(|agent| agent.run_id)
        .map(Arc::from)
}

thread_local! {
    /// The document edited together that this thread saves.
    static SAVED: RefCell<Option<Arc<str>>> = const { RefCell::new(None) };
}

/// What this thread writes until it is dropped is the save of a document edited together: who has that open sees it already.
#[must_use = "the writes are the document's only while this lives"]
pub struct DocumentSave(Option<Arc<str>>);

/// Whether this thread saves the document `key` now ([`saves_document`]).
#[must_use]
pub fn saving_document(key: &str) -> bool {
    SAVED.with(|saved| saved.borrow().as_deref() == Some(key))
}

/// Begin the save of the document `key`, as its editors name it (`WikiPage:100023`).
pub fn saves_document(key: &str) -> DocumentSave {
    DocumentSave(SAVED.with(|saved| saved.replace(Some(Arc::from(key)))))
}

impl Drop for DocumentSave {
    fn drop(&mut self) {
        SAVED.with(|saved| *saved.borrow_mut() = self.0.take());
    }
}

/// The records of one request's render, noted from [`reading`] on.
#[must_use = "what is read is noted only while this lives"]
pub(crate) struct Reading {
    facade: EntityFacade,
    /// The cluster member with the tab's socket.
    member: String,
    part: Part,
    reader: read::Reader,
}

/// The words that say how long ago something was, as screens write them; `WebrootWatch.js` has the same.
const AGO: [&str; 12] = [
    "min ago",
    "h ago",
    "d ago",
    "minutes ago",
    "minute ago",
    "hours ago",
    "hour ago",
    "days ago",
    "day ago",
    "seconds ago",
    "s ago",
    "just now",
];

/// For a terminal client that watches what this request loads, the words of a time ago in the user's language: they are
/// others at each look, and no change. None where they are the English ones, which the client knows.
pub(crate) fn ago_words() -> Option<serde_json::Value> {
    let request = web::current_request()?;
    Tab::parse(request.header(TAB_HEADER)?)?.part?;
    let mut words = Vec::new();
    for word in AGO {
        let localized = crate::l10n::localize(word).ok()?;
        if localized != word {
            words.push(serde_json::Value::from(localized));
        }
    }
    (!words.is_empty()).then(|| words.into())
}

/// A request that may load a part of a tab's page begins on this thread, before anything of its user is known: what it is read by
/// counts from here on.
pub(crate) fn begin_request(request: &web::WebRequest, facade: Option<&EntityFacade>) -> Option<read::Request> {
    request.header(TAB_HEADER)?;
    facade.map(read::begin_request)
}

/// Note what the request on this thread reads from now on, when it loads a part of a tab's page for a signed-in user at
/// a browser or a terminal client: not for an agent's render, a presenter's or a picture's page, or one under a simulation.
pub(crate) fn reading(request: &web::WebRequest, facade: Option<EntityFacade>) -> Option<Reading> {
    let tab = Tab::parse(request.header(TAB_HEADER)?)?;
    let (scope, load) = tab.part?;
    let facade = facade.filter(|facade| facade.watches().enabled())?;
    if !screen::current_origin().is_some_and(|origin| of_a_tab(&origin))
        || crate::entity::cache::sim_entered()
        || user::session::presenter_mark().is_some()
    {
        return None;
    }
    let user = user::current_user_id().ok().flatten().filter(|user| !user.is_empty())?;
    let part = Part {
        key: TabKey {
            user: Arc::from(user),
            tab: Arc::from(tab.tab),
        },
        credential: credential()?,
        scope: Arc::from(scope),
        load,
    };
    if check::checking() && facade.watches().may_check(&part.key, scope) {
        check::set_uncounted();
    }
    let reader = read::start_page(&facade)?;
    Some(Reading {
        facade,
        member: tab.member.to_string(),
        part,
        reader,
    })
}

/// The answer being made shows something the session gives once ([`WATCHED_HEADER`]).
pub(crate) fn note_once() {
    if read::on() && !check::checking() {
        web::set_header(WATCHED_HEADER, Some("once"));
    }
}

/// The web session `id` ended, or goes on as `to` for the same user: its tabs' watches end, or go with it.
pub(crate) fn session_ended(factory: &ExecutionContextFactory, id: &str, to: Option<&str>) {
    let Some(facade) = factory.entity() else {
        return;
    };
    match to {
        Some(to) => facade.watches().move_session(id, to),
        None => {
            facade.watches().clear_session(id);
        }
    }
}

impl Reading {
    /// Say in the answer that it is watched, before any of it goes out.
    pub(crate) fn announce(&self, once: bool) {
        web::set_header(WATCHED_HEADER, Some(if once { "once" } else { "1" }));
    }

    /// Register what was read, once the answer is whole. A refused or failed one, and a redirect, watches nothing.
    pub(crate) fn done(self) {
        let mut seen = self.reader.finish();
        if web::output_status() != 200 || check::refused() {
            return;
        }
        let watches = self.facade.watches();
        if !cluster::is_elsewhere(&self.facade, &self.member, &self.part) {
            watches.register(self.part, seen);
            return;
        }
        // its lists stay here, as a condition and the filter of a user leave no server
        let lists = seen.split_lists();
        let holds = watches.register_for(&self.member, self.part.clone(), lists);
        // one may have been left out here for the lists that the tab has already
        let seen = seen.or_unheld(holds && watches.unheld(&self.part.key).contains(&self.part.scope));
        if !cluster::send_part(&self.facade, &self.member, &self.part, &seen, holds) && holds {
            watches.let_go(&self.member, &[AwayPart::of(&self.part)]);
        }
    }
}

/// Note that the screen rendered on this thread is about the record of `entity_name` with the key `id`, whose viewers may
/// be shown to each other with `viewers`. Nothing when nothing is noted here, or for a record that is not there to name.
pub(crate) fn focus(entity_name: &str, id: &str, viewers: bool) {
    if !read::on() || entity_name.is_empty() || id.is_empty() {
        return;
    }
    let Some(facade) = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten() else {
        return;
    };
    let viewers = viewers && shows_people();
    // an id of one value: a record with several key fields is named with ec.entity.watchRecord
    let key = facade.with_entity(entity_name, |entity, _, _| match entity.pk_field_names()[..] {
        [field] => Ok(Some(Arc::from(field))),
        _ => Ok(None),
    });
    if let Ok(Some(field)) = key {
        let values = FieldMap::from([(field, Value::string(id))]);
        // the id is the request's word: a find of the page is what says that the user sees the record
        let about = read::About { viewers, read: false };
        read::record(&facade, entity_name, &values, Some(about));
    }
}

/// Whether the app says that the user of this render sees the record (`check#RecordVisible`): no where no app says it.
fn app_shows(entity_name: &str, id: &str) -> bool {
    let _paused = read::pause();
    let record = [("recordEntityName", entity_name), ("recordId", id)];
    let record = record.map(|(name, value)| (name.to_string(), Value::string(value)));
    match crate::service::shell::call_tolerant(RECORD_VISIBLE, &record.into()) {
        Ok(out) => out.get("recordVisible") == Some(&Value::Bool(true)),
        Err(err) => {
            tracing::error!("Whether {entity_name} {id} is shown to its user is not known: {err}");
            false
        }
    }
}

/// The form `name` of the screen at `location`, which the screen on this thread draws now, for others who have it open to
/// fill it in with this user: its key, its entity and its record's id with a space between; none for one that is its
/// user's alone. Its record is of the entity `declared` (the form's `co-edit`), or of `map_entity` when the form's map is
/// an entity value; its key values are those in the context, where the map's are first. None too for a record that the user was
/// not given in this render ([`read::was_given`]), unless the app says that they see it. [`form_fields`] says which fields the
/// user may edit.
pub(crate) fn form(location: &str, name: &str, declared: &str, map_entity: Option<String>) -> Option<String> {
    if !read::on() || declared == "false" || name.is_empty() {
        return None;
    }
    let entity = match declared {
        "" | "true" => map_entity?,
        declared => declared.to_string(),
    };
    let facade = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten()?;
    let watches = facade.watches();
    if !watches.settings().co_edit || !shows_people() {
        return None;
    }
    let names = |entity: &EntityDefinition| entity.pk_field_names().iter().map(|name| Arc::from(&**name)).collect();
    let fields: Vec<Arc<str>> = facade.with_entity(&entity, |entity, _, _| Ok(names(entity))).ok()?;
    let mut values = FieldMap::new();
    for field in fields {
        let value = crate::script::context_value(&field).filter(|value| !to_plain_string(value).is_empty())?;
        values.insert(field, value);
    }
    // of an entity whose records are watched and whose viewers may be shown
    let record = shown_record(&facade, &entity, &values)?;
    // the key may be the request's word alone, of a record that was kept from the user
    if !read::was_given(record.key) && !app_shows(&record.entity, &record.id) {
        return None;
    }
    let key = watches.form_key(location, name, record.key)?;
    let text = format!("{} {} {}", form_text(key), record.entity, record.id);
    let form = Form {
        key,
        record: record.key,
        entity: record.entity,
        id: record.id,
        fields: Vec::new(),
    };
    read::form(form).then_some(text)
}

/// The fields of the form [`form`] answered with `text` that were drawn for the user to edit, each with how its value is
/// written. An encrypted field, one with the name of an encrypted field, and one no AI may read are not shared; of a form that does not say it is edited together
/// (`own`), only the record's own fields are.
pub(crate) fn form_fields(text: &str, own: bool, fields: Vec<(Arc<str>, Arc<str>)>) {
    let Some(key) = text.split(' ').next().and_then(form_number) else {
        return;
    };
    let Some(facade) = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten() else {
        return;
    };
    read::form_fields(key, |entity| {
        let shared = facade.with_entity(entity, |entity, _, model| {
            let shared = fields.into_iter().filter_map(|(name, kind)| match entity.field(&name) {
                Some(field) if field.encrypt || field.ai_opt_out => None,
                // a number that nothing says is one but its field
                Some(field) if &*kind == "text" && is_number(&field.field_type) => Some((name, Arc::from("number"))),
                Some(_) => Some((name, kind)),
                None if own || model.is_encrypted_name(&name) => None,
                None => Some((name, kind)),
            });
            Ok(shared.collect())
        });
        // of an entity that cannot be looked up nothing is shared
        shared.unwrap_or_default()
    });
}

fn is_number(field_type: &str) -> bool {
    field_type.starts_with("number-") || field_type.starts_with("currency-")
}

/// A form's key as a page has it.
#[must_use]
pub fn form_text(key: u64) -> String {
    format!("{key:016x}")
}

#[must_use]
pub fn form_number(text: &str) -> Option<u64> {
    (text.len() == 16).then(|| u64::from_str_radix(text, 16).ok()).flatten()
}

/// Whether the signed-in user is shown to others at a record, and they to them: nobody from outside is (`EXTERNAL_USER`).
pub(crate) fn shows_people() -> bool {
    let _paused = read::pause();
    !user::current_user_external()
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
