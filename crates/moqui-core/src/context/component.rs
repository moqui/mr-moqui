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

//! Component directories. `depends-on` is one insertion pass.
//!
//! A component may load only on some instance purposes (plans/archive/design-dev-aide.md 3.1): `purpose` on a `component-dir`
//! restricts every component found in it, and `purpose` on a `component` element or a `component.xml` root restricts
//! that component. Marks one inside the other all hold: an inner one narrows an outer one and never widens it. On another
//! purpose the component is left out with a WARN naming it. A component that loads on every purpose may not depend on a restricted one, and one whose `depends-on` names a component that is not there is left
//! out with an error; the others load.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use moqui_lib::env;
use moqui_lib::node::MNode;
use moqui_lib::vfs;

use super::Error;

#[derive(Clone, Debug)]
pub struct ComponentInfo {
    pub name: String,
    pub version: String,
    pub location: PathBuf,
    pub depends_on: Vec<String>,
    /// The instance purposes this component loads on (`dev`); empty for every purpose.
    pub purposes: Vec<String>,
}

impl ComponentInfo {
    /// Whether this component loads only on some instance purposes.
    #[must_use]
    pub fn is_restricted(&self) -> bool {
        !self.purposes.is_empty()
    }
}

/// Component entity directories in load order, excluding the framework model already loaded by the facade.
pub fn component_entity_dirs(factory: &super::ExecutionContextFactory) -> Vec<PathBuf> {
    component_entity_dirs_of(factory.framework_component_dir(), &factory.components())
}

/// [`component_entity_dirs`] of `components`: a set about to be put in place (plans/archive/Component-Deploy.md).
pub fn component_entity_dirs_of(framework_component_dir: &Path, components: &[ComponentInfo]) -> Vec<PathBuf> {
    components
        .iter()
        .filter(|info| !same_directory(&info.location, framework_component_dir))
        .map(|info| info.location.join("entity"))
        .filter(|dir| vfs::is_dir(dir))
        .collect()
}

/// What a discovery finds, in the log: INFO at a boot, DEBUG on a running server, where a page that lists the components
/// asks each time it is shown.
macro_rules! found_log {
    ($discovery:expr, $($message:tt)*) => {
        if $discovery.unread.is_some() {
            tracing::debug!($($message)*)
        } else {
            tracing::info!($($message)*)
        }
    };
}

/// What discovery needs besides the conf: the instance purpose the boot will set, which components and directories
/// with a `purpose` are checked against.
struct Discovery<'a> {
    framework_dir: &'a Path,
    purpose: String,
    /// The components in a component directory left out because their `component.xml` could not be read, each named
    /// with why. `None` where one ends the discovery with its error: a boot.
    unread: Option<RefCell<Vec<String>>>,
}

/// The components a factory booted on these directories loads, in load order, without booting it: the merged conf's
/// component list, on the instance purpose the boot would set (a `dev` component loads only on a dev instance). `moqui
/// test` keys its database snapshot by them.
pub fn discover_components(runtime_dir: &Path, framework_dir: &Path) -> Result<Vec<ComponentInfo>, Error> {
    let conf = super::conf::load_merged_conf(framework_dir, runtime_dir)?;
    discover(runtime_dir, framework_dir, &conf)
}

/// The components a boot of `factory`'s runtime would load now, in load order, found as boot finds them: a component
/// placed since the boot is among them (plans/archive/Component-Deploy.md). One whose `component.xml` cannot be read (a
/// clone still being written) is left out, where a boot would not start.
///
/// # Errors
///
/// When the conf does not merge.
pub fn discover_again(factory: &super::ExecutionContextFactory) -> Result<Vec<ComponentInfo>, Error> {
    discover_readable(factory).map(|(components, _)| components)
}

/// [`discover_again`], and the components left out because their `component.xml` could not be read, each named with why.
///
/// # Errors
///
/// As [`discover_again`].
pub fn discover_readable(factory: &super::ExecutionContextFactory) -> Result<(Vec<ComponentInfo>, Vec<String>), Error> {
    let conf = super::conf::load_merged_conf(factory.framework_dir(), factory.runtime_dir())?;
    let discovery = Discovery {
        framework_dir: factory.framework_component_dir(),
        purpose: effective_instance_purpose(&conf),
        unread: Some(RefCell::default()),
    };
    let components = discover_with(factory.runtime_dir(), &conf, &discovery)?;
    Ok((
        components,
        discovery.unread.map(RefCell::into_inner).unwrap_or_default(),
    ))
}

