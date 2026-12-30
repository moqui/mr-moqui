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

//! `backup#EmbeddedDatabase`. The host takes the local archive. This service mirrors it over SFTP when
//! the named [`SystemMessageRemote`](https://moqui.org) has a `sendUrl`. Two flags shape the mirror: `mirrorTransport`
//! (`sftp` or `s3`, by default `s3` for an `s3://bucket` sendUrl) and `mirrorEncrypt` (each archive sealed to the age
//! recipient `mirrorRecipient`). S3, and SFTP encrypted, send each archive as one object (`backup_store.rs`); SFTP
//! plain copies files and directories as they are.
//!
//! Two properties let a deployment set the backup up without editing its job row (plans/archive/PostgresBackup.md):
//! `database-backup@dir` is the archive directory when the call names no `backupDir`, and
//! `database-backup@scheduled` (`true` or `false`) sets the seed job `backup_EmbeddedDatabase_daily` running or
//! paused at boot ([`apply_schedule_property`]). Unset, neither changes anything; the desktop app sets both
//! (plans/archive/Mobile-Desktop.md section 4, configuration 1, Backups). A third, `database-backup@recipient`, an age
//! recipient, seals each dump to it as it is written (`<name>.dump.age`); the desktop app sets it to the public key of
//! the backup key it keeps (plans/archive/Security-Review.md SEC-CLI-114). An encrypted mirror seals such a dump again, to its
//! own recipient, so its copy needs both keys: with this set, the mirror need not encrypt.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{basic_convert, is_empty, to_plain_string, Value};

use super::util::param_text;
use crate::backup::{self, BackupMode, BackupRequest};
use crate::context::ExecutionContext;
use crate::entity::{EntityFacade, EntityValue};
use crate::sftp::SftpClient;

const REMOTE: &str = "moqui.service.message.SystemMessageRemote";
const SERVICE_JOB: &str = "moqui.service.job.ServiceJob";
/// The seed data's scheduled backup (MoquiSetupData.xml), paused there.
pub(crate) const BACKUP_JOB: &str = "backup_EmbeddedDatabase_daily";
/// The archive directory when the call names none.
pub(crate) const DIR_PROPERTY: &str = "database-backup@dir";
/// `true` runs [`BACKUP_JOB`] on its schedule, `false` pauses it; set at each boot.
pub(crate) const SCHEDULED_PROPERTY: &str = "database-backup@scheduled";
/// The age recipient each dump is sealed to as it is written; empty writes dumps as they are (SEC-CLI-114).
pub(crate) const RECIPIENT_PROPERTY: &str = "database-backup@recipient";
/// The tables a dump keeps no rows of, `pg_dump --exclude-table-data` patterns (comma-separated, or `none`); unset,
/// the bulk telemetry tables ([`backup::DEFAULT_EXCLUDE_TABLE_DATA`]).
pub(crate) const EXCLUDE_DATA_PROPERTY: &str = "database-backup@exclude-table-data";
/// The seed job's cron expression, set at each boot ([`apply_schedule_property`]); unset leaves the job's own.
pub(crate) const CRON_PROPERTY: &str = "database-backup@cron";
/// Optional HTTPS webhook URL notified out-of-band when a backup or mirror run fails.
pub(crate) const ALERT_WEBHOOK_PROPERTY: &str = "database-backup@alert-webhook";
const MESSAGE_TYPE: &str = "moqui.service.message.SystemMessageType";
const JOB_PARAMETER: &str = "moqui.service.job.ServiceJobParameter";
/// This service, as a `ServiceJob` names it.
pub(super) const SERVICE_NAME: &str = "org.moqui.impl.ServerServices.backup#EmbeddedDatabase";
/// The parameters that say where the archives go: their directory and their mirror. Choosing them takes a copy of the
/// whole database (password hashes, every organization's records) off the server, the download the sealed
/// `ADMIN_BACKUP_DOWNLOAD` gates (plans/archive/Security-Review-Medium.md SEC-TLS-83).
pub(crate) const DESTINATION_PARAMETERS: [&str; 5] = [
    "backupDir",
    "systemMessageRemoteId",
    "mirrorTransport",
    "mirrorEncrypt",
    "mirrorRecipient",
];
/// The parameters that say how many archives a run keeps; it removes the rest, so who may not take the archives away may not
/// keep fewer of them either (SEC-TLS-240).
pub(crate) const RETENTION_PARAMETERS: [&str; 4] = ["dailyCount", "weeklyCount", "monthlyCount", "yearlyCount"];
const DOWNLOAD_PERMISSION: &str = "ADMIN_BACKUP_DOWNLOAD";

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, backup_embedded_database)?;
    rust_service!(map, get_backup_destination)?;
    Ok(())
}

