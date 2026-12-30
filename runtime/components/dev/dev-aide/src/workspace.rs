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

//! `org.moqui.devaide.WorkspaceServices`: the roots, their directories and files, and the save pipeline
//! (plans/archive/design-dev-aide.md 4 and 5.7). A save writes the file (its line endings, byte order mark and mode kept; a
//! temporary file renamed over it), audits it, reloads what it defines, checks it, and answers the report with the
//! file's git status. A save over a file changed on disk since it was read is refused with the disk's text, which the
//! editor opens as Compare. An upstream file (a root no site component is in) is read only unless the user has the full
//! tier and "Allow editing upstream components" on (D17).

// hemp: dev-aide:outline/Workspace dev-aide:process/SavePipeline
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_core::context::{Error, ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use sha2::{Digest, Sha256};

use crate::audit::{self, Write};
use crate::confine;
use crate::git::{self, Git};
use crate::roots::{self, Root, RootKind};
use crate::settings::Settings;
use crate::template;
use crate::tier::{self, Tier};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_roots), get_roots)?;
    registry.service_function(moqui_core::service_location!(get_overview), get_overview)?;
    registry.service_function(moqui_core::service_location!(get_reloads), get_reloads)?;
    registry.service_function(moqui_core::service_location!(list_directory), list_directory)?;
    registry.service_function(moqui_core::service_location!(get_file), get_file)?;
    registry.service_function(moqui_core::service_location!(save_file), save_file)?;
    registry.service_function(moqui_core::service_location!(create_file), create_file)?;
    registry.service_function(moqui_core::service_location!(create_directory), create_directory)?;
    registry.service_function(moqui_core::service_location!(rename_path), rename_path)?;
    registry.service_function(moqui_core::service_location!(delete_path), delete_path)?;
    registry.service_function(moqui_core::service_location!(search_files), search_files)?;
    registry.service_function(moqui_core::service_location!(find_files), find_files)?;
    registry.service_function(moqui_core::service_location!(check_file), check_file)?;
    registry.service_function(moqui_core::service_location!(set_upstream_edits), set_upstream_edits)?;
    registry.service_function(moqui_core::service_location!(set_setting), set_setting)?;
    registry.service_function(moqui_core::service_location!(get_credentials), get_credentials)?;
    registry.service_function(moqui_core::service_location!(set_presence), set_presence)?;
    registry.service_function(moqui_core::service_location!(store_credential), store_credential)?;
    registry.service_function(moqui_core::service_location!(delete_credential), delete_credential)?;
    registry.service_function(moqui_core::service_location!(store_root), store_root)?;
    registry.service_function(moqui_core::service_location!(delete_root), delete_root)?;
    registry.service_function(
        moqui_core::service_location!(create_site_component),
        create_site_component,
    )?;
    registry.service_function(moqui_core::service_location!(create_component), create_component)
}

/// The preference that turns the upstream lock off for a full-tier user.
pub const UPSTREAM_EDITS: &str = "DEV_AIDE_UPSTREAM_EDITS";

/// What a service needs: the factory, the entity facade, the settings, the roots and the user's tier.
pub(crate) struct Context {
    pub factory: Arc<ExecutionContextFactory>,
    pub facade: EntityFacade,
    pub settings: Settings,
    pub roots: Vec<Root>,
    pub tier: Tier,
    /// An agent's session with worktrees (21.8): each main root's id and its worktree root's id, which the session's
    /// tools use in its place. Empty outside an agent's session.
    pub redirect: Vec<(String, String)>,
    /// Those worktree roots of `redirect` that are the manager's of a worker's session, which the worker reads and never
    /// writes.
    pub borrowed: Vec<String>,
    /// A worker's session: it writes in its own worktrees alone.
    pub worker: bool,
    /// The worktrees of a worker's manager, each as `redirect` has them: those of its own roots too, whose branch it merges.
    pub manager: Vec<(String, String)>,
    /// Whether a person writes, who is asked for a recent sign-in before a write of conf ([`Context::confirm_conf`]): not
    /// an agent's session, whose writes are granted by its tier and approvals, nor work that answers for itself.
    pub asks: bool,
}

#[cfg(test)]
impl Context {
    /// A context of the roots `roots` alone at the View tier, with the conf's settings and an empty database; the
    /// execution context it gives keeps its factory.
    pub(crate) fn of_roots(roots: Vec<Root>) -> (ExecutionContext, Self) {
        let ec = ExecutionContextFactory::test_context();
        let factory = Arc::clone(ec.factory());
        let settings = Settings::of(&factory, None);
        let context = Self {
            factory,
            facade: {
                // with dev-aide's own entities
                let entities = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("entity");
                let facade = moqui_core::testing::open_groups_with_components("nosql", &[entities]);
                facade.assume_db_tables();
                facade
            },
            settings,
            roots,
            tier: Tier::View,
            redirect: Vec::new(),
            borrowed: Vec::new(),
            worker: false,
            manager: Vec::new(),
            asks: false,
        };
        (ec, context)
    }

    /// A repository at `dir` with `files` committed at its head, made when it is not there.
    pub(crate) fn committed(dir: &Path, files: &[(&str, &str)]) {
        std::fs::create_dir_all(dir).unwrap();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=T",
                    "-c",
                    "user.email=t@example.com",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(
                done.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&done.stderr)
            );
        };
        if !dir.join(".git").exists() {
            git(&["init", "-q", "-b", "main"]);
        }
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        git(&["add", "-A"]);
        git(&["commit", "-q", "--allow-empty", "-m", "Files"]);
    }

    /// A git root `id` at `path`, which exists.
    pub(crate) fn root_at(id: &str, path: &Path) -> Root {
        Root {
            id: id.into(),
            label: id.into(),
            path: std::fs::canonicalize(path).unwrap(),
            kind: RootKind::Git,
            components: Vec::new(),
            upstream: false,
            read_only: false,
            developed: false,
            developed_set: false,
            publish_branch: None,
            publish_branch_required: false,
            hosted: None,
            worktree_of: None,
            conversation_id: None,
            worktree_user_id: None,
            discovered: false,
            instructions_trusted: None,
            hosted_branch: None,
        }
    }
}

impl Context {
    /// The context of a call that needs `least`.
    pub(crate) fn of(ec: &ExecutionContext, least: Tier) -> Result<Self, LibError> {
        let tier = tier::require(least)?;
        let factory = Arc::clone(ec.factory());
        crate::notify::ensure(&factory);
        let facade = factory.entity().ok_or_else(|| LibError::new("no entity facade"))?;
        let settings = Settings::of(&factory, Some(&facade));
        let mut roots = roots::roots(&factory, &settings, Some(&facade))?;
        // a hosted root only for a user who may view its repository (crate::hosted): every listing and `root` of this
        // context answers alike, as if the others were not there
        roots.retain(|root| root.hosted_branch.as_ref().is_none_or(crate::hosted::visible));
        if tier != Tier::Full {
            roots.iter_mut().for_each(Root::for_extend_tier);
        }
        Ok(Self {
            factory,
            facade,
            settings,
            roots,
            tier,
            redirect: Vec::new(),
            borrowed: Vec::new(),
            worker: false,
            manager: Vec::new(),
            asks: moqui_core::service::asks_a_person(),
        })
    }

    /// The context of a rule the server runs itself, not a person's request (a conversation that ended, 21.8): no
    /// tier is asked, so what it does is the rule's own to bound. Its roots are the directories only: a hosted root
    /// (crate::hosted) is no rule's.
    pub(crate) fn of_rule(ec: &ExecutionContext) -> Result<Self, LibError> {
        let factory = Arc::clone(ec.factory());
        let facade = factory.entity().ok_or_else(|| LibError::new("no entity facade"))?;
        let settings = Settings::of(&factory, Some(&facade));
        let mut roots = roots::roots(&factory, &settings, Some(&facade))?;
        roots.retain(|root| root.hosted_branch.is_none());
        Ok(Self {
            factory,
            facade,
            settings,
            roots,
            tier: Tier::View,
            redirect: Vec::new(),
            borrowed: Vec::new(),
            worker: false,
            manager: Vec::new(),
            asks: false,
        })
    }

    pub(crate) fn root(&self, id: &str) -> Result<&Root, LibError> {
        roots::find(&self.roots, id).ok_or_else(|| LibError::new(format!("no root {id}")))
    }

    /// `relative` of `root`, confined ([`confine::resolve`]); the runtime's conf files only at the full tier.
    pub(crate) fn resolve(&self, root: &Root, relative: &str) -> Result<confine::Resolved, LibError> {
        if root.hosted_branch.is_some() {
            // a hosted root has no directory: its files are the hosting's (crate::hosted)
            return Err(LibError::new(format!(
                "{} is a hosted repository: it has no working tree",
                root.label
            )));
        }
        let components = self.factory.components();
        let loaded: Vec<&Path> = components
            .iter()
            .map(|component| component.location.as_path())
            .collect();
        let resolved = confine::resolve(&root.path, self.factory.runtime_dir(), &loaded, relative)?;
        if self.tier != Tier::Full && confine::hidden_below_full(&resolved.path, self.factory.runtime_dir()) {
            return Err(LibError::new(format!(
                "{relative} is runtime/{}, which only the full tier opens",
                confine::CONF
            )));
        }
        Ok(resolved)
    }

    /// The most bytes of a file at `relative` of `root` that are written: `generated-max-bytes` for one git marks
    /// generated, which its generator writes whole, else `max-edit-bytes`.
    pub(crate) fn max_bytes_of(&self, root: &Root, relative: &str) -> u64 {
        let generated = root.kind == RootKind::Git && self.git().is_generated(&root.path, relative);
        if generated {
            self.settings.generated_max_bytes.max(self.settings.max_edit_bytes)
        } else {
            self.settings.max_edit_bytes
        }
    }

    pub(crate) fn git(&self) -> Git {
        Git {
            command: self.settings.git_command.clone(),
            read_timeout: self.settings.git_read_timeout,
            network_timeout: self.settings.git_network_timeout,
            write_timeout: self.settings.git_write_timeout,
        }
    }

    /// Whether this full-tier user turned the upstream lock off (the conf's allow-upstream-edits is the default).
    pub(crate) fn upstream_edits(&self) -> bool {
        if self.tier != Tier::Full {
            return false;
        }
        match moqui_core::user::get_preference(UPSTREAM_EDITS).ok().flatten() {
            Some(value) => value == "true",
            None => self.settings.allow_upstream_edits,
        }
    }

    /// Whether `resolved` of `root` is conf this server runs with, or a directory that holds some: a file of `runtime/conf`, a
    /// component's `MoquiConf.xml`, loaded or not, or the default conf. Never in a worktree, which is not loaded.
    pub(crate) fn is_conf(&self, root: &Root, resolved: &confine::Resolved) -> bool {
        let path = &resolved.path;
        root.worktree_of.is_none()
            && (path.file_name().is_some_and(|name| name == "MoquiConf.xml")
                || path.join("MoquiConf.xml").is_file()
                || confine::hidden_below_full(path, self.factory.runtime_dir())
                || moqui_core::context::conf_reload::view::files(&self.factory).is_ok_and(|files| {
                    let real = |file: &Path| file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
                    files.iter().any(|file| real(&file.path).starts_with(path))
                }))
    }

