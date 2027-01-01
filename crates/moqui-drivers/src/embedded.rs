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

//! Embedded Postgres lifecycle. Per-query traffic is [`super::postgres`].

#[cfg(feature = "embedded-postgres")]
mod cluster {
    use std::path::{Path, PathBuf};

    use std::time::Duration;

    use moqui_lib::age::{Identity, Recipient};
    use moqui_lib::error::Error;
    use postgresql_embedded::blocking::PostgreSQL;
    use postgresql_embedded::{Settings, BOOTSTRAP_SUPERUSER};

    use super::super::postgres::PostgresDriver;
    use super::ClusterPasswords;

    mod roles;
    pub use roles::{APP_ROLE, REPLICATION_ROLE};

    /// The transactional datasource's database, and a dedicated search cluster's.
    pub(crate) const DATABASE: &str = "moqui";
    #[cfg(unix)]
    const PORT: u16 = 5432;
    /// `.cargo/config.toml` forces `POSTGRESQL_VERSION` to this exact theseus build; build.rs passes it on.
    const SHIPPED_VERSION: &str = env!("MOQUI_PG_VERSION");
    const SHIPPED_MAJOR: u32 = 18;
    /// The theseus archive of [`SHIPPED_VERSION`] that build.rs staged, psql and readline taken out. [`install`]
    /// unpacks it.
    static ARCHIVE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/postgresql.tar.gz"));
    /// pgvector for that Postgres, which build.rs staged from the file `scripts/pg-payload.sh pgvector` builds: the
    /// extension's library, control file and SQL scripts at their paths inside the install. Empty when the build had
    /// none; the embedded database then has no vector search (docs/data/Vector-Search.md).
    static PGVECTOR_ARCHIVE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pgvector.tar.gz"));
    /// The pgvector version of [`PGVECTOR_ARCHIVE`], empty when there is none.
    const PGVECTOR_VERSION: &str = env!("MOQUI_PGVECTOR_VERSION");
    /// The extension's control file in an install, and the line that lets a database's owner make the extension.
    const PGVECTOR_CONTROL: &str = "share/extension/vector.control";
    const PGVECTOR_TRUSTED: &str = "trusted = true";
    const CLI_MAX_CONNECTIONS: u32 = 200;
    /// What every `pg_dump` of the server's is asked for: an archive that a plain `pg_restore --no-owner` takes on any
    /// server. It names no role of this cluster, whose grants a restore here makes again, and leaves out the extension
    /// that is the superuser's to make, which a start makes where the datasource has it on.
    pub(crate) const DUMP_ARGS: [&str; 3] = [
        "--format=custom",
        "--no-privileges",
        "--exclude-extension=pg_stat_statements",
    ];

    /// One theseus postmaster. The install and data directory stay under the caller's path.
    pub struct EmbeddedCluster {
        /// `PostgreSQL` stops a started server when it drops. An adopted one must outlive us.
        server: std::mem::ManuallyDrop<PostgreSQL>,
        data_dir: PathBuf,
        stopped: bool,
        /// A postmaster another live process started. This handle stops it only as its last user ([`Self::named`]).
        adopted: bool,
        /// Whether the owner file names this process for this handle: whoever ends last of those named stops the
        /// postmaster.
        named: bool,
        /// The passwords of the application's role and the replication role, which [`roles::prepare`] sets.
        app_password: String,
        replication_password: String,
    }

    /// The file beside `postmaster.pid` that names the processes that use the postmaster, a line each, and the image of each
    /// ([`Owner`]): first the one that owns it, which started it or took over one whose owner was gone. The last of them to
    /// end stops it, so a dump or a load is whole whoever starts or ends beside it. A postmaster outlives a node that was killed,
    /// and the next node takes it over rather than leaving it running for good (plans/archive/Mobile-Desktop.md, configuration
    /// 1); so does the image a restart's exec starts in the same process.
    const OWNER_FILE: &str = "moqui-owner.pid";

    /// A file in the cluster directory of a throwaway database (the scratch runtime of `moqui test`, which writes it
    /// before the first start): no crash of the machine is recovered from, so nothing waits for the disk. A server's
    /// own directory never has one.
    pub const SCRATCH_MARK: &str = "scratch-cluster";

    /// The file in a cluster directory that is locked while a command works on the cluster of a stopped server
    /// ([`lock_offline`]). The system lets go of the lock when the process that holds it ends, however it ends, so the
    /// file itself says nothing and stays.
    const OFFLINE_FILE: &str = ".snapshot-lock";

    /// The file in a cluster directory that is locked while a start finds out whose the postmaster is, and while
    /// one of its users ends: so none is stopped under a process that has just begun to use it.
    const OWNER_LOCK: &str = ".owner-lock";

    /// The cluster directories this process holds an [`OfflineLock`] of, whose own starts go on.
    static OFFLINE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

    /// A stopped cluster kept to this process: until it drops, another process starts no cluster on the directory.
    #[derive(Debug)]
    pub struct OfflineLock {
        dir: PathBuf,
        _file: std::fs::File,
    }

    impl Drop for OfflineLock {
        fn drop(&mut self) {
            moqui_lib::sync::lock(&OFFLINE).retain(|held| *held != self.dir);
        }
    }

    /// Keep the cluster in `dir`, whose server is stopped, to this process (`moqui operator end-links`, `moqui
    /// import-snapshot`). Look for a `postmaster.pid` once it is held: a cluster that is starting holds the same file
    /// until that is written.
    ///
    /// # Errors
    ///
    /// Another process holds it or starts the cluster, or the file cannot be locked.
    pub fn lock_offline(dir: &Path) -> Result<OfflineLock, Error> {
        let dir = super::plain_path(
            std::fs::canonicalize(dir)
                .map_err(|err| Error::new(format!("could not read {}", dir.display())).with_source(err))?,
        );
        let file = offline_file(&dir)?;
        file.try_lock().map_err(|err| match err {
            std::fs::TryLockError::WouldBlock => Error::new(format!(
                "another command or a start works on the database in {}",
                dir.display()
            )),
            std::fs::TryLockError::Error(err) => {
                Error::new(format!("could not lock the database in {}", dir.display())).with_source(err)
            }
        })?;
        moqui_lib::sync::lock(&OFFLINE).push(dir.clone());
        Ok(OfflineLock { dir, _file: file })
    }

