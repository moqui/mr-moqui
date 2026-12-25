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

//! One entity facade. One [`TransactionManager`] per entity group.

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use moqui_db::dialect::{Dialect, Dialects};
use moqui_db::model::{entity_definition_paths, EntityDefinition, EntityModel};
use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use moqui_lib::object::Value;
use moqui_lib::sync::{lock, read, write};

use super::crypto::{decrypt_with_alts, pass_field_key, CryptConfig, FieldKeys};
use super::find::EntityFind;
use super::load_feed::EcaIndex;
use super::query_rest;
use super::sequence::SequenceBanks;
use super::share::SharedModel;
use super::value::EntityValue;
use crate::transaction::TransactionManager;

/// Flags stored for later hooks. `disable_fk_create` and `dummy_fks` are enforced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntityFlags {
    pub disable_entity_eca: bool,
    pub disable_audit_log: bool,
    pub disable_fk_create: bool,
    pub disable_data_feed: bool,
    pub dummy_fks: bool,
}

/// What a data load switches for its own writes (`disableEntityEca`, `disableAuditLog`, `disableDataFeed`, `dummyFks`,
/// `disableFkCreate`): only on the thread that runs it, as Java keeps them on the loader and the `ExecutionContext`,
/// so a write any other thread makes meanwhile keeps its entity ECA rules, its audit row, its feed and its foreign keys
/// (plans/archive/Security-Review-Medium.md SEC-DAT-83). With `disable_entity_eca` the `UserSecurityChecks` rules still run
/// ([`super::load_feed::is_security_check`]); the facade's own flags ([`EntityFacade::shared_flags`]) turn off all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WriteSwitches {
    /// Trusted snapshot inserts keep source stamps, including unknown dates, and a field the source left empty gets no
    /// default.
    pub preserve_source_stamps: bool,
    /// An update keeps the row's stored stamp: a trusted snapshot's deferred link completes the original insert. Set
    /// for that update alone, never for a load; an entity with optimistic locking still advances its stamp.
    pub keep_update_stamps: bool,
    pub disable_entity_eca: bool,
    pub disable_audit_log: bool,
    pub disable_data_feed: bool,
    /// A create inserts a dummy row for a missing related row ([`super::fk`]).
    pub dummy_fks: bool,
    /// Foreign keys are neither checked on create nor created with tables.
    pub disable_fk_create: bool,
}

thread_local! {
    static THREAD_SWITCHES: std::cell::Cell<WriteSwitches> = const {
        std::cell::Cell::new(WriteSwitches {
            preserve_source_stamps: false,
            keep_update_stamps: false,
            disable_entity_eca: false,
            disable_audit_log: false,
            disable_data_feed: false,
            dummy_fks: false,
            disable_fk_create: false,
        })
    };
}

impl WriteSwitches {
    /// The switches the loads running on this thread turned off.
    #[must_use]
    pub fn current() -> Self {
        THREAD_SWITCHES.with(std::cell::Cell::get)
    }

    /// Turn these off, with what is off already, for this thread until the scope drops, which puts back what was set
    /// before: a load inside another, an error or a panic leaves the switches as they were.
    #[must_use = "the switches are back on when the scope drops"]
    pub fn enter(self) -> WriteSwitchScope {
        let before = Self::current();
        THREAD_SWITCHES.with(|slot| {
            slot.set(Self {
                preserve_source_stamps: before.preserve_source_stamps || self.preserve_source_stamps,
                keep_update_stamps: before.keep_update_stamps || self.keep_update_stamps,
                disable_entity_eca: before.disable_entity_eca || self.disable_entity_eca,
                disable_audit_log: before.disable_audit_log || self.disable_audit_log,
                disable_data_feed: before.disable_data_feed || self.disable_data_feed,
                dummy_fks: before.dummy_fks || self.dummy_fks,
                disable_fk_create: before.disable_fk_create || self.disable_fk_create,
            });
        });
        WriteSwitchScope {
            before,
            _not_send: std::marker::PhantomData,
        }
    }
}

/// While alive, this thread's [`WriteSwitches`] are those of [`WriteSwitches::enter`]; dropped, those before it.
pub struct WriteSwitchScope {
    before: WriteSwitches,
    // the switches are this thread's: the scope ends on it
    _not_send: std::marker::PhantomData<*const ()>,
}

impl Drop for WriteSwitchScope {
    fn drop(&mut self) {
        let before = self.before;
        THREAD_SWITCHES.with(|slot| slot.set(before));
    }
}

/// One entity group: a dialect name and the transaction manager the host registered.
pub struct EntityGroup {
    name: String,
    dialect_name: String,
    transactions: TransactionManager,
    snapshot_reads: bool,
}

impl EntityGroup {
    pub fn new(name: impl Into<String>, dialect_name: impl Into<String>, transactions: TransactionManager) -> Self {
        Self {
            name: name.into(),
            dialect_name: dialect_name.into(),
            transactions,
            snapshot_reads: false,
        }
    }

