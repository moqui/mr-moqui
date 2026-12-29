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

//! The entity database a conf names. The `transactional` datasource is the embedded cluster unless its
//! `database-conf-name` names `postgres`, `mysql` or `mysql8`; then it is that server at its `host`, and no postmaster starts for it (`plans/archive/EmbeddedPostgres.md`).

use std::path::Path;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::driver::DbDriver;
use moqui_core::entity::datasource::{datasource_conf, DatasourceConf, DatasourceKind};
use moqui_lib::error::Error;

use super::embedded::{ClusterPasswords, APP_PASSWORD_FILE, REPLICATION_PASSWORD_FILE};

/// Postgres keeps three connection slots for superusers, which no pool gets: every pool of the embedded cluster is its
/// application role's.
pub const SUPERUSER_SLOTS: u32 = 3;
/// Room beside a full pool for what else signs in as the application's role: a backup's `pg_dump`, and `moqui save-db`
/// of a cluster whose server is running.
pub const TOOL_SLOTS: u32 = 3;
/// The cluster `LISTEN` connection, which is outside the pool.
pub const LISTEN_SLOTS: u32 = 1;
#[cfg(feature = "postgres")]
const POSTGRES_PORT: u16 = 5432;
#[cfg(feature = "mysql")]
const MYSQL_PORT: u16 = 3306;

/// The open entity database. Drop the facade before this, and this before nothing else: the
/// driver goes first, then the embedded cluster when there is one.
pub struct EntityDb {
    pub conf: DatasourceConf,
    pub driver: Arc<dyn DbDriver>,
    /// The same server as a Postgres driver, for a connection outside the pool (the cluster `LISTEN`).
    #[cfg(feature = "postgres")]
    pub postgres: Option<super::postgres::PostgresDriver>,
    #[cfg(feature = "embedded-postgres")]
    cluster: Option<super::embedded::EmbeddedCluster>,
}

impl EntityDb {
    /// True for embedded and external Postgres, whose `search` schema can hold documents.
    #[must_use]
    pub fn is_postgres(&self) -> bool {
        self.conf.kind != DatasourceKind::Mysql
    }

    /// True when this process serves the database from the embedded cluster.
    #[must_use]
    pub fn is_embedded(&self) -> bool {
        self.conf.kind == DatasourceKind::Embedded
    }

    /// `pg_dump` / `pg_basebackup` coordinates when this process runs the postmaster.
    #[cfg(feature = "embedded-postgres")]
    #[must_use]
    pub fn tool_target(&self) -> Option<super::embedded::ToolTarget> {
        self.cluster.as_ref().map(|cluster| cluster.tool_connect("moqui"))
    }

    /// The `pg_dump` coordinates of the other databases of the embedded cluster (the content group's), each with
    /// the database's name as its archive prefix, with `moqui_` in front when it does not start so (backup archive
    /// names). Empty when this process does not run the postmaster.
    #[cfg(feature = "embedded-postgres")]
    #[must_use]
    pub fn other_tool_targets(&self) -> Vec<super::embedded::ToolTarget> {
        let Some(cluster) = self.cluster.as_ref() else {
            return Vec::new();
        };
        match cluster.other_databases() {
            Ok(databases) => databases
                .iter()
                .map(|database| {
                    let prefix = if database.starts_with("moqui_") {
                        database.clone()
                    } else {
                        format!("moqui_{database}")
                    };
                    cluster.tool_connect_database(&prefix, database)
                })
                .collect(),
            Err(err) => {
                tracing::error!(error = %err, "Could not list the databases of the embedded cluster");
                Vec::new()
            }
        }
    }

    /// A driver for the database `database` of the embedded cluster, created when it is missing: the database of
    /// another entity group (`content`). `None` when the entity database is not the embedded cluster.
    ///
    /// # Errors
    ///
    /// Returns an error when the database cannot be created.
    pub fn embedded_database_driver(&self, database: &str) -> Result<Option<Arc<dyn DbDriver>>, Error> {
        #[cfg(feature = "embedded-postgres")]
        if let Some(cluster) = self.cluster.as_ref() {
            return Ok(Some(Arc::new(cluster.database_driver(database)?)));
        }
        let _ = database;
        Ok(None)
    }

