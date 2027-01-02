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

//! Live backup of the embedded clusters this process runs.
//!
//! `moqui-core` decides which archives stay. This module runs `pg_dump` or `pg_basebackup`, publishes
//! the archive, and applies that plan. The service is `backup#EmbeddedDatabase`.
//!
//! With `database-backup@recipient` set, each dump is sealed to that age recipient as `pg_dump` writes it: its
//! archive goes to a pipe, not a file, and only the sealed bytes reach the disk, as `<name>.dump.age`
//! ([`run_bounded_to`]; plans/archive/Security-Review.md SEC-CLI-114). A physical backup is not sealed.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};
use moqui_core::backup::{
    archive_name, dump_name, is_archive_name, parse_archive_name, retain, ArchiveIn, BackupMode, BackupOutcome,
    BackupRequest, KeptArchive, RetainPlan, Tier, SEALED, SIDECAR,
};
use moqui_core::driver::DbConnection;
use moqui_core::entity::EntityFacade;
use moqui_lib::age::{Encryptor, Recipient};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::embedded::{ToolTarget, DUMP_ARGS};
use super::entity_db::EntityDb;
use super::postgres::{PostgresConn, PostgresDriver};

struct PrefixBackup {
    path: PathBuf,
    kind: String,
    bytes: u64,
    promoted: Vec<String>,
    removed: Vec<String>,
    renames: Vec<(String, String)>,
    rewritten: Vec<String>,
}

struct IncrementalFrom {
    manifest: PathBuf,
    parent: String,
}

struct Physical {
    name: String,
    stamp: Timestamp,
    parent: Option<String>,
    full: bool,
}

/// Register the runner when this process runs at least one embedded postmaster. An empty target list
/// leaves the service to report `skipped`.
/// The targets are the entity cluster's `moqui` database, its other databases (the content group's), and `search`, the
/// search store's cluster when it runs one of its own (the host's `SearchStore::tool_target`).
pub fn install(facade: &EntityFacade, db: &EntityDb, search: Option<ToolTarget>, runtime: &Path) {
    let mut targets = Vec::new();
    if let Some(target) = db.tool_target() {
        targets.push(target);
    }
    targets.extend(db.other_tool_targets());
    targets.extend(search);
    if targets.is_empty() {
        tracing::info!("embedded database backup is off, this process runs no embedded cluster");
        return;
    }
    let runtime = runtime.to_path_buf();
    let runner = Arc::new(move |request: &BackupRequest| run(&targets, &runtime, request));
    moqui_core::backup::set_runner(facade, Some(runner));
}

/// The recipient the dumps are sealed to, from the request's text; a text that is not one fails the backup rather
/// than leave the dumps as they are.
pub(crate) fn sealing_recipient(text: Option<&str>) -> Result<Option<Recipient>, Error> {
    text.map(|text| {
        Recipient::parse(text).map_err(|err| {
            Error::new(format!(
                "database-backup@recipient is not an age recipient (age1..., as age-keygen prints), so no backup is \
                 taken: {err}"
            ))
        })
    })
    .transpose()
}

