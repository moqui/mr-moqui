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

//! Live location sent from the phone (plans/archive/Location-Sharing.md §3.4, LL3): the Maps page's Share asks the app to
//! send a share of its account (`location_share_start`, checked here: [`ShareAsk`]), and `LocationShareService.kt`, a
//! foreground service of type `location` started only then, with the app in front, hands each fix to
//! [`report_location`] (`Native.reportLocation`, the host command `report_location`). Each share's
//! [`moqui_client::location::Reporter`] keeps only the newest point not yet sent and sends it to the account's server
//! through the client's proxy with the account's device key, as the app's other requests go, so the share's device
//! binding (`LocationShare.userLoginKeyId`) takes it; what it came to goes back to the service as JSON, which stops the
//! share at a 410, 404, another device's takeover or a sign-out. The notification's Stop stops the share on the server
//! too ([`stop_share`]); an account signed out or removed has its shares dropped here ([`forget_account`]) and the
//! service told. No position is logged.

use std::collections::HashMap;
use std::sync::Mutex;

use moqui_client::account::Account;
use moqui_client::location::{
    BatchOutcome, Fix, Next, Outcome, Reporter, Stopped, REPORT_BATCH_PATH, REPORT_PATH, STOP_PATH,
};
use serde_json::Value;

use crate::calls::Poster;

/// The radio advert gets only the most recent validated fix, whether the reporter sent one or a batch.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn latest_fix(value: &Value) -> Option<Fix> {
    match value.as_array() {
        Some(batch) => batch.iter().filter_map(Fix::from_json).max_by_key(|fix| fix.observed_ms),
        None => Fix::from_json(value),
    }
}

/// The shares sent from here, by account and share: their reporters.
static REPORTERS: Mutex<Option<HashMap<(String, String), Reporter>>> = Mutex::new(None);

/// The longest a share may be asked to be sent for: a share lasts at most `location@max-share-hours` (24 by default),
/// and an installation may allow more; a longer end is the page's mistake.
const SHARE_MAX_MS: i64 = 8 * 24 * 3_600_000;

/// A share the page asks the app to send from this phone.
#[derive(serde::Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ShareAsk {
    pub(crate) share_id: String,
    pub(crate) from_date: i64,
    /// The share's end, epoch milliseconds.
    pub(crate) thru_date: i64,
    pub(crate) approximate: bool,
    pub(crate) keep_trail: bool,
    /// The share's report interval (`location@min-interval-seconds`, or the approximate one).
    pub(crate) interval_seconds: i64,
    /// Whom it is with, for the notification ("Sam and 2 others").
    pub(crate) audience: String,
    /// The end in the owner's zone, as the server words it ("15:30", "Fri 09:00").
    pub(crate) until_text: String,
    /// The audience version the person confirms with these words (`get#AppShare`), sent with each report: the server
    /// refuses another (409 `AUDIENCE_CHANGED`) before it writes or pushes anything.
    pub(crate) audience_version: i64,
    /// Whether it runs until its owner stops it (`location@allow-ongoing`): its end moves forward on the server, so the
    /// phone keeps sending past the end it was given until a report says it ended.
    pub(crate) ongoing: bool,
}

/// Why a share was not read from its server for the app's confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReadRefused {
    /// The server has it no longer as this device's to send (`SHARE_NOT_FOUND`, `SHARE_ENDED`, another device, the
    /// account signed out): let go.
    Gone(String),
    /// No answer, or one that says nothing of the share: asked again later.
    Retry(String),
}

impl ReadRefused {
    /// The reason in words.
    pub(crate) fn reason(&self) -> &str {
        match self {
            Self::Gone(reason) | Self::Retry(reason) => reason,
        }
    }
}

