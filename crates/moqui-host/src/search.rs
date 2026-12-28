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

//! Where the search store lives, and the backend the factory gets.
//!
//! The Postgres backend uses, in order: the `postgres` url from `search-facade`; the entity
//! Postgres (its `search` schema), when the entity datasource is Postgres; or a dedicated embedded
//! cluster under `runtime/db/search` when the entity datasource is not Postgres. The OpenSearch
//! backend talks to the conf `cluster` over HTTP. When that cluster is local and not running, and
//! `runtime/opensearch` holds an install (or the binary has OpenSearch built in, `embed-opensearch`), the store starts
//! it, as `MoquiStart` does, and stops it when dropped. The built-in one is unpacked into the install directory
//! (`crate::embedded_programs`) and keeps its config, data and logs in `runtime/opensearch`.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_core::search::conf::{Backend, SearchConf};
use moqui_core::search::postgres::PostgresBackend;
use moqui_core::search::SearchFacade;
use moqui_core::transaction::{PoolConfig, TransactionManager};
use moqui_lib::error::Error;

/// Keeps a dedicated search postmaster, or a local OpenSearch this process started, alive. Drop it
/// after the factory.
#[derive(Default)]
pub struct SearchStore {
    #[cfg(feature = "embedded-postgres")]
    cluster: Option<crate::db::embedded::EmbeddedCluster>,
    opensearch: Option<OpenSearchProcess>,
}

impl SearchStore {
    /// True when this store started the OpenSearch in `runtime/opensearch`.
    pub fn started_opensearch(&self) -> bool {
        self.opensearch.is_some()
    }

    /// `pg_dump` / `pg_basebackup` coordinates when this store runs its own postmaster.
    #[cfg(feature = "embedded-postgres")]
    #[must_use]
    pub fn tool_target(&self) -> Option<crate::db::embedded::ToolTarget> {
        self.cluster.as_ref().map(|cluster| cluster.tool_connect("search"))
    }

    /// True when this store started its own embedded postmaster.
    pub fn has_own_cluster(&self) -> bool {
        #[cfg(feature = "embedded-postgres")]
        {
            self.cluster.is_some()
        }
        #[cfg(not(feature = "embedded-postgres"))]
        {
            false
        }
    }
}

fn search_pool() -> PoolConfig {
    PoolConfig {
        min: 0,
        max: 8,
        reserve: 1,
        acquire_timeout: std::time::Duration::from_secs(30),
        ..Default::default()
    }
}

/// Build the configured backend and install the facade on `factory`.
///
/// `entity_is_postgres` says whether the entity datasource is Postgres, so its `search` schema can
/// hold the documents.
///
/// # Errors
///
/// Returns an error when the conf is bad, the store cannot be reached, or the backend is not in
/// this build.
pub fn attach_search(
    factory: &ExecutionContextFactory,
    entity: &EntityFacade,
    entity_is_postgres: bool,
) -> Result<SearchStore, Error> {
    let attached = attach_backend(factory, entity, entity_is_postgres);
    moqui_core::startup::integration(
        factory,
        "Search",
        match &attached {
            Ok((store, backend)) => moqui_core::startup::State::on(if store.started_opensearch() {
                format!("{backend}, started from runtime/opensearch")
            } else {
                (*backend).to_string()
            }),
            Err(err) => moqui_core::startup::State::failed(err.message()),
        },
    );
    attached.map(|(store, _)| store)
}

