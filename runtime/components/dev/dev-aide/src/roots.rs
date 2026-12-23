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

//! The roots of the Workspace (plans/archive/design-dev-aide.md 4.1): the git repositories that hold the loaded components (found
//! by looking up from each component directory for `.git`), each loaded component in no repository, `runtime/conf` when
//! no repository holds it, and the roots the conf and Settings add. A root whose components the site does not own is
//! upstream: shown, searched and read, written only by the full tier with "Allow editing upstream components" on (D17).

// hemp: dev-aide:outline/DevSettings
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde::Serialize;

use crate::settings::Settings;

pub const ROOT_ENTITY: &str = "moqui.dev.DevAideRoot";

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RootKind {
    Git,
    Plain,
    /// A repository of this server's git hosting at a branch, with no directory (4.10, `crate::hosted`).
    Hosted,
}

/// A component in a root, at a directory relative to the root.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootComponent {
    pub name: String,
    pub path: String,
    pub site: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    /// Stable within a server: the directory's name, made unique.
    pub id: String,
    pub label: String,
    #[serde(serialize_with = "path_string")]
    pub path: PathBuf,
    pub kind: RootKind,
    pub components: Vec<RootComponent>,
    /// No component in it is the site's, and it is not developed here.
    pub upstream: bool,
    /// Settings or the conf made it read only.
    pub read_only: bool,
    /// It is developed here: what this instance works on (an app or the framework in place), so its components are
    /// changed in place, as a site component's are, without being the site. Every root is, unless Settings says
    /// otherwise of it or `dev-aide@developed-default` of all of them ([`Settings::developed_default`]).
    pub developed: bool,
    /// Settings says itself that it is developed here. The extend tier writes in place only in such a root: the
    /// default is the full tier's ([`Root::for_extend_tier`]).
    #[serde(skip)]
    pub developed_set: bool,
    /// The publish branch of Settings (question 15), as a name or pattern.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publish_branch: Option<String>,
    pub publish_branch_required: bool,
    /// The repository a connected group server hosts for this working tree's remote (plans/archive/design-dev-aide.md 21.3):
    /// `serverId`, `remote` and `repository` as the server answered, when it was resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosted: Option<serde_json::Value>,
    /// A worktree of an agent's session (21.8, `crate::worktree`): the id of the root it is a worktree of. Its
    /// components are that root's, at the same places, and none of them is loaded from here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_of: Option<String>,
    /// The Assist conversation whose tools are rooted in this worktree.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    /// Who made the worktree: only their session's tools are rooted in it, and only they (or an administrator) remove
    /// it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_user_id: Option<String>,
    /// A hosted root's repository and branch (4.10): read and committed through the hosting services, not loaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosted_branch: Option<crate::hosted::HostedBranch>,
    /// Whether its AGENTS.md is followed as the repository owner's instructions, as an administrator set it: none is
    /// [`Root::trusts_instructions`]'s rule. A worktree has its main tree's.
    pub instructions_trusted: Option<bool>,
    /// The instance found it itself: a loaded component's repository or directory, not a root added in Settings. A
    /// worktree has its main tree's.
    pub discovered: bool,
}

fn path_string<S: serde::Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&path.display().to_string())
}

impl Root {
    /// The component a path relative to this root is in, the deepest one.
    #[must_use]
    pub fn component_of(&self, relative: &str) -> Option<&RootComponent> {
        self.components
            .iter()
            .filter(|component| {
                component.path.is_empty()
                    || relative == component.path
                    || relative.starts_with(&format!("{}/", component.path))
            })
            .max_by_key(|component| component.path.len())
    }

    /// Whether a path relative to this root is in a site component.
    #[must_use]
    pub fn is_site_path(&self, relative: &str) -> bool {
        self.component_of(relative).is_some_and(|component| component.site)
    }

    /// Whether a path relative to this root is this instance's own work: in a site component, or anywhere in a root
    /// developed here. An edit of it is no fork.
    #[must_use]
    pub fn is_own_path(&self, relative: &str) -> bool {
        self.developed || self.is_site_path(relative)
    }

