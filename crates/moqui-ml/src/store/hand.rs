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

//! A model added by hand (plans/archive/Machine-Learning.md §2.3, D13): a directory or a file under
//! `ml@models-location` or one of `ml@model-roots`, and the script that runs it, either a component's model script or a
//! `.js` file in the model's own directory. A script from the directory is shown with its SHA-256 and confirmed once by
//! an admin; the model is pinned to that hash, and a changed file does not run until confirmed again. The confirmation
//! and the row that keeps it are the facade's; this module gives what they need.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{io_error, sha256_file, Store, StoreError};
use crate::catalog::extension;

/// What a directory or file given for a model holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HandModel {
    /// The path given, resolved.
    pub path: PathBuf,
    /// The model's directory: the path itself, or a file's directory. Its weight files must stay inside it.
    pub dir: PathBuf,
    /// The safetensors, GGUF and safetensors index files: the file given, or those directly in the directory.
    pub weights: Vec<PathBuf>,
    /// The `.js` files directly in the directory, each with its SHA-256, for the admin to confirm.
    pub scripts: Vec<HandScript>,
    /// Files the engine will never load (pickles), listed so the page can say why they are ignored.
    pub refused: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HandScript {
    pub path: PathBuf,
    pub sha256: String,
}

impl Store {
    /// Inspects a directory or a weight file an admin gives for a model: held to the allowed roots, with the weights
    /// and scripts found beside it.
    pub fn inspect_hand_model(&self, path: &Path) -> Result<HandModel, StoreError> {
        let real = self.allowed(path)?;
        let meta = fs::metadata(&real).map_err(io_error(&real))?;
        let dir = if meta.is_dir() {
            real.clone()
        } else {
            real.parent()
                .map(Path::to_path_buf)
                .ok_or_else(|| StoreError::NoModel {
                    path: real.clone(),
                    message: "a file with no directory".to_string(),
                })?
        };
        let mut weights = Vec::new();
        let mut scripts = Vec::new();
        let mut refused = Vec::new();
        let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
            .map_err(io_error(&dir))?
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.path())
            .collect();
        entries.sort();
        for file in entries {
            let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
            if name.starts_with('.') {
                continue;
            }
            let ext = extension(&name);
            match ext.as_str() {
                "safetensors" | "gguf" => weights.push(file),
                "json" if name.ends_with(".safetensors.index.json") => weights.push(file),
                "js" => {
                    let sha256 = sha256_file(&file)?;
                    scripts.push(HandScript { path: file, sha256 });
                }
                "pth" | "pt" | "bin" | "ckpt" | "pkl" | "pickle" => refused.push(file),
                _ => {}
            }
        }
        // A sharded checkpoint is loaded by its index, which names its shards.
        if weights.iter().any(|w| w.to_string_lossy().ends_with(".json")) {
            weights.retain(|w| w.to_string_lossy().ends_with(".json"));
        }
        if !meta.is_dir() {
            let ext = extension(&real.to_string_lossy());
            if !matches!(ext.as_str(), "safetensors" | "gguf") {
                return Err(StoreError::Refused {
                    path: real.display().to_string(),
                    reason: "a model file is a .safetensors or .gguf file".to_string(),
                });
            }
            weights = vec![real.clone()];
        }
        if weights.is_empty() {
            return Err(StoreError::NoModel {
                path: real,
                message: "no safetensors or GGUF file here".to_string(),
            });
        }
        Ok(HandModel {
            path: real,
            dir,
            weights,
            scripts,
            refused,
        })
    }

    /// The SHA-256 of a model script in a model's own directory, shown for the admin to confirm.
    pub fn hash_script(&self, path: &Path) -> Result<String, StoreError> {
        let real = self.allowed(path)?;
        if extension(&real.to_string_lossy()) != "js" {
            return Err(StoreError::Refused {
                path: real.display().to_string(),
                reason: "a model script is a .js file".to_string(),
            });
        }
        sha256_file(&real)
    }

    /// Whether the script at `path` is still the one confirmed with `expected` (its SHA-256): a changed file is
    /// refused until it is confirmed again.
    pub fn check_confirmed(&self, path: &Path, expected: &str) -> Result<(), StoreError> {
        let actual = self.hash_script(path)?;
        if actual.eq_ignore_ascii_case(expected) {
            Ok(())
        } else {
            Err(StoreError::Unconfirmed {
                path: path.to_path_buf(),
                expected: expected.to_string(),
                actual,
            })
        }
    }
}
