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

//! The database and booted factory a test run uses.
//!
//! - `fresh`: a scratch runtime (the runtime's `conf` copied, `components/base` and each component linked) with its own
//!   embedded Postgres, loaded with every data type. Removed when the run ends, unless kept.
//! - `snapshot`: the same, but the loaded database is dumped to the suite's private directory or, for a standalone
//!   run, `runtime/save/test-<hash>/moqui.dump`, by a hash of the
//!   components the load reads, their entity and data files and the day; a later run that day that loads the same
//!   components with the same files restores the dump instead of loading. When a run ends it removes the other
//!   snapshots, superseded by a later day or changed files, that no run has used for an hour ([`prune_snapshots`]).
//! - `existing`: the runtime's own database as it is, the way `gradle test` ran against a loaded database. Tests change
//!   its data.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::load_feed::LoadFailure;
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;

use crate::db::entity_db::EntityDb;

use super::DbMode;

/// A booted factory, with a loaded database for processes that run specs. Dropping it closes the
/// database and removes a scratch runtime.
pub struct TestFixture {
    // Field order is drop order: the factory and facade go before the database they use.
    pub factory: Arc<ExecutionContextFactory>,
    facade: Option<EntityFacade>,
    /// The sim overlay cluster, started at a test's first `enter_sim` (Try in sim, an approval's preview), as a server
    /// has it; dropped after the facade.
    sim: Option<Arc<crate::db::sim::SimOverlay>>,
    _search: Option<crate::search::SearchStore>,
    /// Keep the configured PDF engine alive for specs and background jobs, just as the server does.
    pdf: Option<crate::PdfSlot>,
    db: Option<EntityDb>,
    /// The scratch runtime to remove, when there is one.
    scratch: Option<PathBuf>,
    /// The snapshot this run restored or made. A standalone run prunes old snapshots at its end.
    snapshot: Option<PathBuf>,
    /// The data files the database is missing, when the run loaded it: the specs run, and the run does not pass.
    pub failed_files: Vec<LoadFailure>,
    /// Whether the run is on a scratch runtime (`fresh`, `snapshot`), removed or kept, rather than the runtime itself.
    pub on_scratch: bool,
    pub runtime_dir: PathBuf,
    /// Where `moqui.log` is written: the runtime's own log directory, which outlives a scratch runtime.
    pub log_dir: Option<PathBuf>,
}

impl Drop for TestFixture {
    fn drop(&mut self) {
        crate::wait_for_workers(&self.factory, std::time::Duration::from_secs(30));
        // As a server stops: the workers, the scheduler and a background hit flush end, the last hits are written,
        // and the tools close, all while the database is still up.
        self.factory.shutdown();

        drop(self.facade.take());
        drop(self.sim.take());
        drop(self.pdf.take());
        drop(self.db.take());
        if let Some(scratch) = self.scratch.take() {
            super::interrupt::untrack(&scratch);
            super::interrupt::remove_scratch(&scratch);
        }
        // the snapshots this run did not use, at its end: a later run today restores this one
        if let Some(snapshot) = self.snapshot.take() {
            if let Some(save) = snapshot.parent() {
                prune_snapshots(save, &snapshot);
            }
        }
    }
}

impl TestFixture {
    /// Shut the factory and the database down as a drop does, and leave the scratch runtime for a server to run on
    /// (`moqui test --serve`). Returns the scratch runtime to remove once that server stops: none when it is kept.
    pub fn close_keeping_runtime(mut self) -> Option<PathBuf> {
        // the snapshots are pruned by the drop below all the same
        let scratch = self.scratch.take();
        drop(self);
        scratch
    }
}

/// Open the database a run uses and boot a factory on it.
pub fn open(runtime: &Path, framework: &Path, mode: DbMode, keep: bool) -> Result<TestFixture, Error> {
    open_fixture(runtime, framework, mode, keep, Role::Runner)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Runner,
    Coordinator,
}

/// Make the snapshot once on a miss. The coordinator needs the same conf and component order as a worker,
/// but only workers run specs, so leave restoring and opening the database to them.
pub(super) fn prepare_workers(
    runtime: &Path,
    framework: &Path,
    components: &mut Vec<super::TestComponent>,
) -> Result<Vec<LoadFailure>, Error> {
    let mut fixture = open_fixture(runtime, framework, DbMode::Snapshot, false, Role::Coordinator)?;
    super::drop_unloaded(components, &fixture.factory);
    super::order_by_load(components, &fixture.factory);
    Ok(std::mem::take(&mut fixture.failed_files))
}

