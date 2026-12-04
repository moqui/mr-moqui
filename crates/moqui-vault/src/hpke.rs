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

//! Public-key wraps (plans/archive/Vault-Instances.md §3.2): HPKE (RFC 9180) base mode with the hybrid post-quantum
//! KEM MLKEM768-X25519 (X-Wing; draft-ietf-hpke-pq, KEM id 0x647a), HKDF-SHA256 and AES-256-GCM, single shot. A wrap
//! is stored for years, so one recorded today is read later only by breaking both ML-KEM-768 and X25519. The `info`
//! carries the [`Names`] of what is wrapped. Base mode names no sender, so every wrap the vaults store is also signed
//! ([`crate::sign`]).
//!
//! The wrapped form is `enc (1120) ‖ ciphertext ‖ tag (16)`; a public key is 1216 bytes (the ML-KEM-768 encapsulation
//! key, then the X25519 point) and a private key the 32-byte seed both halves are expanded from. Keys and wraps of
//! the X25519-only suite this replaced (a 32-byte public key, a 32-byte `enc`) are refused with an error that says
//! so: there is no migration, the keys are made again.

use std::convert::Infallible;
use std::fmt;

use hpke::aead::AesGcm256;
use hpke::kdf::HkdfSha256;
use hpke::kem::XWing;
use hpke::{Deserializable as _, Kem as _, OpModeR, OpModeS, Serializable as _};
use zeroize::{Zeroize as _, Zeroizing};

use crate::keys::Key32;
use crate::names::Names;
use crate::rng::Rng;
use crate::text::hex;
use crate::Error;

type Kem = XWing;
pub const PUBLIC_LEN: usize = 1216;
pub const ENC_LEN: usize = 1120;
/// The public key and `enc` length of the X25519-only suite before the hybrid one, named in the refusal of old data.
const X25519_LEN: usize = 32;
/// What an old wrap is at least: its 32-byte `enc` and the AEAD tag.
const X25519_WRAP_MIN: usize = X25519_LEN + 16;

/// A hybrid (MLKEM768-X25519) public key, to wrap to.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicKey([u8; PUBLIC_LEN]);

impl PublicKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() == X25519_LEN {
            return Err(Error::Format(
                "a public key from before the hybrid key exchange (X25519 only): make the key again",
            ));
        }
        let array: [u8; PUBLIC_LEN] = bytes
            .try_into()
            .map_err(|_| Error::Format("a hybrid public key is 1216 bytes"))?;
        Ok(PublicKey(array))
    }

    pub fn as_bytes(&self) -> &[u8; PUBLIC_LEN] {
        &self.0
    }

    fn kem(&self) -> Result<<Kem as hpke::Kem>::PublicKey, Error> {
        <Kem as hpke::Kem>::PublicKey::from_bytes(&self.0).map_err(|_| Error::Format("hybrid public key"))
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", hex(&self.0))
    }
}

/// A hybrid private key, to open wraps with: the 32-byte seed its ML-KEM-768 and X25519 halves are expanded from.
/// Cleared on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretKey(Key32);

impl SecretKey {
    /// A new key pair's private half, made as RFC 9180's GenerateKeyPair does: DeriveKeyPair over 32 random bytes.
    pub fn random(rng: &mut dyn Rng) -> Self {
        let ikm = Key32::random(rng);
        let (secret, _) = Kem::derive_keypair(ikm.as_bytes());
        Self::from_kem(&secret)
    }

    /// RFC 9180's DeriveKeyPair: the private key from input keying material (the test vectors' `ikmR`).
    pub fn derive(ikm: &[u8]) -> Self {
        let (secret, _) = Kem::derive_keypair(ikm);
        Self::from_kem(&secret)
    }

    pub fn from_key(key: Key32) -> Self {
        SecretKey(key)
    }

    pub fn as_key(&self) -> &Key32 {
        &self.0
    }

