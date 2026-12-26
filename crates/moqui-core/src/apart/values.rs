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

//! Rows of a sheet as a process that read them hands them over: exact, each value with its kind, in a tenth of the text
//! that JSON would take.

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

/// `rows` as bytes ([`rows`] reads them).
///
/// # Errors
///
/// A value of a kind no sheet has.
pub fn bytes(rows: &[Vec<Value>]) -> Result<Vec<u8>, LibError> {
    let mut out = Vec::new();
    size(&mut out, rows.len());
    for row in rows {
        size(&mut out, row.len());
        for value in row {
            match value {
                Value::Null => out.push(0),
                Value::Bool(flag) => out.extend([1, u8::from(*flag)]),
                Value::I64(number) => {
                    out.push(2);
                    out.extend(number.to_le_bytes());
                }
                Value::F64(number) => {
                    out.push(3);
                    out.extend(number.to_bits().to_le_bytes());
                }
                Value::String(text) => {
                    out.push(4);
                    size(&mut out, text.len());
                    out.extend(text.as_bytes());
                }
                Value::Timestamp(stamp) => {
                    out.push(5);
                    out.extend(stamp.as_nanosecond().to_le_bytes());
                }
                _ => return Err(LibError::new("A cell is of a kind that is not handed over")),
            }
        }
    }
    Ok(out)
}

fn size(out: &mut Vec<u8>, size: usize) {
    out.extend((size as u64).to_le_bytes());
}

/// The rows [`bytes`] wrote.
///
/// # Errors
///
/// The bytes are not such rows.
pub fn rows(mut from: &[u8]) -> Result<Vec<Vec<Value>>, LibError> {
    let garbled = || LibError::new("The file could not be read: its reader failed on it");
    let rows = taken(&mut from, &mut |from| {
        taken(from, &mut |from| match part::<1>(from)?[0] {
            0 => Some(Value::Null),
            1 => Some(Value::Bool(part::<1>(from)?[0] != 0)),
            2 => Some(Value::I64(i64::from_le_bytes(part(from)?))),
            3 => Some(Value::F64(f64::from_bits(u64::from_le_bytes(part(from)?)))),
            4 => {
                let length = usize::try_from(u64::from_le_bytes(part(from)?)).ok()?;
                let (text, rest) = from.split_at_checked(length)?;
                *from = rest;
                Some(Value::String(std::str::from_utf8(text).ok()?.to_string()))
            }
            5 => jiff::Timestamp::from_nanosecond(i128::from_le_bytes(part(from)?))
                .ok()
                .map(Value::Timestamp),
            _ => None,
        })
    })
    .ok_or_else(garbled)?;
    if from.is_empty() {
        Ok(rows)
    } else {
        Err(garbled())
    }
}

fn part<const N: usize>(from: &mut &[u8]) -> Option<[u8; N]> {
    let (part, rest) = from.split_first_chunk::<N>()?;
    *from = rest;
    Some(*part)
}

/// A list: its length, then each of it by `next`. No more is set aside for it than there are bytes to fill it.
fn taken<T>(from: &mut &[u8], next: &mut dyn FnMut(&mut &[u8]) -> Option<T>) -> Option<Vec<T>> {
    let count = usize::try_from(u64::from_le_bytes(part(from)?)).ok()?;
    let mut list = Vec::with_capacity(count.min(from.len()));
    for _ in 0..count {
        list.push(next(from)?);
    }
    Some(list)
}