fn open_fixture(runtime: &Path, framework: &Path, mode: DbMode, keep: bool, role: Role) -> Result<TestFixture, Error> {
    let runtime = canonical(runtime)?;
    let framework = canonical(framework)?;
    // The first attach wins: the log files stay in the runtime's log directory, not a scratch runtime that goes.
    let log_dir = crate::logging::attach_files(&runtime, None);
    let mut prepared = Prepared::default();
    let (run_runtime, scratch) = match mode {
        DbMode::None => return Err(Error::new("--db none does not open a database")),
        DbMode::Existing => (runtime.clone(), None),
        DbMode::Fresh | DbMode::Snapshot => {
            let install = crate::db::embedded::shared_install_dir(&runtime, &runtime.join("db/embedded"));
            super::interrupt::remove_stale(&scratch_parent(&runtime), &install);
            let scratch = scratch_runtime(&runtime)?;
            // from here a signal stops its Postgres and removes it; the drop of the fixture does when the run ends
            super::interrupt::track(&scratch, install, keep);
            if keep {
                let _ = std::fs::write(scratch.join(super::interrupt::KEEP_MARK), "");
            }
            match prepare_database(&runtime, &framework, &scratch, mode, role) {
                Ok(database) => prepared = database,
                Err(err) => {
                    if !keep {
                        super::interrupt::untrack(&scratch);
                        super::interrupt::remove_scratch(&scratch);
                    }
                    return Err(err);
                }
            }
            (scratch.clone(), (!keep).then_some(scratch))
        }
    };
    if keep {
        if let Some(path) = scratch.as_ref().or(Some(&run_runtime)) {
            tracing::info!("Test runtime is {}", path.display());
        }
    }
    let factory = match super::boot_test_factory(&run_runtime, &framework) {
        Ok(factory) => factory,
        Err(err) => {
            if let Some(scratch) = scratch {
                super::interrupt::untrack(&scratch);
                super::interrupt::remove_scratch(&scratch);
            }
            return Err(err);
        }
    };
    let mut fixture = TestFixture {
        factory,
        facade: None,
        sim: None,
        _search: None,
        pdf: None,
        db: None,
        on_scratch: run_runtime != runtime,
        scratch,
        // moq owns the private suite directory. Only prune standalone snapshots under runtime/save.
        snapshot: prepared.snapshot.filter(|path| path.starts_with(runtime.join("save"))),
        failed_files: prepared.failed_files,
        runtime_dir: run_runtime,
        log_dir,
    };
    if role == Role::Runner {
        attach_database(&mut fixture)?;
    }
    Ok(fixture)
}

fn canonical(dir: &Path) -> Result<PathBuf, Error> {
    std::fs::canonicalize(dir)
        .map_err(|err| Error::new(format!("could not resolve {}", dir.display())).with_source(err))
}

fn io(context: &str) -> impl Fn(std::io::Error) -> Error + '_ {
    move |err| Error::new(context.to_string()).with_source(err)
}

/// Keep the test databases with their runtime. Windows theseus needs a short path that fits in MAX_PATH.
fn scratch_parent(runtime: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from("/tmp")
    } else {
        runtime.join("tmp")
    }
}

