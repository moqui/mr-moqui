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

//! Service facade: definitions, synchronous calls, ECAs, pools, jobs, and REST. JSON-RPC is not part of this port.

#[macro_use]
pub(crate) mod rust_services;
mod account_policy;
#[cfg(test)]
mod anonymous_tests;
pub(crate) mod backup;
#[cfg(feature = "backup-s3")]
mod backup_store;
#[cfg(not(feature = "backup-s3"))]
#[path = "backup_store_off.rs"]
mod backup_store;
mod book;
pub(crate) use book::{work_apart as book_apart, APART as APART_BOOK};
pub mod bucket;
pub mod call;
mod call_media;
mod chat;
pub use chat::{contact_name as chat_contact_name, rooms_without_agents as chat_rooms_without_agents};
pub mod chat_bridge;
pub mod chat_command;
pub mod chat_expiry;
mod chat_keys;
mod chat_link;
pub mod chat_push;
mod chat_rendition;
pub use chat_rendition::{daily_bytes_left as chat_daily_bytes_left, wants_media as chat_wants_media};
pub mod chat_schedule;
#[cfg(test)]
mod chat_tests;
pub mod client_lan;
pub mod clock_sync;
mod contacts;
pub mod content;
pub mod coverage;
pub mod define;
mod derived;
pub use derived::sweep as sweep_derived_pictures;
mod eca;
mod eca_rules;
mod edge;
mod edge_claims;
mod expressions;
mod external_agent;
mod fcm;
pub use eca_rules::{recheck as recheck_eca_rules, reload as reload_eca_rules, EcaRuleCounts};
mod email_eca;
#[cfg(test)]
mod fence_tests;
pub mod git_eca;
mod idle;
#[cfg(feature = "image")]
mod images;
#[cfg(feature = "image")]
pub(crate) use images::decode_at as decode_image;
#[cfg(feature = "image")]
pub(crate) use images::scaled::{work_apart as picture_sizes_apart, APART as APART_PICTURE_SIZES};
#[cfg(feature = "image")]
pub(crate) use images::{work_apart as picture_apart, APART as APART_PICTURE};
pub mod http_fixtures;
pub mod info;
mod initial_admin;
#[cfg(test)]
mod inline_tests;
mod job_lease;
mod jobs;
pub mod key_age;
pub mod keys;
mod listeners;
pub mod mail_capture;
pub mod mesh_admin;
pub mod model_image;
mod object_store;
mod operator;
pub use operator::call_as_operator;
pub mod optional;
mod outbox;
mod photo;
pub(crate) use photo::{work_apart as photo_apart, APART as APART_PHOTO};
mod sound;
pub(crate) use sound::{work_apart as sound_apart, APART as APART_SOUND};
mod subtitle;
pub mod overlay;
pub mod pool;
mod protocol_admin;
mod queued_authz;
mod recent_auth;
mod remote;
mod replay_store;
pub use replay_store::take_once;
mod request_pool;
mod rest;
mod room_call;
pub(crate) mod rule_actions;
mod schedule;
#[cfg(test)]
mod script_ports_tests;
mod seca;
pub mod secret_access;
mod security_checks;
pub(crate) mod semaphore;
mod sends;
pub mod shell;
mod sign_in_policy;
mod sip_credential;
pub mod speech;
#[cfg(feature = "xlsx")]
pub mod spreadsheet;
#[cfg(not(feature = "xlsx"))]
#[path = "spreadsheet_off.rs"]
pub mod spreadsheet;
mod sso;
mod sso_app;
mod system_sync;
mod tools;
mod user_keys;
pub mod util;
mod validate;
mod web_protection;
pub(crate) mod web_push;
mod window;

