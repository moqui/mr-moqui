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

//! Password hashing. New passwords are argon2id PHC strings. Legacy checks use Shiro SimpleHash.

use moqui_lib::codec::{constant_time_eq, hex_encode};

use argon2::{
    password_hash::{phc::PasswordHash, PasswordHasher, PasswordVerifier},
    Algorithm, Argon2, Params, Version,
};
use base64::Engine;
use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::context::Error;

use super::policy;

const ARGON2: &str = "argon2";

/// Hash `plain` with argon2id (v1.3) at the conf's cost ([`policy::argon2_cost`]). The salt comes from `getrandom`
/// inside the argon2 crate.
pub fn hash_password(plain: &str) -> Result<String, Error> {
    let hashed = conf_argon2()?
        .hash_password(plain.as_bytes())
        .map_err(|err| Error::new(format!("argon2 hash failed: {err}")))?;
    Ok(hashed.to_string())
}

/// Argon2id at the conf's cost ([`policy::argon2_cost`]).
fn conf_argon2() -> Result<Argon2<'static>, Error> {
    let cost = policy::argon2_cost();
    let params = Params::new(cost.memory_kib, cost.passes, 1, None)
        .map_err(|err| Error::new(format!("argon2 refused the password cost of the conf: {err}")))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

/// The argon2id hashes of a batch of codes, as [`hash_password`] makes them but with one random salt for the batch, so
/// a guess is checked against all of them for the cost of one hash ([`batch_match`]).
pub(crate) fn hash_batch(codes: &[String]) -> Result<Vec<String>, Error> {
    let argon2 = conf_argon2()?;
    let mut salt = [0_u8; 16];
    getrandom::fill(&mut salt).map_err(|err| Error::new(format!("random source failed: {err}")))?;
    codes
        .iter()
        .map(|code| {
            argon2
                .hash_password_with_salt(code.as_bytes(), &salt)
                .map(|hashed| hashed.to_string())
                .map_err(|err| Error::new(format!("argon2 hash failed: {err}")))
        })
        .collect()
}

/// The index in `stored` of the argon2 hash `plain` matches ([`hash_batch`]), with one hash made for each salt and
/// cost among them. A stored text that is not an argon2id hash matches nothing.
pub(crate) fn batch_match(plain: &str, stored: &[String]) -> Option<usize> {
    let mut made: Vec<(&str, Option<String>)> = Vec::new();
    let mut found = None;
    for (index, hash) in stored.iter().enumerate() {
        // `$argon2id$v=19$m=..,t=..,p=..$salt` is the batch; the rest is this code's hash
        let Some((batch, _)) = hash.rsplit_once('$').filter(|_| hash.starts_with("$argon2id$")) else {
            continue;
        };
        if !made.iter().any(|(of, _)| *of == batch) {
            made.push((batch, hash_like(plain, hash)));
        }
        let mine = made.iter().find(|(of, _)| *of == batch).and_then(|(_, mine)| mine.as_ref());
        if mine.is_some_and(|mine| constant_time_eq(mine.as_bytes(), hash.as_bytes())) {
            found = Some(index);
        }
    }
    found
}

/// `plain` hashed with the salt and the cost of the argon2id hash `like`; `None` when that cannot be read.
fn hash_like(plain: &str, like: &str) -> Option<String> {
    let parsed = PasswordHash::new(like).ok()?;
    let params = Params::try_from(&parsed).ok()?;
    let salt = parsed.salt.as_ref()?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_with_salt(plain.as_bytes(), salt.as_ref())
        .ok()
        .map(|hashed| hashed.to_string())
}

