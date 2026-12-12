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

//! The serve mode's settings (plans/Candle-Vulkan.md §6, RH2): a JSON file of the `configure` the server would send
//! (the engine's settings, the script and library directories, the kernel cache and the spill directory) and the
//! models it offers, each the engine's model spec, named by its id. Read in this one place, so the standalone settings
//! of RH3 come in here too.
//!
//! ```json
//! {"configure": {"engine": {...}, "lib_roots": [], "script_roots": [], "kernel_cache": null, "spill": null},
//!  "models": [{"id": "qwen3-0.6b", "mode": "chat", "script": "/srv/ml/chat.js", "dir": "/srv/models/qwen3-0.6b", ...}]}
//! ```

use std::path::{Path, PathBuf};

use moqui_ml::catalog::Mode;
use moqui_ml_proto::message::Configure;
use moqui_ml_proto::types as w;
use serde_json::Value as Json;

/// The modes a model offered may be of, and the routes each answers.
const SERVED: [Mode; 5] = [Mode::Chat, Mode::Embed, Mode::Stt, Mode::Tts, Mode::Classify];

/// What a serve-mode helper runs with.
#[derive(Clone, Debug)]
pub struct Config {
    pub configure: Configure,
    /// The models offered, each by its id, in the file's order.
    pub models: Vec<w::ModelSpec>,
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
        .find(|key| !matches!(key.as_str(), "configure" | "models"))
    {
        return Err(format!("{field} is not a setting (configure and models are)"));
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
    Ok(Config { configure, models })
}