    /// The datasource's transactions read one snapshot from their first statement (REPEATABLE READ or SERIALIZABLE,
    /// and MySQL's InnoDB with no level set), so a find in a transaction may not see what was committed before it
    /// began. Its finds are then not stored in the shared entity cache.
    #[must_use]
    pub fn with_snapshot_reads(mut self, on: bool) -> Self {
        self.snapshot_reads = on;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn dialect_name(&self) -> &str {
        &self.dialect_name
    }

    pub fn transactions(&self) -> &TransactionManager {
        &self.transactions
    }
}

pub(crate) struct GroupRuntime {
    pub(crate) dialect: Dialect,
    pub(crate) transactions: TransactionManager,
    /// See [`EntityGroup::with_snapshot_reads`].
    pub(crate) snapshot_reads: bool,
}

pub(crate) struct Inner {
    pub(crate) model: SharedModel,
    pub(crate) framework_dir: std::path::PathBuf,
    /// The `entity` directories of the components, after the framework's: definitions and `*.eecas.xml`.
    /// Set again by [`EntityFacade::relink`] when a component's `entity` directory appears (a site's first entity file).
    pub(crate) component_entity_dirs: RwLock<Vec<std::path::PathBuf>>,
    pub(crate) default_group: String,
    pub(crate) groups: HashMap<String, GroupRuntime>,
    /// The OTel `db.system.name` the groups share, for SQL spans and metrics; `None` when they differ.
    pub(crate) db_system: Option<Arc<str>>,
    pub(crate) banks: SequenceBanks,
    /// `entity-facade` `sequenced-id-prefix`, in front of every id a sequence bank issues.
    pub(crate) sequenced_id_prefix: Option<String>,
    /// Each `<datasource>` group and its `sequence-primary-use-uuid`.
    pub(crate) datasource_uuid: HashMap<String, bool>,
    /// `<load-entity location>` files of the conf that are not in an `entity` directory; their entities are in the
    /// model and their `*.eecas.xml` rules with the directories'.
    pub(crate) entity_files: Vec<std::path::PathBuf>,
    /// See [`super::cache::screen_config_generation`].
    pub(crate) screen_config_generation: AtomicU64,
    /// See [`super::cache::custom_field_generation`].
    pub(crate) custom_field_generation: AtomicU64,
    /// See [`super::cache::feed_definition_generation`].
    pub(crate) feed_definition_generation: AtomicU64,
    /// See [`super::cache::localized_generation`].
    pub(crate) localized_generation: AtomicU64,
    /// Entity ECA rules, read from the `*.eecas.xml` files on first use. See `load_feed::match_rules_with`.
    pub(crate) eca_rules: RwLock<Option<Arc<EcaIndex>>>,
    pub(crate) flags: RwLock<EntityFlags>,
    pub(crate) db_ready: AtomicBool,
    locale: RwLock<String>,
    crypt: RwLock<Option<(CryptConfig, Vec<CryptConfig>)>>,
    /// Where the field data keys come from when a keyring holds them ([`FieldKeySource`]); none gives the keys of the
    /// crypt pass.
    field_key_source: RwLock<Option<Arc<dyn FieldKeySource>>>,
    /// The field data keys loaded, until the crypt pass or the source changes or the source says they are gone.
    field_keys: RwLock<Option<Arc<FieldKeys>>>,
    /// `entity-facade` `crypt-read-plain`: stored text of an encrypted field that is not ciphertext reads as its value.
    crypt_read_plain: AtomicBool,
    /// `entity-facade` `crypt-read-java`: a value in a format of Moqui Java is read ([`EntityFacade::java_plain`]).
    crypt_read_java: AtomicBool,
    /// Where each entity's "v2 only" mark is kept (the seal's file), when one is set ([`super::rewrap::V2OnlyStore`]).
    v2_only: RwLock<Option<Arc<dyn super::rewrap::V2OnlyStore>>>,
    /// Where each read of an encrypted field is logged, when the framework set a log ([`super::decrypt_log`]).
    decrypt_log: RwLock<Option<Arc<dyn super::decrypt_log::DecryptLog>>>,
    sim_tx: RwLock<Option<TransactionManager>>,
    /// Starts the overlay cluster on the first `enter_sim`. The mutex also serializes that start.
    sim_starter: Mutex<Option<SimStarter>>,
    /// Read for a lookup ([`EntityFacade::with_slot_read`]), written to change a slot; finds on several threads read
    /// the same slots several times a call, which one mutex made them take in turn.
    slots: RwLock<HashMap<TypeId, Box<dyn Any + Send + Sync>>>,
    /// What is known of the tables, and the groups' DDL settings.
    pub(crate) tables: super::meta::TableState,
    /// Definitions built at runtime, consulted when the file model has no such name. See [`super::derived`].
    pub(crate) derived: super::derived::DerivedDefinitions,
    /// The records the open browser tabs show. See [`super::watch`].
    watches: Arc<super::watch::Watches>,
}

/// Why a value in a format of Moqui Java is not read by default (`entity-facade` `crypt-read-java`), and what to do.
pub const JAVA_FORMAT_REFUSED: &str =
    "the value is not in the v2 format, and a value in a format of Moqui Java is not read \
    here: for a migration set entity-facade@crypt-read-java to true, restart, run \
    org.moqui.impl.EntityServices.rewrap#EncryptedFields, then set it back to false";

/// Starts the sim overlay and answers its pool. See [`EntityFacade::set_sim_starter`].
pub type SimStarter = Box<dyn Fn() -> Result<TransactionManager, Error> + Send + Sync>;

/// Entity facade shared by the factory. Clone shares the model, banks, and pools.
#[derive(Clone)]
pub struct EntityFacade {
    pub(crate) inner: Arc<Inner>,
}

impl std::fmt::Debug for EntityFacade {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("EntityFacade").finish_non_exhaustive()
    }
}

/// [`EntityFacade::downgrade`].
#[derive(Clone)]
pub struct WeakEntityFacade(std::sync::Weak<Inner>);

impl WeakEntityFacade {
    /// The facade, while it lives.
    #[must_use]
    pub fn upgrade(&self) -> Option<EntityFacade> {
        self.0.upgrade().map(|inner| EntityFacade { inner })
    }
}

impl EntityFacade {
    /// Open the framework model over one driver. Every name in `groups` shares one transaction
    /// manager; the first is the default group. Reads `conf/MoquiDefaultConf.xml` for the
    /// transaction and field-encryption settings.
    ///
    /// The server opens `transactional` alone; the browser puts `logging` on the same database.
    ///
    /// # Errors
    ///
    /// Returns an error when the conf or the entity model cannot be read, `dialect` is not
    /// defined, or `groups` is empty.
    pub fn open_with_driver(
        framework_dir: &Path,
        driver: Arc<dyn crate::driver::DbDriver>,
        pool: crate::transaction::PoolConfig,
        dialect: &str,
        groups: &[&str],
    ) -> Result<Self, Error> {
        Self::open_with_driver_components(framework_dir, &[], driver, pool, dialect, groups)
    }

    /// [`Self::open_with_driver`] with the `entity` directories of the components: their entities,
    /// `extend-entity` elements, and entity ECA rules join the framework's.
    ///
    /// # Errors
    ///
    /// Returns an error when the conf or the entity model cannot be read, `dialect` is not
    /// defined, or `groups` is empty.
    pub fn open_with_driver_components(
        framework_dir: &Path,
        component_entity_dirs: &[std::path::PathBuf],
        driver: Arc<dyn crate::driver::DbDriver>,
        pool: crate::transaction::PoolConfig,
        dialect: &str,
        groups: &[&str],
    ) -> Result<Self, Error> {
        let Some(default_group) = groups.first() else {
            return Err(Error::new("open_with_driver needs at least one entity group"));
        };
        let transactions = TransactionManager::new(driver, pool)?;
        let conf = MNode::parse_file(framework_dir.join("conf/MoquiDefaultConf.xml"))?;
        transactions.configure_from_conf(&conf)?;
        let groups = groups
            .iter()
            .map(|group| EntityGroup::new(*group, dialect, transactions.clone()))
            .collect();
        let facade = Self::open_components(framework_dir, component_entity_dirs, default_group, groups)?;
        facade.crypt_from_conf(&conf)?;
        Ok(facade)
    }

    /// Load the framework entity model and attach one transaction manager per group.
    pub fn open(framework_dir: &Path, default_group: &str, groups: Vec<EntityGroup>) -> Result<Self, Error> {
        Self::open_components(framework_dir, &[], default_group, groups)
    }

    /// [`Self::open`] with the `entity` directories of the components after the framework's.
    pub fn open_components(
        framework_dir: &Path,
        component_entity_dirs: &[std::path::PathBuf],
        default_group: &str,
        groups: Vec<EntityGroup>,
    ) -> Result<Self, Error> {
        let conf = MNode::parse_file(framework_dir.join("conf/MoquiDefaultConf.xml"))?;
        Self::open_components_with_conf(framework_dir, component_entity_dirs, default_group, groups, &conf)
    }

    /// Load with the runtime's merged configuration, including database name replacements
    /// and the Rust SQL naming compatibility switch.
    pub fn open_components_with_conf(
        framework_dir: &Path,
        component_entity_dirs: &[std::path::PathBuf],
        default_group: &str,
        groups: Vec<EntityGroup>,
        conf: &MNode,
    ) -> Result<Self, Error> {
        Self::open_with_loader(
            framework_dir,
            component_entity_dirs,
            default_group,
            groups,
            conf,
            |paths| EntityModel::load_paths(conf, paths).map(Arc::new),
        )
    }

