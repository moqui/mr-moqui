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
//! What a landing's card says of a file before all else: that it decides security or steers what runs, as the always-ask list of
//! Auto-approve has it, or that this machine runs it once it has landed; and what the landing makes live at once.

use std::path::Path;

use moqui_core::entity::EntityFacade;
use moqui_devkit::reload::{kind_of, ArtifactKind};
use moqui_llm::approval::auto;
use moqui_llm::tools::title;

use super::changed;
use super::files::{File, Text, EXECUTABLE, LINK, SUBMODULE};
use crate::container_run::tree::secret_name;
use crate::roots::RootComponent;

/// Why a file comes before the others on the card.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in super::super) enum Mark {
    /// It is of the always-ask list.
    Decides(String),
    /// This machine runs it.
    Runs(String),
}

impl Mark {
    pub(super) fn why(&self) -> &str {
        let (Mark::Decides(why) | Mark::Runs(why)) = self;
        why
    }

    /// What the card calls it.
    pub(super) fn rank(&self) -> &'static str {
        match self {
            Mark::Decides(_) => "decides",
            Mark::Runs(_) => "runs",
        }
    }
}

/// The component of `components` that the file `path` of their repository is in, the innermost, and its path in that.
pub(super) fn component<'a>(components: &'a [RootComponent], path: &str) -> Option<(&'a RootComponent, String)> {
    let inside = |component: &RootComponent| match component.path.as_str() {
        "" => Some(path.to_string()),
        at => path.strip_prefix(at)?.strip_prefix('/').map(str::to_string),
    };
    let found = components
        .iter()
        .filter_map(|component| Some((component, inside(component)?)));
    found.max_by_key(|(component, _)| component.path.len())
}

/// The kind of the file `path` of a repository with `components`, and whether it is in one of them, which are loaded. One in a
/// component that is not, as a new one, is of the kind its folder says.
pub(super) fn kind(components: &[RootComponent], path: &str) -> (ArtifactKind, bool) {
    if let Some((component, relative)) = component(components, path) {
        return (kind_of(&component.name, Path::new(&relative)), true);
    }
    let parts: Vec<&str> = path.split('/').collect();
    let folder = parts.iter().position(|part| {
        matches!(
            *part,
            "entity" | "service" | "screen" | "screen-extend" | "template" | "data" | "skill"
        )
    });
    let relative = parts[folder.unwrap_or(0)..].join("/");
    (kind_of("", Path::new(&relative)), false)
}

/// The mark of `file` by its path and what it is.
pub(super) fn of_path(components: &[RootComponent], file: &File) -> Option<Mark> {
    let of_test = of_test(&file.path);
    // a test of what decides is none of it
    let tests = of_test && code(&file.path);
    if let Some(why) = asks(&file.path, "").filter(|_| !tests) {
        return Some(Mark::Decides(why));
    }
    if secret_name(&file.path) {
        return Some(Mark::Decides(
            "has a secret's name, so its text is not shown; some, as .npmrc, say what a program runs".into(),
        ));
    }
    let mode = |side: &Option<(String, String)>, mode: &str| side.as_ref().is_some_and(|(found, _)| found == mode);
    let runs = |why: &str| Some(Mark::Runs(why.to_string()));
    let name = file.path.rsplit('/').next().unwrap_or(&file.path).to_ascii_lowercase();
    if matches!(name.as_str(), ".gitattributes" | ".gitmodules" | ".gitconfig") {
        return runs("says what git runs on files, or where it gets them");
    }
    if mode(&file.after, SUBMODULE) {
        return runs("is another repository's commit, which is not looked into");
    }
    if mode(&file.after, LINK) {
        return runs("is a link, which leads where it says");
    }
    let path = format!("/{}", file.path.to_ascii_lowercase());
    let ends = |ends: &[&str]| ends.iter().any(|end| name.ends_with(end));
    if path.contains("/data/") && ends(&[".zip", ".gz", ".tgz", ".tar", ".7z"]) {
        return Some(Mark::Decides(
            "is an archive in a folder of data, which is not looked into".into(),
        ));
    }
    let under = |folders: &[&str]| folders.iter().any(|folder| path.contains(folder));
    if NAMES.contains(&name.as_str())
        || ["dockerfile", "containerfile"]
            .iter()
            .any(|start| name.starts_with(start))
        || ends(PROGRAMS)
        || (under(FOLDERS) && !ends(&[".md"]))
        || mode(&file.after, EXECUTABLE)
    {
        return runs("is a program, or says what one does, on this machine");
    }
    if ends(&[".lock", ".patch", ".diff"]) || under(&["/patches/"]) || BUILDS.contains(&name.as_str()) {
        return runs("says what the next build takes in");
    }
    let (kind, _) = kind(components, &file.path);
    match kind {
        ArtifactKind::Entity => runs("is an entity file, which changes the database"),
        ArtifactKind::Seca | ArtifactKind::Eeca => runs("has rules that the server runs"),
        ArtifactKind::Service | ArtifactKind::Rest => runs("has services that the server runs"),
        ArtifactKind::Screen | ArtifactKind::ScreenExtend | ArtifactKind::ScreenText => {
            runs("is a screen's, which the server runs")
        }
        ArtifactKind::Script if of_test => runs("runs with the specs"),
        ArtifactKind::Script => runs("is a script that the server runs"),
        ArtifactKind::Client => runs("is a script or a style of the pages"),
        ArtifactKind::Conf => runs("says what the server loads"),
        ArtifactKind::Rust if of_test => runs("runs with the tests"),
        ArtifactKind::Rust => runs("is built into moqui"),
        ArtifactKind::Skill => runs("is what agents are told"),
        // a page, a style or a setting of one of the apps
        _ if path.starts_with("/crates/") && !ends(&[".md"]) => runs("is built into moqui or one of its apps"),
        ArtifactKind::Data | ArtifactKind::Hemp | ArtifactKind::Board | ArtifactKind::Doc | ArtifactKind::Other => None,
    }
}