fn run(targets: &[ToolTarget], runtime: &Path, request: &BackupRequest) -> Result<BackupOutcome, Error> {
    let recipient = sealing_recipient(request.recipient.as_deref())?;
    if recipient.is_some() && request.mode == BackupMode::Incremental {
        tracing::info!("a physical backup is not sealed to database-backup@recipient; only a dump is");
    }
    let backup_dir = backup_directory(request, runtime, targets)?;
    // held to the end of the run: the sweep below would remove another run's unfinished archive
    let _dir_lock = lock_backup_dir(&backup_dir)?;
    if request.mode == BackupMode::Incremental {
        require_incremental_tools(targets)?;
    }
    sweep_partials(&backup_dir);
    let mut errors = Vec::new();
    let mut bytes_written = 0u64;
    let mut promoted = Vec::new();
    let mut removed = Vec::new();
    let mut renames = Vec::new();
    let mut rewritten = Vec::new();
    let mut archive_path = PathBuf::new();
    let mut backup_kind = String::new();
    let mut copied: Vec<&Path> = Vec::new();
    let prefixes: Vec<&str> = targets.iter().map(|target| target.prefix.as_str()).collect();
    let stamp = fresh_stamp(&backup_dir, &prefixes, request.mode == BackupMode::Dump);
    for target in targets {
        // a physical backup copies the whole cluster: another database of one already copied is in that copy
        if request.mode == BackupMode::Incremental {
            if copied.contains(&target.data_dir.as_path()) {
                continue;
            }
            copied.push(&target.data_dir);
        }
        match backup_one(&backup_dir, target, stamp, request, recipient.as_ref()) {
            Ok(one) => {
                bytes_written = bytes_written.saturating_add(one.bytes);
                promoted.extend(one.promoted);
                removed.extend(one.removed);
                renames.extend(one.renames);
                rewritten.extend(one.rewritten);
                if target.prefix == "moqui" || archive_path.as_os_str().is_empty() {
                    archive_path = one.path;
                    backup_kind = one.kind;
                }
            }
            Err(err) => {
                tracing::error!("embedded database backup of {} failed: {err}", target.prefix);
                errors.push(format!("{}: {err}", target.prefix));
            }
        }
    }
    // Keep is what is on disk, including archives of a prefix that failed this run, so the mirror
    // does not delete those remote copies. A directory that does not read keeps nothing, and the mirror then deletes nothing.
    let keep = scan_keep(&backup_dir).unwrap_or_else(|err| {
        tracing::error!("{err}");
        errors.push(err.to_string());
        Vec::new()
    });
    Ok(BackupOutcome {
        skipped: false,
        backup_dir,
        archive_path,
        backup_kind,
        bytes_written,
        promoted,
        removed,
        keep,
        renames,
        rewritten,
        errors,
    })
}

fn backup_one(
    dir: &Path,
    target: &ToolTarget,
    stamp: Timestamp,
    request: &BackupRequest,
    recipient: Option<&Recipient>,
) -> Result<PrefixBackup, Error> {
    let dump = request.mode == BackupMode::Dump;
    let name = if dump {
        dump_name(&target.prefix, stamp, Tier::Daily, recipient.is_some())
    } else {
        archive_name(&target.prefix, stamp, Tier::Daily, false)
    };
    let kind = if dump {
        dump_one(
            dir,
            target,
            &name,
            request.timeout,
            recipient,
            &request.exclude_table_data,
        )?;
        "dump".to_string()
    } else {
        let from = next_incremental(dir, target, request.full_every, request.chain_incrementals)?;
        take_physical(dir, target, &name, from, request.fast_checkpoint, request.timeout)?
    };
    let archives = archives_for_retain(dir, &target.prefix);
    // the daily, weekly and monthly tiers are the server zone's (instance@default-time-zone), not the machine's
    let plan = retain(&archives, stamp, &moqui_core::l10n::server_time_zone(), request);
    let (renames, removed, rewritten) = apply_plan(dir, &plan);
    let path = published_path(dir, &name, &renames);
    let bytes = bytes_of(&path);
    let promoted = renames.iter().map(|(old, new)| format!("{old} -> {new}")).collect();
    Ok(PrefixBackup {
        path,
        kind,
        bytes,
        promoted,
        removed,
        renames,
        rewritten,
    })
}

/// The new archive stays a daily of the current period. A rename in this plan is an older archive.
fn published_path(dir: &Path, name: &str, renames: &[(String, String)]) -> PathBuf {
    let final_name = renames
        .iter()
        .find(|(old, _)| old == name)
        .map(|(_, new)| new.as_str())
        .unwrap_or(name);
    dir.join(final_name)
}

