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

//! What an agent's build of the framework or a component has in its container besides the tree ([`super::agent`]): the image's
//! Rust, the host's crates read only, with cargo offline, and a volume of its own as `target` ([`super::slots`]). Build
//! scripts and procedural macros run in every build, `cargo check` too, and an agent may have written them: what is mounted
//! here is all of the host that they can read.
//!
//! The `moqui` that a build leaves is the work of that code as well. So it only ever runs in a container, from the volume
//! that it was built in ([`Own`]), and only for the tree that it was built from: the server takes the hash of that tree's files
//! itself, before the build, and forgets it when the build changed one of them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_git::ci::driver::docker::{LocalMount, LocalRun, LocalVolume};

use super::agent::{Image, Limits, MOQUI, WORKDIR};
use super::session::is_built;
use super::slots::{Record, Slot, Stamps};
use super::tree::{Change, TreeCopy};

/// The image's label that says which Rust it has, empty when it has none.
pub(super) const RUST_LABEL: &str = "moqui.agent.rust";
/// Where `target` is, a folder of the tree's top.
pub(super) const TARGET: &str = "target";
/// cargo's home in the container: the mounts alone, on a root that is read only, which cargo takes.
const CARGO_HOME: &str = "/cargo";
/// The folders of a cargo home that hold crates. Nothing else of it is mounted: `credentials.toml` is a login, and
/// `config.toml` may name tokens and programs.
const CRATES: [&str; 2] = ["registry", "git"];
/// A file that a build leaves at the tree's top when there is a `moqui` in its `target` at its end.
pub(super) const MARK: &str = ".agent-built";
/// Where the last `moqui` of a slot is kept, by its hash: the next build replaces the one cargo made.
const KEPT: &str = ".agent";
/// The image's `PATH`.
const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// Runs the words after the first two: the hash of the tree's `moqui`, and those of the kept ones that stay. cargo puts its
/// `moqui` back where it is missing, also when nothing is to be built, so one that is there at the end is the command's: cargo's,
/// or whatever else the command put there.
pub(super) const SCRIPT: &str = r#"moqui=$1 stay=" $2 "; shift 2
target=/workspace/target
[ ! -d /opt/theseus/postgresql ] || ln -s /opt/theseus /tmp/.theseus
rm -rf "$target/debug/moqui"
for old in "$target/.agent"/*; do
    case $stay in *" ${old##*/} "*) ;; *) rm -rf "$old" ;; esac
done
"$@"
code=$?
rm -rf /workspace/.agent-built
if [ -f "$target/debug/moqui" ]; then
    kept=$target/.agent/$moqui
    mkdir -p "$kept"
    # the one that is there may run now, so another takes its place at once
    [ "$target/debug/moqui" -ef "$kept/moqui" ] ||
        { ln -f "$target/debug/moqui" "$kept/new" && mv -f "$kept/new" "$kept/moqui"; }
    [ ! "$target/debug/moqui" -ef "$kept/moqui" ] || : >/workspace/.agent-built
fi
exit $code"#;

/// The crates of cargo's home `home` on this machine, to mount.
///
/// # Errors
///
/// That there are none, with what to do.
pub(super) fn crates(home: Option<&Path>) -> Result<Vec<LocalMount>, String> {
    let home = home.ok_or("This server has no home directory, where the crates a build needs would be")?;
    if !home.join(CRATES[0]).is_dir() {
        return Err(format!(
            "{} has no crates, and a build has no network to get them: run cargo fetch in the main checkout on this machine, as \
             the server's user",
            home.display()
        ));
    }
    let there = CRATES.iter().map(|name| (name, home.join(name)));
    Ok(there
        .filter(|(_, source)| source.is_dir())
        .map(|(name, source)| LocalMount {
            source,
            target: format!("{CARGO_HOME}/{name}"),
            read_only: true,
        })
        .collect())
}

/// cargo's home of the server's user.
pub(super) fn cargo_home() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    var("CARGO_HOME").or_else(|| Some(var("HOME")?.join(".cargo")))
}

/// Why nothing is built in an image: it has no Rust.
pub(super) fn no_rust(image: &Image) -> String {
    if !cfg!(target_os = "linux") {
        return "An agent's builds run only where the server is on Linux".to_string();
    }
    format!(
        "{} has no Rust, so nothing is built in it. Make it again with podman/build.sh {}--rust",
        image.name,
        making(image)
    )
}

/// The options that make the image again as it is.
fn making(image: &Image) -> String {
    let browser = if image.chromium.is_some() { "--chromium " } else { "" };
    let engine = match image.engine.name() {
        "docker" => "--engine docker ",
        _ => "",
    };
    format!("--agent-image {browser}{engine}")
}

/// Why the tree is not built with the Rust of the image: it asks for another, which cargo would have to download.
pub(super) fn other_rust(image: &Image, tree: &TreeCopy) -> Option<String> {
    let text = tree.read("rust-toolchain.toml", 64 * 1024).ok()?;
    let text = String::from_utf8_lossy(&text);
    let asked = text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("channel")?.trim_start().strip_prefix('=')?;
        Some(value.trim().trim_matches(['"', '\'']).to_string())
    })?;
    let has = image.rust.as_deref().unwrap_or_default();
    // the tree may be an agent's, and these words are the server's
    let plain = asked
        .chars()
        .all(|one| one.is_ascii_alphanumeric() || ".-".contains(one))
        && asked.len() <= 40;
    let asked = if plain { asked.as_str() } else { "another" };
    (asked != has).then(|| {
        format!(
            "{} has Rust {has}, and the rust-toolchain.toml of this tree asks for {asked}: make the image again, \
             podman/build.sh {}--rust, from a checkout that has that file",
            image.name,
            making(image)
        )
    })
}

