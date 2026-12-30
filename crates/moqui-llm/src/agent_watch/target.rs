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

//! What a watch is of ([`Target`]), and what it is now ([`look`]).
//!
//! A look is made as the watch's user ([`super::as_watcher`]), so it says no where they may not see it:
//!
//! - a **page** by the wiki's own access and the rule of agents' reads ([`page_read`]);
//! - a **sheet** by its reports' check;
//! - a **screen** by rendering it, with its own authorization, organization and filters; it is of the records that render
//!   read, or of the one that was named when that is among them;
//! - a **record** alone, with no screen, for a user who holds [`super::WATCH_ALL`] only, and no entity the generic tools
//!   keep back (credentials, keys, group membership).
//!
//! What it is now is kept as hashes and a number ([`Mark`]), which say that it is another now and which section of a page
//! is, and nothing of what it was.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_core::context::{ErrorKind, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue, FieldMap};
use moqui_core::screen::{make_render, RenderOptions, RenderOrigin, TransitionGate};
use moqui_core::service::call::{sync_checked, CallOptions};
use moqui_core::watch;
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::WATCH_ALL;
use crate::mcp::resources::{groups_permit, MoquiUri};
use crate::run::quietly;
use crate::text_of;

const PAGE: &str = "moqui.resource.wiki.WikiPage";
const SHEET: &str = "moqui.calc.CalcDocumentHead";
const DEFINITION: &str = "moqui.report.ReportDefinition";
/// The sections of a page that are told apart; what comes after them is the last one's.
const SECTIONS: usize = 400;

/// What a watch is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Page {
        page_id: String,
    },
    Sheet {
        definition_id: String,
    },
    Record {
        entity: String,
        id: String,
    },
    Screen {
        /// With its parameters.
        path: String,
        /// Only this one of the records it reads.
        record: Option<(String, String)>,
    },
}

impl Target {
    pub(super) fn of(row: &EntityValue) -> Self {
        let text = |name: &str| text_of(row, name).unwrap_or_default();
        let (entity, id) = (text("targetEntity"), text("targetId"));
        match text("targetType").as_str() {
            "page" => Target::Page { page_id: id },
            "sheet" => Target::Sheet { definition_id: id },
            "record" => Target::Record { entity, id },
            _ => Target::Screen {
                path: text("targetPath"),
                record: (!entity.is_empty()).then_some((entity, id)),
            },
        }
    }

    /// Its columns.
    pub(crate) fn fields(&self) -> Vec<(&'static str, String)> {
        match self {
            Target::Page { page_id } => vec![("targetType", "page".into()), ("targetId", page_id.clone())],
            Target::Sheet { definition_id } => {
                vec![("targetType", "sheet".into()), ("targetId", definition_id.clone())]
            }
            Target::Record { entity, id } => vec![
                ("targetType", "record".into()),
                ("targetEntity", entity.clone()),
                ("targetId", id.clone()),
            ],
            Target::Screen { path, record } => {
                let mut fields = vec![("targetType", "screen".into()), ("targetPath", path.clone())];
                if let Some((entity, id)) = record {
                    fields.push(("targetEntity", entity.clone()));
                    fields.push(("targetId", id.clone()));
                }
                fields
            }
        }
    }

    /// What it is called with nothing read: by its ids.
    pub(crate) fn plain(&self) -> String {
        match self {
            Target::Page { page_id } => format!("page {page_id}"),
            Target::Sheet { definition_id } => format!("sheet {definition_id}"),
            Target::Record { entity, id } => format!("{} {id}", short_name(entity)),
            Target::Screen { path, record: None } => format!("screen {path}"),
            Target::Screen {
                path,
                record: Some((entity, id)),
            } => format!("{} {id} on {path}", short_name(entity)),
        }
    }

    /// The document edited together that it is, by its key: what its saves say they come from.
    pub(super) fn document_key(&self) -> Option<String> {
        match self {
            Target::Page { page_id } => Some(format!("WikiPage:{page_id}")),
            _ => None,
        }
    }
}