fn dump_one(
    dir: &Path,
    target: &ToolTarget,
    name: &str,
    timeout: Duration,
    recipient: Option<&Recipient>,
    exclude_table_data: &[String],
) -> Result<(), Error> {
    let partial = dir.join(format!("{name}.partial"));
    let bin = tool_bin(&target.bin_dir, "pg_dump");
    let mut args = connect_args(target);
    args.extend(DUMP_ARGS.map(str::to_string));
    args.extend(exclude_data_args(exclude_table_data));
    // sealed, the archive comes on pg_dump's stdout and only its sealed bytes are written (SEC-CLI-114)
    if recipient.is_none() {
        args.push("--file".to_string());
        args.push(partial.display().to_string());
    }
    // pg_dump writes into the file made here, so the dump is never readable by others while it runs (SEC-DAT-06)
    if let Err(err) = private_partial(&partial) {
        return Err(Error::new(format!("create {}", partial.display())).with_source(err));
    }
    let sealed = recipient.map(|recipient| (partial.as_path(), recipient));
    if let Err(err) = run_bounded_to(&bin, &args, &target.password, timeout, sealed) {
        remove_partial(&partial);
        return Err(err);
    }
    if let Err(err) = set_mode(&partial, 0o600) {
        remove_partial(&partial);
        return Err(Error::new(format!("chmod {}", partial.display())).with_source(err));
    }
    let published = dir.join(name);
    if let Err(err) = std::fs::rename(&partial, &published) {
        remove_partial(&partial);
        return Err(Error::new(format!("publish {name}")).with_source(err));
    }
    Ok(())
}

/// The `pg_dump` arguments that keep the definitions of the tables `patterns` name and none of their rows. A pattern
/// that names no table of the database dumped is no error.
fn exclude_data_args(patterns: &[String]) -> Vec<String> {
    patterns
        .iter()
        .map(|pattern| format!("--exclude-table-data={pattern}"))
        .collect()
}

/// An empty file at `path` that only this user may read (`0600`), an older partial one emptied.
fn private_partial(path: &Path) -> std::io::Result<()> {
    moqui_lib::private_fs::file_options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    moqui_lib::private_fs::restrict(path)
}

/// `from` set means a block incremental against that manifest. `None` is a full `pg_basebackup`.
/// A failed incremental is taken again as a full, except a `pg_hba` refusal or a timeout, which a
/// full would meet the same way.
fn take_physical(
    dir: &Path,
    target: &ToolTarget,
    name: &str,
    from: Option<IncrementalFrom>,
    fast_checkpoint: bool,
    timeout: Duration,
) -> Result<String, Error> {
    let partial = dir.join(format!("{name}.partial"));
    remove_partial(&partial);
    let bin = tool_bin(&target.bin_dir, "pg_basebackup");
    // `--dbname` is a connection string here, unlike `pg_dump`, where it is the database name.
    let mut args = basebackup_args(target);
    args.push("-D".to_string());
    args.push(partial.display().to_string());
    args.push("-X".to_string());
    args.push("stream".to_string());
    if fast_checkpoint {
        args.push("--checkpoint=fast".to_string());
    }
    if let Some(source) = &from {
        args.push(format!("--incremental={}", source.manifest.display()));
    }
    if let Err(err) = run_bounded(&bin, &args, &target.replication_password, timeout) {
        remove_partial(&partial);
        if from.is_some() && fallback_full(&err) {
            tracing::error!("incremental backup of {} failed, taking a full: {err}", target.prefix);
            return take_physical(dir, target, name, None, fast_checkpoint, timeout);
        }
        return Err(err);
    }
    let kind = if from.is_some() { "incremental" } else { "full" };
    if from.is_none() {
        let verify = tool_bin(&target.bin_dir, "pg_verifybackup");
        if let Err(err) = run_bounded(&verify, &[partial.display().to_string()], "", timeout) {
            remove_partial(&partial);
            return Err(err);
        }
    }
    let parent = from.as_ref().map(|source| source.parent.as_str()).unwrap_or("");
    if let Err(err) = std::fs::write(partial.join(SIDECAR), format!("kind={kind}\nparent={parent}\n")) {
        remove_partial(&partial);
        return Err(Error::new(format!("write the backup sidecar for {name}")).with_source(err));
    }
    if let Err(err) = publish_modes(&partial) {
        remove_partial(&partial);
        return Err(err);
    }
    let published = dir.join(name);
    if let Err(err) = std::fs::rename(&partial, &published) {
        remove_partial(&partial);
        return Err(Error::new(format!("publish {name}")).with_source(err));
    }
    Ok(kind.to_string())
}

