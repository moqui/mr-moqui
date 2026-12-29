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

//! A live location share sent from this device (plans/archive/Location-Sharing.md §3.4): the Android app's foreground service
//! hands each fix of a share it sends to the host (`report_location`), and a [`Reporter`] of that share keeps only the
//! newest point not yet sent and sends it to the account's server ([`REPORT_PATH`], `report#Position`) with the
//! account's device key, as the app's other requests go, so the share's device binding takes it. What the server
//! answers is handled as the browser's Maps page handles it (`Browse.qvue` `report`):
//!
//! - 200: sent; the next waits for the share's interval. Its `thruDate` is the share's end, which an ongoing share's
//!   report moves forward: the reporter keeps the newest ([`Reporter::thru_ms`]).
//! - 429: too soon; the point waits for `retryAfterSeconds`, a newer one taking its place.
//! - 409 `STALE` and another 400: that point is passed over.
//! - 409 `CLOCK_AHEAD` and 400 `BEFORE_SHARE`: the device's clock is off, so from then on points go without the
//!   device's time (the server's), the refused one again at once.
//! - 410 (ended or stopped), 404 (not the account's), 409 `OTHER_DEVICE` (another device sends it now), 401 and 403
//!   or an answer that is not the transition's JSON (signed out): the share is no longer sent here.
//! - No answer (no network) or a 5xx: the point is kept and tried again after the interval.
//!
//! A position is never logged: neither here nor by the callers, whose errors name the share and the status only.

use serde_json::Value;

/// The app's transition that reports a position of a share of the user's own (`webroot` `qapps.xml`).
pub const REPORT_PATH: &str = "/qapps/reportClientLocation";
/// The app's transition that stops a share of the user's own (`stop#Share`), from the notification's Stop.
pub const STOP_PATH: &str = "/qapps/stopClientLocation";

/// The shortest wait after a failure with no answer, in milliseconds, so a lost network is not asked in a loop.
const RETRY_MIN_MS: i64 = 5_000;
/// The wait after a 429 that is not the transition's (the server's tarpit, a proxy) and names no wait of its own.
const BUSY_WAIT_MS: i64 = 30_000;
/// The longest a report or a stop may take, its answer included: a half-open connection gives up then, and the
/// point waits for the next try ([`post_form`]), rather than the proxy's ten minutes for a page's request.
pub const POST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
/// Where [`post_form`] puts the `Retry-After` of an answer that is not JSON, for [`Reporter::answered`].
pub const RETRY_AFTER: &str = "retryAfterHeader";

/// One fix of the device's location, as the phone took it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fix {
    pub latitude: f64,
    pub longitude: f64,
    /// Metres.
    pub accuracy: Option<f64>,
    /// Degrees from north.
    pub heading: Option<f64>,
    /// Metres a second.
    pub speed: Option<f64>,
    /// When the device took it, epoch milliseconds.
    pub observed_ms: i64,
    /// The device's battery when it took the fix, a whole percent from 0 to 100.
    pub battery: Option<i64>,
}

impl Fix {
    /// A fix from the native code's JSON (`latitude`, `longitude`, `accuracy`, `heading`, `speed`, `time`, `battery`):
    /// none when the position is missing, not finite or out of range (the server checks the ranges again).
    pub fn from_json(json: &Value) -> Option<Self> {
        let number = |name: &str| json.get(name).and_then(Value::as_f64).filter(|value| value.is_finite());
        let latitude = number("latitude").filter(|value| (-90.0..=90.0).contains(value))?;
        let longitude = number("longitude").filter(|value| (-180.0..=180.0).contains(value))?;
        let observed_ms = json.get("time").and_then(Value::as_i64).filter(|time| *time > 0)?;
        Some(Self {
            latitude,
            longitude,
            accuracy: number("accuracy").filter(|value| *value >= 0.0),
            heading: number("heading").filter(|value| (0.0..=360.0).contains(value)),
            speed: number("speed").filter(|value| *value >= 0.0),
            observed_ms,
            battery: json
                .get("battery")
                .and_then(Value::as_i64)
                .filter(|value| (0..=100).contains(value)),
        })
    }

