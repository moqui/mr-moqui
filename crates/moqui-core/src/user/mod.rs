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

//! User facade: login, passwords, the second factor, preferences, the in-memory session, and
//! artifact authorization.

mod authz;
pub mod canonical;
pub mod device;
mod factor;
mod filter;
pub(crate) mod kept;
mod login;
mod models;
mod password;
pub(crate) mod policy;
mod pre_authc;
mod preference;
mod screen;
pub mod session;
mod setup;
pub mod signin_core;
mod standing;
mod system;
mod totp;
mod unknown_names;
mod visit;
pub mod withhold;

pub(crate) use setup::from_this_machine;
pub use setup::{initial_admin_allowed, initial_admin_local, log_initial_admin_setup};
pub use system::as_system;
pub(crate) use system::{in_own_scope, system_scope_allowed};

pub use authz::{authorize, authorize_own, authorize_own_unrecorded, authorize_unrecorded, context_entered};
pub use authz::{current_user_groups, held_beyond, membership_open, view_only_problem};
pub(crate) use authz::{
    authz_service_decides_screens, denied, denied_by_record, grant_not_ended, grant_open, is_authz_entity,
    is_permitted, note_entity_write, permitted_own_grant, AuthInfo, Permit, RegisteredAuthz, StackAuthz,
};
pub use authz::{group_permits, permitted_own};
#[cfg(any(test, feature = "test-support"))]
pub use factor::totp_code_now;
pub(crate) use factor::{code_attempt, match_single_use_code, printed_code_hashes, sign_in_factors};
pub use factor::{
    login_with_code, random_code, random_string, reauth_email_code_offered, reauth_sendable_factors, reauthenticate,
    second_factor_required, send_login_code, send_reauth_code, send_reauth_email_code, single_use_hash, totp_code_step,
    totp_code_valid, totp_secret, totp_uri, CodeLogin, SendableFactor,
};
pub(crate) use factor::{CODE_NOT_VALID, FACTOR_INFO, SEND_CODE, VALIDATE_CODE};
pub use filter::{
    apply_entity_filters, begin_closed_filters, end_closed_filters, entity_filters_apply, find_filters_for_user,
    ClosedFilter,
};
pub(crate) use filter::{
    apply_view_filters, document_unheld_entity, note_entity_read, outside_write, permitted_unfiltered, write_filter,
};
pub(crate) use login::client_ip;
pub(crate) use login::end_device_key;
pub(crate) use login::login_user_local;
pub(crate) use login::make_access_token;
#[cfg(test)]
pub(crate) use filter::tests::facade_with;
#[cfg(test)]
pub(crate) use login::note_recent_auth;
#[cfg(test)]
pub(crate) use login::note_recent_auth_at;
pub use login::stamp_value;
#[doc(hidden)]
pub use login::LAST_AUTH;
pub use login::RENEWED_MARK;
pub use login::{
    account_may_sign_in, account_open, closed_accounts, session_user_stands, user_account_closed,
    username_account_closed,
};
pub use login::{app_password_key, credential_user, APP_PASSWORD_SCOPES, XMPP_SCOPE};
pub use login::{
    app_password_user, apply_header_keys, change_password, check_old_password, get_device_key, get_login_key,
    header_login_session, internal_login_queued_user, internal_login_scoped, internal_login_user,
    internal_login_user_verified, issue_device_key, login_anonymous, login_app_password, login_external_user,
    login_key_user_by_hash, login_request_user, login_ssh_key_user, login_user, login_user_key,
    login_user_with_code_to_come, login_verified_app_password, logout, logout_anonymous_only, logout_local,
    looks_like_app_password, new_app_password, note_header_login, now_value, renew_device_key, revoke_login_key,
    with_client_ip, with_edge_client_ip,
};
pub use login::{
    apply_header_keys_scoped, get_scoped_key, get_scoped_key_for, login_user_key_for, make_mcp_key, request_key_scopes,
    scoped_login_is_not, LoginKeyKind, ACCESS_TOKEN_SCOPE, ACCOUNT_KEY_SCOPE, KEY_SCOPES, MCP_GRANT_MARK,
    MCP_KEY_SCOPE,
};
pub use login::{check_counted_code, check_counted_recovery_code, count_failed_login, take_factor_code};
pub use login::{last_auth_millis, last_strong_auth_millis, recent_auth, strong_recent_auth};
pub use login::{make_presenter_key, sign_in_presenter_key, PRESENTER_KEY_SCOPE};
pub(crate) use login::{note_tool_opened, tool_opened, OPENED_SHELL, OPENED_SQL};
pub use login::{now_effective_millis, value_millis};
pub use login::{now_effective_value, now_millis};
pub use models::{
    account_policy, account_policy_and_row, agents_kept_from, is_guarded_user, models_refused, no_models_around,
    outside_answer_allowed, outside_embedding_refused, AccountPolicy, KeptFrom, ModelUse, ACCOUNT_POLICY, ASK_OUTSIDE,
    GUARDED_ACCOUNT,
};
pub use moqui_entity::period::period_range;
pub use password::{hash_login_key, hash_password, scram_sha256_verifier};
pub use policy::{log_sign_in_settings, password_acceptable};
pub(crate) use pre_authc::{keep_password_proof, open_enrolment, pre_authenticated, Step, AUTHC_FACTOR_REQUIRED};
pub use pre_authc::{PreAuthenticated, Proof};
pub use preference::{
    assert_own_preference, current_user_external, current_user_outside, get_own_preference, get_preference,
    get_preference_cached, get_preference_for, get_preferences, has_permission, is_external_user, is_in_group,
    is_outside_account, outside_account, set_preference, user_group_ids, user_has_permission, AGENT_PERMISSIONS,
    EXTERNAL_USER,
};
pub use screen::password_refused;
pub(crate) use session::Memory;
pub use session::{app_password_id, login_key_id, login_key_kind};
pub use session::{
    bind, csrf_token, current_user_id, current_username, end_marked_sessions, end_request, end_user_sessions,
    end_user_visit, error_parameters, flash_messages, format_session_cookie, format_visitor_cookie, http_log_identity,
    invalidate, is_anonymous, live_session_user_id, locale, mark_only_reads, picture_mark, presenter_mark_of,
    saved_parameters, screen_history, session_attribute_values, session_attributes, session_cookie_name,
    session_is_own, session_key, set_current_log_actor, set_session_attribute, set_session_attribute_json, time_zone,
    try_current_log_actor, verify_session_cookie, visit_id, visitor_cookie_name, visitor_id, with_session_in_use,
    HttpLogIdentity, SessionCookies, SessionGuard, SECURE_SESSION_COOKIE_NAME, SESSION_COOKIE_NAME,
    VISITOR_COOKIE_NAME,
};
pub use session::{derived_cookie_key, keyed_name, purpose_keys};
pub use standing::PasswordStanding;
pub use visit::record_visit;