    /// [`create_pg_stat_statements`] for the datasource `conf`, whose `driver` reaches the database `database` of the
    /// embedded cluster, or a server of its own.
    pub(crate) fn create_pg_stat_statements(&self, conf: &DatasourceConf, database: &str, driver: &dyn DbDriver) {
        #[cfg(feature = "embedded-postgres")]
        if let Some(cluster) = self.cluster.as_ref().filter(|_| conf.kind == DatasourceKind::Embedded) {
            create_pg_stat_statements(conf, driver, Some(&|| cluster.create_pg_stat_statements(database)));
            return;
        }
        let _ = database;
        create_pg_stat_statements(conf, driver, None);
    }
}

impl Drop for EntityDb {
    fn drop(&mut self) {
        // The driver's clients go before the postmaster stops.
        self.driver = Arc::new(Closed);
        #[cfg(feature = "embedded-postgres")]
        self.cluster.take();
    }
}

struct Closed;

impl DbDriver for Closed {
    fn connect(&self) -> Result<Box<dyn moqui_core::driver::DbConnection>, moqui_lib::error::Error> {
        Err(Error::new("the entity database is closed"))
    }
}

/// The `transactional` datasource of `factory`'s merged conf.
///
/// # Errors
///
/// Returns an error when the conf does not parse or the datasource cannot be read.
pub fn transactional_conf(factory: &ExecutionContextFactory) -> Result<DatasourceConf, Error> {
    // the passwords from seal.json where the conf leaves them empty (plans/archive/Sealed-Secrets.md S4)
    let conf = moqui_core::seal::secrets::conf_with_secrets(factory)?;
    let mut transactional = datasource_conf(&conf, "transactional")?;
    if transactional.kind == DatasourceKind::Embedded {
        // the cluster is one postmaster: its settings are the transactional datasource's; another embedded
        // datasource's that differ are logged and left out
        for node in moqui_core::entity::datasource::datasource_nodes(&conf) {
            let group = moqui_core::entity::datasource::datasource_attribute(&node, "group-name");
            if group.is_empty() || group == "transactional" {
                continue;
            }
            if let Ok(other) = datasource_conf(&conf, &group) {
                if other.kind == DatasourceKind::Embedded
                    && other.embedded_settings.any()
                    && other.embedded_settings != transactional.embedded_settings
                {
                    static WARNED: std::sync::Once = std::sync::Once::new();
                    WARNED.call_once(|| {
                        tracing::warn!(
                            "Datasource {group} sets embedded cluster settings that differ from the transactional \
                             datasource's; the cluster uses the transactional ones"
                        );
                    });
                }
            }
        }
    }
    if transactional.kind == DatasourceKind::Embedded && !transactional.preload_pg_stat_statements {
        // the other embedded datasources are databases of the same cluster, whose postmaster loads the library
        transactional.preload_pg_stat_statements = moqui_core::entity::datasource::datasource_nodes(&conf)
            .iter()
            .map(|node| moqui_core::entity::datasource::datasource_attribute(node, "group-name"))
            .filter(|group| !group.is_empty() && group != "transactional")
            .filter_map(|group| datasource_conf(&conf, &group).ok())
            .any(|other| other.kind == DatasourceKind::Embedded && other.pg_stat_statements);
    }
    Ok(transactional)
}

