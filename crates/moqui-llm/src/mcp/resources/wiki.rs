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

//! Wiki pages as resources: `moqui://wiki/{spaceId}/{+pagePath}{?version}`, a page's own text (an md page's Markdown,
//! an html page's HTML, any other type as text) as `WikiServices.render#WikiPage` gives it to the caller, which checks
//! that they may view it (the space's and the page's `restrictView`); an older version by `version`. Listed: the 50
//! pages last changed (`WikiPageHistory.changeDateTime`) that the caller may view (`get#WikiPageAccess`).

use std::collections::{BTreeMap, HashSet};

use moqui_lib::object::Value;

use super::{encode, encode_path, role_permits, Content, Listed, MoquiUri, Read};
use crate::mcp::tools::Ctx;
use crate::{millis_of, text_of};
use moqui_core::service::call::{sync_checked, CallOptions};

const RENDER: &str = "org.moqui.resource.WikiServices.render#WikiPage";
const ACCESS: &str = "org.moqui.resource.WikiServices.get#WikiPageAccess";
/// The most pages listed.
const LISTED: usize = 50;
/// The most recent changes looked at to find them.
const LOOKED_AT: usize = 400;

fn call(name: &str, parameters: &[(&str, Value)]) -> Option<BTreeMap<String, Value>> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    match sync_checked(name, &parameters, &CallOptions::default()) {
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

fn may_view(wiki_page_id: &str) -> bool {
    call(ACCESS, &[("wikiPageId", Value::string(wiki_page_id))])
        .and_then(|out| out.get("canView").map(truthy))
        .unwrap_or(false)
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
            .limit(LOOKED_AT as i64)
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
        let (Some(space), path) = (
            text_of(&page, "wikiSpaceId"),
            text_of(&page, "pagePath").unwrap_or_default(),
        ) else {
            continue;
        };
        if !may_view(&page_id) {
            continue;
        }
        let name = path
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(&space)
            .to_string();
        let mut uri = format!("moqui://wiki/{}", encode(&space));
        if !path.is_empty() {
            uri.push('/');
            uri.push_str(&encode_path(&path));
        }
        out.push(Listed {
            uri,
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

pub(super) fn read(ctx: &Ctx<'_>, uri: &MoquiUri) -> Option<Read> {
    let (space, path) = uri.segments.split_first()?;
    if !role_permits(ctx, RENDER) {
        return None;
    }
    let path = path.join("/");
    let mut parameters = vec![
        ("wikiSpaceId", Value::string(space)),
        ("pagePath", Value::string(&path)),
    ];
    if let Some(version) = uri.param("version") {
        parameters.push(("versionName", Value::string(version)));
    }
    let out = call(RENDER, &parameters)?;
    if !out.get("exists").is_some_and(truthy) {
        return None;
    }
    let text = out.get("pageText").map(moqui_lib::object::to_plain_string)?;
    let mime_type = match out.get("wikiType").map(moqui_lib::object::to_plain_string).as_deref() {
        Some("md") => "text/markdown",
        Some("html") => "text/html",
        _ => "text/plain",
    };
    Some(Read {
        content: Content::Text {
            mime_type: mime_type.to_string(),
            text,
        },
        last_modified: None,
    })
}