    /// Ask the person who writes conf ([`Context::is_conf`]) for a recent sign-in, as System › Conf does for the same files
    /// (docs/security/Recent-Auth.md).
    ///
    /// # Errors
    ///
    /// Returns the refusal, on which the page asks and sends again.
    pub(crate) fn confirm_conf(&self, root: &Root, resolved: &confine::Resolved) -> Result<(), LibError> {
        if self.asks && self.is_conf(root, resolved) {
            return moqui_core::service::assert_person_confirmed();
        }
        Ok(())
    }

    /// Why the current user may not write `relative` in `root`, or `Ok` when they may.
    pub(crate) fn may_write(&self, root: &Root, relative: &str) -> Result<(), LibError> {
        if self.tier == Tier::View {
            return Err(LibError::new("Writing files needs the extend tier of Dev AIDE"));
        }
        if root.read_only {
            return Err(LibError::new(format!(
                "{} is read only in Dev AIDE Settings",
                root.label
            )));
        }
        // a hosted root's commits are the hosting's to allow (its rights and branch rules), and it is never loaded
        if self.upstream_edits() || root.hosted_branch.is_some() {
            return Ok(());
        }
        // where the path leads: a symlink in a site component to an upstream one is the upstream one
        let real = self.resolve(root, relative)?.real;
        if root.is_own_path(relative) && root.is_own_path(&real) {
            return Ok(());
        }
        let what = root
            .component_of(&real)
            .map_or_else(|| root.label.clone(), |component| component.name.clone());
        let site = self.settings.default_site().map_or_else(
            || "a site component (Repositories: Create site component)".to_string(),
            str::to_string,
        );
        Err(LibError::new(format!("{what} is upstream: extend it in {site}")))
    }

    /// That the current user may move or delete what `resolved` is with all that is in it: each file of a directory is one
    /// they may open and write by its own path. A link in it goes as a link, wherever it leads.
    pub(crate) fn may_take(&self, root: &Root, resolved: &confine::Resolved) -> Result<(), LibError> {
        self.may_write(root, &resolved.relative)?;
        let mut left = vec![(resolved.entry.clone(), resolved.real.clone())];
        while let Some((path, relative)) = left.pop() {
            if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
                continue;
            }
            let entries = std::fs::read_dir(&path).map_err(|err| LibError::new(format!("{relative}: {err}")))?;
            for entry in entries {
                let entry = entry.map_err(|err| LibError::new(format!("{relative}: {err}")))?;
                if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                    continue;
                }
                let inside = format!("{relative}/{}", entry.file_name().to_string_lossy());
                let may = self.resolve(root, &inside).and_then(|_| self.may_write(root, &inside));
                may.map_err(|why| {
                    LibError::new(format!(
                        "{} is not moved or deleted whole, for what is in it: {why}",
                        resolved.relative
                    ))
                })?;
                left.push((entry.path(), inside));
            }
        }
        Ok(())
    }
}

pub(crate) fn text(parameters: &Parameters, key: &str) -> String {
    parameters
        .get(key)
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default()
}

pub(crate) fn flag(parameters: &Parameters, key: &str) -> bool {
    matches!(text(parameters, key).as_str(), "true" | "Y" | "y" | "1")
}

/// The component set a component placed here goes into: the dev set with `dev`, the test set with `test`, else the
/// add-on set.
pub(crate) fn placed_set(parameters: &Parameters) -> moqui_core::context::layout::Set {
    if flag(parameters, "dev") {
        moqui_core::context::layout::Set::Dev
    } else if flag(parameters, "test") {
        moqui_core::context::layout::Set::Test
    } else {
        moqui_core::context::layout::Set::Addon
    }
}

/// A serde value as a service value.
pub(crate) fn json_value<T: serde::Serialize>(value: &T) -> Value {
    moqui_lib::json::from_json(&serde_json::to_value(value).unwrap_or(serde_json::Value::Null))
}

/// `value` as the text of an XML attribute in double quotes.
pub(crate) fn xml_attr(value: &str) -> String {
    value.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// A file's bytes as an editor's text: the byte order mark taken off, `None` for bytes that are not UTF-8 text.
pub(crate) fn decode(bytes: &[u8]) -> Option<(String, bool)> {
    if confine::is_binary(bytes) {
        return None;
    }
    let (bom, body) = match bytes.strip_prefix(BOM) {
        Some(body) => (true, body),
        None => (false, bytes),
    };
    String::from_utf8(body.to_vec()).ok().map(|text| (text, bom))
}

/// CRLF when most of the text's line breaks are.
fn crlf(text: &str) -> bool {
    let breaks = text.matches('\n').count();
    breaks > 0 && text.matches("\r\n").count() * 2 > breaks
}

/// The git status letter of each path of `root` under `dir` (relative to the root), with each directory's rolled up.
fn statuses(git: &Git, root: &Root, dir: &str) -> Vec<(String, char)> {
    if root.kind != RootKind::Git {
        return Vec::new();
    }
    let mut args = vec!["--untracked-files=all", "--ignored"];
    if !dir.is_empty() {
        args.extend(["--", dir]);
    }
    match git.status(&root.path, &args) {
        Ok(status) => status
            .entries
            .into_iter()
            .map(|entry| (entry.path.trim_end_matches('/').to_string(), entry.letter()))
            .collect(),
        Err(err) => {
            tracing::warn!("git status in {}: {err}", root.path.display());
            Vec::new()
        }
    }
}

/// The names directly in `dir` (relative to the root) that are, or hold, a path git tracks; `None` when git cannot say.
/// A clean tracked file is in no `git status`, so a directory whose reports are all ignored may still hold tracked files.
fn tracked_names(git: &Git, root: &Root, dir: &str) -> Option<HashSet<String>> {
    if root.kind != RootKind::Git {
        return None;
    }
    let mut args = vec!["ls-files", "-z", "--cached"];
    if !dir.is_empty() {
        args.extend(["--", dir]);
    }
    match git.read(&root.path, &args) {
        Ok(out) => Some(first_segments(&out, dir)),
        Err(err) => {
            tracing::warn!("git ls-files in {}: {err}", root.path.display());
            None
        }
    }
}

/// The first segment under `dir` of each path of a `-z` listing.
fn first_segments(listing: &str, dir: &str) -> HashSet<String> {
    let prefix = if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    };
    listing
        .split('\0')
        .filter_map(|path| path.strip_prefix(prefix.as_str()))
        .filter_map(|rest| rest.split('/').next())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// `get#Roots`: the roots, whether git runs, the user's tier and the site components.
fn get_roots(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let mut out = Parameters::new();
    let named = text(parameters, "file");
    if let Some(file) = (!named.is_empty())
        .then(|| crate::agent::file(&context, &named).ok())
        .flatten()
    {
        out.insert("fileRootId".into(), Value::string(&file.root.id));
        out.insert("filePath".into(), Value::string(&file.relative));
    }
    let git_available = context.git().available();
    let mut roots = serde_json::to_value(&context.roots).unwrap_or_default();
    if flag(parameters, "instructions") && git_available {
        for (row, root) in roots.as_array_mut().into_iter().flatten().zip(&context.roots) {
            row["followed"] = crate::agent::agents_file::followed(&context, root).unwrap_or_default();
        }
    }
    out.insert("roots".into(), json_value(&roots));
    out.insert("gitAvailable".into(), Value::Bool(git_available));
    out.insert("tier".into(), Value::string(context.tier.name()));
    out.insert("siteComponents".into(), json_value(&context.settings.site_components));
    out.insert("upstreamEdits".into(), Value::Bool(context.upstream_edits()));
    out.insert("shared".into(), Value::Bool(context.settings.shared));
    Ok(out)
}

/// `get#Reloads`: the reload log alone, for the Workspace's Reloads (plans/archive/Dev-HEMP.md H16): the last reports,
/// newest first, a row per file with its root and its path in that root (the absolute path only for a file in no root),
/// what was reloaded, and its problems. No git command runs.
fn get_reloads(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let reports = moqui_devkit::recent_reports(&context.factory);
    let reloads: Vec<serde_json::Value> = reports
        .iter()
        .take(20)
        .flat_map(|report| report.files.iter().map(move |file| (report, file)))
        .map(|(report, file)| {
            let (root, path) = reload_place(&context.roots, &file.path);
            serde_json::json!({
                "at": report.at, "rootId": root.map(|root| root.id.as_str()), "rootLabel": root.map(|root| root.label.as_str()),
                "path": path, "component": file.component, "summary": file.summary,
                "problems": file.problems.len(),
                "problem": file.problems.first().map(|problem| problem.message.clone()),
            })
        })
        .collect();
    let mut out = Parameters::new();
    out.insert("reloads".into(), json_value(&reloads));
    Ok(out)
}

/// The root a reloaded file is in and its path there, the deepest root first; none and the path as given otherwise.
fn reload_place<'a>(roots: &'a [Root], path: &str) -> (Option<&'a Root>, String) {
    roots
        .iter()
        .filter_map(|root| {
            Path::new(path)
                .strip_prefix(&root.path)
                .ok()
                .map(|relative| (root, relative))
        })
        .max_by_key(|(root, _)| root.path.components().count())
        .map_or_else(
            || (None, path.to_string()),
            |(root, relative)| (Some(root), relative.to_string_lossy().replace('\\', "/")),
        )
}

/// `get#Overview`: what the Overview shows: each root with its branch and changes (the site components' apart), the reload log
/// (the last reports, newest first, a row per file), whether a reload since the boot asked for a restart, and the site
/// components.
fn get_overview(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let git = context.git();
    let git_available = git.available();
    let mut roots = Vec::new();
    let mut unpublished = 0_usize;
    for root in &context.roots {
        let mut row = serde_json::json!({
            "rootId": root.id, "label": root.label, "kind": root.kind, "upstream": root.upstream, "developed": root.developed,
            "path": root.path.display().to_string(),
            "components": root.components.iter().map(|component| component.name.as_str()).collect::<Vec<_>>().join(", "),
        });
        if root.kind == RootKind::Git && git_available {
            if let Ok(status) = git.status(&root.path, &["--branch", "--untracked-files=all"]) {
                let site = status
                    .entries
                    .iter()
                    .filter(|entry| root.is_site_path(&entry.path))
                    .count();
                unpublished += site;
                row["branch"] = serde_json::json!(status.branch.unwrap_or_else(|| "(detached)".into()));
                row["ahead"] = serde_json::json!(status.ahead);
                row["behind"] = serde_json::json!(status.behind);
                row["changes"] = serde_json::json!(status.entries.len());
                row["siteChanges"] = serde_json::json!(site);
            }
        }
        roots.push(row);
    }
    let reports = moqui_devkit::recent_reports(&context.factory);
    let restart = reports.iter().any(|report| report.restart);
    let rebuild = reports.iter().any(|report| report.rebuild);
    let reloads: Vec<serde_json::Value> = reports
        .iter()
        .take(20)
        .flat_map(|report| {
            report.files.iter().map(move |file| {
                serde_json::json!({
                    "at": report.at, "path": file.path, "component": file.component, "summary": file.summary,
                    "problems": file.problems.len(),
                    "problem": file.problems.first().map(|problem| problem.message.clone()),
                })
            })
        })
        .collect();
    let mut out = Parameters::new();
    out.insert("roots".into(), json_value(&roots));
    out.insert("reloads".into(), json_value(&reloads));
    out.insert("restartNeeded".into(), Value::Bool(restart));
    out.insert("rebuildNeeded".into(), Value::Bool(rebuild));
    out.insert(
        "unpublished".into(),
        Value::I64(i64::try_from(unpublished).unwrap_or(i64::MAX)),
    );
    out.insert("siteComponents".into(), json_value(&context.settings.site_components));
    out.insert("gitAvailable".into(), Value::Bool(git_available));
    out.insert("tier".into(), Value::string(context.tier.name()));
    Ok(out)
}