/// Files by their names, the ends of them and the folders they are in that are programs of this machine or say what one does.
const NAMES: &[&str] = &[
    "makefile",
    "justfile",
    "package.json",
    "package-lock.json",
    "requirements.txt",
    "pyproject.toml",
    ".yarnrc",
    ".yarnrc.yml",
    ".pre-commit-config.yaml",
    "gradlew",
    "gradle.properties",
    "gradle-wrapper.properties",
    "pom.xml",
];
const PROGRAMS: &[&str] = &[
    ".sh",
    ".bash",
    ".zsh",
    ".fish",
    ".py",
    ".pl",
    ".rb",
    ".lua",
    ".ps1",
    ".bat",
    ".cmd",
    ".mjs",
    ".cjs",
    ".mts",
    ".ts",
    ".gradle",
    ".gradle.kts",
    ".kts",
    ".mk",
    ".cmake",
    ".service",
    ".jar",
    ".class",
    ".wasm",
    ".so",
    ".dylib",
    ".dll",
    ".exe",
    ".node",
];
const FOLDERS: &[&str] = &["/podman/", "/.vscode/", "/.idea/", "/.devcontainer/"];
/// Files that say what a build or the server takes in.
const BUILDS: &[&str] = &["rust-toolchain.toml", "deny.toml", "addons.xml", "components.xml"];

/// Whether the file is one of tests, which run with them alone.
fn of_test(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let folder = path.strip_suffix(name).unwrap_or_default();
    folder.split('/').any(|part| part == "test" || part == "tests")
        || name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.ends_with(".spec.js")
}

/// The mark that what changed in a file gives it, where its path has not said already that it decides. The words of a test's code or
/// of a document decide nothing; data does wherever it is, as the loader takes it from a folder of tests too.
pub(super) fn of_text(facade: Option<&EntityFacade>, path: &str, text: &Text) -> Option<Mark> {
    let decides = |why: &str| Some(Mark::Decides(why.to_string()));
    let words_alone = (of_test(path) && code(path)) || path.to_ascii_lowercase().ends_with(".md");
    match text {
        Text::Unread => decides("could not be read, by its name, so what it changes is not known"),
        _ if words_alone => None,
        Text::Large => decides("is too large to look through for what it decides"),
        Text::Is(text) if changed::is_data_kind(path) => changed::rows(facade, path, text).map(Mark::Decides),
        Text::Is(text) => asks(path, &changed::lines(text)).map(Mark::Decides),
    }
}

/// Whether the file is Rust or JavaScript.
fn code(path: &str) -> bool {
    [".rs", ".js"].iter().any(|end| path.ends_with(end))
}

/// Why the file is of the always-ask list, without its name.
fn asks(path: &str, text: &str) -> Option<String> {
    let why = auto::file_asks(path, &[text])?;
    Some(why.strip_prefix(path).unwrap_or(&why).trim_start().to_string())
}

/// What becomes live with `files`, each with the components of its repository: a line for each kind of it.
pub(super) fn live<'a>(files: impl Iterator<Item = (&'a [RootComponent], &'a File)>) -> Vec<String> {
    let (mut entities, mut runs, mut conf, mut rust, mut data) = (0, 0, 0, 0, 0);
    for (components, file) in files {
        let (kind, loaded) = kind(components, &file.path);
        match kind {
            ArtifactKind::Rust => rust += 1,
            _ if !loaded => {}
            ArtifactKind::Entity => entities += 1,
            ArtifactKind::Conf => conf += 1,
            ArtifactKind::Data => data += 1,
            ArtifactKind::Script if file.path.split('/').any(|part| part == "test") => {}
            ArtifactKind::Hemp | ArtifactKind::Board | ArtifactKind::Doc | ArtifactKind::Other => {}
            _ => runs += 1,
        }
    }
    let mut lines = Vec::new();
    let mut line = |count: usize, what: &str, says: &str| {
        if count > 0 {
            lines.push(format!("{}: {says}", title::counted(count, what)));
        }
    };
    line(
        entities,
        "entity file",
        "the database of this server is changed at once, which taking the landing back does not undo",
    );
    line(
        runs,
        "service, screen or script file",
        "in use on this server from then on",
    );
    line(
        conf,
        "conf file",
        "read again at once as far as that can be, the rest with a restart",
    );
    line(
        rust,
        "Rust or Cargo file",
        "in effect once moqui is built again and started",
    );
    line(data, "data file", "not loaded by a landing");
    lines
}
