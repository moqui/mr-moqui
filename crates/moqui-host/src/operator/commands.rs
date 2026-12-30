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

//! The operator socket's commands (plans/archive/Sealed-Secrets.md §3.3): `status` for any peer; `init`, `unseal`,
//! `seal`, `rekey`, `recovery-shares` and `recovery-shares-keep`, `rotate-root`, `export-seal` and `secret-put`,
//! `secret-list`, `secret-rm` and `secret-accept` (S4), `rotate` and `keyring-reset` (S1, S2), `end-links`
//! ([`super::end_links`]), `git-lfs` ([`super::git_lfs`]), `factor-recovery` (docs/security/Factor-Recovery.md), and `listeners` and `listener`
//! (plans/archive/Runtime-Config.md §3.6, the ways back with no network listener; with `service`, a service carried
//! on a listener, §3.8) for root and the operator group ([`super::peer`]). A request is a JSON object with
//! `command` and that command's fields; the answer is `{"ok": true, ...}` or `{"ok": false, "error"}`. Passphrases,
//! shares and secret values are moved into zeroizing strings as soon as they are parsed, and never logged or
//! answered.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{Error, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::listeners::{Actor, Change};
use moqui_core::seal::{
    secrets, Init, Keeper, MethodKind, PreparedRecovery, Rekey, RekeyAuth, RotateRoot, SharesAuth, UnsealInput,
};
use moqui_lib::sync::lock;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::end_links::{self, Ask};
use super::git_lfs;
use super::peer::Access;

/// A request as it arrives. No `Debug`: it carries passphrases and shares, which are moved out of the parsed JSON
/// into zeroizing strings, never copied.
struct Request {
    command: String,
    method: Option<String>,
    passphrase: Option<Zeroizing<String>>,
    share: Option<Zeroizing<String>>,
    recovery: bool,
    take_shares: bool,
    /// `secret put --force`: replace the crypt pass; `keyring-reset --accept`.
    force: bool,
    /// `rotate --emergency`: previous signing keys verify nothing from now on.
    emergency: bool,
    /// The recovery shares of `rekey` and `rotate-root`; the `shamir` method's own of `recovery-shares`.
    shares: Vec<Zeroizing<String>>,
    /// What authorizes a `rekey`: `shares` (the default), `passphrase` (with `current_passphrase`) or `dev`.
    auth: Option<String>,
    /// The current `passphrase` seal's passphrase, for a `rekey` (`passphrase` is the new one) or `recovery-shares`.
    current_passphrase: Option<Zeroizing<String>>,
    /// A recovery bundle to restore (`init --from`).
    bundle: Option<String>,
    /// A secret's name and value (`secret put`, `secret rm`); a listener's name (`listener`); what `recovery-shares`
    /// answered to keep its shares with (`recovery-shares-keep`).
    name: Option<String>,
    value: Option<Zeroizing<String>>,
    /// `listener`: on or off, a new port and host, SSH's access mode, the reason, whether to end its connections now,
    /// the confirmations, and whether to keep the change in `runtime/.env` (true unless `persist` is false).
    enabled: Option<bool>,
    /// `listener`: a service carried on the listener switched in its place (`dav`), and the value that turns it on
    /// (`service_value`, one of its values: `dev` for Agent Code's socket). Not `value`, which is a secret's.
    service: Option<String>,
    service_value: Option<String>,
    port: Option<String>,
    host: Option<String>,
    ssh_access: Option<String>,
    reason: Option<String>,
    now: bool,
    confirm_public_http: bool,
    confirm_dependents: bool,
    persist: bool,
    /// `secret-accept`: the secrets the operator was shown and agreed to take, each with its row's generation; none
    /// asks what waits.
    listed: Option<Vec<(String, u64)>>,
    /// `end-links`: what to end, or why the request does not say it.
    end_links: Option<Result<Ask, String>>,
    /// `git-lfs`: what to check or move, or why the request does not say it.
    git_lfs: Option<Result<git_lfs::Ask, String>>,
}