/// `list#Directory`: the entries of a directory of a root, folders first, each with its git status (a folder's rolled
/// up from what is in it) and whether git ignores it; `.git` is never listed. With `missingOk`, a directory that is not
/// there answers no entries and `missing`, not an error (which the service call would log).
fn list_directory(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = context.root(&text(parameters, "rootId"))?;
    let missing_ok = text(parameters, "missingOk") == "true";
    if let Some(hosted) = &root.hosted_branch {
        return crate::hosted::list_directory(hosted, &text(parameters, "path"), missing_ok);
    }
    let resolved = context.resolve(root, &text(parameters, "path"))?;
    let mut out = Parameters::new();
    if missing_ok && !resolved.path.is_dir() {
        out.insert("entries".into(), json_value(&Vec::<serde_json::Value>::new()));
        out.insert("missing".into(), Value::Bool(true));
        return Ok(out);
    }
    let entries = directory_entries(&context.git(), root, &resolved.relative, &resolved.path)?;
    out.insert("entries".into(), json_value(&entries));
    Ok(out)
}

/// The entries of [`list_directory`]: those of `path`, which is `dir` of `root`. A directory is ignored when every
/// report git has in it is ignored and it holds no tracked path; when git cannot list the tracked paths, the reports
/// alone decide.
pub(crate) fn directory_entries(
    git: &Git,
    root: &Root,
    dir: &str,
    path: &Path,
) -> Result<Vec<serde_json::Value>, LibError> {
    let statuses = statuses(git, root, dir);
    let tracked = if statuses.iter().any(|(_, letter)| *letter == '!') {
        tracked_names(git, root, dir)
    } else {
        None
    };
    let mut entries = Vec::new();
    let read = std::fs::read_dir(path).map_err(|err| LibError::new(format!("{dir}: {err}")))?;
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if confine::is_hidden(&name) {
            continue;
        }
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        let relative = if dir.is_empty() {
            name.clone()
        } else {
            format!("{dir}/{name}")
        };
        let prefix = format!("{relative}/");
        let mine: Vec<char> = statuses
            .iter()
            .filter(|(path, _)| *path == relative || (is_dir && path.starts_with(&prefix)))
            .map(|(_, letter)| *letter)
            .collect();
        let ignored = mine.contains(&'!')
            && mine.iter().all(|letter| *letter == '!')
            && !tracked.as_ref().is_some_and(|names| names.contains(&name));
        let status = mine
            .iter()
            .filter(|letter| **letter != '!')
            .copied()
            .min_by_key(|letter| "UMARD?".find(*letter).unwrap_or(9))
            .map(String::from)
            .unwrap_or_default();
        let modified = entry
            .metadata()
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(0));
        entries.push(serde_json::json!({
            "name": name, "dir": is_dir, "status": status, "ignored": ignored, "modified": modified,
        }));
    }
    entries.sort_by(|left, right| {
        (
            !left["dir"].as_bool().unwrap_or(false),
            left["name"].as_str().unwrap_or("").to_lowercase(),
        )
            .cmp(&(
                !right["dir"].as_bool().unwrap_or(false),
                right["name"].as_str().unwrap_or("").to_lowercase(),
            ))
    });
    Ok(entries)
}

/// `get#File`: a file's text with its hash, line ending, byte order mark, git status, and whether (and why) it is read
/// only; a binary file or one over the size limit has no text.
fn get_file(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = context.root(&text(parameters, "rootId"))?;
    if let Some(hosted) = &root.hosted_branch {
        return crate::hosted::get_file(&context, root, hosted, parameters);
    }
    let resolved = context.resolve(root, &text(parameters, "path"))?;
    let mut out = Parameters::new();
    if !resolved.path.exists() && text(parameters, "missingOk") == "true" {
        // a file a view makes on its first save (the site's extension file, a seed data file)
        out.insert("path".into(), Value::string(&resolved.relative));
        out.insert("missing".into(), Value::Bool(true));
        out.insert("binary".into(), Value::Bool(false));
        if let Err(err) = context.may_write(root, &resolved.relative) {
            out.insert("readOnly".into(), Value::Bool(true));
            out.insert("readOnlyReason".into(), Value::string(err.to_string()));
        }
        return Ok(out);
    }
    let bytes = std::fs::read(&resolved.path).map_err(|err| LibError::new(format!("{}: {err}", resolved.relative)))?;
    out.insert("path".into(), Value::string(&resolved.relative));
    out.insert("hash".into(), Value::string(sha256(&bytes)));
    out.insert(
        "size".into(),
        Value::I64(i64::try_from(bytes.len()).unwrap_or(i64::MAX)),
    );
    let mut read_only = context
        .may_write(root, &resolved.relative)
        .err()
        .map(|err| err.to_string());
    let too_big = bytes.len() as u64 > context.settings.max_edit_bytes;
    match decode(&bytes) {
        Some((text, bom)) if !too_big => {
            out.insert(
                "lineEnding".into(),
                Value::string(if crlf(&text) { "CRLF" } else { "LF" }),
            );
            out.insert("bom".into(), Value::Bool(bom));
            out.insert("text".into(), Value::string(text));
            out.insert("binary".into(), Value::Bool(false));
        }
        Some(_) => {
            read_only = Some(format!(
                "{} is over {} bytes, so it opens read only",
                resolved.relative, context.settings.max_edit_bytes
            ));
            out.insert("binary".into(), Value::Bool(false));
        }
        None => {
            read_only = Some("a binary file".into());
            out.insert("binary".into(), Value::Bool(true));
        }
    }
    let status = statuses(&context.git(), root, &resolved.relative)
        .into_iter()
        .find(|(path, _)| *path == resolved.relative)
        .map(|(_, letter)| letter.to_string())
        .unwrap_or_default();
    out.insert("status".into(), Value::string(status));
    out.insert(
        "asksRecentAuth".into(),
        Value::Bool(read_only.is_none() && context.asks && context.is_conf(root, &resolved)),
    );
    out.insert("readOnly".into(), Value::Bool(read_only.is_some()));
    out.insert("readOnlyReason".into(), read_only.map_or(Value::Null, Value::string));
    out.insert(
        "component".into(),
        root.component_of(&resolved.relative)
            .map_or(Value::Null, |component| Value::string(&component.name)),
    );
    Ok(out)
}

/// Write `bytes` over `path` through a temporary file beside it, keeping its permissions.
/// Refuse one of the Dev AIDE's own writes (a file, a git command that changes a repository or reaches a remote, a
/// program, a call of a group server) while a fence or a sim is in force: an agent's read tool or a preview may run
/// services, and none of these writes goes into a sim's overlay or is undone with it.
///
/// # Errors
///
/// The fence's refusal, also kept on the fence.
pub(crate) fn unfenced(effect: moqui_core::entity::fence::Effect, target: &str) -> Result<(), LibError> {
    moqui_core::entity::fence::check_effect(effect, target).map_err(|err| LibError::new(err.to_string()))
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), LibError> {
    unfenced(moqui_core::entity::fence::Effect::Resource, &path.display().to_string())?;
    let dir = path.parent().ok_or_else(|| LibError::new("a path with no directory"))?;
    std::fs::create_dir_all(dir).map_err(|err| LibError::new(format!("{}: {err}", dir.display())))?;
    let name = path
        .file_name()
        .map_or_else(|| "file".into(), |name| name.to_string_lossy().into_owned());
    // two saves of one file at once each write their own
    static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let save = SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = dir.join(format!(".{name}.moqui-save-{}-{save}", std::process::id()));
    std::fs::write(&temp, bytes).map_err(|err| LibError::new(format!("{}: {err}", temp.display())))?;
    if let Ok(meta) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&temp, meta.permissions());
    }
    std::fs::rename(&temp, path).map_err(|err| {
        let _ = std::fs::remove_file(&temp);
        LibError::new(format!("{}: {err}", path.display()))
    })
}

/// The HEMP checks of a saved file under a component's `hemp/` (plans/archive/Dev-HEMP.md §8): its text's, and with
/// `reloaded` (the save reloaded it, so the index's rows hold it) its links over the rows. A built-for link's target
/// needs its tag in a site component, or in any while the upstream lock is off (D17).
fn hemp_problems(
    context: &Context,
    root: &Root,
    resolved: &confine::Resolved,
    text: &str,
    reloaded: bool,
) -> Vec<moqui_devkit::Problem> {
    let Some((component, location)) = hemp_place(root, resolved) else {
        return Vec::new();
    };
    let upstream_edits = context.upstream_edits();
    let writable = |name: &str| {
        upstream_edits
            || context
                .roots
                .iter()
                .flat_map(|root| root.components.iter().map(move |component| (root, component)))
                .any(|(root, component)| component.name == name && (component.site || root.developed))
    };
    let scope = moqui_devkit::hemp::check::Scope { writable: &writable };
    moqui_devkit::hemp::check::save_problems(
        &context.factory,
        &resolved.path,
        &location,
        &component,
        text,
        reloaded,
        &scope,
    )
}

/// A file a change set wrote, for [`change_set_problems`]: its root, its path, and its text (`None` when removed).
pub(crate) struct SetFile<'a> {
    pub root: &'a Root,
    pub resolved: confine::Resolved,
    pub text: Option<String>,
}

