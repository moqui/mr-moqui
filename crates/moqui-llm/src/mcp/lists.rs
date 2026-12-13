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

//! The lists the MCP server builds for a caller (its tools, prompts and resources), each kept for the conf's
//! `tools-ttl-ms`, what the caller may cache it for too, so a list and a call or a read do not build it again; and
//! the cursor a long list is paged by.
//!
//! The lists are factory extensions, one map for each kind of item, never a process static keyed by the factory's
//! address: a factory made after another was dropped may have its address, and would get its lists.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use moqui_core::context::ExecutionContextFactory;

use super::server::McpError;

/// A list and when it was built.
type Built<T> = (Instant, Arc<[T]>);

/// The lists of one kind of item, by the caller's key.
struct Lists<T>(Mutex<HashMap<String, Built<T>>>);

impl<T> Default for Lists<T> {
    fn default() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}

/// The most lists of one kind kept; past it the lapsed ones are dropped, then all.
const LISTS_MAX: usize = 1024;

/// The list `key` names (the caller and what changes its list), from the factory's cache while it is younger than
/// `ttl`, else built by `build` and kept. A `ttl` of zero keeps nothing.
pub(crate) fn cached<T: Send + Sync + 'static>(
    factory: &ExecutionContextFactory,
    key: &str,
    ttl: Duration,
    build: impl FnOnce() -> Vec<T>,
) -> Arc<[T]> {
    let cache = factory.extension(|_| Lists::<T>::default());
    let now = Instant::now();
    if let Some((built, list)) = moqui_lib::sync::lock(&cache.0).get(key) {
        if now.duration_since(*built) < ttl {
            return Arc::clone(list);
        }
    }
    let list: Arc<[T]> = Arc::from(build());
    if !ttl.is_zero() {
        let mut lists = moqui_lib::sync::lock(&cache.0);
        if lists.len() >= LISTS_MAX {
            lists.retain(|_, (built, _)| now.duration_since(*built) < ttl);
            if lists.len() >= LISTS_MAX {
                lists.clear();
            }
        }
        lists.insert(key.to_string(), (now, Arc::clone(&list)));
    }
    list
}

/// The items on one page: where it starts by the request's `cursor` (an offset this server made, base64), and the
/// cursor of the next page when there is one.
///
/// # Errors
///
/// A cursor this server did not make.
pub(crate) fn page<'a, T>(
    items: &'a [T],
    params: &serde_json::Value,
    size: usize,
) -> Result<(&'a [T], Option<String>), McpError> {
    let start = match params.get("cursor") {
        None | Some(serde_json::Value::Null) => 0,
        Some(serde_json::Value::String(text)) if text.is_empty() => 0,
        Some(serde_json::Value::String(text)) => base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(text)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| text.strip_prefix("at:").and_then(|at| at.parse::<usize>().ok()))
            .filter(|at| *at <= items.len())
            .ok_or_else(|| McpError::invalid_params("the cursor is not one this server made"))?,
        Some(_) => return Err(McpError::invalid_params("the cursor is not one this server made")),
    };
    let end = start.saturating_add(size.max(1)).min(items.len());
    let next =
        (end < items.len()).then(|| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("at:{end}")));
    Ok((&items[start..end], next))
}