/// [`attach_search`], with the backend's name for the startup report.
fn attach_backend(
    factory: &ExecutionContextFactory,
    entity: &EntityFacade,
    entity_is_postgres: bool,
) -> Result<(SearchStore, &'static str), Error> {
    let conf = SearchConf::from_conf_text(&factory.conf_text())?;
    match conf.backend {
        Backend::OpenSearch => attach_opensearch(factory, entity, &conf).map(|store| (store, "OpenSearch")),
        Backend::Postgres => {
            let mut store = SearchStore::default();
            let tx = if let Some(url) = &conf.postgres.url {
                external_tx(url, conf.postgres.user.as_deref(), conf.postgres.password.as_deref())?
            } else if entity_is_postgres {
                entity.transactions_for("moqui.entity.document.DataDocument")?
            } else {
                embedded_tx(factory.runtime_dir(), &mut store)?
            };
            let mut backend = PostgresBackend::open(tx, conf.postgres.schema.as_deref())?;
            if conf.postgres.text_config.is_some() || conf.postgres.unaccent {
                backend = backend.with_analysis(conf.postgres.text_config.as_deref(), conf.postgres.unaccent)?;
            }
            if let Some(read_url) = &conf.postgres.read_url {
                backend = backend.with_read_replica(read_tx(read_url, &conf.postgres)?);
            }
            backend = backend.with_semantic(&conf.semantic)?;
            if conf.postgres.partition_telemetry {
                backend = backend.with_partitions(conf.postgres.partition_days_ahead.unwrap_or(3));
            }
            let facade = SearchFacade::new(Arc::new(backend), entity.clone());
            if conf.semantic.enabled {
                facade.set_embedder(embedder_of(factory, &conf.semantic));
                facade.set_semantic(conf.semantic.settings());
            }
            moqui_core::search::install(factory, facade);
            Ok((store, "Postgres"))
        }
    }
}

/// The embedder the search conf names, for the search store's vectors.
fn embedder_of(
    factory: &ExecutionContextFactory,
    semantic: &moqui_core::search::semantic::SemanticConf,
) -> Option<moqui_core::search::semantic::SharedEmbedder> {
    let name = semantic.embedder.as_deref()?;
    build_embedder(
        factory,
        "search-facade semantic",
        name,
        semantic.dimensions,
        semantic.shorten,
    ).filter(|embedder| {
        if semantic.allow_remote || embedder.is_local() {
            return true;
        }
        tracing::error!("Search embedder {name} is remote. Set search-facade/semantic@allow-remote to true to permit remote processing. Search remains lexical.");
        false
    })
}

/// Give each `embedding-profile` of the `entity-facade` that a `type="vector"` field uses its embedder, so the fill
/// job and a `nearest` find by text can embed (docs/data/Vector-Search.md). A profile with no `embedder` attribute
/// takes the search facade's. A profile whose embedder cannot be made, has another length, or is not local while the
/// profile does not allow a remote one, is logged and left with none: its fields then store and compare vectors the
/// application gives, and their text is not embedded. Call it after [`attach_search`].
pub fn attach_vector_embedders(factory: &ExecutionContextFactory, entity: &EntityFacade) {
    let used: std::collections::BTreeSet<String> = entity.with_model(|model| {
        model
            .entities()
            .iter()
            .flat_map(|definition| definition.vectors.iter().map(|vector| vector.profile.clone()))
            .collect()
    });
    for profile in entity.embedding_profiles() {
        if !used.contains(&profile.name) {
            continue;
        }
        let whose = format!("entity-facade embedding-profile {}", profile.name);
        let embedder = match profile.embedder.as_deref() {
            Some(name) => build_embedder(factory, &whose, name, profile.dimensions, profile.shorten),
            None => moqui_core::search::installed(factory).and_then(|search| search.installed_embedder()),
        };
        let Some(embedder) = embedder else {
            tracing::warn!(
                "{whose} has no embedder (none is named and the search-facade has none, or the one named could not be \
                 made): its vector fields are not filled from text"
            );
            continue;
        };
        if let Err(err) = entity.install_vector_embedder(&profile.name, embedder) {
            tracing::error!("{whose}: {}; its vector fields are not filled from text", err.message());
        }
    }
}

