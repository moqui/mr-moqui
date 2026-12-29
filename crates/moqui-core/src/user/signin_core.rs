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

//! The sign-in core (plans/archive/Sealed-Secrets.md §3.6, S7c): one check of whether an identity may sign in, which every path
//! runs after it checked its own credential, and the tables every path reads.
//!
//! - **The one check** ([`admit`]): an account disabled for good or past its end date is refused on every path; a lock
//!   window (failed guesses) refuses only the credentials that can be guessed ([`Credential::guessable`]: a password, a
//!   second factor's code), so the account's sessions, keys, app passwords, SSH keys, SIP devices and jobs go on
//!   working, a use of one counts nothing, and a success with one does not clear the lock ([`Credential::clears_lock`]).
//!   An anonymous caller can still keep a named identity's password locked; nothing else of the account stops.
//! - **One count** for guessable secrets, per identity (`UserAccount.successiveFailedLogins`, written by the login's
//!   gate) and per client address (the web protection, `crate::web::note_auth_failure`, which the host reads after each
//!   request and connection), across every path that takes one.
//! - **`ipAllowed`** is checked by the login with the client address; a credential's sign-in that gives no address is
//!   refused for an identity held to it (`login.rs`, `Address::Required`).
//! - **Identity kinds** ([`IdentityKind`]): an account (found by its canonical username, `canonical.rs`), a SIP device
//!   (its own username, which is not an account name; its checks are its account's, through [`admit`] with
//!   [`Credential::SipDevice`]; its count is the SIP layer's, per source and device), a machine peer (a remote system
//!   on `/rest/sm` and a PASS client, through [`admit_peer`], each failure counted by [`note_peer_failure`] for its
//!   kind, id and address; an edge or cluster member is admitted by the key its pairing pinned, in its link's own code).
//!   The request never chooses the verifier ([`Verifier`]).
//! - **The factor rule** ([`FACTOR_RULES`]): ask, refuse, leave signed out, or skip, by path; each password path reads
//!   its row by name ([`path`], [`after_password`]).
//! - **Credential scope** ([`sealed_permission_allowed`]): a credential that is not a password plus a factor, and is
//!   not on the list of routes that take one for the account's full authority ([`SCOPE_EXCEPTIONS`]), is refused the
//!   sealed permissions but its route's own ([`NARROW_ALLOWED`]).
//! - **One refusal text** ([`REFUSAL`]) for every refusal of the check, so the answer never tells a client which rule
//!   stopped it.

use crate::entity::EntityValue;

/// The one text of every refusal of a sign-in, whatever stopped it: an unknown identity, a wrong credential, a lock, a
/// disable, an end date, an address outside `ipAllowed`.
pub const REFUSAL: &str = "The username or password is not valid";

/// What kind of identity signs in (§3.6 "Identity kinds"). The canonical form and the count are per kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityKind {
    /// A `UserAccount`, found by its canonical username.
    Account,
    /// A SIP device (`SipDevice.username`, not an account name); its checks are its account's ([`admit`] with
    /// [`Credential::SipDevice`]), its count is per source address and per device, never the account's.
    SipDevice,
    /// A machine peer: a PASS client, a remote system (`/rest/sm`), an edge or cluster member. A client or remote id,
    /// no account; limited by source and by credential.
    MachinePeer,
}

/// The credential a sign-in proved, as the core sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Credential {
    /// The account's password (or its reset password), on any path: the login form, `/rest/login`, HTTP Basic and the
    /// `authUsername` parameters, SSH, Git and DAV, PASS's account sign-in, a re-authentication.
    Password,
    /// A second factor's code, after the password.
    FactorCode,
    /// The finish of a sign-in whose password and code this session checked: no credential of its own.
    FactorFinish,
    /// A login key of the kind [`super::login::LoginKeyKind::Session`] or `Device`, an access token or a key made for one
    /// service ([`super::login::LoginKeyKind`]), by the `api_key`/`login_key` headers, a socket or a Git password.
    Key,
    /// An app password (DAV, SFTP and SSH, Git, XMPP, MCP, A2A, the LLM gateway).
    AppPassword,
    /// A user's SSH public key the host checked.
    SshKey,
    /// An identity provider's sign-in (OIDC, OAuth, app SSO).
    Sso,
    /// A SIP device's digest, checked by the SIP layer against the device's own credential.
    SipDevice,
    /// A session or connection already signed in, checked again (an SSH request, a socket): no new credential.
    Session,
    /// No credential: a job, a worker running queued work, an internal run-as.
    Internal,
}