    pub(crate) fn open_with_loader(
        framework_dir: &Path,
        component_entity_dirs: &[std::path::PathBuf],
        default_group: &str,
        groups: Vec<EntityGroup>,
        conf: &MNode,
        load: impl FnOnce(&[&Path]) -> Result<Arc<EntityModel>, Error>,
    ) -> Result<Self, Error> {
        if groups.is_empty() {
            return Err(Error::new("entity facade needs a transaction manager"));
        }
        let started = std::time::Instant::now();
        let framework_entities = framework_entity_dirs(framework_dir);
        let entity_files = load_entity_files(conf, framework_dir, component_entity_dirs);
        // As Java: the conf's `load-entity` files, then the components' `entity` directories. The framework's own
        // `load-entity` files are its directory, read first.
        let mut directories: Vec<&Path> = framework_entities.iter().map(std::path::PathBuf::as_path).collect();
        directories.extend(entity_files.iter().map(std::path::PathBuf::as_path));
        directories.extend(component_entity_dirs.iter().map(std::path::PathBuf::as_path));
        tracing::info!(
            "Loading entity definitions from {}",
            directories
                .iter()
                .map(|dir| dir.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
        let model = load(&directories)?;
        let dialects = Dialects::load(conf)?;
        let all = model.entities();
        let views = all.iter().filter(|entity| entity.is_view).count();
        tracing::info!(
            "Loaded {} entity definitions ({} view-entities) in {}ms",
            all.len(),
            views,
            started.elapsed().as_millis()
        );
        let reverses: usize = all
            .iter()
            .map(|entity| entity.relationships.iter().filter(|rel| rel.is_auto_reverse).count())
            .sum();
        tracing::info!("Created {reverses} automatic reverse relationships");
        let mut runtimes = HashMap::new();
        for group in groups {
            if runtimes.contains_key(&group.name) {
                return Err(Error::new(format!("entity group {} is duplicated", group.name)));
            }
            let dialect = dialects
                .get(&group.dialect_name)
                .cloned()
                .ok_or_else(|| Error::new(format!("no database named {}", group.dialect_name)))?;
            runtimes.insert(
                group.name,
                GroupRuntime {
                    dialect,
                    transactions: group.transactions,
                    snapshot_reads: group.snapshot_reads,
                },
            );
        }
        link_groups(default_group, &runtimes);
        let db_system = {
            let mut names = runtimes.values().map(|group| group.dialect.name.as_str());
            let first = names.next();
            first
                .filter(|first| names.all(|name| name == *first))
                .map(|name| Arc::from(if name == "postgres" { "postgresql" } else { name }))
        };
        // read before the model is kept, so a profile that cannot be stored stops the start with its reason
        let embedding_profiles = super::vector::profiles_from_conf(conf.first_named("entity-facade").as_ref())?;
        let watches = Arc::new(super::watch::Watches::default());
        watches.configure(conf);
        let facade = Self {
            inner: Arc::new(Inner {
                model: SharedModel::new(model, conf.write_string()),
                framework_dir: framework_dir.to_path_buf(),
                component_entity_dirs: RwLock::new(component_entity_dirs.to_vec()),
                default_group: default_group.to_string(),
                groups: runtimes,
                db_system,
                banks: SequenceBanks::default(),
                sequenced_id_prefix: sequenced_id_prefix(conf),
                datasource_uuid: datasource_uuid(conf),
                entity_files,
                screen_config_generation: AtomicU64::new(0),
                custom_field_generation: AtomicU64::new(0),
                feed_definition_generation: AtomicU64::new(0),
                localized_generation: AtomicU64::new(0),
                eca_rules: RwLock::new(None),
                flags: RwLock::new(EntityFlags::default()),
                db_ready: AtomicBool::new(false),
                locale: RwLock::new("en".to_string()),
                crypt: RwLock::new(None),
                field_key_source: RwLock::new(None),
                field_keys: RwLock::new(None),
                crypt_read_plain: AtomicBool::new(false),
                crypt_read_java: AtomicBool::new(false),
                v2_only: RwLock::new(None),
                decrypt_log: RwLock::new(None),
                sim_starter: Mutex::new(None),
                sim_tx: RwLock::new(None),
                slots: RwLock::new(HashMap::new()),
                tables: super::meta::TableState::default(),
                derived: super::derived::DerivedDefinitions::default(),
                watches,
            }),
        };
        facade.set_embedding_profiles(embedding_profiles);
        Ok(facade)
    }

    /// The framework directory this facade was opened from.
    pub fn framework_dir(&self) -> &Path {
        &self.inner.framework_dir
    }

    /// Every `entity` directory of the model: the framework's, then each component's.
    pub fn entity_dirs(&self) -> Vec<std::path::PathBuf> {
        let mut out = framework_entity_dirs(&self.inner.framework_dir);
        out.extend(read(&self.inner.component_entity_dirs).iter().cloned());
        out
    }

    /// The conf's `<load-entity>` files outside the `entity` directories, read after the framework's directory.
    pub fn entity_files(&self) -> &[std::path::PathBuf] {
        &self.inner.entity_files
    }

    /// Where the model was read, in order: the framework's `entity` directory, the conf's `load-entity` files, then
    /// each component's `entity` directory.
    pub(crate) fn model_paths(&self) -> Vec<std::path::PathBuf> {
        let mut out = framework_entity_dirs(&self.inner.framework_dir);
        out.extend(self.inner.entity_files.iter().cloned());
        out.extend(read(&self.inner.component_entity_dirs).iter().cloned());
        out
    }

    /// Set the components' `entity` directories the model is read from, before a [`Self::relink`]: a component whose
    /// directory appeared since the start (its first entity file) is read too.
    pub fn set_component_entity_dirs(&self, dirs: Vec<std::path::PathBuf>) {
        *write(&self.inner.component_entity_dirs) = dirs;
    }

    /// Whether the datasource of `group` (the default group's when it has none) says `sequence-primary-use-uuid`, as
    /// Java's `EntityInfo` reads it with the entity's own attribute.
    pub(crate) fn datasource_uses_uuid(&self, group: Option<&str>) -> bool {
        let uuid = &self.inner.datasource_uuid;
        let default_group = self.inner.default_group.as_str();
        uuid.get(group.unwrap_or(default_group))
            .or_else(|| uuid.get(default_group))
            .copied()
            .unwrap_or(false)
    }

    /// Hook-module state. `init` runs once per `T`. Do not call `with_slot` or [`Self::with_slot_read`] from `body`.
    pub fn with_slot<T, R>(&self, init: impl FnOnce() -> T, body: impl FnOnce(&mut T) -> R) -> R
    where
        T: Any + Send + Sync + 'static,
    {
        let mut slots = write(&self.inner.slots);
        let entry = slots.entry(TypeId::of::<T>()).or_insert_with(|| Box::new(init()));
        let value = entry.downcast_mut::<T>().expect("slot type matches its TypeId");
        body(value)
    }

    /// Drop the slot of `T`, so its next use starts it again: a cache read from the entity model, when the model is
    /// swapped (plans/archive/design-dev-aide.md F5).
    pub(crate) fn drop_slot<T: Any + Send + Sync + 'static>(&self) {
        write(&self.inner.slots).remove(&TypeId::of::<T>());
    }

    /// [`Self::with_slot`] for a lookup: `body` reads the slot alongside other threads reading it. `init` runs once
    /// per `T`, as there. Do not call either from `body`.
    pub fn with_slot_read<T, R>(&self, init: impl FnOnce() -> T, body: impl FnOnce(&T) -> R) -> R
    where
        T: Any + Send + Sync + 'static,
    {
        {
            let slots = read(&self.inner.slots);
            if let Some(entry) = slots.get(&TypeId::of::<T>()) {
                return body(entry.downcast_ref::<T>().expect("slot type matches its TypeId"));
            }
        }
        let mut slots = write(&self.inner.slots);
        let entry = slots.entry(TypeId::of::<T>()).or_insert_with(|| Box::new(init()));
        body(entry.downcast_ref::<T>().expect("slot type matches its TypeId"))
    }

    /// True while sim mode should keep writes off the main schema on this thread. The cache module
    /// sets this on `enter_sim`; tests set it without a schema. Another thread's sim does not show here.
    pub fn set_sim_active(&self, value: bool) {
        super::cache::set_sim_flag(value);
    }

    /// The merged conf a relink parses and the data locations read from now on: a conf reload replaced it
    /// (plans/archive/Component-Deploy.md, Phase 1), so a component loaded live has its `load-data` entries seen. The
    /// `load-entity` files stay the ones the facade opened with: a new `load-entity` entry waits for a restart.
    pub fn replace_conf_text(&self, text: &str) {
        self.inner.model.replace_conf_text(text);
        match MNode::parse_text("the merged conf", text) {
            Ok(conf) => self.inner.watches.configure(&conf),
            Err(err) => tracing::error!(error = %err, "The entity watch keeps its settings: the conf does not parse"),
        }
    }

    /// The registry of the records the open browser tabs show ([`super::watch`]).
    #[must_use]
    pub fn watches(&self) -> &Arc<super::watch::Watches> {
        &self.inner.watches
    }

    pub fn sim_active(&self) -> bool {
        super::cache::sim_flag()
    }

    /// Overlay pool for sim mode. `None` with no starter means sim cannot be entered.
    pub fn set_sim_transactions(&self, transactions: Option<TransactionManager>) {
        if let Some(overlay) = &transactions {
            overlay.set_overlay();
        }
        let mut slot = write(&self.inner.sim_tx);
        *slot = transactions;
    }

    pub fn sim_transactions(&self) -> Option<TransactionManager> {
        read(&self.inner.sim_tx).clone()
    }

    /// Whether this process can enter a sim: it has the overlay pool, or a starter for it.
    pub fn sim_available(&self) -> bool {
        self.sim_transactions().is_some() || lock(&self.inner.sim_starter).is_some()
    }

    /// The host's start of the overlay cluster, run once by the first `enter_sim` that finds no
    /// overlay pool. Core does not start a cluster itself.
    pub fn set_sim_starter(&self, starter: Option<SimStarter>) {
        *lock(&self.inner.sim_starter) = starter;
    }

    /// The overlay pool, started through the starter when there is none yet. A failed start is
    /// returned and tried again on the next call.
    pub(crate) fn sim_transactions_or_start(&self) -> Result<TransactionManager, Error> {
        if let Some(sim) = self.sim_transactions() {
            return Ok(sim);
        }
        let starter = lock(&self.inner.sim_starter);
        if let Some(sim) = self.sim_transactions() {
            return Ok(sim);
        }
        let Some(start) = starter.as_ref() else {
            return Err(Error::new("sim transactions are not configured"));
        };
        let sim = start()?;
        self.set_sim_transactions(Some(sim.clone()));
        Ok(sim)
    }

    pub fn set_locale(&self, locale: impl Into<String>) {
        let mut slot = write(&self.inner.locale);
        *slot = locale.into();
    }

    pub fn locale(&self) -> String {
        read(&self.inner.locale).clone()
    }

    /// The database system of the default group (`db.system.name`), when known.
    #[must_use]
    pub fn db_system(&self) -> Option<Arc<str>> {
        self.inner.db_system.clone()
    }

    /// Primary field cipher plus decrypt-only alternates. `None` until the caller sets them.
    pub fn set_crypt(&self, primary: CryptConfig, alts: Vec<CryptConfig>) {
        let mut slot = write(&self.inner.crypt);
        *slot = Some((primary, alts));
        drop(slot);
        self.clear_field_keys();
    }

    /// Take the field data keys from `source` (a keyring under the seal, plans/archive/Sealed-Secrets.md §3.1) from now on.
    pub fn set_field_key_source(&self, source: Arc<dyn FieldKeySource>) {
        *write(&self.inner.field_key_source) = Some(source);
        self.clear_field_keys();
    }

    /// Log each read of an encrypted field to `log` from now on (plans/archive/Sealed-Secrets.md §3.10, A decrypt log).
    pub fn set_decrypt_log(&self, log: Arc<dyn super::decrypt_log::DecryptLog>) {
        *write(&self.inner.decrypt_log) = Some(log);
    }

    pub(crate) fn decrypt_log(&self) -> Option<Arc<dyn super::decrypt_log::DecryptLog>> {
        read(&self.inner.decrypt_log).clone()
    }

    /// Keep each entity's "v2 only" mark in `store` from now on (plans/archive/Sealed-Secrets.md §3.2, No fallback).
    pub fn set_v2_only_store(&self, store: Arc<dyn super::rewrap::V2OnlyStore>) {
        *write(&self.inner.v2_only) = Some(store);
    }

    /// Whether `entity` (a full name) is marked "v2 only": a value of its encrypted fields that is not `v2` is refused.
    /// None is with no store set.
    pub fn is_v2_only(&self, entity: &str) -> bool {
        read(&self.inner.v2_only)
            .as_ref()
            .is_some_and(|store| store.is_v2_only(entity))
    }

    /// Mark `entity` "v2 only"; with no store set, nothing is kept.
    ///
    /// # Errors
    ///
    /// The store cannot keep the mark.
    pub fn mark_v2_only(&self, entity: &str) -> Result<(), Error> {
        let store = read(&self.inner.v2_only).clone();
        match store {
            Some(store) => store.mark_v2_only(entity),
            None => Ok(()),
        }
    }

    /// Whether a data load may write the keyring row `row` ([`FieldKeySource::check_key_row`]); any, with no key
    /// source, and one that is here already with the same key: a server keeps the rows of another seal it was given,
    /// and its own snapshots have them.
    pub(crate) fn check_key_row(&self, row: &super::value::EntityValue) -> Result<(), Error> {
        let source = read(&self.inner.field_key_source).clone();
        source.map_or(Ok(()), |source| {
            source
                .check_key_row(row)
                .or_else(|refused| if self.has_key_row(row)? { Ok(()) } else { Err(refused) })
        })
    }

    /// Whether the keyring row `row` is in the database as it is given, but for what is no part of the key: its dates
    /// and its count of writes.
    fn has_key_row(&self, row: &super::value::EntityValue) -> Result<bool, Error> {
        const KEY: [&str; 7] = [
            "purpose",
            "generation",
            "stateCode",
            "wrappedKey",
            "verifyUntilMillis",
            "previousUntilMillis",
            "floorGeneration",
        ];
        let text = |row: &super::value::EntityValue, name: &str| {
            row.get(name)
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default()
        };
        let here = self
            .find(super::data_writer::KEYRING_ENTITY)?
            .eq("secretKeyringId", Value::string(text(row, "secretKeyringId")))
            .use_cache(false)
            .one()?;
        Ok(here.is_some_and(|here| KEY.iter().all(|name| text(&here, name) == text(row, name))))
    }

    /// Whether a key source is set ([`Self::set_field_key_source`]).
    pub fn has_field_key_source(&self) -> bool {
        read(&self.inner.field_key_source).is_some()
    }

    /// Drop the field data keys loaded, so the next encrypt or decrypt loads them again (a seal, a rotation).
    pub fn clear_field_keys(&self) {
        *write(&self.inner.field_keys) = None;
    }

    /// The field data keys: the key source's when one is set and gives keys, else the crypt pass's, with each
    /// alternate's pass as a version that only decrypts. `None` when no crypt pass is set and no source gives keys,
    /// which leaves field encryption off.
    ///
    /// The keys held stay in use while the source reads newer ones, and when it cannot read them for now
    /// ([`FieldKeysError::Unavailable`]): a database that does not answer once does not make every field unreadable.
    /// They are dropped when the source refuses ([`FieldKeysError::Refused`]).
    ///
    /// # Errors
    ///
    /// The source refuses its keys (sealed, a keyring row that does not open), or cannot read them while none are held,
    /// or the crypt pass was refused.
    pub fn field_keys(&self) -> Result<Option<Arc<FieldKeys>>, Error> {
        let source = read(&self.inner.field_key_source).clone();
        let held = read(&self.inner.field_keys).clone();
        if held.is_some() && source.as_ref().is_none_or(|source| source.still_held()) {
            return Ok(held);
        }
        let pass_keys = self.pass_field_keys()?;
        let given = match &source {
            Some(source) => match source.field_keys(self, &pass_keys) {
                Ok(given) => given,
                Err(FieldKeysError::Unavailable(err)) if held.is_some() => {
                    tracing::warn!(error = %err, "The field keys could not be read again now: the ones held stay in use");
                    return Ok(held);
                }
                Err(FieldKeysError::Unavailable(err)) => return Err(err),
                Err(FieldKeysError::Refused(err)) => {
                    self.clear_field_keys();
                    return Err(err);
                }
            },
            None => None,
        };
        let loaded = match given {
            Some(keys) => Some(keys),
            None => keys_of(pass_keys)?,
        };
        let Some(keys) = loaded else {
            return Ok(None);
        };
        let keys = Arc::new(keys);
        *write(&self.inner.field_keys) = Some(Arc::clone(&keys));
        Ok(Some(keys))
    }

    /// The field data key of the crypt pass and of each alternate's pass, the crypt pass first; none with no crypt pass.
    /// A refused crypt pass is an error.
    fn pass_field_keys(&self) -> Result<Vec<(String, moqui_vault::keys::Key32)>, Error> {
        let Some((primary, alts)) = self.crypt() else {
            return Ok(Vec::new());
        };
        let mut out = vec![pass_field_key(&primary.pass)?];
        for alt in &alts {
            if let Ok(key) = pass_field_key(&alt.pass) {
                if !out.iter().any(|(id, _)| *id == key.0) {
                    out.push(key);
                }
            }
        }
        Ok(out)
    }

    /// Install the cipher from `entity-facade` and its `decrypt-alt` children, `crypt-read-plain` and
    /// `crypt-read-java`. A `decrypt-alt`
    /// with no `crypt-pass` takes the `entity-facade`'s, and one with `old="true"` its `crypt-pass-old`
    /// (plans/archive/Conf-Paths.md §6.6); one whose pass is empty is left out.
    ///
    /// Attributes expand through [`moqui_lib::env`]. An empty `crypt-pass` is refused while an entity has an
    /// `encrypt="true"` field, since those fields would be stored as plaintext (plans/archive/Sealed-Secrets.md S9); with no
    /// such field it leaves encryption off.
    ///
    /// # Errors
    ///
    /// Returns an error naming the first encrypted field when `crypt-pass` is empty, and when a cipher's settings
    /// cannot be read.
    pub fn crypt_from_conf(&self, conf: &MNode) -> Result<(), Error> {
        let facade = if conf.has_name("entity-facade") {
            conf.clone()
        } else {
            conf.first_named("entity-facade")
                .ok_or_else(|| Error::new("conf has no entity-facade"))?
        };
        let read_plain = facade.attribute("crypt-read-plain").unwrap_or_default();
        self.set_crypt_read_plain(read_plain.trim() == "true");
        let read_java = facade.attribute("crypt-read-java").unwrap_or_default();
        self.set_crypt_read_java(read_java.trim() == "true");
        let pass = facade.attribute("crypt-pass").unwrap_or_default();
        if pass.is_empty() {
            return match self.first_encrypted_field() {
                Some(field) => Err(Error::new(format!(
                    "entity-facade@crypt-pass is empty while {field} has encrypt=\"true\": its values would be stored \
                     as plaintext; leave crypt-pass at CHANGEME for a generated pass, or set one"
                ))),
                None => Ok(()),
            };
        }
        let old_pass = facade.attribute("crypt-pass-old").unwrap_or_default();
        let primary = crypt_config_from(&facade, pass.clone())?;
        let mut alts = Vec::new();
        for child in facade.named_iter("decrypt-alt") {
            let alt_pass = match child.attribute("crypt-pass") {
                Some(own) => own,
                None if child.attribute_is("old", "true") => old_pass.clone(),
                None => pass.clone(),
            };
            if alt_pass.is_empty() {
                continue;
            }
            // An alternate still at the public sentinel decrypts nothing a real install wrote, and would read as valid a
            // value a writer of the database sealed under that public pass (plans/archive/Sealed-Secrets.md S1); one that is the
            // crypt pass itself (a development install's) is kept.
            if alt_pass.ends_with("CHANGEME") && alt_pass != pass {
                tracing::debug!("decrypt-alt left out: its pass is the public CHANGEME sentinel");
                continue;
            }
            alts.push(crypt_config_from(&child, alt_pass)?);
        }
        self.set_crypt(primary, alts);
        Ok(())
    }

    /// `entity.field` of the first `encrypt="true"` field of an entity (not a view) in the model, if any.
    fn first_encrypted_field(&self) -> Option<String> {
        self.with_model(|model| {
            model
                .entities()
                .iter()
                .filter(|entity| !entity.is_view)
                .find_map(|entity| {
                    entity
                        .fields
                        .iter()
                        .find(|field| field.encrypt)
                        .map(|field| format!("{}.{}", entity.full_name, field.name))
                })
        })
    }

    pub fn crypt(&self) -> Option<(CryptConfig, Vec<CryptConfig>)> {
        read(&self.inner.crypt).clone()
    }

    /// Whether a crypt pass is set.
    pub(crate) fn has_crypt(&self) -> bool {
        read(&self.inner.crypt).is_some()
    }

    /// Read stored text of an encrypted field that is not ciphertext as its value, each read logged: for a migration of
    /// values stored before their field was encrypted (`entity-facade` `crypt-read-plain`). Off, such text reads as
    /// [`super::field_rw::decrypt_failed`], so a writer of the database cannot set a secret field to a value of their
    /// choice (SEC-DAT-10).
    pub fn set_crypt_read_plain(&self, read_plain: bool) {
        self.inner.crypt_read_plain.store(read_plain, Ordering::Release);
    }

    pub fn crypt_read_plain(&self) -> bool {
        self.inner.crypt_read_plain.load(Ordering::Acquire)
    }

    /// Read values in the formats of Moqui Java (AES-128-CBC and DES-CBC, with no MAC), for a migration until the rewrap
    /// has moved them (`entity-facade` `crypt-read-java`). Off, one reads as [`super::field_rw::decrypt_failed`], with an
    /// error naming the setting, and a write refuses that. The alternates stay installed either way: their passes also
    /// give the keys of `v2` values written under an earlier crypt pass ([`Self::field_keys`]).
    pub fn set_crypt_read_java(&self, read_java: bool) {
        self.inner.crypt_read_java.store(read_java, Ordering::Release);
    }

    pub fn crypt_read_java(&self) -> bool {
        self.inner.crypt_read_java.load(Ordering::Acquire)
    }

    /// The text of `stored`, a value in a format of Moqui Java, under the crypt pass or an alternate: the one way a
    /// stored value of those formats is opened.
    ///
    /// # Errors
    ///
    /// [`JAVA_FORMAT_REFUSED`] while `crypt-read-java` is off, no crypt pass, or a value that does not open.
    pub(crate) fn java_plain(&self, stored: &str) -> Result<String, Error> {
        if !self.crypt_read_java() {
            return Err(Error::new(JAVA_FORMAT_REFUSED));
        }
        let Some((primary, alts)) = self.crypt() else {
            return Err(Error::new(
                "the value is in a format of Moqui Java and there is no crypt pass to read it",
            ));
        };
        decrypt_with_alts(stored, &primary, &alts)
    }

    /// The facade's flags, with the switches of the loads running on this thread ([`WriteSwitches::enter`]) added.
    pub fn flags(&self) -> EntityFlags {
        let mut flags = self.shared_flags();
        let thread = WriteSwitches::current();
        flags.disable_entity_eca |= thread.disable_entity_eca;
        flags.disable_audit_log |= thread.disable_audit_log;
        flags.disable_data_feed |= thread.disable_data_feed;
        flags.dummy_fks |= thread.dummy_fks;
        flags.disable_fk_create |= thread.disable_fk_create;
        flags
    }

    /// The facade's own flags, which every thread sees (a boot or a seed load sets them), without this thread's load
    /// switches.
    pub fn shared_flags(&self) -> EntityFlags {
        *read(&self.inner.flags)
    }

    pub fn set_disable_entity_eca(&self, value: bool) {
        self.edit_flags(|flags| flags.disable_entity_eca = value);
    }

    pub fn set_disable_audit_log(&self, value: bool) {
        self.edit_flags(|flags| flags.disable_audit_log = value);
    }

    pub fn set_disable_fk_create(&self, value: bool) {
        self.edit_flags(|flags| flags.disable_fk_create = value);
    }

    pub fn set_disable_data_feed(&self, value: bool) {
        self.edit_flags(|flags| flags.disable_data_feed = value);
    }

    pub fn set_dummy_fks(&self, value: bool) {
        self.edit_flags(|flags| flags.dummy_fks = value);
    }

    /// Transaction manager for the entity's group. The group attribute falls back to the default group.
    pub fn transactions_for(&self, entity_name: &str) -> Result<TransactionManager, Error> {
        self.with_group(entity_name, |_, _, _, tx| Ok(tx.clone()))
    }

    /// The name of the default entity group.
    #[must_use]
    pub fn default_group(&self) -> &str {
        &self.inner.default_group
    }

    /// The entity groups, each with its name, dialect and transaction manager.
    pub fn groups(&self) -> impl Iterator<Item = (&str, &Dialect, &TransactionManager)> {
        self.inner
            .groups
            .iter()
            .map(|(name, group)| (name.as_str(), &group.dialect, &group.transactions))
    }

    /// The facade's identity, shared by its clones. The weak reference keeps the address from being reused while it
    /// is held.
    #[must_use]
    pub fn identity(&self) -> std::sync::Weak<dyn Any + Send + Sync> {
        let inner: Arc<dyn Any + Send + Sync> = self.inner.clone();
        Arc::downgrade(&inner)
    }

    /// A handle that does not keep the facade alive: for a callback the facade's own state holds (a seal's watch),
    /// which would otherwise keep it from ever being freed.
    #[must_use]
    pub fn downgrade(&self) -> WeakEntityFacade {
        WeakEntityFacade(Arc::downgrade(&self.inner))
    }

    /// Transaction manager of the default group, for work not tied to one entity (Java's transaction facade).
    pub fn default_transactions(&self) -> Result<TransactionManager, Error> {
        self.inner
            .groups
            .get(&self.inner.default_group)
            .map(|runtime| runtime.transactions.clone())
            .ok_or_else(|| Error::new(format!("no entity group named {}", self.inner.default_group)))
    }

    pub fn begin(&self, entity_name: &str, timeout: Option<Duration>) -> Result<bool, Error> {
        self.transactions_for(entity_name)?.begin(timeout)
    }

    pub fn commit(&self, entity_name: &str) -> Result<(), Error> {
        self.transactions_for(entity_name)?.commit()
    }

    pub fn rollback(&self, entity_name: &str) -> Result<(), Error> {
        self.transactions_for(entity_name)?.rollback()
    }

    /// `tempSetSequencedIdPrimary`: pin the next primary ids of `seq_name` (an entity name or any sequence name) to
    /// `next` through `next + bank_size`. Factory wide, as Java. Tests use it so generated ids can be asserted.
    pub fn temp_set_sequenced_id_primary(&self, seq_name: &str, next: i64, bank_size: i64) {
        let seq_name = self.sequence_name(seq_name);
        super::sequence::temp_set_sequenced_id_primary(self, &seq_name, next, bank_size);
    }

    /// `tempResetSequencedIdPrimary`: the next id of `seq_name` comes from the database again.
    pub fn temp_reset_sequenced_id_primary(&self, seq_name: &str) {
        let seq_name = self.sequence_name(seq_name);
        super::sequence::temp_reset_sequenced_id_primary(self, &seq_name);
    }

    /// The bank name of a sequence: the full name of an entity, or the name as given.
    fn sequence_name(&self, seq_name: &str) -> String {
        self.with_entity(seq_name, |entity, _, _| Ok(entity.full_name.clone()))
            .unwrap_or_else(|_| seq_name.to_string())
    }

    pub fn make_value(&self, entity_name: &str) -> Result<EntityValue, Error> {
        EntityValue::make(self, entity_name)
    }

    pub fn find(&self, entity_name: &str) -> Result<EntityFind, Error> {
        let full_name = self.with_entity(entity_name, |entity, _, _| Ok(entity.full_name.clone()))?;
        let conditions = super::derived::document_conditions(self, &full_name)?;
        let find = EntityFind::new(self.clone(), full_name);
        // As Java's `find`, a data document's view finds with the document's conditions, from a clone when one is open.
        Ok(match conditions {
            Some(conditions) => conditions.into_iter().fold(find, EntityFind::condition).use_clone(true),
            None => find,
        })
    }

    /// Drop the definitions built at runtime (DB view entities, `DataDocument.<id>`), so the next lookup reads their
    /// rows again. A write to their rows does this already.
    pub fn clear_derived_definitions(&self) {
        super::derived::clear(self);
    }

    /// `EntityFacade.rest`. Find, store, update, delete, and relationship steps.
    pub fn rest(
        &self,
        operation: &str,
        entity_name: &str,
        parameters: &std::collections::BTreeMap<String, Value>,
    ) -> Result<Value, Error> {
        query_rest::rest(self, operation, entity_name, parameters)
    }

    pub fn dynamic_view(
        &self,
        entity_name: &str,
        parameters: &std::collections::BTreeMap<String, Value>,
    ) -> Result<Vec<std::collections::BTreeMap<String, Value>>, Error> {
        query_rest::dynamic_view(self, entity_name, parameters)
    }

    pub fn write_data(
        &self,
        entity_name: &str,
        records: &[std::collections::BTreeMap<String, Value>],
    ) -> Result<(), Error> {
        query_rest::write_data(self, entity_name, records)
    }

    pub fn with_model<T>(&self, body: impl FnOnce(&EntityModel) -> T) -> T {
        body(&self.inner.model.model())
    }

    /// The model as it is now, for what outlives a call: a condition on another entity's record
    /// (`moqui_db::sql::Exists`).
    pub fn shared_model(&self) -> Arc<EntityModel> {
        self.inner.model.model()
    }

    /// `body` with the definition of `name`, from the file model or else built at runtime ([`super::derived`]), the
    /// dialect of its group, and the file model.
    pub fn with_entity<T>(
        &self,
        name: &str,
        body: impl FnOnce(&EntityDefinition, &Dialect, &EntityModel) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let model = self.inner.model.model();
        let entity = self.definition(&model, name)?;
        let runtime = self.group_runtime(entity.group.as_deref())?;
        body(&entity, &runtime.dialect, &model)
    }

    /// Whether the database of `entity_name` runs other statements on a connection while a cursor is open on it, so an
    /// iterator can stream while each row looks up more: every database but MySQL (and MariaDB), whose open result
    /// takes no other query (plans/archive/High-Level-Review.md HL-003). A caller that queries for each row reads a list there.
    pub fn streams_beside_queries(&self, entity_name: &str) -> bool {
        self.with_entity(entity_name, |_, dialect, _| {
            let name = dialect.name.to_ascii_lowercase();
            Ok(!(name.contains("mysql") || name.contains("mariadb")))
        })
        .unwrap_or(true)
    }

    /// `model`'s definition of `name`, or else one built at runtime. The overlay's lock is not held after this.
    fn definition<'a>(&self, model: &'a EntityModel, name: &str) -> Result<Definition<'a>, Error> {
        match model.entity(name) {
            Ok(entity) => Ok(Definition::File(entity)),
            Err(err) => super::derived::lookup(self, name).map(Definition::Derived).ok_or(err),
        }
    }

    /// The runtime of an entity group. A group with no datasource of its own uses the default group's, as Java's
    /// `getDatasourceFactory` does.
    fn group_runtime(&self, group: Option<&str>) -> Result<&GroupRuntime, Error> {
        let default_group = self.inner.default_group.as_str();
        let group_name = group.unwrap_or(default_group);
        self.inner
            .groups
            .get(group_name)
            .or_else(|| self.inner.groups.get(default_group))
            .ok_or_else(|| Error::new(format!("no transaction manager for entity group {group_name}")))
    }

    /// True when two entity groups are on one database: the same group, or groups that resolve to one transaction
    /// manager (a group with no datasource of its own uses the default group's). No foreign key is made, and no view
    /// can join, across databases.
    pub(crate) fn same_database(&self, group: Option<&str>, other: Option<&str>) -> bool {
        match (self.group_runtime(group), self.group_runtime(other)) {
            (Ok(first), Ok(second)) => first.transactions.shares_stack(&second.transactions),
            _ => true,
        }
    }

    pub fn with_group<T>(
        &self,
        name: &str,
        body: impl FnOnce(&EntityDefinition, &Dialect, &EntityModel, &TransactionManager) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.with_read_group(name, false, body)
    }

    /// [`Self::with_group`] for a read. With `use_clone`, a group named `{group}#clone...` serves it when one is open,
    /// as Java's `useClone` reads a clone datasource of the entity's group.
    pub(crate) fn with_read_group<T>(
        &self,
        name: &str,
        use_clone: bool,
        body: impl FnOnce(&EntityDefinition, &Dialect, &EntityModel, &TransactionManager) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let model = self.inner.model.model();
        let entity = self.definition(&model, name)?;
        let runtime = match self.clone_runtime(&entity).filter(|_| use_clone) {
            Some(clone) => clone,
            None => self.group_runtime(entity.group.as_deref())?,
        };
        body(&entity, &runtime.dialect, &model, &runtime.transactions)
    }

    /// The first group named `{group}#clone...` open for the entity's group, which a `use_clone` read goes to.
    fn clone_runtime(&self, entity: &EntityDefinition) -> Option<&GroupRuntime> {
        let group = entity.group.as_deref().unwrap_or(self.inner.default_group.as_str());
        let prefix = format!("{group}#clone");
        let clone = self
            .inner
            .groups
            .keys()
            .filter(|name| name.starts_with(&prefix))
            .min()?;
        self.inner.groups.get(clone)
    }

    /// True when a `use_clone` find of `name` reads a replica, whose rows may be behind the primary's: such a find is
    /// not stored in the shared entity cache (plans/archive/High-Level-Review.md HL-023).
    pub(crate) fn reads_clone(&self, name: &str) -> bool {
        let model = self.inner.model.model();
        self.definition(&model, name)
            .is_ok_and(|entity| self.clone_runtime(&entity).is_some())
    }

    /// True when a find of `name` inside a transaction reads the snapshot the transaction took (its datasource is at
    /// REPEATABLE READ or SERIALIZABLE, see [`EntityGroup::with_snapshot_reads`]) rather than what was committed when
    /// the statement began. Such a frame does not store its finds in the shared cache: a commit it does not see may
    /// have been evicted for before the find's store fence was taken.
    pub(crate) fn snapshot_frame(&self, name: &str) -> bool {
        let model = self.inner.model.model();
        let Ok(entity) = self.definition(&model, name) else {
            return false;
        };
        self.group_runtime(entity.group.as_deref())
            .is_ok_and(|runtime| runtime.snapshot_reads && runtime.transactions.in_transaction())
    }

    /// `getDatabaseConfName`: the `database-list` name of the database an entity's group is on (`postgres` for the
    /// embedded cluster), the name a view entity's `${dbConfName}` expression tests.
    ///
    /// # Errors
    ///
    /// Returns an error when the entity is not defined.
    pub fn database_conf_name(&self, name: &str) -> Result<String, Error> {
        self.with_entity(name, |_, dialect, _| Ok(dialect.name.clone()))
    }

    /// The names of the open entity groups, the default first.
    pub fn group_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.inner.groups.keys().cloned().collect();
        names.sort();
        names.sort_by_key(|name| *name != self.inner.default_group);
        names
    }

    fn edit_flags(&self, edit: impl FnOnce(&mut EntityFlags)) {
        let mut flags = write(&self.inner.flags);
        edit(&mut flags);
    }
}