fn short_name(entity: &str) -> &str {
    entity.rsplit('.').next().unwrap_or(entity)
}

/// What a target was when it was looked at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Mark {
    /// Of a page, the hash of each section's heading and of its text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<(String, String)>,
    /// Of a page, a hash for each agent that said which section it works on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taken: Vec<String>,
    /// Of anything else: a hash of it, or a sheet's last edit. Empty for a page.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub whole: String,
    /// It was not there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
    /// It is another each time it is looked at, so any change to a record of it counts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restless: bool,
}

impl Mark {
    /// Those who took a section since `before`. That one is done with its section is nothing to tell.
    pub(super) fn taken_since(&self, before: &Mark) -> Vec<String> {
        let new = self.taken.iter().filter(|one| !before.taken.contains(one));
        new.cloned().collect()
    }

    /// The sections of a page that are another since `before`, by the hash of their heading, and how many are gone.
    pub(super) fn sections_since(&self, before: &Mark) -> (Vec<String>, usize) {
        let mut was: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (heading, text) in &before.sections {
            was.entry(heading).or_default().push(text);
        }
        let mut changed: Vec<String> = Vec::new();
        for (heading, text) in &self.sections {
            let texts = was.get_mut(heading.as_str());
            // several of one heading (Tasks, under each part) are told apart by their texts
            let same = texts.and_then(|texts| {
                let at = texts.iter().position(|one| one == text)?;
                Some(texts.remove(at))
            });
            if same.is_none() {
                changed.push(heading.clone());
            }
        }
        let mut gone = 0;
        for (heading, left) in was {
            let another = changed.iter().filter(|one| *one == heading).count();
            gone += left.len().saturating_sub(another);
        }
        changed.dedup();
        (changed, gone)
    }
}

/// What is said of a page that is not there and of one the user may not read alike, as which it is says something of it.
pub(crate) const NO_PAGE: &str =
    "there is no such page, or the user may not read it (name it by its id, or as space/path)";

/// What a look came to.
pub(crate) enum Look {
    /// The user may not see it, or it is not there to be seen; why, for the agent.
    Refused(String),
    Seen(Box<Seen>),
}

pub(crate) struct Seen {
    pub mark: Mark,
    /// What it is called, for the agent.
    pub title: String,
    /// The headings of a page by their hash.
    pub headings: BTreeMap<String, String>,
    /// The agents that work on a section of a page, by their hash: who, and the section.
    pub takers: BTreeMap<String, (super::Who, String)>,
    /// The names of a record's fields that may be told.
    pub fields: Vec<String>,
    /// The records it is of, by their key and their entity's number in this process.
    pub records: Vec<(u64, u32)>,
    /// The lists that a screen shows, for the rows that come into them.
    pub lists: watch::HeldLists,
    /// Where in this server's changes the look began: what was committed since may not be in it.
    pub since: watch::Mark,
}

fn hash(salt: &str, text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(salt.as_bytes());
    hasher.update([0]);
    hasher.update(text.as_bytes());
    moqui_lib::sigv4::hex(&hasher.finalize()[..8])
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(yes)) => *yes,
        Some(value) => matches!(to_plain_string(value).as_str(), "true" | "Y"),
        None => false,
    }
}

/// A service that answers for the current user, with authorization off: what it answers is only looked at here.
fn ask(name: &str, parameters: &[(&str, Value)]) -> Result<BTreeMap<String, Value>, Error> {
    let parameters = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let options = CallOptions {
        disable_authz: true,
        ..CallOptions::default()
    };
    sync_checked(name, &parameters, &options).map_err(Error::from)
}