/// The HEMP checks of a change set (plans/archive/Dev-HEMP.md §3.2), once all of its files are written and reloaded, so
/// the index holds every one: each HEMP file's ([`hemp_problems`]), and the links elsewhere that the set's changes
/// broke and that are broken still (a link a later file of the set rewrote is not). Each problem with the path in its
/// root of the file it is about: the one checked, or for a broken link the file whose change broke it.
pub(crate) fn change_set_problems(context: &Context, files: &[SetFile<'_>]) -> Vec<(String, moqui_devkit::Problem)> {
    let mut problems = Vec::new();
    for file in files {
        if let Some(text) = &file.text {
            let reloaded = file.root.worktree_of.is_none();
            for problem in hemp_problems(context, file.root, &file.resolved, text, reloaded) {
                problems.push((file.resolved.relative.clone(), problem));
            }
        }
    }
    // a worktree is not loaded, so no update of the index broke anything for it
    let paths: Vec<std::path::PathBuf> = files
        .iter()
        .filter(|file| file.root.worktree_of.is_none())
        .map(|file| file.resolved.path.clone())
        .collect();
    let broken = moqui_devkit::index::take_broken_links(&context.factory, &paths);
    for link in moqui_devkit::index::still_broken(&context.factory, broken) {
        let cause = files
            .iter()
            .find(|file| {
                let path = file.resolved.path.display().to_string();
                path == link.cause
                    || std::fs::canonicalize(&file.resolved.path)
                        .is_ok_and(|canonical| canonical.display().to_string() == link.cause)
            })
            .map_or_else(|| link.path.clone(), |file| file.resolved.relative.clone());
        problems.push((cause, moqui_devkit::hemp::check::broken_link_problem(&link)));
    }
    problems
}

/// The component and location (`component://<component>/hemp/...`) of a file of a component's HEMP set, or `None` for
/// any other file.
fn hemp_place(root: &Root, resolved: &confine::Resolved) -> Option<(String, String)> {
    let component = root.component_of(&resolved.relative)?;
    let inner = if component.path.is_empty() {
        resolved.relative.as_str()
    } else {
        resolved.relative.strip_prefix(&format!("{}/", component.path))?
    };
    inner
        .strip_prefix(moqui_devkit::hemp::HEMP_DIR)
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(moqui_devkit::hemp::registry::file_of_path)?;
    Some((
        component.name.clone(),
        format!("component://{}/{inner}", component.name),
    ))
}

/// Why a save of `content` is refused before it is written: a story whose detail links would make a loop of detailed
/// stories (plans/archive/Dev-HEMP.md §3.5, §8: the save that would make one is refused), named, over the index's rows.
/// A worktree's files are not in the rows, so a worktree's save is checked after it is written instead.
fn refused_save(context: &Context, root: &Root, resolved: &confine::Resolved, content: &str) -> Option<String> {
    if root.worktree_of.is_some() {
        return None;
    }
    let (component, location) = hemp_place(root, resolved)?;
    moqui_devkit::hemp::check::save_loop(&context.factory, &resolved.path, &location, &component, content)
        .map(|why| format!("{} is not saved: {why}", resolved.relative))
}

/// When a save runs its HEMP checks: at once, or once the change set it is part of is written
/// ([`change_set_problems`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HempChecks {
    /// After this file's reload.
    Now,
    /// After the last file of its change set: a file checked before the set's other files are written is checked
    /// against an index that does not hold them yet (an actor its destination glossary gets next, a link whose tag
    /// the next file adds).
    Deferred,
}

/// The reload and check of a written file, and its git status, into `out`; its HEMP checks with `checks`.
fn after_write(
    context: &Context,
    root: &Root,
    resolved: &confine::Resolved,
    text: Option<&str>,
    checks: HempChecks,
    out: &mut Parameters,
) {
    // a worktree is not loaded (21.8, question 19): its files are checked, never reloaded into the server
    let paths = if root.worktree_of.is_some() {
        &[][..]
    } else {
        std::slice::from_ref(&resolved.path)
    };
    let report = moqui_devkit::reload_paths(&context.factory, paths);
    let mut problems: Vec<moqui_devkit::Problem> = report.problems().cloned().collect();
    if let Some(text) = text {
        if resolved.relative.ends_with(".xml") {
            problems.extend(moqui_devkit::check::check_text(&context.factory, &resolved.path, text));
        }
        if checks == HempChecks::Now {
            problems.extend(hemp_problems(context, root, resolved, text, !paths.is_empty()));
        }
    }
    // the HEMP links elsewhere whose target this save removed or renamed (plans/archive/Dev-HEMP.md §3.5, H32)
    if checks == HempChecks::Now {
        problems.extend(
            moqui_devkit::index::take_broken_links(&context.factory, paths)
                .iter()
                .map(moqui_devkit::hemp::check::broken_link_problem),
        );
    }
    if !root.is_own_path(&resolved.relative) {
        // an edit of an upstream file while the lock is off is a fork; the check says so (D17)
        problems.push(moqui_devkit::Problem {
            path: resolved.path.display().to_string(),
            line: 0,
            column: 0,
            severity: moqui_devkit::Severity::Warning,
            rule: "upstream.edit".into(),
            message: format!(
                "{} is upstream: an edit here is a fork every upgrade has to merge; an extension in {} is not",
                root.component_of(&resolved.relative)
                    .map_or(root.label.as_str(), |component| component.name.as_str()),
                crate::agent::loaded_site(context).unwrap_or_else(|| "a site component".to_string())
            ),
            skill: Some(format!("{}#Extending", moqui_devkit::check::SKILL_FILE)),
        });
    }
    let status = statuses(&context.git(), root, &resolved.relative)
        .into_iter()
        .find(|(path, _)| *path == resolved.relative)
        .map(|(_, letter)| letter.to_string())
        .unwrap_or_default();
    out.insert("status".into(), Value::string(status));
    out.insert("restart".into(), Value::Bool(report.restart));
    out.insert("rebuild".into(), Value::Bool(report.rebuild));
    out.insert("reload".into(), json_value(&report));
    out.insert("problems".into(), json_value(&problems));
}

/// `save#File`: write a file the editor read (`baseHash` its hash then), or refuse with the disk's text when it changed
/// since; the report of the reload, the checks and the git status.
fn save_file(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let root = context.root(&text(parameters, "rootId"))?;
    if let Some(hosted) = &root.hosted_branch {
        // a commit as the user, with the hosting's checks on (crate::hosted)
        return crate::hosted::save_file(&context, root, hosted, parameters);
    }
    let _authz = ec.disable_authz();
    let resolved = context.resolve(root, &text(parameters, "path"))?;
    save_text(
        &context,
        root,
        &resolved,
        &text(parameters, "text"),
        &text(parameters, "baseHash"),
        None,
    )
}

/// The save pipeline (plans/archive/design-dev-aide.md 5.7), for an editor's Save and an accepted change set alike: the user
/// may write the file; a file there is still at `base_hash`, else the answer is the conflict with the disk's text; its line endings and byte order mark are kept; a temporary file is renamed over it;
/// the write is audited (with `detail`, such as the agent run and approval); and what it defines is reloaded and
/// checked, the answer carrying the report, the problems and the git status.
///
/// # Errors
///
/// Returns an error when the user may not write the file, the text is too long, or the file cannot be written.
pub(crate) fn save_text(
    context: &Context,
    root: &Root,
    resolved: &confine::Resolved,
    content: &str,
    base_hash: &str,
    detail: Option<serde_json::Value>,
) -> Result<Parameters, LibError> {
    save_text_with(context, root, resolved, content, base_hash, detail, Endings::File)
}

/// The line endings a save writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Endings {
    /// The file's: CRLF when most of its line breaks are, else LF (an editor's text has LF).
    File,
    /// The text's, as given: a replace in the file's own text, whose mixed endings stay mixed.
    AsGiven,
}

/// [`save_text`], with the line endings of `endings`.
///
/// # Errors
///
/// As [`save_text`].
pub(crate) fn save_text_with(
    context: &Context,
    root: &Root,
    resolved: &confine::Resolved,
    content: &str,
    base_hash: &str,
    detail: Option<serde_json::Value>,
    endings: Endings,
) -> Result<Parameters, LibError> {
    save_checked(
        context,
        root,
        resolved,
        content,
        base_hash,
        detail,
        endings,
        HempChecks::Now,
    )
}

/// [`save_text`] of one file of a change set: its HEMP checks are left for [`change_set_problems`], once the set's
/// other files are written.
///
/// # Errors
///
/// As [`save_text`].
pub(crate) fn save_text_in_set(
    context: &Context,
    root: &Root,
    resolved: &confine::Resolved,
    content: &str,
    base_hash: &str,
    endings: Endings,
) -> Result<Parameters, LibError> {
    save_checked(
        context,
        root,
        resolved,
        content,
        base_hash,
        None,
        endings,
        HempChecks::Deferred,
    )
}

#[allow(clippy::too_many_arguments)]
fn save_checked(
    context: &Context,
    root: &Root,
    resolved: &confine::Resolved,
    content: &str,
    base_hash: &str,
    detail: Option<serde_json::Value>,
    endings: Endings,
    checks: HempChecks,
) -> Result<Parameters, LibError> {
    context.may_write(root, &resolved.relative)?;
    let most = context.max_bytes_of(root, &resolved.relative);
    if content.len() as u64 > most {
        return Err(LibError::new(format!("the text is over {most} bytes")));
    }
    let mut out = Parameters::new();
    let existing = std::fs::read(&resolved.path).ok();
    let (crlf_file, bom) = match &existing {
        Some(bytes) => {
            let disk_hash = sha256(bytes);
            if disk_hash != base_hash {
                out.insert("conflict".into(), Value::Bool(true));
                out.insert("diskHash".into(), Value::string(disk_hash));
                out.insert(
                    "diskText".into(),
                    decode(bytes).map_or(Value::Null, |(text, _)| Value::string(text)),
                );
                return Ok(out);
            }
            let (disk_text, bom) = decode(bytes).ok_or_else(|| LibError::new("a binary file is not saved as text"))?;
            (crlf(&disk_text), bom)
        }
        None => (false, false),
    };
    if let Some(why) = refused_save(context, root, resolved, content) {
        return Err(LibError::new(why));
    }
    context.confirm_conf(root, resolved)?;
    let body = match endings {
        Endings::AsGiven => content.to_string(),
        Endings::File => {
            let normalized = content.replace("\r\n", "\n");
            if crlf_file {
                normalized.replace('\n', "\r\n")
            } else {
                normalized
            }
        }
    };
    let mut bytes = Vec::with_capacity(body.len() + 3);
    if bom {
        bytes.extend_from_slice(BOM);
    }
    bytes.extend_from_slice(body.as_bytes());
    unfenced(moqui_core::entity::fence::Effect::Resource, &resolved.relative)?;
    if let Some(parent) = resolved.path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| LibError::new(format!("{}: {err}", resolved.relative)))?;
    }
    write_atomic(&resolved.path, &bytes)?;
    let hash = sha256(&bytes);
    audit::record(
        &context.facade,
        &Write {
            action: if existing.is_some() { "DAA_SAVE" } else { "DAA_CREATE" },
            root: &root.id,
            path: &resolved.relative,
            hash_before: existing.as_ref().map(|_| base_hash),
            hash_after: Some(&hash),
            detail,
        },
    );
    out.insert("conflict".into(), Value::Bool(false));
    out.insert("hash".into(), Value::string(&hash));
    after_write(context, root, resolved, Some(content), checks, &mut out);
    if context.settings.shared {
        let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
        let username = moqui_core::user::current_username().ok().flatten().unwrap_or_default();
        crate::notify::announce_save(&context.facade, &user, &username, &root.id, &resolved.relative, &hash);
    }
    Ok(out)
}

