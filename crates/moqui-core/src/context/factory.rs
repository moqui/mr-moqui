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

//! Execution context factory. One factory is shared. One context is thread-local.

use std::cell::{RefCell, RefMut};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

use arc_swap::ArcSwap;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;

use moqui_lib::env;
use moqui_lib::node::MNode;
use moqui_lib::sync::{lock, read, write};

use super::anonymous::AnonymousAccess;
use super::artifact::{ArtifactStack, Authz, AuthzGuard, AuthzScope, Tarpit};

thread_local! {
    /// The entered contexts, innermost last, one entry per live guard. Each entry is a handle that
    /// shares the context's state, so a leaked guard keeps that state alive and never dangles.
    static ENTERED: RefCell<Vec<ExecutionContext>> = const { RefCell::new(Vec::new()) };
}
use super::cache::CacheFacade;
use super::component::{self, ComponentInfo};
use super::conf;
use super::confcache::ConfCache;
use super::message::MessageFacade;
use super::resource::ResourceFacade;
use super::Error;
use crate::entity::EntityFacade;
use crate::user::{AuthInfo, RegisteredAuthz, StackAuthz};

/// The `response-header` entries of the shipped `MoquiDefaultConf.xml` webapp, `(type, name, value, add)`, for a conf
/// whose webapp declares none (a test conf, or one that leaves the defaults out).
const DEFAULT_RESPONSE_HEADERS: &[(&str, &str, &str, bool)] = &[
    (
        "web-resource-inline",
        "Cache-Control",
        "max-age=86400, must-revalidate, public",
        false,
    ),
    (
        "screen-resource-binary",
        "Cache-Control",
        "max-age=86400, must-revalidate, public",
        false,
    ),
    (
        "screen-resource-text",
        "Cache-Control",
        "max-age=86400, must-revalidate, public",
        false,
    ),
    (
        "screen-resource-template",
        "Cache-Control",
        "no-cache, no-store, must-revalidate, private",
        false,
    ),
    (
        "screen-server-static",
        "Cache-Control",
        "max-age=86400, must-revalidate, public",
        false,
    ),
    (
        "screen-secure",
        "Strict-Transport-Security",
        "max-age=31536000; includeSubDomains",
        false,
    ),
    (
        "screen-render",
        "Cache-Control",
        "no-cache, no-store, must-revalidate, private",
        false,
    ),
    (
        "screen-render",
        "Content-Security-Policy",
        "frame-ancestors 'none'; form-action 'self'; object-src 'none'; base-uri 'none'; \
         script-src 'self' 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval'; worker-src 'self' blob:",
        false,
    ),
    ("screen-render", "X-Frame-Options", "sameorigin", true),
    ("screen-render", "X-XSS-Protection", "1; mode=block", false),
    ("screen-render", "X-Content-Type-Options", "nosniff", true),
    (
        "screen-render",
        "Cross-Origin-Opener-Policy",
        "same-origin-allow-popups",
        false,
    ),
    ("screen-signed-in", "Cross-Origin-Resource-Policy", "same-site", false),
    ("cors-actual", "Vary", "Origin", false),
    ("cors-actual", "Access-Control-Allow-Credentials", "true", false),
    (
        "cors-actual",
        "Access-Control-Expose-Headers",
        "Access-Control-Allow-Origin,Access-Control-Allow-Credentials,X-CSRF-Token,moquiSessionToken",
        true,
    ),
    ("cors-preflight", "Vary", "Origin", false),
    ("cors-preflight", "Access-Control-Allow-Credentials", "true", false),
    (
        "cors-preflight",
        "Access-Control-Allow-Headers",
        "Accept,Accept-Encoding,Content-Type,Content-Encoding,Origin,X-Requested-With,Access-Control-Request-Method,\
         Access-Control-Request-Headers,api_key,login_key,X-HTTP-Method-Override,moquiSessionToken,SessionToken,\
         X-CSRF-Token,Authorization,A2A-Version,MCP-Protocol-Version,Mcp-Method,Mcp-Name",
        true,
    ),
    (
        "cors-preflight",
        "Access-Control-Allow-Methods",
        "GET,PUT,POST,PATCH,DELETE,OPTIONS",
        true,
    ),
    ("cors-preflight", "Access-Control-Max-Age", "3600", false),
];

/// Tarpit hit times and how long to keep them, by key, swept of idle keys as the map grows.
struct TarpitHits {
    by_key: std::collections::HashMap<String, (Vec<i64>, i64)>,
    /// The size at which the next record sweeps, so a sweep costs O(1) per record over time.
    sweep_at: usize,
}

impl TarpitHits {
    const MIN_SWEEP_AT: usize = 1024;
}

impl Default for TarpitHits {
    fn default() -> Self {
        Self {
            by_key: std::collections::HashMap::new(),
            sweep_at: Self::MIN_SWEEP_AT,
        }
    }
}

pub struct ExecutionContextFactory {
    runtime_dir: PathBuf,
    framework_dir: PathBuf,
    /// The framework component's directory, kept apart from the list so a borrow of it outlives a swap of the list.
    framework_component_dir: PathBuf,
    /// The components in load order; a hot deploy swaps in a longer list (plans/archive/Component-Deploy.md).
    components: ArcSwap<Vec<ComponentInfo>>,
    resource: ResourceFacade,
    cache: CacheFacade,
    /// The merged conf; a conf reload swaps it whole (plans/archive/Component-Deploy.md, Phase 1).
    conf: ArcSwap<ConfState>,
    /// Whether the merge took each component's `test/MoquiConf.xml`, so a re-merge takes them too.
    test_confs: bool,
    /// State built from the conf by [`Self::conf_derived`], with the conf generation it was built from.
    derived: std::sync::Mutex<std::collections::HashMap<std::any::TypeId, DerivedState>>,
    /// Hit times per `userId@type:name`, for tarpit counting.
    tarpit_hits: std::sync::Mutex<TarpitHits>,
    /// Live overrides of conf settings by `path@name` (plans/archive/Monitor-Settings.md), read by [`Self::conf_setting`].
    conf_overlay: RwLock<std::collections::HashMap<String, String>>,
    /// The overlay has an entry, so [`Self::conf_setting`] looks there.
    conf_overlaid: AtomicBool,
    extensions:
        std::sync::Mutex<std::collections::HashMap<std::any::TypeId, std::sync::Arc<dyn std::any::Any + Send + Sync>>>,
    /// Entity facade for `dbresource://`. Empty until the host calls [`Self::set_entity`].
    entity: Arc<RwLock<Option<EntityFacade>>>,
    /// This factory's pool guard. Drops with the factory. Idle has no workers.
    pools: crate::service::ServicePools,
    /// Idle until [`Self::start_request_pool`]. Drop joins the threads.
    requests: crate::service::RequestPool,
    executor: Executor,
    pub(crate) sessions: std::sync::Mutex<crate::user::session::SessionTable>,
    /// True after this factory's cluster heartbeat thread is started.
    pub(crate) cluster_heartbeat: AtomicBool,
    /// True once [`Self::shutdown`] began: work that would reach the database later (the shell counts sender) stops.
    shutting_down: AtomicBool,
    /// Threads outside the pools that reach the database; [`Self::shutdown`] waits for them.
    background: super::background::BackgroundThreads,
    /// When the factory booted, in epoch milliseconds, for the status of the tools dashboard.
    started_millis: i64,
    native: crate::native::NativeRegistry,
    pub(crate) native_tools: crate::native::ToolSet,
    /// The seal of this runtime (plans/archive/Sealed-Secrets.md S4): where its secrets are kept. Unset for a test's factory.
    seal_keeper: std::sync::OnceLock<Arc<crate::seal::Keeper>>,
    /// A test's factory, which has no seal: the secrets run-time code keeps (`conf_env::keep_in_env`, a persisted
    /// `set_conf_value`) go to `.env` and a process property, as before S4. False on every booted factory.
    secrets_in_env: bool,
}

impl Drop for ExecutionContextFactory {
    fn drop(&mut self) {
        self.native_tools.shutdown();
    }
}

/// How async service calls, `callFuture()`, and scheduled jobs run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Executor {
    /// The service worker pool and the scheduler, on threads. The server.
    Threads,
    /// No threads. Async work runs on the calling thread at a drain point with no transaction in
    /// place, `callFuture()` runs at once, and the scheduler does not run. The browser build
    /// (`plans/archive/Wasm.md`). See [`ExecutionContextFactory::run_pending`].
    Inline,
}

impl Default for Executor {
    /// `Threads`. Test builds read `MOQUI_EXECUTOR=inline`, so the suite can run once inline.
    fn default() -> Self {
        #[cfg(test)]
        if std::env::var("MOQUI_EXECUTOR").is_ok_and(|value| value.eq_ignore_ascii_case("inline")) {
            return Self::Inline;
        }
        Self::Threads
    }
}

/// Options for [`ExecutionContextFactory::boot_with_options`].
#[derive(Clone, Default)]
pub struct BootOptions {
    pub executor: Executor,
    /// Runs once the default properties and `runtime/.env` are applied, before any facade is built, with the merged conf.
    /// An error stops the boot. The server checks its listen ports here.
    pub before_init: Option<BeforeInit>,
    /// A `moqui test` run: each component's `test/MoquiConf.xml` merges after its `MoquiConf.xml`.
    pub test_confs: bool,
    /// Start no ServiceJob by its schedule: the specs of a `moqui test` run share one database, and a job due while they
    /// run would change their rows. Queued calls, the outbox and a job run by name still run. Apart from `test_confs`,
    /// which a server that `moqui test --serve` starts has too: its schedules run.
    pub hold_schedules: bool,
    /// The directory of the framework component's artifacts (entity, service, screen, data) when it is not the
    /// framework directory: a Java Moqui checkout's `framework`, which has no conf of its own, read by the artifact tools
    /// on a model-only boot (`moqui refs`, `moqui check`, `moqui lsp`). The conf, XSDs and templates stay the framework
    /// directory's; its entities and services are not loaded, the component's are in their place.
    pub framework_component: Option<PathBuf>,
    /// A boot that only reads a project's artifacts, inside a running process (a dev server answering about a Moqui
    /// checkout that is not its runtime) or for a command that reads files (`moqui check`): the process is left as it
    /// is, and the project's conf chooses nothing that runs. No `runtime/.env` or default property is applied, the
    /// conf's default locale and time zone do not become the process's, no seal is opened or made and no secret, no
    /// `http(s)` location is fetched, the work runs inline (no worker threads, no scheduler), no tool factory or
    /// resource provider of the conf is started, no extension's after-boot hook or session hook runs, a `service-type`
    /// whose runner is not linked is logged and left out, a service of a Rust function that is not there is read as the
    /// others are, and the factory is not the last booted one that locations fall back to
    /// ([`ExecutionContextFactory::resolve_locations`]).
    pub artifacts_only: bool,
    /// The seal's gate (plans/archive/Sealed-Secrets.md §3.3), run right after the conf is merged, before the generated secrets,
    /// the database and every listener: a server passes the host's, which opens the operator socket and waits there
    /// while sealed. None opens the seal unattended ([`crate::seal::open_unattended`]): a purpose other than
    /// `production` makes or opens the `dev` seal, and an automatic method unseals. Not run for `artifacts_only`.
    pub unseal: Option<crate::seal::UnsealHook>,
}

/// The hook in [`BootOptions::before_init`].
pub type BeforeInit = Arc<dyn Fn(&MNode) -> Result<(), Error> + Send + Sync>;

impl std::fmt::Debug for BootOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BootOptions")
            .field("executor", &self.executor)
            .field("before_init", &self.before_init.as_ref().map(|_| ".."))
            .field("test_confs", &self.test_confs)
            .field("hold_schedules", &self.hold_schedules)
            .field("framework_component", &self.framework_component)
            .field("artifacts_only", &self.artifacts_only)
            .field("unseal", &self.unseal.as_ref().map(|_| ".."))
            .finish()
    }
}

/// The framework component beside `tools` and `webroot`, when `MOQUI_FRAMEWORK` is not set.
#[must_use]
pub fn default_framework_dir(runtime_dir: &Path) -> PathBuf {
    super::layout::framework_dir(runtime_dir)
}

impl ExecutionContextFactory {
    pub fn boot(runtime_dir: impl AsRef<Path>) -> Result<Arc<Self>, Error> {
        let runtime_dir = canonicalize_dir(runtime_dir.as_ref())?;
        let framework_dir = canonicalize_dir(&default_framework_dir(&runtime_dir))?;
        if !moqui_lib::vfs::is_file(framework_dir.join("component.xml")) {
            return Err(Error::new(format!(
                "framework directory {} has no component.xml",
                framework_dir.display()
            )));
        }
        Self::boot_with_framework(runtime_dir, framework_dir)
    }

    pub fn boot_with_framework(
        runtime_dir: impl AsRef<Path>,
        framework_dir: impl AsRef<Path>,
    ) -> Result<Arc<Self>, Error> {
        Self::boot_with_options(runtime_dir, framework_dir, BootOptions::default())
    }