/// After a datasource with `pg-stat-statements` on opens on Postgres: the `pg_stat_statements` extension in its
/// database (plans/archive/Tools-Database.md §7.2), made by `embedded` on the embedded cluster, where it is the superuser's to
/// make, else as the datasource's own role. `shared_preload_libraries` is checked first, and a warning says when the
/// server does not load it. Neither stops the start: a role that may not create the extension, or a server without it,
/// gets a warning. On MySQL the setting is ignored, with a debug line (statement digests are in `performance_schema`).
pub(crate) fn create_pg_stat_statements(
    conf: &DatasourceConf,
    driver: &dyn DbDriver,
    embedded: Option<&dyn Fn() -> Result<(), Error>>,
) {
    if !conf.pg_stat_statements {
        return;
    }
    let group = &conf.group;
    if conf.kind == DatasourceKind::Mysql {
        tracing::debug!("Datasource {group} is MySQL: pg-stat-statements does not apply, statement digests are in performance_schema");
        return;
    }
    let mut conn = match driver.connect() {
        Ok(conn) => conn,
        Err(err) => {
            tracing::warn!(error = %err, "Could not connect to set up pg_stat_statements for datasource {group}");
            return;
        }
    };
    {
        let loaded = conn
            .query("SELECT current_setting('shared_preload_libraries') AS libraries", &[])
            .map(|rows| {
                rows.first()
                    .and_then(|row| row.get("libraries"))
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            });
        match loaded {
            Ok(libraries) if libraries.split(',').any(|library| library.trim() == "pg_stat_statements") => {}
            Ok(_) if conf.kind == DatasourceKind::Embedded => tracing::warn!(
                "Datasource {group} has pg-stat-statements on, but the embedded cluster runs without pg_stat_statements (a postmaster started before the setting): it is loaded at the cluster's next start"
            ),
            Ok(_) => tracing::warn!(
                "Datasource {group} has pg-stat-statements on, but the server does not preload pg_stat_statements: add it to shared_preload_libraries and restart the server"
            ),
            Err(err) => tracing::warn!(error = %err, "Could not read shared_preload_libraries for datasource {group}"),
        }
    }
    let made = match embedded {
        Some(make) => make(),
        None => conn
            .execute("CREATE EXTENSION IF NOT EXISTS pg_stat_statements", &[])
            .map(|_| ()),
    };
    match made {
        Ok(()) => tracing::info!("pg_stat_statements is installed for datasource {group}"),
        Err(err) => tracing::warn!(
            error = %err,
            "Could not create the pg_stat_statements extension for datasource {group}; statement stats in the database are not available"
        ),
    }
}

/// Warn when the role a conf gives for an external Postgres (`what`: a datasource, the search store) is a superuser: a
/// statement someone slips into a query then reads the database server's files and runs programs there (ASVS 13.2.2).
/// The start goes on: the server and its roles are the deployer's (docs/Run-Deploy.md, The database's role). Answers
/// whether the role was one.
pub fn warn_superuser(what: &str, driver: &dyn DbDriver) -> bool {
    let asked = driver.connect().and_then(|mut conn| {
        conn.query_once(
            "SELECT current_setting('is_superuser') AS superuser, current_user::text AS name",
            &[],
        )
    });
    let rows = match asked {
        Ok(rows) => rows,
        // the pool that opens next says why
        Err(err) => {
            tracing::debug!(error = %err, "Could not ask what the role of {what} is");
            return false;
        }
    };
    let text = |name: &str| {
        rows.first()
            .and_then(|row| row.get(name))
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };
    let superuser = text("superuser") == "on";
    if superuser {
        tracing::warn!(
            "{what} signs in to its Postgres server as {}, a superuser: give it a role that only owns its database \
             (docs/Run-Deploy.md, The database's role)",
            text("name")
        );
    }
    superuser
}

/// The driver for a datasource of a server this process does not start (Postgres or MySQL), for an entity group
/// beside `transactional`. `None` for the embedded cluster, whose database the caller opens on the cluster
/// ([`EntityDb::embedded_database_driver`]).
///
/// # Errors
///
/// Returns an error when the driver for the kind is not in this build or cannot be made.
pub fn server_driver(conf: &DatasourceConf) -> Result<Option<Arc<dyn DbDriver>>, Error> {
    match conf.kind {
        DatasourceKind::Embedded => Ok(None),
        DatasourceKind::Mysql => mysql_driver(conf).map(Some),
        DatasourceKind::Postgres => {
            let driver = postgres_dyn_driver(conf)?;
            warn_superuser(&format!("Datasource {}", conf.group), &*driver);
            Ok(Some(driver))
        }
    }
}

#[cfg(feature = "postgres")]
fn postgres_dyn_driver(conf: &DatasourceConf) -> Result<Arc<dyn DbDriver>, Error> {
    Ok(Arc::new(postgres_driver(conf)?))
}

#[cfg(not(feature = "postgres"))]
fn postgres_dyn_driver(_conf: &DatasourceConf) -> Result<Arc<dyn DbDriver>, Error> {
    Err(Error::new("the postgres driver is not in this build"))
}