impl Credential {
    /// Whether the credential can be guessed (a password, a code): the class a lock window stops and the count counts.
    #[must_use]
    pub fn guessable(self) -> bool {
        matches!(self, Self::Password | Self::FactorCode)
    }

    /// The credential's name in a sign-in's log line ([`crate::security_events::note_sign_in`]).
    #[must_use]
    pub fn method(self) -> &'static str {
        match self {
            Self::Password | Self::FactorFinish => "password",
            Self::FactorCode => "code",
            Self::Key => "login key",
            Self::AppPassword => "app password",
            Self::SshKey => "SSH key",
            Self::Sso => "identity provider",
            Self::SipDevice => "SIP digest",
            Self::Session => "session",
            Self::Internal => "internal",
        }
    }

    /// Whether a sign-in that passed with this credential ends a lock window and resets the count: only one that
    /// proved the account's password (with its code when it has a second factor). A key, an app password, an SSH key or
    /// an identity provider that works during a lock leaves it as it is (§3.6).
    #[must_use]
    pub fn clears_lock(self) -> bool {
        matches!(self, Self::Password | Self::FactorCode | Self::FactorFinish)
    }
}

/// Why [`admit`] refused, for the server's log; the client gets [`REFUSAL`] whatever it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Disabled with no `disabledDateTime`: closed until an administrator enables it. Failed attempts never turn it into
    /// a timed lock.
    DisabledForGood,
    /// Past its `terminateDate`.
    Ended,
    /// In a lock window after failed guesses, and the credential is one that can be guessed.
    Locked,
    /// A machine peer whose verifier the request chose ([`admit_peer`]).
    VerifierFromRequest,
}

/// The one check (§3.6): whether `account` may sign in now with `credential`, read one way on every path.
/// `lock_minutes` is the lock window (`login@disable-minutes`).
///
/// # Errors
///
/// [`Refused`] when the account is disabled for good, past its end date, or in a lock window and the credential can be
/// guessed.
pub fn admit(account: &EntityValue, credential: Credential, now: i64, lock_minutes: i64) -> Result<(), Refused> {
    if disabled_for_good(account) {
        return Err(Refused::DisabledForGood);
    }
    if millis(account, "terminateDate").is_some_and(|end| now > end) {
        return Err(Refused::Ended);
    }
    if credential.guessable() && in_lock_window(account, now, lock_minutes) {
        return Err(Refused::Locked);
    }
    Ok(())
}

/// A machine peer's kind (§3.6 "Identity kinds"): an id of its own, no account; its count is per kind and id
/// ([`note_peer_failure`]) and per client address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerKind {
    /// A remote system posting to `/rest/sm` (`SystemMessageRemote`).
    RemoteSystem,
    /// A PASS node calling the authority directly (`pass-authority/client[id]`).
    PassClient,
}

impl PeerKind {
    /// The kind's name in a log line and a counter's label.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::RemoteSystem => "remote-system",
            Self::PassClient => "pass-client",
        }
    }
}

/// Where the verifier of a peer's credential came from (§3.6 "The request never chooses the verifier").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verifier {
    /// The key, secret, method or endpoint came from a row or the conf the request only named (a remote's HMAC
    /// secret and header, its URL token, a client's registered secret).
    Configured,
    /// The row says the peer takes no credential (`SmatNone`), which an administrator set; the path still checks
    /// what such a peer may deliver.
    ConfiguredNone,
    /// The request carried the key or chose the method: never admitted.
    Request,
}

/// The one check for a machine peer, after its path checked its credential: its verifier came from configuration,
/// never from the request. The refusal text is [`REFUSAL`]'s; the log says which peer.
///
/// # Errors
///
/// [`Refused::VerifierFromRequest`] when the request chose the verifier.
pub fn admit_peer(kind: PeerKind, id: &str, verifier: Verifier) -> Result<(), Refused> {
    if matches!(verifier, Verifier::Request) {
        tracing::warn!("Sign-in refused: the {} {id} named its own verifier", kind.name());
        return Err(Refused::VerifierFromRequest);
    }
    Ok(())
}

/// Count a machine peer's failed credential: per client address (the web protection) and per kind and id (the
/// `moqui.security.peer_failures` counter the alerts read), never toward an account's lock.
pub fn note_peer_failure(kind: PeerKind, id: &str) {
    crate::web::note_auth_failure();
    crate::security_events::note_peer_failure(kind.name(), id);
}

