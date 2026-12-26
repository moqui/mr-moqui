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

//! What a client of the MCP server's OAuth proves it holds a key with (docs/ai/MCP.md "Keys of a client"): a DPoP proof
//! (RFC 9449), and the assertion of `private_key_jwt` (RFC 7523 §3). Both are compact JWS (RFC 7515) signed with ES256
//! or EdDSA (Ed25519) and nothing else, so no header chooses a weaker algorithm. Nothing is read or written here: an
//! accepted proof brings its [`Once`], which the caller takes when it uses the proof.

use aws_lc_rs::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED, ED25519};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::Value as Json;
use sha2::{Digest, Sha256};

/// The signature algorithms taken, by their JWS names.
pub const ALGORITHMS: [&str; 2] = ["ES256", "EdDSA"];
/// How far a DPoP proof's `iat` may be from now, either way: the travel of a request and two clocks that differ.
pub(super) const PROOF_WINDOW_MILLIS: i64 = 120_000;
/// How far ahead an assertion's `exp` may be, and how far a client's clock may be before ours.
const ASSERTION_MILLIS: i64 = 10 * 60_000;
const SKEW_MILLIS: i64 = 60_000;
/// The longest JWT read, and the longest `jti`.
const MAX_JWT: usize = 8 * 1024;
const MAX_ID: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Algorithm {
    Es256,
    EdDsa,
}

impl Algorithm {
    fn named(name: Option<&str>) -> Result<Self, String> {
        match name {
            Some("ES256") => Ok(Self::Es256),
            Some("EdDSA") => Ok(Self::EdDsa),
            _ => Err(format!("the alg must be {}", ALGORITHMS.join(" or "))),
        }
    }
}

/// A client's public key, from its JWK (RFC 7517).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    algorithm: Algorithm,
    /// The uncompressed point of a P-256 key, or the 32 bytes of an Ed25519 key.
    bytes: Vec<u8>,
    kid: Option<String>,
    /// The base64url of the SHA-256 of its required members (RFC 7638), which a bound token's grant keeps.
    pub thumbprint: String,
}

fn text<'a>(json: &'a Json, name: &str) -> Option<&'a str> {
    json.get(name).and_then(Json::as_str)
}

fn sha256_text(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(bytes))
}

impl PublicKey {
    /// The key of `jwk`: a P-256 key or an Ed25519 key, public alone.
    ///
    /// # Errors
    ///
    /// Why it is not one this server takes.
    pub fn of_jwk(jwk: &Json) -> Result<Self, String> {
        if jwk.get("d").is_some() {
            return Err("a JWK here must be a public key, and this one holds the private key".to_string());
        }
        if text(jwk, "use").is_some_and(|used| used != "sig") {
            return Err("the JWK is not a signature key".to_string());
        }
        let member = |name: &str| -> Result<Vec<u8>, String> {
            text(jwk, name)
                .and_then(|value| URL_SAFE_NO_PAD.decode(value).ok())
                .filter(|bytes| bytes.len() == 32)
                .ok_or_else(|| format!("the JWK's {name} is not 32 bytes of base64url"))
        };
        let (algorithm, bytes, canonical) = match (text(jwk, "kty"), text(jwk, "crv")) {
            (Some("EC"), Some("P-256")) => {
                let (x, y) = (member("x")?, member("y")?);
                let canonical = format!(
                    r#"{{"crv":"P-256","kty":"EC","x":"{}","y":"{}"}}"#,
                    URL_SAFE_NO_PAD.encode(&x),
                    URL_SAFE_NO_PAD.encode(&y)
                );
                (Algorithm::Es256, [&[4_u8][..], &x, &y].concat(), canonical)
            }
            (Some("OKP"), Some("Ed25519")) => {
                let x = member("x")?;
                let canonical = format!(
                    r#"{{"crv":"Ed25519","kty":"OKP","x":"{}"}}"#,
                    URL_SAFE_NO_PAD.encode(&x)
                );
                (Algorithm::EdDsa, x, canonical)
            }
            _ => return Err("a JWK here must be a P-256 (EC) or an Ed25519 (OKP) key".to_string()),
        };
        if text(jwk, "alg").is_some_and(|alg| Algorithm::named(Some(alg)) != Ok(algorithm)) {
            return Err("the JWK's alg is not its key's".to_string());
        }
        Ok(Self {
            algorithm,
            bytes,
            kid: text(jwk, "kid").map(str::to_string),
            thumbprint: sha256_text(canonical.as_bytes()),
        })
    }

