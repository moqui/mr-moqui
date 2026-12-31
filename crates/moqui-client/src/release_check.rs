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

//! The apps' release check (plans/Release-Checks.md §2.3, D4 and D7; docs/Privacy.md): the latest `v<X.Y.Z>` tag of
//! the release repository, compared with the app's own version, so a build of any kind (one of the release's
//! downloads, or one built from source for a system with none) learns of a newer release.
//!
//! The tags are read as git reads them, over smart HTTP protocol v2: one POST of `ls-refs` with `ref-prefix
//! refs/tags/v`, so the answer holds the version tags alone (no branches, no pull request refs). It works on any git
//! host (GitHub, GitLab, Gitea, MR Moqui's own git server) with no API and no token. The request carries nothing of the
//! user: no cookie, no account, no version, and a user agent that names only the check.
//!
//! The app keeps [`State`] in its config directory: when it last asked, what it found, the version it told the user
//! of, and whether the daily check is on. [`check`] is the whole round for a caller on a plain thread (reqwest's
//! blocking client: not in an async context).

use std::io::Read;
use std::path::Path;
use std::time::Duration;

pub use semver::Version;
use serde::{Deserialize, Serialize};

use crate::Error;

/// The release repository of the project's own builds. A build of another's names its own with `MOQUI_RELEASE_REPO`
/// at build time; an empty value turns the check off for that build.
pub const DEFAULT_REPOSITORY: &str = "https://github.com/moqui/mr-moqui.git";

/// The file of [`State`] in the app's config directory.
pub const STATE_FILE: &str = "release-check.json";

/// A day, in milliseconds: the check asks at most once a day, and at a start after a day away.
pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// The most an answer may hold: tags alone, about 64 bytes each.
const MAX_ANSWER_BYTES: usize = 256 * 1024;

/// Seconds the request may take, its answer read included.
const TIMEOUT_SECONDS: u64 = 30;

/// The user agent: the check's name, not the app's version.
const USER_AGENT: &str = "moqui-release-check";

/// The release repository this build asks, or None when the build turned the check off.
#[must_use]
pub fn repository() -> Option<&'static str> {
    match option_env!("MOQUI_RELEASE_REPO") {
        Some(repo) if repo.trim().is_empty() => None,
        Some(repo) => Some(repo.trim()),
        None => Some(DEFAULT_REPOSITORY),
    }
}

/// The page of release `version` on the repository's host (`<repository>/releases/tag/v<version>`, as GitHub, Gitea
/// and Forgejo name it).
#[must_use]
pub fn release_page(repository: &str, version: &Version) -> String {
    let base = repository.trim_end_matches('/');
    let base = base.strip_suffix(".git").unwrap_or(base);
    format!("{base}/releases/tag/v{version}")
}

/// What the app keeps of the check, in [`STATE_FILE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    /// The daily check is on (D7: on by default, and the user can turn it off).
    pub enabled: bool,
    /// When the last check answered, in milliseconds since the epoch; 0 before the first.
    pub last_check_ms: i64,
    /// The latest release that check found, if any.
    pub latest: Option<String>,
    /// The release the user was told of, so each is told once.
    pub notified: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        State {
            enabled: true,
            last_check_ms: 0,
            latest: None,
            notified: None,
        }
    }
}

