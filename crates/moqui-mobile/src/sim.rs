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

//! The phone APK's plugins seen from the app (plans/archive/Comms-Messaging2.md §2, §3, the phone APK): the SIM texts
//! (`tauri-plugin-sim-sms`, feature `sim-sms`) and the default phone app (`tauri-plugin-sim-dialer`, feature
//! `sim-dialer`), which `phone` turns on together. A build without one has the same API here, answering
//! `{unavailable: true}`, so the commands and the native code need no `cfg` of their own.
//!
//! - **The host** ([`PhoneHost`]) is what each plugin's `SimHost` asks of the app: the client's directory, the
//!   accounts, the outbox (only the plugins' kinds, `sim-in` and `sim-sent`), a post to the account's server through
//!   the proxy with its device key (only the SIM's transitions), the shell's page, the links' nonces and the Blocked
//!   list's copy (`crate::screening`). [`install`] gives it to each plugin built in: from `Native.init` (a receiver that
//!   started the process has it before its first call) and from the app's setup.
//! - **The commands' work** ([`state`] and the rest): each calls the plugin of its part with the current account and
//!   the page's arguments.
//! - **Pushes** of a `sim` kind ([`plugin_push`], `Native.pluginPush`): opened with an account's keys by the native code
//!   and handed to the SIM texts' plugin; dropped in a build without it.
//! - **The `/sim` link** (`org.moqui.mobile:/sim?nonce=`): a compose the SIM texts' plugin took from Android (`SENDTO`
//!   and the rest) is kept here under a nonce ([`keep_link`], once, within [`LINK_MS`]), so a link sent to the
//!   exported activity by itself opens nothing; its numbers, text and shared files (the plugin's ids) open the current
//!   account's Chat ([`compose_path`]).

// The native code's entry points and the plugins' calls are Android's; their work is tested on the desktop.
// Its host side (PhoneHost and the rest) is what the plugins call: off Android, and in an Android build with neither
// plugin (the store APK), nothing does.
#![cfg_attr(
    any(not(target_os = "android"), not(any(feature = "sim-sms", feature = "sim-dialer"))),
    allow(dead_code)
)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use moqui_client::app::Client;
use moqui_client::proxy::Request;
use moqui_client::store::OutboxState;
use moqui_client_tauri::SHELL_ORIGIN;
use serde_json::{json, Value};

use crate::screening::Screened;

/// Whether this build has the SIM texts, and the default phone app.
pub(crate) const SMS_BUILT: bool = cfg!(feature = "sim-sms");
pub(crate) const DIALER_BUILT: bool = cfg!(feature = "sim-dialer");

/// The outbox kinds a plugin may queue (moqui-client's `check_host`).
const PLUGIN_KINDS: [&str; 2] = ["sim-in", "sim-sent"];

/// The deep link's path of a compose the SIM texts' plugin handed over.
pub(crate) const SIM_LINK_PATH: &str = "/sim";

/// How long a compose handed over may be taken, in milliseconds.
pub(crate) const LINK_MS: i64 = 120_000;

/// The most numbers of a compose, the longest number and the longest text.
const NUMBERS_MAX: usize = 20;
const NUMBER_MAX: usize = 32;
const TEXT_MAX: usize = 4000;

/// The answer of a part this build does not have.
pub(crate) fn unavailable() -> Value {
    json!({ "unavailable": true })
}

/// Whether a plugin may post to `path` of the account's server: the SIM's own transitions (`/qapps/simBridge` and the
/// rest) and the Blocked list's (`/qapps/phoneScreening`), nothing else.
pub(crate) fn plugin_path(path: &str) -> bool {
    path == crate::screening::SCREENING_PATH
        || path
            .strip_prefix("/qapps/sim")
            .is_some_and(|rest| (1..=32).contains(&rest.len()) && rest.bytes().all(|c| c.is_ascii_alphanumeric()))
}

/// Why an operation was not queued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Queued {
    Full,
    Refused(String),
}

/// A file of an operation, as a plugin hands it over.
pub(crate) struct HostFile<'a> {
    pub(crate) name: &'a str,
    pub(crate) content_type: &'a str,
    pub(crate) bytes: &'a [u8],
}