impl ShareAsk {
    /// The ask checked at `now_ms`: a share id of the server's (letters, digits, `_` and `-`, at most 64), an end after
    /// now and within [`SHARE_MAX_MS`], an interval of 1 to 3600 seconds, the audience's words clipped. Else why not.
    pub(crate) fn checked(mut self, now_ms: i64) -> Result<Self, String> {
        let id = self.share_id.trim();
        if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err("Not a share".to_string());
        }
        self.share_id = id.to_string();
        if self.thru_date <= now_ms || self.thru_date > now_ms + SHARE_MAX_MS {
            return Err("The share's end is not ahead".to_string());
        }
        if !(1..=3600).contains(&self.interval_seconds) {
            return Err("Not an interval".to_string());
        }
        self.audience = crate::commands::clip(&self.audience, 400);
        self.until_text = crate::commands::clip(&self.until_text, 40);
        Ok(self)
    }

    /// The share as the native service takes it, with its account.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) fn to_json(&self, account: &str) -> String {
        serde_json::json!({
            "account": account,
            "shareId": self.share_id,
            "fromDate": self.from_date,
            "thruDate": self.thru_date,
            "approximate": self.approximate,
            "keepTrail": self.keep_trail,
            "intervalSeconds": self.interval_seconds,
            "audience": self.audience,
            "untilText": self.until_text,
            "audienceVersion": self.audience_version,
            "ongoing": self.ongoing,
        })
        .to_string()
    }

    /// The share as `to_json` wrote it, with its account (`Native.beginLocation`, a share confirmed again).
    pub(crate) fn from_json(json: &str) -> Option<(String, Self)> {
        let value: Value = serde_json::from_str(json).ok()?;
        let account = value.get("account")?.as_str()?.to_string();
        let share = serde_json::from_value::<Self>(value).ok()?;
        Some((account, share))
    }
}

fn with_reporters<T>(work: impl FnOnce(&mut HashMap<(String, String), Reporter>) -> T) -> T {
    let mut held = moqui_lib::sync::lock(&REPORTERS);
    work(held.get_or_insert_with(HashMap::new))
}

/// The share `share_id` of `account` is sent from here from now on, at most once an `interval_ms`, to the audience the
/// person confirmed (`revision`): a reporter for it, a new one when it was stopped (a Send from this device after
/// another device had it, an audience confirmed again).
pub(crate) fn begin(account: &str, share_id: &str, interval_ms: i64, audience_version: i64) {
    with_reporters(|reporters| {
        let key = (account.to_string(), share_id.to_string());
        match reporters.get_mut(&key) {
            Some(reporter) if reporter.stopped().is_none() => {
                reporter.set_interval(interval_ms);
                reporter.set_audience_version(audience_version);
            }
            _ => {
                let mut reporter = Reporter::new(share_id, interval_ms);
                reporter.set_audience_version(audience_version);
                reporters.insert(key, reporter);
            }
        }
    });
}

/// The host command `report_location` (`Native.reportLocation`): the fix in `fix_json` (none: send a point that waited)
/// of the share `share_id` of `account`, sent now when it may go, through `poster` with the account and its device key
/// (`signed_in`, none when the account is not signed in here, which stops it). Its [`Outcome`] as JSON. The report is
/// posted with no lock held, so a stop or a sign-out meanwhile is not held up; the reporter takes the answer unless it
/// went meanwhile. `key_now` reads the account's key after the post: a key renewed meanwhile tries an `OTHER_DEVICE`
/// again once ([`Reporter::answered_after`]).
pub(crate) fn report_location(
    account: &str,
    share_id: &str,
    fix_json: Option<&str>,
    signed_in: Option<(&Account, &str)>,
    poster: &dyn Poster,
    key_now: &dyn Fn() -> Option<String>,
    now_ms: i64,
) -> String {
    let parsed = fix_json.and_then(|text| serde_json::from_str::<Value>(text).ok());
    if let Some(Value::Array(list)) = &parsed {
        let fixes: Vec<Fix> = list.iter().filter_map(Fix::from_json).collect();
        return report_batch(account, share_id, &fixes, signed_in, poster, key_now, now_ms);
    }
    let fix = parsed.and_then(|json| Fix::from_json(&json));
    let entry = (account.to_string(), share_id.to_string());
    let next = with_reporters(|reporters| {
        let Some(reporter) = reporters.get_mut(&entry) else {
            // never begun here, or forgotten (a sign-out): the service stops it
            return Err(Outcome::Stopped(Stopped::SignedOut));
        };
        if signed_in.is_none() {
            return Err(reporter.stop(Stopped::SignedOut));
        }
        if let Some(fix) = fix {
            reporter.offer(fix);
        }
        match reporter.next(now_ms) {
            Next::Send(sent, form) => Ok((sent, form)),
            Next::Wait(ms) => Err(Outcome::Waiting(ms)),
            Next::Idle => Err(Outcome::Idle),
            Next::Stopped(why) => Err(Outcome::Stopped(why)),
        }
    });
    let outcome = match (next, signed_in) {
        (Err(outcome), _) => outcome,
        (Ok((sent, form)), Some((server, key))) => {
            let fields: Vec<(&str, &str)> = form
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            let answer = poster.post(server, key, REPORT_PATH, &fields);
            if let Err(err) = &answer {
                // the share and the failure only: never the position
                log::info!("Location: a report of share {share_id} did not reach {account}: {err}");
            }
            let key_changed = key_now().is_some_and(|now| now != key);
            with_reporters(|reporters| match reporters.get_mut(&entry) {
                Some(reporter) => reporter.answered_after(sent, answer, now_ms, key_changed),
                None => Outcome::Stopped(Stopped::SignedOut),
            })
        }
        (Ok(_), None) => Outcome::Stopped(Stopped::SignedOut),
    };
    if let Outcome::Stopped(why) = outcome {
        log::info!(
            "Location: share {share_id} of {account} is no longer sent from here ({})",
            why.as_str()
        );
        with_reporters(|reporters| reporters.remove(&entry));
    }
    with_end(&entry, outcome.to_json())
}

