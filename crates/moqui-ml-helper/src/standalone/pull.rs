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

//! `moqui-ml-helper pull` and `list` (plans/archive/Candle-Vulkan.md §6, RH3), the standalone helper's `moqui models fetch` and
//! `list`:
//!
//! ```text
//! moqui-ml-helper pull <model-id>... [--vision] [--config <file>] [--models <dir>]
//! moqui-ml-helper list [--verify] [--config <file>] [--models <dir>]
//! ```
//!
//! `pull` downloads catalog models into the models location (or a model's own files location in the settings, checked
//! as the server checks one) through the store the server's downloads use (moqui-ml-meta's `Store::fetch` and
//! `Download`): each file streamed into `<file>.part`, resumed from where it stopped, and put in place only when its
//! SHA-256 is the catalog's. `--vision` downloads the models' vision files instead, with which they see images: a model's
//! own download never takes it along, and says it is there. It runs before any sandbox, as it needs the network, and is a command of its own: `serve`
//! never downloads. `list` shows each catalog model and whether its files are here (by their sizes; with `--verify`
//! by their SHA-256 too, changing nothing).

use std::io::Write;

use moqui_ml_meta::catalog::CatalogEntry;
use moqui_ml_meta::store::{mib, sha256_file, Fetch, Progress, Status};

use super::{settings, Flags, Standalone};

/// The exit code of arguments or settings that do not read (serve's).
const EXIT_USAGE: i32 = crate::api::cli::EXIT_USAGE;

const PULL_USAGE: &str = "usage: moqui-ml-helper pull <model-id>... [--vision] [--config <file>] [--models <dir>]";
const LIST_USAGE: &str = "usage: moqui-ml-helper list [--verify] [--config <file>] [--models <dir>]";

/// What follows `pull` or `list`.
#[derive(Default)]
struct Asked {
    ids: Vec<String>,
    flags: Flags,
    verify: bool,
    vision: bool,
}

fn parse(args: &[String]) -> Result<Asked, String> {
    let Asked {
        mut ids,
        mut flags,
        mut verify,
        mut vision,
    } = Asked::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--verify" {
            verify = true;
            continue;
        }
        if arg == "--vision" {
            vision = true;
            continue;
        }
        if !arg.starts_with("--") {
            ids.push(arg.clone());
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next().cloned())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        if !matches!(name, "--config" | "--models") || !flags.take(name, &mut value)? {
            return Err(format!("{name} is not an argument here (--config and --models are)"));
        }
    }
    Ok(Asked {
        ids,
        flags,
        verify,
        vision,
    })
}

/// The standalone settings of `flags`, opened.
fn open(flags: &Flags) -> Result<Standalone, String> {
    Standalone::open(settings::read(flags)?)
}

/// `moqui-ml-helper pull <args>`: the exit code.
pub fn main(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{PULL_USAGE}");
        return 0;
    }
    let (asked, standalone) = match parse(args).and_then(|asked| {
        if asked.verify {
            return Err("--verify is list's".to_string());
        }
        if asked.ids.is_empty() {
            return Err("name the models to download".to_string());
        }
        let standalone = open(&asked.flags)?;
        Ok((asked, standalone))
    }) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("moqui-ml-helper pull: {error}\n{PULL_USAGE}");
            return EXIT_USAGE;
        }
    };
    let fetch = match super::http::Https::fetch() {
        Ok(fetch) => fetch,
        Err(error) => {
            eprintln!("moqui-ml-helper pull: the HTTP client did not start: {error}");
            return 1;
        }
    };
    let mut code = 0;
    // each model on its own: one that fails is said and the rest go on
    for id in &asked.ids {
        match pull(&standalone, id, asked.vision, &fetch, &mut std::io::stderr()) {
            Ok(dir) => println!("{id}: downloaded and verified in {}", dir.display()),
            Err(error) => {
                eprintln!("moqui-ml-helper pull {id}: {error}");
                code = 1;
            }
        }
    }
    code
}