/// A post's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) status: u16,
    pub(crate) content_type: String,
    pub(crate) body: Vec<u8>,
}

/// What each plugin's `SimHost` asks of the app, on the client of the app's directory.
pub(crate) struct PhoneHost {
    dir: PathBuf,
}

impl PhoneHost {
    pub(crate) fn new(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf() }
    }

    fn core(&self) -> Result<std::sync::Arc<Client>, String> {
        crate::native::core_in(&self.dir)
    }

    /// The accounts signed in here, the current one first.
    pub(crate) fn signed_in(&self) -> Vec<String> {
        self.core()
            .map(|core| {
                crate::native::asked(&core)
                    .into_iter()
                    .map(|asked| asked.account.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Queue an operation of a plugin's kind for `account`, its files kept in the account's store first, and wake the
    /// sender.
    pub(crate) fn queue(
        &self,
        account: &str,
        kind: &str,
        payload: &Value,
        files: &[HostFile<'_>],
    ) -> Result<(), Queued> {
        if !PLUGIN_KINDS.contains(&kind) {
            return Err(Queued::Refused(format!("{kind} is not a plugin's")));
        }
        let core = self.core().map_err(Queued::Refused)?;
        if core.keys().get(account).is_none() {
            return Err(Queued::Refused(format!("the account {account} is not signed in here")));
        }
        let server = core.server_sync_of(account);
        let max_bytes = core.conf().store_max_bytes();
        let now = moqui_client::sync::outbox::now_ms();
        let added = core
            .with_store(account, |store| -> Result<(), String> {
                let mut names = Vec::with_capacity(files.len());
                for file in files {
                    names.push(moqui_client::sync::outbox::save_file(
                        store, file.name, file.bytes, max_bytes,
                    )?);
                }
                let mut payload = payload.clone();
                if payload.is_object() {
                    payload["files"] = names
                        .iter()
                        .zip(files)
                        .map(
                            |(name, file)| json!({ "file": name, "name": file.name, "contentType": file.content_type }),
                        )
                        .collect();
                }
                let op = moqui_client::sync::outbox::check_host(kind, &payload, &names, now, &server)?;
                moqui_client::sync::outbox::add_kept(store, op).map(|_| ())
            })
            .ok_or_else(|| Queued::Refused(format!("no store for {account}")))?;
        match added {
            Ok(()) => {
                crate::native::outbox_changed(&core, account);
                Ok(())
            }
            Err(err) if err.contains("outbox is full") => Err(Queued::Full),
            Err(err) => Err(Queued::Refused(err)),
        }
    }

    /// The operations of `kind` waiting in `account`'s outbox.
    pub(crate) fn waiting(&self, account: &str, kind: &str) -> usize {
        let Ok(core) = self.core() else {
            return 0;
        };
        core.with_store(account, |store| {
            store
                .outbox_list()
                .iter()
                .filter(|op| op.kind == kind && op.state != OutboxState::Acked)
                .count()
        })
        .unwrap_or(0)
    }

    /// A form post to a plugin's path of `account`'s server, with its device key, through the client's proxy.
    pub(crate) fn post(&self, account: &str, path: &str, form: &[(&str, &str)]) -> Result<Answer, String> {
        if !plugin_path(path) {
            return Err(format!("A plugin does not post to {path}"));
        }
        if !crate::native::network_ready() {
            return Err("no requests can be made (the TLS verifier did not start)".to_string());
        }
        let core = self.core()?;
        let asked = crate::native::asked(&core)
            .into_iter()
            .find(|asked| asked.account.id == account)
            .ok_or_else(|| format!("the account {account} is not signed in here"))?;
        let mut body = tauri::Url::parse("http://form.invalid/").map_err(|err| err.to_string())?;
        body.query_pairs_mut().extend_pairs(form.iter().copied());
        let request = Request {
            method: "POST".to_string(),
            path: path.to_string(),
            headers: vec![
                ("Accept".to_string(), "application/json".to_string()),
                (
                    "Content-Type".to_string(),
                    "application/x-www-form-urlencoded".to_string(),
                ),
                ("X-Requested-With".to_string(), "XMLHttpRequest".to_string()),
            ],
            body: body.query().unwrap_or("").as_bytes().to_vec(),
        };
        let upstream = core
            .proxy()
            .send(&asked.account.server, Some(&asked.key), SHELL_ORIGIN, request)
            .map_err(|err| err.to_string())?;
        let status = upstream.status;
        let content_type = moqui_client::proxy::header(&upstream.headers, "content-type")
            .unwrap_or("")
            .to_string();
        let body = upstream.body().map_err(|err| err.to_string())?;
        Ok(Answer {
            status,
            content_type,
            body,
        })
    }

    /// Tell the shell's page something ([`tell_script`]).
    pub(crate) fn tell(&self, what: &str, json: &Value) {
        match (tell_script(what, json), crate::native::host()) {
            (Some(script), Some(host)) => host.tell_call(&script),
            (None, _) => log::warn!("Phone: the page is not told {what}: not a name"),
            (Some(_), None) => {}
        }
    }

    /// What the Blocked list's copy says of `number`.
    pub(crate) fn screening(&self, number: &str) -> Screened {
        crate::screening::screened_in(&self.dir, &self.signed_in(), number)
    }

    /// A file the page kept in `account`'s store for a send (`file_save`'s name): its bytes, the file left there.
    pub(crate) fn file_bytes(&self, account: &str, name: &str) -> Option<Vec<u8>> {
        let core = self.core().ok()?;
        core.with_store(account, |store| store.read_file(name)).flatten()
    }

    /// That file removed from `account`'s store, once its send was taken.
    pub(crate) fn remove_file(&self, account: &str, name: &str) {
        let Ok(core) = self.core() else {
            return;
        };
        let removed = core.with_store(account, |store| store.remove_file(name));
        if let Some(Err(err)) = removed {
            log::warn!("SIM texts: a sent file was not removed from the store: {err}");
        }
    }

    /// The Blocked list's copy fetched again from each account's server.
    pub(crate) fn refresh_screening(&self) {
        if !crate::native::network_ready() {
            return;
        }
        let Ok(core) = self.core() else {
            return;
        };
        let accounts = crate::native::asked(&core);
        let answered = crate::screening::refresh(
            &self.dir,
            &accounts,
            &crate::native::ProxyPoster(&core),
            crate::native::now_ms(),
        );
        log::info!(
            "Screening: the Blocked list's copy from {answered} of {} accounts",
            accounts.len()
        );
    }
}

#[cfg(feature = "sim-sms")]
impl tauri_plugin_sim_sms::SimHost for PhoneHost {
    fn data_dir(&self) -> PathBuf {
        self.dir.clone()
    }

    fn accounts(&self) -> Vec<String> {
        self.signed_in()
    }

    fn queue_op(
        &self,
        account: &str,
        kind: &str,
        payload: &Value,
        files: &[tauri_plugin_sim_sms::SimFile],
    ) -> Result<(), tauri_plugin_sim_sms::QueueError> {
        let files: Vec<HostFile<'_>> = files
            .iter()
            .map(|file| HostFile {
                name: &file.name,
                content_type: &file.content_type,
                bytes: &file.bytes,
            })
            .collect();
        self.queue(account, kind, payload, &files)
            .map_err(|queued| match queued {
                Queued::Full => tauri_plugin_sim_sms::QueueError::Full,
                Queued::Refused(why) => tauri_plugin_sim_sms::QueueError::Refused(why),
            })
    }

    fn waiting_ops(&self, account: &str, kind: &str) -> usize {
        self.waiting(account, kind)
    }

    fn post(&self, account: &str, path: &str, form: &[(&str, &str)]) -> Result<tauri_plugin_sim_sms::Posted, String> {
        let answer = PhoneHost::post(self, account, path, form)?;
        Ok(tauri_plugin_sim_sms::Posted {
            status: answer.status,
            content_type: answer.content_type,
            body: answer.body,
        })
    }

    fn tell_page(&self, what: &str, json: &Value) {
        self.tell(what, json);
    }

    fn keep_link(&self, payload: &Value) -> Option<String> {
        keep_link(payload)
    }

    fn screening(&self, number: &str) -> tauri_plugin_sim_sms::Screening {
        let screened = PhoneHost::screening(self, number);
        tauri_plugin_sim_sms::Screening {
            blocked: screened.blocked,
            silence_unknown: screened.silence_unknown,
        }
    }

    fn refresh_screening(&self) {
        PhoneHost::refresh_screening(self);
    }

    fn file_bytes(&self, account: &str, name: &str) -> Option<Vec<u8>> {
        PhoneHost::file_bytes(self, account, name)
    }

    fn remove_file(&self, account: &str, name: &str) {
        PhoneHost::remove_file(self, account, name);
    }

    fn push_service(&self, account: &str) -> bool {
        crate::native::push_registered(&self.dir, account)
    }
}

#[cfg(feature = "sim-dialer")]
impl tauri_plugin_sim_dialer::SimHost for PhoneHost {
    fn data_dir(&self) -> PathBuf {
        self.dir.clone()
    }

    fn accounts(&self) -> Vec<String> {
        self.signed_in()
    }

    fn post(
        &self,
        account: &str,
        path: &str,
        form: &[(&str, &str)],
    ) -> Result<tauri_plugin_sim_dialer::Posted, String> {
        let answer = PhoneHost::post(self, account, path, form)?;
        Ok(tauri_plugin_sim_dialer::Posted {
            status: answer.status,
            content_type: answer.content_type,
            body: answer.body,
        })
    }

    fn tell_page(&self, what: &str, json: &Value) {
        self.tell(what, json);
    }

    fn dial_link(&self, number: &str) -> Option<String> {
        crate::native::make_dial_link(number)
    }

    fn screening(&self, number: &str) -> tauri_plugin_sim_dialer::Screening {
        let screened = PhoneHost::screening(self, number);
        tauri_plugin_sim_dialer::Screening {
            blocked: screened.blocked,
            silence_unknown: screened.silence_unknown,
        }
    }

    fn refresh_screening(&self) {
        PhoneHost::refresh_screening(self);
    }
}

/// Give each plugin built in its host on the client of `dir` (the client's directory): the first one stays, so the
/// native code's and the app's setup may both call it.
pub(crate) fn install(dir: &Path) {
    #[cfg(any(feature = "sim-sms", feature = "sim-dialer"))]
    {
        let host = std::sync::Arc::new(PhoneHost::new(dir));
        #[cfg(feature = "sim-sms")]
        tauri_plugin_sim_sms::init(host.clone());
        #[cfg(feature = "sim-dialer")]
        tauri_plugin_sim_dialer::init(host);
    }
    #[cfg(not(any(feature = "sim-sms", feature = "sim-dialer")))]
    let _ = dir;
}

/// The JVM and the application context of `Native.init` for each plugin built in, so its JNI works in a process a
/// receiver started.
#[cfg(target_os = "android")]
pub(crate) fn keep_context(env: &mut jni::Env<'_>, context: &jni::objects::JObject<'_>) {
    #[cfg(feature = "sim-sms")]
    if let Err(err) = tauri_plugin_sim_sms::android::keep_context(env, context) {
        log::error!("SIM texts: the app's context was not kept: {err}");
    }
    #[cfg(feature = "sim-dialer")]
    if let Err(err) = tauri_plugin_sim_dialer::android::keep_context(env, context) {
        log::error!("Phone app: the app's context was not kept: {err}");
    }
    #[cfg(not(any(feature = "sim-sms", feature = "sim-dialer")))]
    let _ = (env, context);
}

/// What the shell runs for a plugin's word `what` (letters only, at most 32) with its JSON: `moqui.sim.told(what,
/// json)`, the page's to read (a carrier call's `simCall`, a thread's `simChanged`, a share's `shared`); none for a name
/// that is not one. Before the shell's root listens (`window.moquiSimReady`: the document loaded, its screens still
/// starting, as a share is told at the shell's load; Chat's `moqui.sim.told` may be there already, its event heard by
/// no one) the word is kept in `window.moquiSimTold`, which the root tells when it starts.
pub(crate) fn tell_script(what: &str, json: &Value) -> Option<String> {
    if what.is_empty() || what.len() > 32 || !what.bytes().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(format!(
        "window.moquiSimReady && window.moqui && moqui.sim && typeof moqui.sim.told === \"function\" \
         ? moqui.sim.told(\"{what}\", {json}) : (window.moquiSimTold = window.moquiSimTold || []).push([\"{what}\", {json}])"
    ))
}

/// `sim_state` with the page's arguments: `{refreshScreening: true}` (right after a block or unblock made on the phone)
/// first fetches the Blocked list's copy again from each account's server, which makes requests (the command runs on
/// the blocking pool). Then [`state`].
pub(crate) fn state_with(account: Option<&str>, args: &Value) -> Value {
    if args.get("refreshScreening").and_then(Value::as_bool) == Some(true) {
        #[cfg(feature = "sim-sms")]
        tauri_plugin_sim_sms::on_refresh_screening();
        #[cfg(all(feature = "sim-dialer", not(feature = "sim-sms")))]
        tauri_plugin_sim_dialer::refresh_screening();
    }
    state(account)
}

/// `sim_state`: `{sms, dialer}`, each its plugin's (`{built: false}` for one this build lacks), or `{unavailable: true}`
/// in a build with neither (the default APK: the shell shows no phone rows).
pub(crate) fn state(account: Option<&str>) -> Value {
    if !SMS_BUILT && !DIALER_BUILT {
        return unavailable();
    }
    json!({ "sms": sms_state(account), "dialer": dialer_state(account) })
}

fn sms_state(account: Option<&str>) -> Value {
    #[cfg(feature = "sim-sms")]
    return tauri_plugin_sim_sms::state(account);
    #[cfg(not(feature = "sim-sms"))]
    {
        let _ = account;
        json!({ "built": false })
    }
}

fn dialer_state(account: Option<&str>) -> Value {
    #[cfg(feature = "sim-dialer")]
    return tauri_plugin_sim_dialer::state(account);
    #[cfg(not(feature = "sim-dialer"))]
    {
        let _ = account;
        json!({ "built": false })
    }
}

/// A command's work done by the SIM texts' plugin: its function of the same name, else unavailable.
macro_rules! sms_work {
    ($($name:ident),*) => {$(
        pub(crate) fn $name(account: Option<&str>, args: &Value) -> Result<Value, String> {
            #[cfg(feature = "sim-sms")]
            return tauri_plugin_sim_sms::$name(account, args);
            #[cfg(not(feature = "sim-sms"))]
            {
                let _ = (account, args);
                Ok(unavailable())
            }
        }
    )*};
}

/// A command's work done by the default phone app's plugin: its function of the same name, else unavailable.
macro_rules! dialer_work {
    ($($name:ident),*) => {$(
        pub(crate) fn $name(account: Option<&str>, args: &Value) -> Result<Value, String> {
            #[cfg(feature = "sim-dialer")]
            return tauri_plugin_sim_dialer::$name(account, args);
            #[cfg(not(feature = "sim-dialer"))]
            {
                let _ = (account, args);
                Ok(unavailable())
            }
        }
    )*};
}

sms_work!(sync_set, import, threads, thread, send, read, delete);
dialer_work!(dial, call_log);

/// `sim_role_request`: `{role: "sms"}` to the SIM texts' plugin, `{role: "dialer"}` to the phone app's; unavailable for
/// a part this build lacks. With `settings: true` (the last sign-out's Change, either role): Android's default apps
/// settings, which the SIM texts' plugin opens for both.
pub(crate) fn role_request(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let role = args.get("role").and_then(Value::as_str).unwrap_or("");
    if args.get("settings").and_then(Value::as_bool) == Some(true) && (role == "sms" || role == "dialer") {
        #[cfg(feature = "sim-sms")]
        return tauri_plugin_sim_sms::role_request(account, args);
        #[cfg(not(feature = "sim-sms"))]
        return Ok(unavailable());
    }
    match role {
        "sms" => {
            #[cfg(feature = "sim-sms")]
            return tauri_plugin_sim_sms::role_request(account, args);
            #[cfg(not(feature = "sim-sms"))]
            Ok(unavailable())
        }
        "dialer" => {
            #[cfg(feature = "sim-dialer")]
            return tauri_plugin_sim_dialer::role_request(account, args);
            #[cfg(not(feature = "sim-dialer"))]
            Ok(unavailable())
        }
        role => {
            let _ = account;
            Err(format!("No role {role}: sms or dialer"))
        }
    }
}

/// `sim_lines`: the SIMs, the phone app's plugin's when it is built, else the SIM texts'.
pub(crate) fn lines(account: Option<&str>, args: &Value) -> Result<Value, String> {
    #[cfg(feature = "sim-dialer")]
    return tauri_plugin_sim_dialer::lines(account, args);
    #[cfg(all(feature = "sim-sms", not(feature = "sim-dialer")))]
    return tauri_plugin_sim_sms::lines(account, args);
    #[cfg(not(any(feature = "sim-sms", feature = "sim-dialer")))]
    {
        let _ = (account, args);
        Ok(unavailable())
    }
}

/// The push registration of these accounts changed (registered with their servers, or let go): the SIM texts' plugin
/// checks in again with the one its texts sync to, so its `pushService` follows. Nothing in a build without it.
pub(crate) fn push_changed(accounts: &[String]) {
    #[cfg(feature = "sim-sms")]
    for account in accounts {
        tauri_plugin_sim_sms::on_push_changed(account);
    }
    #[cfg(not(feature = "sim-sms"))]
    let _ = accounts;
}

/// A push of a `sim` kind for `account`, opened with its keys (`json`, its text): the SIM texts' plugin's; dropped
/// (logged) in a build without it, or for a kind that is not one.
pub(crate) fn plugin_push(account: &str, kind: &str, json: &str) {
    let Some(opened) = plugin_argument(kind, json) else {
        return;
    };
    #[cfg(feature = "sim-sms")]
    tauri_plugin_sim_sms::on_push(account, kind, &opened);
    #[cfg(not(feature = "sim-sms"))]
    {
        let _ = opened;
        log::info!("Push: a {kind} push of {account}, in a build without the SIM texts; dropped");
    }
}

/// What a plugin's push of `kind` hands the plugin (its `on_push` argument): its JSON, for a kind that is one (`sim`
/// and letters, at most 32); none (logged) otherwise.
pub(crate) fn plugin_argument(kind: &str, json: &str) -> Option<Value> {
    if !kind.starts_with("sim") || kind.len() > 32 || !kind.bytes().all(|c| c.is_ascii_alphanumeric()) {
        log::warn!("Push: a plugin's push of a kind that is not one; dropped");
        return None;
    }
    match serde_json::from_str::<Value>(json) {
        Ok(opened) => Some(opened),
        Err(_) => {
            log::warn!("Push: a {kind} push that is not JSON; dropped");
            None
        }
    }
}

/// The most files shared into a compose.
const FILES_MAX: usize = 10;

/// A compose the SIM texts' plugin handed over: its numbers, text and shared files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Compose {
    pub(crate) numbers: Vec<String>,
    pub(crate) text: String,
    /// The plugin's ids of pictures and videos shared with it (Android's `SEND` with `EXTRA_STREAM`), which the page's
    /// send names: 32 hex digits each.
    pub(crate) files: Vec<String>,
}

/// A compose the SIM texts' plugin handed over (`{numbers, text, files}`): its numbers (each one the dialer would take,
/// [`crate::dial::dial_number`]; 1 to [`NUMBERS_MAX`], or none with files: the user picks the thread), its text (at most
/// [`TEXT_MAX`] characters, may be empty) and its files (the plugin's ids, at most 10); none for anything else.
pub(crate) fn compose_of(payload: &Value) -> Option<Compose> {
    let files: Vec<String> = match payload.get("files") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(files)) if files.len() <= FILES_MAX => files
            .iter()
            .map(|file| {
                file.as_str()
                    .filter(|id| id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()))
                    .map(str::to_ascii_lowercase)
            })
            .collect::<Option<Vec<String>>>()?,
        Some(_) => return None,
    };
    let numbers: Vec<String> = payload
        .get("numbers")?
        .as_array()?
        .iter()
        .map(|number| {
            number
                .as_str()
                .filter(|number| number.len() <= NUMBER_MAX)
                .and_then(crate::dial::dial_number)
        })
        .collect::<Option<Vec<String>>>()?;
    if (numbers.is_empty() && files.is_empty()) || numbers.len() > NUMBERS_MAX {
        return None;
    }
    let text = match payload.get("text") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) if text.chars().count() <= TEXT_MAX => text.clone(),
        Some(_) => return None,
    };
    Some(Compose { numbers, text, files })
}