/// Look at `target` as the current user, for the agent `who`. `salt` is the watch's own, so
/// that the hashes of two watches say nothing of each other.
///
/// # Errors
///
/// Returns an error when it could not be looked at, which says nothing of whether the user may see it.
pub(crate) fn look(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    target: &Target,
    salt: &str,
    who: &super::As,
) -> Result<Look, Error> {
    // writes are noted from here on, also when nobody else watches anything
    let _interest = facade.watches().take_interest();
    let since = facade.watches().mark_now();
    let seen = |mark: Mark, title: String, records: Vec<(u64, u32)>| Seen {
        mark,
        title,
        headings: BTreeMap::new(),
        takers: BTreeMap::new(),
        fields: Vec::new(),
        records,
        lists: watch::HeldLists::default(),
        since,
    };
    match target {
        Target::Page { page_id } => {
            if !groups_permit(&who.roles, "org.moqui.resource.WikiServices.render#WikiPage") {
                return Ok(Look::Refused(NO_PAGE.into()));
            }
            let Some((name, text)) = page_text(factory, facade, page_id)? else {
                return Ok(Look::Refused(NO_PAGE.into()));
            };
            let records = key_of(facade, PAGE, page_id)?.into_iter().collect();
            let mut seen = seen(Mark::default(), format!("page \"{name}\" ({page_id})"), records);
            for (heading, text) in sections(&text) {
                let named = hash(salt, &heading);
                seen.mark.sections.push((named.clone(), hash(salt, &text)));
                seen.headings.insert(named, heading);
            }
            for (key, who, section) in takers(facade, page_id)? {
                let known = hash(salt, &format!("{key}\u{0}{section}"));
                seen.mark.taken.push(known.clone());
                seen.takers.insert(known, (who, section));
            }
            Ok(Look::Seen(Box::new(seen)))
        }
        Target::Sheet { definition_id } => {
            let readable = ask(
                "org.moqui.report.ReportServices.check#DefinitionRead",
                &[("definitionId", Value::string(definition_id))],
            )?;
            let permitted = || groups_permit(&who.roles, "org.moqui.report.ReportServices.get#Definition");
            if !truthy(readable.get("readable")) || !permitted() {
                return Ok(Look::Refused(
                    "there is no such sheet, or the user may not read it".into(),
                ));
            }
            // one that is not opened for agents says nothing to them of its edits either
            let kept = ask(
                "org.moqui.calc.CalcServices.check#CalcAgentRead",
                &[("definitionId", Value::string(definition_id))],
            )?;
            if kept.get("keptReason").is_some_and(|reason| !reason.is_null()) {
                return Ok(Look::Refused("this sheet is not shared with agents".into()));
            }
            let one = |entity: &str, field: &str| {
                quietly(|| {
                    let row = facade
                        .find(entity)?
                        .eq("definitionId", Value::string(definition_id))
                        .disable_authz()
                        .one()?;
                    Ok::<_, Error>(row.and_then(|row| text_of(&row, field)).unwrap_or_default())
                })
            };
            // a version saved elsewhere than in the grid is a change too; one the grid saved holds edits told already
            let version = one(DEFINITION, "versionNumber")?;
            let elsewhere = (version != one(SHEET, "savedVersion")?).then_some(version);
            let mark = Mark {
                whole: format!("{}.{}", one(SHEET, "lastSeq")?, elsewhere.unwrap_or_default()),
                ..Mark::default()
            };
            let mut records: Vec<(u64, u32)> = key_of(facade, SHEET, definition_id)?.into_iter().collect();
            records.extend(key_of(facade, DEFINITION, definition_id)?);
            let title = format!("sheet \"{}\" ({definition_id})", one(DEFINITION, "title")?);
            Ok(Look::Seen(Box::new(seen(mark, title, records))))
        }
        Target::Record { entity, id } => {
            let Some(known) = Entity::of(facade, entity)? else {
                return Ok(Look::Refused(format!(
                    "there is no entity {entity} that can be watched"
                )));
            };
            if !moqui_core::user::has_permission(WATCH_ALL)? {
                return Ok(Look::Refused(format!(
                    "a record by itself is watched with the permission {WATCH_ALL}: watch it on a screen that shows it (path)"
                )));
            }
            let Some(key) = known.key(id) else {
                return Ok(Look::Refused(format!("its id is one value for {}", known.key_fields())));
            };
            let Some(record) = record_of(facade, &known.name, &key)? else {
                return Ok(Look::Refused(format!("{entity} is not watched for changes")));
            };
            let row = quietly(|| {
                let find = facade.find(&known.name)?.use_cache(false).disable_authz();
                key.iter()
                    .fold(find, |find, (field, value)| find.eq(field.as_ref(), value.clone()))
                    .one()
            })?;
            let mark = match row {
                None => Mark {
                    gone: true,
                    ..Mark::default()
                },
                Some(row) => {
                    let values = known.told.iter().map(|field| match row.get(field.as_str()) {
                        None | Some(Value::Null) => "\u{0}".to_string(),
                        Some(value) => format!("{}\u{1}", to_plain_string(value)),
                    });
                    Mark {
                        whole: hash(salt, &values.collect::<Vec<_>>().join("\u{1f}")),
                        ..Mark::default()
                    }
                }
            };
            let mut seen = seen(mark, target.plain(), vec![record]);
            seen.fields = known.told;
            Ok(Look::Seen(Box::new(seen)))
        }
        Target::Screen { path, record } => {
            let shown = match rendered(factory, facade, path, who)? {
                Ok(shown) => shown,
                Err(why) => return Ok(Look::Refused(why)),
            };
            // all it reads, also with the one that is told of: what it shows is another by the others too, and its mark is
            // to be what it was right before a change of the one
            let records = shown.records;
            if let Some((entity, id)) = record {
                // a screen reads more than it shows, so one that is read and not shown is as one that is not there
                let there = match wanted(facade, entity, id)? {
                    Some((key, values)) => {
                        records.iter().any(|(read, _)| *read == key)
                            && (shown.about.contains(&key) || values.iter().all(|value| names(&shown.text, value)))
                    }
                    None => false,
                };
                if !there {
                    return Ok(Look::Refused(format!(
                        "{screen} does not show {} {id}: name a screen that does",
                        short_name(entity),
                        screen = bare(path),
                    )));
                }
            }
            if records.is_empty() && shown.lists.is_empty() {
                return Ok(Look::Refused(format!(
                    "{} reads no record that can be watched",
                    bare(path)
                )));
            }
            let mark = Mark {
                whole: hash(salt, &steady(&shown.text)),
                ..Mark::default()
            };
            let mut seen = seen(mark, target.plain(), records);
            seen.lists = shown.lists;
            Ok(Look::Seen(Box::new(seen)))
        }
    }
}