/// A private scratch runtime: the conf copied, component sets and the instance conf, shared Postgres install and
/// downloaded Chromium linked. On Windows directory links are junctions. A failure removes what was already linked.
fn scratch_runtime(runtime: &Path) -> Result<PathBuf, Error> {
    use moqui_core::context::layout::{self, Set};
    let parent = scratch_parent(runtime);
    moqui_lib::private_fs::create_dir_all(&parent).map_err(io("could not create the scratch parent directory"))?;
    let scratch = moqui_lib::private_fs::new_dir_in(&parent, &format!("mt-{}", std::process::id()))
        .map_err(io("could not create the scratch runtime"))?;
    let built = (|| -> Result<(), Error> {
        std::fs::create_dir_all(layout::set_dir(&scratch, Set::Addon))
            .map_err(io("could not create the scratch runtime"))?;
        let cluster = scratch.join("db/embedded");
        moqui_lib::private_fs::create_dir_all(&cluster).map_err(io("could not create the scratch db directory"))?;
        std::fs::write(cluster.join(crate::db::embedded::SCRATCH_MARK), "")
            .map_err(io("could not mark the scratch cluster"))?;
        copy_files(&runtime.join("conf"), &scratch.join("conf"))?;
        for set in Set::ALL {
            let dir = layout::set_dir(runtime, set);
            if set == Set::Addon {
                for (_, component) in layout::component_dirs(runtime, &[set]) {
                    if let Some(name) = component.file_name() {
                        link(&component, &layout::set_dir(&scratch, set).join(name))?;
                    }
                }
            } else if dir.is_dir() {
                link(&dir, &layout::set_dir(&scratch, set))?;
            }
        }
        // The sets' manifest the runtime reads: its own file, linked; else the one built into the binary, which the vfs
        // mounts on the runtime (embedded_files::mount) and not on the scratch, so a restored snapshot's boot, which
        // mounts nothing (a load mounts its runtime), would find no manifest and load the framework alone; written out.
        let manifest = layout::manifest(runtime);
        if manifest.is_file() {
            link(&manifest, &layout::manifest(&scratch))?;
        } else {
            match moqui_lib::vfs::read(&manifest) {
                Ok(text) => std::fs::write(layout::manifest(&scratch), text)
                    .map_err(io("could not write the scratch components.xml"))?,
                Err(err) => tracing::warn!(
                    path = %manifest.display(),
                    error = %err,
                    "the runtime has no components.xml, on disk or built in: the scratch runtime loads the framework alone"
                ),
            }
        }
        // The real runtime's install, after any move from where an earlier build put it.
        let install = crate::db::embedded::shared_install_dir(runtime, &runtime.join("db/embedded"));
        if let Some(root) = install.parent() {
            std::fs::create_dir_all(root).map_err(io("could not create the install directory"))?;
            link(root, &scratch.join("install"))?;
        }
        let instance_conf = runtime.join("MoquiConf.xml");
        if instance_conf.is_file() {
            link(&instance_conf, &scratch.join("MoquiConf.xml"))?;
        }
        // the Chromium of ./moq chromium-download, which PDF finds in the runtime it boots on
        // (chromium::downloaded_chromium)
        if runtime.join("chromium").is_dir() {
            link(&runtime.join("chromium"), &scratch.join("chromium"))?;
        }
        Ok(())
    })();
    if let Err(err) = built {
        super::interrupt::remove_scratch(&scratch);
        return Err(err);
    }
    Ok(scratch)
}

/// [`moqui_lib::fs_link::link`]. On Windows a file on the same volume is a hard link, so a later write of
/// `MoquiConf.xml` is the file the scratch reads; one on another volume is copied. The files a scratch runtime links are
/// `MoquiConf.xml` and `components/components.xml`.
fn link(from: &Path, to: &Path) -> Result<(), Error> {
    moqui_lib::fs_link::link(from, to)
        .map_err(|err| Error::new(format!("could not link {}", to.display())).with_source(err))
}

/// The runtime's `conf` with its subdirectories: a `MOQUI_CONF` may name a topology's conf, as
/// `conf/edge/MoquiEdgeConf.xml`. A symbolic link to a directory is not followed, so a loop cannot hold the copy up.
fn copy_files(from: &Path, to: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(to).map_err(io("could not create the scratch conf"))?;
    let entries = std::fs::read_dir(from).map_err(io("could not read the runtime conf"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            copy_files(&path, &to.join(entry.file_name()))?;
        } else if path.is_file() {
            std::fs::copy(&path, to.join(entry.file_name())).map_err(io("could not copy the runtime conf"))?;
        }
    }
    Ok(())
}

/// The test database of a run.
#[derive(Default)]
struct Prepared {
    /// The snapshot's directory when the run restored or made one.
    snapshot: Option<PathBuf>,
    /// The data files that failed to load. A snapshot is saved only without any, so a restored database has none.
    failed_files: Vec<LoadFailure>,
}