    pub fn public(&self) -> Result<PublicKey, Error> {
        let public = Kem::sk_to_pk(&self.kem()?);
        PublicKey::from_bytes(&public.to_bytes())
    }

    fn from_kem(secret: &<Kem as hpke::Kem>::PrivateKey) -> Self {
        let mut bytes = secret.to_bytes();
        let key = Key32::from_slice(&bytes).expect("a hybrid private key is its 32-byte seed");
        bytes.zeroize();
        SecretKey(key)
    }

    fn kem(&self) -> Result<<Kem as hpke::Kem>::PrivateKey, Error> {
        <Kem as hpke::Kem>::PrivateKey::from_bytes(self.0.as_bytes()).map_err(|_| Error::Format("hybrid private key"))
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(redacted)")
    }
}

/// The crate's [`Rng`] as the `rand_core` generator the hpke crate takes.
struct HpkeRng<'a>(&'a mut dyn Rng);

impl hpke::rand_core::TryRng for HpkeRng<'_> {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let mut bytes = [0u8; 4];
        self.0.fill(&mut bytes);
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let mut bytes = [0u8; 8];
        self.0.fill(&mut bytes);
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Infallible> {
        self.0.fill(dst);
        Ok(())
    }
}

impl hpke::rand_core::TryCryptoRng for HpkeRng<'_> {}

/// HPKE base-mode seal to `to` with this `info` and `aad`: `enc ‖ ciphertext`.
pub fn seal_raw(
    to: &PublicKey,
    info: &[u8],
    aad: &[u8],
    plaintext: &[u8],
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, Error> {
    let (enc, ciphertext) = hpke::single_shot_seal_with_rng::<AesGcm256, HkdfSha256, Kem>(
        &OpModeS::Base,
        &to.kem()?,
        info,
        plaintext,
        aad,
        &mut HpkeRng(rng),
    )
    // Bytes that are not an ML-KEM-768 encapsulation key (a coefficient out of range) are refused.
    .map_err(|_| Error::Refused("cannot wrap to this public key"))?;
    let mut out = Vec::with_capacity(ENC_LEN + ciphertext.len());
    out.extend_from_slice(&enc.to_bytes());
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Opens what [`seal_raw`] made.
pub fn open_raw(secret: &SecretKey, info: &[u8], aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let Some((enc, ciphertext)) = sealed.split_at_checked(ENC_LEN) else {
        // every wrap of the suite before was shorter than one encapsulated key of this one
        return Err(Error::Format(if sealed.len() >= X25519_WRAP_MIN {
            "a wrap from before the hybrid key exchange (X25519 only), or one cut short: make it again"
        } else {
            "wrap shorter than its encapsulated key"
        }));
    };
    let enc = <Kem as hpke::Kem>::EncappedKey::from_bytes(enc).map_err(|_| Error::Format("encapsulated key"))?;
    hpke::single_shot_open::<AesGcm256, HkdfSha256, Kem>(&OpModeR::Base, &secret.kem()?, &enc, info, ciphertext, aad)
        .map(Zeroizing::new)
        .map_err(|_| Error::Open)
}

/// Wraps `plaintext` to `to`, with `names` and `extra` as the HPKE `info`.
pub fn wrap(
    to: &PublicKey,
    names: &Names,
    extra: &[&[u8]],
    plaintext: &[u8],
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, Error> {
    seal_raw(to, &names.encode(extra), &[], plaintext, rng)
}

/// Opens what [`wrap`] made, with the same names.
pub fn unwrap(secret: &SecretKey, names: &Names, extra: &[&[u8]], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    open_raw(secret, &names.encode(extra), &[], sealed)
}

/// [`unwrap`] of a 32-byte key.
pub(crate) fn unwrap_key(secret: &SecretKey, names: &Names, extra: &[&[u8]], sealed: &[u8]) -> Result<Key32, Error> {
    let opened = unwrap(secret, names, extra, sealed)?;
    Key32::from_slice(&opened)
}

#[cfg(test)]
#[path = "hpke_tests.rs"]
mod tests;
