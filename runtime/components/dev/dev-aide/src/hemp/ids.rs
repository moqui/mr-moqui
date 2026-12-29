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

//! The ids of HEMP items (plans/archive/Dev-HEMP.md §3.2, H28): the letter of the item's kind and four random lowercase
//! letters or digits, unique in the file, made by the operation that adds the item. Never a counter: two branches that
//! each add an activity get different ids and merge.

use std::collections::HashSet;

use moqui_lib::error::Error as LibError;

/// The characters after an id's letter.
const ALPHABET: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";

/// The characters of the URL-safe base64 the system random source is read as.
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// How many ids are tried before giving up: a file would need tens of thousands of items of one kind to need more.
const TRIES: usize = 1000;

// hemp: dev-aide:process/ChangeSetCommit
/// A new id of the kind whose letter is `prefix`, none of `taken`.
///
/// # Errors
///
/// Returns an error when the system random source fails, or no free id was found.
pub(crate) fn new_id(prefix: char, taken: &HashSet<String>) -> Result<String, LibError> {
    for _ in 0..TRIES {
        let id = format!("{prefix}{}", random_chars(4)?);
        if !taken.contains(&id) {
            return Ok(id);
        }
    }
    Err(LibError::new(format!("no free {prefix} id was found")))
}

/// `count` random characters of [`ALPHABET`], each equally likely: the system random source read as base64, keeping
/// the characters that map into the first 36 of its 64.
fn random_chars(count: usize) -> Result<String, LibError> {
    let mut out = String::with_capacity(count);
    while out.len() < count {
        let random = moqui_core::user::random_string(16)?;
        for byte in random.bytes() {
            let Some(index) = BASE64.iter().position(|ch| *ch == byte) else {
                continue;
            };
            if let Some(ch) = ALPHABET.get(index) {
                out.push(char::from(*ch));
                if out.len() == count {
                    break;
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "ids_tests.rs"]
mod tests;