/// The embedder `name` says, making vectors of `dimensions`: `hash` (the offline stand-in, of any size), or `llm` /
/// `llm:<modelId>` (a model of the `llm-facade`, in a build with the llm feature). With `shorten`, the model is asked
/// for its own full vectors, and each is cut to the first `dimensions` values and scaled to unit length again (for
/// models trained so the front of a vector stands alone, Qwen3-Embedding among them); the embedder's name then ends
/// in `@<dimensions>`, so the cut vectors are never compared with the full ones. `whose` names the conf for the log.
pub fn build_embedder(
    factory: &ExecutionContextFactory,
    whose: &str,
    name: &str,
    dimensions: usize,
    shorten: bool,
) -> Option<moqui_core::search::semantic::SharedEmbedder> {
    use moqui_core::search::semantic::HashEmbedder;
    #[cfg(feature = "llm")]
    use moqui_core::search::semantic::{SharedEmbedder, Shortened};
    if name == "hash" {
        return Some(Arc::new(HashEmbedder::new(dimensions)));
    }
    #[cfg(feature = "llm")]
    if let Some(with) = moqui_llm::embed::EmbedWith::parse(name) {
        let asked = (!shorten).then_some(dimensions);
        let Some(embedder) = moqui_llm::embed::LlmEmbedder::for_factory(factory, with, asked) else {
            tracing::error!("{whose} embedder {name}: the llm-facade is off, so no embedder is installed");
            return None;
        };
        let embedder: SharedEmbedder = Arc::new(embedder);
        return Some(if shorten {
            Arc::new(Shortened::new(embedder, dimensions))
        } else {
            embedder
        });
    }
    #[cfg(not(feature = "llm"))]
    let _ = (factory, shorten);
    tracing::error!(
        "{whose} embedder {name} is not hash, llm or llm:<modelId> (in a build with the llm feature); no embedder is \
         installed"
    );
    None
}

/// The TLS of a search url: none for `sslmode=disable`, else what its `sslmode`, `sslrootcert`, `sslcert` and `sslkey`
/// say.
#[cfg(feature = "postgres")]
fn url_tls(url: &moqui_core::search::conf::PostgresUrl) -> Option<crate::db::pg_tls::TlsOptions> {
    url.tls.then(|| {
        crate::db::pg_tls::TlsOptions::new(url.tls_verify, &url.tls_root_cert)
            .client(&url.tls_client_cert, &url.tls_client_key)
    })
}

#[cfg(feature = "postgres")]
fn external_tx(url: &str, user: Option<&str>, password: Option<&str>) -> Result<TransactionManager, Error> {
    let url = moqui_core::search::conf::parse_postgres_url(url)?;
    let driver = crate::db::entity_db::postgres_server_driver(
        user.unwrap_or("postgres"),
        password,
        &url.database,
        &url.host,
        url.port,
        url_tls(&url).as_ref(),
    )?;
    crate::db::entity_db::warn_superuser("The search store", &driver);
    TransactionManager::new(Arc::new(driver), search_pool())
}

/// The pool for a `read-url` replica: its own connections, read-only sessions, and a statement
/// timeout so a long search is cancelled instead of holding back replay. No reserve: it takes no
/// writes.
#[cfg(feature = "postgres")]
fn read_tx(url: &str, conf: &moqui_core::search::conf::PostgresConf) -> Result<TransactionManager, Error> {
    let parsed = moqui_core::search::conf::parse_postgres_url(url)?;
    let timeout_ms = conf.read_statement_timeout.unwrap_or(30).saturating_mul(1000);
    let driver = crate::db::entity_db::postgres_server_driver(
        conf.user.as_deref().unwrap_or("postgres"),
        conf.password.as_deref(),
        &parsed.database,
        &parsed.host,
        parsed.port,
        url_tls(&parsed).as_ref(),
    )?
    .options(format!(
        "-c default_transaction_read_only=on -c statement_timeout={timeout_ms}"
    ));
    crate::db::entity_db::warn_superuser("The search store's replica", &driver);
    let pool = PoolConfig {
        reserve: 0,
        idle_timeout: Some(Duration::from_secs(60)),
        ..search_pool()
    };
    TransactionManager::new(Arc::new(driver), pool)
}

#[cfg(not(feature = "postgres"))]
fn read_tx(_url: &str, _conf: &moqui_core::search::conf::PostgresConf) -> Result<TransactionManager, Error> {
    Err(Error::new("the postgres driver is not in this build"))
}

#[cfg(not(feature = "postgres"))]
fn external_tx(_url: &str, _user: Option<&str>, _password: Option<&str>) -> Result<TransactionManager, Error> {
    Err(Error::new("the postgres driver is not in this build"))
}

