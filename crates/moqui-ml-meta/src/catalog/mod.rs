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

//! The model catalog (plans/archive/Machine-Learning.md §2.3, "How catalog models arrive"; D6, D15): a component's
//! `ml/catalog.json`, listing the models the component's scripts run, each with its publisher's files at a pinned
//! revision. Reference: docs/ai/Built-In-Models.md.
//!
//! ```json
//! {
//!   "format": 1,
//!   "models": [
//!     {
//!       "id": "qwen3-embedding-0.6b",
//!       "mode": "embed",
//!       "name": "Qwen3 Embedding 0.6B",
//!       "script": "component://framework/ml/qwen3_embed.js",
//!       "settings": {"pooling": "last"},
//!       "repository": "Qwen/Qwen3-Embedding-0.6B",
//!       "revision": "97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3",
//!       "files": [
//!         {"path": "model.safetensors", "sha256": "0437e4…", "size": 1191586416}
//!       ],
//!       "licence": {"code": "Apache-2.0", "weights": "Apache-2.0"},
//!       "attribution": "Qwen3-Embedding by the Qwen team, Alibaba Cloud (Apache-2.0)",
//!       "languages": ["en", "zh"],
//!       "embedding": {"dims": 1024, "query_prefix": "Instruct: …\nQuery:", "document_prefix": ""},
//!       "working_memory_mb": 512
//!     }
//!   ]
//! }
//! ```
//!
//! - **`id`**: lower case letters, digits, `.`, `_` and `-`, at most 64; the model's directory under
//!   `ml@models-location`. Unique across the catalogs.
//! - **`mode`**: `embed`, `classify`, `stt`, `tts`, `vad` or `chat` (§2.1.3's contracts).
//! - **`script`**: the model script's location as text (`component://…`); the caller resolves it. **`settings`**: any
//!   JSON object, the `conf` its `load(weights, conf)` gets.
//! - **`files`**: each file's path relative to the model's directory (the repository's own path, as
//!   `hf download --local-dir` lays it out), its SHA-256 (lower case hex) and size in bytes. Its `url` is given, or
//!   made from `repository` and `revision` as `https://huggingface.co/<repository>/resolve/<revision>/<path>`; the
//!   revision is then a 40-hex commit, never a branch. Only safetensors, GGUF and small JSON or text files (the
//!   tokenizer's, the configs, `merges.txt`, a chat template): a pickle is refused (it is code). A weight file may say
//!   how its script loads it, for the memory need: `only` (the tensors under a name prefix) and `quantize: false`
//!   (dense, without the entry's `quantize`).
//! - **`licence`** (`code`, `weights`), **`attribution`** (the credit the licence asks for) and an optional
//!   **`notice`** (a publisher's request shown with the model) are required reading before a download.
//! - **`languages`**, **`voices`** (`id`, optional `name`, `language`, `gender`), and for an embedder **`embedding`**
//!   (`dims`, `query_prefix`, `document_prefix`).
//! - **`dtype`**: what the script runs the weights at (`f32` on a CPU when absent), for the memory estimate;
//!   **`working_memory_mb`**: the working memory a session needs beyond its weights at the default context.
//!
//! An entry that does not parse or check is logged and skipped, and the rest are kept (failure tolerance); a file that
//! is not JSON or has no `models` array is an error.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The catalog format this code reads.
pub const FORMAT: u64 = 1;

/// A model's mode: which contract its script implements (§2.1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Embed,
    Classify,
    Stt,
    Tts,
    Vad,
    Chat,
}

impl Mode {
    pub const ALL: [Mode; 6] = [Mode::Embed, Mode::Classify, Mode::Stt, Mode::Tts, Mode::Vad, Mode::Chat];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Embed => "embed",
            Mode::Classify => "classify",
            Mode::Stt => "stt",
            Mode::Tts => "tts",
            Mode::Vad => "vad",
            Mode::Chat => "chat",
        }
    }

    pub fn parse(text: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|mode| mode.name() == text)
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A file of a model, at its pinned revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFile {
    /// Relative to the model's directory, `/`-separated.
    pub path: String,
    pub url: String,
    /// Lower case hex.
    pub sha256: String,
    pub size: u64,
    /// How the script loads it, for the memory need.
    #[serde(default, flatten)]
    pub load: FileLoad,
}