pub(super) fn discover(runtime_dir: &Path, framework_dir: &Path, conf: &MNode) -> Result<Vec<ComponentInfo>, Error> {
    discover_for(runtime_dir, framework_dir, conf, effective_instance_purpose(conf))
}

fn discover_for(
    runtime_dir: &Path,
    framework_dir: &Path,
    conf: &MNode,
    purpose: String,
) -> Result<Vec<ComponentInfo>, Error> {
    let discovery = Discovery {
        framework_dir,
        purpose,
        unread: None,
    };
    discover_with(runtime_dir, conf, &discovery)
}

fn discover_with(runtime_dir: &Path, conf: &MNode, discovery: &Discovery<'_>) -> Result<Vec<ComponentInfo>, Error> {
    let framework_dir = discovery.framework_dir;
    let listed: Vec<String> = conf
        .first_named("component-list")
        .map(|list| {
            list.children_named("component-dir")
                .iter()
                .filter_map(|dir| dir.attribute("location"))
                .collect()
        })
        .unwrap_or_default();
    let java = super::layout::is_java_framework(framework_dir);
    if !java {
        super::layout::warn_old_dirs(runtime_dir, &listed);
    }
    let mut found = ComponentSet::default();
    found.insert(component_from_dir(framework_dir, None)?)?;
    // A Java Moqui checkout read with this framework's conf: its runtime keeps its components in its own directories.
    if java {
        for dir in super::layout::JAVA_DIRS {
            let node = MNode::parse_text("component-dir", &format!(r#"<component-dir location="{dir}"/>"#))?;
            add_component_dir(&mut found, runtime_dir, &node, discovery, &[])?;
        }
    }
    if let Some(list) = conf.first_named("component-list") {
        for child in list.child_iter() {
            match &*child.name_rc() {
                "component" => {
                    let info = component_from_element(runtime_dir, &child)?;
                    if discovery.allows(&info, "its component element or component.xml") {
                        found.insert(info)?;
                    }
                }
                "component-dir" => add_component_dir(&mut found, runtime_dir, &child, discovery, &[])?,
                _ => {}
            }
        }
    }
    for info in &found.items {
        found_log!(
            discovery,
            "Added component {:<18} at {}",
            info.name,
            info.location.display()
        );
    }
    let sorted = sort_components(drop_unmet_dependencies(found.items))?;
    found_log!(discovery, "Components after depends-on sort: {}", names_of(&sorted));
    let restricted: Vec<&str> = sorted
        .iter()
        .filter(|info| info.is_restricted())
        .map(|info| info.name.as_str())
        .collect();
    if !restricted.is_empty() {
        found_log!(
            discovery,
            "Loaded components restricted to instance purpose {}: {}",
            discovery.purpose,
            restricted.join(", ")
        );
    }
    Ok(sorted)
}

impl Discovery<'_> {
    /// What was `read` of the component at `path`; `None` when it could not be and this discovery leaves it out.
    fn readable<T>(&self, path: &Path, read: Result<T, Error>) -> Result<Option<T>, Error> {
        match (read, &self.unread) {
            (Ok(read), _) => Ok(Some(read)),
            (Err(err), None) => Err(err),
            (Err(err), Some(unread)) => {
                tracing::error!("Leaving out the component at {}: {err}", path.display());
                unread.borrow_mut().push(format!("{}: {err}", path.display()));
                Ok(None)
            }
        }
    }

    /// Whether `info` loads on this instance's purpose; a WARN names it when it does not.
    fn allows(&self, info: &ComponentInfo, source: &str) -> bool {
        if !info.is_restricted() || info.purposes.contains(&self.purpose) {
            return true;
        }
        tracing::warn!(
            "Excluding component {} ({}): it loads only when instance@purpose is {} ({source}); this instance is {}",
            info.name,
            info.location.display(),
            info.purposes.join(" or "),
            if self.purpose.is_empty() {
                "unset"
            } else {
                &self.purpose
            },
        );
        false
    }

    /// Whether `info` loads on this instance's purpose by every mark over it, each asked in turn: those of the
    /// directories it is in (`dirs`, the outermost first), then its own, which `own` names. It has the innermost after.
    fn allows_in(&self, info: &mut ComponentInfo, dirs: &[DirMark], own: &str) -> bool {
        let own_purposes = std::mem::take(&mut info.purposes);
        for dir in dirs {
            info.purposes.clone_from(&dir.purposes);
            if !self.allows(info, &dir.source) {
                return false;
            }
        }
        if own_purposes.is_empty() {
            return true;
        }
        info.purposes = own_purposes;
        self.allows(info, own)
    }
}

/// The purposes a `component-dir` names, and where, for the log.
#[derive(Clone)]
struct DirMark {
    purposes: Vec<String>,
    source: String,
}

/// The `instance` `purpose` the components are chosen for: the merged default and runtime conf's, with its
/// environment name applied (a process property, the environment, `runtime/.env`). A component's own conf merges after
/// discovery, so it cannot change which components load.
pub(super) fn effective_instance_purpose(conf: &MNode) -> String {
    super::conf_env::conf_attribute(conf, super::conf_env::PURPOSE)
}

/// The comma-separated purposes of a `purpose` attribute; none when it is missing or empty.
fn purposes_of(node: &MNode) -> Vec<String> {
    node.attribute("purpose")
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|purpose| !purpose.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Leave out each component whose `depends-on` names one that is not there, and each that loads on every purpose but
/// depends on a restricted one, with an error naming both; again until none is left out, since leaving one out can
/// break another. The rest load (AGENTS.md: failure tolerance).
fn drop_unmet_dependencies(mut items: Vec<ComponentInfo>) -> Vec<ComponentInfo> {
    loop {
        let restricted: HashMap<&str, bool> = items
            .iter()
            .map(|info| (info.name.as_str(), info.is_restricted()))
            .collect();
        let mut dropped = Vec::new();
        for info in &items {
            for dep in &info.depends_on {
                match restricted.get(dep.as_str()) {
                    None => {
                        tracing::error!(
                            "Leaving out component {}: it depends on component {dep}, which is not initialized",
                            info.name
                        );
                    }
                    Some(true) if !info.is_restricted() => {
                        tracing::error!(
                            "Leaving out component {}: it loads on every instance purpose but depends on component \
                             {dep}, which loads only on some",
                            info.name
                        );
                    }
                    Some(_) => continue,
                }
                dropped.push(info.name.clone());
                break;
            }
        }
        if dropped.is_empty() {
            return items;
        }
        items.retain(|info| !dropped.contains(&info.name));
    }
}

fn add_component_dir(
    found: &mut ComponentSet,
    base: &Path,
    node: &MNode,
    discovery: &Discovery<'_>,
    outer: &[DirMark],
) -> Result<(), Error> {
    let framework_dir = discovery.framework_dir;
    let location = node
        .attribute("location")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Error::new("component-dir location is empty"))?;
    let dir = resolve_location(base, &location);
    if !vfs::exists(&dir) {
        found_log!(discovery, "Skipping component directory {}, not found", dir.display());
        return Ok(());
    }
    if !vfs::is_dir(&dir) {
        return Err(Error::new(format!(
            "component directory is not a directory: {}",
            dir.display()
        )));
    }
    let mut marks = outer.to_vec();
    let purposes = purposes_of(node);
    if !purposes.is_empty() {
        let source = format!("its component directory {}", dir.display());
        marks.push(DirMark { purposes, source });
    }
    let manifest = dir.join("components.xml");
    if vfs::is_file(&manifest) {
        let list = MNode::parse_file(&manifest)?;
        for child in list.child_iter() {
            match &*child.name_rc() {
                "component" => {
                    let mut info = component_from_element(&dir, &child)?;
                    if discovery.allows_in(&mut info, &marks, "its component element or component.xml") {
                        found.insert(info)?;
                    }
                }
                "component-dir" => add_component_dir(found, &dir, &child, discovery, &marks)?,
                _ => {}
            }
        }
        // Only what the manifest lists loads; a directory beside it that it does not list is said, so a set or a
        // component put in the wrong place is noticed rather than missing without a word
        // (plans/archive/Components-Dir.md).
        for unlisted in unlisted_children(&dir, &list) {
            tracing::warn!("{} is not in {}, not loaded", unlisted.display(), manifest.display());
        }
        return Ok(());
    }
    let mut entries = Vec::new();
    for entry in vfs::read_dir(&dir)
        .map_err(|err| Error::new(format!("could not read component directory {}", dir.display())).with_source(err))?
    {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || !entry.is_dir() || !vfs::is_file(path.join("component.xml")) {
            continue;
        }
        entries.push(path);
    }
    entries.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    for path in entries {
        // A component in the directory can be off unless a conf names it with a `component` element.
        let Some(disabled) = discovery.readable(&path, disabled_in_manifest(&path))? else {
            continue;
        };
        if disabled {
            found_log!(
                discovery,
                "Skipping component {}, its component.xml has disabled=true",
                path.display()
            );
            continue;
        }
        let Some(mut info) = discovery.readable(&path, component_from_dir(&path, None))? else {
            continue;
        };
        if !discovery.allows_in(&mut info, &marks, "its component.xml") {
            continue;
        }
        // The framework component is registered from the boot directory before this scan. components/base
        // contains that directory, and a symlink in a test runtime is the same place with another path.
        // Keep the boot directory so MOQUI_FRAMEWORK is not replaced by the copy inside the runtime.
        if found
            .get(&info.name)
            .is_some_and(|existing| same_directory(&existing.location, framework_dir))
        {
            if !same_directory(&info.location, framework_dir) {
                tracing::info!(
                    component = %info.name,
                    location = %info.location.display(),
                    "Keeping the framework directory; the component directory has another copy"
                );
            }
            continue;
        }
        found.insert(info)?;
    }
    Ok(())
}

/// True when `component.xml` in `path` has a `disabled` attribute that expands to `true`.
fn disabled_in_manifest(path: &Path) -> Result<bool, Error> {
    let manifest = MNode::parse_file(path.join("component.xml"))?;
    match manifest.attribute("disabled") {
        Some(raw) => Ok(env::expand(&raw)?.trim() == "true"),
        None => Ok(false),
    }
}

/// The directories in `dir` (not hidden ones) that no `component` or `component-dir` of its `components.xml`, `list`,
/// names.
fn unlisted_children(dir: &Path, list: &MNode) -> Vec<PathBuf> {
    let listed: Vec<PathBuf> = list
        .child_iter()
        .filter(|child| matches!(&*child.name_rc(), "component" | "component-dir"))
        .filter_map(|child| child.attribute("location").filter(|location| !location.is_empty()))
        .map(|location| resolve_location(dir, &location))
        .collect();
    let Ok(entries) = vfs::read_dir(dir) else {
        return Vec::new();
    };
    let mut unlisted: Vec<PathBuf> = entries
        .into_iter()
        .filter(|entry| entry.is_dir() && !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .filter(|path| !listed.iter().any(|known| same_directory(known, path)))
        .collect();
    unlisted.sort();
    unlisted
}

fn same_directory(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    // a directory only built into the binary (vfs) has no canonical path; its name is compared
    let canonical = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| vfs::normalize(path));
    canonical(left) == canonical(right)
}

fn component_from_element(base: &Path, node: &MNode) -> Result<ComponentInfo, Error> {
    let location = node
        .attribute("location")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Error::new("component location is empty"))?;
    if location.ends_with(".zip") {
        return Err(Error::new(format!("component archives are not expanded: {location}")));
    }
    let path = resolve_location(base, &location);
    component_from_dir(&path, Some(node))
}

