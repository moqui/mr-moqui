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

//! Pure-Rust OpenSSH `SSHSIG` (Ed25519) Git commit signing and verification for Smithy (plan 04 §4, D5, D99).
//!
//! Implements the exact OpenSSH `PROTOCOL.sshsig` v1 wire format (`SSHSIG` magic, namespace `"git"`, hash `"sha512"`,
//! `ssh-ed25519` public key & signature blobs) over workspace `ed25519-dalek` and `sha2`, with zero external `ssh-keygen`
//! dependency.

use base64::Engine as _;
use ed25519_dalek::{Signature, Signer as _, SigningKey, Verifier as _, VerifyingKey};
use sha2::{Digest as _, Sha512};

const MAGIC: &[u8; 6] = b"SSHSIG";
const VERSION: u32 = 1;
const NAMESPACE: &str = "git";
const HASH_ALG: &str = "sha512";
const KEY_TYPE: &str = "ssh-ed25519";
const BEGIN_ARMOR: &str = "-----BEGIN SSH SIGNATURE-----";
const END_ARMOR: &str = "-----END SSH SIGNATURE-----";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerifyError {
    MissingSignature,
    BadArmor,
    BadFormat(&'static str),
    InvalidSignature,
    UntrustedSigner,
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingSignature => f.write_str("commit has no gpgsig header"),
            Self::BadArmor => f.write_str("invalid SSH SIGNATURE armor"),
            Self::BadFormat(why) => write!(f, "invalid SSHSIG blob: {why}"),
            Self::InvalidSignature => f.write_str("Ed25519 signature verification failed"),
            Self::UntrustedSigner => f.write_str("signer key is not in allowed signers"),
        }
    }
}

impl std::error::Error for VerifyError {}

fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn put_bytes(buf: &mut Vec<u8>, data: &[u8]) {
    put_u32(buf, u32::try_from(data.len()).unwrap_or(u32::MAX));
    buf.extend_from_slice(data);
}

fn take_u32(slice: &mut &[u8]) -> Result<u32, VerifyError> {
    if slice.len() < 4 {
        return Err(VerifyError::BadFormat("truncated u32"));
    }
    let (head, rest) = slice.split_at(4);
    *slice = rest;
    Ok(u32::from_be_bytes([head[0], head[1], head[2], head[3]]))
}

fn take_bytes<'a>(slice: &mut &'a [u8]) -> Result<&'a [u8], VerifyError> {
    let len = take_u32(slice)? as usize;
    if slice.len() < len {
        return Err(VerifyError::BadFormat("truncated ssh string"));
    }
    let (head, rest) = slice.split_at(len);
    *slice = rest;
    Ok(head)
}

fn signed_data(payload: &[u8]) -> Vec<u8> {
    let hash = Sha512::digest(payload);
    let mut msg = Vec::with_capacity(6 + 4 + NAMESPACE.len() + 4 + 4 + HASH_ALG.len() + 4 + 64);
    msg.extend_from_slice(MAGIC);
    put_bytes(&mut msg, NAMESPACE.as_bytes());
    put_bytes(&mut msg, b""); // reserved
    put_bytes(&mut msg, HASH_ALG.as_bytes());
    put_bytes(&mut msg, &hash);
    msg
}

fn encode_ed25519_pubkey(key: &VerifyingKey) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + KEY_TYPE.len() + 4 + 32);
    put_bytes(&mut out, KEY_TYPE.as_bytes());
    put_bytes(&mut out, key.as_bytes());
    out
}

fn encode_ed25519_sig(sig: &Signature) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + KEY_TYPE.len() + 4 + 64);
    put_bytes(&mut out, KEY_TYPE.as_bytes());
    put_bytes(&mut out, &sig.to_bytes());
    out
}