/// How a model's script loads one of its weight files, for the memory need (store/need.rs): the tensors under `only`,
/// and with the entry's `quantize` unless `quantize` is false.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLoad {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<String>,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub quantize: bool,
}

impl Default for FileLoad {
    fn default() -> Self {
        FileLoad {
            only: None,
            quantize: true,
        }
    }
}

fn yes() -> bool {
    true
}

fn is_yes(value: &bool) -> bool {
    *value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Licence {
    pub code: String,
    pub weights: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Voice {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Embedding {
    pub dims: usize,
    #[serde(default)]
    pub query_prefix: String,
    #[serde(default)]
    pub document_prefix: String,
}

/// One model of a catalog, checked.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogEntry {
    pub id: String,
    pub mode: Mode,
    pub name: String,
    pub description: Option<String>,
    /// The script's location as text (`component://framework/ml/qwen3_embed.js`).
    pub script: String,
    /// The `conf` the script's `load(weights, conf)` gets: a JSON object.
    pub settings: serde_json::Value,
    pub repository: Option<String>,
    pub revision: Option<String>,
    pub files: Vec<ModelFile>,
    pub licence: Licence,
    pub attribution: String,
    pub notice: Option<String>,
    pub languages: Vec<String>,
    pub voices: Vec<Voice>,
    pub embedding: Option<Embedding>,
    /// What the weights run at, as `ec.ml` names a dtype (`f32`, `f16`, `bf16`); `None` is f32 on a CPU and the file's
    /// own on a GPU.
    pub dtype: Option<String>,
    /// Working memory a session needs beyond the weights, in bytes.
    pub working_bytes: u64,
    /// Which catalog it came from (the caller's name for it: a component's `ml/catalog.json`).
    pub source: String,
}

impl CatalogEntry {
    /// The weight files (safetensors and GGUF), which the memory estimate counts.
    pub fn weight_files(&self) -> impl Iterator<Item = &ModelFile> {
        self.files
            .iter()
            .filter(|f| matches!(extension(&f.path).as_str(), "safetensors" | "gguf"))
    }

    /// The bytes of all its files.
    pub fn download_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

/// A problem with one entry of a catalog, which was skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub source: String,
    /// The entry's position in `models`.
    pub index: usize,
    pub id: Option<String>,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.id {
            Some(id) => write!(f, "{}: model {} ('{id}'): {}", self.source, self.index, self.message),
            None => write!(f, "{}: model {}: {}", self.source, self.index, self.message),
        }
    }
}

/// A catalog file that cannot be read at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError {
    pub source: String,
    pub message: String,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.source, self.message)
    }
}

impl std::error::Error for CatalogError {}

/// The models of one or more catalog files, and the entries that were skipped.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub models: Vec<CatalogEntry>,
    pub problems: Vec<Problem>,
}

impl Catalog {
    /// Parses one catalog file's text; `source` names it in errors and in each entry. Each bad entry is logged and
    /// skipped.
    pub fn parse(text: &str, source: &str) -> Result<Catalog, CatalogError> {
        let mut catalog = Catalog::default();
        catalog.add(text, source)?;
        Ok(catalog)
    }