    fn signed(&self, algorithm: Algorithm, signed: &Signed<'_>) -> bool {
        if algorithm != self.algorithm {
            return false;
        }
        let verified = match algorithm {
            Algorithm::Es256 => UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &self.bytes)
                .verify(signed.input.as_bytes(), &signed.signature),
            Algorithm::EdDsa => {
                UnparsedPublicKey::new(&ED25519, &self.bytes).verify(signed.input.as_bytes(), &signed.signature)
            }
        };
        verified.is_ok()
    }
}

/// A compact JWS taken apart, its signature not checked yet.
struct Signed<'a> {
    header: Json,
    claims: Json,
    /// What the signature is over: the first two parts with their dot.
    input: &'a str,
    signature: Vec<u8>,
}

fn take_apart(jwt: &str) -> Result<Signed<'_>, String> {
    let broken = || "it is not a signed JWT".to_string();
    if jwt.len() > MAX_JWT {
        return Err(format!("it is longer than {MAX_JWT} characters"));
    }
    let (input, signature) = jwt.rsplit_once('.').ok_or_else(broken)?;
    let (header, claims) = input.split_once('.').ok_or_else(broken)?;
    let object = |part: &str| -> Option<Json> {
        serde_json::from_slice::<Json>(&URL_SAFE_NO_PAD.decode(part).ok()?)
            .ok()
            .filter(Json::is_object)
    };
    let signed = Signed {
        header: object(header).ok_or_else(broken)?,
        claims: object(claims).ok_or_else(broken)?,
        input,
        signature: URL_SAFE_NO_PAD.decode(signature).map_err(|_| broken())?,
    };
    // an extension the header marks critical is one this server does not know (RFC 7515 §4.1.11)
    if signed.header.get("crit").is_some() {
        return Err("its header names a critical extension".to_string());
    }
    Ok(signed)
}

/// A claim that is a time in seconds, in milliseconds.
fn time_of(claims: &Json, name: &str) -> Option<i64> {
    let value = claims.get(name)?;
    let seconds = value.as_i64().or_else(|| {
        // a time with a fraction, within what is a date at all
        value.as_f64().filter(|at| at.abs() < 1e12).map(|at| at as i64)
    })?;
    seconds.checked_mul(1000)
}

fn id_of(claims: &Json) -> Result<&str, String> {
    text(claims, "jti")
        .filter(|id| !id.is_empty() && id.len() <= MAX_ID)
        .ok_or_else(|| format!("its jti must be a text of 1 to {MAX_ID} characters"))
}

/// What makes an accepted proof usable one time: its id, held until the proof would be refused for its age.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Once {
    key: String,
    hold_millis: i64,
}

impl Once {
    /// Take it: false when it was taken before, on this or another member of the cluster.
    ///
    /// # Errors
    ///
    /// When that cannot be told: the caller refuses the request.
    pub(crate) fn take(&self) -> Result<bool, moqui_lib::error::Error> {
        moqui_core::service::take_once(&self.key, self.hold_millis)
    }
}

/// An accepted DPoP proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Dpop {
    /// The thumbprint of the key that signed it.
    pub thumbprint: String,
    pub once: Once,
}

/// Whether `claimed` (a proof's `htu`) is `url`: the same scheme, host, port and path, without query and fragment.
fn same_url(claimed: &str, url: &str) -> bool {
    let bare = |text: &str| -> Option<url::Url> {
        let mut parsed = url::Url::parse(text).ok()?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return None;
        }
        parsed.set_query(None);
        parsed.set_fragment(None);
        Some(parsed)
    };
    matches!((bare(claimed), bare(url)), (Some(claimed), Some(url)) if claimed == url)
}