    /// [`Self::boot_with_framework`] with an executor choice. The browser build passes
    /// [`Executor::Inline`], which starts no thread (`plans/archive/Wasm.md`).
    pub fn boot_with_options(
        runtime_dir: impl AsRef<Path>,
        framework_dir: impl AsRef<Path>,
        options: BootOptions,
    ) -> Result<Arc<Self>, Error> {
        assert_shareable::<Self>();
        let boot_started = std::time::Instant::now();
        let runtime_dir = canonicalize_dir(runtime_dir.as_ref())?;
        let framework_dir = canonicalize_dir(framework_dir.as_ref())?;
        tracing::info!(
            "Initializing Moqui Framework version {}\n - runtime directory: {}\n - framework directory: {}",
            env!("CARGO_PKG_VERSION"),
            runtime_dir.display(),
            framework_dir.display()
        );
        if !moqui_lib::vfs::is_file(framework_dir.join("component.xml")) {
            return Err(Error::new(format!(
                "framework directory {} has no component.xml",
                framework_dir.display()
            )));
        }
        // runtime/.env before the first merge, so its conf names (plans/archive/Conf-Paths.md §3) are in every merge, component
        // discovery's too; MOQUI_CONF was chosen without it. Another project's never becomes this process's table: its
        // conf merge reads the file by itself.
        let env_path = runtime_dir.join(".env");
        ensure_env_readable(&env_path)?;
        if env_path.is_file() && !options.artifacts_only {
            env::load_dotenv_file(&env_path)?;
        }
        let phase = std::time::Instant::now();
        let (conf_node, overrides) = conf::load_merged_conf_with(&framework_dir, &runtime_dir)?;
        tracing::info!("Merged configuration in {}ms", phase.elapsed().as_millis());
        let phase = std::time::Instant::now();
        let framework_component = options
            .framework_component
            .as_deref()
            .map(canonicalize_dir)
            .transpose()?;
        let discovered_purpose = component::effective_instance_purpose(&conf_node);
        let components = component::discover(
            &runtime_dir,
            framework_component.as_deref().unwrap_or(&framework_dir),
            &conf_node,
        )?;
        tracing::info!(
            "Discovered {} components in {}ms",
            components.len(),
            phase.elapsed().as_millis()
        );
        let component_dirs: Vec<_> = components.iter().map(|info| info.location.clone()).collect();
        let (conf_node, overrides) =
            conf::merge_component_confs_with(&framework_dir, &runtime_dir, &component_dirs, options.test_confs)?
                .unwrap_or((conf_node, overrides));
        super::conf_env::log_overrides(&overrides);
        super::conf_env::refuse_retired(&conf_node)?;
        let artifacts_only = options.artifacts_only;
        // a port set to turn a listener on whose switch is still off, kept for its Off row (plans/archive/Runtime-Config.md
        // §8.2; remove after one release); a factory for the artifacts alone starts no listener
        // the files merged, for the listeners' upgrade check and the seal's report of where a setting came from
        let conf_files = if artifacts_only {
            Ok(Vec::new())
        } else {
            let named: Vec<(String, PathBuf)> = components
                .iter()
                .map(|info| (info.name.clone(), info.location.clone()))
                .collect();
            conf::conf_files_of(&framework_dir, &runtime_dir, &named, options.test_confs)
        };
        let upgrade_warnings = match &conf_files {
            Ok(files) if !artifacts_only => crate::listeners::upgrade_warnings(
                &conf_node,
                &overrides,
                files,
                runtime_dir.parent().unwrap_or(&runtime_dir),
            ),
            Ok(_) => Vec::new(),
            Err(err) => {
                tracing::error!("The listeners' upgrade check did not run: {err}");
                Vec::new()
            }
        };
        let conf_files = conf_files.unwrap_or_default();
        let gate = crate::seal::GateRequest {
            runtime_dir: &runtime_dir,
            conf: &conf_node,
            overrides: &overrides,
            conf_files: &conf_files,
        };
        // the boot's own hook, else at a terminal the gate that asks there, else unattended
        let terminal = crate::seal::terminal::gate();
        let opener = match (&options.unseal, &terminal) {
            (Some(_), _) => crate::seal::report::Opener::Hook,
            (None, Some(_)) => crate::seal::report::Opener::Terminal,
            (None, None) => crate::seal::report::Opener::Unattended,
        };
        if !artifacts_only {
            let opened = match (&options.unseal, &terminal) {
                (Some(hook), _) => hook(&gate),
                (None, Some(terminal)) => terminal(&gate),
                (None, None) => crate::seal::open_unattended(&gate),
            };
            // a stop at the seal says why in the log, with every file it read (plans/archive/Sealed-Secrets.md §3.3)
            if let Err(err) = opened {
                tracing::error!("{}", crate::seal::report::report(&gate, opener, &err.to_string()));
                return Err(err);
            }
        }
        let native = crate::native::NativeRegistry::discover(&components, &conf_node, artifacts_only)?;
        let keeper = (!artifacts_only)
            .then(|| crate::seal::keeper_of(&runtime_dir))
            .flatten();
        if !artifacts_only {
            // the secrets go to seal.json and SecretValue, never runtime/.env (plans/archive/Sealed-Secrets.md S4)
            if let Err(err) = crate::seal::secrets::prepare_boot(&conf_node, &overrides, keeper.as_deref()) {
                tracing::error!("{}", crate::seal::report::report(&gate, opener, &err.to_string()));
                return Err(err);
            }
            let cookie_key = super::conf_env::conf_attribute(&conf_node, crate::user::session::COOKIE_KEY);
            // an .env value the seal's rule ignored (secrets::prepare_boot) is back at CHANGEME, for the store
            let dotenv_ignored = keeper
                .as_deref()
                .is_some_and(crate::seal::Keeper::refuses_dotenv_secrets);
            let overridden = overrides.iter().any(|item| {
                item.applied()
                    && !(dotenv_ignored && item.source == super::conf_env::Source::DotEnv)
                    && item.selector.as_deref().is_some_and(|selector| {
                        crate::seal::secrets::canonical(selector) == crate::user::session::COOKIE_KEY
                    })
            });
            // at CHANGEME in the conf files the store makes it; only one an override set is checked here
            if overridden || !cookie_key.ends_with("CHANGEME") {
                check_session_cookie_key(&cookie_key)?;
            }
            log_instance_purpose(&conf_node, &overrides, &discovered_purpose);
            // the unsafe settings a production start refuses (plans/archive/Sealed-Secrets.md §3.8)
            super::start_refusals::check(&conf_node, &overrides, dotenv_ignored)?;
        }
        if let Some(before_init) = &options.before_init {
            before_init(&conf_node)?;
        }
        if !artifacts_only {
            crate::l10n::init_server_locale(&super::conf_env::conf_attribute(&conf_node, super::conf_env::LOCALE));
            crate::l10n::init_server_time_zone(&super::conf_env::conf_attribute(
                &conf_node,
                super::conf_env::TIME_ZONE,
            ));
        }
        let entity = Arc::new(RwLock::new(None));
        let resource = ResourceFacade::new(runtime_dir.clone(), component_roots(&components), Arc::clone(&entity))
            .with_artifacts_only(artifacts_only);
        tracing::info!("Resource Facade initialized");
        let cache = CacheFacade::from_conf(&conf_node)?;
        tracing::info!("Cache Facade initialized");
        let conf_text = conf_node.write_string();
        let (flush_mode, max_sessions) = crate::user::session::settings_from_conf(&conf_node)?;
        let executor = if artifacts_only {
            Executor::Inline
        } else {
            options.executor
        };
        let pools = match executor {
            Executor::Threads => crate::service::start_pools(&conf_text)?,
            Executor::Inline => crate::service::ServicePools::inline(),
        };
        if options.hold_schedules {
            pools.hold_schedules();
        }
        if !artifacts_only {
            super::locate::remember(&framework_dir, &components);
        }
        tracing::info!(
            runtime = %runtime_dir.display(),
            framework = %framework_dir.display(),
            "Execution Context Factory initialized in {:.3} seconds",
            boot_started.elapsed().as_secs_f64()
        );
        let framework_component_dir = framework_component_dir(&framework_dir, &components);
        let factory = Arc::new(Self {
            runtime_dir,
            framework_dir,
            framework_component_dir,
            components: ArcSwap::from_pointee(components),
            resource,
            cache,
            conf: ArcSwap::from_pointee(ConfState::new(conf_text, 0)),
            test_confs: options.test_confs,
            derived: std::sync::Mutex::default(),
            tarpit_hits: std::sync::Mutex::default(),
            conf_overlay: RwLock::default(),
            conf_overlaid: AtomicBool::new(false),
            extensions: std::sync::Mutex::new(std::collections::HashMap::new()),
            entity,
            pools,
            requests: crate::service::RequestPool::idle(),
            executor,
            sessions: std::sync::Mutex::new(crate::user::session::SessionTable::new(flush_mode, max_sessions)),
            cluster_heartbeat: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            background: super::background::BackgroundThreads::default(),
            started_millis: jiff::Timestamp::now().as_millisecond(),
            native,
            native_tools: crate::native::ToolSet::default(),
            seal_keeper: std::sync::OnceLock::new(),
            secrets_in_env: false,
        });
        // what set each overridden value, for the listeners' upgrade warning and their settings' sources
        // (plans/archive/Runtime-Config.md §8.2)
        super::conf_env::keep_boot_overrides(&factory, overrides);
        crate::listeners::keep_upgrade_warnings(&factory, upgrade_warnings);
        if artifacts_only {
            factory.pools.attach(&factory);
            return Ok(factory);
        }
        if let Some(keeper) = keeper {
            let _ = factory.seal_keeper.set(keeper);
        }
        factory.native.configure(&factory, &conf_node)?;
        // on an edge node its delegated services go to the link from the first call (plans/archive/Edge-Node.md §5.2)
        crate::edge::conf::init(&factory);
        for extension in crate::extension::linked() {
            (extension.after_boot)(&factory);
        }
        *write(&RUNNING) = Arc::downgrade(&factory);
        factory.pools.attach(&factory);
        // The host calls cluster::start after the entity facade is installed.
        crate::outbound::install_conf();
        install_session_flush(&factory);
        crate::user::session::install_session_end(&factory);
        crate::watch::cluster::install(&factory);
        crate::live_settings::install(&factory);
        Ok(factory)
    }

    /// Start the request workers from `tools.@request-pool-max` and `tools.@request-queue`.
    ///
    /// # Errors
    ///
    /// Returns an error when a worker thread does not start.
    ///
    /// With [`Executor::Inline`] this does nothing: the pool stays idle and the host runs each
    /// request on the calling thread.
    pub fn start_request_pool(&self) -> Result<(), Error> {
        if self.executor == Executor::Inline {
            return Ok(());
        }
        self.requests.start_from_conf(&self.conf_text())
    }

    /// The executor this factory booted with.
    pub fn executor(&self) -> Executor {
        self.executor
    }

    /// Run queued async work now, on this thread. Only [`Executor::Inline`] queues work; the
    /// threaded executor returns 0. The browser host calls this after each top-level request.
    /// Leaving the outermost execution context on a thread drains too, except on a framework thread
    /// ([`super::framework_thread`]).
    ///
    /// Runs nothing while a transaction is in place on this thread. Each item gets a fresh context
    /// and acts as the user who queued it. Returns how many ran.
    pub fn run_pending(&self) -> usize {
        self.pools.run_pending()
    }

    /// Java's `waitWorkerPoolEmpty(retryLimit)`: wait up to `retry_limit` times 100 ms for the async service work to
    /// finish. Queued inline work runs here. Returns whether the pool is empty.
    pub fn wait_worker_pool_empty(&self, retry_limit: u32) -> bool {
        self.pools.wait_empty(retry_limit)
    }

    /// Write dirty `moqui.server.HttpSession` rows. The host calls this on shutdown so an
    /// `eventual` session is on disk before the entity facade drops.
    ///
    /// # Errors
    ///
    /// Returns an error when a session row cannot be written.
    pub fn flush_sessions(&self) -> Result<(), Error> {
        crate::user::session::flush_dirty(self)
    }

    /// The factory request pool. Idle until [`Self::start_request_pool`].
    pub fn request_pool(&self) -> &crate::service::RequestPool {
        &self.requests
    }

    /// This factory's service worker pool and scheduler.
    pub fn service_pools(&self) -> &crate::service::ServicePools {
        &self.pools
    }

    pub fn new_context(self: &Arc<Self>) -> ExecutionContext {
        self.context_for_spec(false)
    }

    /// Only the server test runner creates a fixture context, one per JS spec. A request, a worker,
    /// and another context from this factory have no fixture grant, even during a test run.
    #[doc(hidden)]
    pub fn new_spec_context(self: &Arc<Self>) -> ExecutionContext {
        self.context_for_spec(true)
    }

    fn context_for_spec(self: &Arc<Self>, server_spec: bool) -> ExecutionContext {
        ExecutionContext {
            state: Rc::new(ContextState {
                factory: Arc::clone(self),
                messages: RefCell::new(MessageFacade::new()),
                artifacts: RefCell::new(ArtifactStack::new()),
                session: RefCell::new(crate::user::Memory::default()),
                user_context: RefCell::new(std::collections::BTreeMap::new()),
                page_suite: RefCell::new(None),
                install_worker: std::cell::Cell::new(false),
                spec_fixture: server_spec.then(RefCell::default),
                agent_origin: RefCell::new(None),
                listener_origin: RefCell::new(None),
                operator: std::cell::Cell::new(None),
                shared_map: RefCell::new(indexmap::IndexMap::default()),
                #[cfg(feature = "telemetry")]
                telemetry: std::cell::OnceCell::new(),
                effective_time: std::cell::Cell::new(None),
                script_authz: Rc::new(RefCell::new(None)),
            }),
        }
    }

    /// When the factory booted, in epoch milliseconds.
    pub fn started_millis(&self) -> i64 {
        self.started_millis
    }

    pub fn runtime_dir(&self) -> &Path {
        &self.runtime_dir
    }

    pub fn framework_dir(&self) -> &Path {
        &self.framework_dir
    }

    /// The framework component's directory, where its entities, services and screens are: the framework directory, or
    /// the one [`BootOptions::framework_component`] named (a Java Moqui checkout's `framework`).
    pub fn framework_component_dir(&self) -> &Path {
        &self.framework_component_dir
    }

    /// The components in load order. The list is the one in place when called; a hot deploy swaps in a new one.
    pub fn components(&self) -> Arc<Vec<ComponentInfo>> {
        self.components.load_full()
    }

    /// Put `components` in place of the components, in load order: a component loaded on a running server
    /// (plans/archive/Component-Deploy.md). Its `component://` root is registered first, so a location a reader of the new list
    /// names resolves. The root of a component the new list leaves out (a load rolled back) is dropped.
    pub fn replace_components(&self, components: Vec<ComponentInfo>) {
        let dropped: Vec<String> = self
            .components()
            .iter()
            .filter(|old| !components.iter().any(|info| info.name == old.name))
            .map(|old| old.name.clone())
            .collect();
        self.resource.unregister_components(&dropped);
        self.resource
            .register_components(components.iter().map(|info| (info.name.clone(), info.location.clone())));
        super::locate::remember(&self.framework_dir, &components);
        self.components.store(Arc::new(components));
    }

    /// Resolve the locations asked with no execution context entered in this factory's components, as those of the last
    /// full boot do ([`super::locate`]): for a command whose process reads this one project, booted
    /// [`BootOptions::artifacts_only`].
    pub fn resolve_locations(&self) {
        super::locate::remember(&self.framework_dir, &self.components());
    }

