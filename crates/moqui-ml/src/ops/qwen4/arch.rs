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

//! Which of the two models a GGUF's body is, and what its header says in each one's words.

use candle_core::quantized::gguf_file::Content;

/// The architectures [`super::Qwen4`] runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    /// `qwen4exp`: hyper-connections, the engram, QSA and the block that drafts.
    Qwen4,
    /// `qwen35moe`: none of them. A drafting block its file may have is not loaded.
    Qwen35Moe,
}

impl Arch {
    /// The architecture `content` names.
    ///
    /// # Errors
    ///
    /// It names none, or another.
    pub fn of(content: &Content) -> Result<Self, String> {
        let name = content.metadata.get("general.architecture");
        match name.and_then(|v| v.to_string().ok()).map(String::as_str) {
            Some("qwen4exp") => Ok(Arch::Qwen4),
            Some("qwen35moe") => Ok(Arch::Qwen35Moe),
            Some(other) => Err(format!("its architecture is '{other}', not 'qwen4exp' or 'qwen35moe'")),
            None => Err("it names no architecture".to_string()),
        }
    }

    /// Its metadata key for `key`.
    pub fn key(self, key: &str) -> String {
        match self {
            Arch::Qwen4 => format!("qwen4exp.{key}"),
            Arch::Qwen35Moe => format!("qwen35moe.{key}"),
        }
    }

    /// Whether each of its first `layers` layers is recurrent: the header's list, else all but every `interval`th.
    pub fn recurrent(self, content: &Content, layers: usize, interval: usize) -> Vec<bool> {
        let listed: Option<Vec<bool>> = content
            .metadata
            .get(&self.key("attention.recurrent_layers"))
            .and_then(|v| v.to_vec().ok())
            .and_then(|v| v.iter().map(|b| b.to_bool().ok()).collect());
        match listed {
            Some(mut listed) => {
                listed.resize(layers, false);
                listed
            }
            None => (0..layers).map(|l| !(l + 1).is_multiple_of(interval.max(1))).collect(),
        }
    }
}