    fn offline_file(dir: &Path) -> Result<std::fs::File, Error> {
        let path = dir.join(OFFLINE_FILE);
        std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|err| Error::new(format!("could not open {}", path.display())).with_source(err))
    }

    /// Held by a start of the cluster in `dir` until its postmaster is there: refused while another process works on the
    /// stopped cluster ([`lock_offline`]). None in the process that does, and, logged, where the file cannot be locked:
    /// that alone keeps no server from starting.
    fn starting(dir: &Path) -> Result<Option<std::fs::File>, Error> {
        if moqui_lib::sync::lock(&OFFLINE).iter().any(|held| held == dir) {
            return Ok(None);
        }
        let locked = offline_file(dir).and_then(|file| match file.try_lock_shared() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(err)) => Err(Error::new("the lock failed").with_source(err)),
        });
        match locked {
            Ok(Some(file)) => Ok(Some(file)),
            Ok(None) => Err(Error::new(format!(
                "a command works on the stopped database in {} (moqui operator end-links or import-snapshot): start again \
                 once it has ended",
                dir.display()
            ))),
            Err(err) => {
                tracing::warn!(
                    "could not check whether a command works on the database in {}: {err}",
                    dir.display()
                );
                Ok(None)
            }
        }
    }

    /// Hold [`OWNER_LOCK`] of the cluster in `dir`, once whoever holds it is done. None, logged, where the file cannot be
    /// locked: that alone keeps no server from starting or stopping.
    fn owner_turn(dir: &Path) -> Option<std::fs::File> {
        let locked = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(OWNER_LOCK))
            .and_then(|file| file.lock().map(|()| file));
        locked
            .inspect_err(|err| tracing::warn!("could not lock {}: {err}", dir.join(OWNER_LOCK).display()))
            .ok()
    }

    /// [`owner_turn`] for a process that ends by a signal: it goes on without the lock where that is held for long, as its
    /// own thread that was interrupted may hold it.
    fn short_turn(dir: &Path) -> Option<std::fs::File> {
        let file = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(OWNER_LOCK))
            .ok()?;
        for _ in 0..40 {
            if file.try_lock().is_ok() {
                return Some(file);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        None
    }

    struct PostmasterLock {
        pid: u32,
        port: u16,
        /// Line 2: the data directory the postmaster was started on.
        data_dir: PathBuf,
    }

    /// What a cluster is for. The sim overlay is small and does not wait for its commits to sync.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum ClusterRole {
        /// The entity cluster, and a dedicated search cluster.
        Entity,
        /// The sim overlay: `shared_buffers` 8MB and `synchronous_commit` off.
        Sim,
    }

    /// How [`EmbeddedCluster::start_with`] sets up a cluster.
    #[derive(Clone, Debug)]
    pub struct StartOptions {
        pub max_connections: u32,
        pub role: ClusterRole,
        /// The theseus install. `None` is `install` under the cluster directory.
        pub install_dir: Option<PathBuf>,
        /// Preload `pg_stat_statements` and turn on `track_io_timing` (a datasource's `pg-stat-statements`,
        /// plans/archive/Tools-Database.md §7.2). Postmaster-level: it applies when this process starts the cluster,
        /// not to one it adopts. The extension itself is created per database
        /// ([`crate::entity_db::create_pg_stat_statements`]).
        pub pg_stat_statements: bool,
        /// `shared_buffers`, `work_mem`, `maintenance_work_mem` and `effective_cache_size` from the transactional
        /// datasource's conf (plans/archive/Tools-Database.md §4.4); `None` keeps the default from code.
        /// Postmaster-level, as the others here: they apply when this process starts the cluster.
        pub settings: moqui_core::entity::datasource::EmbeddedSettings,
        /// The passwords of the cluster's roles, from the server's `seal.json` (plans/archive/Sealed-Secrets.md S4). With
        /// the superuser's given no `pgpass` file is written or read, and initdb gets it from a file of its own that is
        /// removed once it ran. Each one left out is kept in a file beside the data (`pgpass`, `pgpass-app`,
        /// `pgpass-replication`), for a test or a tool that opens a cluster with no seal.
        pub passwords: ClusterPasswords,
        /// A command that ends soon (`save-db`, `load-save`), not a server: the postmaster it starts has the settings of
        /// one, of which a server that starts meanwhile warns.
        pub command: bool,
    }

    impl StartOptions {
        #[must_use]
        pub fn new(max_connections: u32) -> Self {
            Self {
                max_connections,
                role: ClusterRole::Entity,
                install_dir: None,
                pg_stat_statements: false,
                settings: moqui_core::entity::datasource::EmbeddedSettings::default(),
                passwords: ClusterPasswords::default(),
                command: false,
            }
        }
    }

    impl EmbeddedCluster {
        /// Install, initdb, start, and make the cluster's roles and the `moqui` database ([`roles`]). The driver
        /// returned signs in as [`APP_ROLE`], which owns the database; the superuser's own connections are closed.
        ///
        /// On Unix the socket is in the data directory or a short private directory, and `listen_addresses` is empty.
        /// On Windows `listen_addresses` is `127.0.0.1` and the postmaster binds an ephemeral port.
        /// The client uses `NoTls` either way. On every platform each `host` rule of method `password`
        /// is `scram-sha-256` before the client connects.
        ///
        /// A live postmaster is adopted when `PG_VERSION` matches this theseus major, and refused
        /// with that pid when it does not. The last of the processes that use a postmaster stops it, whichever started
        /// it, and one whose owner is gone is taken over. A dead pid is not live.
        /// A stopped data directory whose major differs is an error: this build ships one major and does not run
        /// `pg_upgrade`.
        /// A second start reloads the passwords' files (those not given in the options) and makes only the roles and
        /// databases that are missing.
        ///
        /// # Errors
        ///
        /// Returns an error when setup, start, the version check or making the roles and the database fails, while another
        /// process works on the stopped cluster ([`lock_offline`]), and for a cluster of an earlier build, whose database
        /// is the superuser's: it is left as it is.
        pub fn start(dir: impl AsRef<Path>, max_connections: u32) -> Result<(Self, PostgresDriver), Error> {
            Self::start_with(dir, &StartOptions::new(max_connections))
        }

        /// [`Self::start`] with the role's settings and, when given, a shared install.
        ///
        /// # Errors
        ///
        /// As [`Self::start`].
        pub fn start_with(dir: impl AsRef<Path>, options: &StartOptions) -> Result<(Self, PostgresDriver), Error> {
            let dir = dir.as_ref();
            std::fs::create_dir_all(dir).map_err(|err| Error::new("create embedded dir").with_source(err))?;
            // postgresql_embedded is handed install, data, socket, and password paths verbatim,
            // and the postmaster resolves a relative socket dir against the wrong base, so it
            // cannot create its lock file (`moqui load` passed `runtime/db/embedded` straight
            // through). Resolve once so every caller gets absolute paths.
            let dir = super::plain_path(
                std::fs::canonicalize(dir).map_err(|err| Error::new("resolve embedded dir").with_source(err))?,
            );
            let data_dir = dir.join("data");
            let _starting = starting(&dir)?;
            let turn = owner_turn(&dir);
            let mut cluster = match postmaster_lock(&data_dir)? {
                Some(lock) if postmaster_process(lock.pid) => adopt(&dir, &data_dir, options, lock)?,
                _ => {
                    let install_root = options.install_dir.clone().unwrap_or_else(|| dir.join("install"));
                    ensure_major_can_start(&dir, &install_root, &data_dir)?;
                    launch(&dir, &data_dir, options, None)?
                }
            };
            drop(turn);
            let passwords = roles::prepare(&cluster, &dir, &options.passwords)?;
            cluster.app_password = passwords.app;
            cluster.replication_password = passwords.replication;
            let driver = cluster.app_driver(DATABASE);
            if cluster.adopted {
                // the running server's password is the role's: another one is refused here, by name, never set
                driver.connect_postgres().map_err(|err| {
                    Error::new(format!(
                        "sign in to the running embedded cluster {} as {APP_ROLE} (its server set the password)",
                        dir.display()
                    ))
                    .with_source(err)
                })?;
            }
            roles::let_reader_read(&driver);
            remove_left_passwords(&dir, &options.passwords);
            Ok((cluster, driver))
        }

        /// A driver of the role `user` for `database`.
        fn driver_as(&self, user: &str, password: &str, database: &str) -> PostgresDriver {
            let settings = self.server.settings();
            #[cfg(unix)]
            {
                let socket = settings.socket_dir.clone().unwrap_or_else(|| settings.data_dir.clone());
                PostgresDriver::unix_socket(user, database, socket)
                    .port(settings.port)
                    .password(password)
            }
            #[cfg(not(unix))]
            {
                PostgresDriver::tcp_no_tls(user, database, settings.host.clone(), settings.port).password(password)
            }
        }

        fn app_driver(&self, database: &str) -> PostgresDriver {
            self.driver_as(APP_ROLE, &self.app_password, database)
        }

        /// `pg_dump --format=custom` of the whole `moqui` database, including a `search` schema.
        ///
        /// # Errors
        ///
        /// Returns an error when `pg_dump` is missing or exits non-zero.
        pub fn save_db(&self, dump: &Path) -> Result<(), Error> {
            self.save_database(DATABASE, dump)
        }

        /// `pg_dump --format=custom` of one database of the cluster.
        ///
        /// # Errors
        ///
        /// Returns an error when `pg_dump` is missing or exits non-zero.
        pub fn save_database(&self, database: &str, dump: &Path) -> Result<(), Error> {
            let mut args = connect_args(self, database);
            args.extend(DUMP_ARGS.map(str::to_string));
            args.push("--file".to_string());
            args.push(dump.display().to_string());
            // pg_dump opens the file it is given as it is, so it takes the process umask unless made first
            // (SEC-TLS-97)
            private_dump(dump)?;
            tool_output(self, "pg_dump", &args).map(|_| ())
        }

        /// [`Self::save_database`] sealed to `recipient` as `pg_dump` writes it, into `dump` made owner-only first:
        /// only the sealed bytes reach the disk (plans/archive/Security-Review.md SEC-CLI-114).
        ///
        /// # Errors
        ///
        /// Returns an error when `pg_dump` is missing or exits non-zero, or the dump cannot be written.
        pub fn save_database_sealed(&self, database: &str, dump: &Path, recipient: &Recipient) -> Result<(), Error> {
            let mut args = connect_args(self, database);
            args.extend(DUMP_ARGS.map(str::to_string));
            private_dump(dump)?;
            let bin = tool_bin(&self.server.settings().binary_dir(), "pg_dump");
            crate::backup::run_bounded_to(&bin, &args, &self.app_password, Duration::MAX, Some((dump, recipient)))
        }

        /// `pg_restore --format=custom` of a dump from [`Self::save_db`].
        ///
        /// # Errors
        ///
        /// Returns an error when `pg_restore` is missing or exits non-zero.
        pub fn load_save(&self, dump: &Path) -> Result<(), Error> {
            self.load_database(DATABASE, dump)
        }

        /// `pg_restore --format=custom` of a dump from [`Self::save_database`] into `database`, which is created when
        /// it is missing. The restore is [`APP_ROLE`]'s: whoever owned the tables dumped, the role owns them here, and
        /// nothing in a dump runs as the superuser. An extension only the superuser may make is left out
        /// ([`roles::restorable_list`]), and so are the grants: the read-only role's come with the tables, by the
        /// database's default privileges ([`roles::let_reader_read`]).
        ///
        /// # Errors
        ///
        /// Returns an error when the database cannot be created, or `pg_restore` is missing or exits non-zero.
        pub fn load_database(&self, database: &str, dump: &Path) -> Result<(), Error> {
            roles::ensure_database(self, database)?;
            let mut args = connect_args(self, database);
            args.push("--format=custom".to_string());
            args.push("--clean".to_string());
            args.push("--if-exists".to_string());
            args.push("--no-owner".to_string());
            args.push("--no-privileges".to_string());
            let dir = self.data_dir.parent().unwrap_or(&self.data_dir);
            let list = roles::restorable_list(self, dir, database, dump)?;
            if let Some(list) = &list {
                args.push(format!("--use-list={}", list.0.display()));
            }
            let cpus = std::thread::available_parallelism().map_or(1, usize::from);
            let jobs = self.restore_jobs(database, cpus);
            if jobs > 1 {
                args.push(format!("--jobs={jobs}"));
            }
            args.push(dump.display().to_string());
            tool_output(self, "pg_restore", &args).map(|_| ())
        }

        // The main test snapshot rebuilds thousands of indexes and foreign keys. Share the CPUs
        // among the usual four simultaneous test workers, with at most four jobs per restore.
        // Keep ordinary restores and the small sibling databases serial.
        fn restore_jobs(&self, database: &str, cpus: usize) -> usize {
            if database == DATABASE
                && self
                    .data_dir
                    .parent()
                    .is_some_and(|dir| dir.join(SCRATCH_MARK).is_file())
            {
                (cpus / 4).clamp(1, 4)
            } else {
                1
            }
        }

        /// A driver for another database of the cluster than `moqui`, such as the content group's, which is created
        /// when it is missing.
        ///
        /// # Errors
        ///
        /// Returns an error when the name is not a plain identifier or the database cannot be created.
        pub fn database_driver(&self, database: &str) -> Result<PostgresDriver, Error> {
            roles::ensure_database(self, database)?;
            Ok(self.app_driver(database))
        }

        /// Make the `pg_stat_statements` extension in `database`, which is the superuser's to make.
        ///
        /// # Errors
        ///
        /// Returns an error when the superuser cannot connect or the extension cannot be made.
        pub fn create_pg_stat_statements(&self, database: &str) -> Result<(), Error> {
            roles::create_pg_stat_statements(self, database)
        }

        /// The databases of the cluster that [`APP_ROLE`] owns other than `moqui`, such as the content group's. One
        /// made by hand for another role is named in a warning: no dump of the server's has it.
        ///
        /// # Errors
        ///
        /// Returns an error when the cluster cannot be queried.
        pub fn other_databases(&self) -> Result<Vec<String>, Error> {
            use moqui_core::driver::DbDriver as _;
            let mut conn = self.app_driver(DATABASE).connect()?;
            let rows = conn.query(
                "SELECT datname::text AS name, pg_get_userbyid(datdba)::text AS owner FROM pg_database \
                 WHERE NOT datistemplate AND datname NOT IN ('postgres', 'moqui') ORDER BY datname",
                &[],
            )?;
            let mut databases = Vec::new();
            for row in &rows {
                let text = |name: &str| {
                    row.get(name)
                        .map(moqui_lib::object::to_plain_string)
                        .unwrap_or_default()
                };
                let (name, owner) = (text("name"), text("owner"));
                if owner == APP_ROLE {
                    databases.push(name);
                } else {
                    tracing::warn!("Database {name} of the embedded cluster is the role {owner}'s: it is not dumped");
                }
            }
            Ok(databases)
        }

        /// Stop the postmaster, unless another process uses it still: the last one stops it. A second call is a no-op, and
        /// so is a call on a postmaster this process is not named a user of.
        ///
        /// # Errors
        ///
        /// Returns an error when `pg_ctl stop` fails.
        pub fn stop(&mut self) -> Result<(), Error> {
            if self.stopped || (self.adopted && !self.named) {
                return Ok(());
            }
            let _turn = self.data_dir.parent().and_then(owner_turn);
            if std::mem::take(&mut self.named) && !last_user(&self.data_dir) {
                tracing::info!(
                    "Another process uses the postmaster of {}: it keeps running, and that one stops it",
                    self.data_dir.display()
                );
                self.adopted = true;
                return Ok(());
            }
            self.adopted = false;
            self.server
                .stop()
                .map_err(|err| embedded("stop embedded postgres", &self.data_dir, err))?;
            self.stopped = true;
            remove_owner(&self.data_dir);
            Ok(())
        }

        /// Data directory of the postmaster.
        #[must_use]
        pub fn data_dir(&self) -> &Path {
            &self.data_dir
        }

        /// The port the postmaster listens on; on Unix it names the socket file.
        #[must_use]
        pub fn port(&self) -> u16 {
            self.server.settings().port
        }

        /// The superuser's name and password, for a test that connects on its own.
        #[must_use]
        pub fn superuser(&self) -> (String, String) {
            (BOOTSTRAP_SUPERUSER.to_string(), self.server.settings().password.clone())
        }

        /// [`APP_ROLE`] and its password, for a test that connects on its own.
        #[must_use]
        pub fn app_login(&self) -> (String, String) {
            (APP_ROLE.to_string(), self.app_password.clone())
        }

        /// Connection and binary paths for `pg_dump` ([`APP_ROLE`]) and `pg_basebackup` ([`REPLICATION_ROLE`]).
        /// `prefix` is `moqui` or `search`.
        #[must_use]
        pub fn tool_connect(&self, prefix: &str) -> ToolTarget {
            self.tool_connect_database(prefix, DATABASE)
        }

        /// [`Self::tool_connect`] for one database of the cluster, such as `content` for the content group's.
        #[must_use]
        pub fn tool_connect_database(&self, prefix: &str, database: &str) -> ToolTarget {
            let settings = self.server.settings();
            #[cfg(unix)]
            let host = settings
                .socket_dir
                .clone()
                .unwrap_or_else(|| settings.data_dir.clone())
                .display()
                .to_string();
            #[cfg(not(unix))]
            let host = settings.host.clone();
            ToolTarget {
                prefix: prefix.to_string(),
                bin_dir: settings.binary_dir(),
                username: APP_ROLE.to_string(),
                password: self.app_password.clone(),
                replication_username: REPLICATION_ROLE.to_string(),
                replication_password: self.replication_password.clone(),
                port: settings.port,
                host,
                database: database.to_string(),
                data_dir: self.data_dir.clone(),
            }
        }
    }

    /// How a backup reaches one embedded postmaster without holding the cluster handle.
    #[derive(Clone, Debug)]
    pub struct ToolTarget {
        pub prefix: String,
        pub bin_dir: PathBuf,
        /// Who dumps the database, and reads the cluster's settings: its owner.
        pub username: String,
        pub password: String,
        /// Who takes a physical backup.
        pub replication_username: String,
        pub replication_password: String,
        pub port: u16,
        pub host: String,
        pub database: String,
        pub data_dir: PathBuf,
    }

    impl Drop for EmbeddedCluster {
        fn drop(&mut self) {
            let _ = self.stop();
            if !self.adopted {
                // SAFETY: `server` is dropped once, here, and never used again.
                unsafe { std::mem::ManuallyDrop::drop(&mut self.server) };
            }
        }
    }

    /// Start the cluster, dump it, and stop it. A live postmaster that was adopted keeps running.
    ///
    /// `dump` is the `moqui` database's. Each other database of the cluster (the content group's) is dumped beside
    /// it, at [`database_dump_path`].
    ///
    /// # Errors
    ///
    /// Returns an error when the cluster or `pg_dump` fails.
    pub fn save_db(runtime_dir: &Path, dir: &Path, dump: &Path) -> Result<(), Error> {
        save_db_to(runtime_dir, dir, dump, None)
    }

    /// [`save_db`], each dump sealed to `recipient` (an `age1...` recipient's text) when there is one, as `pg_dump`
    /// writes it (SEC-CLI-114); `dump` then names the sealed file (`.dump.age`), and the other databases' beside it
    /// take the same ending.
    ///
    /// # Errors
    ///
    /// Returns an error when `recipient` is not an age recipient, or the cluster or `pg_dump` fails.
    pub fn save_db_to(runtime_dir: &Path, dir: &Path, dump: &Path, recipient: Option<&str>) -> Result<(), Error> {
        let recipient = crate::backup::sealing_recipient(recipient)?;
        let (cluster, _driver) = EmbeddedCluster::start_with(dir, &cli_options(runtime_dir, dir)?)?;
        let save = |database: &str, path: &Path| match &recipient {
            Some(recipient) => cluster.save_database_sealed(database, path, recipient),
            None => cluster.save_database(database, path),
        };
        save(DATABASE, dump)?;
        for database in cluster.other_databases()? {
            let path = database_dump_path(dump, &database);
            let mut part = path.clone().into_os_string();
            part.push(".partial");
            let part = PathBuf::from(part);
            save(&database, &part)?;
            std::fs::rename(&part, &path)
                .map_err(|err| Error::new(format!("move {} into place", part.display())).with_source(err))?;
            tracing::info!("Saved database {database} to {}", path.display());
        }
        Ok(())
    }

    /// Where [`save_db`] dumps the database `database` beside `dump`, the `moqui` database's: the name of `dump` with
    /// `database` in place of its leading `moqui` (`moqui.dump` is `moqui_content.dump`, `moqui-<stamp>-manual.dump`
    /// is `moqui_content-<stamp>-manual.dump`, as the backup job names its archives), or `database` and `-` in front
    /// of a name that does not start so. A `.part` or `.partial` suffix of a dump being written is left off.
    #[must_use]
    pub fn database_dump_path(dump: &Path, database: &str) -> PathBuf {
        dump.with_file_name(format!("{database}{}", dump_suffix(dump)))
    }

    /// What follows the database in the names of the dumps of one save ([`database_dump_path`]).
    fn dump_suffix(dump: &Path) -> String {
        let name = dump
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = name
            .strip_suffix(".partial")
            .or_else(|| name.strip_suffix(".part"))
            .unwrap_or(&name);
        match name.strip_prefix(DATABASE) {
            Some(rest) if rest.starts_with(['.', '-']) => rest.to_string(),
            _ => format!("-{name}"),
        }
    }

    /// Start the cluster, restore a custom-format dump, and stop it. A live postmaster that was
    /// adopted keeps running.
    ///
    /// `dump` restores the `moqui` database, and each dump of another database beside it ([`sibling_dumps`]) restores
    /// that database, created when missing.
    ///
    /// # Errors
    ///
    /// Returns an error when the cluster or `pg_restore` fails.
    pub fn load_save(runtime_dir: &Path, dir: &Path, dump: &Path) -> Result<(), Error> {
        load_save_with(runtime_dir, dir, dump, None)
    }

    /// [`load_save`], a sealed dump (`.age`) opened with `identity`, the text of an age identity file (its
    /// `AGE-SECRET-KEY-1...` line, comments beside it). Each sealed dump is decrypted whole into an owner-only file
    /// under the runtime's `db` directory before anything is restored, so a dump that was changed or cut short restores
    /// nothing, and that file is deleted after (SEC-CLI-114).
    ///
    /// # Errors
    ///
    /// Returns an error for a sealed dump with no identity or another's, or when the cluster or `pg_restore` fails.
    pub fn load_save_with(runtime_dir: &Path, dir: &Path, dump: &Path, identity: Option<&str>) -> Result<(), Error> {
        let identity = identity.map(identity_of).transpose()?;
        // every sealed dump is opened first: none is restored if one does not open
        let mut opened = Vec::new();
        let mut dumps = vec![(DATABASE.to_string(), dump.to_path_buf())];
        dumps.extend(sibling_dumps(dump));
        for (database, path) in &dumps {
            opened.push((
                database.clone(),
                opened_dump(runtime_dir, database, path, identity.as_ref())?,
            ));
        }
        let (cluster, _driver) = EmbeddedCluster::start_with(dir, &cli_options(runtime_dir, dir)?)?;
        for (database, path) in &opened {
            cluster.load_database(database, path.path())?;
            if database != DATABASE {
                tracing::info!("Restored database {database}");
            }
        }
        Ok(())
    }

    /// The identity in `text`, an age identity file: its `AGE-SECRET-KEY-1...` line, `#` comments and blank lines
    /// passed over.
    fn identity_of(text: &str) -> Result<Identity, Error> {
        let line = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with('#'))
            .unwrap_or("");
        Identity::parse(line).map_err(|err| Error::new(format!("the backup key does not read: {err}")))
    }

    /// A dump to restore: `path` itself, or for a sealed one (`.age`) its plain text in an owner-only file under the
    /// runtime's `db` directory, deleted when this is dropped.
    enum OpenedDump {
        Plain(PathBuf),
        Opened(PathBuf),
    }

    impl OpenedDump {
        fn path(&self) -> &Path {
            match self {
                Self::Plain(path) | Self::Opened(path) => path,
            }
        }
    }

    impl Drop for OpenedDump {
        fn drop(&mut self) {
            if let Self::Opened(path) = self {
                if let Err(err) = std::fs::remove_file(&*path) {
                    if err.kind() != std::io::ErrorKind::NotFound {
                        tracing::error!("The opened dump {} was not deleted: {err}", path.display());
                    }
                }
            }
        }
    }

    fn opened_dump(
        runtime_dir: &Path,
        database: &str,
        path: &Path,
        identity: Option<&Identity>,
    ) -> Result<OpenedDump, Error> {
        if path.extension().and_then(|extension| extension.to_str()) != Some("age") {
            return Ok(OpenedDump::Plain(path.to_path_buf()));
        }
        let identity = identity.ok_or_else(|| {
            Error::new(format!(
                "{} is sealed: give the backup key it was made for (moqui load-save ... --identity <file>)",
                path.display()
            ))
        })?;
        let dir = runtime_dir.join("db");
        moqui_lib::private_fs::create_dir_all(&dir)
            .map_err(|err| Error::new(format!("create {}", dir.display())).with_source(err))?;
        let plain = dir.join(format!("restore-{}-{database}.dump", std::process::id()));
        let opened = OpenedDump::Opened(plain.clone());
        let mut out = moqui_lib::private_fs::file_options()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&plain)
            .map_err(|err| Error::new(format!("create {}", plain.display())).with_source(err))?;
        let sealed =
            std::fs::File::open(path).map_err(|err| Error::new(format!("open {}", path.display())).with_source(err))?;
        let mut reader = moqui_lib::age::Decryptor::new(std::io::BufReader::new(sealed), identity)
            .map_err(|err| Error::new(format!("{} does not open with this backup key: {err}", path.display())))?;
        std::io::copy(&mut reader, &mut out)
            .map_err(|err| Error::new(format!("{} does not open: {err}", path.display())))?;
        Ok(opened)
    }

    /// The dumps of the other databases beside `dump` that one save wrote with it ([`database_dump_path`]), by
    /// database name: only `moqui_<name>` ones, the names the framework gives a datasource group's database. A file
    /// beside the chosen dump is restored into the database its name names, so another name
    /// that shares the suffix (`template1.dump`, a file someone put in a shared backup folder) is left out with a
    /// warning, never restored (SEC-TLS-98); a group whose conf names a database of its own is restored by hand.
    pub fn sibling_dumps(dump: &Path) -> Vec<(String, PathBuf)> {
        let Some(dir) = dump.parent() else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let suffix = dump_suffix(dump);
        let mut found: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.as_path() != dump)
            .filter_map(|path| {
                let name = path.file_name()?.to_str()?;
                let database = name.strip_suffix(suffix.as_str())?.to_string();
                let plain = !database.is_empty() && database.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
                if !plain || database == DATABASE {
                    return None;
                }
                let named = database
                    .strip_prefix(DATABASE)
                    .and_then(|rest| rest.strip_prefix('_'))
                    .is_some_and(|rest| !rest.is_empty());
                if !named {
                    tracing::warn!(
                        "{} is beside the dump restored but names the database {database}, not a {DATABASE}_<name> \
                         one: it is not restored",
                        path.display()
                    );
                    return None;
                }
                Some((database, path))
            })
            .collect();
        found.sort();
        found
    }

    /// `save-db` and `load-save` use the install the server of `runtime_dir` shares rather than unpacking another one
    /// inside the cluster directory.
    fn cli_options(runtime_dir: &Path, dir: &Path) -> Result<StartOptions, Error> {
        std::fs::create_dir_all(dir).map_err(|err| Error::new("create embedded dir").with_source(err))?;
        let dir = super::plain_path(
            std::fs::canonicalize(dir).map_err(|err| Error::new("resolve embedded dir").with_source(err))?,
        );
        let mut options = StartOptions::new(CLI_MAX_CONNECTIONS);
        options.install_dir = Some(shared_install_dir(runtime_dir, &dir));
        options.passwords = sealed_passwords(runtime_dir, &dir)?;
        options.command = true;
        Ok(options)
    }

    /// The passwords of the cluster's roles from the runtime's `seal.json` (plans/archive/Sealed-Secrets.md S4), for
    /// `save-db`, `load-save` and a test snapshot: the seal this process opened already (the two commands open it by the
    /// runtime's conf, or ask at a terminal, first), else the runtime's own opened with no operator (an automatic
    /// method). None with no seal, an ephemeral one, or no superuser's password in it: the cluster's own `pgpass` files
    /// then. A role's password the seal does not have yet is made there.
    ///
    /// A seal that does not open (one that needs an operator, a `seal.json` that is not read) falls back to that
    /// `pgpass` only when the cluster in `dir` has one, with a warning. Otherwise it is an error: with no password the
    /// start would write a new `pgpass` the cluster does not know, and fail to connect to a postmaster that is serving.
    fn sealed_passwords(runtime_dir: &Path, dir: &Path) -> Result<ClusterPasswords, Error> {
        use moqui_core::seal::{file, keeper_for, keeper_of, secrets, Mode, SealConf};
        let not_open = |reason: String| {
            if dir.join("pgpass").is_file() {
                tracing::warn!("{reason}: the cluster's password is read from its pgpass");
                Ok(ClusterPasswords::default())
            } else {
                Err(Error::new(format!(
                    "{reason}, and the cluster has no pgpass: open the seal first (the server's operator, or the \
                     desktop app for its node)"
                )))
            }
        };
        let keeper = match keeper_of(runtime_dir) {
            Some(keeper) => keeper,
            None => {
                if !file::path_in(runtime_dir).exists() {
                    return Ok(ClusterPasswords::default());
                }
                let purpose = moqui_core::context::conf_env::instance_purpose();
                let keeper = match keeper_for(runtime_dir, SealConf::with_purpose(&purpose)) {
                    Ok(keeper) => keeper,
                    Err(err) => return not_open(format!("The seal of {}: {err}", runtime_dir.display())),
                };
                if let Err(err) = keeper.start(Mode::Unattended) {
                    return not_open(format!(
                        "The seal of {} did not open with no operator ({err})",
                        runtime_dir.display()
                    ));
                }
                keeper
            }
        };
        if keeper.is_ephemeral() {
            return Ok(ClusterPasswords::default());
        }
        if !keeper.is_unsealed() {
            let reason = keeper.status().reason;
            let why = if reason.is_empty() {
                reason
            } else {
                format!(" ({reason})")
            };
            return not_open(format!("The seal of {} is closed{why}", runtime_dir.display()));
        }
        let Some(value) = keeper.bootstrap_secret(secrets::DATASOURCE_PASSWORD)? else {
            return Ok(ClusterPasswords::default());
        };
        let superuser = String::from_utf8(value.to_vec())
            .map_err(|_| Error::new("the embedded cluster's password in the seal is not UTF-8"))?;
        let made = |name: &str| {
            secrets::bootstrap_or_make(&keeper, name, secrets::random_password)
                .map(|password| Some(password.to_string()))
                .map_err(|err| Error::new(format!("the secret {name}")).with_source(err))
        };
        Ok(ClusterPasswords {
            superuser: Some(superuser),
            app: made(secrets::EMBEDDED_APP_PASSWORD)?,
            replication: made(secrets::EMBEDDED_REPLICATION_PASSWORD)?,
        })
    }

    /// The one theseus install of a runtime ([`super::install_dir`]), shared by the entity, search and sim clusters.
    /// An install that an earlier build unpacked in `runtime/db/install`, or inside `cluster_dir`, is moved there
    /// rather than unpacked again.
    pub fn shared_install_dir(runtime_dir: &Path, cluster_dir: &Path) -> PathBuf {
        let shared = super::install_dir(runtime_dir);
        if shared.exists() {
            return shared;
        }
        let legacy = [runtime_dir.join("db/install"), cluster_dir.join("install")]
            .into_iter()
            .find(|dir| dir.join(SHIPPED_VERSION).is_dir());
        if let Some(legacy) = legacy {
            let moved = shared
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::rename(&legacy, &shared));
            match moved {
                Ok(()) => tracing::info!(
                    "Moved the embedded Postgres install {} to {}",
                    legacy.display(),
                    shared.display()
                ),
                Err(err) => tracing::warn!(
                    "could not move {} to {}; it is unpacked again: {err}",
                    legacy.display(),
                    shared.display()
                ),
            }
        }
        shared
    }

    fn adopt(
        dir: &Path,
        data_dir: &Path,
        options: &StartOptions,
        lock: PostmasterLock,
    ) -> Result<EmbeddedCluster, Error> {
        // A data directory copied from a live cluster carries that cluster's lock. Its postmaster
        // serves the other directory, so it is not adopted here.
        let same_dir = std::fs::canonicalize(&lock.data_dir).ok() == std::fs::canonicalize(data_dir).ok();
        if !same_dir {
            return Err(Error::new(format!(
                "postmaster.pid in {} names postmaster {} on {}; stop it or remove the copied lock file",
                data_dir.display(),
                lock.pid,
                lock.data_dir.display()
            )));
        }
        let major = pg_major(data_dir)?.unwrap_or(0);
        if major != SHIPPED_MAJOR {
            return Err(Error::new(format!(
                "postmaster {} is live for {} and PG_VERSION is {major}; theseus {SHIPPED_VERSION} will not adopt it or start a second postmaster",
                lock.pid,
                data_dir.display()
            )));
        }
        let mut cluster = launch(dir, data_dir, options, Some(lock.port))?;
        let me = Owner::this_image(options.command);
        let mut users = users_of(data_dir);
        let Some(owner) = users.first().cloned() else {
            return Ok(cluster);
        };
        if takes_over(Some(&owner), &me, process_live) {
            tracing::warn!(
                "Postmaster {} of {} was started by process {} (image {}), which is gone; this process takes it over",
                lock.pid,
                data_dir.display(),
                owner.pid,
                owner.image.as_deref().unwrap_or("unknown")
            );
            users.retain(|user| !takes_over(Some(user), &me, process_live));
            users.insert(0, me);
            cluster.adopted = false;
            warn_of_settings(lock.pid, data_dir, options);
        } else if owner.same_namespace(&me) && !users.iter().any(|user| user.is(&me)) {
            warn_of_settings(lock.pid, data_dir, options);
            users.push(me);
        } else {
            return Ok(cluster);
        }
        write_users(&cluster.data_dir, &users);
        cluster.named = true;
        Ok(cluster)
    }

    /// Tell a server that the postmaster it did not start has other settings than its own: one a command started
    /// ([`StartOptions::command`]) has that command's until the last process that uses it ends.
    fn warn_of_settings(pid: u32, data_dir: &Path, options: &StartOptions) {
        if options.command {
            return;
        }
        let Some((connections, statements)) = running_settings(data_dir) else {
            return;
        };
        if connections != options.max_connections || statements != options.pg_stat_statements {
            tracing::warn!(
                "Postmaster {pid} of {} was started with other settings than this server's, as one that moqui save-db or \
                 load-save started has: {connections} connections in place of {}, pg_stat_statements {} in place of {}. \
                 It keeps them until this server is started again with no other process using it",
                data_dir.display(),
                options.max_connections,
                on_off(statements),
                on_off(options.pg_stat_statements)
            );
        }
    }

    fn on_off(on: bool) -> &'static str {
        if on {
            "on"
        } else {
            "off"
        }
    }

    /// The connections the postmaster of `data_dir` was started with and whether `pg_stat_statements` was preloaded, from
    /// the command line that Postgres keeps beside the data; none where it does not say.
    pub(crate) fn running_settings(data_dir: &Path) -> Option<(u32, bool)> {
        let line = std::fs::read_to_string(data_dir.join("postmaster.opts")).ok()?;
        let (_, rest) = line.split_once("max_connections=")?;
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let connections = rest.get(..digits)?.parse().ok()?;
        Some((
            connections,
            line.contains("shared_preload_libraries=pg_stat_statements"),
        ))
    }

    /// What a line of the owner file records: a process that uses the postmaster, the image of it that does, (on Linux) its
    /// PID namespace, and whether it is a short command. An exec (a
    /// restart from the app, `run_again` in the host) keeps the process id and starts a new image, which must take the
    /// postmaster over to stop it, so the id alone does not name the owner; and the same id in another namespace (two
    /// containers sharing a runtime volume, each its pid 1) is another process.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct Owner {
        pub pid: u32,
        /// [`image_token`] of the image that wrote the file; none in a file of an older build.
        pub image: Option<String>,
        /// The `/proc/self/ns/pid` link of the writer (`pid:[4026531836]`); none off Linux or from an older build.
        pub namespace: Option<String>,
        /// [`StartOptions::command`] of the start that made or took over the postmaster.
        pub command: bool,
    }

    impl Owner {
        /// This image of this process, as a short command or not.
        pub(crate) fn this_image(command: bool) -> Self {
            Self {
                pid: std::process::id(),
                image: Some(image_token().to_string()),
                namespace: pid_namespace(),
                command,
            }
        }

        /// Whether both name one image of one process.
        fn is(&self, other: &Self) -> bool {
            self.pid == other.pid && self.image == other.image && self.same_namespace(other)
        }

        /// Whether the ids of both can be compared: one of an older build or another system names no namespace.
        fn same_namespace(&self, other: &Self) -> bool {
            match (&self.namespace, &other.namespace) {
                (Some(one), Some(two)) => one == two,
                _ => true,
            }
        }
    }

    /// A value this image of the process makes once, when it first names an owner, and an exec does not keep: the time
    /// it was made, in nanoseconds, with a random part, so a clock before the epoch or one that stands still still
    /// tells two images apart.
    pub(crate) fn image_token() -> &'static str {
        static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        TOKEN.get_or_init(|| {
            use std::hash::{BuildHasher as _, Hasher as _};
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos());
            // the standard library seeds RandomState from the system's randomness, once per image
            let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
            format!("{nanos:x}-{random:016x}")
        })
    }

    /// This process's PID namespace, as `/proc/self/ns/pid` names it; none where there is no such link.
    pub(crate) fn pid_namespace() -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            std::fs::read_link("/proc/self/ns/pid")
                .ok()
                .map(|link| link.to_string_lossy().into_owned())
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// Whether a live postmaster whose owner file names `owner` is taken over by `me` (this image of this process):
    /// only when that owner is gone, another process that no longer runs or an earlier image of this one (replaced by
    /// exec, so it can stop nothing). A postmaster with no owner file, or whose owner still runs, is only adopted: a server
    /// whose cluster `save-db` reaches, and a second handle in the owner's own image (a backup run in the server), which
    /// never stops it. An owner in another PID namespace is another process whose liveness cannot be told from
    /// here, whatever its id: adopted only.
    pub(crate) fn takes_over(owner: Option<&Owner>, me: &Owner, live: impl Fn(u32) -> bool) -> bool {
        let Some(owner) = owner else {
            return false;
        };
        if !owner.same_namespace(me) {
            return false;
        }
        if owner.pid != me.pid {
            return !live(owner.pid);
        }
        owner.image != me.image
    }

    /// The users named in `data_dir`'s owner file, the owner first: a line each of `<pid> <image> [<namespace>] [command]`,
    /// or `<pid>` from an older build. None where it does not read.
    pub(crate) fn users_of(data_dir: &Path) -> Vec<Owner> {
        let text = std::fs::read_to_string(data_dir.join(OWNER_FILE)).unwrap_or_default();
        text.lines().filter_map(user_of).collect()
    }

    fn user_of(line: &str) -> Option<Owner> {
        let mut fields = line.split_whitespace();
        let pid = fields.next()?.parse().ok()?;
        let image = fields.next().map(str::to_string);
        let (command, namespace): (Vec<&str>, Vec<&str>) = fields.partition(|field| *field == COMMAND);
        Some(Owner {
            pid,
            image,
            namespace: namespace.first().map(|namespace| (*namespace).to_string()),
            command: !command.is_empty(),
        })
    }

    /// The owner process named in `data_dir`'s owner file, for the cluster's tests (Unix only).
    #[cfg(all(test, unix))]
    pub(crate) fn owner_pid(data_dir: &Path) -> Option<u32> {
        users_of(data_dir).first().map(|owner| owner.pid)
    }

    /// The owner file's word for [`Owner::command`].
    const COMMAND: &str = "command";

    /// Name `users` those of the postmaster of `data_dir`. Without the file a postmaster this process leaves behind is only
    /// adopted by the next start, so a failure is logged and the start goes on.
    pub(crate) fn write_users(data_dir: &Path, users: &[Owner]) {
        let path = data_dir.join(OWNER_FILE);
        let mut text = String::new();
        for user in users {
            text.push_str(&format!("{} {}", user.pid, user.image.as_deref().unwrap_or("-")));
            let namespace = user.namespace.as_deref();
            for field in namespace
                .filter(|namespace| !namespace.contains(char::is_whitespace))
                .into_iter()
                .chain(user.command.then_some(COMMAND))
            {
                text.push(' ');
                text.push_str(field);
            }
            text.push('\n');
        }
        if let Err(err) = std::fs::write(&path, text) {
            tracing::error!("could not write {}: {err}", path.display());
        }
    }

    /// This image of this process uses the postmaster of `data_dir` no longer: whether no other process does, so that it is
    /// to be stopped now. One that is gone counts for nothing.
    fn last_user(data_dir: &Path) -> bool {
        let me = Owner::this_image(false);
        let mut users = users_of(data_dir);
        users.retain(|user| !user.is(&me) && !takes_over(Some(user), &me, process_live));
        if users.is_empty() {
            return true;
        }
        write_users(data_dir, &users);
        false
    }

    fn remove_owner(data_dir: &Path) {
        let path = data_dir.join(OWNER_FILE);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => tracing::warn!("could not remove {}: {err}", path.display()),
        }
    }

    fn ensure_major_can_start(dir: &Path, install_root: &Path, data_dir: &Path) -> Result<(), Error> {
        let Some(major) = pg_major(data_dir)? else {
            return Ok(());
        };
        if major == SHIPPED_MAJOR {
            return Ok(());
        }
        if old_install_present(dir, install_root) {
            Err(Error::new(format!(
                "PG_VERSION is {major} and this build only ships theseus {SHIPPED_VERSION}; pg_upgrade will not run"
            )))
        } else {
            Err(Error::new(format!(
                "PG_VERSION is {major} and theseus {SHIPPED_VERSION} has no previous binaries beside the install"
            )))
        }
    }

    /// How often a program of an install that is still open for writing is tried again.
    const BUSY_TRIES: usize = 50;

    /// Whether `err` is ETXTBSY, by its text, all that the crate keeps of it: an install just unpacked is open for writing for a
    /// moment longer in a child process that another thread started meanwhile. It is `initdb` that is busy, or the `postgres` that
    /// `initdb` asks its version through a shell before it makes anything.
    fn busy(err: &postgresql_embedded::Error) -> bool {
        cfg!(unix) && err.to_string().contains("Text file busy")
    }

    /// The cluster with its postmaster up. Its roles and database are [`roles::prepare`]'s.
    fn launch(
        dir: &Path,
        data_dir: &Path,
        options: &StartOptions,
        adopt_port: Option<u16>,
    ) -> Result<EmbeddedCluster, Error> {
        // the cluster's tools put the password into a connection URL as it is (postgresql_embedded's `Settings::url`)
        let given = &options.passwords;
        for given in [&given.superuser, &given.app, &given.replication].into_iter().flatten() {
            if !given
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~'))
            {
                return Err(Error::new(
                    "the embedded cluster's password may hold only letters, digits and - . _ ~ (its tools put it in a \
                     URL); give another, or let the seal make one",
                ));
            }
        }
        let settings = settings(dir, data_dir, options, adopt_port);
        // with the password given, initdb's file is written new (0600) only for a cluster not made yet, and removed
        // when this start is done with it, by a guard, on every path out; one an earlier process left goes first
        let mut initdb_guard = None;
        if options.passwords.superuser.is_some() {
            remove_stale_initdb_files(dir);
            if !data_dir.join("postgresql.conf").exists() {
                new_private_file(&settings.password_file, &settings.password)?;
                initdb_guard = Some(TempFile(settings.password_file.clone()));
            }
        } else {
            private_password_file(&settings.password_file, &settings.password)?;
        }
        let owned = if options.passwords.superuser.is_some() {
            dir.to_path_buf()
        } else {
            settings.password_file.clone()
        };
        // A socket directory under temp (socket_dir_for) is this user's alone; the data directory already is.
        #[cfg(unix)]
        if let Some(socket_dir) = settings
            .socket_dir
            .as_ref()
            .filter(|socket_dir| socket_dir.as_path() != data_dir)
        {
            use std::os::unix::fs::DirBuilderExt as _;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(socket_dir)
                .map_err(|err| {
                    Error::new(format!("create embedded postgres socket dir {}", socket_dir.display())).with_source(err)
                })?;
            socket_dir_private(socket_dir, &owned)?;
        }
        #[cfg(not(unix))]
        let _ = &owned;
        install(&settings.installation_dir)?;
        // PostgreSQL's own drop stops a live postmaster, one another process owns too, so the cluster wraps it before
        // anything here can return an error: an adopted postmaster then outlives a failed adoption (a wrong password,
        // a failed reload), and one this start launched is stopped on the way out
        let mut cluster = EmbeddedCluster {
            data_dir: settings.data_dir.clone(),
            server: std::mem::ManuallyDrop::new(PostgreSQL::new(settings)),
            stopped: adopt_port.is_none(),
            adopted: adopt_port.is_some(),
            named: false,
            app_password: String::new(),
            replication_password: String::new(),
        };
        let server = &mut *cluster.server;
        let mut set_up = server.setup();
        for _ in 0..BUSY_TRIES {
            if !set_up.as_ref().is_err_and(busy) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            set_up = server.setup();
        }
        drop(initdb_guard);
        set_up.map_err(|err| embedded("setup embedded postgres", data_dir, err))?;
        // A TCP connection has no TLS (Windows reaches the cluster that way; Unix has no TCP listener). initdb's host
        // method `password` asks for the password in clear text, which this client refuses over TCP. The file is SCRAM
        // before start on every platform, and a postmaster already live is reloaded: that needs no connection, which
        // could not be made until the rules change.
        {
            let data = server.settings().data_dir.clone();
            if scram_host_auth_file(&data.join("pg_hba.conf"))? && postmaster_live(&data) {
                let bin = server.settings().binary_dir();
                reload_postmaster(&data, &bin)?;
            }
        }
        if adopt_port.is_none() {
            let settings = server.settings();
            disown_lock(&settings.data_dir.join("postmaster.pid"))?;
            if let Some(socket_dir) = &settings.socket_dir {
                disown_lock(&socket_dir.join(format!(".s.PGSQL.{}.lock", settings.port)))?;
            }
            // The postmaster outlives a host that is killed, and keeps what it inherited: a program that hosts the node
            // opens descriptors without close-on-exec (the desktop app's CEF, its DevTools listening socket among them),
            // so they are marked before it starts. Rust's own are already.
            #[cfg(unix)]
            close_fds::set_fds_cloexec_threadsafe(3, &[]);
            server
                .start()
                .map_err(|err| embedded("start embedded postgres", data_dir, err))?;
            cluster.stopped = false;
            write_users(&server.settings().data_dir, &[Owner::this_image(options.command)]);
            cluster.named = true;
        }
        Ok(cluster)
    }

    /// Unpack [`ARCHIVE`] into `install_dir` (`<install>/<version>`) when it is not there yet. The archive's top
    /// directory is dropped, as theseus did. It is unpacked beside `install_dir` and renamed into place, so a process
    /// that stops part way leaves no half install, and two processes that unpack at once both end with one.
    fn install(install_dir: &Path) -> Result<(), Error> {
        if install_dir.join("bin").is_dir() {
            // an install from before this build had pgvector, or with another version of it
            add_pgvector(install_dir);
            return Ok(());
        }
        let parent = install_dir
            .parent()
            .ok_or_else(|| Error::new(format!("{} has no parent directory", install_dir.display())))?;
        std::fs::create_dir_all(parent)
            .map_err(|err| Error::new(format!("could not create {}", parent.display())).with_source(err))?;
        let unpack = parent.join(format!(".unpack-{SHIPPED_VERSION}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&unpack);
        let unpacked = unpack_archive(&unpack).and_then(|()| unpack_pgvector(&unpack));
        if let Err(err) = unpacked {
            let _ = std::fs::remove_dir_all(&unpack);
            return Err(err);
        }
        if let Err(err) = std::fs::rename(&unpack, install_dir) {
            let _ = std::fs::remove_dir_all(&unpack);
            if !install_dir.join("bin").is_dir() {
                return Err(Error::new(format!(
                    "could not move the Postgres install to {}",
                    install_dir.display()
                ))
                .with_source(err));
            }
        }
        tracing::info!(
            "Unpacked embedded Postgres {SHIPPED_VERSION} into {}",
            install_dir.display()
        );
        Ok(())
    }

    fn unpack_archive(dir: &Path) -> Result<(), Error> {
        let failed =
            |err: std::io::Error| Error::new("could not unpack the embedded Postgres archive").with_source(err);
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(ARCHIVE));
        for entry in archive.entries().map_err(failed)? {
            let mut entry = entry.map_err(failed)?;
            // theseus archives hold one top directory, postgresql-<version>-<target>/, which is dropped.
            let inner = |path: std::borrow::Cow<'_, Path>| -> Result<PathBuf, Error> {
                let inner: PathBuf = path.components().skip(1).collect();
                if inner
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
                {
                    return Ok(dir.join(inner));
                }
                Err(Error::new(format!(
                    "the embedded Postgres archive has an entry outside its directory: {}",
                    inner.display()
                )))
            };
            let target = inner(entry.path().map_err(failed)?)?;
            if target == dir {
                continue;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(failed)?;
            }
            // a hard link names its file by the path in the archive, top directory included (the time zones' other names)
            if entry.header().entry_type().is_hard_link() {
                let link = entry.link_name().map_err(failed)?.unwrap_or_default();
                let file = inner(link)?;
                std::fs::hard_link(&file, &target)
                    .or_else(|_| std::fs::copy(&file, &target).map(|_| ()))
                    .map_err(failed)?;
                continue;
            }
            entry.unpack(&target).map_err(failed)?;
        }
        Ok(())
    }

    /// The pgvector archive built in and its version, `None` for a build without it.
    #[must_use]
    pub fn pgvector() -> Option<(&'static [u8], &'static str)> {
        (!PGVECTOR_ARCHIVE.is_empty() && !PGVECTOR_VERSION.is_empty()).then_some((PGVECTOR_ARCHIVE, PGVECTOR_VERSION))
    }

    /// The `default_version` an install's `vector.control` names, `None` when it has no pgvector, or one that is not
    /// trusted ([`trust_pgvector`]).
    fn installed_pgvector(install_dir: &Path) -> Option<String> {
        let control = std::fs::read_to_string(install_dir.join(PGVECTOR_CONTROL)).ok()?;
        if !control.contains(PGVECTOR_TRUSTED) {
            return None;
        }
        control.lines().find_map(|line| {
            let value = line
                .trim()
                .strip_prefix("default_version")?
                .trim_start()
                .strip_prefix('=')?;
            Some(value.trim().trim_matches('\'').to_owned())
        })
    }

    /// Put the pgvector built in into an install that is already there, when it has none or another version. An install
    /// this process may not write (a packaged one) stays as it is, with a warning: the start goes on, and vector search
    /// is as that install has it.
    fn add_pgvector(install_dir: &Path) {
        let Some((_, version)) = pgvector() else {
            return;
        };
        if installed_pgvector(install_dir).as_deref() == Some(version) {
            return;
        }
        match unpack_pgvector(install_dir) {
            Ok(()) => tracing::info!(
                "Added pgvector {version} to the embedded Postgres in {}",
                install_dir.display()
            ),
            Err(err) => tracing::warn!(
                error = %err,
                "Could not add pgvector {version} to the embedded Postgres in {}; vector search stays as that install has it",
                install_dir.display()
            ),
        }
    }

    /// Mark the extension of the control file `control` trusted, which pgvector's own is not: the owner of a database
    /// may then make it there, as it may `pg_trgm` and `unaccent`. The application's role makes it at the first vector
    /// field or semantic search, and restores a dump that has it, with no superuser.
    fn trust_pgvector(control: &Path) -> std::io::Result<()> {
        use std::io::Write as _;
        if std::fs::read_to_string(control)?.contains(PGVECTOR_TRUSTED) {
            return Ok(());
        }
        let mut file = std::fs::OpenOptions::new().append(true).open(control)?;
        writeln!(file, "\n{PGVECTOR_TRUSTED}")
    }

    /// Unpack [`PGVECTOR_ARCHIVE`] over the install in `dir`. Each file is written beside its place and renamed, so a
    /// postmaster that has the library loaded keeps its own copy, and a stop part way leaves whole files. build.rs has
    /// checked that every entry is one of the extension's files.
    fn unpack_pgvector(dir: &Path) -> Result<(), Error> {
        if PGVECTOR_ARCHIVE.is_empty() {
            return Ok(());
        }
        let failed = |err: std::io::Error| Error::new("could not unpack the pgvector archive").with_source(err);
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(PGVECTOR_ARCHIVE));
        for entry in archive.entries().map_err(failed)? {
            let mut entry = entry.map_err(failed)?;
            if entry.header().entry_type().is_dir() {
                continue;
            }
            let inner: PathBuf = entry.path().map_err(failed)?.into_owned();
            if !inner
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
            {
                return Err(Error::new(format!(
                    "the pgvector archive has an entry outside its directory: {}",
                    inner.display()
                )));
            }
            let target = dir.join(&inner);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(failed)?;
            }
            let mut name = target.file_name().unwrap_or_default().to_os_string();
            name.push(format!(".new-{}", std::process::id()));
            let staged = target.with_file_name(name);
            entry.unpack(&staged).map_err(failed)?;
            if inner == Path::new(PGVECTOR_CONTROL) {
                trust_pgvector(&staged).map_err(failed)?;
            }
            if let Err(err) = std::fs::rename(&staged, &target) {
                let _ = std::fs::remove_file(&staged);
                return Err(failed(err));
            }
        }
        Ok(())
    }

    /// The archive built in and its Postgres version, for `moqui embedded checksum`.
    #[must_use]
    pub fn archive() -> Option<(&'static [u8], &'static str)> {
        Some((ARCHIVE, SHIPPED_VERSION))
    }

    /// Unpack the Postgres built in for the runtime `runtime_dir` (`<install>/<version>`, [`super::install_dir`]) when
    /// it is not there yet, as the first start would (`moqui embedded unpack`). Returns where it is.
    ///
    /// # Errors
    ///
    /// Returns an error when the archive cannot be unpacked or moved into place.
    pub fn unpack_install(runtime_dir: &Path) -> Result<PathBuf, Error> {
        let dir = super::install_dir(runtime_dir).join(SHIPPED_VERSION);
        install(&dir)?;
        Ok(dir)
    }

    fn settings(dir: &Path, data_dir: &Path, options: &StartOptions, adopt_port: Option<u16>) -> Settings {
        let StartOptions {
            max_connections,
            role,
            ref install_dir,
            pg_stat_statements,
            settings: ref conf_settings,
            passwords: ClusterPasswords {
                superuser: ref password,
                ..
            },
            command: _,
        } = *options;
        let mut settings = Settings::new();
        // The unpacked install of this build's version (`install`), trusted as it is: nothing is looked up or
        // downloaded.
        settings.installation_dir = super::plain_path(
            install_dir
                .clone()
                .unwrap_or_else(|| dir.join("install"))
                .join(SHIPPED_VERSION),
        );
        settings.trust_installation_dir = true;
        settings.password_file = match password {
            // initdb's own, removed once it ran
            Some(_) => super::plain_path(dir.join(format!(".initdb-password-{}", std::process::id()))),
            None => super::plain_path(dir.join("pgpass")),
        };
        settings.data_dir = super::plain_path(data_dir.to_path_buf());
        settings.temporary = false;
        settings.timeout = None;
        // fsync=on overrides pg_ctl's `-F`. Sim keeps it on too; synchronous_commit is its only relaxation.
        // the entity cluster's is Postgres's own default: on 16MB a load's growing data kept the backends evicting
        // dirty pages, and their writeback stalled every query (plans/archive/LoadRunner.md section 11)
        let buffers = match role {
            ClusterRole::Entity => "128MB",
            ClusterRole::Sim => "8MB",
        };
        settings.configuration.insert(
            "shared_buffers".to_string(),
            conf_settings
                .shared_buffers
                .clone()
                .unwrap_or_else(|| buffers.to_string()),
        );
        // the conf's work_mem, maintenance_work_mem and effective_cache_size; Postgres's defaults otherwise
        for (_, name, value) in conf_settings.entries() {
            if let (Some(value), true) = (value, name != "shared_buffers") {
                settings.configuration.insert(name.to_string(), value.to_string());
            }
        }
        let scratch = dir.join(SCRATCH_MARK).is_file();
        let durable = if scratch { "off" } else { "on" };
        for name in ["fsync", "full_page_writes"] {
            settings.configuration.insert(name.to_string(), durable.to_string());
        }
        if role == ClusterRole::Sim || scratch {
            settings
                .configuration
                .insert("synchronous_commit".to_string(), "off".to_string());
        } else {
            // Block incrementals (Postgres 17+) read WAL summaries. The setting is postmaster-level,
            // so a cluster that is already up picks it up the next time this process starts it.
            settings
                .configuration
                .insert("summarize_wal".to_string(), "on".to_string());
        }
        if pg_stat_statements {
            // Postmaster-level, as summarize_wal; track_io_timing is not, but belongs with it (I/O time per statement).
            settings
                .configuration
                .insert("shared_preload_libraries".to_string(), "pg_stat_statements".to_string());
            settings
                .configuration
                .insert("track_io_timing".to_string(), "on".to_string());
        }
        settings
            .configuration
            .insert("logging_collector".to_string(), "off".to_string());
        settings
            .configuration
            .insert("max_connections".to_string(), max_connections.to_string());
        #[cfg(unix)]
        {
            settings.socket_dir = Some(socket_dir_for(data_dir, &std::env::temp_dir()));
            settings.port = adopt_port.unwrap_or(PORT);
            // Empty listen_addresses disables TCP.
            settings
                .configuration
                .insert("listen_addresses".to_string(), String::new());
        }
        #[cfg(not(unix))]
        {
            settings.socket_dir = None;
            settings.host = "127.0.0.1".to_string();
            // Port 0 asks postgresql_embedded to bind an ephemeral port.
            settings.port = adopt_port.unwrap_or(0);
            settings
                .configuration
                .insert("listen_addresses".to_string(), "127.0.0.1".to_string());
        }
        match password {
            Some(given) => settings.password.clone_from(given),
            None => reuse_password(&mut settings),
        }
        settings
    }

    /// Remove the password files a boot with no seal left in the cluster directory `dir`, each once a start opened the
    /// cluster with that password `given`: its caller keeps it (`seal.json`). A `pgpass` with another password than the
    /// one given stays, as it may be another cluster's.
    fn remove_left_passwords(dir: &Path, given: &ClusterPasswords) {
        let same = |file: &Path, given: &str| std::fs::read_to_string(file).is_ok_and(|left| left.trim() == given);
        let superuser = dir.join("pgpass");
        let mut files = Vec::new();
        if given.superuser.as_ref().is_some_and(|given| same(&superuser, given)) {
            files.push(superuser);
        }
        // these the start gives the roles, so a file with another one is out of date
        if given.app.is_some() {
            files.push(dir.join(super::APP_PASSWORD_FILE));
        }
        if given.replication.is_some() {
            files.push(dir.join(super::REPLICATION_PASSWORD_FILE));
        }
        for file in files {
            match std::fs::remove_file(&file) {
                Ok(()) => tracing::warn!(
                    "Removed {}: the password of the embedded cluster is in seal.json now \
                     (plans/archive/Sealed-Secrets.md S4)",
                    file.display()
                ),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => tracing::error!("Could not remove {}: {err}", file.display()),
            }
        }
    }

    /// A file for one run of a Postgres tool, removed when dropped, whether the tool ran or failed: initdb's password
    /// file, so no password stays on disk, and a restore's list.
    struct TempFile(PathBuf);

    impl Drop for TempFile {
        fn drop(&mut self) {
            match std::fs::remove_file(&self.0) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => tracing::error!("could not remove {}: {err}", self.0.display()),
            }
        }
    }

    /// Remove the initdb password files an earlier start left beside the cluster (a crash, or a process killed during
    /// initdb), so none is read again by a later process of the same pid.
    fn remove_stale_initdb_files(dir: &Path) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(".initdb-password-") {
                match std::fs::remove_file(entry.path()) {
                    Ok(()) => tracing::warn!("Removed {}, which an earlier start left", entry.path().display()),
                    Err(err) => tracing::error!("could not remove {}: {err}", entry.path().display()),
                }
            }
        }
    }

    /// Write `text` to a new file only this user may read (`0600`), refusing one that is there already.
    fn new_private_file(path: &Path, text: &str) -> Result<(), Error> {
        use std::io::Write as _;
        moqui_lib::private_fs::file_options()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .map_err(|err| Error::new(format!("embedded postgres password file {}", path.display())).with_source(err))
    }

    /// The superuser's password file, only this user's (`0600`): written here with `password` when it is missing (the
    /// setup then leaves it as it is), else its mode set (SEC-DAT-06).
    fn private_password_file(path: &Path, password: &str) -> Result<(), Error> {
        use std::io::Write as _;
        let failed = |err: std::io::Error| {
            Error::new(format!("embedded postgres password file {}", path.display())).with_source(err)
        };
        if path.exists() {
            return moqui_lib::private_fs::restrict(path).map_err(failed);
        }
        if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            moqui_lib::private_fs::create_dir_all(parent).map_err(failed)?;
        }
        moqui_lib::private_fs::file_options()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut file| file.write_all(password.as_bytes()))
            .map_err(failed)
    }

    /// Refuses a socket directory under temp that is not this user's alone: another user who made it first (it was
    /// there, so `create` kept its owner and mode) could replace the socket and take the server's connections
    /// (SEC-OUT-06). This user is the owner of `owned`, the password file just written or made private.
    #[cfg(unix)]
    fn socket_dir_private(socket_dir: &Path, owned: &Path) -> Result<(), Error> {
        use std::os::unix::fs::MetadataExt as _;
        let meta = |path: &Path| {
            std::fs::symlink_metadata(path)
                .map_err(|err| Error::new(format!("embedded postgres socket dir {}", path.display())).with_source(err))
        };
        let (dir, me) = (meta(socket_dir)?, meta(owned)?.uid());
        if !dir.is_dir() || dir.uid() != me || dir.mode() & 0o777 != 0o700 {
            return Err(Error::new(format!(
                "the embedded postgres socket dir {} is not this user's alone (owner {}, mode {:o}): remove it, or make \
                 it this user's with mode 0700",
                socket_dir.display(),
                dir.uid(),
                dir.mode() & 0o7777
            )));
        }
        Ok(())
    }

    fn reuse_password(settings: &mut Settings) {
        let Ok(text) = std::fs::read_to_string(&settings.password_file) else {
            return;
        };
        let text = text.trim();
        if !text.is_empty() {
            settings.password = text.to_string();
        }
    }

    fn pg_major(data_dir: &Path) -> Result<Option<u32>, Error> {
        let path = data_dir.join("PG_VERSION");
        if !path.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|err| Error::new(format!("read {}", path.display())).with_source(err))?;
        let major = text
            .trim()
            .parse::<u32>()
            .map_err(|_| Error::new(format!("PG_VERSION {:?} is not a major version", text.trim())))?;
        Ok(Some(major))
    }

    fn postmaster_lock(data_dir: &Path) -> Result<Option<PostmasterLock>, Error> {
        let path = data_dir.join("postmaster.pid");
        if !path.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&path).map_err(|err| Error::new("read postmaster.pid").with_source(err))?;
        let mut lines = text.lines();
        let pid_line = lines.next().unwrap_or("").trim();
        // a standalone backend writes its pid negative: initdb's, or a person's `postgres --single`. Left by one that is
        // gone the file holds nothing, and the postmaster takes its place (as Postgres itself does); a live one has the
        // data directory to itself.
        if let Some(standalone) = pid_line.strip_prefix('-').and_then(|pid| pid.parse::<u32>().ok()) {
            if process_live(standalone) {
                return Err(Error::new(format!(
                    "{} is in use by the standalone Postgres process {standalone}: the first start of another server \
                     that is making it, or a `postgres --single`. Start again when it has ended",
                    data_dir.display()
                )));
            }
            return Ok(None);
        }
        let pid: u32 = pid_line
            .parse()
            .map_err(|_| Error::new(format!("postmaster.pid pid {pid_line:?} is not a pid")))?;
        let lock_dir = PathBuf::from(lines.next().unwrap_or("").trim());
        let _started = lines.next();
        let port_line = lines
            .next()
            .ok_or_else(|| Error::new("postmaster.pid has no port"))?
            .trim();
        let port: u16 = port_line
            .parse()
            .map_err(|_| Error::new(format!("postmaster.pid port {port_line:?} is not a port")))?;
        Ok(Some(PostmasterLock {
            pid,
            port,
            data_dir: lock_dir,
        }))
    }

    /// `initdb --auth password` asks for the password in clear text. Over TCP this client refuses that, so a
    /// `host` line's method `password` becomes `scram-sha-256`. A `local` line stays: clear text on this machine's
    /// Unix socket is still answered. A comment is left as written, including the word password in the header.
    /// The second value is whether a line changed.
    fn scram_host_auth(text: &str) -> (String, bool) {
        let mut changed = false;
        let mut out = String::with_capacity(text.len() + 16);
        for line in text.split_inclusive('\n') {
            let (body, newline) = match line.strip_suffix('\n') {
                Some(body) => (body, "\n"),
                None => (line, ""),
            };
            let (rule, cr) = match body.strip_suffix('\r') {
                Some(rule) => (rule, "\r"),
                None => (body, ""),
            };
            if let Some(rewritten) = rewrite_host_password_line(rule) {
                changed = true;
                out.push_str(&rewritten);
            } else {
                out.push_str(rule);
            }
            out.push_str(cr);
            out.push_str(newline);
        }
        (out, changed)
    }

    /// The method field of a TCP rule, when it is `password`. `None` leaves the line as it is.
    fn rewrite_host_password_line(line: &str) -> Option<String> {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return None;
        }
        let kind = trimmed.split_whitespace().next().unwrap_or("");
        if !kind.starts_with("host") {
            return None;
        }
        let method = field_range(line, 4)?;
        if &line[method.start..method.end] != "password" {
            return None;
        }
        let mut rewritten = String::with_capacity(line.len() + 8);
        rewritten.push_str(&line[..method.start]);
        rewritten.push_str("scram-sha-256");
        rewritten.push_str(&line[method.end..]);
        Some(rewritten)
    }

    /// Byte range of whitespace-separated field `index` in `line`.
    fn field_range(line: &str, index: usize) -> Option<std::ops::Range<usize>> {
        let bytes = line.as_bytes();
        let mut seen = 0;
        let mut i = 0;
        while i < bytes.len() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if seen == index {
                return Some(start..i);
            }
            seen += 1;
        }
        None
    }

    /// Rewrite `path` as [`scram_host_auth`]. A missing file is left missing. True when the file changed.
    fn scram_host_auth_file(path: &Path) -> Result<bool, Error> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(Error::new(format!("read {}", path.display())).with_source(err)),
        };
        let (rewritten, changed) = scram_host_auth(&text);
        if !changed {
            return Ok(false);
        }
        std::fs::write(path, rewritten)
            .map_err(|err| Error::new(format!("write {}", path.display())).with_source(err))?;
        Ok(true)
    }

    /// `pg_ctl reload` so a postmaster that is already up reads `pg_hba.conf`. No SQL connection can do it:
    /// until the reload, that postmaster still asks for the password in clear text.
    fn reload_postmaster(data_dir: &Path, bin_dir: &Path) -> Result<(), Error> {
        let pg_ctl = tool_bin(bin_dir, "pg_ctl");
        let mut command = std::process::Command::new(&pg_ctl);
        command.args(["reload", "-D"]).arg(data_dir);
        #[cfg(windows)]
        shield_from_ctrl_c(&mut command);
        let output = command
            .output()
            .map_err(|err| Error::new(format!("run {}", pg_ctl.display())).with_source(err))?;
        if output.status.success() {
            return Ok(());
        }
        let detail = String::from_utf8_lossy(&output.stderr);
        Err(Error::new(format!(
            "pg_ctl reload for {} exited {}: {detail}",
            data_dir.display(),
            output.status
        )))
    }

    /// True when `data_dir/postmaster.pid` names a live process.
    pub(crate) fn postmaster_live(data_dir: &Path) -> bool {
        matches!(postmaster_lock(data_dir), Ok(Some(lock)) if postmaster_process(lock.pid))
    }

    /// Whether `pid`, from a lock file, is a live Postgres process. Where a killed server's process ids come again (a
    /// container or a Flatpak, whose ids begin at 1 in each run) the lock it left may name any program of this run, or one
    /// of its threads, whose ids `/proc` and `kill` answer for too. Linux only; elsewhere a live process.
    pub(crate) fn postmaster_process(pid: u32) -> bool {
        // a name that does not read leaves the process what the lock says it is
        process_live(pid)
            && (!cfg!(target_os = "linux")
                || std::fs::read_to_string(format!("/proc/{pid}/comm"))
                    .ok()
                    .is_none_or(|name| name.trim() == "postgres"))
    }

    /// Free the lock file at `path` (Postgres has one for the data directory and one for its socket) when a postmaster that
    /// is gone left it and another program has its process id now: Postgres refuses to start while the id it names is live,
    /// so it gets one that no process has. The rest stays as it is, and Postgres takes the file as it always does, so a
    /// server that still holds the cluster's shared memory is still seen.
    fn disown_lock(path: &Path) -> Result<(), Error> {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Ok(());
        };
        let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
        // a negative id is a standalone backend's, which `postmaster_lock` has looked at
        let Ok(pid) = first.trim().parse::<u32>() else {
            return Ok(());
        };
        if !process_live(pid) || postmaster_process(pid) {
            return Ok(());
        }
        std::fs::write(path, format!("{}\n{rest}", i32::MAX))
            .map_err(|err| Error::new(format!("rewrite {}", path.display())).with_source(err))?;
        tracing::info!(
            "{} was left by a postmaster that is gone: its process id {pid} is another program's now",
            path.display()
        );
        Ok(())
    }

    /// The directory of the postmaster's Unix socket: the data directory, unless its socket pathname is too long or the shell
    /// would split or interpret it. postgresql_embedded passes the socket directory to `pg_ctl` inside its `-o` options
    /// string without quoting, and `pg_ctl` runs that string through the shell, so a data directory under "Application
    /// Support" (the desktop app on macOS) or any path with a space would not start. Such a cluster has its socket in
    /// `moqui-pg-<hash of the data directory>` under `temp`, the same directory on each start so a live postmaster is
    /// found again. Postgres touches its socket files hourly, which keeps temp cleaners off them.
    #[cfg(unix)]
    pub(crate) fn socket_dir_for(data_dir: &Path, temp: &Path) -> PathBuf {
        let shell_safe = |path: &Path| {
            path.to_str().is_some_and(|text| {
                text.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/._-+@%:,".contains(&b))
            })
        };
        let fits =
            |dir: &Path| std::os::unix::net::SocketAddr::from_pathname(dir.join(format!(".s.PGSQL.{PORT}"))).is_ok();
        if shell_safe(data_dir) && fits(data_dir) {
            return data_dir.to_path_buf();
        }
        // FNV-1a: stable across builds and toolchains, unlike std's hasher, since a later build must find the socket a
        // running postmaster has.
        let hash = data_dir
            .as_os_str()
            .as_encoded_bytes()
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
            });
        let name = format!("moqui-pg-{hash:016x}");
        let under_temp = temp.join(&name);
        if temp.is_absolute() && shell_safe(temp) && fits(&under_temp) {
            under_temp
        } else {
            Path::new("/tmp").join(name)
        }
    }

    /// Remove an empty, external socket directory when the caller discards its stopped scratch cluster.
    /// The data directory itself and any directory still containing a socket are left alone.
    #[cfg(unix)]
    pub fn remove_scratch_socket(data_dir: &Path) {
        let socket_dir = socket_dir_for(data_dir, &std::env::temp_dir());
        if socket_dir != data_dir {
            let _ = std::fs::remove_dir(socket_dir);
        }
    }

    /// `pg_ctl stop -m <mode>` for a live postmaster of `data_dir`, with the `pg_ctl` under `install_dir`. True when
    /// no postmaster is left live there.
    ///
    /// On Windows `pg_ctl` runs in a new process group. A Ctrl-C that is stopping a test is delivered to every process
    /// in the console group, and `pg_ctl` would otherwise exit `0xC000013A` before the postmaster released its files.
    /// A postmaster still live after that is stopped with `taskkill`.
    pub fn stop_postmaster(data_dir: &Path, install_dir: &Path, mode: &str) -> bool {
        if !postmaster_live(data_dir) {
            return true;
        }
        let pg_ctl = pg_ctl_path(install_dir);
        let mut command = std::process::Command::new(&pg_ctl);
        command.args(["stop", "-m", mode, "-D"]).arg(data_dir);
        #[cfg(windows)]
        shield_from_ctrl_c(&mut command);
        match command.output() {
            Ok(output) if output.status.success() => {}
            Ok(output) => {
                tracing::warn!(
                    "pg_ctl stop for {} exited {}: {}",
                    data_dir.display(),
                    output.status,
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            Err(err) => tracing::warn!("could not run {}: {err}", pg_ctl.display()),
        }
        #[cfg(windows)]
        if postmaster_live(data_dir) {
            kill_postmaster_tree(data_dir);
        }
        !postmaster_live(data_dir)
    }

    /// [`stop_postmaster`] of a postmaster this process is the last user of, cleanly, as its cluster's drop does: for a
    /// process that ends by a signal. One another process uses keeps running.
    pub fn stop_own_postmaster(data_dir: &Path, install_dir: &Path) {
        let _turn = data_dir.parent().and_then(short_turn);
        let me = Owner::this_image(false);
        let named = users_of(data_dir).iter().any(|user| user.is(&me));
        if named && last_user(data_dir) && stop_postmaster(data_dir, install_dir, "fast") {
            remove_owner(data_dir);
        }
    }

    /// `CREATE_NEW_PROCESS_GROUP`. Ctrl-C in this console does not reach the child. Not `DETACHED_PROCESS`,
    /// `CREATE_NO_WINDOW`, or `CREATE_NEW_CONSOLE`: `pg_ctl` shares this console, which it needs to signal the
    /// postmaster, and a new console enables Ctrl-C again.
    #[cfg(windows)]
    fn shield_from_ctrl_c(command: &mut std::process::Command) {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }

    /// The pid in `data_dir/postmaster.pid` when that file records this data directory. A pid that names another
    /// directory is left alone: the number may have been reused.
    #[cfg(windows)]
    fn postmaster_pid(data_dir: &Path) -> Option<u32> {
        let lock = postmaster_lock(data_dir).ok().flatten()?;
        same_data_dir(&lock.data_dir, data_dir).then_some(lock.pid)
    }

    #[cfg(windows)]
    fn same_data_dir(recorded: &Path, data_dir: &Path) -> bool {
        let fold = |path: &Path| {
            let text = path.to_string_lossy().replace('\\', "/");
            let text = text.trim_start_matches("//?/");
            text.trim_end_matches('/').to_ascii_lowercase()
        };
        if fold(recorded) == fold(data_dir) {
            return true;
        }
        match (std::fs::canonicalize(recorded), std::fs::canonicalize(data_dir)) {
            (Ok(left), Ok(right)) => fold(&left) == fold(&right),
            _ => false,
        }
    }

    /// `taskkill /F /T` for the postmaster `data_dir` still has, then wait until that pid is gone.
    #[cfg(windows)]
    fn kill_postmaster_tree(data_dir: &Path) {
        let Some(pid) = postmaster_pid(data_dir) else {
            tracing::warn!(
                "postmaster of {} is still live and its pid file is not this data directory",
                data_dir.display()
            );
            return;
        };
        let mut command = std::process::Command::new("taskkill");
        command
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        shield_from_ctrl_c(&mut command);
        if let Err(err) = command.status() {
            tracing::warn!("could not stop postmaster {pid} of {}: {err}", data_dir.display());
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while process_live(pid) {
            if std::time::Instant::now() >= deadline {
                tracing::warn!("postmaster {pid} of {} is still live", data_dir.display());
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// `pg_ctl` of this build's theseus version under `install_dir`.
    pub(crate) fn pg_ctl_path(install_dir: &Path) -> PathBuf {
        tool_bin(&install_dir.join(SHIPPED_VERSION).join("bin"), "pg_ctl")
    }

    pub fn process_live(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        #[cfg(target_os = "linux")]
        {
            linux_process_live(pid)
        }
        #[cfg(all(unix, not(target_os = "linux")))]
        {
            std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .status()
                .is_ok_and(|status| status.success())
        }
        #[cfg(windows)]
        {
            windows_process_live(pid)
        }
    }

    #[cfg(target_os = "linux")]
    fn linux_process_live(pid: u32) -> bool {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            return false;
        };
        let Some(end) = stat.rfind(')') else {
            return false;
        };
        let state = stat[end + 1..].split_whitespace().next().unwrap_or("");
        !state.is_empty() && state != "Z"
    }

    /// Whether a `tasklist /FI "PID eq <pid>"` probe says `pid` is live.
    ///
    /// `ran` is false when `tasklist` did not start; `success` is a zero exit. A probe that did not
    /// run, or that exited without success, counts as live: a sweep must not stop another run's
    /// database because it could not tell. A successful listing is live when it names `pid` and is
    /// not the English "no tasks" line. A successful listing that does not name `pid` (a localized
    /// absence line included) is not live. Only the Windows probe and its test call it.
    #[cfg(any(windows, test))]
    fn tasklist_probe_live(ran: bool, success: bool, stdout: &str, pid: u32) -> bool {
        if !ran || !success {
            return true;
        }
        stdout.contains(&pid.to_string()) && !stdout.to_ascii_lowercase().contains("no tasks")
    }

    /// `tasklist` is the process probe that does not add a Windows crate.
    #[cfg(windows)]
    fn windows_process_live(pid: u32) -> bool {
        match std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
        {
            Ok(output) => {
                let text = String::from_utf8_lossy(&output.stdout);
                tasklist_probe_live(true, output.status.success(), &text, pid)
            }
            Err(_) => tasklist_probe_live(false, false, "", pid),
        }
    }

    fn old_install_present(cluster_dir: &Path, install_root: &Path) -> bool {
        // This build's binaries live in `<install>/<version>` (`settings`). Anything inside that tree is this theseus
        // install.
        let shipped = install_root.join(SHIPPED_VERSION);
        other_server(cluster_dir, &shipped, install_root) || other_server(install_root, &shipped, install_root)
    }

    fn other_server(dir: &Path, shipped: &Path, shipped_root: &Path) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path == *shipped || path == *shipped_root || path.starts_with(shipped) || !path.is_dir() {
                continue;
            }
            if has_server_bin(&path) {
                return true;
            }
        }
        false
    }

    fn has_server_bin(dir: &Path) -> bool {
        let bin = dir.join("bin");
        bin.join("postgres").is_file()
            || bin.join("pg_upgrade").is_file()
            || bin.join("postgres.exe").is_file()
            || bin.join("pg_upgrade.exe").is_file()
    }

    fn connect_args(cluster: &EmbeddedCluster, database: &str) -> Vec<String> {
        let settings = cluster.server.settings();
        let mut args = vec![
            "--username".to_string(),
            APP_ROLE.to_string(),
            "--port".to_string(),
            settings.port.to_string(),
            "--dbname".to_string(),
            database.to_string(),
            "--no-password".to_string(),
        ];
        #[cfg(unix)]
        if let Some(socket) = &settings.socket_dir {
            args.push("--host".to_string());
            args.push(socket.display().to_string());
        }
        #[cfg(not(unix))]
        {
            args.push("--host".to_string());
            args.push(settings.host.clone());
        }
        args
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

    /// Make `dump` empty and this user's alone (`0600`), one that is there already too, before a dump is written to it.
    fn private_dump(dump: &Path) -> Result<(), Error> {
        moqui_lib::private_fs::file_options()
            .write(true)
            .create(true)
            .truncate(true)
            .open(dump)
            .and_then(|_| moqui_lib::private_fs::restrict(dump))
            .map_err(|err| Error::new(format!("create {}", dump.display())).with_source(err))
    }

    /// Run the Postgres tool `name` as [`APP_ROLE`] and give what it printed.
    fn tool_output(cluster: &EmbeddedCluster, name: &str, args: &[String]) -> Result<String, Error> {
        let bin = tool_bin(&cluster.server.settings().binary_dir(), name);
        let output = std::process::Command::new(&bin)
            .args(args)
            .env("PGPASSWORD", &cluster.app_password)
            .output()
            .map_err(|err| Error::new(format!("run {}", bin.display())).with_source(err))?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        let detail = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        );
        Err(Error::new(format!("{name} exited {}: {detail}", output.status)))
    }

    fn embedded(context: &str, data_dir: &Path, err: postgresql_embedded::Error) -> Error {
        let log = log_tail(&data_dir.join("start.log"));
        let message = if log.is_empty() {
            context.to_string()
        } else {
            format!("{context}: {log}")
        };
        Error::new(message).with_source(err)
    }

    fn log_tail(path: &Path) -> String {
        let Ok(text) = std::fs::read_to_string(path) else {
            return String::new();
        };
        let mut start = text.len().saturating_sub(1_500);
        while start < text.len() && !text.is_char_boundary(start) {
            start += 1;
        }
        text[start..].to_string()
    }

    // Inline `mod cluster` loads children from embedded/cluster/, not from beside embedded.rs.
    // The rewriter test is its own module: `tests` is Unix-only, and this one runs on every platform.
    #[cfg(all(test, unix))]
    mod client_cert_tests;
    #[cfg(test)]
    mod hba_tests;
    #[cfg(all(test, windows))]
    mod stop_tests;
    #[cfg(test)]
    mod tasklist_tests;
    #[cfg(all(test, unix))]
    mod tests;
}

#[cfg(all(feature = "embedded-postgres", unix))]
pub use cluster::remove_scratch_socket;
#[cfg(feature = "embedded-postgres")]
pub use cluster::{archive, pgvector, process_live, stop_own_postmaster, stop_postmaster, unpack_install};
#[cfg(feature = "embedded-postgres")]
pub use cluster::{
    database_dump_path, load_save, load_save_with, lock_offline, save_db, save_db_to, shared_install_dir,
    sibling_dumps, ClusterRole, EmbeddedCluster, OfflineLock, StartOptions, ToolTarget, APP_ROLE, REPLICATION_ROLE,
    SCRATCH_MARK,
};
#[cfg(feature = "embedded-postgres")]
pub(crate) use cluster::{DATABASE, DUMP_ARGS};

/// The files beside the data that keep the roles' passwords of a cluster with no seal, as `pgpass` keeps the
/// superuser's.
pub(crate) const APP_PASSWORD_FILE: &str = "pgpass-app";
pub(crate) const REPLICATION_PASSWORD_FILE: &str = "pgpass-replication";

/// The passwords of an embedded cluster's roles, each `None` when the server has no seal that keeps it. Its `Debug`
/// shows nothing of them.
#[derive(Clone, Default)]
pub struct ClusterPasswords {
    /// The bootstrap superuser's, which signs in only while the cluster starts.
    pub superuser: Option<String>,
    /// The application's role's, which every pool of the server signs in with.
    pub app: Option<String>,
    /// The replication role's, for a physical backup.
    pub replication: Option<String>,
}

impl std::fmt::Debug for ClusterPasswords {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClusterPasswords(..)")
    }
}

/// Without embedded Postgres there is no archive.
#[cfg(not(feature = "embedded-postgres"))]
#[must_use]
pub fn archive() -> Option<(&'static [u8], &'static str)> {
    None
}

/// Without embedded Postgres there is no pgvector built in.
#[cfg(not(feature = "embedded-postgres"))]
#[must_use]
pub fn pgvector() -> Option<(&'static [u8], &'static str)> {
    None
}

/// Without embedded Postgres there is nothing to unpack.
///
/// # Errors
///
/// Always: this build has no embedded Postgres.
#[cfg(not(feature = "embedded-postgres"))]
pub fn unpack_install(_runtime_dir: &std::path::Path) -> Result<std::path::PathBuf, moqui_lib::error::Error> {
    Err(moqui_lib::error::Error::new("embedded postgres is not in this build"))
}

/// `canonicalize` on Windows prefixes `\\?\`. theseus `initdb` rewrites `\` as `/` and then cannot
/// spawn `//?/D:/.../postgres.exe`. A normal absolute path is what the postmaster can run. A path
/// that would not fit in `MAX_PATH` keeps the prefix.
fn plain_path(path: std::path::PathBuf) -> std::path::PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        let plain = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{rest}")
        } else if let Some(rest) = text.strip_prefix(r"\\?\") {
            rest.to_string()
        } else {
            return path;
        };
        if plain.encode_utf16().count() >= 260 {
            return path;
        }
        std::path::PathBuf::from(plain)
    }
    #[cfg(not(windows))]
    path
}