#[cfg(feature = "embedded-postgres")]
fn embedded_tx(runtime_dir: &Path, store: &mut SearchStore) -> Result<TransactionManager, Error> {
    use crate::db::embedded::{shared_install_dir, ClusterRole, EmbeddedCluster, StartOptions};

    let dir = runtime_dir.join("db/search");
    // its roles' passwords in seal.json, as the entity cluster's (plans/archive/Sealed-Secrets.md S4)
    let passwords = crate::db::entity_db::sealed_cluster_passwords(
        moqui_core::seal::keeper_of(runtime_dir).as_deref(),
        &dir,
        None,
        &crate::db::entity_db::ClusterSecrets {
            superuser: moqui_core::seal::secrets::SEARCH_CLUSTER_PASSWORD,
            app: moqui_core::seal::secrets::SEARCH_CLUSTER_APP_PASSWORD,
            replication: moqui_core::seal::secrets::SEARCH_CLUSTER_REPLICATION_PASSWORD,
        },
    )?;
    let options = StartOptions {
        max_connections: search_pool().max + crate::db::entity_db::TOOL_SLOTS + crate::db::entity_db::SUPERUSER_SLOTS,
        role: ClusterRole::Entity,
        install_dir: Some(shared_install_dir(runtime_dir, &dir)),
        pg_stat_statements: false,
        settings: moqui_core::entity::datasource::EmbeddedSettings::default(),
        passwords,
        command: false,
    };
    let (cluster, driver) = EmbeddedCluster::start_with(&dir, &options)?;
    store.cluster = Some(cluster);
    TransactionManager::new(Arc::new(driver), search_pool())
}

#[cfg(not(feature = "embedded-postgres"))]
fn embedded_tx(_runtime_dir: &Path, _store: &mut SearchStore) -> Result<TransactionManager, Error> {
    Err(Error::new(
        "embedded postgres is not in this build; configure a search-facade postgres url or the opensearch backend",
    ))
}

fn attach_opensearch(
    factory: &ExecutionContextFactory,
    entity: &EntityFacade,
    conf: &SearchConf,
) -> Result<SearchStore, Error> {
    let cluster = conf
        .cluster
        .as_ref()
        .ok_or_else(|| Error::new("search-facade backend opensearch needs a cluster url"))?;
    let backend = moqui_core::search::opensearch::OpenSearchBackend::new(cluster);
    let mut store = SearchStore::default();
    if !backend.reachable() {
        let home = factory.runtime_dir().join("opensearch");
        let built_in = crate::embedded_programs::Program::OpenSearch.archive().is_some();
        if run_local_opensearch(factory, &home, built_in, &cluster.url) {
            let program = opensearch_program(factory.runtime_dir(), &home)?;
            store.opensearch = Some(OpenSearchProcess::start(&program, &home)?);
            wait_for(factory, &backend, &home)?;
        }
    }
    let facade = SearchFacade::new(Arc::new(backend), entity.clone());
    // The backend stores no vectors; the embedder ranks texts a caller holds (rankTexts).
    if conf.semantic.enabled {
        facade.set_embedder(embedder_of(factory, &conf.semantic));
        facade.set_semantic(conf.semantic.settings());
    }
    moqui_core::search::install(factory, facade);
    Ok(store)
}

/// The OpenSearch install to run for the runtime `runtime_dir` whose OpenSearch directory is `home`: `home` itself when it
/// has one (`./moq opensearch-download`), else the one built into the binary, unpacked, with `home/config` seeded from
/// its `config` the first time.
fn opensearch_program(runtime_dir: &Path, home: &Path) -> Result<PathBuf, Error> {
    if home.join("bin").is_dir() {
        return Ok(home.to_path_buf());
    }
    let program = crate::embedded_programs::unpack(crate::embedded_programs::Program::OpenSearch, runtime_dir)?
        .ok_or_else(|| Error::new(format!("{} has no OpenSearch install", home.display())))?;
    let config = home.join("config");
    if !config.exists() {
        crate::embedded_programs::copy_dir(&program.join("config"), &config)?;
        tracing::info!(
            "Seeded {} from the embedded OpenSearch; edit it there",
            config.display()
        );
    }
    Ok(program)
}