/// Sign raw Git commit bytes (without `gpgsig`) and return an armored OpenSSH `SSHSIG` block.
#[must_use]
pub fn sign_git_commit(unsigned_commit: &[u8], signing_key: &SigningKey) -> String {
    let msg = signed_data(unsigned_commit);
    let sig = signing_key.sign(&msg);
    let pub_blob = encode_ed25519_pubkey(&signing_key.verifying_key());
    let sig_blob = encode_ed25519_sig(&sig);

    let mut blob = Vec::with_capacity(128 + pub_blob.len() + sig_blob.len());
    blob.extend_from_slice(MAGIC);
    put_u32(&mut blob, VERSION);
    put_bytes(&mut blob, &pub_blob);
    put_bytes(&mut blob, NAMESPACE.as_bytes());
    put_bytes(&mut blob, b""); // reserved
    put_bytes(&mut blob, HASH_ALG.as_bytes());
    put_bytes(&mut blob, &sig_blob);

    let b64 = base64::engine::general_purpose::STANDARD.encode(&blob);
    let mut armored = String::from(BEGIN_ARMOR);
    armored.push('\n');
    for chunk in b64.as_bytes().chunks(70) {
        armored.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        armored.push('\n');
    }
    armored.push_str(END_ARMOR);
    armored
}

/// Insert an armored signature as a `gpgsig` header immediately before the commit message separator (`\n\n`).
#[must_use]
pub fn embed_commit_signature(unsigned_commit: &[u8], armored_sig: &str) -> Vec<u8> {
    let split = unsigned_commit
        .windows(2)
        .position(|w| w == b"\n\n")
        .map_or(unsigned_commit.len(), |pos| pos + 1);
    let (headers, rest) = unsigned_commit.split_at(split);

    let mut out = Vec::with_capacity(unsigned_commit.len() + armored_sig.len() + 32);
    out.extend_from_slice(headers);
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    for (idx, line) in armored_sig.lines().enumerate() {
        if idx == 0 {
            out.extend_from_slice(b"gpgsig ");
        } else {
            out.push(b' ');
        }
        out.extend_from_slice(line.as_bytes());
        out.push(b'\n');
    }
    out.extend_from_slice(rest);
    out
}

/// Split a signed Git commit into `(unsigned_payload, armored_signature)`.
pub fn extract_commit_signature(signed_commit: &[u8]) -> Result<(Vec<u8>, String), VerifyError> {
    let text = std::str::from_utf8(signed_commit).map_err(|_| VerifyError::BadFormat("non-utf8 commit"))?;
    let (headers, body) = match text.split_once("\n\n") {
        Some((h, b)) => (h, Some(b)),
        None => (text, None),
    };

    let mut unsigned_headers = Vec::new();
    let mut sig_lines = Vec::new();
    let mut in_sig = false;

    for line in headers.lines() {
        if let Some(rest) = line.strip_prefix("gpgsig ") {
            if !sig_lines.is_empty() {
                return Err(VerifyError::BadFormat("duplicate gpgsig header"));
            }
            in_sig = true;
            sig_lines.push(rest);
        } else if in_sig {
            if let Some(cont) = line.strip_prefix(' ') {
                sig_lines.push(cont);
            } else {
                in_sig = false;
                unsigned_headers.push(line);
            }
        } else {
            unsigned_headers.push(line);
        }
    }

    if sig_lines.is_empty() {
        return Err(VerifyError::MissingSignature);
    }

    let mut payload = unsigned_headers.join("\n");
    if let Some(b) = body {
        payload.push_str("\n\n");
        payload.push_str(b);
    }
    Ok((payload.into_bytes(), sig_lines.join("\n")))
}