/// `set#Presence`: the files of a root this user has open (none when the page closes), whose directories outside the
/// components the file watcher watches, and on a shared dev server told to the other users (D19); the answer is the
/// root's other editors.
fn set_presence(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let _authz = ec.disable_authz();
    let root_of = context.root(&text(parameters, "rootId"))?;
    let root = root_of.id.clone();
    let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    let paths: Vec<String> = match parameters.get("paths") {
        Some(Value::List(items)) => items.iter().map(moqui_lib::object::to_plain_string).collect(),
        _ => text(parameters, "paths")
            .split(',')
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(str::to_string)
            .collect(),
    };
    if !user.is_empty() {
        let files = paths
            .iter()
            .filter_map(|path| context.resolve(root_of, path).ok())
            .map(|resolved| resolved.path)
            .collect();
        crate::notify::set_open(&context.factory, &user, files);
    }
    let mut out = Parameters::new();
    if !context.settings.shared || user.is_empty() {
        out.insert("editors".into(), Value::List(Vec::new()));
        return Ok(out);
    }
    let username = moqui_core::user::current_username().ok().flatten().unwrap_or_default();
    crate::notify::set_presence(&context.facade, &user, &username, &root, paths);
    let editors = crate::notify::editors(&root, &user);
    out.insert("editors".into(), json_value(&editors["editors"]));
    Ok(out)
}

/// `create#File`: a new file with `text` (empty by default); refused when one is there.
fn create_file(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let root = context.root(&text(parameters, "rootId"))?;
    if let Some(hosted) = &root.hosted_branch {
        // a commit as the user, with the hosting's checks on (crate::hosted)
        return crate::hosted::create_file(&context, root, hosted, parameters);
    }
    let _authz = ec.disable_authz();
    let resolved = context.resolve(root, &text(parameters, "path"))?;
    context.may_write(root, &resolved.relative)?;
    if resolved.path.exists() {
        return Err(LibError::new(format!("{} is there already", resolved.relative)));
    }
    context.confirm_conf(root, &resolved)?;
    let content = text(parameters, "text");
    write_atomic(&resolved.path, content.as_bytes())?;
    let hash = sha256(content.as_bytes());
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_CREATE",
            root: &root.id,
            path: &resolved.relative,
            hash_after: Some(&hash),
            ..Write::default()
        },
    );
    let mut out = Parameters::new();
    out.insert("hash".into(), Value::string(&hash));
    out.insert("path".into(), Value::string(&resolved.relative));
    after_write(&context, root, &resolved, Some(&content), HempChecks::Now, &mut out);
    Ok(out)
}

/// `create#Directory`.
fn create_directory(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let root = context.root(&text(parameters, "rootId"))?;
    if let Some(hosted) = &root.hosted_branch {
        // a commit as the user, with the hosting's checks on (crate::hosted)
        return crate::hosted::create_directory(&context, root, hosted, parameters);
    }
    let _authz = ec.disable_authz();
    let resolved = context.resolve(root, &text(parameters, "path"))?;
    context.may_write(root, &resolved.relative)?;
    unfenced(moqui_core::entity::fence::Effect::Resource, &resolved.relative)?;
    std::fs::create_dir_all(&resolved.path).map_err(|err| LibError::new(format!("{}: {err}", resolved.relative)))?;
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_CREATE",
            root: &root.id,
            path: &resolved.relative,
            ..Write::default()
        },
    );
    let mut out = Parameters::new();
    out.insert("path".into(), Value::string(&resolved.relative));
    Ok(out)
}

/// `rename#Path`: rename or move a file or directory within its root; both places must be writable. With `git` in a
/// repository the move is `git mv`, so the history follows.
fn rename_path(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let root = context.root(&text(parameters, "rootId"))?;
    if let Some(hosted) = &root.hosted_branch {
        // a commit as the user, with the hosting's checks on (crate::hosted)
        return crate::hosted::rename_path(&context, root, hosted, parameters);
    }
    let _authz = ec.disable_authz();
    let from = context.resolve(root, &text(parameters, "path"))?;
    let to = context.resolve(root, &text(parameters, "to"))?;
    context.may_take(root, &from)?;
    context.may_write(root, &to.relative)?;
    if !from.path.exists() {
        return Err(LibError::new(format!("{} is not there", from.relative)));
    }
    if to.path.exists() {
        return Err(LibError::new(format!("{} is there already", to.relative)));
    }
    context.confirm_conf(root, &from)?;
    context.confirm_conf(root, &to)?;
    unfenced(moqui_core::entity::fence::Effect::Resource, &to.relative)?;
    if let Some(parent) = to.path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| LibError::new(err.to_string()))?;
    }
    let tracked = root.kind == RootKind::Git
        && context
            .git()
            .run(
                &root.path,
                git::Mode::Read,
                &["ls-files", "--error-unmatch", "--", &from.relative],
                &[],
                None,
            )
            .is_ok_and(|output| output.success());
    if tracked {
        context
            .git()
            .run(
                &root.path,
                git::Mode::Write,
                &["mv", "--", &from.relative, &to.relative],
                &[],
                None,
            )?
            .checked("mv")?;
    } else {
        std::fs::rename(&from.entry, &to.entry).map_err(|err| LibError::new(err.to_string()))?;
    }
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_MOVE",
            root: &root.id,
            path: &from.relative,
            detail: Some(serde_json::json!({ "to": to.relative })),
            ..Write::default()
        },
    );
    let report = moqui_devkit::reload_paths(&context.factory, &[from.path.clone(), to.path.clone()]);
    let mut out = Parameters::new();
    out.insert("path".into(), Value::string(&to.relative));
    out.insert("reload".into(), json_value(&report));
    Ok(out)
}

/// `delete#Path`: delete a file, or a directory with what is in it.
fn delete_path(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let root = context.root(&text(parameters, "rootId"))?;
    if let Some(hosted) = &root.hosted_branch {
        // a commit as the user, with the hosting's checks on (crate::hosted)
        return crate::hosted::delete_path(&context, root, hosted, parameters);
    }
    let _authz = ec.disable_authz();
    let resolved = context.resolve(root, &text(parameters, "path"))?;
    if resolved.relative.is_empty() {
        return Err(LibError::new("a root is not deleted from here"));
    }
    let mut out = Parameters::new();
    out.insert("reload".into(), remove_path(&context, root, &resolved, None, None)?);
    Ok(out)
}

/// Delete the entry `resolved` names: a directory with all that is in it, and of a symlink the link alone.
pub(crate) fn delete_entry(resolved: &confine::Resolved) -> std::io::Result<()> {
    if std::fs::symlink_metadata(&resolved.entry)?.is_dir() {
        std::fs::remove_dir_all(&resolved.entry)
    } else {
        // a link to a directory is a directory of its own kind on Windows
        std::fs::remove_file(&resolved.entry).or_else(|err| std::fs::remove_dir(&resolved.entry).map_err(|_| err))
    }
}

/// `path` removed (a directory with all in it), with its audit row (`detail`, as a save's) and the reload that takes it
/// out of the running server and the index. `base` is the hash the file must still have. Out: the reload's report.
///
/// # Errors
///
/// Returns an error when it may not be written, is no longer at `base`, or cannot be removed.
pub(crate) fn remove_path(
    context: &Context,
    root: &Root,
    resolved: &confine::Resolved,
    base: Option<&str>,
    detail: Option<serde_json::Value>,
) -> Result<Value, LibError> {
    context.may_take(root, resolved)?;
    unfenced(moqui_core::entity::fence::Effect::Resource, &resolved.relative)?;
    let before = std::fs::read(&resolved.path).ok().map(|bytes| sha256(&bytes));
    if base.is_some() && before.as_deref() != base {
        return Err(LibError::new("it changed meanwhile, so it was not deleted"));
    }
    context.confirm_conf(root, resolved)?;
    delete_entry(resolved).map_err(|err| LibError::new(format!("{}: {err}", resolved.relative)))?;
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_DELETE",
            root: &root.id,
            path: &resolved.relative,
            hash_before: before.as_deref(),
            detail,
            ..Write::default()
        },
    );
    let report = moqui_devkit::reload_paths(&context.factory, std::slice::from_ref(&resolved.path));
    Ok(json_value(&report))
}

/// The files of a root a search or Go to file reads: what git tracks and the untracked files it does not ignore, or a
/// walk of a plain root that leaves out hidden directories and build output.
pub(crate) fn root_files(context: &Context, root: &Root, limit: usize) -> Vec<String> {
    root_files_where(context, root, limit, &|_| true).0
}

/// [`root_files`] that `keep` takes (a search's path filter, before the cap), at most `limit`, and whether there were
/// more.
pub(crate) fn root_files_where(
    context: &Context,
    root: &Root,
    limit: usize,
    keep: &dyn Fn(&str) -> bool,
) -> (Vec<String>, bool) {
    if root.kind == RootKind::Git {
        if let Ok(out) = context.git().read(
            &root.path,
            &["ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        ) {
            let mut files: Vec<String> = out
                .split('\0')
                .filter(|path| !path.is_empty() && keep(path))
                .take(limit.saturating_add(1))
                .map(str::to_string)
                .collect();
            let more = files.len() > limit;
            files.truncate(limit);
            return (files, more);
        }
    }
    let mut files = Vec::new();
    let mut stack = vec![(root.path.clone(), String::new())];
    while let Some((dir, relative)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = entry.file_type();
            if name.starts_with('.')
                || name == "target"
                || name == "node_modules"
                || kind.as_ref().is_ok_and(std::fs::FileType::is_symlink)
            {
                continue;
            }
            let path = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            if kind.is_ok_and(|kind| kind.is_dir()) {
                // not into a directory the dev-aide does not open (the runtime's database, logs)
                if context.resolve(root, &path).is_ok() {
                    stack.push((entry.path(), path));
                }
            } else if keep(&path) {
                if files.len() >= limit {
                    return (files, true);
                }
                files.push(path);
            }
        }
    }
    files.sort();
    (files, false)
}

/// `find#Files`: every file of a root, for Go to file (the client filters).
fn find_files(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = context.root(&text(parameters, "rootId"))?;
    if let Some(hosted) = &root.hosted_branch {
        return Ok(crate::hosted::find_files(hosted));
    }
    let files = root_files(&context, root, 50_000);
    let mut out = Parameters::new();
    out.insert("files".into(), json_value(&files));
    Ok(out)
}

/// The most bytes of `git grep`'s output a search reads.
const GREP_MAX_BYTES: usize = 1 << 20;