/// The component in the directory `path`, from its `component.xml` (or the directory's name): a component fetched for a
/// deploy, before it is in a component directory (plans/archive/Component-Deploy.md).
///
/// # Errors
///
/// When `path` is not a directory or its `component.xml` does not parse.
pub fn read_component(path: &Path) -> Result<ComponentInfo, Error> {
    component_from_dir(path, None)
}

/// A component version with `${moqui_version}` (the base and dev components') as the framework's own version, unless a
/// property or the environment names one (`set`, empty when none does), which `env::expand` then reads. It was never
/// set, so those components had no version.
fn framework_version_in(version: &str, set: &str) -> String {
    if set.is_empty() {
        version.replace("${moqui_version}", env!("CARGO_PKG_VERSION"))
    } else {
        version.to_string()
    }
}

fn component_from_dir(path: &Path, fallback: Option<&MNode>) -> Result<ComponentInfo, Error> {
    if !vfs::exists(path) {
        return Err(Error::new(format!(
            "Could not find component directory at: {}",
            path.display()
        )));
    }
    if !vfs::is_dir(path) {
        return Err(Error::new(format!(
            "Component location is not a directory: {}",
            path.display()
        )));
    }
    let manifest = path.join("component.xml");
    let parsed = if vfs::is_file(&manifest) {
        Some(MNode::parse_file(&manifest)?)
    } else {
        None
    };
    let node = parsed.as_ref().or(fallback);
    let name = node
        .and_then(|node| node.attribute("name"))
        .filter(|value| !value.is_empty())
        .or_else(|| path.file_name().map(|name| name.to_string_lossy().into_owned()))
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Error::new(format!("component at {} has no name", path.display())))?;
    let version_attr = node
        .and_then(|node| node.attribute("version"))
        .filter(|value| !value.is_empty());
    let version = match version_attr {
        Some(value) => env::expand(&framework_version_in(&value, &env::get_prop_or_env("moqui_version")))?,
        None => "unknown".to_string(),
    };
    let mut depends_on = Vec::new();
    // The element that names the component restricts it, else its component.xml.
    let mut purposes = fallback.map(purposes_of).unwrap_or_default();
    if purposes.is_empty() {
        purposes = parsed.as_ref().map(purposes_of).unwrap_or_default();
    }
    if let Some(node) = node {
        for child in node.named_iter("depends-on") {
            if let Some(dep) = child.attribute("name").filter(|value| !value.is_empty()) {
                depends_on.push(dep);
            }
        }
    }
    Ok(ComponentInfo {
        name,
        version,
        location: path.to_path_buf(),
        depends_on,
        purposes,
    })
}