/// Where the embedded Postgres of a runtime is unpacked: `postgres` under the [`install_root`]. Absolute, since the
/// install path is handed on verbatim.
#[must_use]
pub fn install_dir(runtime_dir: &std::path::Path) -> std::path::PathBuf {
    plain_path(install_root(runtime_dir).join("postgres"))
}

/// Where the programs built into the binary (Postgres, OpenSearch, Chromium) are unpacked, each in a directory of its
/// own: `MOQUI_INSTALL` (a process property, then the environment variable, as `MOQUI_CONF`) when it is set, else
/// `install` in the runtime directory, where `./moq archive` leaves it out. Absolute.
#[must_use]
pub fn install_root(runtime_dir: &std::path::Path) -> std::path::PathBuf {
    let selected = moqui_lib::env::get_property("MOQUI_INSTALL")
        .map(std::ffi::OsString::from)
        .or_else(|| std::env::var_os("MOQUI_INSTALL"))
        .filter(|dir| !dir.is_empty());
    match selected {
        Some(dir) => std::path::absolute(&dir).unwrap_or_else(|_| dir.into()),
        None => std::fs::canonicalize(runtime_dir)
            .or_else(|_| std::path::absolute(runtime_dir))
            .unwrap_or_else(|_| runtime_dir.to_path_buf())
            .join("install"),
    }
}