/// A screen's path without its parameters.
fn bare(path: &str) -> &str {
    path.split_once('?').map_or(path, |(screen, _)| screen)
}

/// The key of the record `id` of `entity`, and the values it is made of.
fn wanted(facade: &EntityFacade, entity: &str, id: &str) -> Result<Option<(u64, Vec<String>)>, Error> {
    let Some(known) = Entity::of(facade, entity)? else {
        return Ok(None);
    };
    let Some(values) = known.key(id) else {
        return Ok(None);
    };
    let record = record_of(facade, &known.name, &values)?;
    Ok(record.map(|(key, _)| (key, values.values().map(to_plain_string).collect())))
}

/// The one record whose changes are told of a watch of a screen, where it names one: its key.
pub(super) fn only(facade: &EntityFacade, target: &Target) -> Result<Option<u64>, Error> {
    match target {
        Target::Screen {
            record: Some((entity, id)),
            ..
        } => Ok(wanted(facade, entity, id)?.map(|(key, _)| key)),
        _ => Ok(None),
    }
}

/// Whether `text` has `id` in it as a word of its own, not as a part of another id or number.
fn names(text: &str, id: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    !id.is_empty()
        && text.match_indices(id).any(|(at, _)| {
            !text[..at].chars().next_back().is_some_and(part) && !text[at + id.len()..].chars().next().is_some_and(part)
        })
}

struct Shown {
    text: String,
    records: Vec<(u64, u32)>,
    lists: watch::HeldLists,
    /// The keys of the records the screen says it is about.
    about: Vec<u64>,
}

