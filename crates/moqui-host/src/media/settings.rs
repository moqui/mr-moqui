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

//! The `media` conf element (plans/archive/Media.md §2.3 "Conf"; its defaults and notes are in MoquiDefaultConf.xml): read on
//! each use, so a change takes effect at the next job (the pool is started again when what it runs with changed). An
//! admin's own presets are its `preset` children, read from the conf only, never from a request (§2.2).

use std::collections::BTreeMap;
use std::time::Duration;

use moqui_helper::proto::Check;
use moqui_lib::node::MNode;
use moqui_media::proto::{AdminPreset, WebFormat};

/// The hardware accelerations `media@hwaccel` `auto` allows.
const AUTO_HWACCEL: [&str; 3] = ["vaapi", "cuda", "videotoolbox"];

/// The `media` settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MediaSettings {
    pub enabled: bool,
    pub helper_command: String,
    /// No job without the kernel's sandbox around the helper (`--require-sandbox`); off, what is missing is a warning.
    pub require_sandbox: bool,
    pub workers: usize,
    /// 0: FFmpeg's own count.
    pub threads: u32,
    pub queue: usize,
    pub job_timeout: Duration,
    pub memory_limit_mb: u64,
    pub max_input_mb: u64,
    /// The accelerations the helper may use; none when empty.
    pub hwaccel: Vec<String>,
    pub web_format: WebFormat,
    pub variant_location: String,
    pub variant_days: u64,
    /// The films converted at once for who waits to play them.
    pub conversions: usize,
    /// Without an ask for so long a conversion is broken off.
    pub conversion_idle: Duration,
}

impl MediaSettings {
    /// The settings from `get`, which answers an attribute of `media` by its name (empty when not set); a value that is
    /// not a number takes the default.
    pub(crate) fn read(get: impl Fn(&str) -> String) -> MediaSettings {
        let number = |name: &str, default: u64, least: u64| -> u64 {
            get(name)
                .trim()
                .parse::<u64>()
                .map_or(default, |value| value.max(least))
        };
        let hwaccel = match get("hwaccel").trim() {
            "" | "none" => Vec::new(),
            "auto" => AUTO_HWACCEL.iter().map(|name| (*name).to_string()).collect(),
            list => list
                .split(',')
                .map(|name| name.trim().to_ascii_lowercase())
                .filter(|name| !name.is_empty() && name != "none")
                .collect(),
        };
        let variant_location = match get("variant-location").trim() {
            "" => "runtime://tmp/media-variant".to_string(),
            location => location.trim_end_matches('/').to_string(),
        };
        MediaSettings {
            enabled: get("enabled").trim() != "false",
            helper_command: get("helper-command").trim().to_string(),
            require_sandbox: get("require-sandbox").trim() == "true",
            workers: usize::try_from(number("workers", 2, 1)).unwrap_or(2).min(64),
            threads: u32::try_from(number("threads", 0, 0))
                .unwrap_or(0)
                .min(moqui_media::proto::MAX_THREADS),
            queue: usize::try_from(number("queue", 32, 0)).unwrap_or(32),
            job_timeout: Duration::from_secs(number("job-timeout-seconds", 1800, 1)),
            memory_limit_mb: number("memory-limit-mb", 4096, 64),
            max_input_mb: number("max-input-mb", 4096, 1),
            hwaccel,
            web_format: if get("web-format").trim().eq_ignore_ascii_case("mp4") {
                WebFormat::Mp4
            } else {
                WebFormat::Webm
            },
            variant_location,
            variant_days: number("variant-days", 30, 1),
            conversions: usize::try_from(number("conversions", 1, 1)).unwrap_or(1),
            conversion_idle: Duration::from_secs(number("conversion-idle-minutes", 10, 1).saturating_mul(60)),
        }
    }

    /// The films converted at once: fewer than the helpers, where there are two or more, so that one is left for all else.
    pub(crate) fn films_at_once(&self) -> usize {
        self.conversions.min(self.workers.saturating_sub(1).max(1))
    }

    /// The settings of the running conf.
    pub(crate) fn current() -> MediaSettings {
        MediaSettings::read(|name| moqui_core::context::conf_env::setting(&format!("media@{name}")))
    }

    /// The most bytes of a source.
    pub(crate) fn max_input_bytes(&self) -> u64 {
        self.max_input_mb.saturating_mul(1024 * 1024)
    }
}

/// The admin's presets of the merged conf `conf_text` (`media/preset`). One that breaks a rule of the protocol (a name
/// that is not letters, digits, `-` and `_`, an option that is not an option's name, too long a filter) is logged and
/// left out; the others are kept.
pub(crate) fn admin_presets(conf_text: &str) -> Vec<AdminPreset> {
    let Ok(conf) = MNode::parse_shared("moqui-conf", conf_text) else {
        return Vec::new();
    };
    let Some(media) = conf.first_named("media") else {
        return Vec::new();
    };
    let mut presets = Vec::new();
    for node in media.children_named("preset") {
        let attribute = |name: &str| {
            node.attribute(name)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let name = attribute("name");
        let optional = |name: &str| Some(attribute(name)).filter(|value| !value.is_empty());
        let preset = AdminPreset {
            name: name.clone(),
            container: attribute("container"),
            video_codec: optional("video-codec"),
            audio_codec: optional("audio-codec"),
            options: options(&attribute("options")),
            filter: optional("filter"),
        };
        match preset.check() {
            Ok(()) if presets.len() < moqui_media::proto::MAX_PRESETS => presets.push(preset),
            Ok(()) => tracing::error!("The media preset {name} is left out: the conf has more than the most kept"),
            Err(rule) => tracing::error!("The media preset {name:?} is left out: {rule}"),
        }
    }
    presets
}

/// The most bytes each admin preset of the merged conf `conf_text` may make, by its name: those that say so
/// (`max-output-mb`, over 0).
pub(crate) fn preset_limits(conf_text: &str) -> BTreeMap<String, u64> {
    let conf = MNode::parse_shared("moqui-conf", conf_text).ok();
    let media = conf.and_then(|conf| conf.first_named("media"));
    let presets = media.map(|media| media.children_named("preset")).unwrap_or_default();
    let limit = |node: &MNode| {
        let most: u64 = node.attribute("max-output-mb")?.trim().parse().ok()?;
        let name = node.attribute("name")?.trim().to_string();
        (most > 0).then(|| (name, most.saturating_mul(1024 * 1024)))
    };
    presets.iter().filter_map(limit).collect()
}

/// An admin preset's `options`: `name=value` pairs apart by spaces (`crf=32 b:v=0 deadline=good`); a word with no `=`
/// is an option with an empty value.
fn options(text: &str) -> BTreeMap<String, String> {
    text.split_whitespace()
        .map(|pair| match pair.split_once('=') {
            Some((name, value)) => (name.to_string(), value.to_string()),
            None => (pair.to_string(), String::new()),
        })
        .collect()
}