fn next_incremental(
    dir: &Path,
    target: &ToolTarget,
    full_every: u32,
    chain: bool,
) -> Result<Option<IncrementalFrom>, Error> {
    let shown = show_summarize_wal(target)?;
    if !shown.eq_ignore_ascii_case("on") {
        tracing::info!(
            "summarize_wal is {shown} on {}; this backup is a full one, and the next start of this cluster turns summarize_wal on",
            target.prefix
        );
        return Ok(None);
    }
    let archives = physical_archives(dir, &target.prefix);
    let Some(full) = newest_full(&archives) else {
        return Ok(None);
    };
    let generation = generation(&archives, &full.name);
    if u32::try_from(generation.len()).unwrap_or(u32::MAX) >= full_every {
        tracing::info!(
            "the backup generation for {} holds {full_every} archives, so this one is a full",
            target.prefix
        );
        return Ok(None);
    }
    let parent = incremental_parent(&archives, full, &generation, chain);
    let manifest = dir.join(&parent.name).join("backup_manifest");
    if !manifest.is_file() {
        return Ok(None);
    }
    Ok(Some(IncrementalFrom {
        manifest,
        parent: parent.name.clone(),
    }))
}

/// What the next incremental is taken from: the generation's full, or with `chain` its newest archive, so each
/// incremental holds only the blocks changed since the one before it.
fn incremental_parent<'a>(
    archives: &'a [Physical],
    full: &'a Physical,
    generation: &HashSet<String>,
    chain: bool,
) -> &'a Physical {
    if !chain {
        return full;
    }
    archives
        .iter()
        .filter(|item| generation.contains(&item.name))
        .max_by_key(|item| item.stamp)
        .unwrap_or(full)
}

fn show_summarize_wal(target: &ToolTarget) -> Result<String, Error> {
    let mut conn = connect(target)?;
    let rows = conn.query_once("SHOW summarize_wal", &[])?;
    let Some((_, value)) = rows.first().and_then(|row| row.columns.first()) else {
        return Err(Error::new(format!(
            "SHOW summarize_wal returned no row on {}",
            target.prefix
        )));
    };
    match value {
        Value::String(text) => Ok(text.trim().to_string()),
        other => Err(Error::new(format!("SHOW summarize_wal returned {other:?}"))),
    }
}

fn connect(target: &ToolTarget) -> Result<PostgresConn, Error> {
    #[cfg(unix)]
    {
        PostgresDriver::unix_socket(&target.username, &target.database, &target.host)
            .port(target.port)
            .password(&target.password)
            .connect_postgres()
    }
    #[cfg(not(unix))]
    {
        PostgresDriver::tcp_no_tls(&target.username, &target.database, &target.host, target.port)
            .password(&target.password)
            .connect_postgres()
    }
}

fn physical_archives(dir: &Path, prefix: &str) -> Vec<Physical> {
    let mut found = Vec::new();
    for (name, path) in archives_or_none(dir) {
        let Some(parsed) = parse_archive_name(&name) else {
            continue;
        };
        if parsed.prefix != prefix || parsed.dump || !path.is_dir() {
            continue;
        }
        let (kind, parent) = read_sidecar(&path);
        let full = path.join("backup_manifest").is_file() && kind != "incremental" && parent.is_none();
        found.push(Physical {
            name,
            stamp: parsed.stamp,
            parent,
            full,
        });
    }
    found
}