/// Disabled with no `disabledDateTime`, as `disable#UserAccount` leaves it.
#[must_use]
pub fn disabled_for_good(account: &EntityValue) -> bool {
    text(account, "disabled") == "Y" && millis(account, "disabledDateTime").is_none()
}

/// Disabled by failed guesses (`disabledDateTime` set) and the window not over.
#[must_use]
pub fn in_lock_window(account: &EntityValue, now: i64, lock_minutes: i64) -> bool {
    if text(account, "disabled") != "Y" {
        return false;
    }
    millis(account, "disabledDateTime").is_some_and(|at| at.saturating_add(lock_minutes.saturating_mul(60_000)) > now)
}

/// What a path does when the account has a second factor (§3.6 "The factor rule is one table").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactorRule {
    /// The password signs nobody in yet; the path asks for the code and finishes with it.
    Ask,
    /// The path cannot ask: the sign-in is refused.
    Refuse,
    /// The request runs signed out; the client signs in where it can ask.
    LeaveSignedOut,
    /// The credential stands for the account's sign-in on its own, or no account signs in.
    Skip,
}

/// The names of the paths in [`FACTOR_RULES`]: a path reads its row by its name ([`after_password`]).
pub mod path {
    /// The login form and `/rest/login`.
    pub const LOGIN_FORM: &str = "login form, /rest/login";
    /// The SSH admin shell's login dialog and the terminal's (`moqui term`).
    pub const SSH_DIALOG: &str = "SSH login dialog";
    /// PASS's public account sign-in.
    pub const PASS_ACCOUNT: &str = "PASS account sign-in";
    /// The account password as the SSH password.
    pub const SSH_PASSWORD: &str = "SSH password";
    /// The account password as a Git password over HTTP.
    pub const GIT_PASSWORD: &str = "Git over HTTP, password";
    /// The account password over DAV (`dav@account-password`).
    pub const DAV_PASSWORD: &str = "DAV, account password";
    /// HTTP Basic and the `authUsername`/`authPassword` parameters on any screen or REST request.
    pub const HTTP_BASIC: &str = "HTTP Basic, authUsername parameters";
    /// The `api_key`/`login_key` headers, the sockets and a Git access token.
    pub const KEYS: &str = "api_key, login_key headers; sockets; Git token";
    /// App passwords.
    pub const APP_PASSWORDS: &str = "app passwords";
    /// A user's SSH public key.
    pub const SSH_KEY: &str = "SSH public key";
    /// OIDC, OAuth and app SSO.
    pub const SSO: &str = "OIDC, OAuth, app SSO";
    /// A SIP device's digest.
    pub const SIP_DIGEST: &str = "SIP digest";
    /// Jobs, queued work and run-as.
    pub const INTERNAL: &str = "jobs, queued work, run-as";
}

/// The factor rule by path, as each path applied it before the core (§2.1). A path reads its row ([`after_password`]);
/// a new path adds one here.
pub const FACTOR_RULES: &[(&str, Credential, FactorRule)] = &[
    (path::LOGIN_FORM, Credential::Password, FactorRule::Ask),
    (path::SSH_DIALOG, Credential::Password, FactorRule::Ask),
    (path::PASS_ACCOUNT, Credential::Password, FactorRule::Ask),
    (path::SSH_PASSWORD, Credential::Password, FactorRule::Refuse),
    (path::GIT_PASSWORD, Credential::Password, FactorRule::Refuse),
    (path::DAV_PASSWORD, Credential::Password, FactorRule::Refuse),
    (path::HTTP_BASIC, Credential::Password, FactorRule::LeaveSignedOut),
    (path::KEYS, Credential::Key, FactorRule::Skip),
    (path::APP_PASSWORDS, Credential::AppPassword, FactorRule::Skip),
    (path::SSH_KEY, Credential::SshKey, FactorRule::Skip),
    (path::SSO, Credential::Sso, FactorRule::Skip),
    (path::SIP_DIGEST, Credential::SipDevice, FactorRule::Skip),
    (path::INTERNAL, Credential::Internal, FactorRule::Skip),
];

/// The factor rule of a path ([`FACTOR_RULES`]); a path not listed asks.
#[must_use]
pub fn factor_rule(path: &str) -> FactorRule {
    FACTOR_RULES
        .iter()
        .find(|(name, _, _)| *name == path)
        .map_or(FactorRule::Ask, |(_, _, rule)| *rule)
}