/// The outcome with the share's end as its server last answered it (`thruDate`), which an ongoing share's report moves
/// forward: the native service keeps sending until then.
fn with_end(entry: &(String, String), mut json: Value) -> String {
    if let Some(thru) = with_reporters(|reporters| reporters.get(entry).and_then(Reporter::thru_ms)) {
        json["thruDate"] = Value::from(thru);
    }
    json.to_string()
}

/// [`report_location`] for a list of fixes (the ones the native service kept, the oldest first): one batch to the
/// account's server ([`REPORT_BATCH_PATH`]), posted with no lock held. Its [`BatchOutcome`] as JSON, with the share's end.
fn report_batch(
    account: &str,
    share_id: &str,
    fixes: &[Fix],
    signed_in: Option<(&Account, &str)>,
    poster: &dyn Poster,
    key_now: &dyn Fn() -> Option<String>,
    now_ms: i64,
) -> String {
    let entry = (account.to_string(), share_id.to_string());
    let form = with_reporters(|reporters| {
        let Some(reporter) = reporters.get_mut(&entry) else {
            return Err(BatchOutcome::Stopped(Stopped::SignedOut));
        };
        if signed_in.is_none() {
            reporter.stop(Stopped::SignedOut);
            return Err(BatchOutcome::Stopped(Stopped::SignedOut));
        }
        reporter.batch(fixes, now_ms)
    });
    let outcome = match (form, signed_in) {
        (Err(outcome), _) => outcome,
        (Ok(form), Some((server, key))) => {
            let fields: Vec<(&str, &str)> = form
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            let answer = poster.post(server, key, REPORT_BATCH_PATH, &fields);
            if let Err(err) = &answer {
                // the share and the failure only: never a position
                log::info!("Location: a batch of share {share_id} did not reach {account}: {err}");
            }
            let key_changed = key_now().is_some_and(|now| now != key);
            with_reporters(|reporters| match reporters.get_mut(&entry) {
                Some(reporter) => reporter.answered_batch(answer, now_ms, key_changed),
                None => BatchOutcome::Stopped(Stopped::SignedOut),
            })
        }
        (Ok(_), None) => BatchOutcome::Stopped(Stopped::SignedOut),
    };
    if let BatchOutcome::Stopped(why) = outcome {
        log::info!(
            "Location: share {share_id} of {account} is no longer sent from here ({})",
            why.as_str()
        );
        with_reporters(|reporters| reporters.remove(&entry));
    }
    with_end(&entry, outcome.to_json())
}