/// An OpenSearch child process. Dropping it stops the process.
struct OpenSearchProcess {
    child: Child,
}

impl OpenSearchProcess {
    /// `bin/opensearch` of the install in `program` in the foreground, in that directory, as
    /// `MoquiStart.checkStartElasticSearch` does. The install's bundled JDK is used. When the directory belongs to an
    /// `opensearch` user that `su` can switch to, it runs as that user. Output goes to `logs/moqui-start.log` in `home`,
    /// the runtime's OpenSearch directory; when the install is elsewhere (built in), its config, data and logs are in
    /// `home` too (`OPENSEARCH_PATH_CONF`, `path.data`, `path.logs`).
    fn start(program: &Path, home: &Path) -> Result<Self, Error> {
        let dir = program;
        let logs = home.join("logs");
        std::fs::create_dir_all(&logs)
            .map_err(|err| Error::new(format!("could not make {}", logs.display())).with_source(err))?;
        let log_path = logs.join("moqui-start.log");
        let log = std::fs::File::create(&log_path)
            .map_err(|err| Error::new(format!("could not write {}", log_path.display())).with_source(err))?;
        let err_log = log
            .try_clone()
            .map_err(|err| Error::new("could not share the OpenSearch log file").with_source(err))?;
        let paths = if program == home {
            Vec::new()
        } else {
            vec![
                format!("-Epath.data={}", home.join("data").display()),
                format!("-Epath.logs={}", logs.display()),
            ]
        };
        let mut command = opensearch_command(dir, &paths);
        // only the named environment and OpenSearch's and Java's own, never the server's secrets
        // (plans/archive/Security-Review-Low.md SEC-OUT-09)
        moqui_lib::env::limit_child_env(&mut command, &["JAVA_HOME", "OPENSEARCH_*", "DISABLE_*"]);
        if program != home {
            command.env("OPENSEARCH_PATH_CONF", home.join("config"));
        }
        // systemd readiness is this process's to report, not the child's.
        command
            .current_dir(dir)
            .env_remove("NOTIFY_SOCKET")
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(err_log));
        // Its own process group, so a stop reaches the JVM and its helpers and not only `su` or the script.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let child = command
            .spawn()
            .map_err(|err| Error::new(format!("could not start OpenSearch in {}", dir.display())).with_source(err))?;
        tracing::info!(
            "Started OpenSearch from {} (pid {}), output in {}",
            dir.display(),
            child.id(),
            log_path.display()
        );
        Ok(Self { child })
    }
}

impl Drop for OpenSearchProcess {
    fn drop(&mut self) {
        stop_child(&mut self.child);
    }
}