/// What a path does after the account's password passed ([`after_password`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterPassword {
    /// No second factor waits: the request is signed in.
    SignedIn,
    /// A second factor waits and the path asks for its code.
    AskCode,
    /// A second factor waits and the request runs signed out.
    SignedOut,
    /// A second factor waits and the path cannot ask: refused.
    Refused,
}

/// What `path` does once the password passed, `factor_pending` when the account waits for a second factor: the row of
/// [`FACTOR_RULES`] decides, so every password path reads the one table. A password path never skips a factor that
/// waits: a `Skip` row there is refused.
#[must_use]
pub fn after_password(path: &str, factor_pending: bool) -> AfterPassword {
    if !factor_pending {
        return AfterPassword::SignedIn;
    }
    match factor_rule(path) {
        FactorRule::Ask => AfterPassword::AskCode,
        FactorRule::LeaveSignedOut => AfterPassword::SignedOut,
        FactorRule::Refuse | FactorRule::Skip => AfterPassword::Refused,
    }
}

/// The credentials that are not a password plus a factor and still take the account's full authority, sealed
/// permissions included, each on the route that already gave it before the core (§3.6 "Credential scope"). Every other
/// such credential is refused the sealed permissions.
pub const SCOPE_EXCEPTIONS: &[(&str, &str)] = &[
    (
        "a device's key (desktop and mobile apps)",
        "made at the device's sign-in with the password and factor; every request of the app is signed by it \
         (SEC-CLI-107)",
    ),
    (
        "a login key of the signed-in session (`get_login_key`)",
        "made by a session that signed in: the browser's sockets and the terminal client sign in by it",
    ),
    (
        "an SSH key",
        "the SSH admin shell, the operator's route once the server is unsealed (§6)",
    ),
    (
        "an identity provider's sign-in",
        "a sign-in with the provider's own factors",
    ),
    (
        "a job, queued work, an internal run-as",
        "no credential: the work answers for itself",
    ),
];

/// The sealed permissions a narrow credential still holds, by the credential's own scope: the route an app password was
/// taken for, or the one service a key was made for (§3.6 "Credential scope"). Each is that route's own permission,
/// which it gave such a credential before the core; a narrow credential of any other scope holds none.
pub const NARROW_ALLOWED: &[(&str, &str, &str)] = &[
    (
        "LlmGatewayUse",
        "gateway",
        "the LLM gateway, whose sign-in takes a key made for it",
    ),
    (
        "LlmGatewayUse",
        "ai",
        "the LLM gateway, A2A and MCP, whose sign-in takes an app password made for them",
    ),
    (
        "SSH_SHELL",
        "terminal",
        "the moqui> command line of a terminal client (`moqui term`), whose sign-in takes a key made for it (an SSH \
         sign-in by app password never gets a shell)",
    ),
    (
        "TERMINAL_HOST",
        "terminal",
        "a program on the server's host, opened from a terminal client (`moqui term`) by the key made for it",
    ),
];

/// Whether the request's own sign-in may use the sealed permission `permission`: false when it signed in by an app
/// password, an access token or a key made for one service ([`SCOPE_EXCEPTIONS`] lists the credentials that are not so
/// narrow), unless the permission is that credential's scope's own ([`NARROW_ALLOWED`]).
#[must_use]
pub fn sealed_permission_allowed(permission: &str) -> bool {
    if !super::session::narrow_credential() {
        return true;
    }
    narrow_allows(&super::session::narrow_scope().unwrap_or_default(), permission)
}

/// Whether a narrow credential of `scope` holds the sealed permission `permission` ([`NARROW_ALLOWED`]). Several scopes,
/// separated by commas (an agent run that took messages under more than one credential), hold what each of them does.
#[must_use]
pub fn narrow_allows(scope: &str, permission: &str) -> bool {
    scope.split(',').all(|scope| {
        NARROW_ALLOWED
            .iter()
            .any(|(allowed, allowed_scope, _)| *allowed == permission && *allowed_scope == scope)
    })
}

fn text(row: &EntityValue, name: &str) -> String {
    row.get(name)
        .filter(|value| !value.is_null())
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default()
}

fn millis(row: &EntityValue, name: &str) -> Option<i64> {
    row.get(name)
        .filter(|value| !value.is_null())
        .and_then(super::value_millis)
}

#[cfg(test)]
#[path = "signin_core_tests.rs"]
mod tests;
