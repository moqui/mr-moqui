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

//! The bounded Markdown memory of Agent Code (plan 06 §5 and §6). A scope (`root`, `user` or `run`) holds at most
//! [`SCOPE_DOCS_MAX`] live documents. Each document is canonical UTF-8 Markdown with frontmatter (`slug`, `title`,
//! `summary`), at most [`DOC_MAX`] bytes. A save, rename or delete names the revision it read (0 to create), locks the
//! scope index and moves its revision on, so two writes of one revision give one success.
//!
//! The linter runs before a write and blocks credentials with no model call. Reads apply the source ACL rule
//! (plan 06 §7): a denied slug looks absent; a denied id is `restricted`. [`render_index`] renders `MEMORY.md` for one
//! viewer and keeps the longest prefix of whole lines that fits [`INDEX_MAX`] bytes.

use std::collections::BTreeSet;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};
use sha2::Digest as _;

use crate::support::{in_tx, int_of, millis_of, stamp, text_of};

const DOC: &str = "moqui.agent.code.AgentMemoryDoc";
const INDEX: &str = "moqui.agent.code.AgentMemoryIndex";

pub const DOC_MAX: usize = 32 * 1024;
pub const SLUG_MAX: usize = 64;
pub const TITLE_MAX: usize = 80;
pub const SUMMARY_MAX: usize = 160;
pub const SCOPE_DOCS_MAX: usize = 256;
pub const INDEX_MAX: usize = 4096;
/// The fixed heading of `MEMORY.md`.
pub const HEADING: &str = "# Memory\n\n";
const SCOPE_KINDS: [&str; 3] = ["root", "user", "run"];

/// The frontmatter of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Front {
    pub slug: String,
    pub title: String,
    pub summary: String,
}

/// Why a memory write is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryRefusal {
    /// The text is not canonical or the frontmatter is wrong; the reason names the rule.
    Malformed(&'static str),
    TooLarge,
    /// The expected revision is not the current one.
    Conflict {
        revision: i64,
    },
    /// Another live document of the scope has the slug.
    SlugTaken,
    /// The scope holds [`SCOPE_DOCS_MAX`] live documents.
    Full,
    /// The linter found these rules.
    Lint(Vec<&'static str>),
    /// No live document with this id in the scope.
    NotFound,
}

impl MemoryRefusal {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Malformed(_) => "MemoryMalformed",
            Self::TooLarge => "MemoryTooLarge",
            Self::Conflict { .. } => "MemoryConflict",
            Self::SlugTaken => "MemorySlugTaken",
            Self::Full => "MemoryFull",
            Self::Lint(_) => "MemoryLint",
            Self::NotFound => "MemoryNotFound",
        }
    }
}

/// Parse and check a document: LF endings, a final LF, and frontmatter with exactly one `slug`, `title` and `summary`.
///
/// # Errors
///
/// The refusal of the first broken rule.
pub fn parse(text: &str) -> Result<Front, MemoryRefusal> {
    if text.len() > DOC_MAX {
        return Err(MemoryRefusal::TooLarge);
    }
    if text.contains('\r') {
        return Err(MemoryRefusal::Malformed("crlf"));
    }
    if !text.ends_with('\n') {
        return Err(MemoryRefusal::Malformed("final-lf"));
    }
    let Some(rest) = text.strip_prefix("---\n") else {
        return Err(MemoryRefusal::Malformed("frontmatter"));
    };
    let Some(end) = rest
        .find("\n---\n")
        .map(|i| i + 1)
        .or_else(|| rest.starts_with("---\n").then_some(0))
    else {
        return Err(MemoryRefusal::Malformed("frontmatter"));
    };
    let (mut slug, mut title, mut summary) = (None, None, None);
    for line in rest[..end].lines() {
        let Some((key, value)) = line.split_once(':') else {
            return Err(MemoryRefusal::Malformed("frontmatter"));
        };
        let slot = match key.trim() {
            "slug" => &mut slug,
            "title" => &mut title,
            "summary" => &mut summary,
            _ => return Err(MemoryRefusal::Malformed("frontmatter-key")),
        };
        if slot.replace(value.trim().to_string()).is_some() {
            return Err(MemoryRefusal::Malformed("frontmatter-repeat"));
        }
    }
    let (Some(slug), Some(title), Some(summary)) = (slug, title, summary) else {
        return Err(MemoryRefusal::Malformed("frontmatter-missing"));
    };
    let slug_ok = !slug.is_empty()
        && slug.len() <= SLUG_MAX
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !slug_ok {
        return Err(MemoryRefusal::Malformed("slug"));
    }
    if title.is_empty() || title.len() > TITLE_MAX {
        return Err(MemoryRefusal::Malformed("title"));
    }
    if summary.is_empty() || summary.len() > SUMMARY_MAX {
        return Err(MemoryRefusal::Malformed("summary"));
    }
    Ok(Front { slug, title, summary })
}