/// Load the test database into `scratch`, or restore it from its snapshot. A data file that fails is named and the run
/// goes on without its rows, so one component's broken file does not stop the specs of the others.
fn prepare_database(
    runtime: &Path,
    framework: &Path,
    scratch: &Path,
    mode: DbMode,
    role: Role,
) -> Result<Prepared, Error> {
    let cluster = scratch.join("db/embedded");
    let dump = match mode {
        DbMode::Snapshot => Some(
            std::env::var_os("MOQUI_TEST_SNAPSHOT_DIR")
                .filter(|dir| !dir.is_empty())
                .map_or_else(|| runtime.join("save"), PathBuf::from)
                .join(format!("test-{:016x}", data_hash(scratch, framework)?))
                .join("moqui.dump"),
        ),
        _ => None,
    };
    // a snapshot is whole only with the seal its encrypted fields and the cluster's password are under: one with no
    // seal.json beside its dump (made before S4's test seal, or a save stopped part way) is made again
    if let Some(dir) = dump
        .as_ref()
        .and_then(|dump| dump.parent())
        .filter(|dir| dir.join("moqui.dump").is_file() && !dir.join(RUNTIME_SEAL).is_file())
    {
        tracing::warn!("The test snapshot {} has no seal.json: it is made again", dir.display());
        if let Err(err) = std::fs::remove_dir_all(dir) {
            tracing::error!("could not remove {}: {err}", dir.display());
        }
    }
    if let Some(dump) = dump.as_ref().filter(|dump| dump.is_file()) {
        let started = Instant::now();
        if let Some(dir) = dump.parent() {
            restore_runtime_env(dir, scratch)?;
        }
        if role == Role::Runner {
            tracing::warn!("Restoring the test database from {}", dump.display());
            crate::db::embedded::load_save(scratch, &cluster, dump)?;
            tracing::warn!("Restored in {:.1}s", started.elapsed().as_secs_f64());
        }
        let dir = dump.parent().map(Path::to_path_buf);
        if let Some(dir) = &dir {
            mark_used(dir);
        }
        return Ok(Prepared {
            snapshot: dir,
            ..Prepared::default()
        });
    }
    let started = Instant::now();
    tracing::warn!("Loading the test database (all data types) in {}", scratch.display());
    let flags = crate::LoadFlags {
        data_types: Some(vec!["all".to_string()]),
        // a snapshot keeps the artifact index of a dev instance, so each spec's server does not build it again from
        // every component's files (the dev-aide specs; moqui-devkit index)
        build_artifact_index: matches!(mode, DbMode::Snapshot),
        // the specs' own database, whatever the purpose of the conf
        confirm_demo_data: true,
        ..crate::LoadFlags::default()
    };
    let report = crate::load_data(scratch, framework, &cluster, &flags)?;
    tracing::warn!("Loaded in {:.1}s", started.elapsed().as_secs_f64());
    if !report.failed_files.is_empty() {
        // not saved: a later run would restore it and pass without the rows
        print!("{}", super::report::missing_data(&report.failed_files));
        return Ok(Prepared {
            snapshot: None,
            failed_files: report.failed_files,
        });
    }
    if let Some(dir) = dump.as_deref().and_then(Path::parent) {
        // in a directory of this run's own, put in place once whole: a run that stops in the save leaves no snapshot,
        // and two runs that load at once never mix one's dump with the other's seal
        let making = dir.with_extension(format!("{}.making", std::process::id()));
        let _ = std::fs::remove_dir_all(&making);
        std::fs::create_dir_all(&making).map_err(io("could not create the snapshot directory"))?;
        mark_used(&making);
        let saved = keep_runtime_env(scratch, &making)
            .and_then(|()| crate::db::embedded::save_db(scratch, &cluster, &making.join("moqui.dump")).map(drop))
            .and_then(|()| place_snapshot(&making, dir));
        if saved.is_err() {
            let _ = std::fs::remove_dir_all(&making);
        }
        saved?;
        tracing::warn!("Saved the test database to {}", dir.display());
        return Ok(Prepared {
            snapshot: Some(dir.to_path_buf()),
            ..Prepared::default()
        });
    }
    Ok(Prepared::default())
}

/// Put the whole snapshot at `making` in place at `dir`. Where another run put its own there first, that one stays, as a
/// run may be restoring it, and this one goes: the two are loads of the same files.
fn place_snapshot(making: &Path, dir: &Path) -> Result<(), Error> {
    match std::fs::rename(making, dir) {
        Ok(()) => Ok(()),
        Err(_) if dir.join("moqui.dump").is_file() => {
            std::fs::remove_dir_all(making).map_err(io("could not remove a test snapshot another run had made"))
        }
        Err(err) => Err(io("could not put the test snapshot in place")(err)),
    }
}

/// The loader's `runtime/.env`, kept beside a snapshot's dump: the settings the load ran with.
const RUNTIME_ENV: &str = "runtime.env";
/// The loader's `db/seal.json`, kept beside a snapshot's dump: the crypt pass the encrypted fields of the dump were
/// written with, the cluster's password and the SecretValue data key (plans/archive/Sealed-Secrets.md S4).
const RUNTIME_SEAL: &str = "seal.json";