    /// Whether the conf merge takes each component's `test/MoquiConf.xml` (a `moqui test` run).
    pub fn test_confs(&self) -> bool {
        self.test_confs
    }

    /// Linked implementations; XML still defines services and bindings.
    pub(crate) fn native(&self) -> &crate::native::NativeRegistry {
        &self.native
    }

    /// Initialize configured tools once, after installing the required facades.
    pub fn init_tools(self: &Arc<Self>) -> Result<(), Error> {
        let context = self.new_context();
        let _entered = context.enter();
        retire_legacy_monitoring_jobs(&context);
        if let Some(entity) = self.entity() {
            crate::service::backup::apply_schedule_property(&entity);
        }
        self.native_tools.init(self)
    }

    /// Stop request/service workers before closing tools. The host calls this after its listeners stop.
    pub fn shutdown(&self) {
        self.shutting_down.store(true, std::sync::atomic::Ordering::SeqCst);
        // the framework crates' steps first, such as moqui-mail's IDLE workers: each holds the factory and a connection
        // while it waits
        for extension in crate::extension::linked() {
            (extension.before_shutdown)(self);
        }
        // the chat bridge worker stops its adapters, and releases the factory, before the workers stop
        crate::service::chat_bridge::shutdown(self);
        crate::service::chat_push::shutdown(self);
        crate::service::chat_expiry::shutdown(self);
        self.requests.shutdown();
        self.pools.shutdown();
        // before telemetry stops, so what they log on the way out is kept; before the host stops the database
        self.background.wait(super::background::BACKGROUND_WAIT);
        // the decrypt log's held lines, written while the database is still open
        crate::secret_log::flush();
        crate::telemetry::for_factory(self).shutdown();
        self.shutdown_tools();
    }

    /// Run `work` on a thread named `name` that [`Self::shutdown`] waits for (up to a limit) before it returns, so the
    /// host does not stop the database under it. `work` stops by checking [`Self::is_shutting_down`]. Use it for
    /// background work that reaches the database outside the service pools.
    ///
    /// # Errors
    ///
    /// Returns an error when the thread cannot start, or the shutdown already waited for the threads.
    pub fn spawn_background(&self, name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), Error> {
        self.background.spawn(name, work)
    }

    /// Sleep `duration` on a [`Self::spawn_background`] thread, looking at least every quarter second. The factory, or
    /// None when it is gone or its shutdown began: the thread's loop then ends, and the shutdown does not wait out the
    /// whole interval.
    pub fn sleep_while_running(factory: &std::sync::Weak<Self>, duration: std::time::Duration) -> Option<Arc<Self>> {
        Self::sleep_and_watch(factory, duration, std::time::Duration::MAX).map(|(factory, _)| factory)
    }

    /// [`Self::sleep_while_running`], with the longest time that this process stood still meanwhile: stopped by a signal, or
    /// with its whole machine, which only the clock on the wall shows. It ends at once when that was `long` or more.
    pub(crate) fn sleep_and_watch(
        factory: &std::sync::Weak<Self>,
        duration: std::time::Duration,
        long: std::time::Duration,
    ) -> Option<(Arc<Self>, std::time::Duration)> {
        const STEP: std::time::Duration = std::time::Duration::from_millis(250);
        let until = std::time::Instant::now() + duration;
        let mut stood = std::time::Duration::ZERO;
        loop {
            let (began, on_the_wall) = (std::time::Instant::now(), std::time::SystemTime::now());
            let left = until.saturating_duration_since(began);
            let step = left.min(STEP);
            std::thread::sleep(step);
            // a clock that was set back says nothing
            let passed = began.elapsed().max(on_the_wall.elapsed().unwrap_or_default());
            stood = stood.max(passed.saturating_sub(step));
            let factory = factory.upgrade().filter(|factory| !factory.is_shutting_down())?;
            if left <= STEP || stood >= long {
                return Some((factory, stood));
            }
        }
    }

    /// True once [`Self::shutdown`] began.
    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Stop tools in reverse order. Call only after their callers have stopped.
    pub fn shutdown_tools(&self) {
        self.native_tools.shutdown();
    }

    pub fn get_tool_factory(&self, name: &str) -> Option<Arc<dyn crate::native::ToolFactory>> {
        self.native_tools.get(name)
    }

    pub fn get_tool(
        &self,
        name: &str,
        parameters: &[moqui_lib::object::Value],
    ) -> Result<Arc<dyn crate::native::Tool>, Error> {
        self.get_tool_factory(name)
            .ok_or_else(|| Error::new(format!("no tool factory {name}")))?
            .get_instance(parameters)
    }

    pub fn get_tool_typed<T: crate::native::Tool>(
        &self,
        name: &str,
        parameters: &[moqui_lib::object::Value],
    ) -> Result<Arc<T>, Error> {
        let instance: Arc<dyn std::any::Any + Send + Sync> = self.get_tool(name, parameters)?;
        instance
            .downcast::<T>()
            .map_err(|_| Error::new(format!("tool {name} has a different instance type")))
    }

    /// The tool factory named `name` as its own type, for Rust code that wants more than its instances. None when there
    /// is none or it is another type.
    pub fn get_tool_factory_typed<T: crate::native::ToolFactory>(&self, name: &str) -> Option<Arc<T>> {
        let factory: Arc<dyn std::any::Any + Send + Sync> = self.get_tool_factory(name)?;
        factory.downcast::<T>().ok()
    }

    /// The names of the configured tool factories, in their init order, for the startup report.
    pub fn tool_names(&self) -> Vec<String> {
        self.native_tools.names()
    }

    /// The conf's tool factories that give a TypeScript type for their instance, as (name, type), for `moqui types`:
    /// from the factories linked into this binary, none of them started.
    pub fn tool_type_declarations(&self) -> Vec<(String, &'static str)> {
        MNode::parse_shared("moqui-conf", &self.conf_text())
            .map_err(Error::from)
            .and_then(|conf| self.native.tool_type_declarations(&conf))
            .unwrap_or_else(|err| {
                tracing::error!("The types of the tools were not read from the conf: {err}");
                Vec::new()
            })
    }

    /// Bind a `type="rust"` service location to a closure for this factory, beside the linked catalogue's functions. For
    /// an implementation that keeps state, such as a tool factory's: call it from `ToolFactory::pre_facade_init`.
    /// [`crate::service_location!`] names a function by its Rust path.
    ///
    /// # Errors
    ///
    /// Returns an error when the location is empty, already bound (a built-in or catalogue function included), or when
    /// this factory has already read service definitions, which resolve their location as they are read.
    pub fn register_service(
        &self,
        location: &str,
        run: impl Fn(
                &ExecutionContext,
                &crate::native::ServiceInfo<'_>,
                &crate::native::Parameters,
            ) -> Result<crate::native::Parameters, moqui_lib::error::Error>
            + Send
            + Sync
            + 'static,
    ) -> Result<(), Error> {
        if crate::service::define::definitions_read(self) {
            return Err(Error::new(format!(
                "rust service {location} is registered after the service definitions were read; register it in pre_facade_init"
            )));
        }
        self.native.register_service(location, Arc::new(run))
    }

    pub fn resource(&self) -> &ResourceFacade {
        &self.resource
    }

    pub fn cache(&self) -> &CacheFacade {
        &self.cache
    }

    /// State another facade keeps per factory, made on first use. `init` may use the factory but
    /// not ask for another extension of its own type.
    pub fn extension<T: std::any::Any + Send + Sync>(&self, init: impl FnOnce(&Self) -> T) -> Arc<T> {
        let key = std::any::TypeId::of::<T>();
        let existing = lock(&self.extensions).get(&key).cloned();
        let value: Arc<dyn std::any::Any + Send + Sync> = match existing {
            Some(value) => value,
            None => {
                // Not under the lock, so init can read other extensions.
                let made: Arc<dyn std::any::Any + Send + Sync> = Arc::new(init(self));
                let mut map = lock(&self.extensions);
                Arc::clone(map.entry(key).or_insert(made))
            }
        };
        match value.downcast::<T>() {
            Ok(typed) => typed,
            Err(_) => unreachable!("an extension is stored under its own type id"),
        }
    }

    /// The state of type `T` another facade keeps ([`Self::extension`]), when it was made; it is not made here.
    pub fn extension_if_present<T: std::any::Any + Send + Sync>(&self) -> Option<Arc<T>> {
        let value = lock(&self.extensions).get(&std::any::TypeId::of::<T>()).cloned()?;
        value.downcast::<T>().ok()
    }

    /// True when the `artifact-execution` element for `artifact_type` has `flag="true"`.
    pub fn artifact_flag(&self, artifact_type: &str, flag: &str) -> bool {
        self.conf().artifact_flag(artifact_type, flag)
    }

    /// A non-empty `user-facade` child attribute from the conf.
    pub fn user_facade_attr(&self, child: &str, name: &str) -> Option<String> {
        self.conf().user_facade_attr(child, name)
    }

    /// The `name`s of the `user-facade` `authz` children named `element` (`sealed-permission`, `privileged-group`,
    /// `recent-auth-job`), which components add to the framework's lists.
    pub fn authz_names(&self, element: &str) -> Vec<String> {
        self.conf().authz_names(element)
    }

    /// The values that others may set of the preference `key`, which only its user sets otherwise (`user-facade` `authz`
    /// `own-preference`); none for a preference the conf does not name.
    pub fn own_preference(&self, key: &str) -> Option<Vec<String>> {
        self.conf().own_preference(key)
    }

    /// The root URL of a conf `webapp` for a render with no request: Java's `makeWebappHost` with no
    /// web facade. `https://` and the https host and port when its links are https ([`Self::webapp_link_https`]), else
    /// `http://` and the http ones; an empty host is `localhost`, and the default port is left out. Empty when the
    /// conf has no such webapp.
    pub fn webapp_root_url(&self, webapp_name: &str) -> String {
        self.webapp_root_url_for(webapp_name, None)
    }

