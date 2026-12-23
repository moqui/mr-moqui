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

//! Wiki pages as resources: `moqui://wiki/{spaceId}/{+pagePath}{?version}` (a space's root page `moqui://wiki/{spaceId}`),
//! a page's own text (an md page's Markdown, an html page's HTML, any other type as text) as `WikiServices.render#WikiPage`
//! gives it with `textOnly` (nothing rendered, no script page run) to the caller, which checks that they may view it
//! (the space's and the page's `restrictView`); an older version by `version`.
//!
//! A space that is a chat room's (its boards) follows the rule of an agent's chat reads: no encrypted room, no room with
//! members from outside the organization, and for a remote member only its open turns' rooms
//! (`ChatServices.find#AgentHiddenRooms`, by the agent origin the read runs under). A remote member reads no other
//! space: it is an outside agent's user, not a person of the organization.
//!
//! Listed: the 50 pages last changed (`WikiPageHistory.changeDateTime`) that the caller may view, a space's access asked
//! once (`get#WikiPageAccess`) and a page's own only when it restricts its view.

use std::collections::{BTreeMap, HashMap, HashSet};

use moqui_lib::object::Value;

use super::{encode, encode_path, role_permits, Content, Listed, MoquiUri, Read};
use crate::mcp::tools::Ctx;
use crate::{millis_of, text_of};
use moqui_core::service::call::{sync_checked, CallOptions};

const RENDER: &str = "org.moqui.resource.WikiServices.render#WikiPage";
const ACCESS: &str = "org.moqui.resource.WikiServices.get#WikiPageAccess";
const PAGE_ID: &str = "org.moqui.resource.WikiServices.get#WikiPageId";
const HIDDEN: &str = "org.moqui.chat.ChatServices.find#AgentHiddenRooms";
/// The most pages listed.
const LISTED: usize = 50;
/// The most recent changes looked at to find them.
const LOOKED_AT: i64 = 400;

/// `name` called as the caller; with `internal`, with authorization off, for a service that answers for the current user
/// alone (`get#WikiPageAccess` with no `userId`, `find#AgentHiddenRooms`), or whose answer is only checked here
/// (`get#WikiPageId`), and so is not granted to MCP users.
fn call(name: &str, parameters: &[(&str, Value)], internal: bool) -> Option<BTreeMap<String, Value>> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let options = CallOptions {
        disable_authz: internal,
        ..CallOptions::default()
    };
    match sync_checked(name, &parameters, &options) {
        Ok(out) => Some(out),
        Err(error) => {
            tracing::debug!("{name} refused or failed for an MCP resource: {error}");
            None
        }
    }
}

/// A service's yes: `true`, `Y` or `"true"`.
fn truthy(value: &Value) -> bool {
    matches!(value, Value::Bool(true)) || matches!(moqui_lib::object::to_plain_string(value).as_str(), "true" | "Y")
}

/// What the caller may see of a space: whether it views it, and whether it is an agent's to read (a room's space the
/// chat rule hides, or any space for a remote member but its turns' rooms).
struct Spaces<'a, 'c> {
    ctx: &'a Ctx<'c>,
    remote_member: bool,
    known: HashMap<String, bool>,
}

impl<'a, 'c> Spaces<'a, 'c> {
    fn new(ctx: &'a Ctx<'c>) -> Self {
        let remote_member = super::remote_member(ctx);
        Self {
            ctx,
            remote_member,
            known: HashMap::new(),
        }
    }

    /// Whether the space is the caller's to read here (its access and the agent rule), asked once.
    fn readable(&mut self, space: &str) -> bool {
        if let Some(known) = self.known.get(space) {
            return *known;
        }
        let readable = self.agent_may_read(space)
            && call(ACCESS, &[("wikiSpaceId", Value::string(space))], true)
                .and_then(|out| out.get("canView").map(truthy))
                .unwrap_or(false);
        self.known.insert(space.to_string(), readable);
        readable
    }

    fn agent_may_read(&self, space: &str) -> bool {
        let room = crate::run::quietly(|| {
            self.ctx
                .facade
                .find("moqui.chat.ChatRoom")?
                .eq("wikiSpaceId", Value::string(space))
                .select_field("chatRoomId")
                .disable_authz()
                .one()
        });
        let room = match room {
            Ok(room) => room.and_then(|room| text_of(&room, "chatRoomId")),
            Err(error) => {
                tracing::error!("whether wiki space {space} is a room's could not be read: {error}");
                return false;
            }
        };
        let Some(room) = room else {
            // a space of no room: a person's, never a remote member's
            return !self.remote_member;
        };
        call(
            HIDDEN,
            &[
                ("chatRoomIdList", Value::List(vec![Value::string(&room)])),
                ("forRead", Value::Bool(true)),
            ],
            true,
        )
        .is_some_and(|out| match out.get("hiddenRoomIdList") {
            Some(Value::List(hidden)) => hidden.is_empty(),
            _ => true,
        })
    }
}

/// [`Spaces::agent_may_read`] for one space.
#[cfg(test)]
pub(super) fn agent_may_read_space(ctx: &Ctx<'_>, space: &str) -> bool {
    Spaces::new(ctx).agent_may_read(space)
}

/// The URI of a page.
fn uri_of(space: &str, path: &str) -> String {
    let mut uri = format!("moqui://wiki/{}", encode(space));
    if !path.is_empty() {
        uri.push('/');
        uri.push_str(&encode_path(path));
    }
    uri
}

