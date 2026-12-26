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

//! The serve mode's API keys (plans/archive/Candle-Vulkan.md §6, RH2): a file of one key per line (blank lines and lines
//! starting with `#` passed over, a byte order mark dropped), read before the sandbox holds and kept only as each
//! key's SHA-256; a file its group or others may read is said in the log. A request's
//! bearer key is hashed and compared with every key's hash in constant time, so neither the time nor an early end tells
//! how much of a key was right.

use std::path::Path;

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// The fewest characters of a key: a guess at a shorter one is too cheap.
pub const MIN_KEY_CHARS: usize = 16;

/// The keys a request may present.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Keys {
    pub(super) hashes: Vec<[u8; 32]>,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Keys({} keys)", self.hashes.len())
    }
}

fn hash(key: &str) -> [u8; 32] {
    Sha256::digest(key.as_bytes()).into()
}

impl Keys {
    /// The keys in the file at `path`.
    ///
    /// # Errors
    ///
    /// The file does not read, or [`Keys::parse`]'s.
    pub fn read(path: &Path) -> Result<Keys, String> {
        let text =
            std::fs::read_to_string(path).map_err(|error| format!("{} did not read: {error}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if std::fs::metadata(path).is_ok_and(|metadata| metadata.permissions().mode() & 0o077 != 0) {
                tracing::warn!(
                    "{} may be read by its group or by others: chmod 600 it, so only the helper's user reads the keys",
                    path.display()
                );
            }
        }
        Keys::parse(&text).map_err(|error| format!("{}: {error}", path.display()))
    }

    /// The keys of `text`, one a line, each trimmed.
    ///
    /// # Errors
    ///
    /// No key, or a key of fewer than [`MIN_KEY_CHARS`] characters or with a space or a control character in it (the
    /// line number named, never the key).
    pub fn parse(text: &str) -> Result<Keys, String> {
        // an editor's byte order mark is not part of the first key
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut hashes = Vec::new();
        for (at, line) in text.lines().enumerate() {
            let key = line.trim();
            if key.is_empty() || key.starts_with('#') {
                continue;
            }
            if key.chars().count() < MIN_KEY_CHARS {
                return Err(format!(
                    "the key on line {} is shorter than {MIN_KEY_CHARS} characters",
                    at + 1
                ));
            }
            if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(format!(
                    "the key on line {} has a space or a control character in it",
                    at + 1
                ));
            }
            hashes.push(hash(key));
        }
        if hashes.is_empty() {
            return Err("there is no key in it".to_string());
        }
        Ok(Keys { hashes })
    }

    /// The number (from 1, in the file's order) of the key `presented` is, every key compared.
    pub fn find(&self, presented: &str) -> Option<usize> {
        let presented = hash(presented);
        let mut found = None;
        for (at, key) in self.hashes.iter().enumerate() {
            if bool::from(key.ct_eq(&presented)) && found.is_none() {
                found = Some(at + 1);
            }
        }
        found
    }
}
