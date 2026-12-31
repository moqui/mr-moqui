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

//! What the tabs keep on this computer (plans/archive/Autofill-Tools.md §3.1, D8): the settings (the app's keys among
//! them), and each profile's history, bookmarks and the answers to sites' permission requests, as JSON files under
//! the app's config folder (`browser/`). Nothing of it goes to a server. A private tab keeps nothing.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// The most history entries a profile keeps; the oldest go.
pub(crate) const HISTORY_MAX: usize = 1000;
/// The longest URL or title kept, in characters.
const TEXT_MAX: usize = 2048;

/// The browser's settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Settings {
    /// Websites open in tabs of the app: the user's choice, off by default, apart from the tabs of the app's own pages,
    /// which are always there. The app's Chromium can fall behind its security releases (Release-Checks D3), so the
    /// public internet goes to the user's own browser unless they choose.
    pub(crate) websites: bool,
    /// With [`websites`](Self::websites), the links of the app's pages to websites open in a tab as well, else in the
    /// system browser.
    pub(crate) links_in_tabs: bool,
    /// The app's global keys, as the user chose them (open point 8).
    pub(crate) keys: Keys,
}

/// The app's global keys (`tools::keys`), as accelerators (`CmdOrCtrl+Alt+Shift+V`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Keys {
    pub(crate) quick_access: String,
    pub(crate) call: String,
    pub(crate) fill: String,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            quick_access: crate::tools::keys::QUICK_ACCESS.to_string(),
            call: crate::tools::keys::CALL.to_string(),
            fill: crate::tools::keys::FILL.to_string(),
        }
    }
}

impl Keys {
    pub(crate) fn to_json(&self) -> Value {
        json!({ "quickAccess": self.quick_access, "call": self.call, "fill": self.fill })
    }

    /// The keys of `value`; a key that is not a valid choice keeps its default.
    pub(crate) fn from_json(value: &Value) -> Keys {
        let default = Keys::default();
        let key = |name: &str, default: String| {
            value[name]
                .as_str()
                .filter(|key| crate::tools::keys::valid(key).is_ok())
                .map_or(default, str::to_string)
        };
        Keys {
            quick_access: key("quickAccess", default.quick_access),
            call: key("call", default.call),
            fill: key("fill", default.fill),
        }
    }
}

impl Settings {
    pub(crate) fn to_json(&self) -> Value {
        json!({ "websites": self.websites, "linksInTabs": self.links_in_tabs, "keys": self.keys.to_json() })
    }