    /// The fix as one entry of a batch ([`REPORT_BATCH_PATH`]): always with the device's time, which a fix kept with no
    /// network needs.
    fn to_batch_json(self) -> Value {
        let mut entry = serde_json::json!({
            "latitude": self.latitude,
            "longitude": self.longitude,
            "observedDate": self.observed_ms,
        });
        for (name, value) in [("accuracy", self.accuracy), ("heading", self.heading), ("speed", self.speed)] {
            if let Some(value) = value {
                entry[name] = serde_json::json!(value);
            }
        }
        if let Some(battery) = self.battery {
            entry["batteryLevel"] = serde_json::json!(battery);
        }
        entry
    }
}

/// Why a share is no longer sent from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// 410: the share ended or was stopped.
    Ended,
    /// 404: not a share of the account's.
    NotFound,
    /// 409 `OTHER_DEVICE`: another device of the owner's sends it now (its Send from here).
    OtherDevice,
    /// 401, 403, or an answer that is not the transition's JSON: the account is signed out.
    SignedOut,
    /// 409 `AUDIENCE_CHANGED`: the share's audience changed after the person confirmed whom the phone sends to (its
    /// version): not sent until they confirm it again.
    AudienceChanged,
}

impl Stopped {
    /// The name the native code reads.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ended => "ended",
            Self::NotFound => "notFound",
            Self::OtherDevice => "otherDevice",
            Self::SignedOut => "signedOut",
            Self::AudienceChanged => "audienceChanged",
        }
    }
}

/// What a report came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The point was sent and taken.
    Sent,
    /// A point waits: send again after this many milliseconds (the interval, a 429's `retryAfterSeconds`, a failure).
    Waiting(i64),
    /// The point was passed over (409 `STALE`, a 400): nothing waits.
    Dropped,
    /// Nothing to send.
    Idle,
    /// The share is no longer sent from here.
    Stopped(Stopped),
}

impl Outcome {
    /// The outcome as the native code reads it: `{"state": "sent" | "waiting" | "dropped" | "idle" | "stopped",
    /// "waitMs", "reason"}`.
    pub fn to_json(self) -> Value {
        match self {
            Self::Sent => serde_json::json!({ "state": "sent" }),
            Self::Waiting(ms) => serde_json::json!({ "state": "waiting", "waitMs": ms.max(0) }),
            Self::Dropped => serde_json::json!({ "state": "dropped" }),
            Self::Idle => serde_json::json!({ "state": "idle" }),
            Self::Stopped(why) => serde_json::json!({ "state": "stopped", "reason": why.as_str() }),
        }
    }
}

/// What a [`Reporter`] does next.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// Post this form to [`REPORT_PATH`] for the point it holds, then hand the answer to [`Reporter::answered`].
    Send(Fix, Vec<(String, String)>),
    /// Not yet: the newest point waits this many milliseconds (or a report is under way).
    Wait(i64),
    /// Nothing to send.
    Idle,
    /// The share is no longer sent from here.
    Stopped(Stopped),
}

/// The reports of one share sent from this device: the newest point not yet sent, when the next may go, and whether
/// points go with the device's time.
#[derive(Debug)]
pub struct Reporter {
    share_id: String,
    interval_ms: i64,
    pending: Option<Fix>,
    /// The time of the newest point sent or passed over: an older one is never sent after it.
    last_ms: Option<i64>,
    next_at_ms: i64,
    server_time: bool,
    /// The audience version the person confirmed (the app's own dialog), sent with each report: the server refuses a
    /// report of another version (409 `AUDIENCE_CHANGED`) before it writes or pushes anything.
    audience_version: Option<i64>,
    in_flight: bool,
    stopped: Option<Stopped>,
    /// An `OTHER_DEVICE` across a renewal of the device key was tried again once.
    renewal_retried: bool,
    /// The share's end as the server last answered it (`thruDate` of a taken report, epoch milliseconds): an ongoing
    /// share's end moves forward on a report (`location@allow-ongoing`), so the newest one the server gave is kept.
    thru_ms: Option<i64>,
    /// The newest time of the batch under way ([`Reporter::batch`]): a batch the server refuses as a whole (400) is
    /// let go up to it, so one bad batch never holds up the rest.
    batch_through: Option<i64>,
}

/// The app's transition that takes the positions a device kept with no network, in one batch (`report#Positions`).
pub const REPORT_BATCH_PATH: &str = "/qapps/reportClientLocations";
/// The most positions a batch holds (`report#Positions` takes at most 500).
pub const BATCH_MAX: usize = 500;

