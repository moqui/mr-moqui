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

#[test]
fn registry_keys_are_the_function_paths() {
    let map = super::build();
    let mut keys: Vec<&str> = map.keys().copied().collect();
    keys.sort_unstable();
    let mut expected = vec![
        "moqui_core::service::backup::backup_embedded_database",
        "moqui_core::service::backup::get_backup_destination",
        "moqui_core::service::bucket::adjust_bucket_counter",
        "moqui_core::service::call_media::get_call_audio",
        "moqui_core::service::call_media::get_caption_speaker",
        "moqui_core::service::call_media::get_phone_voicemail_audio",
        "moqui_core::service::call_media::make_ice_servers",
        "moqui_core::service::call_media::send_media_control",
        "moqui_core::service::call_media::send_sip_control",
        "moqui_core::service::call_media::store_edge_call_audio",
        "moqui_core::service::call_media::store_recording_file",
        "moqui_core::service::call_media::store_voicemail_file",
        "moqui_core::service::call_media::transcribe_caption_audio",
        "moqui_core::service::chat_keys::derive_store_key",
        "moqui_core::service::initial_admin::create_first_admin",
        "moqui_core::service::protocol_admin::get_own_host_names",
        "moqui_core::service::protocol_admin::get_protocol_facts",
        "moqui_core::service::protocol_admin::probe_protocol_target",
        "moqui_core::service::recent_auth::check_recent_auth",
        "moqui_core::service::recent_auth::reauthenticate_user",
        "moqui_core::service::recent_auth::require_recent_auth_service",
        "moqui_core::service::recent_auth::send_reauth_code",
        "moqui_core::service::recent_auth::send_reauth_email_code",
        "moqui_core::service::chat::check_record_visible",
        "moqui_core::service::chat::get_external_users",
        "moqui_core::service::chat::get_refused_users_as",
        "moqui_core::service::chat::push_signal",
        "moqui_core::service::chat_bridge::check_bridge_token",
        "moqui_core::service::chat_bridge::edge::apply_edge_webhook",
        "moqui_core::service::chat_bridge::edge::replay_refused_webhooks",
        "moqui_core::service::chat_bridge::edge::store_edge_media",
        "moqui_core::service::chat_bridge::get_bridge_capabilities",
        "moqui_core::service::chat_bridge::get_local_actors",
        "moqui_core::service::chat_bridge::lookup_bridge_number",
        "moqui_core::service::chat_bridge::provider::clean_provider_content",
        "moqui_core::service::chat_bridge::provider::send_bridge_read",
        "moqui_core::service::chat_bridge::provider::send_bridge_typing",
        "moqui_core::service::chat_bridge::relay::read_relay_mark",
        "moqui_core::service::chat_bridge::run_bridge_deliveries",
        "moqui_core::service::chat_bridge::wake_bridge_delivery",
        "moqui_core::service::chat_bridge::web::send_bridge_direct",
        "moqui_core::service::chat_bridge::web::store_bridge_media",
        "moqui_core::service::chat_expiry::wake_chat_expiry",
        "moqui_core::service::chat_link::extract_link_urls",
        "moqui_core::service::chat_link::fetch_link_page",
        "moqui_core::service::chat_rendition::make_attachment_rendition",
        "moqui_core::service::chat_push::ack_push",
        "moqui_core::service::chat_push::queue_read_clear",
        "moqui_core::service::chat_push::queue_reminder_push",
        "moqui_core::service::chat_push::run_chat_push",
        "moqui_core::service::chat_push::send_test_push",
        "moqui_core::service::chat_push::wake_chat_push",
        "moqui_core::service::chat_schedule::run_as_sender",
        "moqui_core::service::client_lan::get_client_lan",
        "moqui_core::service::chat_command::handle_node_line",
        "moqui_core::service::chat_command::queue_node_line",
        "moqui_core::service::chat_command::run_help",
        "moqui_core::service::chat_command::run_status",
        "moqui_core::service::mesh_admin::accept_line",
        "moqui_core::service::mesh_admin::check_confirm_pending",
        "moqui_core::service::mesh_admin::create_command_key",
        "moqui_core::service::mesh_admin::disable_address_admin",
        "moqui_core::service::mesh_admin::enable_address_admin",
        "moqui_core::service::mesh_admin::end_admin_trust",
        "moqui_core::service::mesh_admin::find_mesh_admins",
        "moqui_core::service::mesh_admin::get_my_mesh_admin",
        "moqui_core::service::mesh_admin::get_where",
        "moqui_core::service::mesh_admin::grant_admin_trust",
        "moqui_core::service::mesh_admin::lock_all_addresses",
        "moqui_core::service::mesh_admin::lock_session",
        "moqui_core::service::mesh_admin::unlock_session",
        "moqui_core::service::clock_sync::check_clock_readiness",
        "moqui_core::service::clock_sync::get_clock_state",
        "moqui_core::service::clock_sync::store_radio_clock",
        "moqui_core::service::contacts::filter_contact_addresses",
        "moqui_core::service::contacts::find_contact_people",
        "moqui_core::service::content::gc_content_blobs",
        "moqui_core::service::content::migrate_db_resource_blobs",
        "moqui_core::service::edge::add_edge_host",
        "moqui_core::service::edge::apply_edge_setup",
        "moqui_core::service::edge::approve_edge_member",
        "moqui_core::service::edge::get_edge_offer",
        "moqui_core::service::edge::receive_edge_echo",
        "moqui_core::service::edge::test_edge_setup",
        "moqui_core::service::edge::check_edge_node",
        "moqui_core::service::edge::clear_edge_takeover",
        "moqui_core::service::edge::create_pairing_code",
        "moqui_core::service::edge::deliver_items_again",
        "moqui_core::service::edge::drain_edge_member",
        "moqui_core::service::edge::enqueue_item",
        "moqui_core::service::edge::forget_edge_member",
        "moqui_core::service::edge::get_edge_balancing",
        "moqui_core::service::edge::get_edge_clients",
        "moqui_core::service::edge::get_edge_cluster",
        "moqui_core::service::edge::get_edge_domains",
        "moqui_core::service::edge::get_edge_hosts",
        "moqui_core::service::edge::get_edge_members",
        "moqui_core::service::edge::get_link_status",
        "moqui_core::service::edge::get_queue_status",
        "moqui_core::service::edge::get_replica_values",
        "moqui_core::service::edge::hold_new_members",
        "moqui_core::service::edge::pair_edge_node",
        "moqui_core::service::edge::pause_queue_delivery",
        "moqui_core::service::edge::ping_edge_client",
        "moqui_core::service::edge::remove_edge_host",
        "moqui_core::service::edge::get_edge_ports",
        "moqui_core::service::edge::add_edge_port",
        "moqui_core::service::edge::remove_edge_port",
        "moqui_core::service::edge::resume_edge_client",
        "moqui_core::service::edge::resync_replication",
        "moqui_core::service::edge::revoke_edge_client",
        "moqui_core::service::edge::unpair_edge_node",
        "moqui_core::service::edge::update_edge_client",
        "moqui_core::service::edge::get_local_cluster",
        "moqui_core::service::edge_claims::check_replica_claim",
        "moqui_core::service::edge_claims::get_replica_conflicts",
        "moqui_core::service::edge_claims::recheck_replica_conflicts",
        "moqui_core::service::expressions::evaluate_decimal_expression",
        "moqui_core::service::expressions::validate_decimal_expression",
        "moqui_core::service::external_agent::request",
        "moqui_core::service::images::convert_image",
        "moqui_core::service::images::get_rich_text_image",
        "moqui_core::service::images::image_reader_file_suffixes",
        "moqui_core::service::images::image_reader_mime_types",
        "moqui_core::service::images::image_writer_file_suffixes",
        "moqui_core::service::images::image_writer_mime_types",
        "moqui_core::service::images::upload_rich_text_image",
        "moqui_core::service::images::write_image_service",
        "moqui_core::service::listeners::get_listeners",
        "moqui_core::service::listeners::set_listener",
        "moqui_core::service::shell::call_providers",
        "moqui_core::service::shell::get_appearance",
        "moqui_core::service::shell::get_appearance_policy",
        "moqui_core::service::shell::get_color_scheme_css",
        "moqui_core::service::shell::get_providers",
        "moqui_core::service::shell::get_scheme_contrast",
        "moqui_core::service::shell::get_shell_counts",
        "moqui_core::service::shell::publish_shell_counts",
        "moqui_core::service::shell::set_user_screen_theme",
        "moqui_core::service::sign_in_policy::get_sign_in_policy_values",
        "moqui_core::service::sip_credential::make_sip_credential",
        "moqui_core::service::sip_credential::claim_sip_digest_nonce",
        "moqui_core::service::sip_credential::compute_sip_digest_response",
        "moqui_core::service::speech::get_speech_provider",
        "moqui_core::service::speech::get_text_prompt",
        "moqui_core::service::speech::speak_text_service",
        "moqui_core::service::speech::stream_speech",
        "moqui_core::service::speech::transcribe_audio",
        "moqui_core::service::spreadsheet::calc::calculate_spreadsheet",
        "moqui_core::service::spreadsheet::load_spreadsheet_entity",
        "moqui_core::service::spreadsheet::read_spreadsheet",
        "moqui_core::service::sso::check_flow",
        "moqui_core::service::sso::handle_callback",
        "moqui_core::service::sso::login_user",
        "moqui_core::service::sso::logout_user",
        "moqui_core::service::sso_app::confirm_app_login",
        "moqui_core::service::sso_app::exchange_app_code",
        "moqui_core::service::sso_app::get_app_providers",
        "moqui_core::service::sso_app::issue_app_code",
        "moqui_core::service::sso_app::start_app_login",
        "moqui_core::service::system_sync::entity_sync::get_data",
        "moqui_core::service::system_sync::entity_sync::include_list",
        "moqui_core::service::system_sync::entity_sync::internal_run",
        "moqui_core::service::system_sync::entity_sync::put_data",
        "moqui_core::service::system_sync::entity_sync::run_sync",
        "moqui_core::service::system_sync::message::send_rest",
        "moqui_core::service::system_sync::sftp::poll",
        "moqui_core::service::system_sync::sftp::send",
        "moqui_core::service::tools::cancel_print_job",
        "moqui_core::service::tools::get_encrypted_field_status",
        "moqui_core::service::tools::get_print_job_details",
        "moqui_core::service::tools::get_server_printers",
        "moqui_core::service::tools::hold_print_job",
        "moqui_core::service::tools::print_document",
        "moqui_core::service::tools::print_resource_document",
        "moqui_core::service::tools::print_screen_document",
        "moqui_core::service::tools::release_print_job",
        "moqui_core::service::tools::rewrap_encrypted_fields",
        "moqui_core::service::tools::send_document_notifications",
        "moqui_core::service::tools::send_print_job_internal",
        "moqui_core::service::user_keys::check_plain_password",
        "moqui_core::service::user_keys::create_access_token",
        "moqui_core::service::user_keys::create_app_password",
        "moqui_core::service::user_keys::create_scoped_key",
        "moqui_core::service::user_keys::create_ssh_key",
        "moqui_core::service::user_keys::fill_canonical_usernames",
        "moqui_core::service::user_keys::find_username_collisions",
        "moqui_core::service::user_keys::delete_ssh_key",
        "moqui_core::service::user_keys::find_access_tokens",
        "moqui_core::service::user_keys::find_ssh_keys",
        "moqui_core::service::user_keys::get_app_passwords",
        "moqui_core::service::user_keys::get_device_keys",
        "moqui_core::service::user_keys::get_scram_credentials",
        "moqui_core::service::user_keys::renew_device_key",
        "moqui_core::service::user_keys::revoke_access_token",
        "moqui_core::service::user_keys::revoke_app_password",
        "moqui_core::service::user_keys::revoke_device_key",
        "moqui_core::service::user_keys::revoke_held_key",
        "moqui_core::service::keys::get_keys",
        "moqui_core::service::keys::rotate_key",
        "moqui_core::service::secret_access::purge_entity_audit_log",
        "moqui_core::service::secret_access::purge_secret_access_log",
        "moqui_core::service::web_protection::get_web_protection",
        "moqui_core::service::web_protection::lift_web_ban",
        "moqui_core::service::web_push::delete_subscription",
        "moqui_core::service::web_push::forget_user_subscriptions",
        "moqui_core::service::web_push::get_device_status",
        "moqui_core::service::web_push::get_status",
        "moqui_core::service::web_push::register_device",
        "moqui_core::service::web_push::send_web_push",
        "moqui_core::service::web_push::store_subscription",
        "moqui_core::service::web_push::unregister_device",
    ];
    expected.sort_unstable();
    // A feature this build leaves out registers nothing; its locations resolve through missing_feature.
    expected.retain(|location| super::missing_feature(location).is_none());
    assert_eq!(keys, expected);
}