/// The screen at `path` as the terminal has it, and the records and lists its render read; why not, where the user may not see it.
fn rendered(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    path: &str,
    who: &super::As,
) -> Result<Result<Shown, String>, Error> {
    if let Err(problem) = crate::screen::check_screen_path(factory, path) {
        return Ok(Err(problem));
    }
    let (screen, query) = path.split_once('?').unwrap_or((path, ""));
    let decode = moqui_core::web::percent_decode;
    let parameters: BTreeMap<String, Value> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .map(|(key, value)| (decode(key), Value::string(decode(value))))
        .collect();
    let render = make_render(factory)
        .root_screen(moqui_core::screen::info::root_screen_for_host(factory, "", "webroot")?)
        .screen_path(screen)
        .parameters(parameters)
        .render_mode("tui")
        .options(RenderOptions {
            origin: RenderOrigin::Agent {
                agent_id: who.agent_id.clone(),
                run_id: who.run_id.clone(),
            },
            gate: TransitionGate::Hold,
            write_fence: true,
            noted: true,
        });
    let (output, mut read) = watch::noted(facade, || render.render());
    let output = match output {
        Ok(output) => output,
        Err(error) if refuses(ErrorKind::of(&error)) => {
            return Ok(Err(format!("{screen} is not there, or the user may not open it")))
        }
        Err(error) => return Err(error.into()),
    };
    match output.status {
        200 => {}
        401 | 403 | 404 => return Ok(Err(format!("{screen} is not there, or the user may not open it"))),
        status => return Err(Error::new(format!("{screen} answered {status}"))),
    }
    let lists = read.as_mut().map(watch::read::Seen::take_lists);
    let read = read.as_ref();
    Ok(Ok(Shown {
        text: output.body_text(),
        records: read.map(|read| read.records().to_vec()).unwrap_or_default(),
        lists: lists.unwrap_or_default(),
        about: read
            .map(|read| read.focus().iter().map(|focus| focus.key).collect())
            .unwrap_or_default(),
    }))
}

fn refuses(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::NotFound | ErrorKind::Unauthorized | ErrorKind::AuthenticationRequired
    )
}

/// What a screen shows without what is another each time it is drawn: how long ago something was, and the instants and keys
/// made anew for a save.
fn steady(text: &str) -> String {
    static LOOSE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r#"(?i)\b\d+\s*(?:s|min|h|d|seconds?|minutes?|hours?|days?) ago\b|\bjust now\b|"operationKey"\s*:\s*"[^"]*"|"moquiSessionToken"\s*:\s*"[^"]*""#,
        )
        .expect("a fixed pattern")
    });
    LOOSE.replace_all(text, "~").into_owned()
}

/// Whether two looks at a screen one after the other are the same, or it is another each time.
pub(crate) fn restless(first: &Seen, second: &Seen) -> bool {
    first.mark.whole != second.mark.whole
}

// ---- pages ----

/// Whether the current user's agent may read the wiki page `page_id`: they may view it, and it is of no chat room that
/// agents do not read (an encrypted one, one with members from outside the organization). Its row, when so.
fn page_read(facade: &EntityFacade, page_id: &str) -> Result<Option<EntityValue>, Error> {
    let access = ask(
        "org.moqui.resource.WikiServices.get#WikiPageAccess",
        &[("wikiPageId", Value::string(page_id))],
    )?;
    if !truthy(access.get("canView")) {
        return Ok(None);
    }
    let page = quietly(|| {
        facade
            .find(PAGE)?
            .eq("wikiPageId", Value::string(page_id))
            .disable_authz()
            .one()
    })?;
    let Some(page) = page else { return Ok(None) };
    let space = text_of(&page, "wikiSpaceId").unwrap_or_default();
    Ok(space_read(facade, &space)?.unwrap_or(true).then_some(page))
}