    /// [`webapp_root_url`](Self::webapp_root_url) with the scheme asked for: `Some(true)` is https when the webapp's
    /// links are https ([`Self::webapp_link_https`]), else http as Java's `makeWebappHost`; `Some(false)` is http;
    /// `None` follows the links'.
    pub fn webapp_root_url_for(&self, webapp_name: &str, secure: Option<bool>) -> String {
        let conf = self.conf();
        let attr = |name: &str| {
            conf.webapp_attr(webapp_name, name)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        if conf.webapp_attr(webapp_name, "name").is_none() {
            return String::new();
        }
        let https = if secure == Some(false) {
            None
        } else {
            self.webapp_link_https(webapp_name)
        };
        let (scheme, host, port, default_port) = match https {
            Some((host, port)) => ("https", host, port, "443"),
            None => (
                "http",
                attr("http-host"),
                self.bound_port(
                    &crate::listeners::HTTP_SWITCH,
                    crate::web::http_url_port(&attr("http-port")),
                ),
                "80",
            ),
        };
        let host = if host.is_empty() { "localhost".to_string() } else { host };
        if port.is_empty() || port == default_port {
            format!("{scheme}://{host}")
        } else {
            format!("{scheme}://{host}:{port}")
        }
    }

    /// The https host and port of the links of a conf `webapp` when they are https (plans/archive/Runtime-Config.md §3.9):
    /// `https-enabled` true, with its `https-host` (else `http-host`) and `https-port` (empty for 443); or, when the
    /// deployment left `https-enabled` false, the webroot webapp's listeners as they are now: its HTTPS listener's switch
    /// on and its plain HTTP listener off (its switch, and while listeners run here its row), so an http:// link would
    /// reach nothing, and the links are https on `https-port`, else the HTTPS listener's own port
    /// (`https-listen-port`, 8443). None when they are http. Only the links: the redirect to https and the refusal of a
    /// writing transition over http follow `https-enabled` alone ([`Self::webapp_https`]).
    pub fn webapp_link_https(&self, webapp_name: &str) -> Option<(String, String)> {
        let conf = self.conf();
        let attr = |name: &str| {
            conf.webapp_attr(webapp_name, name)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let host = || {
            let host = attr("https-host");
            if host.is_empty() {
                attr("http-host")
            } else {
                host
            }
        };
        if attr("https-enabled") == "true" {
            return Some((
                host(),
                self.bound_port(&crate::listeners::HTTPS_SWITCH, attr("https-port")),
            ));
        }
        let switch = |name: &str| crate::context::conf_env::switch_on(&attr(name));
        let http_running = || {
            crate::listeners::control(self).is_some_and(|control| {
                control.listeners().iter().any(|row| {
                    row.name == crate::listeners::HTTP_SWITCH.name && matches!(row.state, crate::startup::State::On(_))
                })
            })
        };
        let follows_listeners = webapp_name == "webroot"
            && switch("https-listen-enabled")
            && !switch("http-listen-enabled")
            && !http_running();
        if !follows_listeners {
            return None;
        }
        let port = match attr("https-port") {
            port if port.is_empty() => attr("https-listen-port"),
            port => port,
        };
        Some((host(), self.bound_port(&crate::listeners::HTTPS_SWITCH, port)))
    }

    /// `port` of a link, or where it is 0 (`moqui run --https-port 0`, a port of the kernel's choosing) the one `listener`
    /// is bound to; still 0 while it is not.
    fn bound_port(&self, listener: &crate::listeners::ListenerSwitch, port: String) -> String {
        if port != "0" {
            return port;
        }
        crate::listeners::control(self)
            .and_then(|control| control.listeners().into_iter().find(|row| row.name == listener.name))
            .and_then(|row| row.address?.parse::<std::net::SocketAddr>().ok())
            .map_or(port, |address| address.port().to_string())
    }

    /// The https host and port of a conf `webapp` whose `https-enabled` is `true`, either empty when the conf leaves
    /// it out. None when https is not enabled.
    pub fn webapp_https(&self, webapp_name: &str) -> Option<(String, String)> {
        let conf = self.conf();
        let attr = |name: &str| {
            conf.webapp_attr(webapp_name, name)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        (attr("https-enabled") == "true").then(|| {
            (
                attr("https-host"),
                self.bound_port(&crate::listeners::HTTPS_SWITCH, attr("https-port")),
            )
        })
    }

    /// A `webapp` attribute, trimmed; empty when the conf leaves it out.
    pub fn webapp_setting(&self, webapp_name: &str, name: &str) -> String {
        self.conf()
            .webapp_attr(webapp_name, name)
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    }

    /// An attribute of the `webapp`'s `web-protection` (`child` empty) or of its child element `child`, trimmed;
    /// empty when the conf leaves it out.
    pub fn web_protection_setting(&self, webapp_name: &str, child: &str, name: &str) -> String {
        self.conf()
            .protection_attr(webapp_name, child, name)
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    }

    /// An attribute of a `webapp` child element, trimmed: `child` is the element name
    /// (`session-config`), or `endpoint <path>` for an `endpoint` (`endpoint /notws`). Empty when the conf leaves it out.
    pub fn webapp_child_setting(&self, webapp_name: &str, child: &str, name: &str) -> String {
        self.conf()
            .webapp_child_attr(webapp_name, child, name)
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    }

    /// The `response-header` entries of a `webapp` for one response type (`screen-render`, `cors-actual`), as
    /// `(name, value, add)`, Java's `WebappInfo.addHeaders`: an empty value is left out. A webapp that
    /// declares none gets the shipped `MoquiDefaultConf.xml` entries, so a conf without them still sends them.
    pub fn response_headers(&self, webapp_name: &str, kind: &str) -> Vec<(String, String, bool)> {
        let headers: Vec<(String, String, bool)> = match self.conf().response_headers(webapp_name) {
            Some(entries) => entries
                .iter()
                .filter(|entry| entry.kind == kind)
                .map(|entry| (entry.name.clone(), entry.value.clone(), entry.add))
                .collect(),
            None => return Self::default_response_headers(kind),
        };
        headers
            .into_iter()
            .filter(|(name, value, _)| !name.is_empty() && !value.trim().is_empty())
            .collect()
    }

    /// The shipped `response-header` entries for one response type, for [`Self::response_headers`] and for a response
    /// made with no factory at hand.
    pub fn default_response_headers(kind: &str) -> Vec<(String, String, bool)> {
        DEFAULT_RESPONSE_HEADERS
            .iter()
            .filter(|(entry_kind, ..)| *entry_kind == kind)
            .map(|(_, name, value, add)| ((*name).to_string(), (*value).to_string(), *add))
            .collect()
    }

    /// An attribute of the first conf element at `path` (`ssh-server`, `search-facade/cluster`, up to three names),
    /// trimmed; empty when the conf leaves it out.
    /// A live override of it (Monitor › Settings) comes first while it lasts.
    pub fn conf_setting(&self, path: &str, name: &str) -> String {
        if self.conf_overlaid.load(std::sync::atomic::Ordering::Acquire) {
            if let Some(value) = read(&self.conf_overlay).get(&format!("{path}@{name}")) {
                return value.clone();
            }
        }
        self.conf_setting_on_disk(path, name)
    }

    /// [`Self::conf_setting`], or `None` when the conf has no such attribute (and no live override): for a setting
    /// whose empty value says something other than its absence.
    pub fn conf_setting_if_set(&self, path: &str, name: &str) -> Option<String> {
        let overlaid = self.conf_overlaid.load(std::sync::atomic::Ordering::Acquire)
            && read(&self.conf_overlay).contains_key(&format!("{path}@{name}"));
        if overlaid || self.conf().element_attr(path, name).is_some() {
            Some(self.conf_setting(path, name))
        } else {
            None
        }
    }

    /// [`Self::conf_setting`] from the merged conf alone, with no live override.
    pub fn conf_setting_on_disk(&self, path: &str, name: &str) -> String {
        self.conf()
            .element_attr(path, name)
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    }

    /// The attribute of the running conf at `selector` (`webapp-list/webapp[webroot]@http-port`), names and keys compared
    /// as environment names compare them (plans/archive/Conf-Paths.md §1), with whether it holds a secret; `None` when the conf
    /// has no such attribute or `selector` is not one. A live override of it (Monitor › Settings) comes first while it
    /// lasts. The caller decides what a secret shows: a script never gets one (`ec.factory.getConfValue`).
    ///
    /// A secret the conf leaves empty or at `CHANGEME` is answered from the seal's store (plans/archive/Sealed-Secrets.md S4):
    /// a transitional shim for the readers that still take a `String`, until each reads its handle
    /// ([`Self::secret`]).
    pub fn conf_value(&self, selector: &str) -> Option<super::conf_env::ConfValue> {
        self.conf_value_from(selector, crate::seal::secrets::get)
    }

    /// [`Self::conf_value`] for a reader that must not write: a generated secret the seal's store does not hold yet is
    /// not made there ([`crate::seal::secrets::stored`]), and is answered as the conf files give it. What a listing
    /// that only shows whether a secret is set reads (the listener rows of Services and ports).
    pub fn conf_value_unmade(&self, selector: &str) -> Option<super::conf_env::ConfValue> {
        self.conf_value_from(selector, crate::seal::secrets::stored)
    }

    /// [`Self::conf_value`] with the store read by `store`.
    fn conf_value_from(&self, selector: &str, store: StoreRead) -> Option<super::conf_env::ConfValue> {
        let found = self.conf_value_files(selector);
        let secret = found
            .as_ref()
            .map_or_else(|| super::conf_env::selector_secret(selector), |found| found.secret);
        if !secret
            || found
                .as_ref()
                .is_some_and(|found| !crate::seal::secrets::left_to_store(&found.value))
        {
            return found;
        }
        match store(self, selector) {
            Ok(Some(value)) => Some(super::conf_env::ConfValue {
                value: value.to_string(),
                secret: true,
            }),
            Ok(None) => found,
            Err(err) => {
                tracing::debug!("The secret {selector} could not be read from the store: {err}");
                found
            }
        }
    }

    /// The handle of the secret `selector` (plans/archive/Sealed-Secrets.md §3.1, Secret handles): the value the conf files,
    /// the environment or `runtime/.env` give, else the seal's store, made there now when the conf schema marks it
    /// generated and the conf leaves it at `CHANGEME`. `None` when neither has one.
    ///
    /// # Errors
    ///
    /// The server is sealed, or the store cannot be read or written.
    pub fn secret(&self, selector: &str) -> Result<Option<zeroize::Zeroizing<String>>, Error> {
        // the use log of secret handles: counted per caller, handle and minute (plans/archive/Sealed-Secrets.md §3.10)
        crate::secret_log::note_use(selector);
        if let Some(found) = self
            .conf_value_files(selector)
            .filter(|found| !crate::seal::secrets::left_to_store(&found.value))
        {
            return Ok(Some(zeroize::Zeroizing::new(found.value)));
        }
        crate::seal::secrets::get(self, selector)
    }

    /// The seal of this factory's runtime, when its boot opened one (a test's factory has none).
    pub fn seal_keeper(&self) -> Option<Arc<crate::seal::Keeper>> {
        self.seal_keeper.get().cloned()
    }

    /// Whether this is a test's factory, whose run-time secrets go to `.env` and a process property as before S4 (a
    /// booted factory keeps them in its seal's store).
    #[must_use]
    pub fn keeps_secrets_in_env(&self) -> bool {
        self.secrets_in_env
    }

    /// Give a test's factory a seal, for a test of the secret store.
    #[doc(hidden)]
    pub fn set_seal_keeper(&self, keeper: Arc<crate::seal::Keeper>) {
        let _ = self.seal_keeper.set(keeper);
    }

    /// [`Self::conf_value`] as the conf files, the environment names and a live override give it, with no store.
    pub fn conf_value_files(&self, selector: &str) -> Option<super::conf_env::ConfValue> {
        let path = moqui_lib::node::path::AttrPath::parse(selector).ok()?;
        if self.conf_overlaid.load(std::sync::atomic::Ordering::Acquire) {
            if let Some(value) = read(&self.conf_overlay).get(&path.selector()) {
                return Some(super::conf_env::ConfValue {
                    value: value.clone(),
                    secret: super::conf_env::attribute_secret(&path),
                });
            }
        }
        self.conf
            .load()
            .values()
            .get(&super::conf_env::compare_key(&path))
            .cloned()
    }

    /// One reading of the running conf, for a reader of several settings that must see them as one: a set of several
    /// settings, or a reload, after it is not in it, half or whole (the listener registry's pass,
    /// plans/archive/Runtime-Config.md §8.3). Its live overrides are those of now.
    pub fn conf_snapshot(&self) -> ConfSnapshot {
        let overlay = self
            .conf_overlaid
            .load(std::sync::atomic::Ordering::Acquire)
            .then(|| Arc::new(read(&self.conf_overlay).clone()));
        ConfSnapshot {
            state: self.conf.load_full(),
            overlay,
        }
    }

    /// Set the attribute at `selector` in the running conf over the conf files, or with `value` `None` put back what the
    /// files and the environment give ([`super::conf_reload::set_value`]): kept in `runtime/.env` with `persist`, else
    /// as a process property until the process ends. Answers what that environment name held before.
    ///
    /// # Errors
    ///
    /// When `selector` names no attribute with an environment name, `.env` cannot be written, or the conf does not
    /// merge.
    pub fn set_conf_value(&self, selector: &str, value: Option<&str>, persist: bool) -> Result<Option<String>, Error> {
        super::conf_reload::set_value(self, selector, value, persist)
    }

    /// Replace the live overrides of conf settings, by `path@name`.
    pub(crate) fn set_conf_overlay(&self, overlay: std::collections::HashMap<String, String>) {
        let any = !overlay.is_empty();
        *write(&self.conf_overlay) = overlay;
        self.conf_overlaid.store(any, std::sync::atomic::Ordering::Release);
    }

    /// [`Self::conf_setting`] parsed as a number, or `default` when it is empty or not one.
    pub fn conf_number<T: std::str::FromStr>(&self, path: &str, name: &str, default: T) -> T {
        self.conf_setting(path, name).parse().unwrap_or(default)
    }

    /// [`Self::conf_setting`] as a flag: `true` or `false`, else `default`.
    pub fn conf_flag(&self, path: &str, name: &str, default: bool) -> bool {
        match self.conf_setting(path, name).as_str() {
            "true" => true,
            "false" => false,
            _ => default,
        }
    }

    fn conf(&self) -> ConfGuard {
        ConfGuard(self.conf.load_full())
    }

    /// Hit times recorded for a tarpit key, oldest first.
    pub fn tarpit_times(&self, key: &str) -> Vec<i64> {
        lock(&self.tarpit_hits)
            .by_key
            .get(key)
            .map(|(times, _)| times.clone())
            .unwrap_or_default()
    }

    /// Record a hit. Times older than `keep_ms` are dropped so the list stays small. Once the map has
    /// doubled since the last sweep, keys with no hit within their own `keep_ms` are dropped too.
    pub fn record_tarpit_hit(&self, key: &str, now_ms: i64, keep_ms: i64) {
        let keep_ms = keep_ms.max(1);
        let mut hits = lock(&self.tarpit_hits);
        let (list, keep) = hits.by_key.entry(key.to_string()).or_default();
        list.retain(|time| now_ms - *time < keep_ms);
        list.push(now_ms);
        *keep = keep_ms;
        if hits.by_key.len() >= hits.sweep_at {
            hits.by_key
                .retain(|_, (times, keep)| times.last().is_some_and(|last| now_ms - *last < *keep));
            hits.sweep_at = hits.by_key.len().saturating_mul(2).max(TarpitHits::MIN_SWEEP_AT);
        }
    }

    pub fn clear_tarpit_hits(&self, key: &str) {
        lock(&self.tarpit_hits).by_key.remove(key);
    }

    /// The number of keys with recorded tarpit hits, for tests.
    #[cfg(test)]
    pub(crate) fn tarpit_key_count(&self) -> usize {
        lock(&self.tarpit_hits).by_key.len()
    }

    /// The server factory this process booted last (not one for artifacts only), while it lives: for code that reads
    /// the conf with no factory or context at hand ([`super::conf_env::setting`]).
    #[must_use]
    pub fn running() -> Option<Arc<Self>> {
        read(&RUNNING).upgrade()
    }

    /// The merged conf as XML text. A conf reload replaces it, so read it again rather than keep it.
    pub fn conf_text(&self) -> Arc<str> {
        Arc::clone(&self.conf.load().text)
    }

    /// How many times the conf was replaced since boot: 0 until a conf reload. State built from the conf compares it.
    pub fn conf_generation(&self) -> u64 {
        self.conf.load().generation
    }

    /// Whether the process property `name` holds a secret: the environment name of a conf attribute that holds one
    /// (`moqui_conf__entity_facade__crypt_pass`), or a name that says so (a token, a secret, `pass`, `pw` or `key`).
    pub fn conf_property_is_secret(&self, name: &str) -> bool {
        property_is_secret(name)
    }

    /// Put `text` in place of the merged conf and answer its generation, one past the one before. A read in flight
    /// keeps the conf it took; [`Self::conf_derived`] state is built again on next use. The conf reload calls this with
    /// the conf it found live (plans/archive/Component-Deploy.md, Phase 1).
    pub(crate) fn replace_conf(&self, text: String) -> u64 {
        if let Some(facade) = self.entity() {
            facade.replace_conf_text(&text);
        }
        let mut generation = 0;
        self.conf.rcu(|current| {
            generation = current.generation + 1;
            ConfState::new(text.clone(), generation)
        });
        generation
    }

    /// State built from the merged conf, made on first use and made again on the first use after a conf reload
    /// replaced the conf. `build` may use the factory but not ask for state of its own type.
    pub fn conf_derived<T: std::any::Any + Send + Sync>(&self, build: impl FnOnce(&Self) -> T) -> Arc<T> {
        let key = std::any::TypeId::of::<T>();
        let generation = self.conf_generation();
        let held = lock(&self.derived)
            .get(&key)
            .filter(|state| state.generation == generation)
            .map(|state| Arc::clone(&state.value));
        let value = match held {
            Some(value) => value,
            None => {
                // Not under the lock, so build can read other state.
                let made: Arc<dyn std::any::Any + Send + Sync> = Arc::new(build(self));
                let mut map = lock(&self.derived);
                let state = map.entry(key).or_insert_with(|| DerivedState {
                    generation,
                    value: Arc::clone(&made),
                });
                if state.generation < generation {
                    *state = DerivedState {
                        generation,
                        value: made,
                    };
                }
                Arc::clone(&state.value)
            }
        };
        match value.downcast::<T>() {
            Ok(typed) => typed,
            Err(_) => unreachable!("conf-derived state is stored under its own type id"),
        }
    }

    /// Install the entity facade. `dbresource://` reads and writes through it.
    pub fn set_entity(&self, facade: EntityFacade) {
        crate::watch::attached(self, &facade);
        *write(&self.entity) = Some(facade);
    }

    /// The installed entity facade, when the host has registered one.
    pub fn entity(&self) -> Option<EntityFacade> {
        read(&self.entity).clone()
    }
}

/// The agent and run an execution context works for ([`ExecutionContext::agent_origin`]).
///
/// An origin whose `agent_id` is empty ([`AgentOrigin::narrowing_only`]) carries only a narrowing: the async or queued
/// work of a narrowed context that works for no agent run. [`ExecutionContext::set_agent_origin`] applies its
/// narrowing and keeps no origin, so nothing reads it as an agent's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentOrigin {
    pub agent_id: String,
    pub run_id: Option<String>,
    /// What the run's user turned off for agents ([`crate::user::withhold`]). [`ExecutionContext::set_agent_origin`]
    /// sets it on the context's session, after the login, and the context's async and queued work carries it: it is
    /// filled from the session when the work is submitted and set again on the worker's context after its login.
    pub withheld: Option<std::sync::Arc<crate::user::withhold::Withheld>>,
    /// The scope of the narrow credential the work was started under (plans/archive/Sealed-Secrets.md §3.6 "Credential
    /// scope"): [`ExecutionContext::set_agent_origin`] sets its floor on the context, so no narrowing set later there
    /// widens past it.
    pub floor_scope: Option<String>,
    /// The mesh admin session a command over a mesh runs under (plans/archive/Chat-Mesh.md §4.6,
    /// [`ExecutionContext::mesh_origin`]): carried with the context's async work as the rest of the origin is, and
    /// never cleared by a script. An origin with only this (no `agent_id`) is no agent's.
    pub mesh_session: Option<String>,
}

impl AgentOrigin {
    /// An origin that carries only `withheld`, for work of a narrowed context with no agent origin.
    pub fn narrowing_only(withheld: std::sync::Arc<crate::user::withhold::Withheld>) -> Self {
        Self {
            agent_id: String::new(),
            run_id: None,
            withheld: Some(withheld),
            floor_scope: crate::user::withhold::floor_scope(),
            mesh_session: None,
        }
    }

    /// Whether this origin carries only a narrowing ([`Self::narrowing_only`]).
    pub fn is_narrowing_only(&self) -> bool {
        self.agent_id.is_empty() && self.mesh_session.is_none()
    }
}

/// One thread's execution context. It is not `Send`: it stays on the thread that made it.
pub struct ExecutionContext {
    /// Shared with the thread-local slot while entered, see [`ExecutionContext::enter`].
    state: Rc<ContextState>,
}

struct ContextState {
    factory: Arc<ExecutionContextFactory>,
    messages: RefCell<MessageFacade>,
    artifacts: RefCell<ArtifactStack>,
    session: RefCell<crate::user::Memory>,
    /// `ec.user.context`: values for this execution context's user, such as the organizations `setup#UserOrganizationInfo`
    /// finds, that entity filter maps read.
    user_context: RefCell<std::collections::BTreeMap<String, moqui_lib::object::Value>>,
    /// The suite of apps of the page this context works for ([`ExecutionContext::page_suite`]).
    page_suite: RefCell<Option<String>>,
    /// A continuation of an unrestricted data file, set on its own worker context by the queue only.
    install_worker: std::cell::Cell<bool>,
    /// An explicit disableAuthz in the JS spec itself binds its fixture grant to one signed-in actor.
    spec_fixture: Option<RefCell<Option<String>>>,
    /// The agent run this context works for ([`AgentOrigin`]), which entity hooks deep in a service call read.
    agent_origin: RefCell<Option<AgentOrigin>>,
    /// The listener this context's work came over when no request of its own says so: the SSH server's terminal
    /// client, whose renders and services each run in a context of their own ([`crate::listeners::origin`]).
    listener_origin: RefCell<Option<String>>,
    /// The system user of the `moqui operator` command this context runs a service for
    /// ([`ExecutionContext::operator`]).
    operator: std::cell::Cell<Option<u32>>,
    /// `ec.context.sharedMap`: one map for the execution context, shared by every service call and script in it.
    shared_map: RefCell<moqui_lib::object::ValueMap>,
    #[cfg(feature = "telemetry")]
    telemetry: std::cell::OnceCell<Arc<crate::telemetry::Telemetry>>,
    /// Java's `UserFacade.setEffectiveTime`: epoch millis that `ec.user.nowTimestamp` returns instead of the clock.
    effective_time: std::cell::Cell<Option<i64>>,
    /// The guard of a script's `ec.artifactExecution.disableAuthz()`, held until `enableAuthz()`, the end of the
    /// [`AuthzScope`] it was taken in (which sets the caller's aside and puts it back) or the end of the context.
    script_authz: Rc<RefCell<Option<AuthzGuard>>>,
}

/// [`ExecutionContext::keep_user_context`].
#[must_use = "dropping the guard puts the user context back"]
pub struct UserContextScope {
    saved: std::collections::BTreeMap<String, moqui_lib::object::Value>,
    state: Rc<ContextState>,
}

impl Drop for UserContextScope {
    fn drop(&mut self) {
        *self.state.user_context.borrow_mut() = std::mem::take(&mut self.saved);
    }
}

/// [`ExecutionContext::enter_page_suite`].
#[must_use = "dropping the guard puts the page's suite back"]
pub(crate) struct PageSuiteScope {
    saved: Option<String>,
    state: Rc<ContextState>,
}

impl Drop for PageSuiteScope {
    fn drop(&mut self) {
        self.state.page_suite.replace(self.saved.take());
    }
}

impl ExecutionContext {
    #[cfg(feature = "telemetry")]
    pub(crate) fn telemetry(&self) -> Arc<crate::telemetry::Telemetry> {
        if let Some(telemetry) = self.state.telemetry.get() {
            return Arc::clone(telemetry);
        }
        let telemetry = crate::telemetry::for_factory(self.factory());
        // A deprecation diagnostic may consult the current context while initializing it.
        let _ = self.state.telemetry.set(Arc::clone(&telemetry));
        telemetry
    }
    /// Java's `ec.user.setEffectiveTime`: from now on `ec.user.nowTimestamp`, date filters with no date, and the
    /// defaults Java takes from it (entity-auto `fromDate`, audit log `changedDate`) use `millis`. `None` goes back to
    /// the clock. Timing, login and job scheduling keep the clock.
    pub fn set_effective_time(&self, millis: Option<i64>) {
        self.state.effective_time.set(millis);
    }

    /// The effective time set on this context, if any.
    pub fn effective_time(&self) -> Option<i64> {
        self.state.effective_time.get()
    }

    pub fn factory(&self) -> &Arc<ExecutionContextFactory> {
        &self.state.factory
    }

    pub(crate) fn session(&self) -> RefMut<'_, crate::user::Memory> {
        self.state.session.borrow_mut()
    }

    /// The `ec.user.context` map.
    pub fn user_context(&self) -> RefMut<'_, std::collections::BTreeMap<String, moqui_lib::object::Value>> {
        self.state.user_context.borrow_mut()
    }