impl Request {
    fn parse(line: &str) -> Result<Self, String> {
        let mut value: Value = serde_json::from_str(line).map_err(|err| format!("not a request: {err}"))?;
        let end_links = (value["command"] == "end-links").then(|| Ask::of(&value).map_err(|err| err.to_string()));
        let git_lfs = (value["command"] == "git-lfs").then(|| git_lfs::Ask::of(&value).map_err(|err| err.to_string()));
        let mut text = |name: &str| match value.get_mut(name).map(Value::take) {
            Some(Value::String(text)) => Some(text),
            _ => None,
        };
        let command = text("command").ok_or("a request names its command")?;
        let method = text("method");
        let passphrase = text("passphrase").map(Zeroizing::new);
        let auth = text("auth");
        let current_passphrase = text("current_passphrase").map(Zeroizing::new);
        let share = text("share").map(Zeroizing::new);
        let bundle = text("bundle");
        let name = text("name");
        let secret_value = text("value").map(Zeroizing::new);
        let port = text("port");
        let host = text("host");
        let ssh_access = text("access");
        let reason = text("reason");
        let service = text("service");
        let service_value = text("service_value");
        let shares = match value.get_mut("shares").map(Value::take) {
            Some(Value::Array(items)) => items
                .into_iter()
                .filter_map(|item| match item {
                    Value::String(text) => Some(Zeroizing::new(text)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let listed = value["listed"].as_array().map(|listed| {
            let one = |one: &Value| Some((one["name"].as_str()?.to_string(), one["held"].as_u64()?));
            listed.iter().filter_map(one).collect()
        });
        Ok(Self {
            command,
            listed,
            method,
            passphrase,
            auth,
            current_passphrase,
            share,
            recovery: value["recovery"] == Value::Bool(true),
            take_shares: value["take_shares"] == Value::Bool(true),
            force: value["force"] == Value::Bool(true),
            emergency: value["emergency"] == Value::Bool(true),
            shares,
            bundle,
            name,
            value: secret_value,
            enabled: value["enabled"].as_bool(),
            service,
            service_value,
            port,
            host,
            ssh_access,
            reason,
            now: value["now"] == Value::Bool(true),
            confirm_public_http: value["confirm_public_http"] == Value::Bool(true),
            confirm_dependents: value["confirm_dependents"] == Value::Bool(true),
            persist: value["persist"] != Value::Bool(false),
            end_links,
            git_lfs,
        })
    }
}

/// A command that changes the seal, the keys or the stored secrets, or gives them out, as its record names it: with
/// what it acts on, never a value.
struct Acted {
    what: String,
    /// The entity and the key its audit row is of; the seal's own are the keyring's `seal`.
    entity: &'static str,
    subject: String,
    /// A command that writes the rows of what it did itself, one a key (`rotate`, `retire`), and whose record says why
    /// it failed: the reasons name purposes and keys.
    own_rows: bool,
}

impl Acted {
    /// None for a command that changes nothing here, or keeps a record of its own (`listener`, `end-links`,
    /// `factor-recovery`).
    fn of(request: &Request) -> Option<Self> {
        let of_seal = |what: String| Self {
            what,
            entity: moqui_core::seal::keyring::ENTITY,
            subject: "seal".to_string(),
            own_rows: false,
        };
        let name = Self::name_of(request);
        let named = |command: &str, entity: &'static str| Self {
            what: format!("{command} {name}"),
            entity,
            subject: name.clone(),
            own_rows: false,
        };
        let method = || match request.method.as_deref().map(MethodKind::parse) {
            None => String::new(),
            Some(Ok(method)) => format!(" --method {}", method.name()),
            Some(Err(_)) => format!(" --method {REFUSED_NAME}"),
        };
        let forced = if request.force { " --force" } else { "" };
        let emergency = if request.emergency { " --emergency" } else { "" };
        Some(match request.command.as_str() {
            "init" if request.take_shares => of_seal("init --take-shares".to_string()),
            "init" if request.bundle.is_some() => of_seal("init --from".to_string()),
            "init" => of_seal(format!("init{}", method())),
            "unseal" if request.recovery => of_seal("unseal --recovery".to_string()),
            command @ ("unseal" | "seal" | "export-seal" | "recovery-shares" | "recovery-shares-keep") => {
                of_seal(command.to_string())
            }
            "rekey" => of_seal(format!("rekey{}", method())),
            "rotate-root" => of_seal(format!("rotate-root{forced}")),
            command @ ("secret-put" | "secret-rm" | "secret-accept") => Self {
                subject: secrets::canonical(&name),
                ..named(&command.replace('-', " "), secrets::ENTITY)
            },
            "keyring-reset" => named("keyring-reset", moqui_core::seal::keyring::ENTITY),
            "rotate" => Self {
                what: format!("rotate {name}{emergency}{forced}"),
                own_rows: true,
                ..named("rotate", moqui_core::seal::keyring::ENTITY)
            },
            "retire" => Self {
                own_rows: true,
                ..named("retire", moqui_core::seal::keyring::ENTITY)
            },
            "ssh-host-key" if !matches!(request.name.as_deref().map_or("", str::trim), "" | "status") => Self {
                subject: SSH_HOST_KEY.to_string(),
                ..named("ssh-host-key", secrets::ENTITY)
            },
            _ => return None,
        })
    }

    /// The name `request` acts on, where the command takes it: one that is refused is not written down, as it may be
    /// something else, a value given in the name's place.
    fn name_of(request: &Request) -> String {
        use moqui_core::seal::keyring::purpose;
        let name = request.name.as_deref().unwrap_or_default().trim();
        let taken = match request.command.as_str() {
            "rotate" => name == "all" || purpose(name).is_ok(),
            "keyring-reset" => name == "all" || purpose(name).is_ok(),
            "retire" => name
                .rsplit_once('.')
                .is_some_and(|(of, generation)| purpose(of).is_ok() && generation.parse::<u64>().is_ok()),
            "ssh-host-key" => matches!(name, "next" | "switch"),
            _ => secrets::given_name(name).is_ok(),
        };
        if taken { name } else { REFUSED_NAME }.to_string()
    }

    /// Record how it ended, for the peer `uid`: a line of the audit log, and a row of the audit table with `facade`,
    /// where the database is open and the command has not written its own.
    fn record(&self, facade: Option<&EntityFacade>, uid: u32, outcome: &str) {
        self.log(uid, outcome);
        if let Some(facade) = facade {
            self.row(facade, uid, outcome);
        }
    }

    /// The line of the audit log.
    fn log(&self, uid: u32, outcome: &str) {
        let line = format!("Operator command {:?} by uid {uid}: {outcome}", self.what);
        super::syslog::write(&line);
        tracing::warn!(target: moqui_core::live_settings::AUDIT, "{line}");
    }

    /// The row of the audit table.
    fn row(&self, facade: &EntityFacade, uid: u32, outcome: &str) {
        let summary = format!("{}: {outcome}, by moqui operator (uid {uid})", self.what);
        moqui_core::service::keys::audit_operator(facade, self.entity, &self.subject, &summary);
    }

    /// The row of a seal that is done, with the database that was open before it, written on a thread of its own: a
    /// database that does not answer holds the operator's answer up for [`SEAL_ROW`] at most.
    fn row_after_seal(self, facade: EntityFacade, uid: u32, outcome: String) {
        let (written, wait) = std::sync::mpsc::channel();
        let started = std::thread::Builder::new()
            .name("moqui-operator-audit".to_string())
            .spawn(move || {
                self.row(&facade, uid, &outcome);
                let _ = written.send(());
            });
        if started.is_err() || wait.recv_timeout(SEAL_ROW).is_err() {
            tracing::error!(
                "The audit row of the seal was not written within {} s: the audit log has its record",
                SEAL_ROW.as_secs()
            );
        }
    }

    /// How the command that gave `answer` ended. Why another than a rotation failed is in the operator's answer alone.
    fn outcome(&self, answer: &Result<Value, Error>) -> String {
        match answer {
            Err(err) if self.own_rows && self.subject != REFUSED_NAME => format!("failed: {}", err.message()),
            Err(_) => "failed".to_string(),
            Ok(answer) if answer["removed"] == Value::Bool(false) => "done, there was none".to_string(),
            Ok(_) if self.what == "recovery-shares" => "a new set shown, not kept yet".to_string(),
            // a share that is not the last one opens nothing yet
            Ok(answer) if self.what.starts_with("unseal") && answer["status"]["state"] != "unsealed" => format!(
                "a share taken, {} of {}, not unsealed yet",
                answer["status"]["entered"], answer["status"]["needed"]
            ),
            Ok(answer) => match answer["failed"].as_array().map_or(0, Vec::len) {
                0 => "done".to_string(),
                failed => format!("done, but for {failed}"),
            },
        }
    }
}

/// How long recovery shares that were shown wait for the operator to say that they have them.
const SHOWN_FOR: Duration = Duration::from_secs(30 * 60);

/// The recovery shares that `recovery-shares` showed last, not kept yet: no share, but what the seal takes of them.
struct ShownShares {
    /// What the one who was shown them keeps them with.
    token: Zeroizing<String>,
    uid: u32,
    seal: PathBuf,
    at: Instant,
    prepared: PreparedRecovery,
}

static SHOWN_SHARES: Mutex<Option<ShownShares>> = Mutex::new(None);

/// What the record of a command has in the place of a name, or a method, that was not taken.
const REFUSED_NAME: &str = "(a name that is not taken)";

/// How long the audit row of a seal may keep the operator waiting for the answer.
const SEAL_ROW: Duration = Duration::from_secs(3);

/// Run one request line for a peer with `access` whose user id is `uid`, which the record of a command that changes
/// something names ([`Acted`], the audit log of a listener change).
pub(crate) fn run(keeper: &Keeper, access: Access, uid: u32, line: &str) -> Value {
    let request = match Request::parse(line) {
        Ok(request) => request,
        Err(err) => return refusal(&err),
    };
    if request.command != "status" && access != Access::All {
        tracing::warn!(
            "Operator socket: {} refused to a peer that may run only status (the server's own user)",
            request.command
        );
        if request.command == "listener" {
            audit_refused(&request, uid, "statusOnly");
        }
        if let Some(acted) = Acted::of(&request) {
            acted.record(database(keeper).as_ref(), uid, "refused, this user may run only status");
        }
        return refusal("refused: this user may run only status (root or the operator group may run the others)");
    }
    let acted = Acted::of(&request);
    let sealing = request.command == "seal";
    let asking = request.command == "secret-accept" && request.listed.is_none();
    // the keys are dropped before anything waits for the database, which the seal then closes
    let open = if sealing { database(keeper) } else { None };
    if let Some(acted) = acted.as_ref().filter(|_| sealing) {
        acted.log(uid, "asked");
    }
    let answer = command(keeper, uid, request);
    // what waits was only shown
    if let Some(acted) = acted.filter(|_| !(asking && answer.is_ok())) {
        let outcome = acted.outcome(&answer);
        if sealing {
            acted.log(uid, &outcome);
            if let Some(facade) = open {
                acted.row_after_seal(facade, uid, outcome);
            }
        } else {
            // a server that is not up yet has the log alone
            let rows = database(keeper).filter(|_| answer.is_err() || !acted.own_rows);
            acted.record(rows.as_ref(), uid, &outcome);
        }
    }
    match answer {
        Ok(answer) => answer,
        Err(err) => refusal(&err.to_string()),
    }
}

fn refusal(error: &str) -> Value {
    json!({"ok": false, "error": error})
}

/// A refused `listener` request on the audit log, as a refused change is, with the socket's peer
/// ([`moqui_core::listeners::audit_refused`]): the listener, or its service (`HTTPS's dav`).
fn audit_refused(request: &Request, uid: u32, code: &str) {
    moqui_core::listeners::audit_refused(
        &moqui_core::listeners::subject_of(request.name.as_deref().unwrap_or_default(), request.service.as_deref()),
        &Actor::Operator { uid },
        request.enabled,
        code,
        request.reason.as_deref().unwrap_or_default(),
    );
}

fn command(keeper: &Keeper, uid: u32, request: Request) -> Result<Value, Error> {
    let status = |keeper: &Keeper| serde_json::to_value(keeper.status()).unwrap_or(Value::Null);
    match request.command.as_str() {
        "status" => Ok(json!({"ok": true, "status": status(keeper)})),
        "init" => {
            if request.take_shares {
                let shares =
                    keeper
                        .take_shares()
                        .map_err(|err| match of_runtime(keeper, crate::manage_link::holders_of) {
                            Some(url) => Error::new(format!(
                        "no recovery shares are held: the holders of this instance's environment have them, one each, \
                         from its manager ({url})"
                    )),
                            None => err,
                        })?;
                return Ok(json!({"ok": true, "recovery_shares": texts(&shares), "status": status(keeper)}));
            }
            if let Some(bundle) = request.bundle {
                let restored = keeper.restore(&bundle)?;
                return Ok(json!({
                    "ok": true,
                    "status": status(keeper),
                    "bundle_created": restored.created,
                    "bundle_database": restored.database,
                    "other_database": restored.other_database,
                }));
            }
            let method = match request.method.filter(|method| !method.is_empty()) {
                Some(method) => method,
                None if !keeper.conf().method.is_empty() => keeper.conf().method,
                None => {
                    return Err(Error::new(
                        "name the unseal method: init --method tpm|kms|transit|passphrase|shamir|dev",
                    ))
                }
            };
            let issued = keeper.init(Init {
                method: MethodKind::parse(&method)?,
                passphrase: request.passphrase,
            })?;
            Ok(json!({
                "ok": true,
                "recovery_shares": texts(&issued.recovery_shares),
                "method_shares": texts(&issued.method_shares),
                "status": status(keeper),
            }))
        }
        "unseal" => {
            let input = match (request.passphrase, request.share) {
                (Some(passphrase), _) => UnsealInput::Passphrase(passphrase),
                (None, Some(share)) if request.recovery => UnsealInput::Recovery(share),
                (None, Some(share)) => UnsealInput::Share(share),
                (None, None) => UnsealInput::Automatic,
            };
            let status = keeper.unseal(input)?;
            Ok(json!({"ok": true, "status": status}))
        }
        "seal" => {
            keeper.seal();
            Ok(json!({"ok": true, "status": status(keeper)}))
        }
        "rekey" => {
            let method = request.method.filter(|method| !method.is_empty()).ok_or_else(|| {
                Error::new("name the new unseal method: rekey --method tpm|kms|transit|passphrase|shamir|dev")
            })?;
            let auth = match request.auth.as_deref().unwrap_or("shares") {
                "shares" => RekeyAuth::RecoveryShares(request.shares),
                "passphrase" => RekeyAuth::Passphrase(
                    request
                        .current_passphrase
                        .ok_or_else(|| Error::new("rekey by the passphrase: give the current one"))?,
                ),
                "dev" => RekeyAuth::Dev,
                other => {
                    return Err(Error::new(format!(
                        "rekey is authorized by shares, passphrase or dev, not {other}"
                    )))
                }
            };
            let issued = keeper.rekey(Rekey {
                auth,
                method: MethodKind::parse(&method)?,
                passphrase: request.passphrase,
            })?;
            let warning = settled(keeper);
            Ok(json!({
                "ok": true,
                "method_shares": texts(&issued.method_shares),
                "recovery_shares": texts(&issued.recovery_shares),
                "status": status(keeper),
                "warning": warning,
            }))
        }
        "recovery-shares" => {
            not_managed(keeper)?;
            // what opens the seal now; an automatic method opens it for root, not for the operator group
            let auth = match (request.current_passphrase, request.shares) {
                (Some(passphrase), _) => SharesAuth::Passphrase(passphrase),
                (None, shares) if !shares.is_empty() => SharesAuth::MethodShares(shares),
                _ if uid == 0 => SharesAuth::HostRoot,
                _ => {
                    return Err(Error::new(
                        "new recovery shares open the seal by themselves: with an automatic method only root makes them \
                         (run this as root), and otherwise the current passphrase or the shamir method's shares authorize \
                         them",
                    ))
                }
            };
            // shown first, and kept once the operator says that they have them: until then the old ones open the seal
            let (prepared, shares) = keeper.new_recovery_shares(&auth)?;
            let token = secrets::random_password()?;
            *lock(&SHOWN_SHARES) = Some(ShownShares {
                token: token.clone(),
                uid,
                seal: keeper.path().to_path_buf(),
                at: Instant::now(),
                prepared,
            });
            Ok(json!({"ok": true, "recovery_shares": texts(&shares), "keep": token.as_str()}))
        }
        "recovery-shares-keep" => {
            let shown = lock(&SHOWN_SHARES).take_if(|shown| {
                shown.uid == uid
                    && shown.seal == keeper.path()
                    && request.name.as_deref() == Some(shown.token.as_str())
                    && shown.at.elapsed() < SHOWN_FOR
            });
            let shown = shown.ok_or_else(|| {
                Error::new(
                    "these recovery shares are not kept: they were made too long ago, or others were made after them. The \
                     ones from before still open the seal; run `moqui operator recovery-shares` again",
                )
            })?;
            keeper.commit_recovery_shares(shown.prepared).map_err(|err| {
                Error::new(format!(
                    "these recovery shares are not kept: {err}. The ones from before still open the seal, and these open \
                     nothing: throw them away. Look at the owner, the mode and the free space of runtime/db, and run \
                     `moqui operator recovery-shares` again"
                ))
            })?;
            Ok(json!({"ok": true, "status": status(keeper)}))
        }
        "rotate-root" => {
            // the root key every member's seal.json holds: not rotated on one member alone unless forced, and refused
            // when the members cannot be read (§3.3)
            let peers = moqui_core::seal::rotate::cluster_check(
                database(keeper).map(|facade| moqui_core::cluster::live_peers(&facade)),
                request.force,
            )?;
            if !peers.is_empty() {
                tracing::warn!(
                    "Alert: rotate-root forced on a member of a cluster: this member's root key now differs from that \
                     of {}",
                    peers.join(", ")
                );
            }
            let issued = keeper.rotate_root(RotateRoot {
                shares: request.shares,
                passphrase: request.passphrase,
            })?;
            let warning = settled(keeper);
            Ok(json!({
                "ok": true,
                "method_shares": texts(&issued.method_shares),
                "status": status(keeper),
                "warning": warning,
            }))
        }
        "export-seal" => {
            let bundle = keeper.export_bundle()?;
            // the embedded cluster's password is made at the database's first open, after init: a bundle made before it
            // has none, and restores a seal that cannot reach that cluster
            let has_password = keeper
                .seal_file()
                .is_some_and(|seal| seal.bootstrap.contains_key(secrets::DATASOURCE_PASSWORD));
            let warning = (!has_password).then_some(
                "the bundle holds no datasource password: on the embedded cluster, export it again once the server \
                 serves (its password is made at the database's first open)",
            );
            Ok(json!({"ok": true, "bundle": bundle, "warning": warning}))
        }
        "secret-put" => {
            let name = secret_name(request.name)?;
            let value = request
                .value
                .filter(|value| !value.is_empty())
                .ok_or_else(|| Error::new("secret put needs a value"))?;
            let warning = secrets::operator_put(keeper, database(keeper).as_ref(), &name, &value, request.force)?;
            Ok(json!({"ok": true, "name": secrets::canonical(&name), "warning": warning}))
        }
        "secret-list" => {
            let listed = secrets::list_from(keeper, database(keeper).as_ref())?;
            Ok(json!({"ok": true, "secrets": listed}))
        }
        "secret-rm" => {
            let name = secret_name(request.name)?;
            let (removed, warning) = secrets::operator_remove(keeper, database(keeper).as_ref(), &name)?;
            Ok(json!({"ok": true, "removed": removed, "warning": warning}))
        }
        "secret-accept" => {
            let name = secret_name(request.name)?;
            match request.listed {
                Some(listed) => accept(keeper, database(keeper), &listed),
                None => {
                    let waiting = secrets::waiting(keeper, &open_database(database(keeper))?, &name)?;
                    Ok(json!({"ok": true, "waiting": waiting}))
                }
            }
        }
        "listeners" => {
            let factory = serving(keeper)?;
            Ok(json!({"ok": true, "listeners": moqui_core::listeners::rows(&factory, None)}))
        }
        "surface" => {
            let factory = serving(keeper)?;
            Ok(json!({"ok": true, "surface": moqui_core::surface::report(&factory)}))
        }
        "listener" => listener(keeper, uid, request),
        "end-links" => {
            let ask = request
                .end_links
                .unwrap_or_else(|| Err("name the kinds to end".to_string()))
                .map_err(Error::new)?;
            end_links::serving(&serving(keeper)?, &ask, uid).map_err(|err| Error::new(err.to_string()))
        }
        "git-lfs" => {
            let ask = request
                .git_lfs
                .unwrap_or_else(|| Err("name what to do: git-lfs check | git-lfs move".to_string()))
                .map_err(Error::new)?;
            git_lfs::serving(&serving(keeper)?, &ask).map_err(|err| Error::new(err.to_string()))
        }
        "factor-recovery" => factor_recovery(keeper, uid, request.name.as_deref().map_or("", str::trim)),
        "factor-recovery-start" => factor_recovery_start(keeper, uid, &request),
        "ssh-host-key" => ssh_host_key(keeper, request.name.as_deref().unwrap_or("status").trim()),
        "rotate" => {
            let purpose = request
                .name
                .filter(|purpose| !purpose.trim().is_empty())
                .ok_or_else(|| Error::new("name the purpose: rotate <purpose>|all [--emergency] [--force]"))?;
            let facade = database(keeper).ok_or_else(|| Error::new("this server does not serve yet"))?;
            let emergency = request.emergency;
            let purpose = purpose.trim();
            // an audit row for each rotation, and each that failed among all, with no value, as the Keys screen writes;
            // a rotation refused as a whole has the command's own record
            let by = format!(" by moqui operator (uid {uid})");
            let audit = |name: &str, summary: String| {
                moqui_core::service::keys::audit_rotation(&facade, name, &format!("{summary}{by}"));
            };
            let in_emergency = if emergency { " in an emergency" } else { "" };
            let mut answer = if purpose == "all" {
                let rotated = moqui_core::seal::keyring::rotate_all_with(keeper, &facade, emergency, request.force)?;
                let (done, failed): (Vec<_>, Vec<_>) = rotated.into_iter().partition(Result::is_ok);
                let done: Vec<_> = done.into_iter().filter_map(Result::ok).collect();
                let failed: Vec<_> = failed.into_iter().filter_map(Result::err).collect();
                for rotated in &done {
                    audit(&rotated.purpose, format!("rotated to {}{in_emergency}", rotated.key_id));
                }
                for message in &failed {
                    audit("all", format!("rotation failed{in_emergency}: {message}"));
                }
                // answered whole, so the client names each purpose rotated and each one that failed
                json!({"ok": true, "rotated": done, "failed": failed})
            } else {
                let rotated =
                    moqui_core::seal::keyring::rotate_with(keeper, &facade, purpose, emergency, request.force)?;
                audit(&rotated.purpose, format!("rotated to {}{in_emergency}", rotated.key_id));
                json!({"ok": true, "rotated": [rotated]})
            };
            if emergency {
                // the operator is told what to change at the providers (§3.11)
                answer["external"] = json!(moqui_core::service::keys::conf_secrets(
                    moqui_core::context::conf_schema::Secret::Kept
                ));
            }
            if emergency && moqui_core::service::keys::emergency_ends_sessions(purpose) {
                // every session ends: a session's signature under the refused key verifies nothing now
                match serving(keeper)
                    .and_then(|factory| moqui_core::user::session::end_every_session(&factory, &facade))
                {
                    Ok(ended) => {
                        answer["sessionsEnded"] = json!(ended.sessions);
                        answer["accountsNotEnded"] = json!(ended.accounts_not_ended);
                    }
                    Err(err) => {
                        tracing::error!(error = %err, "the sessions were not ended after an emergency rotation");
                        answer["sessionsNotEnded"] = json!(true);
                    }
                }
            }
            Ok(answer)
        }
        "retire" => {
            let key_id = request.name.as_deref().map_or("", str::trim);
            if key_id.is_empty() {
                return Err(Error::new("name the replaced key: retire <purpose>.<generation>"));
            }
            let facade = database(keeper).ok_or_else(|| Error::new("this server does not serve yet"))?;
            moqui_core::seal::keyring::retire(keeper, &facade, key_id)?;
            moqui_core::service::keys::audit_rotation(
                &facade,
                key_id.rsplit_once('.').map_or(key_id, |(purpose, _)| purpose),
                &format!("{key_id} destroyed by moqui operator (uid {uid})"),
            );
            Ok(json!({"ok": true}))
        }
        "keyring-reset" => {
            let purpose = request
                .name
                .filter(|purpose| !purpose.trim().is_empty())
                .ok_or_else(|| Error::new("name the purpose: keyring-reset <purpose> --accept"))?;
            if !request.force {
                return Err(Error::new(RESET_UNACCEPTED));
            }
            let facade = database(keeper).ok_or_else(|| Error::new("this server does not serve yet"))?;
            reset(keeper, &facade, purpose.trim())
        }
        other => Err(Error::new(format!("unknown operator command {other:?}"))),
    }
}

/// The answer to a `keyring-reset` without `--accept`.
pub(super) const RESET_UNACCEPTED: &str =
    "a keyring reset leaves every value written under the lost keys unreadable: add --accept";

/// `keyring-reset`, accepted: of one purpose, or with `all` of each whose keys the database holds and none opens
/// (`moqui_core::seal::keyring::accept_reset_all`).
pub(super) fn reset(keeper: &Keeper, facade: &moqui_core::entity::EntityFacade, purpose: &str) -> Result<Value, Error> {
    let (key_ids, unopened) = if purpose == "all" {
        moqui_core::seal::keyring::accept_reset_all(keeper, facade)?
    } else {
        let key_id = moqui_core::seal::keyring::accept_reset(keeper, facade, purpose)?;
        (
            vec![key_id],
            moqui_core::seal::keyring::unopened_secrets(keeper, facade)?,
        )
    };
    tracing::warn!(
        "Operator: the keyring's keys were reset ({purpose}): {}",
        key_ids.join(", ")
    );
    Ok(json!({"ok": true, "keyId": key_ids.join(", "), "unopened": unopened}))
}

/// A service of the recovery of a lost second factor, run for this command (docs/security/Factor-Recovery.md); its refusal,
/// `applied` false with a reason, is an error.
fn recovery_call(keeper: &Keeper, uid: u32, service: &str, parameters: &[(&str, String)]) -> Result<Value, Error> {
    let factory = serving(keeper)?;
    let parameters = parameters
        .iter()
        .map(|(name, value)| ((*name).to_string(), moqui_lib::object::Value::string(value.as_str())))
        .collect();
    let name = format!("org.moqui.impl.FactorRecoveryServices.{service}");
    let out = moqui_core::service::call_as_operator(&factory, uid, &name, &parameters)?;
    let out = moqui_lib::json::to_json(&moqui_lib::object::Value::Map(out.into_iter().collect()));
    if out["applied"].as_bool() == Some(false) {
        return Err(Error::new(out["reason"].as_str().unwrap_or("refused")));
    }
    Ok(out)
}

/// `factor-recovery`: the recoveries of lost second factors that wait for a second administrator (`recoveries`), or with a
/// recovery's id its approval, which the service gives only where no second administrator could. It writes the audit row,
/// with this `uid`.
fn factor_recovery(keeper: &Keeper, uid: u32, id: &str) -> Result<Value, Error> {
    if id.is_empty() {
        let out = recovery_call(keeper, uid, "find#WaitingApprovals", &[])?;
        return Ok(json!({"ok": true, "recoveries": out["recoveryList"]}));
    }
    recovery_call(
        keeper,
        uid,
        "approve#ByOperator",
        &[("factorRecoveryId", id.to_string())],
    )?;
    Ok(json!({"ok": true, "approved": id}))
}

/// `factor-recovery-start`: the recovery of the account `name` by the operator, who verified the person (`method`, and the
/// note in `reason`), only where no administrator could do it; the code is in the answer, this once.
fn factor_recovery_start(keeper: &Keeper, uid: u32, request: &Request) -> Result<Value, Error> {
    let text = |value: &Option<String>| value.as_deref().map_or("", str::trim).to_string();
    let method = match text(&request.method).as_str() {
        "in-person" => "FvmInPerson",
        "video-call" => "FvmVideoCall",
        "phone-call" => "FvmPhoneCall",
        _ => {
            return Err(Error::new(
                "say how you verified the person: --verified in-person|video-call|phone-call",
            ))
        }
    };
    let out = recovery_call(
        keeper,
        uid,
        "start#ByOperator",
        &[
            ("username", text(&request.name)),
            ("verifyMethodEnumId", method.to_string()),
            ("verifyNote", text(&request.reason)),
            // the address the links of the server's mails start with
            ("rootUrl", serving(keeper)?.webapp_root_url("webroot")),
        ],
    )?;
    Ok(json!({
        "ok": true,
        "username": out["username"],
        "code": out["recoveryCode"],
        "expires": out["codeExpireText"],
        "told": out["personTold"],
    }))
}

/// `listener`: one listener turned on or off, moved or set, or with `service` one service carried on it turned on or
/// off in its place (its switch alone, the value `service_value` names to turn it on), as the listener services do it
/// ([`moqui_core::listeners::change`], which refuses a port, host, access or `now` with a service), by the operator
/// socket: its own access is the authorization, and as it needs no network listener it is itself a way back, so the
/// lockout guard does not apply; the public HTTP and dependents confirmations do, and turning one off needs a reason.
/// The request's own fields are checked first: a listener named, a `service` that, when present, names one (a blank one
/// would read as none and switch the whole listener, with no lockout guard here), and a state. A refusal answers
/// `reason_code` and, for a guard, `confirm`.
fn listener(keeper: &Keeper, uid: u32, request: Request) -> Result<Value, Error> {
    let refused = |code: &str, error: Error| {
        audit_refused(&request, uid, code);
        Err(error)
    };
    let Some(name) = request.name.clone().filter(|name| !name.trim().is_empty()) else {
        return refused("invalid", Error::new("name the listener: listener <name> on|off"));
    };
    if request
        .service
        .as_deref()
        .is_some_and(|service| service.trim().is_empty())
    {
        return refused("invalid", Error::new("name the service: --service NAME"));
    }
    let Some(enabled) = request.enabled else {
        return refused(
            "invalid",
            Error::new("say whether to turn it on or off: listener <name> on|off"),
        );
    };
    let factory = match serving(keeper) {
        Ok(factory) => factory,
        Err(err) => return refused("notServing", err),
    };
    let settings: BTreeMap<String, String> = request
        .ssh_access
        .into_iter()
        .map(|access| ("access".to_string(), access))
        .collect();
    let change = Change {
        name,
        enabled,
        port: request.port,
        host: request.host,
        settings,
        reason: request.reason.unwrap_or_default(),
        persist: request.persist,
        end_now: request.now,
        confirm_lockout: false,
        confirm_public_http: request.confirm_public_http,
        confirm_dependents: request.confirm_dependents,
        service: request.service,
        service_value: request.service_value,
        // this server's own way back, with no network: a change for every member is made from a signed-in session
        // (set#Listener's allMembers), which core refuses from here (plans/archive/Runtime-Config.md §3.6, RC10)
        all_members: false,
    };
    match moqui_core::listeners::change(&factory, &change, &Actor::Operator { uid }) {
        Ok(answer) => Ok(json!({"ok": true, "answer": answer.to_json()})),
        Err(refused) => {
            let flag = refused.kind.confirmation().map(confirm_flag);
            let error = match flag {
                Some(flag) => format!("{}. From the operator socket: add {flag}", refused.message),
                None => refused.message,
            };
            Ok(json!({"ok": false, "error": error, "reason_code": refused.kind.code(), "confirm": flag}))
        }
    }
}

/// The client's flag of a confirmation the services name by parameter.
fn confirm_flag(parameter: &str) -> &'static str {
    match parameter {
        "confirmPublicHttp" => "--confirm-public-http",
        "confirmDependents" => "--confirm-dependents",
        _ => "",
    }
}

/// The SSH host key, and the one being rolled in (§3.11): made by `ssh-host-key next`, shown so clients can trust it
/// before the switch, and made the host key by `ssh-host-key switch`.
const SSH_HOST_KEY: &str = "ssh-server@host-key";
const SSH_HOST_KEY_NEXT: &str = "ssh-server@host-key-next";

/// One `ssh-host-key next` or `switch` at a time, so the fingerprint one operator is shown is the key that is kept.
static SSH_HOST_KEY_ROLL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The value the conf files or the environment give `selector`, which the SSH listener takes before the seal's store
/// (`factory.secret`): a roll in the store would not be served while one is there.
fn conf_given(factory: &ExecutionContextFactory, selector: &str) -> Option<Zeroizing<String>> {
    factory
        .conf_value_files(selector)
        .filter(|found| !secrets::left_to_store(&found.value))
        .map(|found| Zeroizing::new(found.value))
}

/// Why a roll of `selector` in the store would not be served: the conf files or the environment give it.
fn conf_given_refusal(selector: &str) -> Error {
    let env = format!("moqui_conf__{}", selector.replace(['/', '@'], "__").replace('-', "_"));
    Error::new(format!(
        "{selector} is given by the conf files or the environment ({env}), which the SSH listener reads before the \
         seal's store: remove it there to roll the host key in the store, or roll it there by hand"
    ))
}

/// `moqui operator ssh-host-key status|next|switch` (plans/archive/Sealed-Secrets.md §3.11): an SSH server offers one key of an
/// algorithm, so a new host key is published first and switched to later. `next` makes the coming key (or keeps the
/// one made before) and gives its fingerprint, for clients' `known_hosts` and the cluster's peers; `switch` makes it the
/// host key, taken at the SSH listener's next bind (`listener ssh off` and `on`, or a restart); `status` shows both,
/// each as the listener reads it (the conf files or the environment before the store), and makes no key. `next` and
/// `switch` are refused while the conf files or the environment give the key, since the store's would not be served.
fn ssh_host_key(keeper: &Keeper, action: &str) -> Result<Value, Error> {
    let factory = serving(keeper)?;
    let facade = database(keeper);
    let read = |selector: &str| -> Result<(Option<Zeroizing<String>>, &'static str), Error> {
        match conf_given(&factory, selector) {
            Some(given) => Ok((Some(given), "conf")),
            None => Ok((secrets::stored(&factory, selector)?, "store")),
        }
    };
    if action == "status" {
        let (current, current_from) = read(SSH_HOST_KEY)?;
        let (next, next_from) = read(SSH_HOST_KEY_NEXT)?;
        return Ok(json!({
            "ok": true,
            "current": current.as_deref().map(|key| ssh_fingerprint(key)).transpose()?,
            "currentFrom": current.as_ref().map(|_| current_from),
            "next": next.as_deref().map(|key| ssh_fingerprint(key)).transpose()?,
            "nextFrom": next.as_ref().map(|_| next_from),
        }));
    }
    if !matches!(action, "next" | "switch") {
        return Err(Error::new(format!(
            "ssh-host-key takes status, next or switch, not {action}"
        )));
    }
    let _roll = SSH_HOST_KEY_ROLL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for selector in [SSH_HOST_KEY, SSH_HOST_KEY_NEXT] {
        if conf_given(&factory, selector).is_some() {
            return Err(conf_given_refusal(selector));
        }
    }
    let next = secrets::stored(&factory, SSH_HOST_KEY_NEXT)?;
    if action == "next" {
        let next = match next {
            Some(next) => next,
            None => {
                let made = secrets::random_secret()?;
                secrets::operator_put(keeper, facade.as_ref(), SSH_HOST_KEY_NEXT, &made, true)?;
                tracing::warn!("Operator: a new SSH host key was made, to be switched to later");
                made
            }
        };
        return Ok(json!({"ok": true, "next": ssh_fingerprint(&next)?}));
    }
    let next = next.ok_or_else(|| Error::new("no SSH host key waits: make one with `ssh-host-key next`"))?;
    let fingerprint = ssh_fingerprint(&next)?;
    secrets::operator_put(keeper, facade.as_ref(), SSH_HOST_KEY, &next, true)?;
    secrets::operator_remove(keeper, facade.as_ref(), SSH_HOST_KEY_NEXT)?;
    tracing::warn!("Operator: the SSH host key was switched to {fingerprint}; the listener takes it at its next bind");
    Ok(json!({"ok": true, "current": fingerprint}))
}

/// The SHA-256 fingerprint of an SSH host key as the conf and the store keep it.
fn ssh_fingerprint(text: &str) -> Result<String, Error> {
    #[cfg(feature = "ssh")]
    {
        crate::ssh::server::host_key(text)
            .map(|key| key.public_key().fingerprint(russh::keys::HashAlg::Sha256).to_string())
            .map_err(|err| Error::new(err.message().to_string()))
    }
    #[cfg(not(feature = "ssh"))]
    {
        let _ = text;
        Err(Error::new("this server is built without the SSH server"))
    }
}

/// The server this keeper's runtime runs, once it serves: its listeners are what `listeners` and `listener` act on.
fn serving(keeper: &Keeper) -> Result<Arc<ExecutionContextFactory>, Error> {
    keeper
        .path()
        .parent()
        .and_then(|db| db.parent())
        .and_then(|runtime| ExecutionContextFactory::running().filter(|factory| factory.runtime_dir() == runtime))
        .ok_or_else(|| {
            Error::new(
                "this server does not serve yet (it is sealed or starting): its listeners open once it is unsealed, \
                 as the conf and runtime/.env say",
            )
        })
}

/// What `ask` says of the runtime directory of `keeper`'s seal.
fn of_runtime(keeper: &Keeper, ask: fn(&std::path::Path) -> Option<String>) -> Option<String> {
    keeper.path().parent()?.parent().and_then(ask)
}

/// Refuse new recovery shares on an instance that is paired with a manager: it seals each share to a holder and knows
/// the set by them, so one made here would leave its holders with shares that open nothing.
fn not_managed(keeper: &Keeper) -> Result<(), Error> {
    match of_runtime(keeper, crate::manage_link::manager_of) {
        None => Ok(()),
        Some(url) => Err(Error::new(format!(
            "the recovery shares of this instance are its manager's to replace ({url}), which gives each to a holder: \
             change there who is in the recovery group of its environment (recoveryUserGroupId, System › Instances), and \
             the instance makes a new set for them (docs/Run-Deploy.md, Managed instances)"
        ))),
    }
}

/// Move the database's rows to the keys of a new root key now, where this server serves, and the rest of the way in the
/// background: what the operator has to do for it, if anything. With no server the next start does it.
fn settled(keeper: &Keeper) -> Option<String> {
    use moqui_core::seal::settle::{self, Settled};
    let factory = serving(keeper).ok()?;
    let facade = factory.entity()?;
    let answer = match settle::settle(keeper, &facade) {
        Ok(Settled::Waiting(members)) => Some(format!(
            "the keyring's keys and the stored secrets stay under the keys the old root key opened until {} are \
             restored from this server's new recovery bundle: rotate the keys after that",
            members.join(", ")
        )),
        Ok(Settled::Done | Settled::Moving) => None,
        Err(err) => Some(format!(
            "the keyring's keys and the stored secrets were not all moved to the new root key's keys: {} (it is tried \
             again each minute; the log says when it is done)",
            err.message()
        )),
    };
    settle::start(&factory);
    answer
}

/// `secret accept` of `name` ([`secrets::given_name`]) on the database `facade` of a server that is stopped, recorded
/// for the user `uid` as [`run`] does: what waits is taken when `agreed` says so of its list, and `declined` answered
/// else.
pub(super) fn accept_stopped(
    keeper: &Keeper,
    facade: Option<EntityFacade>,
    name: &str,
    uid: u32,
    agreed: impl FnOnce(&Value) -> bool,
) -> Result<Value, Error> {
    let asked = open_database(facade.clone()).and_then(|facade| secrets::waiting(keeper, &facade, name));
    let answer = match asked {
        Ok(waiting) if !agreed(&json!(waiting)) => return Ok(json!({"ok": true, "declined": true})),
        Ok(waiting) => {
            let listed: Vec<_> = waiting.into_iter().map(|one| (one.name, one.held)).collect();
            accept(keeper, facade.clone(), &listed)
        }
        Err(err) => Err(err),
    };
    let acted = Acted {
        what: format!("secret accept {name}"),
        entity: secrets::ENTITY,
        subject: secrets::canonical(name),
        own_rows: false,
    };
    acted.record(facade.as_ref(), uid, &acted.outcome(&answer));
    answer
}

/// `keyring-reset` of `purpose` or `all`, accepted, on the database `facade` of a server that is stopped, recorded for the
/// user `uid` as [`run`] does.
pub(super) fn reset_stopped(
    keeper: &Keeper,
    facade: Option<EntityFacade>,
    purpose: &str,
    uid: u32,
) -> Result<Value, Error> {
    let answer = open_database(facade.clone()).and_then(|facade| reset(keeper, &facade, purpose));
    let acted = reset_acted(purpose);
    acted.record(facade.as_ref(), uid, &acted.outcome(&answer));
    answer
}

/// Record that the `keyring-reset` of `purpose` by the user `uid` ended before the stopped server's database was open.
pub(super) fn reset_not_opened(purpose: &str, uid: u32) {
    reset_acted(purpose).log(uid, "failed, the runtime's database was not opened");
}

fn reset_acted(purpose: &str) -> Acted {
    let taken = purpose == "all" || moqui_core::seal::keyring::purpose(purpose).is_ok();
    let name = if taken { purpose } else { REFUSED_NAME };
    Acted {
        what: format!("keyring-reset {name}"),
        entity: moqui_core::seal::keyring::ENTITY,
        subject: name.to_string(),
        own_rows: false,
    }
}

/// Record that the `secret accept` of `name` by the user `uid` ended before the stopped server's database was open.
pub(super) fn accept_not_opened(name: &str, uid: u32) {
    Acted {
        what: format!("secret accept {name}"),
        entity: secrets::ENTITY,
        subject: secrets::canonical(name),
        own_rows: false,
    }
    .log(uid, "failed, the runtime's database was not opened");
}

/// `secret-accept`: the stored secrets a restored database holds from before are taken, those `listed`.
fn accept(keeper: &Keeper, facade: Option<EntityFacade>, listed: &[(String, u64)]) -> Result<Value, Error> {
    let done = secrets::operator_accept(keeper, &open_database(facade)?, listed)?;
    Ok(json!({"ok": true, "accepted": done.taken, "failed": done.failed, "warning": done.warning}))
}

/// The database `facade`, once it is open.
fn open_database(facade: Option<EntityFacade>) -> Result<EntityFacade, Error> {
    facade.ok_or_else(|| Error::new("this server does not serve yet: its database is not open"))
}

/// The name a `secret` command gives.
fn secret_name(name: Option<String>) -> Result<String, Error> {
    secrets::given_name(name.as_deref().unwrap_or_default()).map(str::to_string)
}

/// The entity facade of the server this keeper's runtime runs, once its database is open: where a SecretValue is kept.
fn database(keeper: &Keeper) -> Option<EntityFacade> {
    serving(keeper).ok().and_then(|factory| factory.entity())
}

/// The shares as the texts an answer carries.
fn texts(shares: &[Zeroizing<String>]) -> Vec<&str> {
    shares.iter().map(|share| share.as_str()).collect()
}

#[cfg(test)]
#[path = "commands_tests.rs"]
pub(super) mod tests;