/// Whether `stored`, an argon2 PHC string, was made under the conf's cost ([`policy::argon2_cost`]) or is not
/// argon2id, so the next sign-in that proves the password writes it again. A string this cannot read is left alone:
/// it does not verify either.
pub(crate) fn under_cost(stored: &str) -> bool {
    let mut fields = stored.split('$').skip(1);
    let (Some(variant), Some(_version), Some(params)) = (fields.next(), fields.next(), fields.next()) else {
        return false;
    };
    let number = |name: &str| {
        let value = params
            .split(',')
            .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))?;
        let value: u32 = value.parse().ok()?;
        Some(value)
    };
    let (Some(memory_kib), Some(passes)) = (number("m"), number("t")) else {
        return false;
    };
    let cost = policy::argon2_cost();
    variant != "argon2id" || memory_kib < cost.memory_kib || passes < cost.passes
}

/// Shiro `SimpleHash`: one iteration, salt bytes then password bytes. Hex is lowercase.
///
/// `SHA` is SHA-1, matching Java `MessageDigest`. An empty `hash_type` uses the conf default.
/// Base64 is the standard alphabet when `base64_encode` is set.
pub fn simple_hash(password: &str, salt: &str, hash_type: &str, base64_encode: bool) -> Result<String, Error> {
    let digest = digest_bytes(hash_type, salt.as_bytes(), password.as_bytes())?;
    if base64_encode {
        Ok(base64::engine::general_purpose::STANDARD.encode(digest))
    } else {
        Ok(hex_encode(&digest))
    }
}

/// The SCRAM-SHA-256 verifiers of a password (RFC 5802, RFC 7677): `StoredKey` and `ServerKey` with `salt` and
/// `iterations`. The XMPP server (moqui-xmpp `scram.rs`) checks a client's proof against them; the password is not kept.
pub fn scram_sha256_verifier(password: &str, salt: &[u8], iterations: u32) -> (Vec<u8>, Vec<u8>) {
    use hmac::{KeyInit, Mac};
    let salted = pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(password.as_bytes(), salt, iterations);
    let keyed = |label: &[u8]| {
        let mut mac = hmac::Hmac::<Sha256>::new_from_slice(&salted).expect("HMAC takes a key of any length");
        mac.update(label);
        mac.finalize().into_bytes().to_vec()
    };
    (Sha256::digest(keyed(b"Client Key")).to_vec(), keyed(b"Server Key"))
}

/// Login-key hash. Uses `login-key/@encrypt-hash-type`, an empty salt, and hex. Never argon2.
pub fn hash_login_key(login_key: &str) -> Result<String, Error> {
    simple_hash(login_key, "", &policy::login_key_hash_type(), false)
}

pub(crate) fn is_argon2(hash_type: &str, stored: &str) -> bool {
    hash_type.eq_ignore_ascii_case(ARGON2) || stored.starts_with("$argon2")
}

/// True when `plain` matches `stored`. Argon2 is verified with the argon2 crate, not SimpleHash.
pub(crate) fn passwords_match(
    plain: &str,
    stored: &str,
    hash_type: &str,
    salt: &str,
    base64_encode: bool,
) -> Result<bool, Error> {
    if stored.is_empty() {
        return Ok(false);
    }
    if is_argon2(hash_type, stored) {
        return verify_argon2(plain, stored);
    }
    let hashed = simple_hash(plain, salt, hash_type, base64_encode)?;
    Ok(constant_time_eq(hashed.as_bytes(), stored.as_bytes()))
}

/// Run a verification that always fails, so an unknown or locked account takes as long as a wrong password.
pub(crate) fn burn_verify(plain: &str) {
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let stored = DUMMY.get_or_init(|| hash_password("burn-verify-placeholder").unwrap_or_default());
    let _ = passwords_match(plain, stored, ARGON2, "", false);
}

