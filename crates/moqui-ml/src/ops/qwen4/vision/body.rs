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

//! The model a vision tower goes with, by what its GGUF says of itself. Towers of several models have the same file name
//! and shape, so a tower is checked against the body it is loaded beside ([`super::Tower::check_body`]).

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use candle_core::quantized::gguf_file::{Content, Value};

use crate::error::{Error, Result};

/// A model's body as a tower is checked against it.
#[derive(Debug, Clone)]
pub struct Body {
    pub path: PathBuf,
    /// What the file calls the model: `general.name`, `general.basename` and what it was made from.
    pub names: Vec<String>,
    /// The width of its embeddings.
    pub width: usize,
}

impl Body {
    /// The body at `path`, from its metadata, for a loader that has read it.
    pub fn of(path: &Path, metadata: &HashMap<String, Value>) -> Result<Body> {
        let text = |key: &str| metadata.get(key).and_then(|v| v.to_string().ok().cloned());
        let names = ["general.name", "general.basename", "general.base_model.0.name"];
        let width = text("general.architecture")
            .and_then(|kind| metadata.get(&format!("{kind}.embedding_length"))?.to_u32().ok())
            .ok_or_else(|| Error::format(path, "no embedding_length: it is not a model's body"))?;
        Ok(Body {
            path: path.to_path_buf(),
            names: names.into_iter().filter_map(text).collect(),
            width: width as usize,
        })
    }

    /// The body at `path`, its metadata read.
    pub fn read(path: &Path) -> Result<Body> {
        let mut file = File::open(path).map_err(|e| Error::io(path, e))?;
        let content = Content::read(&mut file).map_err(|e| Error::format(path, e))?;
        Body::of(path, &content.metadata)
    }
}

/// Whether two files' names are of one model: the same but for case and punctuation, and for what one adds after it (a
/// quantizer's `Qwen4 35B A3B GSQ-RCO` is `Qwen4-35B-A3B`).
pub(super) fn same_model(a: &str, b: &str) -> bool {
    let plain = |name: &str| -> String {
        let letters = name.chars().filter(|c| c.is_ascii_alphanumeric());
        letters.map(|c| c.to_ascii_lowercase()).collect()
    };
    let (a, b) = (plain(a), plain(b));
    !a.is_empty() && !b.is_empty() && (a.starts_with(&b) || b.starts_with(&a))
}
