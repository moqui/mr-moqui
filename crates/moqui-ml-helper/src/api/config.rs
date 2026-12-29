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

//! The serve mode's settings (plans/archive/Candle-Vulkan.md §6, RH2, RH3), read in this one place, in either of two forms:
//!
//! - **Standalone** (RH3, [`crate::standalone`]): a TOML file (`--config helper.toml`) and flags (`--models`,
//!   `--model`, ...) naming catalog models with their own settings, which this builds into the `configure` and model
//!   specs the server would, with the framework's scripts and catalog from the binary.
//! - **Raw** (RH2): a JSON file (`--config <file>.json`) of the `configure` the server would send (the engine's
//!   settings, the script and library directories, the kernel cache and the spill directory) and the models it offers,
//!   each the engine's model spec, named by its id:
//!
//! ```json
//! {"configure": {"engine": {...}, "lib_roots": [], "script_roots": [], "kernel_cache": null, "spill": null},
//!  "models": [{"id": "qwen3-0.6b", "mode": "chat", "script": "/srv/ml/chat.js", "dir": "/srv/models/qwen3-0.6b", ...}],
//!  "reasoning": {"qwen3-0.6b": {"none": {"enable_thinking": false}, "high": {"enable_thinking": true}}}}
//! ```
//!
//! `reasoning` (optional) gives a chat model's options for each reasoning level a request's effort names, as a catalog
//! entry's `agent.reasoning` does for a standalone helper.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use moqui_ml::catalog::Mode;
use moqui_ml_proto::message::Configure;
use moqui_ml_proto::types as w;
use serde_json::{Map, Value as Json};

/// The modes a model offered may be of, and the routes each answers.
pub(crate) const SERVED: [Mode; 6] = [
    Mode::Chat,
    Mode::Embed,
    Mode::Stt,
    Mode::Tts,
    Mode::Classify,
    Mode::Image,
];

/// What a serve-mode helper runs with.
#[derive(Clone, Debug)]
pub struct Config {
    pub configure: Configure,
    /// The models offered, each by its id, in the file's order.
    pub models: Vec<w::ModelSpec>,
    /// A chat model's options for each reasoning level (`none`, `low`, `medium`, `high`, `max`), by its id: its catalog
    /// entry's `agent.reasoning` (Qwen4's `reasoning_effort` at each), given to its script at the effort a request asks
    /// for (moqui-ml-api's `Ask::reason`).
    pub reasoning: BTreeMap<String, Map<String, Json>>,
}

impl Config {
    /// The files and directories the offered models are read from (each one's script, directory and libraries), which
    /// the sandbox lets the helper read beside the configure's own.
    pub fn model_paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        for spec in &self.models {
            paths.push(spec.script.clone());
            paths.push(spec.dir.clone());
            paths.extend(spec.lib_roots.iter().cloned());
        }
        paths
    }
}

/// The settings of the command line's `flags`, and the standalone settings when they are that form (what `serve`'s
/// listener, keys and certificate default to).
pub struct Loaded {
    pub config: Config,
    pub standalone: Option<crate::standalone::Settings>,
}

/// The settings of `flags`: the raw form when `--config` names a `.json` file (no other setting flag then), else the
/// standalone settings of the TOML file it names, or of the flags alone.
///
/// # Errors
///
/// The settings do not read, or offer no model.
pub fn load(flags: &crate::standalone::Flags) -> Result<Loaded, String> {
    let raw = flags
        .config
        .as_deref()
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")));
    if let Some(path) = raw {
        if flags.any_but_config() {
            return Err(format!(
                "{} is the raw settings (a configure and model specs): --models, --model and the other setting flags \
                 are the standalone settings' (a .toml file)",
                path.display()
            ));
        }
        return Ok(Loaded {
            config: read(path)?,
            standalone: None,
        });
    }
    let settings = crate::standalone::settings::read(flags)?;
    let standalone = crate::standalone::Standalone::open(settings)?;
    Ok(Loaded {
        config: standalone.config()?,
        standalone: Some(standalone.settings),
    })
}

/// The settings in the file at `path`.
///
/// # Errors
///
/// The file does not read, or [`parse`]'s.
pub fn read(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{} did not read: {error}", path.display()))?;
    parse(&text).map_err(|error| format!("{}: {error}", path.display()))
}

/// The settings of `text`: its `configure` and its `models`. A model of a mode the serve mode does not answer (voice
/// activity) is left out, said in the log.
///
/// # Errors
///
/// Text that is not such JSON, no model offered, or a model id offered twice.
pub fn parse(text: &str) -> Result<Config, String> {
    let json: Json = serde_json::from_str(text).map_err(|error| format!("not JSON: {error}"))?;
    let Json::Object(mut fields) = json else {
        return Err("the settings are a JSON object of configure and models".to_string());
    };
    if let Some(field) = fields
        .keys()
        .find(|key| !matches!(key.as_str(), "configure" | "models" | "reasoning"))
    {
        return Err(format!(
            "{field} is not a setting (configure, models and reasoning are)"
        ));
    }
    let configure: Configure = serde_json::from_value(fields.remove("configure").unwrap_or(Json::Null))
        .map_err(|error| format!("configure: {error}"))?;
    let offered: Vec<w::ModelSpec> = serde_json::from_value(fields.remove("models").unwrap_or(Json::Null))
        .map_err(|error| format!("models: {error}"))?;
    let mut models: Vec<w::ModelSpec> = Vec::new();
    for spec in offered {
        if !SERVED.contains(&spec.mode) {
            tracing::warn!(model = %spec.id, mode = %spec.mode.name(), "a model of a mode the serve mode does not answer is not offered");
            continue;
        }
        if models.iter().any(|other| other.id == spec.id) {
            return Err(format!("model {} is offered twice", spec.id));
        }
        models.push(spec);
    }
    if models.is_empty() {
        return Err("models offers no model".to_string());
    }
    let reasoning: BTreeMap<String, Map<String, Json>> =
        serde_json::from_value(fields.remove("reasoning").unwrap_or_else(|| Json::Object(Map::new())))
            .map_err(|error| format!("reasoning: {error}"))?;
    for (id, levels) in &reasoning {
        if !models.iter().any(|model| model.id == *id && model.mode == Mode::Chat) {
            return Err(format!("reasoning: {id} is not a chat model offered"));
        }
        for (level, options) in levels {
            if !moqui_ml_meta::catalog::REASONING_LEVELS.contains(&level.as_str()) || !options.is_object() {
                return Err(format!(
                    "reasoning: {id}'s {level} is not one of {} with an object of options",
                    moqui_ml_meta::catalog::REASONING_LEVELS.join(", ")
                ));
            }
        }
    }
    Ok(Config {
        configure,
        models,
        reasoning,
    })
}