/// Ask the process group to stop (SIGTERM on unix, so OpenSearch closes its shards), wait a little, then kill it.
///
/// `su -c` runs the command in a session of its own, outside the group. `su` passes SIGTERM on to it; the kill reaches
/// it as a child of `su`.
fn stop_child(child: &mut Child) {
    #[cfg(unix)]
    {
        if let Ok(pid) = i32::try_from(child.id()) {
            let _ = signal(&["-TERM", "--", &format!("-{pid}")]);
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            let _ = Command::new("pkill")
                .args(["-KILL", "-P", &pid.to_string()])
                .stderr(Stdio::null())
                .status();
            let _ = signal(&["-KILL", "--", &format!("-{pid}")]);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
fn signal(args: &[&str]) -> std::io::Result<std::process::ExitStatus> {
    Command::new("kill").args(args).stderr(Stdio::null()).status()
}

/// Start the install in `dir` when: the `search-facade` `cluster` `run` is not false, `dir/bin`
/// exists or the binary has OpenSearch `built_in`, there is no `dir/pid` (a node started with `-p pid` is managed
/// outside this process, as Java leaves it), and the cluster url is this host.
fn run_local_opensearch(factory: &ExecutionContextFactory, dir: &Path, built_in: bool, url: &str) -> bool {
    let run = factory.conf_setting("search-facade/cluster", "run");
    if run.trim().eq_ignore_ascii_case("false") {
        return false;
    }
    if !(dir.join("bin").is_dir() || built_in) || dir.join("pid").exists() {
        return false;
    }
    local_host(url)
}

/// True when the host of `url` is this machine's loopback: `127.0.0.1`, `localhost` or `[::1]`.
fn local_host(url: &str) -> bool {
    let authority = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = match authority.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or(""),
        None => authority.split(['/', ':']).next().unwrap_or(""),
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// `bin/opensearch` of the install in `dir`, with `args`, as the `opensearch` user when [`switchable_owner`].
fn opensearch_command(dir: &Path, args: &[String]) -> Command {
    if cfg!(windows) {
        let mut command = Command::new("cmd.exe");
        command.args(["/c", "bin\\opensearch.bat"]).args(args);
        return command;
    }
    if let Some(user) = switchable_owner(dir) {
        let mut line = "./bin/opensearch".to_string();
        for arg in args {
            line.push_str(" '");
            line.push_str(&arg.replace('\'', "'\\''"));
            line.push('\'');
        }
        let mut command = Command::new("su");
        command.args(["-c", &line, &user]);
        return command;
    }
    let mut command = Command::new("./bin/opensearch");
    command.args(args);
    command
}

/// `opensearch`, when that user owns `dir`, this process runs as someone else, and `su` to it works
/// without a password (as root).
#[cfg(unix)]
fn switchable_owner(dir: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;

    let owner = std::fs::metadata(dir).ok()?.uid();
    let output = Command::new("id").args(["-u", "opensearch"]).output().ok()?;
    let id: u32 = String::from_utf8_lossy(&output.stdout).trim().parse().ok()?;
    let own = Command::new("id").arg("-u").output().ok()?;
    let me: u32 = String::from_utf8_lossy(&own.stdout).trim().parse().ok()?;
    if id != owner || id == me {
        return None;
    }
    let su = Command::new("/bin/su")
        .args(["-c", "/bin/true", "opensearch"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    su.success().then(|| "opensearch".to_string())
}

#[cfg(not(unix))]
fn switchable_owner(_dir: &Path) -> Option<String> {
    None
}

/// Wait for the started node to answer, up to the `search-facade` `cluster` `start-wait` seconds (default 120).
fn wait_for(
    factory: &ExecutionContextFactory,
    backend: &moqui_core::search::opensearch::OpenSearchBackend,
    dir: &Path,
) -> Result<(), Error> {
    let seconds = factory.conf_number("search-facade/cluster", "start-wait", 120u64);
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        if backend.reachable() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let log: PathBuf = dir.join("logs").join("moqui-start.log");
    Err(Error::new(format!(
        "OpenSearch in {} did not answer within {seconds}s; see {}",
        dir.display(),
        log.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_hosts_are_local() {
        assert!(local_host("http://127.0.0.1:9200"));
        assert!(local_host("http://localhost:9200/"));
        assert!(local_host("http://[::1]:9200"));
        assert!(local_host("https://[::1]"));
        assert!(!local_host("http://search.example:9200"));
        assert!(!local_host("http://[2001:db8::1]:9200"));
    }

    #[cfg(all(target_os = "linux", feature = "embedded-postgres"))]
    #[test]
    fn a_stop_reaches_the_whole_process_group() {
        let dir = std::env::temp_dir().join(format!("moqui-stop-group-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("grandchild");
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(format!("sleep 300 & echo $! > {}; wait", pid_file.display()))
            .stdin(Stdio::null());
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let grandchild = loop {
            if let Some(pid) = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok())
            {
                break pid;
            }
            assert!(Instant::now() < deadline, "the shell did not start its child");
            std::thread::sleep(Duration::from_millis(20));
        };
        stop_child(&mut child);
        let deadline = Instant::now() + Duration::from_secs(10);
        while crate::db::embedded::process_live(grandchild) {
            assert!(
                Instant::now() < deadline,
                "the child of the stopped process was left running"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