pub use call::is_service_defined;
pub use call::{
    async_call, call, call_future, hold_call, register_callback, register_on_end, start_future, sync, HeldCall, OnEnd,
    ServiceCallback, ServiceFuture,
};
pub use define::load_definitions;
pub use define::{
    check, check_with_notes, configured_service_files, lint, reload as reload_definitions,
    reload_parsed as reload_parsed_definitions, ReloadPhases, ServiceReload,
};
pub use define::{input_hints, input_rules, merge_param, ClientRule};
pub use eca::{run_data_file_service, run_matched_eca, schedule_feed_receive, search_not_up};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use email_eca::install_rules as install_eca_rules;
pub use email_eca::{email_rule_count, run_email_rule, run_email_rules};
pub use jobs::job_time_zone;
#[cfg(test)]
pub(crate) use jobs::send_job_error_notification;
pub use jobs::{current_job_name, current_job_run_id, in_job_run, run_job_now, run_job_now_locked, PassReport};
pub use pool::{start_pools, HeldEnd, PoolStatus, RunnerStats, ServicePools};
pub use recent_auth::{
    ask_for_sign_in, asks_a_person, assert_opened_tool, assert_person_confirmed, require_opened_tool,
    require_recent_auth, undefined_recent_auth_jobs, Answered, OpenedTool, SavedSql,
};
pub(crate) use recent_auth::{
    asked_for_sign_in, assert_job_change, assert_recent_auth, job_asks, keep_asking, StartConfirmed,
};
#[cfg(feature = "http")]
pub use remote::shared_http_client;
pub use request_pool::{
    agent_room, caps, check_serve_caps, outside, spare_connections, transfer_readers, transfer_workers, RequestPool,
    RequestPoolStatus,
};
#[cfg(test)]
pub(crate) use rest::install;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use rest::install as install_rest;
pub(crate) use rest::openapi_document;
pub use rest::reload_roots as reload_rest_roots;
pub use rest::{key_scopes as rest_key_scopes, resolve_service as resolve_rest_service, root_resource_infos, run};
pub use rest::{operation_decision as rest_operation_decision, operation_permitted as rest_operation_permitted};
pub use rest::{rest_operations, RestOp, RestRuns};
pub use seca::run_seca_rules;
pub(crate) use security_checks::{
    assert_document_condition, assert_document_expression, assert_document_template, assert_form_attribute,
    assert_privileged_group_membership, assert_sealed_group_membership, assert_sealed_permission_grant,
    assert_stored_expression, assert_stored_template, assert_translation, membership_ends_sooner, privileged_groups,
    protected_grants, sealed_permissions,
};
pub use security_checks::{privileged_members, security_checks_run};
pub(crate) use system_sync::receive_rest_message;
// The test client signs with these, the same functions the server uses.
pub use system_sync::{hmac_base64, timestamp_header, warn_untyped_remotes};
pub use validate::clean_safe_html;
pub use validate::validate;
pub use validate::{auto_entity_name, auto_fields};

/// The JSON body of a request, or of another server's answer, as a [`moqui_lib::object::Value`]
/// ([`moqui_lib::json::parameters_from_json`]).
pub(crate) fn parse_json(text: &str) -> Result<moqui_lib::object::Value, crate::context::Error> {
    let json = serde_json::from_str::<serde_json::Value>(text)
        .map_err(|err| crate::context::Error::new(format!("JSON: {err}")))?;
    Ok(moqui_lib::json::parameters_from_json(&json))
}

/// An entity in the default group, to pick the transaction manager for work that has no entity of
/// its own, such as a screen transition.
pub(crate) fn semaphore_entity_name() -> &'static str {
    define::ServiceDef::semaphore_entity()
}

/// `work` in one of the places the work on pictures has (`resource-facade@image-max-concurrent`), once one is free.
pub(crate) fn in_image_slot<T>(work: impl FnOnce() -> T) -> T {
    #[cfg(feature = "image")]
    let _slot = images::image_slot();
    work()
}

/// A webp with only the chunks that draw it; none when it cannot be read, or in a build with no `image` feature.
pub(crate) fn webp_without_metadata(bytes: &[u8]) -> Option<Vec<u8>> {
    #[cfg(feature = "image")]
    return images::webp_without_metadata(bytes).ok();
    #[cfg(not(feature = "image"))]
    {
        let _ = bytes;
        None
    }
}