    /// The `ec.user.context` map as it is, put back when the guard drops however the work ends: a nested render or a shell
    /// provider sets what its own app is of, which is never what its caller goes on with.
    pub fn keep_user_context(&self) -> UserContextScope {
        UserContextScope {
            saved: self.state.user_context.borrow().clone(),
            state: Rc::clone(&self.state),
        }
    }

    /// The suite of apps (`shell-providers` `suite`) of the page this context works for, as [`crate::screen::shell`] settles it from the
    /// request; empty for the shell of the theme. None with no page: a job, a socket, work done as another user, whose
    /// context is one of its own.
    pub fn page_suite(&self) -> Option<String> {
        self.state.page_suite.borrow().clone()
    }

    /// Work for a page of `suite` until the guard drops.
    pub(crate) fn enter_page_suite(&self, suite: Option<String>) -> PageSuiteScope {
        PageSuiteScope {
            saved: self.state.page_suite.replace(suite),
            state: Rc::clone(&self.state),
        }
    }

    pub(crate) fn install_worker(&self) -> bool {
        self.state.install_worker.get()
    }

    pub(crate) fn enter_install_worker(&self) -> impl Drop + '_ {
        struct Install<'a>(&'a std::cell::Cell<bool>, bool);
        impl Drop for Install<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        Install(&self.state.install_worker, self.state.install_worker.replace(true))
    }

    /// The system user of the `moqui operator` command this context runs a service for
    /// ([`crate::service::call_as_operator`], the one place that sets it); none for a request, a job, a queued call or a
    /// script, which have no way to set it.
    pub(crate) fn operator(&self) -> Option<u32> {
        self.state.operator.get()
    }

    pub(crate) fn set_operator(&self, uid: u32) {
        self.state.operator.set(Some(uid));
    }

    /// The agent run this context works for: a step job of an agent run sets it after its login, so a trigger's entity
    /// hook can tell the agent's own writes from others' (the loop guard of plans/archive/LLM-A2A-Assist.md 4.4, 4.14).
    pub fn agent_origin(&self) -> Option<AgentOrigin> {
        self.state
            .agent_origin
            .borrow()
            .clone()
            .filter(|origin| !origin.agent_id.is_empty())
    }

    /// The whole origin this context carries to its async work: an agent run's, or a mesh admin session's alone
    /// ([`Self::mesh_origin`]).
    pub fn carried_origin(&self) -> Option<AgentOrigin> {
        self.state.agent_origin.borrow().clone()
    }

    /// The mesh admin session a command over a mesh runs under (plans/archive/Chat-Mesh.md §4.6): set by the node's
    /// handler around a bridged command ([`Self::set_mesh_origin`]), carried with async work, never cleared by a
    /// script. Under it the entity layer refuses the writes that would widen the session's own access
    /// (`mesh_admin::guarded_write`), a conf setting is not changed, and no mesh admin switch, mark or key is set.
    pub fn mesh_origin(&self) -> Option<String> {
        self.state
            .agent_origin
            .borrow()
            .as_ref()
            .and_then(|origin| origin.mesh_session.clone())
    }

    /// Mark this context as running a command over a mesh, under `session` (Rust only: no script reaches it).
    pub fn set_mesh_origin(&self, session: &str) {
        let mut slot = self.state.agent_origin.borrow_mut();
        match slot.as_mut() {
            Some(origin) => origin.mesh_session = Some(session.to_string()),
            None => {
                *slot = Some(AgentOrigin {
                    agent_id: String::new(),
                    run_id: None,
                    withheld: None,
                    floor_scope: None,
                    mesh_session: Some(session.to_string()),
                });
            }
        }
    }

    /// Set the agent run this context works for. An origin with a narrowing ([`AgentOrigin::withheld`]) sets it on this
    /// context's session too, as [`crate::user::withhold::set_withheld`] does: call this after the context's login (the
    /// narrowing is that user's) and with nothing on the artifact stack (a frame already there keeps the
    /// authorization it was decided with; it is set anyway and an error logged). An origin without a narrowing, one
    /// whose narrowing is empty (a user who turned nothing off), and `None` leave the session's narrowing as it is
    /// ([`crate::user::withhold::scoped_withheld`] lifts it). An origin that carries only a narrowing
    /// ([`AgentOrigin::narrowing_only`]) is not kept as an origin.
    pub fn set_agent_origin(&self, origin: Option<AgentOrigin>) {
        if let Some(scope) = origin.as_ref().and_then(|origin| origin.floor_scope.as_deref()) {
            crate::user::withhold::apply_credential_floor(self, scope);
        }
        let withheld = origin.as_ref().and_then(|origin| origin.withheld.clone());
        if let Some(withheld) = withheld.filter(|held| !held.is_empty()) {
            crate::user::withhold::narrow_context(self, Some(withheld));
        }
        // a mesh admin session's mark stays: nothing set later clears it
        let mesh = self.mesh_origin();
        let mut origin = origin.filter(|origin| !origin.is_narrowing_only());
        if let Some(mesh) = mesh {
            origin = Some(match origin {
                Some(origin) => AgentOrigin {
                    mesh_session: Some(mesh),
                    ..origin
                },
                None => AgentOrigin {
                    agent_id: String::new(),
                    run_id: None,
                    withheld: None,
                    floor_scope: None,
                    mesh_session: Some(mesh),
                },
            });
        }
        *self.state.agent_origin.borrow_mut() = origin;
    }

    /// The listener this context's work came over, as its host set it ([`Self::set_listener_origin`]); a served
    /// request's own is on the request ([`crate::listeners::origin`] reads both, plans/archive/Runtime-Config.md §3.6).
    pub fn listener_origin(&self) -> Option<String> {
        self.state.listener_origin.borrow().clone()
    }

    /// Say which listener this context's work came over: the SSH server's terminal client marks each context it runs
    /// in (`SSH`), so turning SSH off from there is the caller's own listener.
    pub fn set_listener_origin(&self, listener: Option<String>) {
        *self.state.listener_origin.borrow_mut() = listener;
    }

    /// Java's `ExecutionContext.getContext().getSharedMap()`: a map that lives as long as this execution context, whatever
    /// the context stack does, so a script can keep a re-entrancy guard in it.
    pub fn shared_map(&self) -> RefMut<'_, moqui_lib::object::ValueMap> {
        self.state.shared_map.borrow_mut()
    }

    pub fn message(&self) -> RefMut<'_, MessageFacade> {
        self.state.messages.borrow_mut()
    }

    /// Push an artifact frame without any check, for a frame that is already authorized.
    pub fn push(&self, artifact_type: &str, name: &str, action: &str) {
        let errors = self.errors_at_push();
        let wants_user =
            self.state
                .artifacts
                .borrow_mut()
                .push_with(artifact_type, name, action, AuthInfo::default(), errors);
        self.note_activity_user(wants_user);
    }

    /// Tell the thread's activity mirror the user of the work it runs, when a push asked for it. The session is read
    /// only if nothing holds it: a push inside a change of the session goes without, and a later one tells it.
    fn note_activity_user(&self, wants_user: bool) {
        if wants_user {
            let user_id = self
                .state
                .session
                .try_borrow()
                .ok()
                .and_then(|session| session.user_id().map(str::to_string));
            super::activity::note_user(user_id);
        }
    }

    fn errors_at_push(&self) -> super::artifact::ErrorsAtPush {
        let messages = self.state.messages.borrow();
        super::artifact::ErrorsAtPush {
            added: messages.errors_added(),
            held: messages.errors().len(),
        }
    }

    /// Decide an artifact against the frame below it, then push it. A denied artifact is not pushed.
    ///
    /// `authz` and `tarpit` say whether the frame needs an authorization record and counts against the tarpits.
    /// `parameters` feed the `filterMap` of an authorization record.
    ///
    /// # Errors
    ///
    /// Returns an error when the user is not authorized, or a tarpit lock applies.
    pub fn push_checked(
        &self,
        artifact_type: &str,
        name: &str,
        action: &str,
        authz: Authz,
        tarpit: Tarpit,
        parameters: Option<&std::collections::BTreeMap<String, moqui_lib::object::Value>>,
    ) -> Result<(), Error> {
        self.push_frame_checked((artifact_type, name, action), authz, tarpit, parameters, false)
    }

    /// Ordinary synchronous service dispatch. Queue checks, permission probes and manual pushes
    /// take the normal path even in a spec.
    pub(crate) fn push_sync_service(
        &self,
        name: &str,
        action: &str,
        authz: Authz,
        parameters: &std::collections::BTreeMap<String, moqui_lib::object::Value>,
    ) -> Result<(), Error> {
        self.push_frame_checked(
            ("AT_SERVICE", name, action),
            authz,
            Tarpit::Count,
            Some(parameters),
            true,
        )
    }

    fn push_frame_checked(
        &self,
        (artifact_type, name, action): (&str, &str, &str),
        authz: Authz,
        tarpit: Tarpit,
        parameters: Option<&std::collections::BTreeMap<String, moqui_lib::object::Value>>,
        sync_service: bool,
    ) -> Result<(), Error> {
        let StackAuthz {
            mut last,
            ancestor_deny,
            authz_disabled,
        } = self.stack_authz_state();
        // A frame of an isolated check asks whether the user may (a menu item, a link), it is not a use: Java's isAccess.
        let is_access = !self.state.artifacts.borrow().in_isolated_check();
        if let Some(actor) = &self.state.spec_fixture {
            // An ordinary inherited ALLOW, after the user's real grant or denial. The spec is
            // below a nested call only. Do not replace a real grant or a narrowed session.
            if is_access
                && !ancestor_deny
                && (sync_service || artifact_type == "AT_ENTITY")
                && self.top_authz_info().is_some()
                && last.as_ref().is_none_or(|frame| frame.authz_type.is_none())
                && self.agent_origin().is_none()
                && crate::user::session::device_scope().is_none()
                && !crate::user::session::identity_held()
                && crate::user::withhold::withheld().is_none()
            {
                if let Some(id) = actor.borrow().as_deref() {
                    if crate::user::current_user_id()?.as_deref() == Some(id) {
                        let mut fixture = AuthInfo {
                            spec_fixture: true,
                            granted: Some(true),
                            ..AuthInfo::default()
                        };
                        fixture.anonymous_all(id);
                        last = Some(fixture);
                    }
                }
            }
        }
        // The decision reads entities, which push their own frames, so no borrow is held here.
        let permit = crate::user::Permit {
            requires_authz: authz == Authz::Required,
            authz_disabled,
            count_tarpit: tarpit == Tarpit::Count && !self.tarpit_disabled(),
            is_access,
            parameters,
        };
        let (permitted, info) =
            crate::user::is_permitted(artifact_type, name, action, &permit, last.as_ref(), ancestor_deny)?;
        if !permitted {
            if is_access {
                tracing::warn!(stack = %self.state.artifacts.borrow().names(), "artifact authorization failed");
            } else {
                tracing::debug!(artifact_type, name, action, "artifact authorization check refused");
            }
            return Err(crate::user::denied(artifact_type, name, action, &info));
        }
        let errors = self.errors_at_push();
        let wants_user = self
            .state
            .artifacts
            .borrow_mut()
            .push_with(artifact_type, name, action, info, errors);
        self.note_activity_user(wants_user);
        Ok(())
    }

    /// The frame below, any deny on the stack, and whether authorization is disabled.
    pub(crate) fn stack_authz_state(&self) -> StackAuthz {
        let artifacts = self.state.artifacts.borrow();
        let (last, ancestor_deny) = artifacts.authz_state();
        StackAuthz {
            // Never offer a fixture to permission probes or work registered for later.
            last: last.filter(|frame| !frame.spec_fixture),
            ancestor_deny,
            authz_disabled: artifacts.authz_disabled(),
        }
    }

    /// Start an isolated check: the frames pushed from here on are decided against a fresh stack, neither inheriting from
    /// nor denied by the frames already on it, as Java's `ScreenUrlInfo.isPermitted` builds its own stack. Returns the
    /// base to restore with [`ExecutionContext::end_isolated_check`].
    pub(crate) fn begin_isolated_check(&self) -> usize {
        self.state.artifacts.borrow_mut().begin_isolated_check()
    }

    /// End an isolated check begun by [`ExecutionContext::begin_isolated_check`], after its frames are popped.
    pub(crate) fn end_isolated_check(&self, previous: usize) {
        self.state.artifacts.borrow_mut().end_isolated_check(previous);
    }

    /// Auth info of the top frame.
    pub(crate) fn top_authz_info(&self) -> Option<AuthInfo> {
        self.state.artifacts.borrow().authz_state().0
    }

    /// Mark the top frame inheritable with `access` for an anonymous user, so what runs under it is authorized as
    /// [`AnonymousAccess`] says (the frame's side of [`super::AnonymousLogin`]). `identity` is the user the grant is
    /// for: `None` for whoever runs under the frame (`_NA_`), or a user id, so a call below the frame that logs in as
    /// someone else does not inherit it.
    pub fn grant_anonymous(&self, access: AnonymousAccess, identity: Option<&str>) {
        let identity = identity.unwrap_or("");
        if let Some(info) = self.state.artifacts.borrow_mut().top_info_mut() {
            match access {
                AnonymousAccess::All => info.anonymous_all(identity),
                AnonymousAccess::View => info.anonymous_view(identity),
            }
        }
    }

    /// Pop the top frame and finish its telemetry span and metric. The span is an error only when an error was added
    /// while the frame was on the stack: the first of those, so its parents carry it and a later sibling does not.
    pub fn pop(&self) -> Result<(), Error> {
        let at_push = self.state.artifacts.borrow().top_telemetry_errors();
        if let Some(at_push) = at_push {
            let error = {
                let messages = self.state.messages.borrow();
                (messages.errors_added() > at_push.added)
                    .then(|| {
                        let errors = messages.errors();
                        errors.get(at_push.held).or_else(|| errors.last()).cloned()
                    })
                    .flatten()
            };
            let user_id = crate::user::current_user_id().ok().flatten();
            let visit_id = crate::user::visit_id().ok().flatten();
            self.state.artifacts.borrow_mut().finish_top_telemetry(
                error.as_deref(),
                user_id.as_deref(),
                visit_id.as_deref(),
            );
        }
        self.state.artifacts.borrow_mut().pop()?;
        self.emit_validation_events();
        Ok(())
    }

    /// The validation errors added while the frame ran, each as a `moqui.form.validation` client event with its form
    /// (or service), field and rule, never its message (telemetry/client.rs [`crate::telemetry::client::emit`]).
    fn emit_validation_events(&self) {
        let events = {
            let Ok(mut messages) = self.state.messages.try_borrow_mut() else {
                return;
            };
            if !messages.has_validation_events() {
                return;
            }
            messages.take_validation_events()
        };
        for event in events {
            crate::telemetry::client::emit(
                self.factory(),
                "moqui.form.validation",
                &[
                    ("moqui.form.name", moqui_lib::object::Value::String(event.form)),
                    ("moqui.form.field", moqui_lib::object::Value::String(event.field)),
                    ("moqui.validation.rule", moqui_lib::object::Value::string(event.rule)),
                ],
            );
        }
    }

    /// Set the artifact subtype; the legacy parameter argument is accepted without retention.
    pub(crate) fn set_hit_detail(
        &self,
        sub_type: Option<&str>,
        parameters: Option<&std::collections::BTreeMap<String, moqui_lib::object::Value>>,
    ) {
        let _ = parameters; // Service parameters are never retained by telemetry.
        if let Some(hit) = self.state.artifacts.borrow_mut().top_hit_mut() {
            hit.sub_type = sub_type.map(super::artifact::known);
        }
    }

    /// Whether the top frame's span records: an attribute's value need not be made for one that does not.
    pub(crate) fn top_span_recording(&self) -> bool {
        self.state.artifacts.borrow().top_recording()
    }

    /// An attribute on the top frame's span, when it records one.
    pub(crate) fn set_top_span_attribute(&self, key: &str, value: moqui_lib::object::Value) {
        self.state.artifacts.borrow_mut().set_top_attribute(key, value);
    }

    /// Java's `setTrackArtifactHit(false)`: the top frame records no span or metric of its own, and what runs under it
    /// (a REST path's service, a screen's always-actions) records as children of its parent.
    pub(crate) fn untrack_hit(&self) {
        self.state.artifacts.borrow_mut().untrack_top();
    }

    /// For a screen that says `track-artifact-hit="false"`: neither the top frame nor anything under it records
    /// artifact spans or metrics until it is popped. The request's root span is still written.
    pub(crate) fn suppress_descendant_telemetry(&self) {
        let mut artifacts = self.state.artifacts.borrow_mut();
        artifacts.untrack_top();
        artifacts.suppress_top_descendants();
    }

    pub fn disable_authz(&self) -> AuthzGuard {
        self.state.artifacts.borrow().disable_authz()
    }

    /// Check authorization until the guard drops, even when a caller disabled it: for work done on the user's behalf
    /// whose reach must be the user's own (the provider hooks of the apps the user may open). The caller's state comes
    /// back on drop, whatever the work's scripts did with `disableAuthz()` and `enableAuthz()` ([`AuthzScope`]).
    pub fn require_authz(&self) -> AuthzScope {
        self.state
            .artifacts
            .borrow()
            .scope_authz(true, &self.state.script_authz)
    }

    /// The caller's authorization state, kept as it is and put back when the guard drops: component code run for the
    /// framework outside a service call of its own (a shell provider, `crate::screen::shell::run_in_app`) may toggle
    /// authorization only until its call ends ([`AuthzScope`]).
    pub fn keep_authz(&self) -> AuthzScope {
        self.state
            .artifacts
            .borrow()
            .scope_authz(false, &self.state.script_authz)
    }

    /// The authorization in place here, for work registered to run after the transaction ends. See
    /// [`RegisteredAuthz`].
    pub(crate) fn registered_authz(&self) -> RegisteredAuthz {
        let StackAuthz {
            last,
            ancestor_deny,
            authz_disabled,
        } = self.stack_authz_state();
        RegisteredAuthz {
            top: last,
            ancestor_deny,
            disabled: authz_disabled,
        }
    }

    /// Put `registered` back on this context until the guard drops: a frame for the artifact that registered the work
    /// (`artifact_type`, `name`, `action`) carrying the authorization it had, over a frame carrying a deny when one was
    /// on that stack, and authorization disabled only when it was disabled there (checked otherwise, even when this
    /// context disabled it). The frames record no artifact hit.
    pub(crate) fn restore_authz(
        &self,
        registered: &RegisteredAuthz,
        artifact_type: &str,
        name: &str,
        action: &str,
    ) -> RestoredAuthz {
        let (disabled, required) = if registered.disabled {
            (Some(self.disable_authz()), None)
        } else {
            (None, Some(self.require_authz()))
        };
        let mut frames = Vec::with_capacity(2);
        if registered.ancestor_deny {
            frames.push(AuthInfo {
                authz_type: Some("AUTHZT_DENY".to_string()),
                ..AuthInfo::default()
            });
        }
        frames.push(registered.top.clone().unwrap_or_default());
        let count = frames.len();
        for info in frames {
            let errors = self.errors_at_push();
            self.state
                .artifacts
                .borrow_mut()
                .push_with(artifact_type, name, action, info, errors);
            self.untrack_hit();
        }
        RestoredAuthz {
            ctx: self.handle(),
            frames: count,
            _disabled: disabled,
            _required: required,
        }
    }

    /// Java's `ArtifactExecutionFacade.disableAuthz()` for a script, which has no guard to hold: authorization stays
    /// disabled until [`Self::script_enable_authz`], the end of the [`AuthzScope`] it runs in, or the end of the
    /// context. Returns whether it was already disabled.
    ///
    /// When it was already disabled nothing is held, as Java's flag is not changed then: a script takes the idiom
    /// `wasDisabled = disableAuthz(); ...; if (!wasDisabled) enableAuthz()` and so never enables what it found disabled,
    /// and a guard taken here under a guard of Rust code (a service called with authorization disabled, such as the
    /// shell counts service) would outlive that guard and leave the whole context unchecked.
    pub fn script_disable_authz(&self) -> bool {
        let disabled = self.authz_disabled();
        if let Some(actor) = &self.state.spec_fixture {
            // A disabled Rust guard can never start a spec fixture.
            if (!disabled || self.state.script_authz.borrow().is_some()) && self.top_authz_info().is_none() {
                *actor.borrow_mut() = crate::user::current_user_id().ok().flatten();
            }
        }
        if disabled {
            return true;
        }
        *self.state.script_authz.borrow_mut() = Some(self.disable_authz());
        false
    }

    /// Java's `enableAuthz()` for a script: drops the guard of [`Self::script_disable_authz`]. A guard Rust code
    /// holds stays in force.
    pub fn script_enable_authz(&self) {
        if self.state.spec_fixture.is_some() && self.top_authz_info().is_none() {
            self.end_spec_fixture();
        }
        let guard = self.state.script_authz.borrow_mut().take();
        drop(guard);
    }

    pub(crate) fn end_spec_fixture(&self) {
        if let Some(actor) = &self.state.spec_fixture {
            actor.borrow_mut().take();
        }
    }

    /// A spec running with its root script guard held can change the actor of its fixture.
    /// A login in a service, under a one-call bypass or on a device ends that fixture instead.
    pub(crate) fn spec_login(&self, user_id: &str) {
        if let Some(actor) = &self.state.spec_fixture {
            let root = self.state.script_authz.borrow().is_some() && self.top_authz_info().is_none();
            *actor.borrow_mut() = root.then(|| user_id.to_string());
        }
    }

    /// Only the server spec's own synchronous JS builder can start a one-call fixture.
    pub(crate) fn spec_call_fixture(&self) -> Option<SpecCallFixture> {
        let actor = self.state.spec_fixture.as_ref()?;
        if self.authz_disabled() || self.top_authz_info().is_some() || self.in_service_body() {
            return None;
        }
        *actor.borrow_mut() = crate::user::current_user_id().ok().flatten();
        Some(SpecCallFixture(self.handle()))
    }

    /// Java's `disableEntityEca`: entity ECA rules do not run for writes of this context until
    /// [`Self::enable_entity_eca`]. Returns whether they were already disabled; a caller that found them disabled
    /// leaves them so.
    pub fn disable_entity_eca(&self) -> bool {
        self.state.artifacts.borrow().disable_entity_eca()
    }

    pub fn enable_entity_eca(&self) {
        self.state.artifacts.borrow().enable_entity_eca();
    }

    pub fn entity_eca_disabled(&self) -> bool {
        self.state.artifacts.borrow().entity_eca_disabled()
    }

    /// Java's `ArtifactExecutionFacade.disableTarpit()`: no frame of this context is counted against a tarpit until
    /// [`Self::enable_tarpit`]. Returns whether it was already disabled. A screen test render disables it, as Java's
    /// `ScreenTestImpl` does.
    pub fn disable_tarpit(&self) -> bool {
        self.state.artifacts.borrow().disable_tarpit()
    }

    pub fn enable_tarpit(&self) {
        self.state.artifacts.borrow().enable_tarpit();
    }

    pub fn tarpit_disabled(&self) -> bool {
        self.state.artifacts.borrow().tarpit_disabled()
    }

    /// Whether what runs now is a service's own code: the top artifact frame is a service's, and no screen render began
    /// on this thread since it was pushed. False with no frame, under a screen, transition or REST frame, and in a widget
    /// expression of a render a service started.
    /// The location of the screen whose code runs now: the nearest screen frame above the last service frame, none when
    /// a service's own code runs. The lock of a preview's proposed text reads it (`screen::proposed_running`).
    pub(crate) fn screen_above_service(&self) -> Option<std::sync::Arc<str>> {
        self.state.artifacts.borrow().screen_above_service()
    }

    /// Whether the top artifact frame is a screen's or a screen transition's ([`crate::script::preview::restricted`]).
    pub(crate) fn top_is_screen(&self) -> bool {
        self.state.artifacts.borrow().top_is_screen()
    }

    pub(crate) fn in_service_body(&self) -> bool {
        self.state.artifacts.borrow().top_is_service_body()
    }

    /// Java's `getStackNameString`: the names on the artifact stack, top first.
    pub fn artifact_stack_names(&self) -> String {
        self.state.artifacts.borrow().name_string()
    }

    /// Java's `getStack`: each frame of the artifact stack as (name, type, action), top first.
    pub fn artifact_stack_frames(&self) -> Vec<(String, String, String)> {
        self.state.artifacts.borrow().frames()
    }

    /// The entity of the entity frame on top of the artifact stack, if one is, and the first other artifact below it
    /// (the query stats' artifact). Both `None` while the stack is being changed (an authorization check's own find).
    pub fn statement_artifact(&self) -> (Option<String>, Option<String>) {
        self.state
            .artifacts
            .try_borrow()
            .map(|stack| stack.statement_artifact())
            .unwrap_or_default()
    }

    pub fn authz_disabled(&self) -> bool {
        self.state.artifacts.borrow().authz_disabled()
    }

    /// Make this context current on this thread until the guard drops.
    ///
    /// Entering while another context is current makes this one current, and dropping its guard
    /// brings the other back. Dropping the outermost guard of an inline factory runs its queued work
    /// ([`ExecutionContextFactory::run_pending`]), except on a thread started with
    /// [`super::framework_thread`]. [`Self::is_entered`] is true while any guard is alive. The slot holds
    /// a handle to this context's state, so a leaked guard keeps the state alive instead of
    /// leaving the slot dangling, and a guard dropped out of order removes only its own entry.
    pub fn enter(&self) -> ContextGuard<'_> {
        let handle = self.handle();
        let outermost = ENTERED.with(|slot| {
            let mut stack = slot.borrow_mut();
            stack.push(handle);
            stack.len() == 1
        });
        // Leaving the outermost context is an inline drain point, but not on a framework thread: the queue is the
        // draining thread's (super::background::framework_thread).
        let drain =
            (outermost && self.factory().executor() == Executor::Inline && !super::background::is_framework_thread())
                .then(|| Arc::clone(self.factory()));
        ContextGuard {
            entered: Rc::clone(&self.state),
            drain,
            _scope: PhantomData,
        }
    }

    /// True while a context is entered on this thread.
    pub fn is_entered() -> bool {
        ENTERED.try_with(|slot| !slot.borrow().is_empty()).unwrap_or(false)
    }

    /// Run `body` with the entered context. The reference cannot outlive the callback.
    ///
    /// The body gets its own handle, so the context stays alive for the call even if the body
    /// enters or leaves other contexts.
    pub fn with_current<R>(body: impl FnOnce(&ExecutionContext) -> R) -> Option<R> {
        let current = ENTERED
            .try_with(|slot| slot.borrow().last().map(ExecutionContext::handle))
            .ok()
            .flatten()?;
        Some(body(&current))
    }

    /// `read` of the current context's session, `None` with no context or while either is borrowed. It never panics and
    /// takes no handle, so the log and the panic hook may call it wherever they run.
    pub(crate) fn try_current_session<R>(read: impl FnOnce(&crate::user::Memory) -> R) -> Option<R> {
        ENTERED
            .try_with(|slot| {
                let slot = slot.try_borrow().ok()?;
                let session = slot.last()?.state.session.try_borrow().ok()?;
                Some(read(&session))
            })
            .ok()
            .flatten()
    }

    /// Another handle to this context's state, for the thread-local slot.
    pub(crate) fn handle(&self) -> ExecutionContext {
        ExecutionContext {
            state: Rc::clone(&self.state),
        }
    }
}