/// What a batch came to ([`Reporter::answered_batch`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchOutcome {
    /// The server took the batch: the device lets go of every position up to `through_ms`; `taken` of them were new.
    Taken { through_ms: i64, taken: i64 },
    /// Not now: send the same positions again after this many milliseconds.
    Waiting(i64),
    /// The server has no batch transition (an older server): the positions go one at a time ([`Reporter::report`]).
    Unsupported,
    /// The share is no longer sent from here.
    Stopped(Stopped),
}

impl BatchOutcome {
    /// The outcome as the native code reads it: `{"state": "sent" | "waiting" | "unsupported" | "stopped", "through",
    /// "taken", "waitMs", "reason"}`.
    pub fn to_json(self) -> Value {
        match self {
            Self::Taken { through_ms, taken } => {
                serde_json::json!({ "state": "sent", "through": through_ms, "taken": taken })
            }
            Self::Waiting(ms) => serde_json::json!({ "state": "waiting", "waitMs": ms.max(0) }),
            Self::Unsupported => serde_json::json!({ "state": "unsupported" }),
            Self::Stopped(why) => serde_json::json!({ "state": "stopped", "reason": why.as_str() }),
        }
    }
}

impl Reporter {
    /// The reporter of `share_id`, sent at most once an `interval_ms` (the share's report interval:
    /// `location@min-interval-seconds`, or `location@approximate-interval-seconds` for an approximate share).
    pub fn new(share_id: &str, interval_ms: i64) -> Self {
        Self {
            share_id: share_id.to_string(),
            interval_ms: interval_ms.max(1_000),
            pending: None,
            last_ms: None,
            next_at_ms: 0,
            server_time: false,
            audience_version: None,
            in_flight: false,
            stopped: None,
            renewal_retried: false,
            thru_ms: None,
            batch_through: None,
        }
    }

    /// The form of a batch of `fixes` (the oldest first, at most [`BATCH_MAX`]) to post to [`REPORT_BATCH_PATH`] now,
    /// marking a report under way; or why not now: the share stopped, a report under way, the interval not over (each a
    /// [`BatchOutcome`]). Hand the answer to [`Self::answered_batch`].
    ///
    /// # Errors
    ///
    /// The outcome to give the native code when the batch may not go now.
    pub fn batch(&mut self, fixes: &[Fix], now_ms: i64) -> Result<Vec<(String, String)>, BatchOutcome> {
        if let Some(why) = self.stopped {
            return Err(BatchOutcome::Stopped(why));
        }
        if self.in_flight {
            return Err(BatchOutcome::Waiting(self.interval_ms));
        }
        if now_ms < self.next_at_ms {
            return Err(BatchOutcome::Waiting(self.next_at_ms - now_ms));
        }
        let fixes = &fixes[..fixes.len().min(BATCH_MAX)];
        let Some(through) = fixes.iter().map(|fix| fix.observed_ms).max() else {
            return Err(BatchOutcome::Waiting(self.interval_ms));
        };
        let positions: Vec<Value> = fixes.iter().copied().map(Fix::to_batch_json).collect();
        let mut form = vec![
            ("shareId".to_string(), self.share_id.clone()),
            ("positions".to_string(), Value::Array(positions).to_string()),
        ];
        if let Some(version) = self.audience_version {
            form.push(("audienceVersion".to_string(), version.to_string()));
        }
        self.in_flight = true;
        self.batch_through = Some(through);
        Ok(form)
    }