/// The work a check of `plain` against `stored` has less than one at the conf's cost, so each check takes as long,
/// whenever the stored hash was made: all of it for a legacy hash or no hash, the difference for an argon2 one made at
/// a lower cost ([`under_cost`]), and none for one at the conf's.
pub(crate) fn burn_rest(plain: &str, stored: &str, hash_type: &str) {
    let made_at = PasswordHash::new(stored)
        .ok()
        .filter(|_| is_argon2(hash_type, stored))
        .and_then(|parsed| Params::try_from(&parsed).ok());
    let Some(made_at) = made_at else {
        burn_verify(plain);
        return;
    };
    for (memory_kib, passes) in rest_of_cost(policy::argon2_cost(), made_at.m_cost(), made_at.t_cost()) {
        let Ok(params) = Params::new(memory_kib, passes, 1, None) else {
            continue;
        };
        let mut out = [0_u8; 32];
        let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        if argon2
            .hash_password_into(plain.as_bytes(), b"burn-rest-of-cost", &mut out)
            .is_ok()
        {
            std::hint::black_box(out);
        }
    }
}

/// The argon2 runs (memory in KiB, passes) that with one at `memory_kib` and `passes` fill as much memory as one at
/// `cost`: whole passes over the memory of `cost`, then one over what is left.
fn rest_of_cost(cost: policy::Argon2Cost, memory_kib: u32, passes: u32) -> Vec<(u32, u32)> {
    let work = |memory_kib: u32, passes: u32| u64::from(memory_kib) * u64::from(passes);
    let rest = work(cost.memory_kib, cost.passes).saturating_sub(work(memory_kib, passes));
    let memory = u64::from(cost.memory_kib.max(1));
    [(memory, rest / memory), (rest % memory, 1)]
        .into_iter()
        .filter(|(memory_kib, passes)| *passes > 0 && *memory_kib >= u64::from(Params::MIN_M_COST))
        .filter_map(|(memory_kib, passes)| Some((u32::try_from(memory_kib).ok()?, u32::try_from(passes).ok()?)))
        .collect()
}

fn verify_argon2(plain: &str, stored: &str) -> Result<bool, Error> {
    match Argon2::default().verify_password(plain.as_bytes(), stored) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
        // A malformed stored hash is a failed login, the same as a wrong password.
        Err(err) => {
            tracing::warn!(error = %err, "stored argon2 hash could not be verified");
            Ok(false)
        }
    }
}

fn digest_bytes(hash_type: &str, salt: &[u8], password: &[u8]) -> Result<Vec<u8>, Error> {
    let name = if hash_type.trim().is_empty() {
        policy::password_hash_type()
    } else {
        hash_type.to_string()
    };
    match name.to_ascii_uppercase().as_str() {
        "SHA-256" | "SHA256" => Ok(digest_with::<Sha256>(salt, password)),
        "SHA" | "SHA-1" | "SHA1" => Ok(digest_with::<Sha1>(salt, password)),
        other => Err(Error::new(format!("unknown hash type {other}"))),
    }
}

