//! Private paths (docs/tools/Monitoring.md, Private paths): `<telemetry><private-path path="/apps/village"/>` names a
//! part of the site where nobody's browser reports anything. The page keeps to it by itself (js/WebrootRum.js, which has
//! the same rule), and as a page's word is not enough the server drops each record, client event and replay chunk of a
//! browser that names one of them. What the server writes of the requests it answers, its traces, is not held to them.

use std::sync::Arc;

use moqui_lib::node::MNode;
use moqui_lib::object::Value;

use crate::context::ExecutionContextFactory;

/// One private path.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PrivatePath {
    /// Its segments, the first `apps` for a path under any of the render mounts.
    segments: Vec<String>,
    /// The segments joined, to find in a text.
    joined: String,
}

/// The private paths of a conf; the default is none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrivatePaths {
    paths: Vec<PrivatePath>,
}

/// Whether a path's first segment is where the apps are served in some render mode: `apps`, `qapps` and the like.
fn is_apps_mount(segment: &str) -> bool {
    segment
        .strip_suffix("apps")
        .is_some_and(|mode| mode.is_empty() || (mode.len() == 1 && mode.as_bytes()[0].is_ascii_lowercase()))
}

/// The path of a path or an address, without its query and fragment.
fn path_of(url: &str) -> &str {
    let after_scheme = match url.split_once("://") {
        Some((scheme, rest)) if !scheme.contains(['/', '?', '#']) => Some(rest),
        _ => url.strip_prefix("//"),
    };
    let path = match after_scheme {
        Some(rest) => rest.find('/').map_or("", |at| &rest[at..]),
        None => url,
    };
    path.split(['?', '#']).next().unwrap_or("")
}

fn segments_of(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').filter(|segment| !segment.is_empty() && *segment != ".")
}

impl PrivatePath {
    fn parse(path: &str) -> Option<Self> {
        let mut segments: Vec<String> = segments_of(path_of(path.trim())).map(str::to_string).collect();
        let first = segments.first_mut()?;
        if is_apps_mount(first) {
            *first = "apps".to_string();
        }
        let joined = segments.join("/");
        Some(Self { segments, joined })
    }

    fn is_in_apps(&self) -> bool {
        self.segments.first().is_some_and(|first| first == "apps")
    }

    /// Whether a path of these segments is this one or below it. The last may have a render extension (`village.qvt`).
    fn holds(&self, segments: &[&str]) -> bool {
        let last = self.segments.len().saturating_sub(1);
        segments.len() > last
            && self
                .segments
                .iter()
                .zip(segments)
                .enumerate()
                .all(|(at, (name, segment))| {
                    name.as_str() == *segment
                        || (at == 0 && name == "apps" && is_apps_mount(segment))
                        || (at == last
                            && segment
                                .strip_prefix(name.as_str())
                                .is_some_and(|rest| rest.starts_with(['.', ';'])))
                })
    }

    /// Whether the path stands somewhere in `text`, by whole segments: in an address of a stack or behind `/menuData`.
    fn stands_in(&self, text: &str) -> bool {
        text.match_indices(self.joined.as_str()).any(|(at, found)| {
            let before = &text[..at];
            let is_start = before.ends_with('/')
                || (self.is_in_apps()
                    && before
                        .strip_suffix(|letter: char| letter.is_ascii_lowercase())
                        .is_some_and(|before| before.ends_with('/')));
            let goes_on = text[at + found.len()..]
                .starts_with(|next: char| next.is_ascii_alphanumeric() || matches!(next, '_' | '-' | '~' | '%'));
            is_start && !goes_on
        })
    }
}

impl PrivatePaths {
    /// The private paths of a merged conf's text.
    #[must_use]
    pub fn from_conf(text: &str) -> Self {
        MNode::parse_shared("telemetry-conf", text)
            .map(|root| Self::of(&root))
            .unwrap_or_default()
    }

    /// The private paths of a merged conf. One that names no part of the site is logged and left out.
    #[must_use]
    pub fn of(conf: &MNode) -> Self {
        let mut paths = Vec::new();
        if let Some(telemetry) = conf.first_named("telemetry") {
            for node in telemetry.named_iter("private-path") {
                let path = node.attribute("path").unwrap_or_default();
                match PrivatePath::parse(&path) {
                    Some(path) => paths.push(path),
                    None => tracing::error!(path = %path, "telemetry private-path names no path; left out"),
                }
            }
        }
        Self { paths }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// The paths as a page is given them (get#BrowserSettings), each from `/`.
    pub fn list(&self) -> impl Iterator<Item = String> + '_ {
        self.paths.iter().map(|path| format!("/{}", path.joined))
    }

    /// Whether `path`, a path or an address, is a private one or below it: by whole segments (`/apps/villages` is not
    /// `/apps/village`), under any render mount (`/qapps/village`), with a render extension or without, and as the page whose
    /// menu is asked for (`/menuData/qapps/village`). A query is not looked at.
    #[must_use]
    pub fn matches(&self, path: &str) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        let path = crate::web::percent_decode_path(path_of(path));
        let mut segments: Vec<&str> = segments_of(&path).collect();
        if segments.first() == Some(&"menuData") {
            segments.remove(0);
        }
        self.paths.iter().any(|private| private.holds(&segments))
    }

    /// Whether `text` (a path, an address, a message, a stack) names a private path anywhere.
    #[must_use]
    pub fn names(&self, text: &str) -> bool {
        self.paths.iter().any(|private| private.stands_in(text)) || (text.contains('/') && self.matches(text))
    }

    /// Whether any text in `value` names a private path.
    #[must_use]
    pub fn named_in(&self, value: &Value) -> bool {
        match value {
            Value::String(text) => self.names(text),
            Value::List(items) => items.iter().any(|item| self.named_in(item)),
            Value::Map(map) => map.values().any(|item| self.named_in(item)),
            _ => false,
        }
    }
}

/// The private paths of the running conf, read again after a conf reload.
pub fn private_paths(factory: &ExecutionContextFactory) -> Arc<PrivatePaths> {
    factory.conf_derived(|factory| PrivatePaths::from_conf(&factory.conf_text()))
}

#[cfg(test)]
#[path = "private_path_tests.rs"]
mod tests;