    /// The server's answer to the batch [`Self::batch`] made, at `now_ms`; `key_changed` as for
    /// [`Self::answered_after`]. An answer that says nothing of the batch at a 404 or 405 is a server with no batch
    /// transition ([`BatchOutcome::Unsupported`]); a batch the server refuses as a whole (400) is let go, as a single
    /// report's refusal is.
    pub fn answered_batch(&mut self, answer: Result<(u16, Value), String>, now_ms: i64, key_changed: bool) -> BatchOutcome {
        self.in_flight = false;
        let through = self.batch_through.take();
        if let Some(why) = self.stopped {
            return BatchOutcome::Stopped(why);
        }
        let retry = self.interval_ms.max(RETRY_MIN_MS);
        let (http, json) = match answer {
            Ok(answer) => answer,
            Err(_) => return self.wait_batch(now_ms, retry),
        };
        if http == 401 || http == 403 {
            return self.stop_batch(Stopped::SignedOut);
        }
        if http >= 500 {
            return self.wait_batch(now_ms, retry);
        }
        let Some(status) = json.get("statusCode").and_then(Value::as_i64) else {
            return match http {
                404 | 405 => BatchOutcome::Unsupported,
                408 | 429 => {
                    let default = if http == 429 { BUSY_WAIT_MS } else { retry };
                    let wait = json
                        .get(RETRY_AFTER)
                        .and_then(Value::as_i64)
                        .map_or(default, |seconds| seconds.clamp(1, 3600) * 1000);
                    self.wait_batch(now_ms, wait)
                }
                _ => self.stop_batch(Stopped::SignedOut),
            };
        };
        let reason = json.get("reasonCode").and_then(Value::as_str).unwrap_or("");
        match (status, reason) {
            (200, _) => {
                if let Some(thru) = json.get("thruDate").and_then(Value::as_i64).filter(|thru| *thru > 0) {
                    self.thru_ms = Some(self.thru_ms.map_or(thru, |known| known.max(thru)));
                }
                let through_ms = json
                    .get("throughDate")
                    .and_then(Value::as_i64)
                    .or(through)
                    .unwrap_or(0);
                self.last_ms = Some(self.last_ms.map_or(through_ms, |last| last.max(through_ms)));
                self.next_at_ms = now_ms + self.interval_ms;
                BatchOutcome::Taken {
                    through_ms,
                    taken: json.get("taken").and_then(Value::as_i64).unwrap_or(0),
                }
            }
            (429, _) => {
                let seconds = json
                    .get("retryAfterSeconds")
                    .and_then(Value::as_i64)
                    .unwrap_or(1)
                    .clamp(1, 3600);
                self.wait_batch(now_ms, seconds * 1000)
            }
            (410, _) => self.stop_batch(Stopped::Ended),
            (404, _) => self.stop_batch(Stopped::NotFound),
            (409, "OTHER_DEVICE") if key_changed && !self.renewal_retried => {
                self.renewal_retried = true;
                self.wait_batch(now_ms, 0)
            }
            (409, "OTHER_DEVICE") => self.stop_batch(Stopped::OtherDevice),
            (409, "AUDIENCE_CHANGED") => self.stop_batch(Stopped::AudienceChanged),
            (400, _) => {
                self.next_at_ms = now_ms + self.interval_ms;
                BatchOutcome::Taken { through_ms: through.unwrap_or(0), taken: 0 }
            }
            _ => self.wait_batch(now_ms, retry),
        }
    }

    fn wait_batch(&mut self, now_ms: i64, wait_ms: i64) -> BatchOutcome {
        self.next_at_ms = now_ms + wait_ms;
        BatchOutcome::Waiting(wait_ms)
    }

    fn stop_batch(&mut self, why: Stopped) -> BatchOutcome {
        self.stop(why);
        BatchOutcome::Stopped(why)
    }

    /// The share's id.
    pub fn share_id(&self) -> &str {
        &self.share_id
    }

    /// Why it is no longer sent, once it is not.
    pub fn stopped(&self) -> Option<Stopped> {
        self.stopped
    }

    /// The share's end as the server last answered it, epoch milliseconds; none before a report was taken.
    pub fn thru_ms(&self) -> Option<i64> {
        self.thru_ms
    }

    /// The audience version the person confirmed for this share, sent from now on.
    pub fn set_audience_version(&mut self, version: i64) {
        self.audience_version = Some(version);
    }

    /// The interval changed (the share became approximate, the server's setting): from the next send on.
    pub fn set_interval(&mut self, interval_ms: i64) {
        self.interval_ms = interval_ms.max(1_000);
    }

    /// A new fix: kept as the point to send when it is newer than the one waiting and than the last one sent; an older
    /// one is dropped.
    pub fn offer(&mut self, fix: Fix) {
        if self.stopped.is_some() || self.last_ms.is_some_and(|last| fix.observed_ms <= last) {
            return;
        }
        if self
            .pending
            .is_none_or(|pending| fix.observed_ms >= pending.observed_ms)
        {
            self.pending = Some(fix);
        }
    }