fn resolve_location(base: &Path, location: &str) -> PathBuf {
    let location = location.trim_end_matches('/');
    let path = Path::new(location);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

#[derive(Default)]
struct ComponentSet {
    items: Vec<ComponentInfo>,
    index: HashMap<String, usize>,
}

impl ComponentSet {
    fn get(&self, name: &str) -> Option<&ComponentInfo> {
        self.index.get(name).map(|&slot| &self.items[slot])
    }

    fn insert(&mut self, info: ComponentInfo) -> Result<(), Error> {
        if let Some(&slot) = self.index.get(&info.name) {
            tracing::warn!(
                component = %info.name,
                location = %info.location.display(),
                "Overriding component because another component of the same name was initialized"
            );
            self.items[slot] = info;
            return Ok(());
        }
        self.index.insert(info.name.clone(), self.items.len());
        self.items.push(info);
        Ok(())
    }
}

fn sort_components(items: Vec<ComponentInfo>) -> Result<Vec<ComponentInfo>, Error> {
    let order: Vec<String> = items.iter().map(|item| item.name.clone()).collect();
    let mut by_name: HashMap<String, ComponentInfo> = HashMap::new();
    for item in items {
        by_name.insert(item.name.clone(), item);
    }
    let mut sorted_names = Vec::new();
    let mut stack = Vec::new();
    for name in &order {
        let info = by_name
            .get(name)
            .ok_or_else(|| Error::new(format!("component {name} is missing")))?;
        add_with_dependencies(info, &by_name, &mut sorted_names, &mut stack)?;
    }
    check_dependency_order(&sorted_names, &by_name)?;
    let mut sorted = Vec::with_capacity(sorted_names.len());
    for name in sorted_names {
        let info = by_name
            .remove(&name)
            .ok_or_else(|| Error::new(format!("component {name} is missing")))?;
        sorted.push(info);
    }
    Ok(sorted)
}

fn names_of(items: &[ComponentInfo]) -> String {
    let mut out = String::new();
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        out.push_str(&item.name);
    }
    out
}