    /// Adds another catalog file's models; an id already present is a problem and the later entry is skipped.
    pub fn add(&mut self, text: &str, source: &str) -> Result<(), CatalogError> {
        let fail = |message: String| CatalogError {
            source: source.to_string(),
            message,
        };
        let root: serde_json::Value = serde_json::from_str(text).map_err(|e| fail(format!("not JSON: {e}")))?;
        let Some(object) = root.as_object() else {
            return Err(fail("not a JSON object".to_string()));
        };
        if let Some(format) = object.get("format") {
            match format.as_u64() {
                Some(FORMAT) => {}
                _ => return Err(fail(format!("format {format} is not one this server reads ({FORMAT})"))),
            }
        }
        let Some(models) = object.get("models").and_then(serde_json::Value::as_array) else {
            return Err(fail("no \"models\" array".to_string()));
        };
        let mut ids: BTreeSet<String> = self.models.iter().map(|m| m.id.clone()).collect();
        for (index, raw) in models.iter().enumerate() {
            let id = raw.get("id").and_then(serde_json::Value::as_str).map(str::to_string);
            let problem = |message: String| Problem {
                source: source.to_string(),
                index,
                id: id.clone(),
                message,
            };
            let entry = match parse_entry(raw, source) {
                Ok(entry) if ids.contains(&entry.id) => Err(problem(format!(
                    "the id '{}' is already in the catalog; this entry is skipped",
                    entry.id
                ))),
                Ok(entry) => Ok(entry),
                Err(message) => Err(problem(message)),
            };
            match entry {
                Ok(entry) => {
                    ids.insert(entry.id.clone());
                    self.models.push(entry);
                }
                Err(problem) => {
                    tracing::error!("model catalog entry skipped: {problem}");
                    self.problems.push(problem);
                }
            }
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&CatalogEntry> {
        self.models.iter().find(|m| m.id == id)
    }
}

/// An entry as written, before its checks.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    id: String,
    mode: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    script: String,
    #[serde(default)]
    settings: Option<serde_json::Value>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    revision: Option<String>,
    files: Vec<RawFile>,
    licence: Licence,
    attribution: String,
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    voices: Vec<Voice>,
    #[serde(default)]
    embedding: Option<Embedding>,
    #[serde(default)]
    dtype: Option<String>,
    #[serde(default)]
    working_memory_mb: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    path: String,
    #[serde(default)]
    url: Option<String>,
    sha256: String,
    size: u64,
    #[serde(default)]
    only: Option<String>,
    #[serde(default = "yes")]
    quantize: bool,
}

/// The working memory assumed when an entry gives none.
pub const DEFAULT_WORKING_MB: u64 = 256;

fn parse_entry(raw: &serde_json::Value, source: &str) -> Result<CatalogEntry, String> {
    let raw: RawEntry = serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
    check_id(&raw.id)?;
    let mode = Mode::parse(&raw.mode)
        .ok_or_else(|| format!("unknown mode '{}': embed, classify, stt, tts, vad or chat", raw.mode))?;
    if raw.script.trim().is_empty() {
        return Err("no script".to_string());
    }
    let settings = raw.settings.unwrap_or_else(|| serde_json::json!({}));
    if !settings.is_object() {
        return Err("settings is not an object".to_string());
    }
    if let Some(revision) = &raw.revision {
        if !is_hex(revision, 40) {
            return Err(format!("revision '{revision}' is not a pinned commit (40 hex digits)"));
        }
    }
    if raw.files.is_empty() {
        return Err("no files".to_string());
    }
    let mut files = Vec::with_capacity(raw.files.len());
    let mut paths = BTreeSet::new();
    for file in raw.files {
        check_relative_path(&file.path).map_err(|e| format!("file '{}': {e}", file.path))?;
        check_file_kind(&file.path, file.size).map_err(|e| format!("file '{}': {e}", file.path))?;
        if !paths.insert(file.path.clone()) {
            return Err(format!("file '{}' is listed twice", file.path));
        }
        if !is_hex(&file.sha256, 64) {
            return Err(format!("file '{}': sha256 is not 64 lower case hex digits", file.path));
        }
        if file.size == 0 {
            return Err(format!("file '{}': size is 0", file.path));
        }
        let url = match (file.url, &raw.repository, &raw.revision) {
            (Some(url), _, _) => {
                if !url.starts_with("https://") {
                    return Err(format!("file '{}': its url is not https", file.path));
                }
                url
            }
            (None, Some(repository), Some(revision)) => {
                format!("https://huggingface.co/{repository}/resolve/{revision}/{}", file.path)
            }
            (None, _, _) => {
                return Err(format!(
                    "file '{}' has no url, and the entry no repository and revision to make one",
                    file.path
                ))
            }
        };
        let weights = matches!(extension(&file.path).as_str(), "safetensors" | "gguf");
        if !weights && (file.only.is_some() || !file.quantize) {
            return Err(format!("file '{}': only and quantize are for a weight file", file.path));
        }
        files.push(ModelFile {
            path: file.path,
            url,
            sha256: file.sha256,
            size: file.size,
            load: FileLoad {
                only: file.only,
                quantize: file.quantize,
            },
        });
    }
    if raw.licence.code.trim().is_empty() || raw.licence.weights.trim().is_empty() {
        return Err("licence needs both code and weights".to_string());
    }
    if raw.attribution.trim().is_empty() {
        return Err("no attribution".to_string());
    }
    match (&raw.embedding, mode) {
        (None, Mode::Embed) => return Err("an embed model needs \"embedding\" with its dims".to_string()),
        (Some(e), Mode::Embed) if e.dims == 0 => return Err("embedding dims is 0".to_string()),
        (Some(_), m) if m != Mode::Embed => return Err(format!("\"embedding\" on a {m} model")),
        _ => {}
    }
    if let Some(dtype) = &raw.dtype {
        if !matches!(dtype.as_str(), "f32" | "f16" | "bf16") {
            return Err(format!("dtype '{dtype}': f32, f16 or bf16"));
        }
    }
    Ok(CatalogEntry {
        name: raw.name.unwrap_or_else(|| raw.id.clone()),
        id: raw.id,
        mode,
        description: raw.description,
        script: raw.script,
        settings,
        repository: raw.repository,
        revision: raw.revision,
        files,
        licence: raw.licence,
        attribution: raw.attribution,
        notice: raw.notice,
        languages: raw.languages,
        voices: raw.voices,
        embedding: raw.embedding,
        dtype: raw.dtype,
        working_bytes: raw
            .working_memory_mb
            .unwrap_or(DEFAULT_WORKING_MB)
            .saturating_mul(1024 * 1024),
        source: source.to_string(),
    })
}

/// A model id: lower case letters, digits, `.`, `_` and `-`, starting with a letter or digit, at most 64.
pub fn check_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "id '{id}': lower case letters, digits, '.', '_' and '-' only, at most 64"
        ))
    }
}