/// The minimums of the password policy.
pub(crate) fn policy_password_rules() -> policy::PasswordRules {
    policy::password_rules()
}

/// The `user-facade` settings the user services read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LoginRules {
    /// `login/max-failures`
    pub(crate) max_failures: i64,
    /// `login/disable-minutes`
    pub(crate) disable_minutes: i64,
    /// `password/history-limit`
    pub(crate) history_limit: i64,
    /// `password/email-expire-hours`
    pub(crate) email_expire_hours: i64,
    /// `password/email-require-change`
    pub(crate) email_require_change: bool,
    /// `password/admin-reset-only`
    pub(crate) admin_reset_only: bool,
    /// `login/sent-code-minutes`
    pub(crate) sent_code_minutes: i64,
    /// `login/sent-codes-per-hour`
    pub(crate) sent_codes_per_hour: i64,
    /// `login/phone-codes`
    pub(crate) phone_codes: bool,
    /// `login/email-codes`
    pub(crate) email_codes: bool,
}

pub(crate) fn policy_login_rules() -> LoginRules {
    LoginRules {
        max_failures: policy::max_failures(),
        disable_minutes: policy::disable_minutes(),
        history_limit: policy::history_limit(),
        email_expire_hours: policy::email_expire_hours(),
        email_require_change: policy::email_require_change(),
        admin_reset_only: policy::admin_reset_only(),
        sent_code_minutes: policy::sent_code_minutes(),
        sent_codes_per_hour: policy::sent_codes_per_hour(),
        phone_codes: policy::phone_codes(),
        email_codes: policy::email_codes(),
    }
}