/// A definition of the file model, or one built at runtime and shared from the overlay.
enum Definition<'a> {
    File(&'a EntityDefinition),
    Derived(Arc<EntityDefinition>),
}

impl std::ops::Deref for Definition<'_> {
    type Target = EntityDefinition;

    fn deref(&self) -> &EntityDefinition {
        match self {
            Self::File(entity) => entity,
            Self::Derived(entity) => entity,
        }
    }
}

/// `entity-facade` `sequenced-id-prefix`; none when empty, as Java.
fn sequenced_id_prefix(conf: &MNode) -> Option<String> {
    let facade = conf.first_named("entity-facade")?;
    let raw = facade.attribute("sequenced-id-prefix")?;
    Some(raw).filter(|prefix| !prefix.is_empty())
}

/// `sequence-primary-use-uuid` of each `<datasource>`, expanded as Java's `setSystemExpandAttributes`.
fn datasource_uuid(conf: &MNode) -> HashMap<String, bool> {
    super::datasource::datasource_nodes(conf)
        .iter()
        .filter_map(|node| {
            let group = node.attribute("group-name")?;
            Some((
                group,
                super::datasource::datasource_attribute(node, "sequence-primary-use-uuid") == "true",
            ))
        })
        .collect()
}

/// The files of the conf's `<entity-facade><load-entity location>` that no `entity` directory of the model holds, as
/// Java's `getConfEntityFileLocations`. A `component://` location is the framework or a component whose directory has
/// that name; a location that cannot be found is logged and left out.
/// One transaction spans the groups with transaction managers of their own, as Java's spans every datasource
/// ([`TransactionManager::link`]). The default group's manager commits last. A `#clone` group is a read-only copy of
/// another and is left out.
fn link_groups(default_group: &str, runtimes: &HashMap<String, GroupRuntime>) {
    let Some(default) = runtimes.get(default_group) else {
        return;
    };
    let mut names: Vec<&String> = runtimes
        .keys()
        .filter(|name| name.as_str() != default_group && !name.contains("#clone"))
        .collect();
    names.sort();
    let mut members: Vec<TransactionManager> = Vec::new();
    for name in names {
        let transactions = &runtimes[name].transactions;
        if !transactions.shares_stack(&default.transactions) {
            members.push(transactions.clone());
        }
    }
    members.push(default.transactions.clone());
    TransactionManager::link(&members);
}