fn add_with_dependencies(
    info: &ComponentInfo,
    by_name: &HashMap<String, ComponentInfo>,
    sorted: &mut Vec<String>,
    stack: &mut Vec<String>,
) -> Result<(), Error> {
    if sorted.iter().any(|name| name == &info.name) {
        return Ok(());
    }
    // A cycle is an error. The Java walk recurses until the stack overflows.
    if stack.iter().any(|name| name == &info.name) {
        return Err(Error::new(format!(
            "component dependency cycle involving {}",
            info.name
        )));
    }
    stack.push(info.name.clone());
    for dep_name in &info.depends_on {
        let dep = by_name.get(dep_name).ok_or_else(|| {
            Error::new(format!(
                "Component {} depends on component {dep_name} which is not initialized",
                info.name
            ))
        })?;
        add_with_dependencies(dep, by_name, sorted, stack)?;
    }
    stack.pop();
    if !sorted.iter().any(|name| name == &info.name) {
        sorted.push(info.name.clone());
    }
    Ok(())
}

fn check_dependency_order(sorted: &[String], by_name: &HashMap<String, ComponentInfo>) -> Result<(), Error> {
    let mut messages = Vec::new();
    for (index, name) in sorted.iter().enumerate() {
        let Some(info) = by_name.get(name) else {
            continue;
        };
        for dep in &info.depends_on {
            if let Some(dep_index) = sorted.iter().position(|item| item == dep) {
                if dep_index > index {
                    messages.push(format!(
                        "Broken dependency order after initial pass: [{dep}] is after [{name}]"
                    ));
                }
            }
        }
    }
    if messages.is_empty() {
        Ok(())
    } else {
        Err(Error::new(messages.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_framework_version_placeholder_is_the_framework_s_own_unless_set() {
        assert_eq!(framework_version_in("${moqui_version}", ""), env!("CARGO_PKG_VERSION"));
        assert_eq!(framework_version_in("${moqui_version}", "3.1.0"), "${moqui_version}");
        assert_eq!(framework_version_in("1.2.0", ""), "1.2.0");
    }

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(label: &str) -> Scratch {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("moqui-component-{label}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }

    fn component(dir: &Path, name: &str, attributes: &str, depends_on: &[&str]) {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        let deps: String = depends_on
            .iter()
            .map(|dep| format!("<depends-on name=\"{dep}\"/>"))
            .collect();
        std::fs::write(
            dir.join(name).join("component.xml"),
            format!("<component name=\"{name}\" {attributes}>{deps}</component>"),
        )
        .unwrap();
    }

    /// A runtime with a framework, `component` (every purpose) and `components/dev` (dev only) directories.
    fn runtime(label: &str) -> (Scratch, MNode) {
        let root = scratch(label);
        component(&root.0, "framework", "", &[]);
        std::fs::create_dir_all(root.0.join("components/addon")).unwrap();
        std::fs::create_dir_all(root.0.join("components/dev")).unwrap();
        let conf = MNode::parse_text(
            "conf",
            r#"<moqui-conf><component-list><component-dir location="components/addon"/>
                <component-dir location="components/dev" purpose="dev"/></component-list></moqui-conf>"#,
        )
        .unwrap();
        (root, conf)
    }

    /// v5.0.0-13.4.2: the shipped default conf is a production one, so an instance that names no purpose is; and there the
    /// development components are left out, as on any purpose but `dev`.
    #[test]
    fn an_instance_that_names_no_purpose_is_production_with_no_development_component() {
        let conf = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"),
        )
        .unwrap();
        let shipped = MNode::parse_text("MoquiDefaultConf.xml", &conf).unwrap();
        let purpose = shipped
            .first_named("instance")
            .and_then(|instance| instance.attribute("purpose"))
            .unwrap_or_default()
            .to_string();
        assert_eq!(purpose, "production");
        let (root, conf) = runtime("purpose-default");
        component(&root.0.join("components/dev"), "dev-tools", "", &[]);
        component(&root.0.join("components/addon"), "app", "", &[]);
        assert_eq!(names(&root.0, &conf, &purpose), ["framework", "app"]);
        assert!(names(&root.0, &conf, "dev").contains(&"dev-tools".to_string()));
    }

    fn names(root: &Path, conf: &MNode, purpose: &str) -> Vec<String> {
        discover_for(root, &root.join("framework"), conf, purpose.to_string())
            .unwrap()
            .into_iter()
            .map(|info| info.name)
            .collect()
    }

    #[test]
    fn a_dev_directory_loads_only_on_dev() {
        let (root, conf) = runtime("dir");
        component(&root.0.join("components/addon"), "app", "", &[]);
        component(&root.0.join("components/dev"), "tools-dev", "", &[]);
        assert_eq!(names(&root.0, &conf, "dev"), ["framework", "app", "tools-dev"]);
        assert_eq!(names(&root.0, &conf, "production"), ["framework", "app"]);
        let restricted = discover_for(&root.0, &root.0.join("framework"), &conf, "dev".into()).unwrap();
        assert!(restricted
            .iter()
            .find(|info| info.name == "tools-dev")
            .unwrap()
            .is_restricted());
    }

    #[test]
    fn a_component_xml_purpose_holds_in_any_directory() {
        let (root, conf) = runtime("manifest");
        component(&root.0.join("components/addon"), "copied-dev", r#"purpose="dev""#, &[]);
        component(
            &root.0.join("components/addon"),
            "either",
            r#"purpose="dev, test""#,
            &[],
        );
        assert_eq!(names(&root.0, &conf, "production"), ["framework"]);
        assert_eq!(names(&root.0, &conf, "test"), ["framework", "either"]);
        assert_eq!(names(&root.0, &conf, "dev"), ["framework", "copied-dev", "either"]);
    }

    #[test]
    fn a_component_element_naming_a_dev_component_is_left_out_elsewhere() {
        let (root, _) = runtime("element");
        component(&root.0, "named-dev", r#"purpose="dev""#, &[]);
        let conf = MNode::parse_text(
            "conf",
            r#"<moqui-conf><component-list><component location="named-dev"/></component-list></moqui-conf>"#,
        )
        .unwrap();
        assert_eq!(names(&root.0, &conf, "production"), ["framework"]);
        assert_eq!(names(&root.0, &conf, "dev"), ["framework", "named-dev"]);
    }

    #[test]
    fn unmet_dependencies_leave_out_the_dependent_and_the_rest_load() {
        let (root, conf) = runtime("depends");
        component(&root.0.join("components/dev"), "dev-lib", "", &[]);
        component(&root.0.join("components/addon"), "uses-dev", "", &["dev-lib"]);
        component(&root.0.join("components/addon"), "uses-missing", "", &["nowhere"]);
        component(&root.0.join("components/addon"), "uses-dropped", "", &["uses-missing"]);
        component(&root.0.join("components/addon"), "plain", "", &[]);
        component(&root.0.join("components/dev"), "dev-uses-app", "", &["plain"]);
        // On dev the dev library loads, but a component for every purpose may not depend on it.
        assert_eq!(
            names(&root.0, &conf, "dev"),
            ["framework", "plain", "dev-lib", "dev-uses-app"]
        );
        assert_eq!(names(&root.0, &conf, "production"), ["framework", "plain"]);
    }

    /// A `component.xml` that does not parse ends a boot's discovery; one on a running server leaves it out, named.
    #[test]
    fn a_component_xml_that_does_not_parse_is_left_out_only_on_a_running_server() {
        let (root, conf) = runtime("unread");
        component(&root.0.join("components/addon"), "app", "", &[]);
        component(&root.0.join("components/addon"), "half", "", &[]);
        std::fs::write(root.0.join("components/addon/half/component.xml"), "<component name=").unwrap();
        let framework = root.0.join("framework");
        assert!(discover_for(&root.0, &framework, &conf, "production".into()).is_err());
        let discovery = Discovery {
            framework_dir: &framework,
            purpose: "production".into(),
            unread: Some(RefCell::default()),
        };
        let found = discover_with(&root.0, &conf, &discovery).unwrap();
        assert_eq!(
            found.iter().map(|info| info.name.as_str()).collect::<Vec<_>>(),
            ["framework", "app"]
        );
        let unread = discovery.unread.unwrap().into_inner();
        assert_eq!(unread.len(), 1, "{unread:?}");
        assert!(unread[0].contains("half"), "{unread:?}");
    }

    /// A directory of component sets: only what its `components.xml` lists loads, each set on its purposes, and a
    /// directory it does not list is found by `unlisted_children` and not loaded.
    #[test]
    fn a_components_xml_loads_only_the_sets_it_lists() {
        let root = scratch("sets");
        component(&root.0, "framework", "", &[]);
        let sets = root.0.join("components");
        for set in ["base", "addon", "dev", "test", "stray"] {
            std::fs::create_dir_all(sets.join(set)).unwrap();
        }
        std::fs::write(
            sets.join("components.xml"),
            r#"<components><component-dir location="base"/><component-dir location="addon"/>
                <component-dir location="dev" purpose="dev"/><component-dir location="test" purpose="dev, test"/>
                </components>"#,
        )
        .unwrap();
        component(&sets.join("base"), "tools", "", &[]);
        component(&sets.join("addon"), "app", "", &[]);
        component(&sets.join("dev"), "dev-aide", "", &[]);
        component(&sets.join("test"), "fixtures", "", &[]);
        component(&sets.join("stray"), "lost", "", &[]);
        let conf = MNode::parse_text(
            "conf",
            r#"<moqui-conf><component-list><component-dir location="components"/></component-list></moqui-conf>"#,
        )
        .unwrap();
        assert_eq!(names(&root.0, &conf, "production"), ["framework", "tools", "app"]);
        assert_eq!(names(&root.0, &conf, "test"), ["framework", "tools", "app", "fixtures"]);
        assert_eq!(
            names(&root.0, &conf, "dev"),
            ["framework", "tools", "app", "dev-aide", "fixtures"]
        );
        let list = MNode::parse_file(sets.join("components.xml")).unwrap();
        assert_eq!(unlisted_children(&sets, &list), [sets.join("stray")]);
    }

    /// A mark inside another narrows it, whatever it names: a set in a set, and a component a `components.xml` lists.
    #[test]
    fn a_nested_purpose_narrows_the_outer_one() {
        let root = scratch("nested");
        component(&root.0, "framework", "", &[]);
        let outer = root.0.join("components");
        std::fs::create_dir_all(outer.join("inner")).unwrap();
        std::fs::write(
            outer.join("components.xml"),
            r#"<components><component-dir location="inner" purpose="test, production"/>
                <component location="listed" purpose="dev, production"/><component location="plain"/></components>"#,
        )
        .unwrap();
        component(&outer.join("inner"), "fixtures", "", &[]);
        component(&outer, "listed", "", &[]);
        component(&outer, "plain", "", &[]);
        let conf = MNode::parse_text(
            "conf",
            r#"<moqui-conf><component-list><component-dir location="components" purpose="dev, test"/></component-list></moqui-conf>"#,
        )
        .unwrap();
        assert_eq!(names(&root.0, &conf, "production"), ["framework"]);
        assert_eq!(names(&root.0, &conf, "test"), ["framework", "fixtures", "plain"]);
        assert_eq!(names(&root.0, &conf, "dev"), ["framework", "listed", "plain"]);
    }

    #[test]
    fn the_purpose_is_the_confs_with_its_environment_name_applied() {
        let conf = MNode::parse_text("conf", r#"<moqui-conf><instance purpose="production"/></moqui-conf>"#).unwrap();
        assert_eq!(effective_instance_purpose(&conf), "production");
        // an override of its environment name, as the merge applies it, in any case
        let names = vec![(
            "MOQUI_CONF__INSTANCE__PURPOSE".to_string(),
            "dev".to_string(),
            super::super::conf_env::Source::DotEnv,
        )];
        let _ = super::super::conf_env::apply_from(&conf, names);
        assert_eq!(effective_instance_purpose(&conf), "dev");
        let empty = MNode::parse_text("conf", "<moqui-conf/>").unwrap();
        assert_eq!(effective_instance_purpose(&empty), "");
    }
}