/// The composes handed over and not yet taken, by nonce.
#[derive(Default)]
pub(crate) struct SimLinks {
    made: HashMap<String, (Value, i64)>,
}

impl SimLinks {
    /// A compose handed over at `now`: its nonce; an error for one that is not one ([`compose_of`]).
    pub(crate) fn make(&mut self, payload: &Value, now: i64) -> Result<String, String> {
        let compose = compose_of(payload).ok_or("Not a compose the app takes")?;
        self.made.retain(|_, (_, made)| now - *made < LINK_MS);
        let nonce = moqui_client::store::new_client_ref().map_err(|err| err.to_string())?;
        let mut kept = json!({ "numbers": compose.numbers, "text": compose.text });
        if !compose.files.is_empty() {
            kept["files"] = json!(compose.files);
        }
        self.made.insert(nonce.clone(), (kept, now));
        Ok(nonce)
    }

    /// The compose of `nonce`, taken once: none for a nonce not made, taken already or too old.
    pub(crate) fn take(&mut self, nonce: &str, now: i64) -> Option<Value> {
        let (payload, made) = self.made.remove(nonce)?;
        (now - made < LINK_MS && now >= made).then_some(payload)
    }
}

static LINKS: Mutex<Option<SimLinks>> = Mutex::new(None);