    pub(crate) fn from_json(value: &Value) -> Settings {
        let default = Settings::default();
        Settings {
            links_in_tabs: value["linksInTabs"].as_bool().unwrap_or(default.links_in_tabs),
            websites: value["websites"].as_bool().unwrap_or(default.websites),
            keys: Keys::from_json(&value["keys"]),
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

/// Settings kept before websites were a choice of their own (`tabsOff`, a website tab for whoever opened one) get theirs,
/// once, as the app starts: on for a person who used website tabs (a link or a page of theirs opened in one, by the
/// settings, a history or a bookmark) and had not turned them off.
pub(crate) fn migrate(root: &Path) {
    let kept = read(&root.join("settings.json"));
    if kept["websites"].is_boolean() {
        return;
    }
    let used = kept["linksInTabs"] == json!(true) || browsed(root);
    let settings = Settings {
        websites: used && kept["tabsOff"] != json!(true),
        ..Settings::from_json(&kept)
    };
    // a new user has nothing to keep yet
    if used || !kept.is_null() {
        save_settings(root, &settings);
    }
}

/// Whether a profile has a history or a bookmark.
fn browsed(root: &Path) -> bool {
    let profiles = std::fs::read_dir(root).into_iter().flatten().flatten();
    profiles
        .filter_map(|entry| entry.file_name().into_string().ok())
        .any(|profile| {
            ["history.json", "bookmarks.json"]
                .iter()
                .any(|name| !list(root, &profile, name).is_empty())
        })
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

/// A page a tab showed, on its way to its profile's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Visit {
    /// The tab's label.
    pub(crate) tab: String,
    pub(crate) profile: String,
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) at: u64,
}

/// Note `visit` among those waiting for the file: the tab's last one again, at the same address, takes its title. At
/// most [`HISTORY_MAX`] wait, as many as a profile keeps.
pub(crate) fn note_visit(waiting: &mut Vec<Visit>, visit: Visit) {
    if let Some(last) = waiting.iter_mut().rev().find(|last| last.tab == visit.tab) {
        if last.url == visit.url {
            *last = visit;
            return;
        }
    }
    if waiting.len() >= HISTORY_MAX {
        waiting.remove(0);
    }
    waiting.push(visit);
}

/// Write `visits` to their profiles' histories, each file once.
pub(crate) fn record_visits(root: &Path, mut visits: Vec<Visit>) {
    while let Some(profile) = visits.first().map(|visit| visit.profile.clone()) {
        let (of_profile, others): (Vec<Visit>, Vec<Visit>) =
            visits.into_iter().partition(|visit| visit.profile == profile);
        visits = others;
        let mut entries = list(root, &profile, "history.json");
        for visit in &of_profile {
            visited(&mut entries, &visit.url, &visit.title, visit.at);
        }
        write_history(root, &profile, entries);
    }
}

fn write_history(root: &Path, profile: &str, entries: Vec<Value>) {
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

/// A site's remembered answer to a permission request: `allow` or `block`; `reset` is a forgotten answer whose grant or
/// block Chromium still holds in the profile, taken back when a tab of the profile next opens.
pub(crate) const ALLOW: &str = "allow";
pub(crate) const BLOCK: &str = "block";
pub(crate) const RESET: &str = "reset";
/// The most answers a profile keeps.
pub(crate) const PERMISSIONS_MAX: usize = 500;

/// A profile's answers to the sites' permission requests: `[{origin, kind, answer, at}]`.
pub(crate) fn permissions(root: &Path, profile: &str) -> Vec<Value> {
    list(root, profile, "permissions.json")
}

pub(crate) fn save_permissions(root: &Path, profile: &str, entries: &[Value]) {
    write(
        &root.join(profile).join("permissions.json"),
        &Value::Array(entries.to_vec()),
    );
}

/// The answer kept for `origin` and `kind` (`allow` or `block`), if any.
pub(crate) fn remembered<'a>(entries: &'a [Value], origin: &str, kind: &str) -> Option<&'a str> {
    entries
        .iter()
        .find(|entry| entry["origin"] == json!(origin) && entry["kind"] == json!(kind))
        .and_then(|entry| entry["answer"].as_str())
        .filter(|answer| *answer == ALLOW || *answer == BLOCK)
}

/// `answer` kept for `origin` and `kind`, in place of any before; the newest first, at most [`PERMISSIONS_MAX`].
pub(crate) fn remember(entries: &mut Vec<Value>, origin: &str, kind: &str, answer: &str, at: u64) {
    entries.retain(|entry| !(entry["origin"] == json!(origin) && entry["kind"] == json!(kind)));
    entries.insert(
        0,
        json!({ "origin": clip(origin), "kind": kind, "answer": answer, "at": at }),
    );
    entries.truncate(PERMISSIONS_MAX);
}

/// The answer for `origin` and `kind` forgotten: it becomes a reset, as Chromium holds the grant or the block it
/// stored until the app takes it back.
pub(crate) fn forget(entries: &mut [Value], origin: &str, kind: &str) {
    for entry in entries.iter_mut() {
        if entry["origin"] == json!(origin) && entry["kind"] == json!(kind) {
            entry["answer"] = json!(RESET);
        }
    }
}

/// The resets waiting (`(origin, kind)`), taken out of `entries`.
pub(crate) fn take_resets(entries: &mut Vec<Value>) -> Vec<(String, String)> {
    let resets = entries
        .iter()
        .filter(|entry| entry["answer"] == json!(RESET))
        .map(|entry| {
            (
                entry["origin"].as_str().unwrap_or("").to_string(),
                entry["kind"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    entries.retain(|entry| entry["answer"] != json!(RESET));
    resets
}