/// Take a live backup of each embedded cluster this process runs, rotate the local archives, and
/// mirror the keep set when `systemMessageRemoteId` names a remote with a `sendUrl`.
pub(super) fn backup_embedded_database(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    // a backup writes files and may upload them: nothing a read or a preview may do
    crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, "backup#EmbeddedDatabase")?;
    if let Some(refusal) = destination_refusal(facade, parameters)? {
        add_error(refusal);
        return Ok(BTreeMap::new());
    }
    // the whole database in a file: a person who calls it confirms who they are, as whoever starts its job does; the
    // schedule's run has nobody to ask (docs/security/Recent-Auth.md)
    if !super::recent_auth::require_recent_auth() {
        return Ok(BTreeMap::new());
    }
    let Some(runner) = crate::backup::runner(facade) else {
        tracing::info!("embedded database backup skipped, this process has no embedded cluster");
        return Ok(outcome_map(
            &backup::BackupOutcome {
                skipped: true,
                backup_dir: Path::new("").to_path_buf(),
                archive_path: Path::new("").to_path_buf(),
                backup_kind: String::new(),
                bytes_written: 0,
                promoted: Vec::new(),
                removed: Vec::new(),
                keep: Vec::new(),
                renames: Vec::new(),
                rewritten: Vec::new(),
                errors: Vec::new(),
            },
            "N",
        ));
    };
    let request = match request_from(parameters) {
        Ok(request) => request,
        Err(why) => {
            add_error(why);
            return Ok(BTreeMap::new());
        }
    };
    let mut outcome = runner(&request).inspect_err(|_| notify_backup_failure(1, false))?;
    let remote_id = param_text(parameters, "systemMessageRemoteId");
    // the mirror's error is kept as an error, so it is recorded by its kind: a remote that did not answer is a fault
    let mut mirror_error = None;
    let mirrored = if remote_id.is_empty() {
        "N".to_string()
    } else {
        match mirror_options(parameters).and_then(|options| mirror(facade, &remote_id, &options, &outcome)) {
            Ok(flag) => flag,
            Err(err) => {
                outcome.errors.push(err.to_string());
                mirror_error = Some(err);
                "N".to_string()
            }
        }
    };
    // the backup's own errors are failures of the work (a file not written, a rotation that failed): faults
    let own = outcome.errors.len() - usize::from(mirror_error.is_some());
    for error in &outcome.errors[..own] {
        ExecutionContext::with_current(|ctx| ctx.message().add_fault(error.clone()));
    }
    if let Some(err) = &mirror_error {
        crate::service::util::add_caught(err);
    }
    if !outcome.errors.is_empty() {
        notify_backup_failure(own, mirror_error.is_some());
    }
    Ok(outcome_map(&outcome, &mirrored))
}