/// `passwordsMatch` for scripts: `plain` against a stored hash of any supported type.
pub(crate) fn stored_password_matches(
    plain: &str,
    stored: &str,
    hash_type: &str,
    salt: &str,
    base64: bool,
) -> Result<bool, crate::context::Error> {
    password::passwords_match(plain, stored, hash_type, salt, base64)
}

/// Run `work` as the user `user_id`, with authorization on: in a context of its own, entered on this thread, so it
/// shares the caller's transaction but not the caller's user, authorization or messages. None when there is no
/// context, the user is not found, or their account is closed ([`user_account_closed`]: disabled for good or past its
/// end date): a closed account decides nothing. One locked for a while after failed sign-ins is open. For deciding what
/// another user may see or do (the chat record rule, the approvals a merge request counts). Where the user is the
/// caller, the work is the caller's still: of the same agent, and as narrow (what is turned off for agents, the scope of the
/// credential they signed in by). For what the account holds, however it is signed in now: [`as_user_whole`].
pub fn as_user<T>(user_id: &str, work: impl FnOnce() -> T) -> Option<T> {
    as_account(user_id, false, true, work)
}

/// [`as_user`] with the account's whole rights, also where the user is the caller: only for asking whether an account still
/// has a right that something stored rests on (a mirror's credential, a fork that is followed), never for an act of the caller's.
pub fn as_user_whole<T>(user_id: &str, work: impl FnOnce() -> T) -> Option<T> {
    as_account(user_id, false, false, work)
}

/// [`as_user`] for a closed account too: only for what its user held, asked to hand over what they left.
pub fn as_user_even_closed<T>(user_id: &str, work: impl FnOnce() -> T) -> Option<T> {
    as_account(user_id, true, true, work)
}

/// `as_caller`: where the account is the caller's own, the work is as narrow as the caller is.
fn as_account<T>(user_id: &str, even_closed: bool, as_caller: bool, work: impl FnOnce() -> T) -> Option<T> {
    use crate::context::ExecutionContext;
    let factory = ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))?;
    let facade = factory.entity()?;
    let account = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find("moqui.security.UserAccount")
            .and_then(|find| find.eq("userId", moqui_lib::object::Value::string(user_id)).one())
    };
    let username = match account {
        Ok(Some(account)) if !even_closed && login::account_closed(&account, login::now_millis()) => None,
        Ok(Some(account)) => account
            .get("username")
            .map(moqui_lib::object::to_plain_string)
            .filter(|name| !name.is_empty()),
        Ok(None) => None,
        Err(err) => {
            tracing::error!("Could not read the account of user {user_id}: {err}");
            None
        }
    }?;
    let is_own = as_caller && session::current_user_id().ok().flatten().as_deref() == Some(user_id);
    let origin = is_own.then(crate::service::pool::current_origin).flatten();
    // a command over a mesh keeps its mark in the user's context too (plans/archive/Chat-Mesh.md §4.6)
    let mesh = ExecutionContext::with_current(ExecutionContext::mesh_origin).flatten();
    let ctx = factory.new_context();
    let _entered = ctx.enter();
    session::set_user(user_id, &username);
    if origin.is_some() {
        ctx.set_agent_origin(origin);
    }
    if let Some(mesh) = mesh {
        ctx.set_mesh_origin(&mesh);
    }
    Some(work())
}