/// The passwords of the embedded cluster's roles (plans/archive/Sealed-Secrets.md §3.1, S4). The superuser's is the
/// transactional datasource's: the one the conf, the environment or `seal.json` gives; else that of a `pgpass` file a
/// boot with no seal left beside the cluster's data, which `seal.json` then keeps; else one made into `seal.json`. The
/// other roles' are bootstrap secrets of their own, made there. A boot with no seal (a tool or test on a production
/// runtime before `moqui operator init`) leaves each to the cluster's own files, as a tool's cluster has them, logged as
/// an error. None for a datasource of another kind.
///
/// # Errors
///
/// The server is sealed, or `seal.json` cannot be written.
pub fn embedded_passwords(
    factory: &ExecutionContextFactory,
    conf: &DatasourceConf,
    cluster_dir: &Path,
) -> Result<ClusterPasswords, Error> {
    use moqui_core::seal::secrets;
    if conf.kind != DatasourceKind::Embedded {
        return Ok(ClusterPasswords::default());
    }
    let given = Some(conf.password.clone()).filter(|password| !password.is_empty());
    sealed_cluster_passwords(
        factory.seal_keeper().as_deref(),
        cluster_dir,
        given,
        &ClusterSecrets {
            superuser: secrets::DATASOURCE_PASSWORD,
            app: secrets::EMBEDDED_APP_PASSWORD,
            replication: secrets::EMBEDDED_REPLICATION_PASSWORD,
        },
    )
}

/// The names of the bootstrap secrets that are the passwords of one embedded cluster's roles.
pub struct ClusterSecrets {
    pub superuser: &'static str,
    pub app: &'static str,
    pub replication: &'static str,
}

/// An embedded cluster's passwords, the bootstrap secrets `names` of `keeper`'s seal, the superuser's the one `given`
/// when there is one: each made there when it has none, or taken from the file an earlier boot with no seal left in
/// `cluster_dir`, which the cluster's start removes once it opened. None with no seal, or a boot that keeps none
/// (logged): the cluster keeps its own files then.
///
/// # Errors
///
/// The server is sealed, or `seal.json` cannot be written.
pub fn sealed_cluster_passwords(
    keeper: Option<&moqui_core::seal::Keeper>,
    cluster_dir: &Path,
    given: Option<String>,
    names: &ClusterSecrets,
) -> Result<ClusterPasswords, Error> {
    use moqui_core::seal::secrets;
    let unsealed = |superuser: Option<String>| ClusterPasswords {
        superuser,
        ..ClusterPasswords::default()
    };
    let Some(keeper) = keeper else {
        return Ok(unsealed(given));
    };
    let legacy = cluster_dir.join("pgpass");
    if keeper.is_ephemeral() {
        tracing::error!(
            "This boot has no seal (a production instance before `moqui operator init`): the embedded cluster's \
             passwords stay in {} and the files beside it until the server's seal takes them",
            legacy.display()
        );
        return Ok(unsealed(given));
    }
    let superuser = match (given, left_password(&legacy)) {
        (Some(given), _) => given,
        (None, Some(left)) => {
            let kept = secrets::bootstrap_or_make(keeper, names.superuser, || Ok(left.clone().into()))?;
            if kept.as_str() != left {
                // the seal holds another cluster's password: this cluster's file stays, and serves this start
                tracing::error!(
                    "{} holds another password than seal.json's {name}: the file is kept and used; put the right one \
                     with `moqui operator secret put {name}` and remove the file (plans/archive/Sealed-Secrets.md S4)",
                    legacy.display(),
                    name = names.superuser
                );
            }
            left
        }
        (None, None) => secrets::bootstrap_or_make(keeper, names.superuser, secrets::random_password)?.to_string(),
    };
    // the start gives a role the seal's password, so a file of another one is only out of date
    let role = |name: &str, file: &str| -> Result<Option<String>, Error> {
        let password = secrets::bootstrap_or_make(keeper, name, || match left_password(&cluster_dir.join(file)) {
            Some(left) => Ok(left.into()),
            None => secrets::random_password(),
        })?;
        Ok(Some(password.to_string()))
    };
    Ok(ClusterPasswords {
        superuser: Some(superuser),
        app: role(names.app, APP_PASSWORD_FILE)?,
        replication: role(names.replication, REPLICATION_PASSWORD_FILE)?,
    })
}