/// Whether agents may read the wiki space `space_id` for all the chat rooms' rule says: none for a space of no room.
///
/// # Errors
///
/// When the room or the rule cannot be read.
pub(crate) fn space_read(facade: &EntityFacade, space_id: &str) -> Result<Option<bool>, Error> {
    let room = quietly(|| {
        facade
            .find("moqui.chat.ChatRoom")?
            .eq("wikiSpaceId", Value::string(space_id))
            .select_field("chatRoomId")
            .disable_authz()
            .one()
    })?;
    let Some(room) = room.and_then(|room| text_of(&room, "chatRoomId")) else {
        return Ok(None);
    };
    let hidden = ask(
        "org.moqui.chat.ChatServices.find#AgentHiddenRooms",
        &[
            ("chatRoomIdList", Value::List(vec![Value::string(room)])),
            ("forRead", Value::Bool(true)),
        ],
    )?;
    let shown = matches!(hidden.get("hiddenRoomIdList"), Some(Value::List(hidden)) if hidden.is_empty());
    Ok(Some(shown))
}

/// The name and the present text of a page the current user's agent may read: of the document people edit now, where they
/// do, else of the page.
fn page_text(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    page_id: &str,
) -> Result<Option<(String, String)>, Error> {
    let Some(page) = page_read(facade, page_id)? else {
        return Ok(None);
    };
    let (space, path) = (
        text_of(&page, "wikiSpaceId").unwrap_or_default(),
        text_of(&page, "pagePath").unwrap_or_default(),
    );
    let name = path
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(&space);
    let open = ask(
        "org.moqui.resource.CollabServices.get#CollabDocument",
        &[("documentKey", Value::string(format!("WikiPage:{page_id}")))],
    )?;
    let unsaved = matches!(open.get("unsavedUserIdList"), Some(Value::List(users)) if !users.is_empty());
    if truthy(open.get("isOpen")) || unsaved {
        let text = open.get("snapshotText").map(to_plain_string).unwrap_or_default();
        return Ok(Some((name.to_string(), text)));
    }
    // as the co-editor reads it, for the server: that the user may view it was asked above, and here they have no grant of
    // a screen's, which the services this one calls would ask for
    let text = moqui_core::user::as_system(|| {
        let page = ask(
            "org.moqui.resource.WikiServices.get#WikiPageInfoById",
            &[("wikiPageId", Value::string(page_id))],
        )?;
        let location = page.get("pageLocation").map(to_plain_string).unwrap_or_default();
        factory.resource().location_text(&location)
    })??;
    Ok(Some((name.to_string(), text)))
}

/// The agents that said which section of the page `page_id` they work on (`page_edit`'s `working_on`): the key of each, who it
/// is and the section.
fn takers(facade: &EntityFacade, page_id: &str) -> Result<Vec<(String, super::Who, String)>, Error> {
    let rows = quietly(|| {
        facade
            .find("moqui.resource.CollabDocumentAgent")?
            .eq("documentKey", Value::string(format!("WikiPage:{page_id}")))
            .condition(moqui_db::sql::Condition::greater(
                "thruDate",
                crate::run::stamp(crate::run::now_millis()),
            ))
            .order_by("agentKey", false)
            .disable_authz()
            .list()
    })?;
    let of = |row: &EntityValue| {
        text_of(row, "takenMinutes")?;
        let who = super::Who {
            user: text_of(row, "userId"),
            agent: text_of(row, "agentName"),
        };
        Some((text_of(row, "agentKey")?, who, text_of(row, "sectionHeading")?))
    };
    Ok(rows.values().iter().filter_map(of).collect())
}

/// The parts of a Markdown text by its headings: what comes before the first has an empty one. A text with none is one
/// part.
fn sections(text: &str) -> Vec<(String, String)> {
    // blank lines and spaces at a line's end are no change to tell
    let kept = |text: &str| -> String {
        let lines = text.lines().map(str::trim_end).filter(|line| !line.is_empty());
        lines.map(|line| format!("{line}\n")).collect()
    };
    let mut parts: Vec<(String, String)> = Vec::new();
    for part in moqui_lib::markdown::sections(text) {
        let full = parts.len() >= SECTIONS;
        match parts.last_mut().filter(|_| full) {
            Some((_, last)) => last.push_str(&kept(&text[part.start..part.end])),
            None => parts.push((part.heading, kept(&text[part.body..part.end]))),
        }
    }
    if parts.len() > 1 && parts[0].1.is_empty() {
        parts.remove(0);
    }
    parts
}