/// Limit a spec's per-call disable to that synchronous call, including on failure.
pub(crate) struct SpecCallFixture(ExecutionContext);

impl Drop for SpecCallFixture {
    fn drop(&mut self) {
        self.0.end_spec_fixture();
    }
}

/// Authorization put back by [`ExecutionContext::restore_authz`]. Dropping it pops its frames, then brings back the
/// context's own authorization state.
#[must_use = "dropping the guard takes the authorization away"]
pub(crate) struct RestoredAuthz {
    ctx: ExecutionContext,
    frames: usize,
    _disabled: Option<AuthzGuard>,
    _required: Option<AuthzScope>,
}

impl Drop for RestoredAuthz {
    fn drop(&mut self) {
        for _ in 0..self.frames {
            if let Err(err) = self.ctx.pop() {
                tracing::warn!(error = %err, "a restored authorization frame was not on the artifact stack");
                break;
            }
        }
    }
}

/// Removes its context's entry from this thread's entered stack when dropped, bringing back the
/// context entered before it, or none.
///
/// A guard is not `Send`: it belongs to the thread whose stack it pushed.
#[must_use = "dropping the guard clears the thread-local execution context"]
pub struct ContextGuard<'a> {
    /// The state this guard entered: its entry is the topmost one sharing this state.
    entered: Rc<ContextState>,
    /// Set on an outermost guard of an inline factory, off a framework thread: queued async work runs when it drops.
    drain: Option<Arc<ExecutionContextFactory>>,
    _scope: PhantomData<&'a ExecutionContext>,
}