    /// The root as the extend tier has it: one developed here only by the default is upstream to it, so it writes inside
    /// the site components and extends the rest, as that tier is for.
    pub(crate) fn for_extend_tier(&mut self) {
        if self.developed && !self.developed_set {
            self.developed = false;
            self.upstream = !self.components.iter().any(|component| component.site);
        }
    }

    /// Whether the agents follow its AGENTS.md as the repository owner's instructions: as an administrator set it, else
    /// when the instance found it itself, as the repository of a loaded component. A root added in Settings, by whatever
    /// user, is followed only when an administrator says so, whether it is developed here or not. Another's is
    /// information, which they may read.
    #[must_use]
    pub fn trusts_instructions(&self) -> bool {
        self.instructions_trusted
            .unwrap_or(self.discovered && self.hosted_branch.is_none())
    }

    /// The side of a path relative to this root: `site`, `developed` or `upstream`.
    #[must_use]
    pub fn side_of(&self, relative: &str) -> &'static str {
        if self.is_site_path(relative) {
            "site"
        } else if self.developed {
            "developed"
        } else {
            "upstream"
        }
    }
}

/// The directory holding a repository's `.git` (a directory, or a file of a worktree) at or above `dir`.
#[must_use]
pub fn git_top(dir: &Path) -> Option<PathBuf> {
    let mut current = Some(dir);
    while let Some(at) = current {
        if is_repository(at) {
            return Some(at.to_path_buf());
        }
        current = at.parent();
    }
    None
}

/// Whether `dir` is a repository's top, as git finds one: a `.git` directory with a `HEAD`, or a `.git` file naming
/// its `gitdir:` (a worktree or submodule). Any other `.git` is not one: an empty `/tmp/.git` made every test runtime
/// under `/tmp` a component of a `/tmp` root, its site paths relative to `/tmp`.
#[must_use]
pub(crate) fn is_repository(dir: &Path) -> bool {
    let marker = dir.join(".git");
    if marker.is_dir() {
        marker.join("HEAD").is_file()
    } else {
        std::fs::read_to_string(&marker).is_ok_and(|text| text.starts_with("gitdir:"))
    }
}

/// A root found: its directory, its kind, and its components with their directories.
struct Found {
    path: PathBuf,
    kind: RootKind,
    components: Vec<(String, PathBuf)>,
}