/// Without embedded Postgres there is no cluster to keep to this process.
#[cfg(not(feature = "embedded-postgres"))]
#[derive(Debug)]
pub struct OfflineLock;

/// Without embedded Postgres there is no cluster to keep to this process.
///
/// # Errors
///
/// Always: this build has no embedded Postgres.
#[cfg(not(feature = "embedded-postgres"))]
pub fn lock_offline(_dir: &std::path::Path) -> Result<OfflineLock, moqui_lib::error::Error> {
    Err(moqui_lib::error::Error::new("embedded postgres is not in this build"))
}

/// Without embedded Postgres there is no install: the path is passed along and never used.
#[cfg(not(feature = "embedded-postgres"))]
#[must_use]
pub fn shared_install_dir(runtime_dir: &std::path::Path, _cluster_dir: &std::path::Path) -> std::path::PathBuf {
    install_dir(runtime_dir)
}

#[cfg(not(feature = "embedded-postgres"))]
pub fn save_db(
    _runtime_dir: &std::path::Path,
    _dir: &std::path::Path,
    _dump: &std::path::Path,
) -> Result<(), moqui_lib::error::Error> {
    Err(moqui_lib::error::Error::new("embedded postgres is not in this build"))
}

#[cfg(not(feature = "embedded-postgres"))]
pub fn load_save(
    _runtime_dir: &std::path::Path,
    _dir: &std::path::Path,
    _dump: &std::path::Path,
) -> Result<(), moqui_lib::error::Error> {
    Err(moqui_lib::error::Error::new("embedded postgres is not in this build"))
}

#[cfg(not(feature = "embedded-postgres"))]
pub fn save_db_to(
    _runtime_dir: &std::path::Path,
    _dir: &std::path::Path,
    _dump: &std::path::Path,
    _recipient: Option<&str>,
) -> Result<(), moqui_lib::error::Error> {
    Err(moqui_lib::error::Error::new("embedded postgres is not in this build"))
}

#[cfg(not(feature = "embedded-postgres"))]
pub fn load_save_with(
    _runtime_dir: &std::path::Path,
    _dir: &std::path::Path,
    _dump: &std::path::Path,
    _identity: Option<&str>,
) -> Result<(), moqui_lib::error::Error> {
    Err(moqui_lib::error::Error::new("embedded postgres is not in this build"))
}
