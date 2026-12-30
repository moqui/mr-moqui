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

//! The content check on what crosses the broker (plan 32 §3, §5): a held value in a result or an outbound argument,
//! as is, in hex, in base64 or in base64url, and a value with a known token shape. A hit withholds the whole result.
//! This is the first check only; plan 32 §5 adds the full scan (split and oversized inputs, D78 paths).

use serde_json::Value;

/// Held values shorter than this are not matched: they would match ordinary text.
const MIN_LEN: usize = 8;

/// Token prefixes that mark a credential even when the broker does not hold it.
const SHAPES: [&str; 8] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "xoxb-",
    "ATATT3x",
];

/// Does `text` hold one of the `held` values, or a value with a known token shape.
#[must_use]
pub fn holds(text: &str, held: &[String]) -> bool {
    if shaped(text) {
        return true;
    }
    held.iter().filter(|v| v.len() >= MIN_LEN).any(|v| {
        let bytes = v.as_bytes();
        text.contains(v.as_str())
            || contains_ci(text, &moqui_lib::codec::hex_encode(bytes))
            || text.contains(base64(bytes, false).trim_end_matches('='))
            || text.contains(base64(bytes, true).trim_end_matches('='))
    })
}

/// Does any string or key in `value` hold a held value or a token shape.
#[must_use]
pub fn holds_in(value: &Value, held: &[String]) -> bool {
    match value {
        Value::String(s) => holds(s, held),
        Value::Array(items) => items.iter().any(|v| holds_in(v, held)),
        Value::Object(map) => map.iter().any(|(k, v)| holds(k, held) || holds_in(v, held)),
        Value::Number(n) => holds(&n.to_string(), held),
        _ => false,
    }
}

fn shaped(text: &str) -> bool {
    if SHAPES.iter().any(|p| text.contains(p)) {
        return true;
    }
    // AWS access key ids: AKIA or ASIA and 16 more upper-case letters or digits
    let b = text.as_bytes();
    b.windows(20).any(|w| {
        (w.starts_with(b"AKIA") || w.starts_with(b"ASIA"))
            && w[4..].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    })
}

fn contains_ci(text: &str, needle: &str) -> bool {
    text.to_ascii_lowercase().contains(&needle.to_ascii_lowercase())
}

fn base64(bytes: &[u8], url: bool) -> String {
    let table: &[u8; 64] = if url {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    } else {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    };
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0_u32, |acc, (i, &b)| acc | (u32::from(b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(table[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_alphabet() {
        assert_eq!(base64(b"fixture", false), "Zml4dHVyZQ==");
        assert_eq!(base64(b"\xfb\xff", true), "-_8=");
    }

    #[test]
    fn a_held_value_is_found_as_is_and_encoded() {
        let held = vec!["fixture-secret-0001".to_string()];
        assert!(holds("x fixture-secret-0001 y", &held));
        assert!(holds(
            &moqui_lib::codec::hex_encode(b"fixture-secret-0001").to_uppercase(),
            &held
        ));
        assert!(holds(&format!("a{}b", base64(b"fixture-secret-0001", false)), &held));
        assert!(!holds("fixture-secret-0002", &held));
        assert!(holds("token ghp_abc", &[]));
        assert!(holds("id ASIAABCDEFGHIJKLMNOP.", &[]));
        assert!(!holds("ASIA is a continent", &[]));
    }
}