/// Keep the scratch runtime's `.env` and `seal.json` with the snapshot at `dir`, so a run that restores it (each worker
/// of a run with several) reads the encrypted fields and the stored secrets with the loader's keys rather than new
/// ones it makes. One that is not there is not kept.
fn keep_runtime_env(scratch: &Path, dir: &Path) -> Result<(), Error> {
    let env = scratch.join(".env");
    if env.is_file() {
        std::fs::copy(&env, dir.join(RUNTIME_ENV)).map_err(io("could not keep the test runtime's .env"))?;
    }
    let seal = moqui_core::seal::file::path_in(scratch);
    if seal.is_file() {
        std::fs::copy(&seal, dir.join(RUNTIME_SEAL)).map_err(io("could not keep the test runtime's seal.json"))?;
    }
    Ok(())
}

/// Put the `.env` and `seal.json` kept with the snapshot at `dir` in the scratch runtime before it boots; a snapshot
/// made before they were kept has none, and its encrypted fields read as the run's own keys find them.
fn restore_runtime_env(dir: &Path, scratch: &Path) -> Result<(), Error> {
    let kept = dir.join(RUNTIME_ENV);
    if kept.is_file() {
        std::fs::copy(&kept, scratch.join(".env")).map_err(io("could not restore the test runtime's .env"))?;
    }
    let kept = dir.join(RUNTIME_SEAL);
    if kept.is_file() {
        let seal = moqui_core::seal::file::path_in(scratch);
        if let Some(parent) = seal.parent() {
            std::fs::create_dir_all(parent).map_err(io("could not create the test runtime's db directory"))?;
        }
        std::fs::copy(&kept, &seal).map_err(io("could not restore the test runtime's seal.json"))?;
    }
    Ok(())
}

/// The file whose change time is a snapshot's last use: written at each restore and at its save.
const USED_MARK: &str = "used";
/// How long a snapshot no run has used is kept: another run of the same runtime may be restoring it now.
const SNAPSHOT_IDLE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Note that a run restored or made the snapshot at `dir` now. A failure is logged: the snapshot is then pruned by its
/// dump's age, as before the mark.
fn mark_used(dir: &Path) {
    if let Err(err) = std::fs::write(dir.join(USED_MARK), "") {
        tracing::warn!(error = %err, path = %dir.display(), "could not mark a test snapshot used");
    }
}

/// Remove the test snapshots (`test-*`) under `save` other than `kept`, each once no run has used it for
/// [`SNAPSHOT_IDLE`]: a snapshot is good for its day and its components' files, so another one is superseded, and the
/// hour leaves one a concurrent run of this runtime is restoring. Its last use is its [`USED_MARK`]'s change time, else
/// its dump's. A failure to remove one is logged (one already gone is not); the others still go.
fn prune_snapshots(save: &Path, kept: &Path) {
    let Ok(entries) = std::fs::read_dir(save) else {
        return;
    };
    let Some(cutoff) = SystemTime::now().checked_sub(SNAPSHOT_IDLE) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_snapshot = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("test-"));
        if !is_snapshot || path == kept {
            continue;
        }
        let used = [USED_MARK, "moqui.dump"]
            .iter()
            .find_map(|name| std::fs::metadata(path.join(name)).and_then(|meta| meta.modified()).ok());
        if used.is_some_and(|used| used < cutoff) {
            match std::fs::remove_dir_all(&path) {
                Ok(()) => tracing::info!(path = %path.display(), "removed a test snapshot no run has used for an hour"),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    tracing::warn!(error = %err, path = %path.display(), "could not remove an old test snapshot")
                }
            }
        }
    }
}

