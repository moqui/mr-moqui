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

//! A vault's items as the server lists them, for the clients that read the vault REST themselves (the apps and the `moqui
//! vault` command). No I/O: the caller asks.

use std::collections::BTreeMap;

use serde_json::Value;

/// The most items asked for by id at once, which keeps the request's address short.
const ASKED_AT_ONCE: usize = 50;

/// The rows of a vault's items with every body: `first` is the answer to `GET /vaults/{id}/items`, which leaves the
/// bodies past its limit out (`bodyLeftOut`), and `more` asks for the items of an `itemIds` query's ids. A row whose body
/// the server does not give stays as it is, and does not open.
///
/// # Errors
///
/// What `more` answers.
pub fn whole_items<E>(first: &mut Value, mut more: impl FnMut(&str) -> Result<Value, E>) -> Result<Vec<Value>, E> {
    fn rows_of(answer: &mut Value) -> Vec<Value> {
        answer["itemList"]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }
    let mut rows = rows_of(first);
    loop {
        let left: Vec<String> = rows
            .iter()
            .filter(|row| row["bodyLeftOut"] == true)
            .filter_map(|row| row["vaultItemId"].as_str().map(str::to_string))
            .take(ASKED_AT_ONCE)
            .collect();
        if left.is_empty() {
            return Ok(rows);
        }
        let mut given: BTreeMap<String, Value> = rows_of(&mut more(&left.join(","))?)
            .into_iter()
            .filter(|row| row["bodyLeftOut"] != true)
            .filter_map(|row| Some((row["vaultItemId"].as_str()?.to_string(), row)))
            .collect();
        let before = given.len();
        for row in &mut rows {
            if let Some(whole) = row["vaultItemId"].as_str().and_then(|id| given.remove(id)) {
                *row = whole;
            }
        }
        // nothing asked for came: those items were deleted meanwhile, or the server does not give them
        if given.len() == before {
            return Ok(rows);
        }
    }
}

#[cfg(test)]
#[path = "listed_tests.rs"]
mod tests;