fn token_after(text: &str, prefix: &str, min: usize, ok: impl Fn(u8) -> bool) -> bool {
    text.match_indices(prefix).any(|(at, _)| {
        text.as_bytes()[at + prefix.len()..]
            .iter()
            .take_while(|b| ok(**b))
            .count()
            >= min
    })
}

/// The linter (plan 06 §6): the rule names that `text` breaks, fenced code included. No model call.
#[must_use]
pub fn lint(text: &str) -> Vec<&'static str> {
    let alnum = |b: u8| b.is_ascii_alphanumeric();
    let mut out = Vec::new();
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        out.push("private-key");
    }
    if token_after(text, "AKIA", 16, |b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
        out.push("aws-access-key");
    }
    if ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"]
        .iter()
        .any(|p| token_after(text, p, 30, |b| alnum(b) || b == b'_'))
    {
        out.push("github-token");
    }
    if ["xoxb-", "xoxp-", "xoxa-", "xoxs-"]
        .iter()
        .any(|p| token_after(text, p, 10, |b| alnum(b) || b == b'-'))
    {
        out.push("slack-token");
    }
    if token_after(text, "sk-", 20, |b| alnum(b) || b == b'-' || b == b'_') {
        out.push("api-key");
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    moqui_lib::codec::hex_encode(&sha2::Sha256::digest(bytes))
}

fn acls_of(row: &EntityValue) -> BTreeSet<String> {
    text_of(row, "sourceAclIds")
        .map(|t| t.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

fn live_docs(facade: &EntityFacade, scope_kind: &str, scope_id: &str) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(DOC)?
        .eq("scopeKind", Value::string(scope_kind))
        .eq("scopeId", Value::string(scope_id))
        .condition(Condition::is_null("deletedDate"))
        .disable_authz()
        .list()?
        .into_values())
}

fn ensure_index(facade: &EntityFacade, scope_kind: &str, scope_id: &str, now: i64) -> Result<(), Error> {
    if facade
        .find(INDEX)?
        .eq("scopeKind", Value::string(scope_kind))
        .eq("scopeId", Value::string(scope_id))
        .disable_authz()
        .one()?
        .is_some()
    {
        return Ok(());
    }
    let tx = facade.transactions_for(INDEX)?;
    let _ = tx.run(TransactionAttribute::ForceNew, None, || {
        let mut row = facade.make_value(INDEX)?;
        row.set("scopeKind", Value::string(scope_kind));
        row.set("scopeId", Value::string(scope_id));
        row.set("revision", Value::I64(0));
        row.set("updatedDate", stamp(now));
        row.create(facade)
    });
    Ok(())
}

/// Lock the scope index (already ensured before the transaction) and move it on.
fn bump_index(facade: &EntityFacade, scope_kind: &str, scope_id: &str, now: i64) -> Result<i64, Error> {
    let mut row = match facade
        .find(INDEX)?
        .eq("scopeKind", Value::string(scope_kind))
        .eq("scopeId", Value::string(scope_id))
        .for_update(true)
        .disable_authz()
        .one()?
    {
        Some(row) => row,
        None => {
            ensure_index(facade, scope_kind, scope_id, now)?;
            facade
                .find(INDEX)?
                .eq("scopeKind", Value::string(scope_kind))
                .eq("scopeId", Value::string(scope_id))
                .for_update(true)
                .disable_authz()
                .one()?
                .ok_or_else(|| Error::new(format!("memory index {scope_kind}/{scope_id} was not created")))?
        }
    };
    let next = int_of(&row, "revision").unwrap_or_default() + 1;
    row.set("revision", Value::I64(next));
    row.set("updatedDate", stamp(now));
    row.update(facade)?;
    Ok(next)
}

/// A committed write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub doc_id: String,
    pub revision: i64,
    pub index_revision: i64,
}

/// One save: create (`doc_id` `None`, `expected` 0) or replace (rename too, when the slug changes).
#[derive(Debug, Clone)]
pub struct Save<'a> {
    pub scope_kind: &'a str,
    pub scope_id: &'a str,
    pub doc_id: Option<&'a str>,
    pub expected: i64,
    pub text: &'a str,
    pub user_id: &'a str,
    pub source_acl_ids: &'a BTreeSet<String>,
}