/// `search#Files`: lines matching `query` (text, or a regular expression with `regex`), at most 500: a text with `git
/// grep` in a repository (its .gitignore respected); a regular expression, and any query in a plain root, by Rust's
/// regex over the root's files (what git tracks and the untracked ones it does not ignore), as Replace across files
/// reads it, each file up to `max-edit-bytes`.
fn search_files(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = context.root(&text(parameters, "rootId"))?;
    let query = text(parameters, "query");
    if query.is_empty() {
        return Err(LibError::new("nothing to search for"));
    }
    if query.len() > crate::replace::MAX_QUERY_BYTES {
        return Err(LibError::new(format!(
            "the text to find is over {} bytes",
            crate::replace::MAX_QUERY_BYTES
        )));
    }
    let (results, truncated) = search_root(
        &context,
        root,
        &Search {
            query: &query,
            regex: flag(parameters, "regex"),
            case: flag(parameters, "caseSensitive"),
            filter: &text(parameters, "pathFilter"),
        },
    )?;
    let mut out = Parameters::new();
    out.insert("truncated".into(), Value::Bool(truncated));
    out.insert("results".into(), json_value(&results));
    Ok(out)
}

/// What a search of a root's files looks for.
pub(crate) struct Search<'a> {
    pub query: &'a str,
    pub regex: bool,
    pub case: bool,
    /// The paths to search in: part of a path, or empty for all.
    pub filter: &'a str,
}

/// The lines of `root`'s files a search finds, each `{path, line, text}`, at most 500, and whether there are more; what
/// `search#Files` and an agent's `source` answer.
pub(crate) fn search_root(
    context: &Context,
    root: &Root,
    search: &Search<'_>,
) -> Result<(Vec<serde_json::Value>, bool), LibError> {
    const LIMIT: usize = 500;
    let Search {
        query,
        regex,
        case,
        filter,
    } = *search;
    let mut results = Vec::new();
    // text through git grep; a regular expression by Rust's, as Replace across files reads it, so the two agree
    let truncated;
    if let Some(hosted) = &root.hosted_branch {
        // a hosted root through the hosting's reads, with the same matcher and the scan's budgets (crate::hosted)
        let matcher = crate::replace::compile(query, regex, case).map_err(LibError::new)?;
        truncated = crate::hosted::search_files(context, hosted, &matcher, filter, LIMIT, &mut results);
    } else if root.kind == RootKind::Git && !regex {
        let mut args = vec!["grep", "-n", "-I", "--no-color", "-z", "--untracked", "-F"];
        if !case {
            args.push("-i");
        }
        args.extend(["-e", query, "--"]);
        if !filter.is_empty() {
            args.push(filter);
        }
        // the first lines only: git stops at its closed pipe, not reading the rest of the root
        let (output, capped) = context.git().read_capped(&root.path, &args, GREP_MAX_BYTES)?;
        // exit 1 is "no match"; a cut output ends at the broken pipe
        if !capped && output.code != Some(0) && output.code != Some(1) {
            return Err(LibError::new(format!("git grep: {}", output.stderr.trim())));
        }
        truncated = capped;
        let mut lines: Vec<&str> = output.stdout.lines().collect();
        if capped {
            // the last line may be part of one
            lines.pop();
        }
        for line in lines.into_iter().take(LIMIT) {
            let mut parts = line.splitn(3, '\0');
            if let (Some(path), Some(number), Some(text)) = (parts.next(), parts.next(), parts.next()) {
                // what an open would refuse is not shown: the runtime's denied files, its conf below the full tier
                if context.resolve(root, path).is_err() {
                    continue;
                }
                results.push(
                    serde_json::json!({ "path": path, "line": number.parse::<u64>().unwrap_or(0), "text": text }),
                );
            }
        }
    } else {
        // over the whole text, as Replace across files matches (`\n` across lines), answered by line
        let matcher = crate::replace::compile(query, regex, case).map_err(LibError::new)?;
        truncated = crate::replace::scan_files(context, root, filter, &mut |file| {
            for (line, text) in crate::replace::matched_lines(&matcher, file.body, LIMIT - results.len()) {
                results.push(serde_json::json!({ "path": file.relative, "line": line, "text": text }));
            }
            results.len() < LIMIT
        });
    }
    let truncated = truncated || results.len() >= LIMIT;
    Ok((results, truncated))
}

/// `check#File`: the problems of a file's text (an editor's buffer), as the save would find them: the XML checks, and
/// for a file of a HEMP set its HEMP checks (plans/archive/Dev-HEMP.md §8), its links over the index's rows only while
/// the text is the file's on disk (the rows hold what was saved, not the buffer).
fn check_file(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = context.root(&text(parameters, "rootId"))?;
    if root.hosted_branch.is_some() {
        return crate::hosted::check_file(&context, parameters);
    }
    let resolved = context.resolve(root, &text(parameters, "path"))?;
    let content = text(parameters, "text");
    let mut problems = if resolved.relative.ends_with(".xml") {
        moqui_devkit::check::check_text(&context.factory, &resolved.path, &content)
    } else {
        Vec::new()
    };
    // a worktree is not loaded, so the rows never hold its files
    let indexed = root.worktree_of.is_none()
        && std::fs::read(&resolved.path)
            .ok()
            .and_then(|bytes| decode(&bytes))
            .is_some_and(|(disk, _)| disk.replace("\r\n", "\n") == content.replace("\r\n", "\n"));
    problems.extend(hemp_problems(&context, root, &resolved, &content, indexed));
    let mut out = Parameters::new();
    out.insert("problems".into(), json_value(&problems));
    Ok(out)
}

/// `set#UpstreamEdits`: a full-tier user's "Allow editing upstream components" (D17).
fn set_upstream_edits(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let _context = Context::of(ec, Tier::Full)?;
    let on = flag(parameters, "enabled");
    moqui_core::user::set_preference(UPSTREAM_EDITS, Some(if on { "true" } else { "false" }))?;
    if on {
        tracing::warn!(
            "Dev AIDE: user {} turned on editing upstream components",
            moqui_core::user::current_username().ok().flatten().unwrap_or_default()
        );
    }
    let mut out = Parameters::new();
    out.insert("upstreamEdits".into(), Value::Bool(on));
    Ok(out)
}

/// `set#Setting`: an instance-wide setting of Settings (siteComponents, networkGit), for the full tier; network git in
/// shared mode is for admins. It asks a person for a recent sign-in, as each setting of the instance does.
fn set_setting(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let _authz = ec.disable_authz();
    let name = text(parameters, "settingName");
    if !matches!(name.as_str(), "siteComponents" | "networkGit") {
        return Err(LibError::new(format!("{name} is not a Dev AIDE setting")));
    }
    if name == "networkGit" && !moqui_core::user::is_in_group("ADMIN").unwrap_or(false) {
        return Err(LibError::new(
            "Network git on a shared dev server is enabled by an admin",
        ));
    }
    if context.asks {
        moqui_core::service::assert_person_confirmed()?;
    }
    let value = text(parameters, "settingValue");
    let facade = ec.factory().entity().ok_or_else(|| LibError::new("no entity facade"))?;
    crate::settings::store(&facade, &name, value.trim())?;
    tracing::info!(
        "Dev AIDE setting {name} set to {} by {}",
        value.trim(),
        moqui_core::user::current_username().ok().flatten().unwrap_or_default()
    );
    Ok(Parameters::new())
}

const CREDENTIAL: &str = "moqui.dev.DevAideCredential";

fn require_admin(what: &str) -> Result<(), LibError> {
    if moqui_core::user::is_in_group("ADMIN").unwrap_or(false) {
        Ok(())
    } else {
        Err(LibError::new(format!("{what} is set by an admin")))
    }
}

/// `get#Credentials`: the shared server's stored tokens (D19), without the tokens: each one's root, user and user name.
fn get_credentials(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    require_admin("A git token")?;
    let _authz = ec.disable_authz();
    let rows = context.facade.find(CREDENTIAL)?.order_by("rootId", false).list()?;
    let field = |row: &moqui_core::entity::EntityValue, name: &str| {
        row.get(name)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };
    let credentials: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            let root = field(row, "rootId");
            serde_json::json!({
                "credentialId": field(row, "credentialId"),
                "rootId": root,
                "rootLabel": roots::find(&context.roots, &root).map_or_else(|| root.clone(), |root| root.label.clone()),
                "userId": field(row, "userId"),
                "username": field(row, "username"),
                "urlPrefix": field(row, "urlPrefix"),
            })
        })
        .collect();
    let mut out = Parameters::new();
    out.insert("credentials".into(), json_value(&credentials));
    Ok(out)
}

/// `store#Credential`: a root's deploy token (no `userId`) or a user's HTTPS token for it, kept encrypted; one per root
/// and user, replaced when stored again. An admin's.
fn store_credential(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    require_admin("A git token")?;
    let _authz = ec.disable_authz();
    let found = context.root(&text(parameters, "rootId"))?;
    let root = found.id.clone();
    let user_id = text(parameters, "userId");
    let token = text(parameters, "token");
    if token.trim().is_empty() {
        return Err(LibError::new("a token is required"));
    }
    // the remote the token is for: git hands it to that scheme, host and port only
    let remote = Some(text(parameters, "remoteUrl"))
        .filter(|url| !url.trim().is_empty())
        .or_else(|| {
            context
                .git()
                .read(&found.path, &["remote", "get-url", "origin"])
                .ok()
                .map(|url| url.trim().to_string())
        })
        .unwrap_or_default();
    let url_prefix = crate::vcs::url_prefix(&remote).ok_or_else(|| {
        LibError::new(format!(
            "a token is for an https remote; {} has none ({}): give the remote's URL",
            found.label,
            crate::vcs::hide_logins(&remote)
        ))
    })?;
    let mut find = context.facade.find(CREDENTIAL)?.eq("rootId", Value::string(&root));
    find = if user_id.is_empty() {
        find.eq("userId", Value::Null)
    } else {
        find.eq("userId", Value::string(&user_id))
    };
    for old in find.list()?.iter() {
        old.delete(&context.facade)?;
    }
    let mut row = context.facade.make_value(CREDENTIAL)?;
    row.set_sequenced_id_primary(&context.facade)?;
    row.set("rootId", Value::string(&root));
    if !user_id.is_empty() {
        row.set("userId", Value::string(&user_id));
    }
    row.set("username", Value::string(text(parameters, "username").trim()));
    row.set("token", Value::string(token.trim()));
    row.set("urlPrefix", Value::string(&url_prefix));
    row.create(&context.facade)?;
    tracing::info!(
        "Dev AIDE git token for {root}{} stored by {}",
        if user_id.is_empty() {
            String::new()
        } else {
            format!(" and user {user_id}")
        },
        moqui_core::user::current_username().ok().flatten().unwrap_or_default()
    );
    Ok(Parameters::new())
}

/// `delete#Credential`: a stored token, by its id. An admin's.
fn delete_credential(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    require_admin("A git token")?;
    let _authz = ec.disable_authz();
    let found = context
        .facade
        .find(CREDENTIAL)?
        .eq("credentialId", Value::string(text(parameters, "credentialId")))
        .one()?;
    if let Some(row) = found {
        row.delete(&context.facade)?;
    }
    Ok(Parameters::new())
}