/// What the page that an argument names is called and where it is, for who is asked to approve a change of it. None for one that
/// the current user's agent may not read.
pub(crate) fn page_called(facade: &EntityFacade, named: &str) -> Result<Option<String>, Error> {
    let Some(page_id) = find_page(facade, named)? else {
        return Ok(None);
    };
    let Some(page) = page_read(facade, &page_id)? else {
        return Ok(None);
    };
    let place = |name: &str| text_of(&page, name).unwrap_or_default();
    let (space, path) = (place("wikiSpaceId"), place("pagePath"));
    let name = path
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(&space);
    let name = crate::prompt::one_line(name, 80);
    Ok(Some(crate::prompt::one_line(&format!("{name} ({space}/{path})"), 300)))
}

/// The page an argument names: by its id, as `space/path`, or by its address among the resources of agents outside.
pub(crate) fn find_page(facade: &EntityFacade, named: &str) -> Result<Option<String>, Error> {
    let by_id = quietly(|| {
        facade
            .find(PAGE)?
            .eq("wikiPageId", Value::string(named))
            .disable_authz()
            .one()
    })?;
    if by_id.is_some() {
        return Ok(Some(named.to_string()));
    }
    let (space, path) = if named.starts_with("moqui://") {
        // a space alone is its root page
        match MoquiUri::parse(named)
            .filter(|uri| uri.kind == "wiki")
            .map(|uri| uri.segments)
        {
            Some(segments) if !segments.is_empty() => (segments[0].clone(), segments[1..].join("/")),
            _ => return Ok(None),
        }
    } else {
        match named.split_once('/') {
            Some((space, path)) => (space.to_string(), path.to_string()),
            None => return Ok(None),
        }
    };
    let found = ask(
        "org.moqui.resource.WikiServices.get#WikiPageId",
        &[("wikiSpaceId", Value::string(space)), ("pagePath", Value::string(path))],
    )?;
    Ok(found
        .get("wikiPageId")
        .map(to_plain_string)
        .filter(|page_id| !page_id.is_empty()))
}

// ---- records ----

/// An entity whose records may be watched one by one.
pub(super) struct Entity {
    pub name: String,
    keys: Vec<String>,
    /// The fields whose change is told: not one that is encrypted, that reaches no model (`ai-opt-out`), whose name says it is a
    /// secret, or that the user does not see.
    pub told: Vec<String>,
}

impl Entity {
    /// The entity `name`, by its full name or a short one that is its own; none for one that is not there or that generic
    /// tools keep back.
    pub(super) fn of(facade: &EntityFacade, name: &str) -> Result<Option<Self>, Error> {
        use moqui_core::entity::{custom_fields::CustomFieldLimits, info, sensitive};
        let Some(definition) = info::definition_info(facade, name) else {
            return Ok(None);
        };
        let text = |key: &str| definition.get(key).map(to_plain_string).unwrap_or_default();
        let full = text("fullEntityName");
        if full.is_empty() || sensitive::is_restricted_entity_or_view(facade, &full) {
            return Ok(None);
        }
        let limits = CustomFieldLimits::of(facade, &full);
        let secret = sensitive::secret_fields(facade, &full);
        let (mut keys, mut told) = (Vec::new(), Vec::new());
        if let Some(Value::List(fields)) = definition.get("fields") {
            for field in fields {
                let Value::Map(field) = field else { continue };
                let yes = |key: &str| truthy(field.get(key));
                let name = field.get("name").map(to_plain_string).unwrap_or_default();
                if yes("isPk") {
                    keys.push(name.clone());
                }
                let kept_back = yes("encrypt")
                    || yes("aiOptOut")
                    || secret.contains(&name)
                    || crate::tools::data::secret_name(&name);
                if !kept_back && !limits.hides(&name) && name != "lastUpdatedStamp" {
                    told.push(name);
                }
            }
        }
        Ok(Some(Self { name: full, keys, told }))
    }