/// What this machine has free of memory, in MB, with what it would give back; `None` where the system does not say.
pub(super) fn free_memory() -> Option<i64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let kilobytes: i64 = line.split_whitespace().next()?.parse().ok()?;
    Some(kilobytes / 1024)
}

/// Why a build of `limits` does not start now with `free` MB free: it may take more, and the server runs on that machine too.
pub(super) fn little_memory(limits: &Limits, free: Option<i64>) -> Option<String> {
    let free = free.filter(|free| *free < limits.memory_mb)?;
    Some(format!(
        "This machine has {free} MB of memory free, and a build may take {} (dev-aide agent-build-memory-mb): try again when \
         less runs on it, or an administrator sets a lower limit",
        limits.memory_mb
    ))
}

/// What a run has of a slot.
pub(super) enum Uses {
    Build(Build),
    Own(Own),
}

/// A build: its slot, and what the server knows of the tree it builds.
pub(super) struct Build {
    pub slot: Arc<Slot>,
    pub crates: Vec<LocalMount>,
    /// What the slot held before.
    pub before: Record,
    /// The times its files have ([`TreeCopy::stamp`]).
    pub stamps: Stamps,
    /// The hash of the files a `moqui` is built from ([`super::session::moqui_hash`]).
    pub moqui: String,
    /// Those of the kept ones that it leaves ([`Slot::needed`]).
    pub stay: Vec<String>,
}

/// What an agent's build left as the `moqui` of the very tree of a run, in place of the server's. Its commands could put
/// anything there, so what it says of the tree is the agent's word.
pub(super) struct Own {
    pub slot: Arc<Slot>,
    pub moqui: String,
}

impl Uses {
    pub(super) fn slot(&self) -> &Arc<Slot> {
        match self {
            Uses::Build(build) => &build.slot,
            Uses::Own(own) => &own.slot,
        }
    }

    /// The words of the command as the container runs them.
    pub(super) fn argv(&self, argv: &[String]) -> Vec<String> {
        match self {
            Uses::Own(_) => argv.to_vec(),
            Uses::Build(build) => ["sh", "-c", SCRIPT, "sh", &build.moqui, &build.stay.join(" ")]
                .into_iter()
                .map(str::to_string)
                .chain(argv.iter().cloned())
                .collect(),
        }
    }

    /// Give `run` what it has besides.
    pub(super) fn fit(&self, run: &mut LocalRun) {
        let target = format!("{WORKDIR}/{TARGET}");
        let mut env = |name: &str, value: String| run.env.push((name.to_string(), value));
        match self {
            Uses::Build(build) => {
                // a `moqui` of this run comes before the server's
                env("PATH", format!("{target}/debug:{PATH}"));
                env("CARGO_HOME", CARGO_HOME.to_string());
                env("CARGO_NET_OFFLINE", "true".to_string());
                env("CARGO_TARGET_DIR", target.clone());
                env("CARGO_TERM_COLOR", "never".to_string());
                run.mounts.extend(build.crates.iter().cloned());
            }
            Uses::Own(own) => {
                env("PATH", format!("{target}/{KEPT}/{}:{PATH}", own.moqui));
                // where the tree's own is not found after all, nothing runs in its place
                run.mounts.retain(|mount| mount.target != MOQUI);
            }
        }
        run.volumes.push(LocalVolume {
            name: self.slot().volume.clone(),
            target,
            read_only: matches!(self, Uses::Own(_)),
        });
    }
}

/// What a build left, besides what it did to its tree.
pub(super) struct Left {
    /// Its command left a `moqui`.
    pub marked: bool,
    /// Its slot is to be emptied.
    pub spent: bool,
    /// How many files builds made in the slot so far.
    pub files: u64,
}

impl Build {
    /// Write down what the build left in its slot, from what it did to its tree, and answer whether the slot now has a `moqui`
    /// for the tree. `changes` are what the tree has now that it had not, or has not; a file that was changed and put back counts
    /// too ([`TreeCopy::touched`]), as cargo may have built it between. `None` when that is not known.
    pub(super) fn end(&self, tree: &TreeCopy, changes: Option<&[Change]>, left: &Left) -> bool {
        let known = changes.and_then(|changes| Some((changes, tree.touched().ok()?)));
        let record = Record {
            spent: left.spent,
            files: left.files,
            ..Record::default()
        };
        let Some((changes, touched)) = known else {
            self.slot.end(record);
            return false;
        };
        let paths = || {
            changes
                .iter()
                .map(|change| change.path.as_str())
                .chain(touched.iter().map(String::as_str))
        };
        let same = !paths().any(|path| is_built(path, &|other| tree.has(other)));
        let marked = left.marked;
        let moqui = match (marked, same) {
            (true, true) => Some(self.moqui.clone()),
            (true, false) => None,
            (false, _) => self.before.moqui.clone(),
        };
        // what the command changed was built as it left it, and the next tree has it as it was
        let mut stamps = self.stamps.clone();
        for mut path in paths() {
            stamps.remove(path);
            while let Some((folder, _)) = path.rsplit_once('/') {
                stamps.remove(folder);
                path = folder;
            }
        }
        self.slot.end(Record {
            stamps,
            moqui,
            ..record
        });
        marked && same && !left.spent
    }
}