/// Every root of `factory`, repositories first in the order their first component loads. The rows of Settings and of the
/// sessions' worktrees are the server's own, read whatever the user may do with them: each caller has checked the tier.
///
/// # Errors
///
/// When those rows cannot be read: without them a session's worktree would not be known, and its tools would work in the
/// main tree.
pub fn roots(
    factory: &ExecutionContextFactory,
    settings: &Settings,
    facade: Option<&EntityFacade>,
) -> Result<Vec<Root>, Error> {
    let canonical = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    // (root path, kind) -> its components, in load order
    let mut found: Vec<Found> = Vec::new();
    fn add(found: &mut Vec<Found>, path: PathBuf, kind: RootKind, component: Option<(String, PathBuf)>) {
        match found.iter_mut().find(|have| have.path == path) {
            Some(root) => root.components.extend(component),
            None => found.push(Found {
                path,
                kind,
                components: component.into_iter().collect(),
            }),
        }
    }
    for component in factory.components().iter() {
        let dir = canonical(&component.location);
        match git_top(&dir) {
            Some(top) => add(&mut found, top, RootKind::Git, Some((component.name.clone(), dir))),
            None => add(
                &mut found,
                dir.clone(),
                RootKind::Plain,
                Some((component.name.clone(), dir)),
            ),
        }
    }
    // what the instance found itself, before the conf's and Settings' roots
    let discovered: Vec<PathBuf> = found.iter().map(|root| root.path.clone()).collect();
    let conf = canonical(&factory.runtime_dir().join("conf"));
    if conf.is_dir() && !found.iter().any(|root| conf.starts_with(&root.path)) {
        add(&mut found, conf, RootKind::Plain, None);
    }
    let mut labels: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut read_only: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let mut developed: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let mut trusted: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let mut publish: BTreeMap<PathBuf, (Option<String>, bool)> = BTreeMap::new();
    let mut hosted: BTreeMap<PathBuf, serde_json::Value> = BTreeMap::new();
    // a worktree root's main tree and conversation (21.8)
    let mut worktrees: Worktrees = BTreeMap::new();
    let mut hosted_roots: Vec<Root> = Vec::new();
    for (location, label) in &settings.roots {
        let path = canonical(location);
        if path.is_dir() {
            let kind = if is_repository(&path) {
                RootKind::Git
            } else {
                RootKind::Plain
            };
            add(&mut found, path.clone(), kind, None);
            if !label.is_empty() {
                labels.insert(path, label.clone());
            }
        }
    }
    if let Some(facade) = facade {
        let rows = facade.find(ROOT_ENTITY)?.disable_authz().list()?;
        for row in rows.iter() {
            let text = |field: &str| {
                row.get(field)
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            };
            if text("rootKind") == crate::hosted::KIND {
                hosted_roots.extend(crate::hosted::root_of(row));
                continue;
            }
            let path = canonical(Path::new(&text("location")));
            if !path.is_dir() {
                tracing::warn!("Dev AIDE root {} is not a directory; left out", path.display());
                continue;
            }
            let kind = if is_repository(&path) {
                RootKind::Git
            } else {
                RootKind::Plain
            };
            add(&mut found, path.clone(), kind, None);
            if !text("label").is_empty() {
                labels.insert(path.clone(), text("label"));
            }
            read_only.insert(path.clone(), text("readOnly") == "Y");
            match text("developed").as_str() {
                "Y" => developed.insert(path.clone(), true),
                "N" => developed.insert(path.clone(), false),
                _ => None,
            };
            match text("instructionsTrusted").as_str() {
                "Y" => trusted.insert(path.clone(), true),
                "N" => trusted.insert(path.clone(), false),
                _ => None,
            };
            let branch = Some(text("publishBranch")).filter(|branch| !branch.is_empty());
            if !text("hostedServerId").is_empty() {
                let repository: serde_json::Value =
                    serde_json::from_str(&text("hostedJson")).unwrap_or(serde_json::Value::Null);
                hosted.insert(
                    path.clone(),
                    serde_json::json!({ "serverId": text("hostedServerId"), "remote": text("hostedRemote"),
                            "repository": repository, "date": text("hostedDate") }),
                );
            }
            if !text("worktreeOf").is_empty() {
                worktrees.insert(
                    path.clone(),
                    (
                        canonical(Path::new(&text("worktreeOf"))),
                        Some(text("conversationId")).filter(|id| !id.is_empty()),
                        Some(text("worktreeUserId")).filter(|id| !id.is_empty()),
                    ),
                );
            }
            publish.insert(path, (branch, text("publishBranchRequired") == "Y"));
        }
    }
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    let mut all: Vec<Root> = found
        .into_iter()
        .map(|Found { path, kind, components }| {
            let base = path
                .file_name()
                .map_or_else(|| "root".to_string(), |name| name.to_string_lossy().into_owned());
            let count = ids.entry(base.clone()).or_insert(0);
            *count += 1;
            let id = if *count == 1 {
                base.clone()
            } else {
                format!("{base}-{count}")
            };
            let components: Vec<RootComponent> = components
                .into_iter()
                .map(|(name, dir)| RootComponent {
                    site: settings.site_components.contains(&name),
                    path: dir
                        .strip_prefix(&path)
                        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_default(),
                    name,
                })
                .collect();
            let (publish_branch, publish_branch_required) = publish.remove(&path).unwrap_or((None, false));
            let hosted = hosted.remove(&path).map(|mut hosted| {
                // the rights are each user's own, as they resolved it (hosting::review::HOSTED_ACCESS)
                let own: serde_json::Value = moqui_core::user::get_preference(&format!("DEV_AIDE_HOSTED_ACCESS.{id}"))
                    .ok()
                    .flatten()
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or_default();
                let mine = own["base"] == hosted["repository"]["serverBase"];
                hosted["repository"]["access"] = if mine {
                    own["access"].clone()
                } else {
                    serde_json::Value::Null
                };
                hosted
            });
            let marked = developed.remove(&path);
            let developed = marked.unwrap_or(settings.developed_default);
            Root {
                label: labels.remove(&path).unwrap_or_else(|| base.clone()),
                id,
                upstream: !developed && !components.iter().any(|component| component.site),
                components,
                read_only: read_only.remove(&path).unwrap_or(false),
                developed,
                developed_set: marked == Some(true),
                publish_branch,
                publish_branch_required,
                hosted,
                worktree_of: None,
                conversation_id: None,
                worktree_user_id: None,
                hosted_branch: None,
                instructions_trusted: trusted.remove(&path),
                discovered: discovered.contains(&path),
                kind,
                path,
            }
        })
        .collect();
    as_worktrees(&mut all, worktrees);
    for mut root in hosted_roots {
        while all.iter().any(|have| have.id == root.id) {
            root.id.push('_');
        }
        all.push(root);
    }
    Ok(all)
}