// Never include diagnostics, remote URLs or file names in the outbound notification or delivery log.
fn notify_backup_failure(backup_errors: usize, mirror_failed: bool) {
    let Some(url) = crate::context::conf_env::secret(ALERT_WEBHOOK_PROPERTY) else {
        return;
    };
    if url.is_empty() {
        return;
    }
    #[cfg(feature = "http")]
    {
        let client = moqui_lib::http::RestClient::new()
            .deny_internal_addresses(true)
            .redirects(0, false)
            .timeout(std::time::Duration::from_secs(5))
            .max_response_bytes(65536);
        if !deliver_alert(&url, backup_errors, mirror_failed, |payload| {
            client
                .post(url.as_str())
                .text("application/json", payload)
                .send(false)
                .ok()
                .map(|r| r.status())
        }) {
            tracing::error!("Backup failure alert was not delivered to the configured HTTPS webhook");
        }
    }
    #[cfg(not(feature = "http"))]
    {
        let _ = (backup_errors, mirror_failed);
        tracing::warn!("Backup alert configured but the http feature is disabled");
    }
}

#[cfg(any(feature = "http", test))]
fn deliver_alert(
    url: &str,
    backup_errors: usize,
    mirror_failed: bool,
    send: impl FnOnce(String) -> Option<u16>,
) -> bool {
    if !url.starts_with("https://") {
        return false;
    }
    let payload = serde_json::json!({
        "event": "backup_failed",
        "backupErrors": backup_errors,
        "mirrorFailed": mirror_failed,
    });
    matches!(send(payload.to_string()), Some(200..=299))
}

/// `get#BackupDestination`: the parameters that say where this service's archives go ([`DESTINATION_PARAMETERS`]) and how
/// many it keeps ([`RETENTION_PARAMETERS`]), and the service's name, for the security rules on the rows that set them
/// (`Security.eecas.xml` `BackupDestination*`, `BackupDestination.js`), so the lists are kept once. `keepsFewer` is
/// whether a backup job with `jobParameters`, its parameters as a write would leave them (none for a job without any), would
/// keep fewer archives than the stored jobs do ([`keeps_enough`]).
pub(super) fn get_backup_destination(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    // a job with no parameters keeps the default counts
    let after = match parameters.get("jobParameters") {
        Some(Value::Map(after)) => after
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        _ => BTreeMap::new(),
    };
    let keeps_fewer = !keeps_enough(&after, &stored_jobs(facade)?);
    Ok(BTreeMap::from([
        (
            "retentionNameList".to_string(),
            Value::List(RETENTION_PARAMETERS.iter().map(|name| Value::string(*name)).collect()),
        ),
        ("keepsFewer".to_string(), Value::Bool(keeps_fewer)),
        (
            "parameterNameList".to_string(),
            Value::List(DESTINATION_PARAMETERS.iter().map(|name| Value::string(*name)).collect()),
        ),
        ("serviceName".to_string(), Value::string(SERVICE_NAME)),
        ("permissionId".to_string(), Value::string(DOWNLOAD_PERMISSION)),
    ]))
}

/// Where a call's archives go, as this service reads it: each of [`DESTINATION_PARAMETERS`] as text, `mirrorEncrypt` as
/// `Y` or `N` and the transport in lower case.
pub(crate) fn destination(parameters: &BTreeMap<String, Value>) -> [String; 5] {
    DESTINATION_PARAMETERS.map(|name| match name {
        "mirrorEncrypt" => if flag_param(parameters, name) { "Y" } else { "N" }.to_string(),
        "mirrorTransport" => param_text(parameters, name).trim().to_ascii_lowercase(),
        _ => param_text(parameters, name).trim().to_string(),
    })
}

/// How many daily, weekly, monthly and yearly archives a call keeps; with no `yearlyCount`, every yearly one.
fn kept_counts(parameters: &BTreeMap<String, Value>) -> [u32; 4] {
    [
        count_param(parameters, "dailyCount", 7),
        count_param(parameters, "weeklyCount", 5),
        count_param(parameters, "monthlyCount", 12),
        optional_count(parameters, "yearlyCount").unwrap_or(u32::MAX),
    ]
}