/// What a stop on the server came to ([`stop_share`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopState {
    /// The server stopped it (or nothing was to be told).
    Stopped,
    /// The server has no such share of the account's, or another device sends it now: nothing to stop from here.
    Gone,
    /// The account's key no longer signs in here (or the account is not here): nothing can be told.
    SignedOut,
    /// No answer, or one that did not stop it: the native code tries again (`LocationStopWorker`).
    Retry,
}

impl StopState {
    /// The name the native code reads.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Gone => "gone",
            Self::SignedOut => "signedOut",
            Self::Retry => "retry",
        }
    }
}

/// The notification's Stop, or the page's (`stop_on_server` false: the page stopped it itself): the share is no longer
/// sent from here, and with `stop_on_server` it is stopped on the account's server (`stop#Share`), so its audience is
/// told at once; with `only_sent_here` (the app's own stop: the permission gone) only while this device sends it, so one
/// another device took over goes on. A [`StopState::Retry`] is the native code's to try again until the server answers.
pub(crate) fn stop_share(
    account: &str,
    share_id: &str,
    stop_on_server: bool,
    only_sent_here: bool,
    signed_in: Option<(&Account, &str)>,
    poster: &dyn Poster,
) -> StopState {
    with_reporters(|reporters| reporters.remove(&(account.to_string(), share_id.to_string())));
    if !stop_on_server {
        return StopState::Stopped;
    }
    let Some((server, key)) = signed_in else {
        return StopState::SignedOut;
    };
    let form = [("shareId", share_id), ("onlySentHere", "true")];
    let form = if only_sent_here { &form[..] } else { &form[..1] };
    match poster.post(server, key, STOP_PATH, form) {
        Ok((status, json)) if status < 400 && json.get("stopped").and_then(Value::as_bool) == Some(true) => {
            StopState::Stopped
        }
        // an answer that is not the transition's JSON (a sign-in page): the key no longer signs in, as the reporter
        // takes it
        Ok((status, Value::Null)) if status < 400 => StopState::SignedOut,
        Ok((status, json))
            if status < 400
                && matches!(
                    json.get("reasonCode").and_then(Value::as_str),
                    Some("SHARE_NOT_FOUND" | "OTHER_DEVICE")
                ) =>
        {
            StopState::Gone
        }
        Ok((401 | 403, _)) => StopState::SignedOut,
        Ok((status, _)) => {
            log::info!("Location: {account} did not take the stop of share {share_id}: HTTP {status}");
            StopState::Retry
        }
        Err(err) => {
            log::info!("Location: the stop of share {share_id} did not reach {account}: {err}");
            StopState::Retry
        }
    }
}

/// `account` signs out, its key still held (`MobileHost::account_signing_out`): each share it sends from here, and each
/// whose stop still waits (`waiting`: `LocationStops`, each with whether it is only while sent from here), is stopped on
/// its server first, so none stays on with no device sending it. Each share with what its stop came to. One the server
/// does not hear of now is stopped by the server when it takes the key's revoke (`stop#DeviceShares`).
pub(crate) fn stop_account_on_server(
    account: &str,
    waiting: &HashMap<String, bool>,
    signed_in: (&Account, &str),
    poster: &dyn Poster,
) -> Vec<(String, StopState)> {
    let mut shares: Vec<(String, bool)> = sending(account).into_iter().map(|share| (share, false)).collect();
    for (share, only_sent_here) in waiting {
        if !shares.iter().any(|(sent, _)| sent == share) {
            shares.push((share.clone(), *only_sent_here));
        }
    }
    shares
        .into_iter()
        .map(|(share, only_sent_here)| {
            let state = stop_share(account, &share, true, only_sent_here, Some(signed_in), poster);
            (share, state)
        })
        .collect()
}

/// The app's read of a share it is asked to send (`/qapps/clientLocationShare`, `get#AppShare`).
pub(crate) const SHARE_PATH: &str = "/qapps/clientLocationShare";

