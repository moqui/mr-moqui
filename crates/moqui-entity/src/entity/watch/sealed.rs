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
//! The key of a row that one member of a cluster wrote, for the database of another one to be asked whether a user may see it.
//! It is all of the row's values that a member sends another, and it is sealed: with AES-256-GCM, bound to the entity's name and
//! those of its key's fields, under a key of its message alone, which each member derives from the secret they share and what the
//! message says. It is opened as the question is asked ([`super::ask`]) and not before.
//!
//! The members read one database, so it tells none of them what it could not read.

use jiff::Timestamp;
use moqui_lib::object::Value;
use moqui_vault::aead;
use moqui_vault::kdf::hkdf_sha256;
use moqui_vault::keys::Key32;
use moqui_vault::rng::{OsRng, Rng as _};
use serde_json::{json, Value as Json};

const LABEL: &[u8] = b"moqui entity watch row key v1";

/// What a message says for its key: random bytes.
pub(super) fn salt() -> [u8; 16] {
    let mut salt = [0; 16];
    OsRng.fill(&mut salt);
    salt
}

/// The key of the message that says `salt`, from the one that the members share. So no key ever seals more than the rows of one
/// message, however long the secret is in force.
pub(super) fn of_message(shared: &Key32, salt: &[u8]) -> Key32 {
    hkdf_sha256(shared.as_bytes(), salt, LABEL)
}

/// The key fields' values `values`, in the order of `names`. None when one of them is not of a kind that is sent.
pub(super) fn seal(key: &Key32, entity: &str, names: &[&str], values: &[Value]) -> Option<Vec<u8>> {
    let values: Option<Vec<Json>> = values.iter().map(written).collect();
    let text = Json::from(values?).to_string();
    let names = names.join(",");
    let parts = [LABEL, entity.as_bytes(), names.as_bytes()];
    Some(aead::seal(key, &parts, text.as_bytes(), &mut OsRng))
}

/// What [`seal`] was given; none for anything that was not made by it with the same key, entity and fields.
pub(super) fn open(key: &Key32, entity: &str, names: &[&str], sealed: &[u8]) -> Option<Vec<Value>> {
    let joined = names.join(",");
    let parts = [LABEL, entity.as_bytes(), joined.as_bytes()];
    let text = aead::open(key, &parts, sealed).ok()?;
    let values: Vec<Json> = serde_json::from_slice(&text).ok()?;
    let values: Option<Vec<Value>> = values.iter().map(read).collect();
    values.filter(|values| values.len() == names.len())
}

/// A value that is read back as it was, with its kind where the text does not say it.
fn written(value: &Value) -> Option<Json> {
    Some(match value {
        Value::String(text) => json!(text),
        Value::I64(number) => json!(number),
        Value::I32(number) => json!(["i", number]),
        Value::Decimal(number) => json!(["n", number.to_string()]),
        Value::Timestamp(stamp) => json!(["t", stamp.as_nanosecond().to_string()]),
        Value::Date(date) => json!(["d", date.to_string()]),
        _ => return None,
    })
}

fn read(value: &Json) -> Option<Value> {
    match value {
        Json::String(text) => Some(Value::String(text.clone())),
        Json::Number(number) => number.as_i64().map(Value::I64),
        Json::Array(parts) => {
            let [kind, value] = parts.as_slice() else {
                return None;
            };
            let text = || value.as_str();
            match kind.as_str()? {
                "i" => i32::try_from(value.as_i64()?).ok().map(Value::I32),
                "n" => text()?.parse().ok().map(Value::Decimal),
                "t" => Timestamp::from_nanosecond(text()?.parse().ok()?)
                    .ok()
                    .map(Value::Timestamp),
                "d" => text()?.parse().ok().map(Value::Date),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "sealed_tests.rs"]
mod tests;