/// A worktree's main tree, conversation and user, by its location.
type Worktrees = BTreeMap<PathBuf, (PathBuf, Option<String>, Option<String>)>;

/// The roots of `worktrees` as worktrees of their main trees: each has its main tree's components at the same places, is
/// upstream and developed as that tree is, and has its instructions followed as that tree's are.
fn as_worktrees(all: &mut [Root], worktrees: Worktrees) {
    for (path, (main_path, conversation, user)) in worktrees {
        let Some(main) = all.iter().find(|root| root.path == main_path).cloned() else {
            continue;
        };
        if let Some(root) = all.iter_mut().find(|root| root.path == path) {
            root.worktree_of = Some(main.id.clone());
            root.conversation_id = conversation;
            root.worktree_user_id = user;
            root.components = main.components.clone();
            root.upstream = main.upstream;
            root.developed = main.developed;
            root.developed_set = main.developed_set;
            root.instructions_trusted = main.instructions_trusted;
            root.discovered = main.discovered;
            root.read_only = root.read_only || main.read_only;
        }
    }
}

/// The root of id `id`.
#[must_use]
pub fn find<'a>(roots: &'a [Root], id: &str) -> Option<&'a Root> {
    roots.iter().find(|root| root.id == id)
}

/// The root and relative path of a full path, when a root holds it (the deepest root).
#[must_use]
pub fn locate<'a>(roots: &'a [Root], path: &Path) -> Option<(&'a Root, String)> {
    roots
        .iter()
        .filter(|root| crate::confine::inside(path, &root.path))
        .max_by_key(|root| root.path.as_os_str().len())
        .map(|root| {
            let relative = path
                .strip_prefix(&root.path)
                .map(|relative| relative.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            (root, relative)
        })
}

/// Record that the AGENTS.md of the root at `location` is not followed by itself (`instructionsTrusted` N), as for a
/// repository cloned here, which would else be followed once it loads as a component: its row, made when there is none.
///
/// # Errors
///
/// When the row cannot be read or written.
pub fn not_followed(facade: &EntityFacade, location: &Path) -> Result<(), Error> {
    let location = location.canonicalize().unwrap_or_else(|_| location.to_path_buf());
    let mut row = match root_row(facade, &location) {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(ROOT_ENTITY)?;
            row.set_sequenced_id_primary(facade)?;
            row.set("location", Value::string(location.display().to_string()));
            row
        }
    };
    row.set("instructionsTrusted", Value::string("N"));
    row.create_or_update(facade)?;
    Ok(())
}

/// The `DevAideRoot` row of a root's location, when Settings has one.
pub fn root_row(facade: &EntityFacade, location: &Path) -> Option<moqui_core::entity::EntityValue> {
    facade
        .find(ROOT_ENTITY)
        .ok()?
        .eq("location", Value::string(location.display().to_string()))
        .disable_authz()
        .one()
        .ok()?
}

#[cfg(test)]
#[path = "roots_tests.rs"]
mod tests;
