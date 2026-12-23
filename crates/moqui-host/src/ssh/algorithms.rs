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

//! The algorithms the SSH server and both SSH clients (the SFTP client and the cluster channel) offer: russh's safe set
//! without what the security proofs refuse (docs/security/proofs/V11-Cryptography.md, 11.3.5 and 11.6.2). The lists are
//! written out, so a change of russh's defaults does not change what is offered.

use std::borrow::Cow;

use russh::{kex, mac, Preferred};

/// Key exchanges: the post-quantum hybrid, X25519 and the fixed groups of 3072 bits and more. Not `group14` (2048 bits,
/// about 112 bits of security), nor group exchange, whose group the server chooses. The last four name the extensions,
/// strict key exchange (Terrapin) among them.
const KEX: &[kex::Name] = &[
    kex::MLKEM768X25519_SHA256,
    kex::CURVE25519,
    kex::CURVE25519_PRE_RFC_8731,
    kex::DH_G18_SHA512,
    kex::DH_G17_SHA512,
    kex::DH_G16_SHA512,
    kex::DH_G15_SHA512,
    kex::EXTENSION_SUPPORT_AS_CLIENT,
    kex::EXTENSION_SUPPORT_AS_SERVER,
    kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
    kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
];

/// MACs of the ciphertext alone (encrypt, then authenticate), for the CTR ciphers; ChaCha20-Poly1305 and AES-GCM
/// authenticate by themselves.
const MACS: &[mac::Name] = &[mac::HMAC_SHA512_ETM, mac::HMAC_SHA256_ETM];

/// What the server and the clients offer, most preferred first.
pub(super) fn preferred() -> Preferred {
    Preferred {
        kex: Cow::Borrowed(KEX),
        mac: Cow::Borrowed(MACS),
        ..Preferred::DEFAULT
    }
}

#[cfg(test)]
#[path = "algorithms_tests.rs"]
mod tests;