/// A relative, `/`-separated path with no empty, `.` or `..` part, no hidden part and no backslash.
pub fn check_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || path.contains(':') {
        return Err("not a plain relative path".to_string());
    }
    for part in path.split('/') {
        if part.is_empty() || part.starts_with('.') {
            return Err("not a plain relative path: a part is empty or starts with '.'".to_string());
        }
    }
    Ok(())
}

/// The largest JSON or text file a model may bring (a tokenizer.json is about 11 MB).
pub const MAX_TEXT_FILE: u64 = 64 * 1024 * 1024;

/// Only safetensors and GGUF, and small JSON and text files; a pickle is refused, as is anything else.
pub fn check_file_kind(path: &str, size: u64) -> Result<(), String> {
    let ext = extension(path);
    match ext.as_str() {
        "safetensors" | "gguf" => Ok(()),
        "json" | "txt" | "jinja" | "md" | "model" | "tiktoken" if size <= MAX_TEXT_FILE => Ok(()),
        "json" | "txt" | "jinja" | "md" | "model" | "tiktoken" => {
            Err(format!("a .{ext} file over {} MiB", MAX_TEXT_FILE >> 20))
        }
        "pth" | "pt" | "bin" | "ckpt" | "pkl" | "pickle" | "npy" | "npz" => Err(format!(
            "a .{ext} file may be a pickle, which runs code when loaded: refused"
        )),
        _ => Err(format!(
            "a .{ext} file: only safetensors, GGUF and small JSON or text files"
        )),
    }
}

/// A file's extension, lower case (`safetensors`, `gguf`, `json`), or empty.
pub fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((_, ext)) => ext.to_ascii_lowercase(),
        None => String::new(),
    }
}

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