    /// The key values of `id`: the value of the one key field, or for several a JSON object of them.
    fn key(&self, id: &str) -> Option<FieldMap> {
        if id.is_empty() {
            return None;
        }
        if let [field] = &self.keys[..] {
            return Some(FieldMap::from([(Arc::from(field.as_str()), Value::string(id))]));
        }
        let given: serde_json::Map<String, serde_json::Value> = serde_json::from_str(id).ok()?;
        self.keys
            .iter()
            .map(|field| {
                let value = match given.get(field)? {
                    serde_json::Value::String(text) => text.clone(),
                    value @ (serde_json::Value::Number(_) | serde_json::Value::Bool(_)) => value.to_string(),
                    _ => return None,
                };
                Some((Arc::from(field.as_str()), Value::string(value)))
            })
            .collect()
    }

    fn key_fields(&self) -> String {
        match &self.keys[..] {
            [field] => field.clone(),
            fields => format!("each of {}, as a JSON object", fields.join(", ")),
        }
    }
}

/// The key and entity number of a record; none for one of an entity that is not watched.
fn record_of(facade: &EntityFacade, entity: &str, key: &FieldMap) -> Result<Option<(u64, u32)>, Error> {
    Ok(watch::record_key(facade, entity, key)?.map(|key| (key, facade.watches().number(entity))))
}

/// [`record_of`] by the value of the one key field.
fn key_of(facade: &EntityFacade, entity: &str, id: &str) -> Result<Option<(u64, u32)>, Error> {
    match Entity::of(facade, entity)?.and_then(|known| known.key(id)) {
        Some(key) => record_of(facade, entity, &key),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::{names, sections, steady, Mark};

    fn mark(text: &str) -> Mark {
        Mark {
            sections: sections(text),
            ..Mark::default()
        }
    }

    #[test]
    fn a_page_is_told_by_the_sections_that_differ() {
        let was = "Intro\n\n# One\na\n## Tasks\nx\n# Two\n```\n# no heading\n```\n## Tasks\ny\n";
        let names: Vec<String> = sections(was).into_iter().map(|(heading, _)| heading).collect();
        assert_eq!(names, ["", "One", "Tasks", "Two", "Tasks"]);
        let since = |text: &str| mark(text).sections_since(&mark(was));
        // blank lines are no change, nor is a section put elsewhere
        assert_eq!(since(&was.replace("a\n", "a  \n\n")), (vec![], 0));
        assert_eq!(since(&was.replace("y\n", "z\n")), (vec!["Tasks".to_string()], 0));
        assert_eq!(since(&was.replace("# One\na\n", "")), (vec![], 1));
        let renamed = was.replace("# Two", "# Three");
        assert_eq!(since(&renamed), (vec!["Three".to_string()], 1));
        assert_eq!(sections("no heading"), [(String::new(), "no heading\n".to_string())]);
        assert_eq!(sections(""), [(String::new(), String::new())]);
    }

    #[test]
    fn one_who_takes_a_section_is_told_and_not_one_who_is_done() {
        let of = |taken: &[&str]| Mark {
            taken: taken.iter().map(ToString::to_string).collect(),
            ..Mark::default()
        };
        assert_eq!(of(&["a", "b"]).taken_since(&of(&["a"])), ["b"]);
        assert!(of(&[]).taken_since(&of(&["a"])).is_empty());
    }

    #[test]
    fn a_screen_names_a_record_by_its_whole_id() {
        let text = r#"{"text":"Order 100","total":"100200.50","link":"Detail?id=EX-7&x=1"}"#;
        for id in ["100", "EX-7"] {
            assert!(names(text, id), "{id}");
        }
        for id in ["", "10", "100200", "7", "50", "EX", "101"] {
            assert!(!names(text, id), "{id}");
        }
    }

    #[test]
    fn a_screen_is_the_same_whenever_it_is_drawn() {
        let at = |ago: &str, key: &str| format!(r#"{{"text":"Saved {ago}","operationKey":"{key}","total":"5"}}"#);
        assert_eq!(steady(&at("5 min ago", "a")), steady(&at("just now", "b")));
        assert_ne!(
            steady(&at("just now", "a")),
            steady(&at("just now", "a").replace("\"5\"", "\"6\""))
        );
    }
}