pub(super) fn listed(ctx: &Ctx<'_>) -> Vec<Listed> {
    if !role_permits(ctx, RENDER) {
        return Vec::new();
    }
    let recent = crate::run::quietly(|| {
        ctx.facade
            .find("moqui.resource.wiki.WikiPageHistory")?
            .select_field("wikiPageId")
            .select_field("changeDateTime")
            .order_by("changeDateTime", true)
            .limit(LOOKED_AT)
            .disable_authz()
            .list()
    });
    let recent = match recent {
        Ok(rows) => rows,
        Err(error) => {
            tracing::error!("the wiki's recent changes could not be read for MCP resources: {error}");
            return Vec::new();
        }
    };
    let mut spaces = Spaces::new(ctx);
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for change in recent.values() {
        if out.len() >= LISTED {
            break;
        }
        let Some(page_id) = text_of(change, "wikiPageId") else {
            continue;
        };
        if !seen.insert(page_id.clone()) {
            continue;
        }
        let page = crate::run::quietly(|| {
            ctx.facade
                .find("moqui.resource.wiki.WikiPage")?
                .eq("wikiPageId", Value::string(&page_id))
                .disable_authz()
                .one()
        });
        let Ok(Some(page)) = page else {
            continue;
        };
        let Some(space) = text_of(&page, "wikiSpaceId") else {
            continue;
        };
        let path = text_of(&page, "pagePath").unwrap_or_default();
        if !spaces.readable(&space) {
            continue;
        }
        // a page that restricts its own view is asked about itself
        if text_of(&page, "restrictView").as_deref() == Some("Y")
            && !call(ACCESS, &[("wikiPageId", Value::string(&page_id))], true)
                .and_then(|out| out.get("canView").map(truthy))
                .unwrap_or(false)
        {
            continue;
        }
        let name = path
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(&space)
            .to_string();
        out.push(Listed {
            uri: uri_of(&space, &path),
            name,
            title: if path.is_empty() {
                space.clone()
            } else {
                format!("{space}: {path}")
            },
            description: format!("Wiki page {path} in the space {space}"),
            mime_type: "text/markdown".to_string(),
            last_modified: change
                .get("changeDateTime")
                .and_then(millis_of)
                .map(crate::a2a::types::rfc3339),
        });
    }
    out
}

/// The space and path of the page an address names: its own, for one that moved and left an alias at the address; the
/// address itself for a page with no record. None when it cannot be told.
fn address_now(ctx: &Ctx<'_>, space: &str, path: &str) -> Option<(String, String)> {
    let found = call(
        PAGE_ID,
        &[("wikiSpaceId", Value::string(space)), ("pagePath", Value::string(path))],
        true,
    )?;
    let page_id = found
        .get("wikiPageId")
        .map(moqui_lib::object::to_plain_string)
        .filter(|id| !id.is_empty());
    let Some(page_id) = page_id else {
        return Some((space.to_string(), path.to_string()));
    };
    let page = crate::run::quietly(|| {
        ctx.facade
            .find("moqui.resource.wiki.WikiPage")?
            .eq("wikiPageId", Value::string(&page_id))
            .disable_authz()
            .one()
    });
    match page {
        Ok(Some(page)) => Some((
            text_of(&page, "wikiSpaceId")?,
            text_of(&page, "pagePath").unwrap_or_default(),
        )),
        Ok(None) => None,
        Err(error) => {
            tracing::error!("wiki page {page_id} could not be read for an MCP resource: {error}");
            None
        }
    }
}

pub(super) fn read(ctx: &Ctx<'_>, uri: &MoquiUri) -> Option<Read> {
    let (space, path) = uri.segments.split_first()?;
    let spaces = Spaces::new(ctx);
    if !role_permits(ctx, RENDER) || !spaces.agent_may_read(space) {
        return None;
    }
    let path = path.join("/");
    // a moved page is read by its old address too: the rule is asked of the space it is in now
    let (space, path) = address_now(ctx, space, &path)?;
    if !spaces.agent_may_read(&space) {
        return None;
    }
    let mut parameters = vec![
        ("wikiSpaceId", Value::string(&space)),
        ("pagePath", Value::string(&path)),
        ("textOnly", Value::Bool(true)),
    ];
    if let Some(version) = uri.param("version") {
        parameters.push(("versionName", Value::string(version)));
    }
    let out = call(RENDER, &parameters, false)?;
    if !out.get("exists").is_some_and(truthy) {
        return None;
    }
    let text = out.get("pageText").map(moqui_lib::object::to_plain_string)?;
    let mime_type = match out.get("wikiType").map(moqui_lib::object::to_plain_string).as_deref() {
        Some("md" | "markdown") => "text/markdown",
        Some("html") => "text/html",
        _ => "text/plain",
    };
    Some(Read {
        content: Content::Text {
            mime_type: mime_type.to_string(),
            text,
        },
        last_modified: last_changed(ctx, &space, &path),
    })
}

/// When the page last changed, by its history.
fn last_changed(ctx: &Ctx<'_>, space: &str, path: &str) -> Option<String> {
    let page = crate::run::quietly(|| {
        ctx.facade
            .find("moqui.resource.wiki.WikiPage")?
            .eq("wikiSpaceId", Value::string(space))
            .eq("pagePath", Value::string(path))
            .disable_authz()
            .one()
    })
    .ok()
    .flatten()?;
    let page_id = text_of(&page, "wikiPageId")?;
    let latest = crate::run::quietly(|| {
        ctx.facade
            .find("moqui.resource.wiki.WikiPageHistory")?
            .eq("wikiPageId", Value::string(&page_id))
            .order_by("changeDateTime", true)
            .limit(1)
            .disable_authz()
            .list()
    })
    .ok()?;
    latest
        .values()
        .first()
        .and_then(|row| row.get("changeDateTime"))
        .and_then(millis_of)
        .map(crate::a2a::types::rfc3339)
}