/// A framework crate's service this binary does not link loads and reports its feature missing; core's tests link no
/// framework crate.
#[test]
fn an_unlinked_framework_crate_service_reports_its_feature() {
    assert_eq!(super::missing_feature("moqui_git::service::get_refs"), Some("git"));
    assert!(!crate::build_info::core_features().contains(&"git"));
    assert_eq!(
        super::missing_feature("moqui_collab::service::save_document"),
        Some("collab")
    );
    assert_eq!(
        super::missing_feature("moqui_tools::service::get_capabilities"),
        Some("tools")
    );
    assert_eq!(super::missing_feature("moqui_dav::elfinder::run_command"), Some("dav"));
    assert_eq!(
        super::missing_feature("moqui_devkit::service::restart_server"),
        Some("devkit")
    );
    // moqui-mail is smtp, with the receive half its imap
    assert_eq!(super::missing_feature("moqui_mail::send_message"), Some("smtp"));
    assert_eq!(super::missing_feature("moqui_mail::push_remote_changes"), Some("smtp"));
    assert_eq!(super::missing_feature("moqui_mail::sync_account"), Some("imap"));
    assert!(!crate::build_info::core_features().contains(&"smtp"));
    // the host's load runs, its test-client feature
    assert_eq!(
        super::missing_feature("moqui_host::load_runner::find_load_runs"),
        Some("test-client")
    );
}