/// The share `share_id` of the account as its server says it is, for the native confirmation and the notification
/// (plans/archive/Location-Sharing.md §3.4): whom with, until when, exact or approximate, its interval and its audience version,
/// all from the server with the account's device key, never from the page that asked. Refused as [`ReadRefused::Gone`]
/// when the server does not have it as an active share of the account's, or this device does not send it (Send from
/// this device first), or the account is signed out; as [`ReadRefused::Retry`] with no answer. An answer with no
/// audience version is refused: the phone never sends to an audience it cannot hold to the person's confirmation.
pub(crate) fn read_share(
    share_id: &str,
    signed_in: (&Account, &str),
    poster: &dyn Poster,
    now_ms: i64,
) -> Result<ShareAsk, ReadRefused> {
    let (server, key) = signed_in;
    let (status, json) = poster
        .post(server, key, SHARE_PATH, &[("shareId", share_id)])
        .map_err(ReadRefused::Retry)?;
    if status == 401 || status == 403 {
        return Err(ReadRefused::Gone("signedOut".to_string()));
    }
    // an answer that is not the transition's JSON (a captive portal, a proxy's page) says nothing of the share: asked
    // again; a signed-out key is answered 401
    if status < 400 && json.is_null() {
        return Err(ReadRefused::Retry("not the server's answer".to_string()));
    }
    if status >= 400 {
        return Err(ReadRefused::Retry(format!("HTTP {status}")));
    }
    if json.get("found").and_then(Value::as_bool) != Some(true) {
        let reason = json
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("The server has no such share")
            .to_string();
        return Err(match json.get("reasonCode").and_then(Value::as_str) {
            Some("SHARE_NOT_FOUND" | "SHARE_ENDED") => ReadRefused::Gone(reason),
            _ => ReadRefused::Retry(reason),
        });
    }
    let share = json.get("share").cloned().unwrap_or(Value::Null);
    if share.get("shareId").and_then(Value::as_str) != Some(share_id) {
        return Err(ReadRefused::Retry("The server answered for another share".to_string()));
    }
    if share.get("fromThisDevice").and_then(Value::as_bool) != Some(true) {
        return Err(ReadRefused::Gone(
            "Another device sends this share: choose Send from this device".to_string(),
        ));
    }
    let audience_version = share
        .get("audienceVersion")
        .and_then(Value::as_i64)
        .ok_or_else(|| ReadRefused::Retry("The server did not say which audience this is".to_string()))?;
    ShareAsk {
        share_id: share_id.to_string(),
        from_date: share.get("fromDate").and_then(Value::as_i64).unwrap_or(0),
        thru_date: share.get("thruDate").and_then(Value::as_i64).unwrap_or(0),
        keep_trail: share.get("keepTrail").and_then(Value::as_bool) == Some(true),
        approximate: share.get("approximate").and_then(Value::as_bool) == Some(true),
        interval_seconds: share.get("intervalSeconds").and_then(Value::as_i64).unwrap_or(0),
        audience: share
            .get("audienceText")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        until_text: share.get("untilText").and_then(Value::as_str).unwrap_or("").to_string(),
        audience_version,
        ongoing: share.get("ongoing").and_then(Value::as_bool) == Some(true),
    }
    .checked(now_ms)
    .map_err(ReadRefused::Gone)
}

/// The share `share_id` of `account` is no longer sent from here, with nothing told to its server.
pub(crate) fn forget_share(account: &str, share_id: &str) {
    with_reporters(|reporters| reporters.remove(&(account.to_string(), share_id.to_string())));
}

/// `account` is signed out or removed here: none of its shares is sent from here any more. The shares it had.
pub(crate) fn forget_account(account: &str) -> Vec<String> {
    with_reporters(|reporters| {
        let gone: Vec<String> = reporters
            .keys()
            .filter(|(of, _)| of == account)
            .map(|(_, share)| share.clone())
            .collect();
        reporters.retain(|(of, _), _| of != account);
        gone
    })
}

/// The shares of `account` sent from here now.
pub(crate) fn sending(account: &str) -> Vec<String> {
    with_reporters(|reporters| {
        let mut shares: Vec<String> = reporters
            .iter()
            .filter(|((of, _), reporter)| of == account && reporter.stopped().is_none())
            .map(|((_, share), _)| share.clone())
            .collect();
        shares.sort();
        shares
    })
}

#[cfg(test)]
#[path = "location_tests.rs"]
mod tests;