/// Lint, check and commit a document and the scope index together.
///
/// # Errors
///
/// A database error.
pub fn save(facade: &EntityFacade, req: &Save<'_>, now: i64) -> Result<Result<Saved, MemoryRefusal>, Error> {
    if !SCOPE_KINDS.contains(&req.scope_kind) {
        return Ok(Err(MemoryRefusal::Malformed("scope")));
    }
    let front = match parse(req.text) {
        Ok(front) => front,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let found = lint(req.text);
    if !found.is_empty() {
        return Ok(Err(MemoryRefusal::Lint(found)));
    }
    ensure_index(facade, req.scope_kind, req.scope_id, now)?;
    in_tx(facade, DOC, || {
        let index_revision = bump_index(facade, req.scope_kind, req.scope_id, now)?;
        let live = live_docs(facade, req.scope_kind, req.scope_id)?;
        let taken = live.iter().any(|d| {
            text_of(d, "slug").as_deref() == Some(front.slug.as_str()) && text_of(d, "docId").as_deref() != req.doc_id
        });
        let (mut row, revision, exists) = match req.doc_id {
            None => {
                if req.expected != 0 {
                    return Ok(Err(MemoryRefusal::Conflict { revision: 0 }));
                }
                if live.len() >= SCOPE_DOCS_MAX {
                    return Ok(Err(MemoryRefusal::Full));
                }
                let mut row = facade.make_value(DOC)?;
                row.set_sequenced_id_primary(facade)?;
                row.set("scopeKind", Value::string(req.scope_kind));
                row.set("scopeId", Value::string(req.scope_id));
                row.set("createdByUserId", Value::string(req.user_id));
                (row, 1, false)
            }
            Some(id) => {
                let Some(row) = facade
                    .find(DOC)?
                    .eq("docId", Value::string(id))
                    .for_update(true)
                    .disable_authz()
                    .one()?
                else {
                    return Ok(Err(MemoryRefusal::NotFound));
                };
                let in_scope = text_of(&row, "scopeKind").as_deref() == Some(req.scope_kind)
                    && text_of(&row, "scopeId").as_deref() == Some(req.scope_id)
                    && row.get("deletedDate").is_none_or(Value::is_null);
                if !in_scope {
                    return Ok(Err(MemoryRefusal::NotFound));
                }
                let current = int_of(&row, "revision").unwrap_or_default();
                if current != req.expected {
                    return Ok(Err(MemoryRefusal::Conflict { revision: current }));
                }
                (row, current + 1, true)
            }
        };
        if taken {
            return Ok(Err(MemoryRefusal::SlugTaken));
        }
        row.set("slug", Value::string(&front.slug));
        row.set("title", Value::string(&front.title));
        row.set("summary", Value::string(&front.summary));
        row.set("contentText", Value::string(req.text));
        row.set("contentHash", Value::string(sha256_hex(req.text.as_bytes())));
        row.set("revision", Value::I64(revision));
        row.set("updatedDate", stamp(now));
        let acls = req
            .source_acl_ids
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(",");
        row.set("sourceAclIds", Value::string(acls));
        if exists {
            row.update(facade)?;
        } else {
            row.create(facade)?;
        }
        Ok(Ok(Saved {
            doc_id: text_of(&row, "docId").unwrap_or_default(),
            revision,
            index_revision,
        }))
    })
}

/// Delete a live document at its expected revision.
///
/// # Errors
///
/// A database error.
pub fn delete(
    facade: &EntityFacade,
    scope_kind: &str,
    scope_id: &str,
    doc_id: &str,
    expected: i64,
    now: i64,
) -> Result<Result<i64, MemoryRefusal>, Error> {
    ensure_index(facade, scope_kind, scope_id, now)?;
    in_tx(facade, DOC, || {
        let index_revision = bump_index(facade, scope_kind, scope_id, now)?;
        let Some(mut row) = facade
            .find(DOC)?
            .eq("docId", Value::string(doc_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(MemoryRefusal::NotFound));
        };
        let in_scope = text_of(&row, "scopeKind").as_deref() == Some(scope_kind)
            && text_of(&row, "scopeId").as_deref() == Some(scope_id)
            && row.get("deletedDate").is_none_or(Value::is_null);
        if !in_scope {
            return Ok(Err(MemoryRefusal::NotFound));
        }
        let current = int_of(&row, "revision").unwrap_or_default();
        if current != expected {
            return Ok(Err(MemoryRefusal::Conflict { revision: current }));
        }
        row.set("deletedDate", stamp(now));
        row.set("revision", Value::I64(current + 1));
        row.update(facade)?;
        Ok(Ok(index_revision))
    })
}

fn view(row: &EntityValue) -> Json {
    json!({
        "docId": text_of(row, "docId"),
        "slug": text_of(row, "slug"),
        "title": text_of(row, "title"),
        "summary": text_of(row, "summary"),
        "revision": int_of(row, "revision"),
        "content": text_of(row, "contentText"),
    })
}

/// A live document by slug, among the documents `viewer` can read. A denied slug gives `None`, as an absent one does.
///
/// # Errors
///
/// A database error.
pub fn read_slug(
    facade: &EntityFacade,
    scope_kind: &str,
    scope_id: &str,
    slug: &str,
    viewer: &BTreeSet<String>,
) -> Result<Option<Json>, Error> {
    Ok(live_docs(facade, scope_kind, scope_id)?
        .iter()
        .find(|d| text_of(d, "slug").as_deref() == Some(slug) && acls_of(d).is_subset(viewer))
        .map(view))
}

/// A live document by id in the scope; `{"docId", "restricted": true}` when `viewer` lacks an ACL.
///
/// # Errors
///
/// A database error.
pub fn read_id(
    facade: &EntityFacade,
    scope_kind: &str,
    scope_id: &str,
    doc_id: &str,
    viewer: &BTreeSet<String>,
) -> Result<Option<Json>, Error> {
    Ok(live_docs(facade, scope_kind, scope_id)?
        .iter()
        .find(|d| text_of(d, "docId").as_deref() == Some(doc_id))
        .map(|d| {
            if acls_of(d).is_subset(viewer) {
                view(d)
            } else {
                json!({"docId": doc_id, "restricted": true})
            }
        }))
}

/// Render `MEMORY.md` for `viewer` within `budget` bytes (at most [`INDEX_MAX`]): the heading, a `- [[slug]] —
/// summary` line per readable document (newest update first, then slug), then `- restricted <docId>` per denied
/// document (by id). When the lines do not fit, keep the longest prefix of whole lines and end with an omission count.
///
/// # Errors
///
/// A database error.
pub fn render_index(
    facade: &EntityFacade,
    scope_kind: &str,
    scope_id: &str,
    viewer: &BTreeSet<String>,
    budget: usize,
) -> Result<String, Error> {
    let budget = budget.min(INDEX_MAX);
    let docs = live_docs(facade, scope_kind, scope_id)?;
    let (mut readable, mut denied): (Vec<&EntityValue>, Vec<&EntityValue>) =
        docs.iter().partition(|d| acls_of(d).is_subset(viewer));
    readable.sort_by(|a, b| {
        millis_of(b, "updatedDate")
            .cmp(&millis_of(a, "updatedDate"))
            .then_with(|| text_of(a, "slug").cmp(&text_of(b, "slug")))
    });
    denied.sort_by_key(|d| text_of(d, "docId"));
    let lines: Vec<String> = readable
        .iter()
        .map(|d| {
            format!(
                "- [[{}]] — {}\n",
                text_of(d, "slug").unwrap_or_default(),
                text_of(d, "summary").unwrap_or_default()
            )
        })
        .chain(
            denied
                .iter()
                .map(|d| format!("- restricted {}\n", text_of(d, "docId").unwrap_or_default())),
        )
        .collect();
    Ok(fit_index(&lines, budget))
}

fn omitted(count: usize) -> String {
    format!("- {count} more not shown; list the scope to see them.\n")
}

/// The heading and the longest prefix of whole `lines` that fits `budget` bytes with the omission line.
#[must_use]
pub fn fit_index(lines: &[String], budget: usize) -> String {
    let all: usize = HEADING.len() + lines.iter().map(String::len).sum::<usize>();
    if all <= budget {
        return format!("{HEADING}{}", lines.concat());
    }
    let mut keep = lines.len();
    loop {
        let used =
            HEADING.len() + lines[..keep].iter().map(String::len).sum::<usize>() + omitted(lines.len() - keep).len();
        if used <= budget || keep == 0 {
            break;
        }
        keep -= 1;
    }
    let mut out = format!("{HEADING}{}{}", lines[..keep].concat(), omitted(lines.len() - keep));
    if out.len() > budget {
        // a budget smaller than the heading and the count: whole lines only, so the heading alone or nothing
        out = if HEADING.len() <= budget {
            HEADING.to_string()
        } else {
            String::new()
        };
    }
    out
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