/// The framework's `entity` directory. In the tests of this crate and of the crates above it (the `test-support`
/// feature, in no shipped build) also its `test/entity`, whose `moqui.test` entities a `moqui test` run takes from the
/// framework's `test/MoquiConf.xml`.
pub(crate) fn framework_entity_dirs(framework_dir: &Path) -> Vec<std::path::PathBuf> {
    #[cfg_attr(not(any(test, feature = "test-support")), allow(unused_mut))]
    let mut dirs = vec![framework_dir.join("entity")];
    #[cfg(any(test, feature = "test-support"))]
    dirs.extend(Some(framework_dir.join("test/entity")).filter(|dir| dir.is_dir()));
    dirs
}

fn load_entity_files(
    conf: &MNode,
    framework_dir: &Path,
    component_entity_dirs: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let Some(facade) = conf.first_named("entity-facade") else {
        return Vec::new();
    };
    // a directory only built into the binary (moqui_lib::vfs) has no canonical path; its name is used
    let canonical = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| moqui_lib::vfs::normalize(path));
    let framework_entities = framework_entity_dirs(framework_dir);
    let dirs: Vec<&Path> = framework_entities
        .iter()
        .map(std::path::PathBuf::as_path)
        .chain(component_entity_dirs.iter().map(std::path::PathBuf::as_path))
        .collect();
    let canonical_dirs: Vec<_> = dirs.iter().map(|dir| canonical(dir)).collect();
    let mut discovered = None;
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for node in facade.named_iter("load-entity") {
        let location = node.attribute("location").unwrap_or_default();
        let path = if let Some(rest) = location
            .strip_prefix("component://")
            .or_else(|| location.strip_prefix("component:"))
        {
            let rest = rest.trim_start_matches('/');
            let (name, relative) = rest.split_once('/').unwrap_or((rest, ""));
            let root = if name == "framework" {
                Some(framework_dir.to_path_buf())
            } else {
                component_entity_dirs
                    .iter()
                    .filter_map(|dir| dir.parent())
                    .find(|root| root.file_name().is_some_and(|dir_name| dir_name == name))
                    .map(Path::to_path_buf)
            };
            root.map(|root| root.join(relative))
        } else if let Some(rest) = location.strip_prefix("file:") {
            Some(std::path::PathBuf::from(rest.trim_start_matches("//")))
        } else if location.contains("://") {
            None
        } else {
            Some(std::path::PathBuf::from(&location))
        };
        let Some(path) = path.filter(|path| moqui_lib::vfs::is_file(path)) else {
            tracing::error!("Could not find the entity file of load-entity location {location}, not loading it");
            continue;
        };
        let path = canonical(&path);
        // The root XML files (including EECAs) have their own loaders.
        if (path.extension().is_some_and(|ext| ext == "xml")
            && path
                .parent()
                .is_some_and(|parent| canonical_dirs.iter().any(|dir| dir == parent)))
            || files.contains(&path)
        {
            continue;
        }
        let discovered = discovered.get_or_insert_with(|| {
            dirs.iter()
                .flat_map(|dir| entity_definition_paths(dir).unwrap_or_default())
                .map(|path| canonical(&path))
                .collect::<HashSet<_>>()
        });
        if !discovered.contains(&path) {
            files.push(path);
        }
    }
    files
}