/// `store#Root`: a root of Settings by its location: a directory to add, or the label, read only flag and publish branch
/// of a discovered one.
fn store_root(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let _authz = ec.disable_authz();
    let location = PathBuf::from(text(parameters, "location"));
    let location = location
        .canonicalize()
        .map_err(|err| LibError::new(format!("{}: {err}", location.display())))?;
    if !location.is_dir() {
        return Err(LibError::new(format!("{} is not a directory", location.display())));
    }
    if let Some(denied) = confine::denied_place(&location, context.factory.runtime_dir()) {
        return Err(LibError::new(format!("runtime/{denied} is not a root")));
    }
    // a directory elsewhere on the host (`/`, a home directory) is an admin's to add: every tier reads a root
    let roots: Vec<&Path> = context.roots.iter().map(|root| root.path.as_path()).collect();
    if !confine::root_location_open(&location, context.factory.runtime_dir(), &roots) {
        require_admin("A root outside the runtime and the repositories")?;
    }
    // nor a root in build output under a root's target, which that root does not open, unless it is the loaded runtime
    // or a loaded component ([`confine::in_build_output`])
    let components = context.factory.components();
    let loaded: Vec<&Path> = components
        .iter()
        .map(|component| component.location.as_path())
        .collect();
    if confine::in_build_output(&location, context.factory.runtime_dir(), &loaded, &roots) {
        return Err(LibError::new(format!(
            "{} is a build output (target), not a root",
            location.display()
        )));
    }
    let mut row = match roots::root_row(&context.facade, &location) {
        Some(row) => row,
        None => {
            let mut row = context.facade.make_value(roots::ROOT_ENTITY)?;
            row.set_sequenced_id_primary(&context.facade)?;
            row.set("location", Value::string(location.display().to_string()));
            row
        }
    };
    for field in ["label", "publishBranch"] {
        if parameters.contains_key(field) {
            row.set(field, Value::string(text(parameters, field).trim()));
        }
    }
    // a form showing the boxes sends none for one left unticked (flagsShown): off; another caller's flag not sent is kept
    let shown = flag(parameters, "flagsShown");
    for field in ["readOnly", "developed", "publishBranchRequired"] {
        if shown || parameters.contains_key(field) {
            let stored = row
                .get(field)
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default();
            // the form's box left as the default shows it is no choice: stored, it would give the extend tier the root
            // (Root::developed_set), or keep it from a later change of the default
            if field == "developed"
                && shown
                && stored.is_empty()
                && flag(parameters, field) == context.settings.developed_default
            {
                continue;
            }
            row.set(field, Value::string(if flag(parameters, field) { "Y" } else { "N" }));
        }
    }
    // whose instructions the agents follow is an administrator's to say; the same value sent again changes nothing
    if parameters.contains_key("instructionsTrusted") {
        let trusted = match text(parameters, "instructionsTrusted").trim() {
            "Y" | "true" => "Y",
            "N" | "false" => "N",
            _ => "",
        };
        let stored = row
            .get("instructionsTrusted")
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default();
        if trusted != stored {
            require_admin("Whether a root's AGENTS.md is followed")?;
            row.set("instructionsTrusted", Value::string(trusted));
        }
    }
    row.create_or_update(&context.facade)?;
    let mut out = Parameters::new();
    out.insert("rootId".into(), row.get("rootId").cloned().unwrap_or(Value::Null));
    Ok(out)
}

/// `delete#Root`: a root row of Settings (a discovered root stays, with its defaults).
fn delete_root(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let _authz = ec.disable_authz();
    let location = PathBuf::from(text(parameters, "location"));
    let location = location.canonicalize().unwrap_or(location);
    crate::worktree::forget(&context, &location)?;
    Ok(Parameters::new())
}

/// The component names of the comma separated `dependsOn`, each of which goes into `component.xml` as an attribute value.
fn depends_of(parameters: &Parameters) -> Result<Vec<String>, LibError> {
    let depends: Vec<String> = text(parameters, "dependsOn")
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    match depends.iter().find(|depend| !template::valid_name(depend)) {
        Some(bad) => Err(LibError::new(format!("{bad} is not a component name"))),
        None => Ok(depends),
    }
}

/// Why a new component, which loads on every instance unless `dev_only`, may not depend on `depends`: startup leaves out a
/// component whose dependency is not loaded, and one that loads on every instance whose dependency loads only on some
/// (`moqui_core::context::component`). Refused before anything is written, rather than found missing after the restart
/// (plans/ui-review-dev-aide-workspace.md DEVW-UI-001).
fn dependency_refusal(
    loaded: &[moqui_core::context::ComponentInfo],
    depends: &[String],
    dev_only: bool,
) -> Option<String> {
    depends.iter().find_map(
        |depend| match loaded.iter().find(|component| &component.name == depend) {
            None => Some(format!(
                "{depend} is not a component this instance loads, so the new one would not load: depend on one it loads"
            )),
            Some(component) if component.is_restricted() && !dev_only => Some(format!(
                "{depend} loads only on {} instances and the new component loads on others too, so it would not load \
                 there: depend on a component that loads on every instance",
                component.purposes.join(", ")
            )),
            Some(_) => None,
        },
    )
}

/// `create#SiteComponent`: a component the site owns, from the dev-aide's Site template (plans/archive/design-dev-aide.md 12), in
/// runtime/components/addon/<name> with a git repository of its own; the site component when none is set. With `load` it is
/// loaded as [`create_component`]'s is.
fn create_site_component(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let _authz = ec.disable_authz();
    let name = text(parameters, "componentName");
    if !template::valid_name(&name) {
        return Err(LibError::new(
            "a component name starts with a letter and has letters, digits, - and _",
        ));
    }
    let depends = depends_of(parameters)?;
    if let Some(refusal) = dependency_refusal(&context.factory.components(), &depends, false) {
        return Err(LibError::new(refusal));
    }
    let remote = remote_of(parameters)?;
    let target =
        moqui_core::context::layout::set_dir(context.factory.runtime_dir(), moqui_core::context::layout::Set::Addon)
            .join(&name);
    if target.exists() {
        return Err(LibError::new(format!("{} is there already", target.display())));
    }
    let site_template = context
        .factory
        .components()
        .iter()
        .find(|component| component.name == "dev-aide")
        .map(|component| component.location.join("template/site"))
        .ok_or_else(|| LibError::new("the dev-aide component is not loaded"))?;
    let class = crate::site::class_of(&name);
    let depends_xml: String = depends
        .iter()
        .map(|depend| format!("\n    <depends-on name=\"{depend}\"/>"))
        .collect();
    template::copy_template(
        &site_template,
        &target,
        &|text: &str| {
            text.replace("@component@", &name)
                .replace("@Class@", &class)
                .replace("@depends@", &depends_xml)
        },
        &|file_name: &str| file_name.replace("Site", &class),
    )?;
    let remote_added = init_repository(&context, &target, remote.as_deref());
    let mut out = placed_answer(&context, &target, flag(parameters, "load"));
    if context.settings.site_components.is_empty() {
        crate::settings::store(&context.facade, "siteComponents", &name)?;
    }
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_CREATE",
            root: "component",
            path: &name,
            detail: Some(serde_json::json!({ "template": "site",
                "remote": remote_added.then_some(remote.as_deref()).flatten() })),
            ..Write::default()
        },
    );
    if !flag(&out, "loaded") {
        note_not_loaded(&context, &target, &name);
    }
    out.insert("remoteAdded".into(), Value::Bool(remote_added));
    Ok(out)
}

/// What the answer of a component made at `target` says of where it is and of its load ([`crate::repos::load_made`] with
/// `load`, else [`crate::repos::offer_load`]): `restart` until it is loaded, by a load or by a restart.
fn placed_answer(context: &Context, target: &Path, load: bool) -> Parameters {
    let mut out = Parameters::new();
    out.insert("location".into(), Value::string(target.display().to_string()));
    if load {
        crate::repos::load_made(context, target, &mut out);
    } else {
        crate::repos::offer_load(context, target, &mut out);
        out.insert("loaded".into(), Value::Bool(false));
        out.insert("restart".into(), Value::Bool(true));
    }
    out
}

/// Tell the Overview of the component `name` made at `target` and not loaded: no reload sees it, so it takes a restart, or
/// a load, which takes the note back.
fn note_not_loaded(context: &Context, target: &Path, name: &str) {
    moqui_devkit::note_restart(
        &context.factory,
        &target.join("component.xml"),
        Some(name),
        "new component, not loaded: load it in Repositories, or restart",
    );
}

/// `create#Component`: a component from the component template, `runtime/components/dev/template` (its README), in
/// runtime/components/addon/<name>, or runtime/components/dev/<name> with `dev` (always for a dev tool), with a git
/// repository of its own and an optional `origin`: an App with its screens and REST API, or one of them (`part`), or
/// another kind (`kind`: data, native, theme, skills, dev-tool), depending on `dependsOn`. `./moq component-create` makes
/// the same. With `load` it is loaded on this server at once, a native one left for the restart after its rebuild; without,
/// it waits for a load or a restart.
fn create_component(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let _authz = ec.disable_authz();
    let name = text(parameters, "componentName");
    if !template::valid_name(&name) {
        return Err(LibError::new(
            "a component name starts with a letter and has letters, digits, - and _",
        ));
    }
    let kind = template::Kind::of(&text(parameters, "kind"), &text(parameters, "part")).ok_or_else(|| {
        LibError::new("the kind is app (with the part all, screens or rest), data, native, theme, skills or dev-tool")
    })?;
    let remote = remote_of(parameters)?;
    let runtime = context.factory.runtime_dir();
    // a dev tool loads only on dev instances: in runtime/components/dev wherever it was asked for
    let set = if kind.dev_only() {
        if flag(parameters, "test") {
            return Err(LibError::new(
                "a dev tool goes in runtime/components/dev, not the test set",
            ));
        }
        moqui_core::context::layout::Set::Dev
    } else {
        placed_set(parameters)
    };
    let target = moqui_core::context::layout::set_dir(runtime, set).join(&name);
    if target.exists() {
        return Err(LibError::new(format!("{} is there already", target.display())));
    }
    // its package another component's, or a theme on a webroot path: moq's template_name_refusal refuses the same
    if let Some(components) = target.parent().and_then(Path::parent) {
        if let Some(why) = template::name_refusal(components, &name, kind) {
            return Err(LibError::new(why));
        }
    }
    let depends = depends_of(parameters)?;
    let dev_only = set == moqui_core::context::layout::Set::Dev;
    if let Some(refusal) = dependency_refusal(&context.factory.components(), &depends, dev_only) {
        return Err(LibError::new(refusal));
    }
    let source = moqui_core::context::layout::set_dir(runtime, moqui_core::context::layout::Set::Dev).join("template");
    if !source.join("component.xml").is_file() {
        return Err(LibError::new(format!(
            "the component template, {}, is not there",
            source.display()
        )));
    }
    if let Err(err) = template::create(&source, &target, &name, kind, &depends) {
        // a component half made would load at the next start
        let _ = std::fs::remove_dir_all(&target);
        return Err(err);
    }
    let remote_added = init_repository(&context, &target, remote.as_deref());
    let mut out = placed_answer(&context, &target, flag(parameters, "load"));
    let part = match kind {
        template::Kind::App(part) => part.name(),
        _ => "",
    };
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_CREATE",
            root: set.dir_name(),
            path: &name,
            detail: Some(
                serde_json::json!({ "template": "template", "kind": kind.name(), "part": part,
                "remote": remote_added.then_some(remote.as_deref()).flatten() }),
            ),
            ..Write::default()
        },
    );
    if kind == template::Kind::Native {
        moqui_devkit::note_rebuild(
            &context.factory,
            &target.join("Cargo.toml"),
            Some(&name),
            "new native component: it loads after a rebuild (./moq build) and a restart",
        );
    } else if !flag(&out, "loaded") {
        note_not_loaded(&context, &target, &name);
    }
    out.insert("rebuild".into(), Value::Bool(kind == template::Kind::Native));
    out.insert("remoteAdded".into(), Value::Bool(remote_added));
    Ok(out)
}