fn newest_full(archives: &[Physical]) -> Option<&Physical> {
    archives.iter().filter(|item| item.full).max_by_key(|item| item.stamp)
}

/// The names of the full `full_name` and of every archive taken from it, directly or through another.
fn generation(archives: &[Physical], full_name: &str) -> HashSet<String> {
    let mut reached = HashSet::new();
    reached.insert(full_name.to_string());
    loop {
        let before = reached.len();
        for item in archives {
            if let Some(parent) = &item.parent {
                if reached.contains(parent.as_str()) {
                    reached.insert(item.name.clone());
                }
            }
        }
        if reached.len() == before {
            break;
        }
    }
    reached
}

/// A stamp no archive of `prefixes` has yet: one for every target of a run, so the archives of one cluster's databases
/// share it and a restore finds them together ([`super::embedded::sibling_dumps`]).
fn fresh_stamp(dir: &Path, prefixes: &[&str], dump: bool) -> Timestamp {
    let mut stamp = Timestamp::now();
    for _ in 0..60 {
        let taken = prefixes.iter().any(|prefix| {
            let name = archive_name(prefix, stamp, Tier::Daily, dump);
            let sealed = format!("{name}{SEALED}");
            [name.as_str(), sealed.as_str()]
                .iter()
                .any(|name| dir.join(name).exists() || dir.join(format!("{name}.partial")).exists())
        });
        if !taken {
            return stamp;
        }
        stamp = stamp.checked_add(SignedDuration::from_secs(1)).unwrap_or(stamp);
    }
    stamp
}

fn archives_for_retain(dir: &Path, prefix: &str) -> Vec<ArchiveIn> {
    let mut archives = Vec::new();
    for (name, path) in archives_or_none(dir) {
        let Some(parsed) = parse_archive_name(&name) else {
            continue;
        };
        if parsed.prefix != prefix {
            continue;
        }
        let parent = if path.is_dir() { read_sidecar(&path).1 } else { None };
        archives.push(ArchiveIn { name, parent });
    }
    archives
}

/// [`archive_entries`] for the work on this directory alone: with none the next backup is a full one and nothing is rotated.
fn archives_or_none(dir: &Path) -> Vec<(String, PathBuf)> {
    archive_entries(dir).unwrap_or_else(|err| {
        tracing::error!("{err}");
        Vec::new()
    })
}

/// The archives in `dir`. A directory or an entry that cannot be read is an error, never a shorter list: the mirror deletes
/// the remote copy of each archive that is not in it.
fn archive_entries(dir: &Path) -> Result<Vec<(String, PathBuf)>, Error> {
    let unread = |err| Error::new(format!("list backup directory {}", dir.display())).with_source(err);
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(unread)? {
        let entry = entry.map_err(unread)?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.ends_with(".partial") || !is_archive_name(&name) {
            continue;
        }
        found.push((name, entry.path()));
    }
    Ok(found)
}

fn scan_keep(dir: &Path) -> Result<Vec<KeptArchive>, Error> {
    let mut keep: Vec<KeptArchive> = archive_entries(dir)?
        .into_iter()
        .map(|(name, path)| KeptArchive { name, path })
        .collect();
    keep.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(keep)
}

/// Renames, deletes and sidecar rewrites on disk. Returns what was renamed, removed and rewritten.
fn apply_plan(dir: &Path, plan: &RetainPlan) -> (Vec<(String, String)>, Vec<String>, Vec<String>) {
    let mut renames = Vec::new();
    for (old, new) in &plan.renames {
        if let Err(err) = std::fs::rename(dir.join(old), dir.join(new)) {
            tracing::error!("could not promote {old} to {new}: {err}");
            continue;
        }
        renames.push((old.clone(), new.clone()));
    }
    let mut rewritten = Vec::new();
    for (child, parent) in &plan.parent_updates {
        if rewrite_parent(dir, child, parent) {
            rewritten.push(child.clone());
        }
    }
    let mut removed = Vec::new();
    for name in &plan.deletes {
        if let Err(err) = remove_archive(&dir.join(name)) {
            tracing::error!("could not remove backup archive {name}: {err}");
            continue;
        }
        removed.push(name.clone());
    }
    (renames, removed, rewritten)
}