/// Where an entity facade takes its field data keys from when a keyring holds them (plans/archive/Sealed-Secrets.md §3.1): the
/// framework's seal sets one ([`EntityFacade::set_field_key_source`]).
pub trait FieldKeySource: Send + Sync {
    /// The field data keys, given the keys of the crypt pass and its alternates (`pass_keys`, the crypt pass first) to
    /// keep as versions that only decrypt. `None` leaves the facade on the crypt pass's keys (no keyring here).
    ///
    /// # Errors
    ///
    /// The keyring is refused (sealed, a row that does not open) or cannot be read now.
    fn field_keys(
        &self,
        facade: &EntityFacade,
        pass_keys: &[(String, moqui_vault::keys::Key32)],
    ) -> Result<Option<FieldKeys>, FieldKeysError>;

    /// Whether keys this source gave are used with no new load: false once the server is sealed, and to one caller at a
    /// time when they are to be read again, so the others go on with the keys held while it reads.
    fn still_held(&self) -> bool;

    /// Whether `row`, a keyring row a data load gives, is of this server's keyring.
    ///
    /// # Errors
    ///
    /// It does not open here, and why: it is another instance's, or from before a new root key.
    fn check_key_row(&self, row: &super::value::EntityValue) -> Result<(), Error>;
}