impl Drop for ContextGuard<'_> {
    fn drop(&mut self) {
        // The removed handle drops after the slot borrow ends: dropping the last handle runs the
        // state's own drops, which may read the slot.
        let removed = ENTERED
            .try_with(|slot| {
                let mut stack = slot.borrow_mut();
                let index = stack
                    .iter()
                    .rposition(|context| Rc::ptr_eq(&context.state, &self.entered))?;
                if index + 1 != stack.len() {
                    tracing::warn!("execution context guard dropped out of order: a later guard is still alive");
                }
                Some(stack.remove(index))
            })
            .ok()
            .flatten();
        drop(removed);
        if let Some(factory) = self.drain.take() {
            if !std::thread::panicking() {
                factory.run_pending();
            }
        }
    }
}

fn assert_shareable<T: Send + Sync>() {}

fn install_session_flush(factory: &Arc<ExecutionContextFactory>) {
    let weak = Arc::downgrade(factory);
    factory.pools.add_tick_hook(move || {
        let Some(factory) = weak.upgrade() else {
            return;
        };
        // Bounded, resuming where the last pass stopped, so many dirty sessions do not hold the scheduler (HL-020).
        let bound = crate::user::session::FlushBound {
            sessions: crate::user::session::FLUSH_PASS_SESSIONS,
            time: crate::user::session::FLUSH_PASS_TIME,
        };
        if let Err(err) = crate::user::session::flush_dirty_bounded(&factory, bound) {
            tracing::warn!("session flush failed: {err}");
        }
        let expired = crate::user::session::take_expired(&factory);
        if !expired.is_empty() {
            let context = factory.new_context();
            let _entered = context.enter();
            let scripts = factory.webapp_scripts();
            for id in expired {
                scripts.fire("sessionDestroyed", crate::user::session::session_event(&id));
            }
        }
    });
}

/// Old schedulers are retired per registration; historical runs remain intact.
fn retire_legacy_monitoring_jobs(context: &ExecutionContext) {
    let Some(entity) = context.factory().entity() else {
        return;
    };
    let _authz = context.disable_authz();
    let _suppressed = crate::telemetry::suppress();
    for name in [
        "clean_ArtifactData_daily",
        "clean_ElasticSearchLogMessages_daily",
        "clean_ElasticSearchHttpLogMessages_daily",
    ] {
        let result = (|| -> Result<(), moqui_lib::error::Error> {
            let tx = entity.transactions_for("moqui.service.job.ServiceJob")?;
            tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
                entity
                    .find("moqui.service.job.ServiceJobParameter")?
                    .eq("jobName", moqui_lib::object::Value::string(name))
                    .delete_all()?;
                let referenced = [
                    "moqui.service.job.ServiceJobRun",
                    "moqui.service.job.ServiceJobRunLock",
                    "moqui.service.job.ServiceJobUser",
                ]
                .into_iter()
                .try_fold(false, |found, table| {
                    entity
                        .find(table)?
                        .eq("jobName", moqui_lib::object::Value::string(name))
                        .count()
                        .map(|count| found || count > 0)
                })?;
                let find = entity
                    .find("moqui.service.job.ServiceJob")?
                    .eq("jobName", moqui_lib::object::Value::string(name));
                if referenced {
                    find.update_all([
                        ("paused".into(), moqui_lib::object::Value::string("Y")),
                        ("cronExpression".into(), moqui_lib::object::Value::Null),
                    ])?;
                } else {
                    find.delete_all()?;
                }
                Ok(())
            })
        })();
        if let Err(error) = result {
            tracing::error!(job=name,%error,"legacy monitoring job retirement failed; continuing");
        }
    }
}

fn canonicalize_dir(path: &Path) -> Result<PathBuf, Error> {
    std::fs::canonicalize(path)
        .map_err(|err| Error::new(format!("could not resolve directory {}", path.display())).with_source(err))
}

/// The server factory this process booted last ([`ExecutionContextFactory::running`]).
static RUNNING: RwLock<std::sync::Weak<ExecutionContextFactory>> = RwLock::new(std::sync::Weak::new());

/// The merged conf of a factory: its text, the attribute map read from it on first use, and its generation.
pub(crate) struct ConfState {
    text: Arc<str>,
    cache: std::sync::OnceLock<ConfCache>,
    /// Every attribute by its path, for a read by selector ([`ExecutionContextFactory::conf_value`]), made on first use.
    values: std::sync::OnceLock<std::collections::HashMap<String, super::conf_env::ConfValue>>,
    generation: u64,
}

impl ConfState {
    fn new(text: String, generation: u64) -> Self {
        Self {
            text: Arc::from(text),
            cache: std::sync::OnceLock::new(),
            values: std::sync::OnceLock::new(),
            generation,
        }
    }

    fn cache(&self) -> &ConfCache {
        self.cache.get_or_init(|| ConfCache::parse(&self.text))
    }

    fn values(&self) -> &std::collections::HashMap<String, super::conf_env::ConfValue> {
        self.values
            .get_or_init(|| super::conf_env::attribute_values(&self.text))
    }
}

/// How [`ExecutionContextFactory::conf_value`] reads a secret the conf leaves to the seal's store: made there when
/// generated ([`crate::seal::secrets::get`]), or as it is ([`crate::seal::secrets::stored`]).
type StoreRead = fn(&ExecutionContextFactory, &str) -> Result<Option<zeroize::Zeroizing<String>>, Error>;

/// One reading of the running conf ([`ExecutionContextFactory::conf_snapshot`]).
#[derive(Clone)]
pub struct ConfSnapshot {
    state: Arc<ConfState>,
    overlay: Option<Arc<std::collections::HashMap<String, String>>>,
}

impl ConfSnapshot {
    /// The attribute at `selector`, as [`ExecutionContextFactory::conf_value`] reads it from the conf files (a live
    /// override first), untrimmed; `None` when the conf has no such attribute or `selector` is not one. No secret is
    /// read from the seal's store.
    #[must_use]
    pub fn value(&self, selector: &str) -> Option<String> {
        let path = moqui_lib::node::path::AttrPath::parse(selector).ok()?;
        if let Some(value) = self.overlay.as_ref().and_then(|overlay| overlay.get(&path.selector())) {
            return Some(value.clone());
        }
        self.state
            .values()
            .get(&super::conf_env::compare_key(&path))
            .map(|found| found.value.clone())
    }
}

/// State of [`ExecutionContextFactory::conf_derived`] and the conf generation it was built from.
struct DerivedState {
    generation: u64,
    value: Arc<dyn std::any::Any + Send + Sync>,
}

