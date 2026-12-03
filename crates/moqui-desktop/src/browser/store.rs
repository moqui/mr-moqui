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

//! What the web tabs keep on this computer (plans/Autofill-Tools.md §3.1, D8): the settings, and each profile's
//! history and bookmarks, as JSON files under the app's config folder (`browser/`). Nothing of it goes to a server.
//! A private tab keeps nothing.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// The most history entries a profile keeps; the oldest go.
pub(crate) const HISTORY_MAX: usize = 1000;
/// The longest URL or title kept, in characters.
const TEXT_MAX: usize = 2048;

/// The browser's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    /// Links from the app's pages to the web open in a tab (else in the system browser).
    pub(crate) links_in_tabs: bool,
    /// The user turned web tabs off (Release-Checks D3: an app behind a security release warns, and this is the
    /// user's choice, off by default).
    pub(crate) tabs_off: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            links_in_tabs: true,
            tabs_off: false,
        }
    }
}

impl Settings {
    pub(crate) fn to_json(&self) -> Value {
        json!({ "linksInTabs": self.links_in_tabs, "tabsOff": self.tabs_off })
    }

    fn from_json(value: &Value) -> Settings {
        let default = Settings::default();
        Settings {
            links_in_tabs: value["linksInTabs"].as_bool().unwrap_or(default.links_in_tabs),
            tabs_off: value["tabsOff"].as_bool().unwrap_or(default.tabs_off),
        }
    }
}

/// The browser's folder under the app's config folder.
pub(crate) fn root(config: &Path) -> PathBuf {
    config.join("browser")
}

fn read(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

fn write(path: &Path, value: &Value) {
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, value.to_string()));
    if let Err(err) = written {
        tracing::warn!("{}: not written: {err}", path.display());
    }
}

pub(crate) fn settings(root: &Path) -> Settings {
    Settings::from_json(&read(&root.join("settings.json")))
}

pub(crate) fn save_settings(root: &Path, settings: &Settings) {
    write(&root.join("settings.json"), &settings.to_json());
}

fn clip(text: &str) -> String {
    text.chars().take(TEXT_MAX).collect()
}

fn list(root: &Path, profile: &str, name: &str) -> Vec<Value> {
    match read(&root.join(profile).join(name)) {
        Value::Array(entries) => entries,
        _ => Vec::new(),
    }
}

/// A visit to `url` with its `title` at `at` (ms): the newest first, a visit to the URL of the last one replaces it.
pub(crate) fn visited(entries: &mut Vec<Value>, url: &str, title: &str, at: u64) {
    if entries.first().is_some_and(|last| last["url"] == json!(url)) {
        entries.remove(0);
    }
    entries.insert(0, json!({ "url": clip(url), "title": clip(title), "at": at }));
    entries.truncate(HISTORY_MAX);
}

pub(crate) fn record_visit(root: &Path, profile: &str, url: &str, title: &str, at: u64) {
    let mut entries = list(root, profile, "history.json");
    visited(&mut entries, url, title, at);
    write(&root.join(profile).join("history.json"), &Value::Array(entries));
}

/// The entries of a profile's history whose URL or title holds `query` (case ignored), newest first, at most `limit`.
pub(crate) fn history(root: &Path, profile: &str, query: &str, limit: usize) -> Vec<Value> {
    let query = query.to_lowercase();
    list(root, profile, "history.json")
        .into_iter()
        .filter(|entry| {
            query.is_empty()
                || ["url", "title"].iter().any(|key| {
                    entry[key]
                        .as_str()
                        .is_some_and(|text| text.to_lowercase().contains(&query))
                })
        })
        .take(limit)
        .collect()
}

pub(crate) fn clear_history(root: &Path, profile: &str) {
    write(&root.join(profile).join("history.json"), &json!([]));
}

pub(crate) fn bookmarks(root: &Path, profile: &str) -> Vec<Value> {
    list(root, profile, "bookmarks.json")
}

/// Add `url` to the bookmarks, or take it out when it is there; answers whether it is one now.
pub(crate) fn toggled(entries: &mut Vec<Value>, url: &str, title: &str) -> bool {
    let before = entries.len();
    entries.retain(|entry| entry["url"] != json!(url));
    if entries.len() != before {
        return false;
    }
    entries.push(json!({ "url": clip(url), "title": clip(title) }));
    true
}

pub(crate) fn toggle_bookmark(root: &Path, profile: &str, url: &str, title: &str) -> bool {
    let mut entries = bookmarks(root, profile);
    let now = toggled(&mut entries, url, title);
    write(&root.join(profile).join("bookmarks.json"), &Value::Array(entries));
    now
}