/// Why a [`FieldKeySource`] gives no keys, and so whether the ones it gave before may still be used.
#[derive(Debug)]
pub enum FieldKeysError {
    /// No: the server is sealed, or its keyring is refused.
    Refused(Error),
    /// Yes: the keyring could not be read (the database or a file did not answer), which says nothing of the keys.
    Unavailable(Error),
}

/// The crypt pass's keys as field keys, the first the one written under; none when there are none.
fn keys_of(pass_keys: Vec<(String, moqui_vault::keys::Key32)>) -> Result<Option<FieldKeys>, Error> {
    let mut iter = pass_keys.into_iter();
    let Some((id, key)) = iter.next() else {
        return Ok(None);
    };
    let mut keys = FieldKeys::new(id, key)?;
    for (id, key) in iter {
        keys.add_decrypt_only(id, key)?;
    }
    Ok(Some(keys))
}

fn crypt_config_from(node: &MNode, pass: String) -> Result<CryptConfig, Error> {
    let salt = node.attribute("crypt-salt").unwrap_or_default();
    let algorithm = node.attribute("crypt-algo").unwrap_or_default();
    let iter_text = node.attribute("crypt-iter").unwrap_or_default();
    let iterations = iter_text
        .parse::<u32>()
        .map_err(|err| Error::new(format!("entity-facade crypt-iter {iter_text} is not a number")).with_source(err))?;
    Ok(CryptConfig {
        pass,
        salt,
        iterations,
        algorithm,
    })
}