/// A hash of the crate version and of what the load of `scratch` reads: the components a factory on it loads, by name
/// in load order (the conf and the instance purpose decide them: a dev component such as example loads only on a dev
/// instance), and the name, size and change time of each one's entity and data files, which hold the schema and the
/// data, and of the framework's conf files. A snapshot is made again when a file changes or a run loads another set of components: a server on a conf
/// without the dev components once saved a snapshot that a run with example then restored, without example's tables.
/// The day is part of the key: the demo data is dated from its load, so a snapshot is good for the day it was made.
/// The binary is not part of the key, so a relink keeps the snapshots (plans/archive/Test-Reduction.md, "Cheaper
/// machinery"), but the artifact index's extraction version is (`moqui_devkit::index::EXTRACT_VERSION`); after a
/// change to how the binary loads data, remove `runtime/save/test-*`.
fn data_hash(scratch: &Path, framework: &Path) -> Result<u64, Error> {
    let mut hasher = DefaultHasher::new();
    env!("CARGO_PKG_VERSION").hash(&mut hasher);
    // what a snapshot holds besides the data: the artifact index of a dev instance since this mark, read by the
    // extraction rules of this version (a binary of another version reads every file again in each spec's server)
    "artifact-index".hash(&mut hasher);
    moqui_devkit::index::EXTRACT_VERSION.hash(&mut hasher);
    // The day of the load, local: the demo data is dated from it (a task due today, an invoice ten days overdue), so a
    // snapshot of yesterday's load reads as a day old to the specs that count on it.
    jiff::ZonedDateTime::now().date().to_string().hash(&mut hasher);
    hash_tree(&framework.join("entity"), &mut hasher);
    // the moqui.test entities, which the framework's test/MoquiConf.xml adds
    hash_tree(&framework.join("test/entity"), &mut hasher);
    hash_tree(&framework.join("data"), &mut hasher);
    // the default conf: the datasources and which secrets the load generates under which names (its `.env` goes with
    // the dump), so a snapshot of another conf is not restored into this one's keys (plans/archive/Conf-Paths.md §5)
    hash_tree(&framework.join("conf"), &mut hasher);
    let components = moqui_core::context::discover_components(scratch, framework)
        .map_err(|err| Error::new(format!("could not list the components of the test runtime: {err}")))?;
    for component in components {
        component.name.hash(&mut hasher);
        // the directory the scratch runtime links, the same in every run
        let location = std::fs::canonicalize(&component.location).unwrap_or(component.location);
        hash_tree(&location.join("entity"), &mut hasher);
        hash_tree(&location.join("data"), &mut hasher);
        // the load runs on the test confs too
        std::fs::read(location.join("test/MoquiConf.xml"))
            .ok()
            .hash(&mut hasher);
    }
    Ok(hasher.finish())
}

fn hash_tree(dir: &Path, hasher: &mut DefaultHasher) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            hash_tree(&path, hasher);
        } else if let Ok(meta) = std::fs::metadata(&path) {
            path.hash(hasher);
            meta.len().hash(hasher);
            meta.modified().ok().hash(hasher);
        }
    }
}

/// Open the database and attach the entity facade and search, as `load` does.
fn attach_database(fixture: &mut TestFixture) -> Result<(), Error> {
    let runtime = &fixture.runtime_dir;
    let factory = &fixture.factory;
    let conf = crate::db::entity_db::transactional_conf(factory)?;
    let pool = conf.pool.clone();
    let cluster = runtime.join("db/embedded");
    std::fs::create_dir_all(&cluster).map_err(io("could not create the cluster directory"))?;
    let passwords = crate::db::entity_db::embedded_passwords(factory, &conf, &cluster)?;
    let install = crate::db::embedded::shared_install_dir(runtime, &cluster);
    let connections = pool.max + crate::db::entity_facade::embedded_group_pool_max(factory);
    let db = crate::db::entity_db::open(conf, &cluster, passwords, &install, connections)?;
    let facade = crate::db::entity_facade::open_entity_facade_for_db(factory, &db, pool)?;
    crate::db::entity_facade::attach(factory, facade.clone());
    // the sim overlay starts at the first enter_sim, on the same install, as a server's does
    let sim = crate::db::sim::SimOverlay::install(&facade, &cluster, Some(install));
    let search = match crate::search::attach_search(factory, &facade, db.is_postgres()) {
        Ok(store) => Some(store),
        Err(err) => {
            tracing::warn!("Search is not available for the tests: {err}");
            None
        }
    };
    crate::search::attach_vector_embedders(factory, &facade);
    let pdf = crate::install_pdf(factory);
    // the SSO client, as a server has it: a spec tests a provider's configuration through it (an OAuth flow with its
    // endpoints given starts with no request; an OpenID discovery is the provider's to answer)
    #[cfg(feature = "sso")]
    crate::sso::install();
    factory.init_tools().map_err(Error::from)?;
    fixture.facade = Some(facade);
    fixture.sim = Some(sim);
    fixture._search = search;
    fixture.pdf = Some(pdf);
    fixture.db = Some(db);
    Ok(())
}

#[cfg(test)]
#[path = "fixture_tests.rs"]
mod tests;