/// The password a boot with no seal left in `file`, `None` when there is none.
fn left_password(file: &Path) -> Option<String> {
    std::fs::read_to_string(file)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// Open the database `conf` names. Embedded starts (or adopts) the cluster at `cluster_dir`, on the
/// theseus install at `install_dir`, with the roles' `passwords` ([`embedded_passwords`]) and `max_connections` of
/// `pool_max` plus [`LISTEN_SLOTS`], [`TOOL_SLOTS`] and [`SUPERUSER_SLOTS`].
///
/// # Errors
///
/// Returns an error when the cluster does not start, or the driver for the kind is not in this
/// build or cannot be made.
pub fn open(
    conf: DatasourceConf,
    cluster_dir: &Path,
    passwords: ClusterPasswords,
    install_dir: &Path,
    pool_max: u32,
) -> Result<EntityDb, Error> {
    match conf.kind {
        DatasourceKind::Embedded => open_embedded(conf, cluster_dir, passwords, install_dir, pool_max),
        DatasourceKind::Postgres => open_postgres(conf),
        DatasourceKind::Mysql => {
            let driver = mysql_driver(&conf)?;
            create_pg_stat_statements(&conf, &*driver, None);
            Ok(EntityDb {
                conf,
                driver,
                #[cfg(feature = "postgres")]
                postgres: None,
                #[cfg(feature = "embedded-postgres")]
                cluster: None,
            })
        }
    }
}

#[cfg(feature = "embedded-postgres")]
fn open_embedded(
    conf: DatasourceConf,
    cluster_dir: &Path,
    passwords: ClusterPasswords,
    install_dir: &Path,
    pool_max: u32,
) -> Result<EntityDb, Error> {
    use super::embedded::{ClusterRole, EmbeddedCluster, StartOptions};

    let options = StartOptions {
        max_connections: pool_max + LISTEN_SLOTS + TOOL_SLOTS + SUPERUSER_SLOTS,
        role: ClusterRole::Entity,
        install_dir: Some(install_dir.to_path_buf()),
        pg_stat_statements: conf.preload_pg_stat_statements,
        settings: conf.embedded_settings.clone(),
        passwords,
        command: false,
    };
    let (cluster, driver) = EmbeddedCluster::start_with(cluster_dir, &options)?;
    let db = EntityDb {
        conf,
        driver: Arc::new(driver.clone()),
        postgres: Some(driver),
        cluster: Some(cluster),
    };
    db.create_pg_stat_statements(&db.conf, super::embedded::DATABASE, &*db.driver);
    Ok(db)
}

#[cfg(not(feature = "embedded-postgres"))]
fn open_embedded(
    _conf: DatasourceConf,
    _cluster_dir: &Path,
    _passwords: ClusterPasswords,
    _install_dir: &Path,
    _pool_max: u32,
) -> Result<EntityDb, Error> {
    Err(Error::new(
        "embedded postgres is not in this build; set the transactional datasource's database-conf-name to postgres or mysql",
    ))
}

#[cfg(feature = "postgres")]
fn open_postgres(conf: DatasourceConf) -> Result<EntityDb, Error> {
    let driver = postgres_driver(&conf)?;
    warn_superuser(&format!("Datasource {}", conf.group), &driver);
    create_pg_stat_statements(&conf, &driver, None);
    Ok(EntityDb {
        conf,
        driver: Arc::new(driver.clone()),
        postgres: Some(driver),
        #[cfg(feature = "embedded-postgres")]
        cluster: None,
    })
}

#[cfg(not(feature = "postgres"))]
fn open_postgres(_conf: DatasourceConf) -> Result<EntityDb, Error> {
    Err(Error::new("the postgres driver is not in this build"))
}

#[cfg(feature = "postgres")]
pub(crate) fn postgres_driver(conf: &DatasourceConf) -> Result<super::postgres::PostgresDriver, Error> {
    let password = (!conf.password.is_empty()).then_some(conf.password.as_str());
    let driver = postgres_server_driver(
        &conf.user,
        password,
        &conf.database,
        &conf.host,
        conf.port.unwrap_or(POSTGRES_PORT),
        conf.tls
            .then(|| {
                super::pg_tls::TlsOptions::new(conf.tls_verify, &conf.tls_root_cert)
                    .client(&conf.tls_client_cert, &conf.tls_client_key)
            })
            .as_ref(),
    )?;
    // Java puts the datasource's `schema-name` in front of each table name. Here the session's search path names
    // it first, with `public` after it for the extensions there.
    Ok(match session_options(conf)? {
        Some(options) => driver.options(options),
        None => driver,
    })
}

/// The startup `options` of a connection to a Postgres server the conf names: the `search_path` of the `schema-name`,
/// and the datasource's isolation level as the session's default, as Java's pool sets it on each connection. A space
/// in a value is escaped, as the server splits the options at spaces.
#[cfg(feature = "postgres")]
fn session_options(conf: &DatasourceConf) -> Result<Option<String>, Error> {
    let mut options = Vec::new();
    if let Some(path) = search_path(&conf.schema)? {
        options.push(format!("-c search_path={path}"));
    }
    if let Some(level) = conf.isolation_level {
        let level = level.sql().to_ascii_lowercase().replace(' ', "\\ ");
        options.push(format!("-c default_transaction_isolation={level}"));
    }
    Ok((!options.is_empty()).then(|| options.join(" ")))
}

/// The `search_path` for a `schema-name`: none when it is empty. Only a plain identifier is taken.
#[cfg(feature = "postgres")]
fn search_path(schema: &str) -> Result<Option<String>, Error> {
    let schema = schema.trim();
    if schema.is_empty() {
        return Ok(None);
    }
    if !schema.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
        return Err(Error::new(format!(
            "datasource schema-name {schema} is not a plain identifier"
        )));
    }
    Ok(Some(if schema.eq_ignore_ascii_case("public") {
        "public".to_string()
    } else {
        format!("{schema},public")
    }))
}