/// Downloads catalog model `id`, or with `vision` its vision file alone, into the store through `fetch`, saying its licence, attribution and notice and its
/// progress on `out`: the directory its files are in, each checked by its SHA-256.
///
/// # Errors
///
/// A model in no catalog, a files location refused, or the download's failure (a stalled one resumes at the next
/// pull).
pub fn pull(
    standalone: &Standalone,
    id: &str,
    vision: bool,
    fetch: &dyn Fetch,
    out: &mut dyn Write,
) -> Result<std::path::PathBuf, String> {
    let model = standalone
        .catalog
        .get(id)
        .ok_or_else(|| format!("{id} is in no catalog (moqui-ml-helper list shows them)"))?;
    let tower = model.of_vision();
    let entry = match (vision, &tower) {
        (false, _) => model,
        (true, Some(tower)) => tower,
        (true, None) => return Err("it has no vision file in the catalog: it reads text only".to_string()),
    };
    if let Some(why) = standalone.store.files_refused(id) {
        return Err(format!("its files location is refused: {why}"));
    }
    let _ = writeln!(out, "{} ({}): {}", entry.name, entry.id, mib(entry.download_bytes()));
    let _ = writeln!(
        out,
        "Licence: {} (code), {} (weights)",
        entry.licence.code, entry.licence.weights
    );
    let _ = writeln!(out, "Attribution: {}", entry.attribution);
    if let Some(notice) = &entry.notice {
        let _ = writeln!(out, "Notice: {notice}");
    }
    if let (Some(repository), Some(revision)) = (&entry.repository, &entry.revision) {
        let _ = writeln!(out, "From: {repository} at {revision}");
    }
    let mut shown: Option<(String, u64)> = None;
    let mut progress = |progress: &Progress| {
        let percent = progress
            .done
            .saturating_mul(100)
            .checked_div(progress.total)
            .unwrap_or(100);
        let step = percent / 5;
        if shown.as_ref() != Some(&(progress.file.clone(), step)) {
            shown = Some((progress.file.clone(), step));
            let _ = writeln!(
                out,
                "{percent:>3}%  {} of {}  {}",
                mib(progress.done),
                mib(progress.total),
                progress.file
            );
        }
        true
    };
    standalone
        .store
        .fetch(entry, fetch, &mut progress)
        .map_err(|error| error.to_string())?;
    if let Some(tower) = tower.filter(|tower| !vision && standalone.store.status(tower) != Status::Present) {
        let size = mib(tower.download_bytes());
        let _ = writeln!(
            out,
            "To have it see images too: moqui-ml-helper pull {id} --vision ({size})"
        );
    }
    standalone.store.model_dir(id).map_err(|error| error.to_string())
}

/// `moqui-ml-helper list <args>`: the exit code.
pub fn list_main(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{LIST_USAGE}");
        return 0;
    }
    let (standalone, verify) = match parse(args).and_then(|asked| {
        if let Some(id) = asked.ids.first() {
            return Err(format!("{id} is not an argument of list"));
        }
        if asked.vision {
            return Err("--vision is pull's".to_string());
        }
        Ok((open(&asked.flags)?, asked.verify))
    }) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("moqui-ml-helper list: {error}\n{LIST_USAGE}");
            return EXIT_USAGE;
        }
    };
    println!(
        "Models location: {}",
        standalone.settings.engine.models_location.display()
    );
    for entry in &standalone.catalog.models {
        println!("{}", line(&standalone, entry, verify));
        if let Some(tower) = entry.of_vision() {
            let mut tower = line(&standalone, &tower, verify);
            tower.replace_range(..entry.id.len(), &" ".repeat(entry.id.len()));
            println!(
                "{}  (its vision file, optional: pull --vision)",
                tower.replacen("chat  ", "vision", 1)
            );
        }
    }
    0
}

/// A catalog model's line: its id, mode, size and state.
pub fn line(standalone: &Standalone, entry: &CatalogEntry, verify: bool) -> String {
    let state = match standalone.store.files_refused(&entry.id) {
        Some(why) => format!("files location refused: {why}"),
        None => match standalone.store.status(entry) {
            Status::Missing => "missing".to_string(),
            Status::Partial { have, need } => format!("partial, {} of {}", mib(have), mib(need)),
            Status::Present if verify => match mismatched(standalone, entry) {
                Ok(bad) if bad.is_empty() => "present, verified".to_string(),
                Ok(bad) => format!("present, but {} do not match the catalog's SHA-256", bad.join(", ")),
                Err(error) => format!("present, not verified: {error}"),
            },
            Status::Present => "present".to_string(),
        },
    };
    format!(
        "{:<28} {:<9} {:>10}  {state}",
        entry.id,
        entry.mode.name(),
        mib(entry.download_bytes())
    )
}

/// The files of `entry` whose SHA-256 is not the catalog's.
fn mismatched(standalone: &Standalone, entry: &CatalogEntry) -> Result<Vec<String>, String> {
    let mut bad = Vec::new();
    for file in &entry.files {
        let path = standalone
            .store
            .file_path(&entry.id, &file.path)
            .map_err(|error| error.to_string())?;
        if sha256_file(&path).map_err(|error| error.to_string())? != file.sha256 {
            bad.push(file.path.clone());
        }
    }
    Ok(bad)
}