/// Whether a run with these parameters keeps at least the archives that the stored jobs leave in each place it writes to, its
/// directory and its mirror: of each count the lowest one of the jobs that write there, as every job's run removes the older
/// ones; where no job writes, the default count.
fn keeps_enough(parameters: &BTreeMap<String, Value>, jobs: &[BTreeMap<String, Value>]) -> bool {
    let kept = kept_counts(parameters);
    ["backupDir", "systemMessageRemoteId"].into_iter().all(|name| {
        let place = param_text(parameters, name).trim().to_string();
        if name == "systemMessageRemoteId" && place.is_empty() {
            return true;
        }
        let floor = jobs
            .iter()
            .filter(|job| param_text(job, name).trim() == place)
            .map(kept_counts)
            .reduce(|low, counts| std::array::from_fn(|index| low[index].min(counts[index])))
            .unwrap_or_else(|| kept_counts(&BTreeMap::new()));
        kept.iter().zip(floor).all(|(kept, floor)| *kept >= floor)
    })
}

/// Why this call may not send its archives where it says or keep as few as it says, or None. A call with authorization
/// disabled (a setup, the job runner as the system) and a holder of `ADMIN_BACKUP_DOWNLOAD` pass. For anyone else, by
/// Service Run or any other call, the destination is the default directory with no mirror or that of a `ServiceJob` of this
/// service as it is stored (a run of the job, which only a holder sets up: `Security.eecas.xml` `BackupDestination*`;
/// plans/archive/Security-Review-Medium.md SEC-TLS-83), and the counts are no lower than the job's ([`keeps_enough`]).
fn destination_refusal(
    facade: &EntityFacade,
    parameters: &BTreeMap<String, Value>,
) -> Result<Option<String>, LibError> {
    if ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(true)
        || crate::user::has_permission(DOWNLOAD_PERMISSION).unwrap_or(false)
    {
        return Ok(None);
    }
    let given = destination(parameters);
    let jobs = stored_jobs(facade)?;
    if given != destination(&BTreeMap::new()) && !jobs.iter().any(|job| destination(job) == given) {
        return Ok(Some(format!(
            "A backup sent to another directory or mirror than a backup job's takes the whole database off the server: it needs {DOWNLOAD_PERMISSION}"
        )));
    }
    if !keeps_enough(parameters, &jobs) {
        return Ok(Some(format!(
            "A backup that keeps fewer archives than the backup job removes older ones: it needs {DOWNLOAD_PERMISSION}"
        )));
    }
    Ok(None)
}

/// The stored parameters of each `ServiceJob` of this service.
fn stored_jobs(facade: &EntityFacade) -> Result<Vec<BTreeMap<String, Value>>, LibError> {
    let jobs = facade
        .find(SERVICE_JOB)?
        .disable_authz()
        .use_cache(false)
        .eq("serviceName", Value::string(SERVICE_NAME))
        .list()?;
    let mut stored = Vec::new();
    for job in jobs.iter() {
        let rows = facade
            .find(JOB_PARAMETER)?
            .disable_authz()
            .use_cache(false)
            .eq("jobName", Value::string(field(job, "jobName")))
            .list()?;
        stored.push(
            rows.iter()
                .map(|row| (field(row, "parameterName"), Value::string(field(row, "parameterValue"))))
                .collect(),
        );
    }
    Ok(stored)
}

fn request_from(parameters: &BTreeMap<String, Value>) -> Result<BackupRequest, String> {
    let mode = if param_text(parameters, "backupMode").eq_ignore_ascii_case("incremental") {
        BackupMode::Incremental
    } else {
        BackupMode::Dump
    };
    let dir = backup_dir(
        &param_text(parameters, "backupDir"),
        &crate::context::conf_env::setting(DIR_PROPERTY),
    )?;
    let minutes = count_param(parameters, "timeoutMinutes", 120).max(1);
    let [daily, weekly, monthly, _] = kept_counts(parameters);
    Ok(BackupRequest {
        mode,
        backup_dir: dir,
        daily,
        weekly,
        monthly,
        yearly: optional_count(parameters, "yearlyCount"),
        full_every: count_param(parameters, "fullEvery", 7),
        chain_incrementals: flag_param(parameters, "chainIncrementals"),
        fast_checkpoint: flag_param(parameters, "fastCheckpoint"),
        timeout: Duration::from_secs(u64::from(minutes) * 60),
        recipient: recipient_of(&crate::context::conf_env::setting(RECIPIENT_PROPERTY)),
        exclude_table_data: backup::exclude_table_data(&crate::context::conf_env::setting(EXCLUDE_DATA_PROPERTY)),
    })
}