fn rewrite_parent(dir: &Path, child: &str, parent: &str) -> bool {
    let path = dir.join(child).join(SIDECAR);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut kind = "incremental".to_string();
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("kind=") {
            if !value.trim().is_empty() {
                kind = value.trim().to_string();
            }
        }
    }
    if let Err(err) = std::fs::write(&path, format!("kind={kind}\nparent={parent}\n")) {
        tracing::error!("could not update the parent of {child}: {err}");
        return false;
    }
    true
}

fn read_sidecar(dir: &Path) -> (String, Option<String>) {
    let Ok(text) = std::fs::read_to_string(dir.join(SIDECAR)) else {
        return (String::new(), None);
    };
    let mut kind = String::new();
    let mut parent = None;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("kind=") {
            kind = value.trim().to_string();
        } else if let Some(value) = line.strip_prefix("parent=") {
            let value = value.trim();
            if !value.is_empty() {
                parent = Some(value.to_string());
            }
        }
    }
    (kind, parent)
}

fn backup_directory(request: &BackupRequest, runtime: &Path, targets: &[ToolTarget]) -> Result<PathBuf, Error> {
    // a relative directory (a job's name under db/backup, a relative conf value) is under the runtime directory
    let raw = match &request.backup_dir {
        Some(path) if path.is_absolute() => path.clone(),
        Some(path) => runtime.join(path),
        None => runtime.join("db").join("backup"),
    };
    let resolved = resolve_path(&raw)?;
    ensure_outside(&resolved, targets)?;
    moqui_lib::private_fs::create_dir_all(&resolved)
        .map_err(|err| Error::new(format!("create backup directory {}", resolved.display())).with_source(err))?;
    Ok(resolved)
}

fn resolve_path(raw: &Path) -> Result<PathBuf, Error> {
    let mut existing = raw.to_path_buf();
    let mut missing = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name().map(std::ffi::OsStr::to_os_string) else {
            break;
        };
        missing.push(name);
        match existing.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => existing = parent.to_path_buf(),
            _ => break,
        }
    }
    if !existing.exists() {
        existing = PathBuf::from(".");
    }
    let mut resolved = std::fs::canonicalize(&existing)
        .map_err(|err| Error::new(format!("resolve {}", existing.display())).with_source(err))?;
    for name in missing.into_iter().rev() {
        resolved.push(name);
    }
    Ok(resolved)
}

fn ensure_outside(backup: &Path, targets: &[ToolTarget]) -> Result<(), Error> {
    for target in targets {
        let data = std::fs::canonicalize(&target.data_dir).unwrap_or_else(|_| target.data_dir.clone());
        if backup.starts_with(&data) || data.starts_with(backup) {
            return Err(Error::new(format!(
                "backup directory {} has to sit outside the data directory {}",
                backup.display(),
                data.display()
            )));
        }
    }
    Ok(())
}

fn require_incremental_tools(targets: &[ToolTarget]) -> Result<(), Error> {
    for target in targets {
        for name in ["pg_basebackup", "pg_verifybackup", "pg_combinebackup"] {
            let path = tool_bin(&target.bin_dir, name);
            if !path.is_file() {
                return Err(Error::new(format!(
                    "incremental backup needs {} and it is not in {}",
                    path.display(),
                    target.bin_dir.display()
                )));
            }
        }
    }
    Ok(())
}

fn basebackup_args(target: &ToolTarget) -> Vec<String> {
    vec![
        "--username".to_string(),
        target.replication_username.clone(),
        "--port".to_string(),
        target.port.to_string(),
        "--no-password".to_string(),
        "--host".to_string(),
        target.host.clone(),
    ]
}

