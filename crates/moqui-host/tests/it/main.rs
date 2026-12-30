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

//! The integration tests of the host as one test binary.
//!
//! Each file under `tests/` is its own binary, and each one links the whole host. Their tests are modules here instead, so a
//! change to the sources links once. A test that starts a server or sets process properties runs in a process of its
//! own ([`common::own_process`]), so those run in parallel; the seeded gates (`common::start*`) and [`common::serial`]
//! fail outside one.
//!
//! `gate3.rs`, `gate3_browser.rs`, `client_browser.rs` and `tui_screens.rs` stay apart, out of the default run
//! (`cargo test -p moqui-host --test gate3`), and so do the timings (`*_speed.rs`, `search_bench.rs`,
//! `monitor_performance.rs`), which run optimized and by name.

#[path = "../common/mod.rs"]
mod common;

// the example component loads with the repository runtime; link its tool factory as the moqui binary does
use example as _;
// the dev-aide component's services, which tests/it/devaide.rs links into a dev instance
#[cfg(feature = "devtools")]
use ::dev_aide as _;

mod a2a;
mod acme;
mod acme_authority;
mod agent_code_pg_concurrency;
mod agent_eval;
mod agent_members;
mod agent_remote;
mod agent_screens;
mod agent_watch;
mod agentws;
mod assist;
#[cfg(all(feature = "devtools", feature = "tui"))]
mod assist_files;
mod authz_revocation;
#[cfg(feature = "devtools")]
mod auto_mode;
mod backup;
mod baseline;
mod carried_live;
mod clean_import_restart;
mod cluster_listeners;
mod cluster_notify;
mod cluster_port;
mod collab;
mod comms_live;
mod component_deploy;
mod component_load;
mod create_or_update_race;
mod database_external;
mod database_jobs;
#[cfg(feature = "devtools")]
mod dev_implement;
#[cfg(feature = "devtools")]
mod dev_workers;
mod devaide;
mod devaide_group;
#[cfg(all(feature = "rtc", feature = "sip"))]
mod edge_allinone;
mod edge_balance;
mod edge_call;
mod edge_chat;
mod edge_cluster;
mod edge_cluster_state;
mod edge_domains;
mod edge_domains_comms;
mod edge_front;
mod edge_front_ports;
mod edge_link;
mod edge_mail;
mod edge_pass;
mod edge_pool;
mod edge_pool_work;
mod edge_setup;
#[cfg(feature = "sip")]
mod edge_sip;
mod edge_web;
mod edge_work;
mod edge_xmpp;
mod edge_xmpp_s2s;
mod entity_cache;
mod entity_db;
mod etl_runs;
#[cfg(feature = "llm")]
mod extract_file;
mod factory_restart;
mod fence_services;
mod field_rw;
mod gate1;
mod gate2;
mod gateway;
mod git_hosting;
mod git_resources;
mod git_storage;
mod grant_periods;
mod import_evidence;
mod jingle;
mod json_fields;
mod lan_reach;
#[cfg(feature = "devtools")]
mod landing;
mod listener_control;
mod llm;
mod load_feed;
mod local_helper_container;
mod lock_then_insert;
#[cfg(all(feature = "devtools", feature = "tui"))]
mod lsp;
mod malware_scan;
mod manage_link;
mod managed_sealed_start;
mod mantle_search;
mod mcp;
mod mesh_outbox;
mod ml_engine;
mod monitor_client_regressions;
mod monitor_edge;
mod monitor_grpc;
mod monitor_operations;
mod monitor_readers;
mod monitor_recovery;
mod monitor_regressions;
mod monitor_rum;
mod monitor_tui;
mod notws;
mod notws_room;
mod opensearch_start;
mod pdf;
mod pg_external;
#[cfg(feature = "devtools")]
mod plan_mode;
mod presenter_worker;
mod proposed_code;
mod query_rest;
mod qvt_report;
mod remote_member;
mod report_alerts;
mod report_cases;
mod report_documents;
mod report_monitoring;
mod report_schedule_lock;
mod resources;
mod root_hosts;
#[cfg(feature = "rtc")]
mod rtc;
mod screen_stream;
mod sealed_start;
mod search;
mod search_embed_job;
mod search_logs_postgres;
mod search_opensearch;
mod search_replica;
mod search_semantic;
mod second_factor_codes;
mod server_restart;
mod sim_steps;
#[cfg(feature = "sip")]
mod sip;
mod slow_request;
mod smtp;
#[cfg(feature = "devtools")]
mod spec_runs;
mod ssh;
mod sso;
mod system_sync;
mod table_check;
mod telemetry_partitions;
mod telemetry_rollup;
mod termws;
#[cfg(feature = "devtools")]
mod termws_run;
#[cfg(feature = "devtools")]
mod termws_wait;
mod test_client;
mod tool_components;
mod tools_screens;
mod tools_services;
mod tui_remote;
mod tui_watch;
mod types;
mod user_status;
mod vector_field;
mod wasm_browser;
mod web_protection;
mod web_scripts;
mod web_streaming;
mod workers;
mod xmpp;
mod xmpp_live;
mod xmpp_s2s;
