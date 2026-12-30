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

//! Cohort assignment (plan 16 §4.1). A run gets green when `SipHash-2-4(salt, projectId) mod 10000` is below the
//! weight in basis points. Staff and opt-in testers come from server state, never from a request header.

/// The bucket count. A weight of 1% is 100 buckets.
pub const BUCKETS: u32 = 10_000;

/// The serving color of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Blue,
    Green,
}

impl Color {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Green => "green",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "blue" => Some(Self::Blue),
            "green" => Some(Self::Green),
            _ => None,
        }
    }
}

/// What the server knows about the caller. A header cannot set it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tester {
    /// A staff member: forced green from step 1.
    Staff,
    /// An opt-in tester: forced green from step 2.
    OptIn,
    /// Everyone else: green by bucket only.
    None,
}

/// SipHash-2-4 with a 128-bit key (Aumasson and Bernstein, 2012).
#[must_use]
pub fn siphash24(key: &[u8; 16], data: &[u8]) -> u64 {
    let k0 = u64::from_le_bytes(key[..8].try_into().unwrap_or_default());
    let k1 = u64::from_le_bytes(key[8..].try_into().unwrap_or_default());
    let mut v = [
        k0 ^ 0x736f_6d65_7073_6575,
        k1 ^ 0x646f_7261_6e64_6f6d,
        k0 ^ 0x6c79_6765_6e65_7261,
        k1 ^ 0x7465_6462_7974_6573,
    ];
    fn round(v: &mut [u64; 4]) {
        v[0] = v[0].wrapping_add(v[1]);
        v[1] = v[1].rotate_left(13) ^ v[0];
        v[0] = v[0].rotate_left(32);
        v[2] = v[2].wrapping_add(v[3]);
        v[3] = v[3].rotate_left(16) ^ v[2];
        v[0] = v[0].wrapping_add(v[3]);
        v[3] = v[3].rotate_left(21) ^ v[0];
        v[2] = v[2].wrapping_add(v[1]);
        v[1] = v[1].rotate_left(17) ^ v[2];
        v[2] = v[2].rotate_left(32);
    }
    let compress = |m: u64, v: &mut [u64; 4]| {
        v[3] ^= m;
        round(v);
        round(v);
        v[0] ^= m;
    };
    let (chunks, remainder) = data.as_chunks::<8>();
    for chunk in chunks {
        compress(u64::from_le_bytes(*chunk), &mut v);
    }
    let mut last = [0u8; 8];
    last[..remainder.len()].copy_from_slice(remainder);
    // the length byte: the message length mod 256 in the top byte
    #[allow(clippy::cast_possible_truncation)]
    {
        last[7] = data.len() as u8;
    }
    compress(u64::from_le_bytes(last), &mut v);
    v[2] ^= 0xff;
    for _ in 0..4 {
        round(&mut v);
    }
    v[0] ^ v[1] ^ v[2] ^ v[3]
}

/// The bucket of a project under a rollout salt, `0..BUCKETS`. The key is the UTF-8 bytes of the project ID.
#[must_use]
pub fn bucket(salt: &[u8; 16], project_id: &str) -> u32 {
    // the remainder is below 10 000, so it fits
    #[allow(clippy::cast_possible_truncation)]
    let out = (siphash24(salt, project_id.as_bytes()) % u64::from(BUCKETS)) as u32;
    out
}

/// The color for a new admission. `forced` is the most junior tester class that the current step forces green.
/// Weight is in basis points, `0..=BUCKETS`.
#[must_use]
pub fn assign(salt: &[u8; 16], project_id: &str, tester: Tester, forced: Option<Tester>, weight_bp: u32) -> Color {
    if forced.is_some_and(|floor| tester != Tester::None && tester <= floor) {
        return Color::Green;
    }
    if bucket(salt, project_id) < weight_bp.min(BUCKETS) {
        Color::Green
    } else {
        Color::Blue
    }
}

/// Parse a 32-character hex salt.
#[must_use]
pub fn salt_of(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// The hex text of a salt.
#[must_use]
pub fn salt_hex(salt: &[u8; 16]) -> String {
    use std::fmt::Write as _;
    salt.iter().fold(String::with_capacity(32), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}