/// Check a DPoP proof (RFC 9449 §4.3) of a `method` request to `url` at `at`, with the access token it goes with, if one
/// does (its `ath`).
///
/// # Errors
///
/// Why it proves nothing.
pub(crate) fn dpop(jwt: &str, method: &str, url: &str, token: Option<&str>, at: i64) -> Result<Dpop, String> {
    let signed = take_apart(jwt)?;
    if text(&signed.header, "typ") != Some("dpop+jwt") {
        return Err("its typ must be dpop+jwt".to_string());
    }
    let algorithm = Algorithm::named(text(&signed.header, "alg"))?;
    let key = PublicKey::of_jwk(signed.header.get("jwk").ok_or("its header has no jwk")?)?;
    if !key.signed(algorithm, &signed) {
        return Err("its signature is not its key's".to_string());
    }
    let claims = &signed.claims;
    let id = id_of(claims)?;
    if text(claims, "htm") != Some(method) {
        return Err(format!("its htm must be {method}"));
    }
    if !text(claims, "htu").is_some_and(|claimed| same_url(claimed, url)) {
        return Err(format!("its htu must be {url}"));
    }
    let made = time_of(claims, "iat").ok_or("its iat must be a time in seconds")?;
    if at.saturating_sub(made).saturating_abs() > PROOF_WINDOW_MILLIS {
        return Err("its iat is not now: make a proof for each request, and check the clock".to_string());
    }
    if let Some(token) = token {
        if text(claims, "ath") != Some(sha256_text(token.as_bytes()).as_str()) {
            return Err("its ath must be the SHA-256 of the access token".to_string());
        }
    }
    Ok(Dpop {
        once: Once {
            key: format!("mcp-dpop:{}:{id}", key.thumbprint),
            hold_millis: made.saturating_add(PROOF_WINDOW_MILLIS + 1000).saturating_sub(at),
        },
        thumbprint: key.thumbprint,
    })
}

/// The client an assertion names, not checked: for a request that names its client by the assertion alone (RFC 7521
/// §4.2).
pub(super) fn assertion_client(jwt: &str) -> Option<String> {
    take_apart(jwt)
        .ok()
        .and_then(|signed| text(&signed.claims, "sub").map(str::to_string))
}

/// Why an assertion is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AssertionRefusal {
    /// None of the client's keys signed it: a client that changed its keys may have others by now.
    UnknownKey,
    Refused(String),
}

/// Check a `private_key_jwt` assertion (RFC 7523 §3) of `client_id`, signed by one of `keys` for one of `audiences`.
///
/// # Errors
///
/// Why it does not tell the client.
pub(super) fn assertion(
    jwt: &str,
    keys: &[PublicKey],
    client_id: &str,
    audiences: &[&str],
    at: i64,
) -> Result<Once, AssertionRefusal> {
    let refused = |why: String| AssertionRefusal::Refused(why);
    let signed = take_apart(jwt).map_err(refused)?;
    // a JWT made for another use, such as a DPoP proof, is no assertion
    if text(&signed.header, "typ").is_some_and(|kind| {
        !kind.eq_ignore_ascii_case("jwt") && !kind.eq_ignore_ascii_case("client-authentication+jwt")
    }) {
        return Err(refused("its typ must be JWT".to_string()));
    }
    let algorithm = Algorithm::named(text(&signed.header, "alg")).map_err(refused)?;
    let kid = text(&signed.header, "kid");
    if !keys
        .iter()
        .filter(|key| kid.is_none() || key.kid.is_none() || key.kid.as_deref() == kid)
        .any(|key| key.signed(algorithm, &signed))
    {
        return Err(AssertionRefusal::UnknownKey);
    }
    let claims = &signed.claims;
    let id = id_of(claims).map_err(refused)?;
    if text(claims, "iss") != Some(client_id) || text(claims, "sub") != Some(client_id) {
        return Err(refused("its iss and sub must be the client_id".to_string()));
    }
    // for this server alone: an assertion that others take too could be played on here by one of them
    let ours = match claims.get("aud") {
        Some(Json::String(audience)) => audiences.contains(&audience.as_str()),
        Some(Json::Array(list)) => {
            !list.is_empty()
                && list
                    .iter()
                    .all(|one| one.as_str().is_some_and(|one| audiences.contains(&one)))
        }
        _ => false,
    };
    if !ours {
        return Err(refused(format!("its aud must be {} alone", audiences.join(" or "))));
    }
    let ends = time_of(claims, "exp").ok_or_else(|| refused("its exp must be a time in seconds".to_string()))?;
    if ends <= at || ends > at.saturating_add(ASSERTION_MILLIS) {
        return Err(refused("its exp must be ahead, by ten minutes at most".to_string()));
    }
    if ["iat", "nbf"]
        .iter()
        .any(|name| time_of(claims, name).is_some_and(|from| from > at.saturating_add(SKEW_MILLIS)))
    {
        return Err(refused("it is not good yet: check the clock".to_string()));
    }
    Ok(Once {
        key: format!("mcp-client:{client_id}:{id}"),
        hold_millis: ends.saturating_sub(at).saturating_add(1000),
    })
}