    /// What to do at `now_ms`: send the point waiting (marking a report under way), wait, or nothing.
    pub fn next(&mut self, now_ms: i64) -> Next {
        if let Some(why) = self.stopped {
            return Next::Stopped(why);
        }
        if self.in_flight {
            return Next::Wait(self.interval_ms);
        }
        let Some(fix) = self.pending else {
            return Next::Idle;
        };
        if now_ms < self.next_at_ms {
            return Next::Wait(self.next_at_ms - now_ms);
        }
        self.pending = None;
        self.in_flight = true;
        Next::Send(fix, self.form(&fix))
    }

    /// The form of a report of `fix`: no device time once the server's is used.
    fn form(&self, fix: &Fix) -> Vec<(String, String)> {
        let mut form = vec![
            ("shareId".to_string(), self.share_id.clone()),
            ("latitude".to_string(), fix.latitude.to_string()),
            ("longitude".to_string(), fix.longitude.to_string()),
        ];
        for (name, value) in [
            ("accuracy", fix.accuracy),
            ("heading", fix.heading),
            ("speed", fix.speed),
        ] {
            if let Some(value) = value {
                form.push((name.to_string(), value.to_string()));
            }
        }
        if let Some(battery) = fix.battery {
            form.push(("batteryLevel".to_string(), battery.to_string()));
        }
        if let Some(version) = self.audience_version {
            form.push(("audienceVersion".to_string(), version.to_string()));
        }
        if !self.server_time {
            form.push(("observedDate".to_string(), fix.observed_ms.to_string()));
        }
        form
    }

    /// The server's answer to the report of `sent` (its HTTP status and JSON, or the failure of a request with no
    /// answer), at `now_ms`.
    pub fn answered(&mut self, sent: Fix, answer: Result<(u16, Value), String>, now_ms: i64) -> Outcome {
        self.answered_after(sent, answer, now_ms, false)
    }

    /// [`Self::answered`], with `key_changed` when the account's device key changed while the report was posted (a
    /// renewal: the server moves the device's shares to the new key before the client keeps it, so a report with the
    /// old key may be refused as another device's). Such an `OTHER_DEVICE` is tried again at once, once.
    pub fn answered_after(
        &mut self,
        sent: Fix,
        answer: Result<(u16, Value), String>,
        now_ms: i64,
        key_changed: bool,
    ) -> Outcome {
        self.in_flight = false;
        if let Some(why) = self.stopped {
            return Outcome::Stopped(why);
        }
        let (http, json) = match answer {
            Ok(answer) => answer,
            Err(_) => return self.again(sent, now_ms, self.interval_ms.max(RETRY_MIN_MS)),
        };
        if http == 401 || http == 403 {
            return self.stop(Stopped::SignedOut);
        }
        if http >= 500 {
            return self.again(sent, now_ms, self.interval_ms.max(RETRY_MIN_MS));
        }
        let Some(status) = json.get("statusCode").and_then(Value::as_i64) else {
            // a timeout or a limit of something between (the server's tarpit, a proxy): tried again after its wait
            if http == 408 || http == 429 {
                let default = if http == 429 {
                    BUSY_WAIT_MS
                } else {
                    self.interval_ms.max(RETRY_MIN_MS)
                };
                let wait = json
                    .get(RETRY_AFTER)
                    .and_then(Value::as_i64)
                    .map_or(default, |seconds| seconds.clamp(1, 3600) * 1000);
                return self.again(sent, now_ms, wait);
            }
            // an answer that is not the transition's JSON (a sign-in page): the key no longer signs in
            return self.stop(Stopped::SignedOut);
        };
        let reason = json.get("reasonCode").and_then(Value::as_str).unwrap_or("");
        match (status, reason) {
            (200, _) => {
                self.last_ms = Some(sent.observed_ms);
                // the share's end the server answers: an ongoing share's moves forward, and an older answer never
                // takes it back
                if let Some(thru) = json.get("thruDate").and_then(Value::as_i64).filter(|thru| *thru > 0) {
                    self.thru_ms = Some(self.thru_ms.map_or(thru, |known| known.max(thru)));
                }
                self.next_at_ms = now_ms + self.interval_ms;
                self.waiting_or(Outcome::Sent)
            }
            (429, _) => {
                let seconds = json
                    .get("retryAfterSeconds")
                    .and_then(Value::as_i64)
                    .unwrap_or(1)
                    .clamp(1, 3600);
                self.again(sent, now_ms, seconds * 1000)
            }
            (410, _) => self.stop(Stopped::Ended),
            (404, _) => self.stop(Stopped::NotFound),
            (409, "OTHER_DEVICE") if key_changed && !self.renewal_retried => {
                self.renewal_retried = true;
                self.again(sent, now_ms, 0)
            }
            (409, "OTHER_DEVICE") => self.stop(Stopped::OtherDevice),
            // the audience is not the one the person confirmed: nothing was written or pushed, and nothing more goes
            (409, "AUDIENCE_CHANGED") => self.stop(Stopped::AudienceChanged),
            (409, "CLOCK_AHEAD") | (400, "BEFORE_SHARE") => {
                // the device's clock is off from the server's: the server's time from now on, this point again now
                self.server_time = true;
                self.again(sent, now_ms, 0)
            }
            (409 | 400, _) => {
                self.last_ms = Some(sent.observed_ms.max(self.last_ms.unwrap_or(i64::MIN)));
                self.next_at_ms = now_ms + self.interval_ms;
                self.waiting_or(Outcome::Dropped)
            }
            _ => self.again(sent, now_ms, self.interval_ms.max(RETRY_MIN_MS)),
        }
    }