fn connect_args(target: &ToolTarget) -> Vec<String> {
    vec![
        "--username".to_string(),
        target.username.clone(),
        "--port".to_string(),
        target.port.to_string(),
        "--dbname".to_string(),
        target.database.clone(),
        "--no-password".to_string(),
        "--host".to_string(),
        target.host.clone(),
    ]
}

fn tool_bin(bin_dir: &Path, name: &str) -> PathBuf {
    #[cfg(windows)]
    {
        bin_dir.join(format!("{name}.exe"))
    }
    #[cfg(not(windows))]
    {
        bin_dir.join(name)
    }
}

fn fallback_full(err: &Error) -> bool {
    let text = err.to_string().to_lowercase();
    !text.contains("pg_hba") && !text.contains("timed out")
}

fn run_bounded(bin: &Path, args: &[String], password: &str, timeout: Duration) -> Result<(), Error> {
    run_bounded_to(bin, args, password, timeout, None)
}

/// What a tool wrote on its stdout, sealed to `recipient` and written to `path` (made empty and owner-only before),
/// as it comes; the bytes written.
fn seal_stdout(stdout: impl std::io::Read, path: &Path, recipient: &Recipient) -> Result<u64, Error> {
    let io = |err: std::io::Error| Error::new(format!("seal the dump into {}", path.display())).with_source(err);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(io)?;
    let mut sealed = Encryptor::new(std::io::BufWriter::new(file), recipient)?;
    let mut stdout = stdout;
    let copied = std::io::copy(&mut stdout, &mut sealed).map_err(io)?;
    let file = sealed
        .finish()
        .map_err(io)?
        .into_inner()
        .map_err(|err| io(err.into_error()))?;
    file.sync_all().map_err(io)?;
    Ok(copied)
}