/// A driver for a Postgres server this process did not start: the entity datasource, a search
/// `postgres` url, and its read replica. As in libpq, a host that is an absolute path is the
/// server's Unix socket directory. Otherwise TCP, with TLS as `tls` says, or none.
///
/// # Errors
///
/// Returns an error when the root certificate file cannot be read or the TLS configuration cannot be built.
#[cfg(feature = "postgres")]
pub fn postgres_server_driver(
    user: &str,
    password: Option<&str>,
    database: &str,
    host: &str,
    port: u16,
    tls: Option<&super::pg_tls::TlsOptions>,
) -> Result<super::postgres::PostgresDriver, Error> {
    use super::postgres::PostgresDriver;

    #[cfg(unix)]
    let socket = host.starts_with('/');
    #[cfg(not(unix))]
    let socket = false;
    let driver = if socket {
        #[cfg(unix)]
        {
            PostgresDriver::unix_socket(user, database, host).port(port)
        }
        #[cfg(not(unix))]
        {
            unreachable!("a socket host is unix only")
        }
    } else if let Some(tls) = tls {
        PostgresDriver::external_with(user, database, host, port, tls)?
    } else {
        PostgresDriver::tcp_no_tls(user, database, host, port)
    };
    Ok(match password {
        Some(password) => driver.password(password),
        None => driver,
    })
}

#[cfg(feature = "mysql")]
fn mysql_driver(conf: &DatasourceConf) -> Result<Arc<dyn DbDriver>, Error> {
    if !conf.tls_client_cert.is_empty() {
        return Err(Error::new(format!(
            "datasource {} has an sslcert, which only a Postgres server is shown: take it out",
            conf.group
        )));
    }
    let driver = super::mysql::MysqlDriver::new(
        &conf.host,
        conf.port.unwrap_or(MYSQL_PORT),
        &conf.user,
        &conf.password,
        &conf.database,
        conf.tls,
    )
    // the datasource's sslmode and sslrootcert, as a Postgres datasource takes them: a private authority, verify-ca
    // or require, not only the public roots in full (SEC-DAT-97)
    .tls_options(conf.tls_verify, &conf.tls_root_cert)
    .isolation(
        conf.isolation_level
            .map(moqui_core::entity::datasource::IsolationLevel::sql),
    );
    Ok(Arc::new(match conf.read_timeout {
        Some(timeout) => driver.read_timeout(timeout),
        None => driver,
    }))
}

#[cfg(not(feature = "mysql"))]
fn mysql_driver(_conf: &DatasourceConf) -> Result<Arc<dyn DbDriver>, Error> {
    Err(Error::new("the mysql driver is not in this build"))
}

#[cfg(all(test, feature = "postgres"))]
#[path = "entity_db_tests.rs"]
mod tests;