    /// Report `fix` now if it may go (the newest point kept otherwise), posting with `post`: the one call of the native
    /// code for each fix, and with no fix for a point that waited.
    pub fn report(
        &mut self,
        fix: Option<Fix>,
        now_ms: i64,
        post: impl FnOnce(&[(String, String)]) -> Result<(u16, Value), String>,
    ) -> Outcome {
        if let Some(fix) = fix {
            self.offer(fix);
        }
        match self.next(now_ms) {
            Next::Send(sent, form) => {
                let answer = post(&form);
                self.answered(sent, answer, now_ms)
            }
            Next::Wait(ms) => Outcome::Waiting(ms),
            Next::Idle => Outcome::Idle,
            Next::Stopped(why) => Outcome::Stopped(why),
        }
    }

    /// The share is no longer sent from here (the user's Stop, a sign-out): what waits is dropped.
    pub fn stop(&mut self, why: Stopped) -> Outcome {
        self.stopped = Some(why);
        self.pending = None;
        Outcome::Stopped(why)
    }

    /// `sent` is sent again `wait_ms` after `now_ms`, unless a newer point came meanwhile, which goes then instead.
    fn again(&mut self, sent: Fix, now_ms: i64, wait_ms: i64) -> Outcome {
        if self
            .pending
            .is_none_or(|pending| pending.observed_ms < sent.observed_ms)
        {
            self.pending = Some(sent);
        }
        self.next_at_ms = now_ms + wait_ms;
        Outcome::Waiting(wait_ms)
    }

    /// After a point went (or was passed over): a newer one that came while it was sent waits for the interval.
    fn waiting_or(&self, done: Outcome) -> Outcome {
        match self.pending {
            Some(_) => Outcome::Waiting(self.interval_ms),
            None => done,
        }
    }
}

/// A form posted to `path` on the account's server at `base`, signed by its device key `key`, through `proxy` within
/// `timeout` ([`POST_TIMEOUT`]): the answer's HTTP status and JSON (null when it is not JSON; then its `Retry-After`
/// in seconds, if any, as [`RETRY_AFTER`]), or why there was none. The error names the server, never the form.
///
/// # Errors
///
/// When no answer came within `timeout` (or none at all).
pub fn post_form(
    proxy: &crate::proxy::Proxy,
    base: &str,
    key: &str,
    path: &str,
    form: &[(&str, &str)],
    timeout: std::time::Duration,
) -> Result<(u16, Value), String> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form.iter().copied())
        .finish();
    let request = crate::proxy::Request {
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
        body: body.into_bytes(),
    };
    let upstream = proxy
        .send_within(base, Some(key), crate::SHELL_ORIGIN, request, Some(timeout))
        .map_err(|err| err.to_string())?;
    let status = upstream.status;
    let retry_after = upstream
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
        .and_then(|(_, value)| value.trim().parse::<i64>().ok());
    let bytes = upstream.body().map_err(|err| err.to_string())?;
    let json = match serde_json::from_slice::<Value>(&bytes) {
        Ok(json) => json,
        Err(_) => retry_after.map_or(Value::Null, |seconds| serde_json::json!({ RETRY_AFTER: seconds })),
    };
    Ok((status, json))
}

#[cfg(test)]
#[path = "location_tests.rs"]
mod tests;