/// Run a Postgres tool with `password`, killing its process group past `timeout`; with `sealed`, its stdout (a
/// `pg_dump` archive) is sealed to the recipient into the path as it comes ([`seal_stdout`]).
pub(crate) fn run_bounded_to(
    bin: &Path,
    args: &[String],
    password: &str,
    timeout: Duration,
    sealed: Option<(&Path, &Recipient)>,
) -> Result<(), Error> {
    let name = bin
        .file_name()
        .and_then(|text| text.to_str())
        .unwrap_or("postgres tool");
    let mut command = Command::new(bin);
    command
        .args(args)
        .env("PGPASSWORD", password)
        .stdin(Stdio::null())
        .stdout(if sealed.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|err| Error::new(format!("run {}", bin.display())).with_source(err))?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr {
            use std::io::Read;
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    // the sealing reads the pipe as the tool fills it; it ends when the tool closes it
    let sealer = match (sealed, child.stdout.take()) {
        (Some((path, recipient)), Some(stdout)) => {
            let (path, recipient) = (path.to_path_buf(), recipient.clone());
            Some(std::thread::spawn(move || seal_stdout(stdout, &path, &recipient)))
        }
        _ => None,
    };
    let sealed_result = |sealer: Option<std::thread::JoinHandle<Result<u64, Error>>>| match sealer {
        Some(sealer) => sealer
            .join()
            .unwrap_or_else(|_| Err(Error::new("the dump's sealing stopped")))
            .map(|_| ()),
        None => Ok(()),
    };
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                kill_group(&mut child);
                let _ = reader.join();
                let _ = sealed_result(sealer);
                return Err(Error::new(format!(
                    "{name} timed out after {} seconds",
                    timeout.as_secs()
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(err) => {
                kill_group(&mut child);
                let _ = reader.join();
                let _ = sealed_result(sealer);
                return Err(Error::new(format!("wait for {name}")).with_source(err));
            }
        }
    };
    let stderr = reader.join().unwrap_or_default();
    // a sealing that failed (a full disk) is the cause of a tool that then failed on its closed pipe
    let sealing = sealed_result(sealer);
    if !status.success() {
        return Err(match sealing {
            Err(err) => err,
            Ok(()) => tool_error(name, &status, &stderr),
        });
    }
    sealing
}

fn tool_error(name: &str, status: &std::process::ExitStatus, stderr: &[u8]) -> Error {
    let detail = String::from_utf8_lossy(stderr);
    let detail = detail.trim();
    if detail.contains("pg_hba") {
        return Error::new(format!(
            "{name} was refused by pg_hba.conf; the backup leaves that file unchanged: {detail}"
        ));
    }
    Error::new(format!("{name} exited {status}: {detail}"))
}

#[cfg(unix)]
fn kill_group(child: &mut std::process::Child) {
    // by kill(2), not the `kill` program: procps-ng 4.0.4's before Debian's 4.0.4-8 (Ubuntu 24.04's) misreads a
    // negative pid as an option and may signal every process of the user (procps-ng commit bfbaf43a)
    if let Some(pid) = i32::try_from(child.id()).ok().and_then(rustix::process::Pid::from_raw) {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(not(unix))]
fn kill_group(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// The file a backup holds an exclusive lock on for its run, in the backup directory.
const DIR_LOCK: &str = ".backup.lock";

/// A backup directory's lock while it is held. It is given up by name: a child process that starts at that moment has the
/// file open too until its own program runs, and closing this one alone would leave the directory locked until then.
#[derive(Debug)]
struct DirLock(std::fs::File);

impl Drop for DirLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// An exclusive lock on the backup directory's [`DIR_LOCK`] for one run, released when it drops. A run that
/// finds it held fails: two backups in one directory remove each other's unfinished archives and retire each other's
/// tiers. The job's `ServiceJobRunLock` keeps the schedule and a run asked for apart; this also covers a run that took
/// no job lock. A file system that cannot lock is logged and the run goes on.
fn lock_backup_dir(dir: &Path) -> Result<Option<DirLock>, Error> {
    let path = dir.join(DIR_LOCK);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|err| Error::new(format!("open the backup lock {}", path.display())).with_source(err))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(DirLock(file))),
        Err(std::fs::TryLockError::WouldBlock) => Err(Error::new(format!(
            "another backup is running in {} (it holds {DIR_LOCK}); this one was not started",
            dir.display()
        ))),
        Err(std::fs::TryLockError::Error(err)) => {
            tracing::warn!("the backup lock {} was not taken: {err}", path.display());
            Ok(None)
        }
    }
}

fn sweep_partials(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.ends_with(".partial") {
            remove_partial(&entry.path());
        }
    }
}

fn remove_partial(path: &Path) {
    if let Err(err) = remove_archive(path) {
        tracing::error!("could not remove backup partial {}: {err}", path.display());
    }
}

fn remove_archive(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

fn publish_modes(path: &Path) -> Result<(), Error> {
    if path.is_dir() {
        set_mode(path, 0o700).map_err(|err| Error::new(format!("chmod {}", path.display())).with_source(err))?;
        let mut dirs = vec![path.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            let entries = std::fs::read_dir(&dir)
                .map_err(|err| Error::new(format!("list {}", dir.display())).with_source(err))?;
            for entry in entries {
                let entry = entry.map_err(|err| Error::new(format!("list {}", dir.display())).with_source(err))?;
                let child = entry.path();
                if child.is_dir() {
                    set_mode(&child, 0o700)
                        .map_err(|err| Error::new(format!("chmod {}", child.display())).with_source(err))?;
                    dirs.push(child);
                } else {
                    set_mode(&child, 0o600)
                        .map_err(|err| Error::new(format!("chmod {}", child.display())).with_source(err))?;
                }
            }
        }
    } else {
        set_mode(path, 0o600).map_err(|err| Error::new(format!("chmod {}", path.display())).with_source(err))?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> std::io::Result<()> {
    Ok(())
}

fn bytes_of(path: &Path) -> u64 {
    if path.is_file() {
        return std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    }
    let mut total = 0u64;
    let mut dirs = vec![path.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let child = entry.path();
            if child.is_dir() {
                dirs.push(child);
            } else if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