impl State {
    /// The state kept in `dir`, or the default when there is none or it does not read.
    #[must_use]
    pub fn load(dir: &Path) -> State {
        std::fs::read(dir.join(STATE_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Keep the state in `dir`.
    ///
    /// # Errors
    ///
    /// Returns why when the file cannot be written.
    pub fn save(&self, dir: &Path) -> Result<(), Error> {
        std::fs::create_dir_all(dir).map_err(|err| Error::new(format!("{}: {err}", dir.display())))?;
        let path = dir.join(STATE_FILE);
        let text = serde_json::to_vec_pretty(self).map_err(|err| Error::new(err.to_string()))?;
        std::fs::write(&path, text).map_err(|err| Error::new(format!("{}: {err}", path.display())))
    }

    /// Whether the daily check is due at `now_ms`: it is on and has not answered for a day (which a start after a day
    /// away also is).
    #[must_use]
    pub fn due(&self, now_ms: i64) -> bool {
        self.enabled && now_ms.saturating_sub(self.last_check_ms) >= DAY_MS
    }
}

/// What one check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The latest release, None when the repository has none.
    pub latest: Option<Version>,
    /// That release is newer than this app.
    pub newer: bool,
    /// The user is to be told of it now: newer, and not told of before (a check by hand tells always).
    pub notify: bool,
}

/// Whether `latest` is newer than `current`. An app built from the git head (`0.1.0-head`) is after every prerelease of
/// its version and before the release: semver has `head` before `rc1`, so its own order would offer it an older build.
#[must_use]
pub fn newer(current: &Version, latest: &Version) -> bool {
    if current.pre.as_str() == "head" && !latest.pre.is_empty() {
        let numbers = |version: &Version| (version.major, version.minor, version.patch);
        return numbers(latest) > numbers(current);
    }
    latest > current
}

/// Ask the repository, then update and keep the state in `dir`: the whole check. `current` is the app's version,
/// `by_hand` a check the user asked for (it tells them of a newer release even when told before).
///
/// # Errors
///
/// Returns why the repository did not answer; the state is left as it was, so the next start asks again.
pub fn check(dir: &Path, repository: &str, current: &Version, now_ms: i64, by_hand: bool) -> Result<Report, Error> {
    let latest = latest_release(repository, current)?;
    let mut state = State::load(dir);
    let report = record(&mut state, latest, current, now_ms, by_hand);
    if let Err(err) = state.save(dir) {
        tracing::warn!("Could not keep the release check's state: {err}");
    }
    Ok(report)
}

/// Note in `state` what a check found at `now_ms`, and say whether the user is to be told: a newer release not told
/// of before, or any newer release for a check by hand.
pub(crate) fn record(
    state: &mut State,
    latest: Option<Version>,
    current: &Version,
    now_ms: i64,
    by_hand: bool,
) -> Report {
    state.last_check_ms = now_ms;
    state.latest = latest.as_ref().map(Version::to_string);
    let is_newer = latest.as_ref().is_some_and(|latest| newer(current, latest));
    let notify = is_newer && (by_hand || state.notified != state.latest);
    if notify {
        state.notified.clone_from(&state.latest);
    }
    Report {
        latest,
        newer: is_newer,
        notify,
    }
}

/// The latest release of `repository` (`https://host/owner/name.git`): the greatest `v<X.Y.Z>` tag, a prerelease only
/// when `current` is one.
///
/// # Errors
///
/// Returns why when the repository cannot be reached or its answer is not an `ls-refs` answer.
pub fn latest_release(repository: &str, current: &Version) -> Result<Option<Version>, Error> {
    let url = format!("{}/git-upload-pack", repository.trim_end_matches('/'));
    #[cfg(debug_assertions)]
    let builder = moqui_lib::dev_ca::builder(false)?;
    #[cfg(not(debug_assertions))]
    let builder = reqwest::blocking::Client::builder();
    let client = builder
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(TIMEOUT_SECONDS))
        .connect_timeout(Duration::from_secs(crate::http::CONNECT_SECONDS))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|err| Error::new(format!("HTTP client: {err}")))?;
    let response = client
        .post(&url)
        .header("Git-Protocol", "version=2")
        .header("Content-Type", "application/x-git-upload-pack-request")
        .header("Accept", "application/x-git-upload-pack-result")
        .body(ls_refs_request())
        .send()
        .map_err(|err| Error::new(format!("the release repository: {}", crate::http::transport(err))))?;
    if !response.status().is_success() {
        return Err(Error::new(format!(
            "the release repository answered {}",
            response.status()
        )));
    }
    let mut body = Vec::new();
    response
        .take(MAX_ANSWER_BYTES as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|err| Error::new(format!("the release repository's answer did not read: {err}")))?;
    if body.len() > MAX_ANSWER_BYTES {
        return Err(Error::new(format!(
            "the release repository's answer is larger than {} KiB",
            MAX_ANSWER_BYTES >> 10
        )));
    }
    let refs = parse_ls_refs(&body).map_err(Error::new)?;
    Ok(latest_version(&refs, current))
}

/// The body of the `ls-refs` request: the command, a delimiter, the tag prefix, the end.
#[must_use]
pub(crate) fn ls_refs_request() -> Vec<u8> {
    let mut body = Vec::new();
    pkt_line(&mut body, b"command=ls-refs\n");
    body.extend_from_slice(b"0001");
    pkt_line(&mut body, b"ref-prefix refs/tags/v\n");
    body.extend_from_slice(b"0000");
    body
}

fn pkt_line(out: &mut Vec<u8>, data: &[u8]) {
    out.extend_from_slice(format!("{:04x}", data.len() + 4).as_bytes());
    out.extend_from_slice(data);
}

/// The ref names of an `ls-refs` answer: pkt-lines of `<oid> <name>[ <attribute>...]` to a flush packet.
///
/// # Errors
///
/// Returns why when it is not such an answer (an `ERR` packet, a bad length, no flush), as a server that does not
/// speak protocol v2 answers.
pub(crate) fn parse_ls_refs(body: &[u8]) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    let mut rest = body;
    loop {
        let Some((head, tail)) = rest.split_first_chunk::<4>() else {
            return Err("the release repository's answer is not a git protocol v2 ls-refs answer".to_string());
        };
        let length = std::str::from_utf8(head)
            .ok()
            .and_then(|hex| usize::from_str_radix(hex, 16).ok())
            .ok_or("the release repository's answer has a bad packet length")?;
        match length {
            0 => return Ok(names),
            1..=3 => return Err("the release repository's answer has an unexpected packet".to_string()),
            _ => {}
        }
        let Some((data, tail)) = tail.split_at_checked(length - 4) else {
            return Err("the release repository's answer is cut short".to_string());
        };
        let line = String::from_utf8_lossy(data);
        let line = line.trim_end_matches('\n');
        if let Some(message) = line.strip_prefix("ERR ") {
            return Err(format!("the release repository refused the request: {message}"));
        }
        let name = line
            .split(' ')
            .nth(1)
            .ok_or("the release repository's answer has a line with no ref name")?;
        names.push(name.to_string());
        rest = tail;
    }
}

/// The greatest version of the `refs/tags/v<X.Y.Z>` names, a prerelease only when `current` is one; names of another
/// form are passed over.
#[must_use]
pub(crate) fn latest_version(names: &[String], current: &Version) -> Option<Version> {
    names
        .iter()
        .filter_map(|name| name.strip_prefix("refs/tags/v"))
        .filter_map(|text| Version::parse(text).ok())
        .filter(|version| version.pre.is_empty() || !current.pre.is_empty())
        .max()
}

#[cfg(test)]
#[path = "release_check_tests.rs"]
mod tests;