fn digest_with<D: Digest>(salt: &[u8], password: &[u8]) -> Vec<u8> {
    let mut hasher = D::new();
    hasher.update(salt);
    hasher.update(password);
    hasher.finalize().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_hash_matches_the_shiro_hex_and_base64_vectors() {
        let sha256 = simple_hash("secret", "s4lt", "SHA-256", false).unwrap();
        assert_eq!(
            sha256,
            "56fb59a0918a8e898cc46532428936acd1717e608c197eef668b7c6ef2f3c655"
        );
        let empty_salt = simple_hash("secret", "", "SHA-256", false).unwrap();
        assert_eq!(
            empty_salt,
            "2bb80d537b1da3e38bd30361aa855686bde0eacd7162fef6a25fe97bf527a25b"
        );
        let sha1 = simple_hash("secret", "s4lt", "SHA", false).unwrap();
        assert_eq!(sha1, "29acd6287bbcbaa53dc5ed18803e514e97f10479");
        let encoded = simple_hash("secret", "s4lt", "SHA-256", true).unwrap();
        assert_eq!(encoded, "VvtZoJGKjomMxGUyQok2rNFxfmCMGX7vZot8bvLzxlU=");
    }

    #[test]
    fn hash_password_is_an_argon2id_phc_string() {
        let stored = hash_password("Secret1!").unwrap();
        assert!(stored.starts_with("$argon2id$"), "{stored}");
        assert!(passwords_match("Secret1!", &stored, "argon2", "", false).unwrap());
        assert!(!passwords_match("Secret2!", &stored, "argon2", "", false).unwrap());
    }

    /// SEC hardening of ASVS v5.0.0-11.4.2: a new hash is made at the conf's cost (64 MiB, 3 passes with no conf), and
    /// a stored one under it, as the crate defaults this build wrote before, is one to make again.
    #[test]
    fn a_new_hash_is_at_the_confs_cost_and_a_cheaper_stored_one_is_under_it() {
        let stored = hash_password("Secret1!").unwrap();
        assert!(stored.starts_with("$argon2id$v=19$m=65536,t=3,p=1$"), "{stored}");
        assert!(!under_cost(&stored));

        let cheaper = Argon2::default().hash_password(b"Secret1!").unwrap().to_string();
        assert!(cheaper.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{cheaper}");
        assert!(under_cost(&cheaper));
        assert!(passwords_match("Secret1!", &cheaper, "argon2", "", false).unwrap());

        assert!(under_cost("$argon2i$v=19$m=65536,t=3,p=1$c2FsdHNhbHQ$aGFzaA"));
        assert!(!under_cost("$argon2id$v=19$m=262144,t=4,p=1$c2FsdHNhbHQ$aGFzaA"));
        assert!(!under_cost("not a hash"));
    }

    /// A check against a hash made at a lower cost, with the rest of its work, fills as much memory as one at the conf's.
    #[test]
    fn a_check_of_a_cheaper_hash_has_the_rest_of_the_confs_work() {
        let cost = policy::Argon2Cost {
            memory_kib: 65_536,
            passes: 3,
        };
        assert!(rest_of_cost(cost, 65_536, 3).is_empty());
        assert!(rest_of_cost(cost, 262_144, 4).is_empty());
        assert_eq!(rest_of_cost(cost, 65_536, 2), [(65_536, 1)]);
        let rest = rest_of_cost(cost, 19_456, 2);
        assert_eq!(rest, [(65_536, 2), (26_624, 1)]);
        let filled: u32 = rest.iter().map(|(memory_kib, passes)| memory_kib * passes).sum();
        assert_eq!(filled + 19_456 * 2, 65_536 * 3);
    }

    /// ASVS v5.0.0-6.5.2: the printed codes of a batch are argon2id hashes with one random salt, another batch's with
    /// another; a guess finds its code in either batch, and one that is no code of them finds none.
    #[test]
    fn a_batch_of_codes_shares_one_random_salt_and_each_code_is_found() {
        let codes = ["12345678".to_string(), "00000001".to_string()];
        let first = hash_batch(&codes).unwrap();
        let second = hash_batch(&codes[..1]).unwrap();
        let salt = |hash: &str| hash.rsplit_once('$').unwrap().0.to_string();
        assert!(first[0].starts_with("$argon2id$v=19$m=65536,t=3,p=1$"), "{}", first[0]);
        assert_eq!(salt(&first[0]), salt(&first[1]));
        assert_ne!(salt(&first[0]), salt(&second[0]));
        assert_ne!(first[0], first[1]);

        let stored = ["not a hash".to_string(), first[1].clone(), second[0].clone()];
        assert_eq!(batch_match("00000001", &stored), Some(1));
        assert_eq!(batch_match("12345678", &stored), Some(2));
        assert_eq!(batch_match("12345679", &stored), None);
    }

    #[test]
    fn hash_login_key_stays_sha256_hex() {
        let hashed = hash_login_key("secret").unwrap();
        assert_eq!(
            hashed,
            "2bb80d537b1da3e38bd30361aa855686bde0eacd7162fef6a25fe97bf527a25b"
        );
        assert!(!hashed.starts_with("$argon2"), "{hashed}");
    }
}