/// Verify an SSHSIG-signed Git commit against one expected [`VerifyingKey`].
pub fn verify_git_commit(signed_commit: &[u8], expected_key: &VerifyingKey) -> Result<(), VerifyError> {
    let (payload, armored) = extract_commit_signature(signed_commit)?;
    let trimmed = armored.trim();
    let inner = trimmed
        .strip_prefix(BEGIN_ARMOR)
        .and_then(|s| s.strip_suffix(END_ARMOR))
        .ok_or(VerifyError::BadArmor)?;
    let b64: String = inner.chars().filter(|c| !c.is_whitespace()).collect();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(&b64)
        .map_err(|_| VerifyError::BadArmor)?;

    let mut cursor = raw.as_slice();
    if cursor.len() < 6 || &cursor[..6] != MAGIC {
        return Err(VerifyError::BadFormat("bad SSHSIG magic"));
    }
    cursor = &cursor[6..];
    if take_u32(&mut cursor)? != VERSION {
        return Err(VerifyError::BadFormat("unsupported SSHSIG version"));
    }

    let mut pub_blob = take_bytes(&mut cursor)?;
    let namespace = take_bytes(&mut cursor)?;
    let _reserved = take_bytes(&mut cursor)?;
    let hash_alg = take_bytes(&mut cursor)?;
    let mut sig_blob = take_bytes(&mut cursor)?;
    if !cursor.is_empty() {
        return Err(VerifyError::BadFormat("trailing bytes in SSHSIG"));
    }
    if namespace != NAMESPACE.as_bytes() {
        return Err(VerifyError::BadFormat("wrong SSHSIG namespace"));
    }
    if hash_alg != HASH_ALG.as_bytes() {
        return Err(VerifyError::BadFormat("unsupported SSHSIG hash algorithm"));
    }

    if take_bytes(&mut pub_blob)? != KEY_TYPE.as_bytes() {
        return Err(VerifyError::BadFormat("unsupported SSHSIG key type"));
    }
    let pk_bytes = take_bytes(&mut pub_blob)?;
    if pk_bytes.len() != 32 || !pub_blob.is_empty() {
        return Err(VerifyError::BadFormat("invalid Ed25519 public key length"));
    }
    if pk_bytes != expected_key.as_bytes() {
        return Err(VerifyError::UntrustedSigner);
    }

    if take_bytes(&mut sig_blob)? != KEY_TYPE.as_bytes() {
        return Err(VerifyError::BadFormat("unsupported SSHSIG signature type"));
    }
    let sig_bytes = take_bytes(&mut sig_blob)?;
    if sig_bytes.len() != 64 || !sig_blob.is_empty() {
        return Err(VerifyError::BadFormat("invalid Ed25519 signature length"));
    }
    let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| VerifyError::InvalidSignature)?;
    let signature = Signature::from_bytes(&sig_arr);
    let msg = signed_data(&payload);
    expected_key
        .verify(&msg, &signature)
        .map_err(|_| VerifyError::InvalidSignature)
}

/// Verify an SSHSIG-signed Git commit against a list of allowed signer keys, returning the matching index.
pub fn verify_against_allowed_signers(
    signed_commit: &[u8],
    allowed: &[VerifyingKey],
) -> Result<usize, VerifyError> {
    let mut last_err = VerifyError::UntrustedSigner;
    for (idx, key) in allowed.iter().enumerate() {
        match verify_git_commit(signed_commit, key) {
            Ok(()) => return Ok(idx),
            Err(VerifyError::UntrustedSigner) => {}
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_COMMIT: &[u8] = b"tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\n\
author Smithy Bot <bot@smithy.local> 1800000000 +0000\n\
committer Smithy Bot <bot@smithy.local> 1800000000 +0000\n\
\n\
Land verified candidate #42\n";

    #[test]
    fn sshsig_sign_embed_and_verify_round_trip() {
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let vk = sk.verifying_key();
        let armor = sign_git_commit(SAMPLE_COMMIT, &sk);
        assert!(armor.starts_with(BEGIN_ARMOR));
        assert!(armor.ends_with(END_ARMOR));

        let signed = embed_commit_signature(SAMPLE_COMMIT, &armor);
        verify_git_commit(&signed, &vk).expect("valid SSHSIG commit must verify");

        // Tampering with commit message invalidates signature.
        let mut tampered = String::from_utf8(signed.clone()).unwrap();
        tampered = tampered.replace("#42", "#99");
        assert_eq!(
            verify_git_commit(tampered.as_bytes(), &vk),
            Err(VerifyError::InvalidSignature)
        );

        // Wrong signer key is rejected as UntrustedSigner.
        let other_vk = SigningKey::from_bytes(&[9u8; 32]).verifying_key();
        assert_eq!(
            verify_git_commit(&signed, &other_vk),
            Err(VerifyError::UntrustedSigner)
        );
        assert_eq!(verify_against_allowed_signers(&signed, &[other_vk, vk]), Ok(1));
    }
}
