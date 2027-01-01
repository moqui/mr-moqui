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

//! Factory, conf, components, resources, cache, messages, and the artifact stack.

pub mod activity;
mod anonymous;
mod artifact;
mod background;
mod cache;
mod component;
mod conf;
pub mod conf_env;
pub mod conf_reload;
pub mod conf_schema;
mod confcache;
pub(crate) mod directory_tree;
mod factory;
pub(crate) mod identity;
pub mod layout;
mod locate;
mod message;
pub(crate) mod proposed;
mod resource;
pub mod resources;
mod save_location;
pub(crate) mod server_directory;
mod start_refusals;
pub mod status;

pub use anonymous::{AnonymousAccess, AnonymousLogin};
pub use artifact::{Authz, AuthzGuard, AuthzScope, Tarpit};
pub use background::framework_thread;
pub use cache::CacheFacade;
pub use component::{
    component_entity_dirs, component_entity_dirs_of, discover_again, discover_components, discover_readable, read_component, ComponentInfo,
};
pub use conf::{
    conf_files_of, gate_conf, load_merged_conf, load_merged_conf_with, merge_component_confs,
    merge_component_confs_with, merge_conf, merge_files, merge_files_with, runtime_conf_file, ConfFile, ConfRole,
    GateConf,
};
pub(crate) use factory::PageSuiteScope;
pub use factory::{
    default_framework_dir, AgentOrigin, BeforeInit, BootOptions, ConfSnapshot, ContextGuard, ExecutionContext,
    ExecutionContextFactory, Executor, UserContextScope,
};
pub use identity::secret_parameter;
pub use locate::{framework_dir, locate};
pub use message::{is_refusal_kind, ErrorClass, ErrorMark, MessageFacade, ValidationError};
pub use moqui_entity::error::{client_text, DeniedArtifact, Error, ErrorKind};
pub use resource::millis_of;
pub use resource::version_author;
pub(crate) use resource::{
    apply_changes_each, delete_provider_tree, last_change_by_stat, not_walked, tree_total_by_walk,
};
pub(crate) use resource::{scheme_of, split_version};
pub use resource::{
    with_version_author, ChangeLogEntry, ChangeSetOutcome, ChangeSource, ContentAddress, ContentKind, EntitySlot,
    Opened, ResourceChange, ResourceChangeInfo, ResourceEntry, ResourceFacade, ResourceRef, ResourceStat,
    ResourceVersion, StorageStatus, VersionAuthor,
};
pub use save_location::{report_save_location_problem, report_save_roots, DEFAULT_REPORT_SAVE_ROOTS};
pub use server_directory::{server_directory, server_directory_location, DirectoryProblem, PRIVATE_RUNTIME};

#[cfg(test)]
mod tests;