/// The [`RECIPIENT_PROPERTY`] a dump is sealed to, none when it is empty. The host checks that it is an age recipient
/// before it dumps anything, and a backup with one that is not fails rather than write the dump as it is.
pub(crate) fn recipient_of(property: &str) -> Option<String> {
    Some(property.trim().to_string()).filter(|recipient| !recipient.is_empty())
}

/// The archive directory: the call's `backupDir`, a name under `db/backup` of the runtime directory (a job parameter
/// names no path of its own, plans/archive/Sealed-Secrets.md §3.7); else the conf's [`DIR_PROPERTY`], which may be absolute;
/// else none (`runtime/db/backup`). A relative result is resolved against the runtime directory by the backup.
///
/// # Errors
///
/// A `backupDir` that is a path rather than a name (absolute, or with a `..` part).
pub(crate) fn backup_dir(param: &str, property: &str) -> Result<Option<PathBuf>, String> {
    if !param.trim().is_empty() {
        return moqui_lib::write_root::name_under(Path::new("db/backup"), param)
            .map(Some)
            .map_err(|why| format!("backupDir: {why}"));
    }
    Ok(Some(property.trim()).filter(|dir| !dir.is_empty()).map(PathBuf::from))
}

/// The `paused` value [`SCHEDULED_PROPERTY`]'s text asks for: `N` for true, `Y` for false, none when unset or neither.
pub(crate) fn paused_for(scheduled: &str) -> Option<&'static str> {
    match scheduled.trim().to_ascii_lowercase().as_str() {
        "true" | "y" => Some("N"),
        "false" | "n" => Some("Y"),
        _ => None,
    }
}

/// At boot: set [`BACKUP_JOB`] running or paused as [`SCHEDULED_PROPERTY`] says, when it is set and the job row is
/// there (after an empty database's seed load, the boot that follows it). A failure is logged and the boot goes on.
pub(crate) fn apply_schedule_property(facade: &EntityFacade) {
    apply_cron_property(facade, &crate::context::conf_env::setting(CRON_PROPERTY));
    let text = crate::context::conf_env::setting(SCHEDULED_PROPERTY);
    let Some(paused) = paused_for(&text) else {
        if !text.trim().is_empty() {
            tracing::warn!("{SCHEDULED_PROPERTY} is {text:?}, not true or false; {BACKUP_JOB} is left as it is");
        }
        return;
    };
    let updated = facade.transactions_for(SERVICE_JOB).and_then(|tx| {
        tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
            facade
                .find(SERVICE_JOB)?
                .disable_authz()
                .eq("jobName", Value::string(BACKUP_JOB))
                .update_all([("paused".into(), Value::string(paused))])
        })
    });
    match updated {
        Ok(_) => tracing::info!(
            "{BACKUP_JOB} is {} ({SCHEDULED_PROPERTY})",
            if paused == "N" { "scheduled" } else { "paused" }
        ),
        Err(err) => tracing::error!("Could not set {BACKUP_JOB} paused={paused} ({SCHEDULED_PROPERTY}): {err}"),
    }
}

/// The cron expression [`CRON_PROPERTY`]'s text asks for: none when unset; an error when it is not a cron expression.
pub(crate) fn cron_for(text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    super::schedule::parse_cron(text)
        .map(|_| Some(text.to_string()))
        .map_err(|error| error.to_string())
}