/// The conf state in place when it was asked for, read as its attribute map.
struct ConfGuard(Arc<ConfState>);

impl std::ops::Deref for ConfGuard {
    type Target = ConfCache;

    fn deref(&self) -> &ConfCache {
        self.0.cache()
    }
}

/// The framework component's directory: the component named `framework` (a Java checkout's, on a model-only boot), or
/// the framework directory.
fn framework_component_dir(framework_dir: &Path, components: &[ComponentInfo]) -> PathBuf {
    components
        .iter()
        .find(|component| component.name == "framework")
        .map_or_else(|| framework_dir.to_path_buf(), |component| component.location.clone())
}

fn component_roots(components: &[ComponentInfo]) -> std::collections::HashMap<String, PathBuf> {
    components
        .iter()
        .map(|info| (info.name.clone(), info.location.clone()))
        .collect()
}

/// The instance purpose, once the properties are final, on a line of its own: it decides much of what follows
/// (dev tools, restricted components, HTTPS defaults). A WARN when component discovery, which runs before the
/// component confs merge, chose the components for another purpose.
fn log_instance_purpose(conf: &MNode, overrides: &[super::conf_env::Override], discovered: &str) {
    use super::conf_env::{conf_attribute, PURPOSE};
    let purpose = conf_attribute(conf, PURPOSE);
    let role = conf_attribute(conf, crate::edge::NODE_ROLE);
    let source = overrides
        .iter()
        .find(|applied| applied.applied() && applied.selector.as_deref() == Some(PURPOSE))
        .map_or("the conf", |applied| applied.source.name());
    tracing::info!(
        "Instance purpose {} (from {source}), node role {}",
        if purpose.is_empty() { "unset" } else { &purpose },
        if role.is_empty() { "all" } else { &role }
    );
    if purpose != discovered {
        tracing::warn!(
            "{PURPOSE} is {purpose}, set by a component's conf, but the components were chosen for {}: set it in the \
             runtime conf, runtime/.env or the environment",
            if discovered.is_empty() { "unset" } else { discovered }
        );
    }
}

/// What names the session cookie key in the boot's messages.
const SESSION_COOKIE_KEY: &str = "the session cookie key (session-config cookie-key)";

/// The session cookie's HMAC key as an operator set it (the environment, `runtime/.env`, a conf), checked before it signs
/// anything: one still ending in `CHANGEME`, one that is not standard base64, and one under 32 bytes are refused, so the
/// server does not start with a key someone could guess (SEC-WEB-13). The key boot generates is 32 random bytes. Not set
/// at all passes here; every session then fails until it is.
///
/// # Errors
///
/// Names the property and what is wrong with it, never its value.
pub(super) fn check_session_cookie_key(raw: &str) -> Result<(), Error> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(());
    }
    if raw.ends_with("CHANGEME") {
        return Err(Error::new(format!(
            "{SESSION_COOKIE_KEY} is still CHANGEME: remove it from runtime/.env and the environment for a generated one, \
             or set 32 random bytes in base64"
        )));
    }
    let Ok(decoded) = STANDARD.decode(raw.as_bytes()) else {
        return Err(Error::new(format!("{SESSION_COOKIE_KEY} is not standard base64")));
    };
    if decoded.len() < 32 {
        return Err(Error::new(format!(
            "{SESSION_COOKIE_KEY} is {} bytes; it must be at least 32 random bytes in base64",
            decoded.len()
        )));
    }
    Ok(())
}

/// Whether the property `name` holds a secret: the environment name of a conf attribute that holds one, a name the
/// request log calls a credential's ([`super::identity::secret_parameter`]: a token, a secret, a password), or a name
/// with `pass`, `pw` or `key` in it.
pub(crate) fn property_is_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    super::conf_env::env_name_secret(name)
        || super::identity::secret_parameter(&lower)
        || lower.contains("pass")
        || lower.contains("pw")
        || lower.contains("key")
}

fn ensure_env_readable(path: &Path) -> Result<(), Error> {
    if path.exists() && !path.is_file() {
        Err(Error::new(format!(
            "could not read runtime environment file {}: path is a directory",
            path.display()
        )))
    } else {
        Ok(())
    }
}

impl ExecutionContextFactory {
    /// A context with no database. Tests use it when they only need an entered context.
    #[doc(hidden)]
    pub fn test_context() -> ExecutionContext {
        Self::test_context_with_conf("")
    }

    /// A test context whose conf text is `conf_text`, for example an `artifact-execution-facade`.
    #[doc(hidden)]
    pub fn test_context_with_conf(conf_text: &str) -> ExecutionContext {
        Self::test_context_with(conf_text, crate::service::ServicePools::idle())
    }

    /// A test context whose factory owns `pools`, attached so the scheduler can reach the factory.
    pub(crate) fn test_context_with(conf_text: &str, pools: crate::service::ServicePools) -> ExecutionContext {
        Self::test_context_in(conf_text, pools, PathBuf::from("."))
    }

    /// A test context whose framework directory is `framework_dir`, so framework files resolve.
    #[doc(hidden)]
    pub fn test_context_in(
        conf_text: &str,
        pools: crate::service::ServicePools,
        framework_dir: PathBuf,
    ) -> ExecutionContext {
        Self::test_context_with_components(conf_text, pools, framework_dir, Vec::new())
    }

    /// [`Self::test_context_in`] with `components`, in their load order.
    #[doc(hidden)]
    pub fn test_context_with_components(
        conf_text: &str,
        pools: crate::service::ServicePools,
        framework_dir: PathBuf,
        components: Vec<ComponentInfo>,
    ) -> ExecutionContext {
        // Text a condition binds against a timestamp column is in the session zone, as after a boot.
        moqui_lib::object::set_text_time_zone(crate::l10n::time_zone);
        // The conf's cache-list, when the test gives one, makes the named caches.
        let conf = MNode::parse_text("test", conf_text)
            .ok()
            .filter(|root| root.has_name("moqui-conf"))
            .unwrap_or_else(|| MNode::parse_text("test", "<moqui-conf/>").expect("conf"));
        with_default_screen_outputs(&conf);
        let conf_text = conf.write_string();
        let conf_text = conf_text.as_str();
        let entity = Arc::new(RwLock::new(None));
        let runtime_dir = test_runtime_dir();
        let executor = if pools.is_inline() {
            Executor::Inline
        } else {
            Executor::Threads
        };
        // `component://framework/...` names the framework directory, as boot registers it before the component scan.
        let mut component_dirs = std::collections::HashMap::new();
        if framework_dir != Path::new(".") {
            component_dirs.insert("framework".to_string(), framework_dir.clone());
        }
        for component in &components {
            component_dirs.insert(component.name.clone(), component.location.clone());
        }
        let framework_component_dir = framework_component_dir(&framework_dir, &components);
        let factory = Arc::new(Self {
            runtime_dir: runtime_dir.clone(),
            framework_dir,
            framework_component_dir,
            components: ArcSwap::from_pointee(components),
            resource: ResourceFacade::new(runtime_dir, component_dirs, entity.clone()),
            cache: CacheFacade::from_conf(&conf).expect("cache"),
            conf: ArcSwap::from_pointee(ConfState::new(conf_text.to_string(), 0)),
            test_confs: false,
            derived: std::sync::Mutex::default(),
            tarpit_hits: std::sync::Mutex::default(),
            conf_overlay: RwLock::default(),
            conf_overlaid: AtomicBool::new(false),
            extensions: std::sync::Mutex::new(std::collections::HashMap::new()),
            entity,
            pools,
            requests: crate::service::RequestPool::idle(),
            executor,
            sessions: std::sync::Mutex::new(crate::user::session::SessionTable::new(
                crate::user::session::FlushMode::Eventual,
                Some(crate::user::session::DEFAULT_MAX_LIVE),
            )),
            cluster_heartbeat: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            background: super::background::BackgroundThreads::default(),
            started_millis: jiff::Timestamp::now().as_millisecond(),
            native: crate::native::NativeRegistry::default(),
            native_tools: crate::native::ToolSet::default(),
            seal_keeper: std::sync::OnceLock::new(),
            secrets_in_env: true,
        });
        factory.pools.attach(&factory);
        crate::user::session::install_session_end(&factory);
        crate::watch::cluster::install(&factory);
        crate::live_settings::install(&factory);
        factory.new_context()
    }
}

/// The runtime directory of a test context: `tmp/test-runtime` in the cargo target directory the test binary runs from
/// (the first ancestor of the binary with a `CACHEDIR.TAG`), so what a test writes under `runtime://` is build output
/// that `cargo clean` removes, never files in the crate the test runs in. The system temporary directory when the binary
/// is not in a target directory. Shared by the test processes, as the crate directory was; tests name what they make
/// there with their process id.
fn test_runtime_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let target = std::env::current_exe().ok().and_then(|exe| {
            exe.ancestors()
                .skip(1)
                .find(|dir| dir.join("CACHEDIR.TAG").is_file())
                .map(Path::to_path_buf)
        });
        let dir = match target {
            Some(target) => target.join("tmp").join("test-runtime"),
            None => std::env::temp_dir().join("moqui-test-runtime"),
        };
        if let Err(err) = std::fs::create_dir_all(&dir) {
            tracing::warn!("Could not make the test runtime directory {}: {err}", dir.display());
        }
        dir
    })
    .clone()
}

/// Put the render modes of `MoquiDefaultConf.xml` into a test conf, as a boot merges them, before the test's own
/// `screen-text-output` and `screen-output` entries so one of those still replaces a default of the same type.
fn with_default_screen_outputs(conf: &MNode) {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"
    );
    let defaults = match MNode::parse_file(path) {
        Ok(root) => root.first_named("screen-facade"),
        Err(error) => {
            tracing::warn!("No default render modes for the test conf, {path} did not load: {error}");
            return;
        }
    };
    let Some(defaults) = defaults else {
        return;
    };
    let facade = conf.first_named("screen-facade").unwrap_or_else(|| {
        let facade = MNode::new("screen-facade");
        conf.append_node(facade.clone());
        facade
    });
    let given: Vec<String> = ["screen-text-output", "screen-output"]
        .into_iter()
        .flat_map(|name| facade.children_named(name))
        .filter_map(|output| output.attribute("type"))
        .collect();
    let mut index = 0;
    for name in ["screen-text-output", "screen-output"] {
        for output in defaults.children_named(name) {
            if output.attribute("type").is_some_and(|kind| given.contains(&kind)) {
                continue;
            }
            facade.insert_node(index, output.deep_copy());
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use super::{ExecutionContext, ExecutionContextFactory, ENTERED};

    /// The entered context's factory is `factory`, read through the context's own state.
    fn current_is(factory: &Arc<ExecutionContextFactory>) -> Option<bool> {
        ExecutionContext::with_current(|ec| {
            ec.message().add_error("still alive");
            Arc::ptr_eq(ec.factory(), factory)
        })
    }

    #[test]
    fn forgotten_guard_keeps_the_context_alive() {
        let ctx = ExecutionContextFactory::test_context();
        let factory = Arc::clone(ctx.factory());
        let state = Rc::downgrade(&ctx.state);
        std::mem::forget(ctx.enter());
        drop(ctx);
        // The slot and the leaked guard own handles, so the state was not freed with `ctx`.
        assert!(state.upgrade().is_some());
        assert_eq!(current_is(&factory), Some(true));
        assert!(ExecutionContext::is_entered());
        // Clear this thread's slot. The forgotten guard's own handle stays leaked.
        drop(ENTERED.with(|slot| std::mem::take(&mut *slot.borrow_mut())));
        assert!(!ExecutionContext::is_entered());
        assert_eq!(current_is(&factory), None);
    }

    #[test]
    fn out_of_order_guards_remove_their_own_entries() {
        let a = ExecutionContextFactory::test_context();
        let b = ExecutionContextFactory::test_context();
        let (factory_a, factory_b) = (Arc::clone(a.factory()), Arc::clone(b.factory()));
        let state_a = Rc::downgrade(&a.state);
        let ga = a.enter();
        let gb = b.enter();
        drop(ga);
        drop(a);
        // `a` left the stack with its guard, so its state is gone and `b` is still current.
        assert!(state_a.upgrade().is_none());
        assert_eq!(current_is(&factory_b), Some(true));
        assert_eq!(current_is(&factory_a), Some(false));
        drop(gb);
        assert!(!ExecutionContext::is_entered());
        assert_eq!(current_is(&factory_b), None);
    }

    #[test]
    fn nested_guards_restore_the_outer_context() {
        let a = ExecutionContextFactory::test_context();
        let b = ExecutionContextFactory::test_context();
        let (factory_a, factory_b) = (Arc::clone(a.factory()), Arc::clone(b.factory()));
        {
            let _outer = a.enter();
            {
                let _same = a.enter();
                let _inner = b.enter();
                assert_eq!(current_is(&factory_b), Some(true));
            }
            assert_eq!(current_is(&factory_a), Some(true));
            // A body that enters and leaves another context keeps its own handle.
            let kept = ExecutionContext::with_current(|ec| {
                let _inner = b.enter();
                Arc::ptr_eq(ec.factory(), &factory_a)
            });
            assert_eq!(kept, Some(true));
        }
        assert!(!ExecutionContext::is_entered());
    }

    #[test]
    fn idle_tarpit_keys_are_swept_as_the_map_grows() {
        let context = super::ExecutionContextFactory::test_context();
        let factory = context.factory();
        // Many users each hit once and go away.
        for user in 0..5_000 {
            factory.record_tarpit_hit(&format!("user{user}@AT_SERVICE:svc"), 1_000, 60_000);
        }
        // All still within their window, so all kept; the next sweep comes at twice this many.
        assert_eq!(factory.tarpit_key_count(), 5_000);
        // An hour later every one of them is idle: the sweep at 8192 keys leaves only the new ones.
        let later = 1_000 + 3_600_000;
        for user in 0..3_200 {
            factory.record_tarpit_hit(&format!("late{user}@AT_SERVICE:svc"), later, 60_000);
        }
        assert_eq!(factory.tarpit_key_count(), 3_200);
        assert_eq!(factory.tarpit_times("late3199@AT_SERVICE:svc"), vec![later]);
        assert!(factory.tarpit_times("user0@AT_SERVICE:svc").is_empty());
    }
}