/// The `gitRemote` a new component's repository starts with, checked ([`crate::vcs::checked_remote`]); none when empty.
fn remote_of(parameters: &Parameters) -> Result<Option<String>, LibError> {
    let remote = text(parameters, "gitRemote");
    if remote.trim().is_empty() {
        Ok(None)
    } else {
        crate::vcs::checked_remote(&remote).map(Some)
    }
}

/// A git repository in a new component's `target`, with `remote` as its `origin`; whether the remote was added. A
/// failure is logged and the component stays, as a component without a repository is still a component.
fn init_repository(context: &Context, target: &Path, remote: Option<&str>) -> bool {
    let git = context.git();
    if !git.available() {
        if remote.is_some() {
            tracing::warn!("{}: no git, so no repository and no remote", target.display());
        }
        return false;
    }
    if let Err(err) = git
        .run(target, git::Mode::Write, &["init", "-q"], &[], None)
        .and_then(|output| output.checked("init"))
    {
        tracing::warn!("git init in {}: {err}", target.display());
        return false;
    }
    let Some(remote) = remote else {
        return false;
    };
    match git
        .run(
            target,
            git::Mode::Write,
            &["remote", "add", "--", "origin", remote],
            &[],
            None,
        )
        .and_then(|output| output.checked("remote add"))
    {
        Ok(_) => true,
        Err(err) => {
            tracing::warn!("git remote add origin in {}: {err}", target.display());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding_and_line_endings() {
        assert_eq!(decode(b"\xEF\xBB\xBF<a/>"), Some(("<a/>".to_string(), true)));
        assert_eq!(decode(b"<a/>"), Some(("<a/>".to_string(), false)));
        assert_eq!(decode(b"\x89PNG\0"), None);
        assert_eq!(decode(&[0xff, 0xfe, 0x41]), None);
        assert!(crlf("a\r\nb\r\nc\n"));
        assert!(!crlf("a\nb\r\nc\n"));
        assert!(!crlf("one line"));
        assert_eq!(crate::site::class_of("my-site"), "MySite");
        assert_eq!(crate::site::class_of("acme_corp"), "AcmeCorp");
        assert_eq!(sha256(b"").len(), 64);
    }

    /// A person is asked before conf the server runs with is written, wherever it is; not about another file, nor in a
    /// worktree, which is not loaded; an agent's session is not asked.
    #[test]
    fn a_person_who_writes_conf_is_asked() {
        let dir = std::env::temp_dir().join(format!("dev-aide-conf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut root = Context::root_at("r", &dir);
        let (ec, mut context) = Context::of_roots(vec![root.clone()]);
        let _entered = ec.enter();
        let asked = |context: &Context, root: &Root, path: &str| {
            context
                .confirm_conf(root, &context.resolve(root, path).unwrap())
                .is_err()
        };
        assert!(!asked(&context, &root, "shop/MoquiConf.xml"), "an agent's session");
        context.asks = true;
        assert!(asked(&context, &root, "shop/MoquiConf.xml"));
        assert!(!asked(&context, &root, "shop/component.xml"));
        assert!(!asked(&context, &root, "shop"), "a directory without one");
        std::fs::create_dir_all(dir.join("shop")).unwrap();
        std::fs::write(dir.join("shop/MoquiConf.xml"), "<moqui-conf/>").unwrap();
        assert!(asked(&context, &root, "shop"), "a component's directory");
        root.worktree_of = Some("main".into());
        assert!(!asked(&context, &root, "shop/MoquiConf.xml"), "a worktree");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn first_segments_under_a_directory() {
        let listing = "a.txt\0mixed/a.txt\0mixed/deep/c.xml\0runtime/conf/x.xml\0";
        let top = first_segments(listing, "");
        assert_eq!(top.len(), 3);
        assert!(top.contains("a.txt") && top.contains("mixed") && top.contains("runtime"));
        let mixed = first_segments(listing, "mixed");
        assert_eq!(mixed.len(), 2);
        assert!(mixed.contains("a.txt") && mixed.contains("deep"));
        assert!(first_segments("", "mixed").is_empty());
    }

    /// The reload log's place of a file: the deepest root it is in and its path there; a file in no root keeps its path.
    #[test]
    fn a_reloaded_file_is_placed_in_its_deepest_root() {
        let root = |id: &str, path: &str| Root {
            id: id.into(),
            label: id.into(),
            path: PathBuf::from(path),
            kind: RootKind::Plain,
            components: Vec::new(),
            upstream: true,
            read_only: false,
            developed: false,
            developed_set: false,
            publish_branch: None,
            publish_branch_required: false,
            hosted: None,
            worktree_of: None,
            conversation_id: None,
            worktree_user_id: None,
            discovered: false,
            instructions_trusted: None,
            hosted_branch: None,
        };
        let roots = vec![
            root("repo", "/w/repo"),
            root("site", "/w/repo/runtime/components/addon/site"),
        ];
        let (found, path) = reload_place(&roots, "/w/repo/runtime/components/addon/site/screen/Site.xml");
        assert_eq!(found.map(|root| root.id.as_str()), Some("site"));
        assert_eq!(path, "screen/Site.xml");
        let (found, path) = reload_place(&roots, "/w/repo/runtime/conf/x.xml");
        assert_eq!(found.map(|root| root.id.as_str()), Some("repo"));
        assert_eq!(path, "runtime/conf/x.xml");
        let (found, path) = reload_place(&roots, "/elsewhere/a.xml");
        assert!(found.is_none());
        assert_eq!(path, "/elsewhere/a.xml");
    }

    /// A scratch git repository: a folder with a tracked file and an ignored one (as runtime/ with its tracked conf and
    /// ignored log/) is not ignored, a folder with only ignored files is, and inside the first the ignored file is.
    #[test]
    fn a_folder_holding_tracked_files_is_not_ignored() {
        let setup = |dir: &Path, args: &[&str]| {
            std::process::Command::new("git")
                .args(["-c", "user.name=Spec", "-c", "user.email=spec@example.com"])
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .is_ok_and(|output| output.status.success())
        };
        let dir = std::env::temp_dir().join(format!("dev-aide-ignored-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mixed")).unwrap();
        std::fs::create_dir_all(dir.join("junk")).unwrap();
        if !setup(&dir, &["init", "-q"]) {
            let _ = std::fs::remove_dir_all(&dir);
            return; // no git here
        }
        std::fs::write(dir.join(".gitignore"), "*.log\njunk/\n").unwrap();
        std::fs::write(dir.join("mixed/a.txt"), "tracked\n").unwrap();
        std::fs::write(dir.join("mixed/b.log"), "ignored\n").unwrap();
        std::fs::write(dir.join("junk/c.txt"), "ignored\n").unwrap();
        assert!(setup(&dir, &["add", "."]));
        assert!(setup(&dir, &["commit", "-q", "-m", "first"]));
        let root = Root {
            id: "scratch".into(),
            label: "scratch".into(),
            path: dir.clone(),
            kind: RootKind::Git,
            components: Vec::new(),
            upstream: true,
            read_only: false,
            developed: false,
            developed_set: false,
            publish_branch: None,
            publish_branch_required: false,
            hosted: None,
            worktree_of: None,
            conversation_id: None,
            worktree_user_id: None,
            discovered: false,
            instructions_trusted: None,
            hosted_branch: None,
        };
        let git = Git {
            command: "git".into(),
            read_timeout: std::time::Duration::from_secs(30),
            network_timeout: std::time::Duration::from_secs(30),
            write_timeout: std::time::Duration::from_secs(30),
        };
        let ignored = |entries: &[serde_json::Value], name: &str| {
            entries
                .iter()
                .find(|entry| entry["name"] == name)
                .unwrap_or_else(|| panic!("no {name} in {entries:?}"))["ignored"]
                .as_bool()
                .unwrap()
        };
        let top = directory_entries(&git, &root, "", &dir).unwrap();
        let inside = directory_entries(&git, &root, "mixed", &dir.join("mixed")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!ignored(&top, "mixed"), "{top:?}");
        assert!(ignored(&top, "junk"), "{top:?}");
        assert!(!ignored(&top, ".gitignore"));
        assert!(!ignored(&inside, "a.txt"));
        assert!(ignored(&inside, "b.log"), "{inside:?}");
    }

    /// DEVW-UI-001: a site loads on every instance, so it extends only loaded components that do too; a component of the
    /// dev set may depend on another that loads only on dev.
    #[test]
    fn a_site_extends_only_loaded_components_that_load_on_every_instance() {
        let component = |name: &str, purposes: &[&str]| moqui_core::context::ComponentInfo {
            name: name.to_string(),
            version: String::new(),
            location: std::path::PathBuf::new(),
            depends_on: Vec::new(),
            purposes: purposes.iter().map(|purpose| (*purpose).to_string()).collect(),
        };
        let loaded = [component("tools", &[]), component("example", &["dev"])];
        let depends = |names: &[&str]| names.iter().map(|name| (*name).to_string()).collect::<Vec<_>>();
        assert_eq!(dependency_refusal(&loaded, &depends(&["tools"]), false), None);
        assert_eq!(dependency_refusal(&loaded, &[], false), None);
        let dev_only = dependency_refusal(&loaded, &depends(&["tools", "example"]), false).unwrap();
        assert!(
            dev_only.starts_with("example loads only on dev instances"),
            "{dev_only}"
        );
        assert_eq!(
            dependency_refusal(&loaded, &depends(&["example"]), true),
            None,
            "a dev component's"
        );
        let missing = dependency_refusal(&loaded, &depends(&["absent"]), true).unwrap();
        assert!(
            missing.starts_with("absent is not a component this instance loads"),
            "{missing}"
        );
    }
}