/// At boot: set [`BACKUP_JOB`]'s cron expression to [`CRON_PROPERTY`] when it is set, such as `0 0 5 * * ?` for 5 am
/// in the instance's time zone (the seed job is not one an administrator edits on the jobs screen). A bad expression
/// is warned about and the job keeps its own; a failure is logged and the boot goes on.
fn apply_cron_property(facade: &EntityFacade, text: &str) {
    let cron = match cron_for(text) {
        Ok(Some(cron)) => cron,
        Ok(None) => return,
        Err(why) => {
            tracing::warn!("{CRON_PROPERTY} is {text:?}, not a cron expression ({why}); {BACKUP_JOB} keeps its own");
            return;
        }
    };
    let updated = facade.transactions_for(SERVICE_JOB).and_then(|tx| {
        tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
            facade
                .find(SERVICE_JOB)?
                .disable_authz()
                .eq("jobName", Value::string(BACKUP_JOB))
                .update_all([("cronExpression".into(), Value::string(&cron))])
        })
    });
    match updated {
        Ok(_) => tracing::info!("{BACKUP_JOB} runs at {cron} ({CRON_PROPERTY})"),
        Err(err) => tracing::error!("Could not set {BACKUP_JOB} cron {cron} ({CRON_PROPERTY}): {err}"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transport {
    Sftp,
    S3,
}

/// How the archives are mirrored: the transport (none: by the sendUrl), and the age recipient when encrypted.
#[derive(Debug, PartialEq, Eq)]
struct MirrorOptions {
    transport: Option<Transport>,
    recipient: Option<String>,
}

fn mirror_options(parameters: &BTreeMap<String, Value>) -> Result<MirrorOptions, LibError> {
    let transport = match param_text(parameters, "mirrorTransport")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "" => None,
        "sftp" => Some(Transport::Sftp),
        "s3" => Some(Transport::S3),
        other => return Err(bad_parameter(format!("mirrorTransport is {other:?}; it is sftp or s3"))),
    };
    let recipient = param_text(parameters, "mirrorRecipient").trim().to_string();
    let recipient = if flag_param(parameters, "mirrorEncrypt") {
        if recipient.is_empty() {
            return Err(bad_parameter(
                "mirrorEncrypt is on and mirrorRecipient is empty; set it to an age recipient (age1...)",
            ));
        }
        Some(recipient)
    } else {
        None
    };
    Ok(MirrorOptions { transport, recipient })
}

/// A mirror parameter the call got wrong: a refusal, recorded as one ([`backup_embedded_database`]).
fn bad_parameter(text: impl Into<String>) -> LibError {
    crate::context::Error::of_kind(crate::context::ErrorKind::BadRequest, text).into()
}

fn mirror(
    facade: &EntityFacade,
    remote_id: &str,
    options: &MirrorOptions,
    outcome: &backup::BackupOutcome,
) -> Result<String, LibError> {
    let Some(remote) = find_one(facade, REMOTE, "systemMessageRemoteId", remote_id)? else {
        return Err(LibError::new(format!("no SystemMessageRemote with id {remote_id}")));
    };
    let send_url = field(&remote, "sendUrl");
    if send_url.is_empty() {
        tracing::info!("embedded database backup mirror is off, SystemMessageRemote {remote_id} has no sendUrl");
        return Ok("N".to_string());
    }
    // as the message senders do: a remote an administrator disabled receives nothing (SEC-TLS-96)
    if field(&remote, "disabled") == "Y" {
        return Err(LibError::new(format!(
            "SystemMessageRemote {remote_id} is disabled, so the backup is not mirrored; set its disabled to N to \
             mirror to it again"
        )));
    }
    if options.recipient.is_none() && !backup::sealed_locally(&outcome.keep) {
        tracing::warn!(
            "the backup mirror to SystemMessageRemote {remote_id} is not encrypted: the whole database is stored there \
             as it is (set mirrorEncrypt and mirrorRecipient, or database-backup@recipient)"
        );
    }
    let transport = options.transport.unwrap_or(if send_url.starts_with("s3://") {
        Transport::S3
    } else {
        Transport::Sftp
    });
    if transport == Transport::S3 {
        let send_path = send_path(facade, &remote, remote_id)?;
        let s3 = super::backup_store::S3Remote {
            send_url: &send_url,
            access_key: &field(&remote, "username"),
            secret_key: &remote.secret_text("password")?.unwrap_or_default(),
            prefix: &send_path,
            // a remote that may not use the private network: N, or not Y on a production instance
            deny_internal: crate::outbound::deny_private_network(&field(&remote, "allowPrivateNetwork")),
        };
        return super::backup_store::mirror_s3(&s3, options.recipient.as_deref(), outcome);
    }
    if field(&remote, "username").is_empty() {
        return Err(LibError::new(format!(
            "SystemMessageRemote {remote_id} has a sendUrl and no username"
        )));
    }
    let private_key = field(&remote, "privateKey");
    let public_key = field(&remote, "publicKey");
    if private_key.is_empty() && field(&remote, "password").is_empty() {
        return Err(LibError::new(format!(
            "SystemMessageRemote {remote_id} needs a password or a private key"
        )));
    }
    if !private_key.is_empty() && public_key.is_empty() {
        return Err(LibError::new(format!(
            "SystemMessageRemote {remote_id} has a private key and no public key"
        )));
    }
    let send_path = send_path(facade, &remote, remote_id)?;
    let mut client = SftpClient::for_remote(&remote, &send_url, &field(&remote, "username"))?;
    if field(&remote, "remoteAttributes") == "N" {
        client.preserve_attributes(false);
    }
    client.connect()?;
    let mirrored = match &options.recipient {
        Some(recipient) => super::backup_store::mirror_sftp_encrypted(&mut client, &send_path, recipient, outcome),
        None => mirror_with(&mut client, &send_path, outcome),
    };
    client.close();
    mirrored
}

/// The remote directory or key prefix of the mirror: its message type's `sendPath`.
fn send_path(facade: &EntityFacade, remote: &EntityValue, remote_id: &str) -> Result<String, LibError> {
    let type_id = field(remote, "systemMessageTypeId");
    let Some(message_type) = find_one(facade, MESSAGE_TYPE, "systemMessageTypeId", &type_id)? else {
        return Err(LibError::new(format!(
            "SystemMessageRemote {remote_id} has no SystemMessageType"
        )));
    };
    let send_path = field(&message_type, "sendPath");
    if send_path.is_empty() {
        return Err(LibError::new(format!(
            "SystemMessageType {type_id} has no sendPath for the backup mirror"
        )));
    }
    Ok(send_path)
}

fn mirror_with(client: &mut SftpClient, send_path: &str, outcome: &backup::BackupOutcome) -> Result<String, LibError> {
    client.mkdirs(send_path)?;
    let listed = match client.ls(send_path) {
        Ok(entries) => entries,
        Err(err) => {
            tracing::error!("backup mirror could not list {send_path}: {err}");
            return Err(err);
        }
    };
    let remote_names: Vec<String> = listed
        .iter()
        .map(|(path, _)| path.rsplit('/').next().unwrap_or(path).to_string())
        .collect();
    let keep_names: Vec<String> = outcome.keep.iter().map(|kept| kept.name.clone()).collect();
    // what an encrypted mirror sealed is left alone, unless the dumps here are sealed themselves (SEC-CLI-114)
    let local_sealed = backup::sealed_locally(&outcome.keep);
    let plan = backup::mirror_plan(
        &keep_names,
        &remote_names,
        &outcome.renames,
        &outcome.rewritten,
        |name| backup::is_mirror_archive(name, local_sealed),
    );
    let mut failed = false;
    for (old, new) in &plan.renames {
        let from = child(send_path, old);
        let to = child(send_path, new);
        if let Err(err) = client.rename(&from, &to) {
            tracing::error!("backup mirror could not rename {from} to {to}: {err}");
            failed = true;
        }
    }
    for name in &plan.uploads {
        let Some(kept) = outcome.keep.iter().find(|kept| &kept.name == name) else {
            continue;
        };
        let remote = child(send_path, name);
        let put = if kept.path.is_dir() {
            client.put_tree(&remote, &kept.path)
        } else {
            client.put_file(&remote, &kept.path)
        };
        if let Err(err) = put {
            tracing::error!("backup mirror could not upload {name}: {err}");
            failed = true;
        }
    }
    // a directory as it is: only its sidecar changed
    for name in &plan.resends {
        let Some(kept) = outcome.keep.iter().find(|kept| &kept.name == name) else {
            continue;
        };
        let local = kept.path.join(backup::SIDECAR);
        if !local.is_file() {
            continue;
        }
        let remote = child(&child(send_path, name), backup::SIDECAR);
        if let Err(err) = client.put_file(&remote, &local) {
            tracing::error!("backup mirror could not update {remote}: {err}");
            failed = true;
        }
    }
    for name in &plan.deletes {
        let remote = child(send_path, name);
        let removed = match client.stat(&remote) {
            Ok(Some(found)) if found.kind == crate::sftp::SftpKind::Directory => client.rm_tree(&remote),
            Ok(Some(_)) => client.rm(&remote),
            Ok(None) => Ok(()),
            Err(err) => Err(err),
        };
        if let Err(err) = removed {
            tracing::error!("backup mirror could not delete {remote}: {err}");
            failed = true;
        }
    }
    if failed {
        Err(LibError::new(
            "embedded database backup mirror did not finish; the local archive is in place",
        ))
    } else {
        Ok("Y".to_string())
    }
}

fn child(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

fn outcome_map(outcome: &backup::BackupOutcome, mirrored: &str) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    out.insert(
        "archivePath".to_string(),
        Value::string(outcome.archive_path.display().to_string()),
    );
    out.insert("backupKind".to_string(), Value::string(&outcome.backup_kind));
    out.insert(
        "bytesWritten".to_string(),
        Value::I64(i64::try_from(outcome.bytes_written).unwrap_or(i64::MAX)),
    );
    out.insert("promoted".to_string(), Value::string(outcome.promoted.join(", ")));
    out.insert("archivesRemoved".to_string(), Value::string(outcome.removed.join(", ")));
    out.insert("mirrored".to_string(), Value::string(mirrored));
    out.insert(
        "skipped".to_string(),
        Value::string(if outcome.skipped { "Y" } else { "N" }),
    );
    out
}

fn count_param(parameters: &BTreeMap<String, Value>, name: &str, default: u32) -> u32 {
    match parameters.get(name) {
        None => default,
        Some(value) if is_empty(value) => default,
        Some(value) => match basic_convert(value, "Long").value {
            Value::I64(number) if number > 0 => u32::try_from(number).unwrap_or(u32::MAX),
            Value::I64(0) => 0,
            Value::I64(_) => 0,
            _ => default,
        },
    }
}

fn flag_param(parameters: &BTreeMap<String, Value>, name: &str) -> bool {
    parameters
        .get(name)
        .is_some_and(|value| matches!(basic_convert(value, "Boolean").value, Value::Bool(true)))
}

fn optional_count(parameters: &BTreeMap<String, Value>, name: &str) -> Option<u32> {
    match parameters.get(name) {
        None => None,
        Some(value) if is_empty(value) => None,
        Some(value) => match basic_convert(value, "Long").value {
            Value::I64(number) if number > 0 => Some(u32::try_from(number).unwrap_or(u32::MAX)),
            Value::I64(_) => Some(0),
            _ => None,
        },
    }
}

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
}

fn find_one(
    facade: &EntityFacade,
    entity: &str,
    field_name: &str,
    value: &str,
) -> Result<Option<EntityValue>, LibError> {
    if value.is_empty() {
        return Ok(None);
    }
    facade
        .find(entity)?
        .disable_authz()
        .eq(field_name, Value::string(value))
        .one()
}

fn field(row: &EntityValue, name: &str) -> String {
    match row.get(name) {
        Some(value) if !is_empty(value) => to_plain_string(value),
        _ => String::new(),
    }
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