/// Keep a compose under a nonce for its link ([`SimLinks::make`]); none for one not taken.
pub(crate) fn keep_link(payload: &Value) -> Option<String> {
    match moqui_lib::sync::lock(&LINKS)
        .get_or_insert_with(SimLinks::default)
        .make(payload, crate::native::now_ms())
    {
        Ok(nonce) => Some(nonce),
        Err(err) => {
            log::warn!("SIM texts: a compose is not taken: {err}");
            None
        }
    }
}

/// The compose of a link's `nonce`, taken once.
pub(crate) fn take_link(nonce: &str) -> Option<Value> {
    moqui_lib::sync::lock(&LINKS)
        .get_or_insert_with(SimLinks::default)
        .take(nonce, crate::native::now_ms())
}

/// Whether `url` is a `/sim` link at all (taken or refused).
pub(crate) fn is_sim_link(url: &tauri::Url) -> bool {
    url.scheme() == "org.moqui.mobile" && url.path() == SIM_LINK_PATH
}

/// The nonce of an `org.moqui.mobile:/sim?nonce=...` link; none for another link or no nonce.
pub(crate) fn nonce_of(url: &tauri::Url) -> Option<String> {
    if !is_sim_link(url) {
        return None;
    }
    url.query_pairs()
        .find(|(name, value)| name == "nonce" && !value.is_empty() && value.len() <= 64)
        .map(|(_, value)| value.into_owned())
}

/// The Chat of the comms app at `root` (`/qapps/BasicComms`) with a compose's numbers, text and shared files (`simTo`,
/// the numbers apart by commas, `simText`, and `simFiles`, the plugin's ids apart by commas), for the page to start the
/// SIM thread (with no numbers, the next SIM thread opened takes the files); none for a payload that is not a compose.
pub(crate) fn compose_path(root: &str, payload: &Value) -> Option<String> {
    let Compose { numbers, text, files } = compose_of(payload)?;
    let mut query = tauri::Url::parse("http://path.invalid/").ok()?;
    if !numbers.is_empty() {
        query.query_pairs_mut().append_pair("simTo", &numbers.join(","));
    }
    if !text.is_empty() {
        query.query_pairs_mut().append_pair("simText", &text);
    }
    if !files.is_empty() {
        query.query_pairs_mut().append_pair("simFiles", &files.join(","));
    }
    Some(format!(
        "{}/Chat?{}",
        root.trim_end_matches('/'),
        query.query().unwrap_or("")
    ))
}

#[cfg(test)]
#[path = "sim_tests.rs"]
mod tests;
