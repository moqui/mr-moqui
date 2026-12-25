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

//! The keys of the MCP server's OAuth clients (docs/ai/MCP.md "Keys of a client"): what a DPoP proof must say, tokens
//! bound to a key and refused without it, `private_key_jwt` with a client's own keys and with those at its `jwks_uri`,
//! a proof used one time, and the two settings that refuse the clients with no key.

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, Ed25519KeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sha2::{Digest, Sha256};

use super::super::proof::{dpop as check, PublicKey};
use super::*;

/// A client's key, of either kind.
enum Key {
    Ec(EcdsaKeyPair),
    Ed(Ed25519KeyPair),
}

impl Key {
    fn ec() -> Self {
        Self::Ec(EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING).unwrap())
    }

    fn ed() -> Self {
        Self::Ed(Ed25519KeyPair::generate().unwrap())
    }

    fn alg(&self) -> &'static str {
        match self {
            Self::Ec(_) => "ES256",
            Self::Ed(_) => "EdDSA",
        }
    }

    fn jwk(&self) -> Json {
        let text = |bytes: &[u8]| URL_SAFE_NO_PAD.encode(bytes);
        match self {
            Self::Ec(pair) => {
                let point = pair.public_key().as_ref();
                json!({"kty": "EC", "crv": "P-256", "x": text(&point[1..33]), "y": text(&point[33..65])})
            }
            Self::Ed(pair) => json!({"kty": "OKP", "crv": "Ed25519", "x": text(pair.public_key().as_ref())}),
        }
    }

    fn thumbprint(&self) -> String {
        PublicKey::of_jwk(&self.jwk()).unwrap().thumbprint
    }

    fn sign(&self, header: &Json, claims: &Json) -> String {
        let part = |json: &Json| URL_SAFE_NO_PAD.encode(json.to_string());
        let input = format!("{}.{}", part(header), part(claims));
        let signature = match self {
            Self::Ec(pair) => pair
                .sign(&SystemRandom::new(), input.as_bytes())
                .unwrap()
                .as_ref()
                .to_vec(),
            Self::Ed(pair) => pair.sign(input.as_bytes()).as_ref().to_vec(),
        };
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature))
    }

    /// A DPoP proof of a POST to `url`, with `token`, with an id of its own.
    fn proof(&self, url: &str, token: Option<&str>) -> String {
        self.sign(&self.proof_header(), &proof_claims(url, token))
    }

    fn proof_header(&self) -> Json {
        json!({"typ": "dpop+jwt", "alg": self.alg(), "jwk": self.jwk()})
    }

    /// An assertion of `client` for `audience`.
    fn assertion(&self, client: &str, audience: &str) -> String {
        let at = seconds();
        self.sign(
            &json!({"alg": self.alg()}),
            &json!({"iss": client, "sub": client, "aud": audience, "jti": new_id(), "iat": at, "exp": at + 60}),
        )
    }
}

fn new_id() -> String {
    moqui_core::user::random_string(20).unwrap()
}

fn seconds() -> i64 {
    moqui_core::user::now_millis() / 1000
}

fn proof_claims(url: &str, token: Option<&str>) -> Json {
    let mut claims = json!({"jti": new_id(), "htm": "POST", "htu": url, "iat": seconds()});
    if let Some(token) = token {
        claims["ath"] = json!(URL_SAFE_NO_PAD.encode(Sha256::digest(token.as_bytes())));
    }
    claims
}

/// A token request with `proofs`, a key set fetched by `fetch`.
fn exchange_as(
    bed: &Bed,
    pairs: &[(&str, &str)],
    proofs: &[&str],
    fetch: super::super::keys::Fetch<'_>,
) -> Result<Tokens, OAuthError> {
    exchange(
        &bed.facade,
        &base(bed),
        &Settings::of(&bed.factory),
        &form(pairs),
        proofs,
        fetch,
    )
}

fn unfetched(url: &str) -> Result<Json, String> {
    panic!("{url} was fetched")
}

/// `tools/list` with `token` under `scheme` and `proof` as its DPoP header: the status and the 401's challenge.
fn listed(bed: &Bed, scheme: &str, token: &str, proof: &str) -> (u16, String) {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"_meta": meta(json!({}))}});
    let authorization = format!("{scheme} {token}");
    let asked = request("", &body, &[("authorization", authorization.as_str()), ("dpop", proof)]);
    match crate::mcp::server::serve(&bed.factory, &asked) {
        Answer::Reply(reply) => (
            reply.status,
            header(&reply, "www-authenticate").unwrap_or_default().to_string(),
        ),
        _ => panic!("no plain answer"),
    }
}

/// The thumbprints published in RFC 9449 §6.1 (P-256) and RFC 8037 A.3 (Ed25519).
#[test]
fn a_keys_thumbprint_is_the_published_one() {
    let ec = json!({"kty": "EC", "crv": "P-256", "x": "l8tFrhx-34tV3hRICRDY9zCkDlpBhF42UQUfWVAWBFs",
        "y": "9VE4jf_Ok_o64zbTTlcuNJajHmt6v9TDVrU0CdvGRDA", "kid": "not part of it"});
    assert_eq!(
        PublicKey::of_jwk(&ec).unwrap().thumbprint,
        "0ZcOCORZNYy-DWpqq30jZyJGHTN0d2HglBV3uiguA4I"
    );
    let ed = json!({"kty": "OKP", "crv": "Ed25519", "x": "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo"});
    assert_eq!(
        PublicKey::of_jwk(&ed).unwrap().thumbprint,
        "kPrK_qmxVWaYVA9wwBF6Iuo3vVzz7TxHCTwXBygrS4k"
    );
    let mut private = ed.clone();
    private["d"] = json!("nWGxne_9WmC6hEr0kuwsxERJxWl7MmkZcDusAxyuf2A");
    assert!(PublicKey::of_jwk(&private).is_err(), "a private key is never taken");
    for other in [
        json!({"kty": "RSA", "n": "AQAB", "e": "AQAB"}),
        json!({"kty": "oct", "k": "AQAB"}),
        json!({"kty": "EC", "crv": "P-384", "x": "AQAB", "y": "AQAB"}),
    ] {
        assert!(PublicKey::of_jwk(&other).is_err(), "{other}");
    }
}

#[test]
fn a_proof_is_of_its_key_request_token_and_moment() {
    let url = "https://erp.example.com/mcp";
    let at = moqui_core::user::now_millis();
    for key in [Key::ec(), Key::ed()] {
        let taken = |header: &Json, claims: &Json| check(&key.sign(header, claims), "POST", url, Some("token"), at);
        let (head, claims) = (key.proof_header(), proof_claims(url, Some("token")));
        assert_eq!(taken(&head, &claims).unwrap().thumbprint, key.thumbprint());
        // the same address, written another way, and without its query
        for same in ["https://ERP.example.com:443/mcp", "https://erp.example.com/mcp?x=1#y"] {
            let mut claims = claims.clone();
            claims["htu"] = json!(same);
            assert!(taken(&head, &claims).is_ok(), "{same}");
        }
        for (name, value) in [
            ("htm", json!("GET")),
            ("htu", json!("https://erp.example.com/oauth/mcp/token")),
            ("htu", json!("http://erp.example.com/mcp")),
            ("ath", json!("fUHyO2r2Z3DZ53EsNrWBb0xWXoaNy59IiKCAqksmQEo")),
            ("ath", Json::Null),
            ("iat", json!(seconds() - 200)),
            ("iat", json!(seconds() + 200)),
            ("iat", Json::Null),
            ("jti", json!("")),
            ("jti", Json::Null),
        ] {
            let mut claims = claims.clone();
            claims[name] = value.clone();
            assert!(taken(&head, &claims).is_err(), "{name} {value}");
        }
        for (name, value) in [
            ("typ", json!("JWT")),
            ("alg", json!("none")),
            ("alg", json!("HS256")),
            ("alg", json!(if key.alg() == "ES256" { "EdDSA" } else { "ES256" })),
            // another's key: the signature is not its
            ("jwk", Key::ec().jwk()),
            ("crit", json!(["exp"])),
        ] {
            let mut head = head.clone();
            head[name] = value.clone();
            assert!(taken(&head, &claims).is_err(), "{name} {value}");
        }
        // claims changed after the signature
        let proof = key.sign(&head, &claims);
        let parts: Vec<&str> = proof.split('.').collect();
        let mut other = claims.clone();
        other["jti"] = json!("another");
        let changed = format!(
            "{}.{}.{}",
            parts[0],
            URL_SAFE_NO_PAD.encode(other.to_string()),
            parts[2]
        );
        assert!(check(&changed, "POST", url, Some("token"), at).is_err());
        assert!(check(&format!("{}.{}.", parts[0], parts[1]), "POST", url, Some("token"), at).is_err());
    }
}

/// OWASP ASVS 5.0.0 v5.0.0-10.3.5 and 10.4.14 in-process (over HTTP: `V10OAuth.spec.js`).
#[test]
fn a_token_given_for_a_proof_is_of_no_use_without_the_key() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let _ = ready(&bed);
    let (token_url, mcp) = (token_url(&base(&bed)), resource_url(&base(&bed)));
    let (key, thief) = (Key::ec(), Key::ed());
    let client = client_id(&bed);
    let code = consent(&bed, &client, ASK);
    let proof = key.proof(&token_url, None);
    let tokens = exchange_as(&bed, &code_form(&client, &code, VERIFIER), &[&proof], &unfetched).unwrap();
    assert_eq!(tokens.to_json()["token_type"], "DPoP");
    let access = tokens.access_token.as_str();
    let used = key.proof(&mcp, Some(access));
    assert_eq!(
        listed(&bed, "DPoP", access, &used).0,
        200,
        "the control: the key's own proof"
    );
    assert_eq!(
        listed(&bed, "dpop", access, &key.proof(&mcp, Some(access))).0,
        200,
        "the scheme in any case"
    );
    for (why, scheme, proof) in [
        ("as a bearer token", "Bearer", String::new()),
        (
            "as a bearer token with a proof",
            "Bearer",
            key.proof(&mcp, Some(access)),
        ),
        ("without a proof", "DPoP", String::new()),
        ("the proof used before", "DPoP", used),
        ("another's proof", "DPoP", thief.proof(&mcp, Some(access))),
        ("a proof of another token", "DPoP", key.proof(&mcp, Some("another"))),
        (
            "a proof made for the token endpoint",
            "DPoP",
            key.proof(&token_url, None),
        ),
    ] {
        let (status, challenge) = listed(&bed, scheme, access, &proof);
        assert_eq!(status, 401, "{why}");
        assert!(
            challenge.starts_with("DPoP ") && challenge.contains("invalid_dpop_proof"),
            "{why}: {challenge}"
        );
    }
    // nor as an api_key, nor as the password of Basic
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"_meta": meta(json!({}))}});
    let basic = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{USER}:{access}"))
    );
    for headers in [
        [("authorization", ""), ("api_key", access)],
        [("authorization", basic.as_str()), ("x", "")],
    ] {
        assert_eq!(crate::mcp::tests::serve(&bed, &request("", &body, &headers)).0, 401);
    }
    // the refresh token: only with the key, and a refusal for want of it does not end the grant
    let pairs = [
        ("grant_type", "refresh_token"),
        ("client_id", client.as_str()),
        ("refresh_token", tokens.refresh_token.as_str()),
    ];
    assert_eq!(
        exchange_as(&bed, &pairs, &[], &unfetched).unwrap_err().error,
        "invalid_grant"
    );
    let stolen = thief.proof(&token_url, None);
    assert_eq!(
        exchange_as(&bed, &pairs, &[&stolen], &unfetched).unwrap_err().error,
        "invalid_grant"
    );
    assert_eq!(
        exchange_as(&bed, &pairs, &[&proof], &unfetched).unwrap_err().error,
        "invalid_dpop_proof",
        "the proof of the code's exchange again"
    );
    let (one, two) = (key.proof(&token_url, None), key.proof(&token_url, None));
    assert_eq!(
        exchange_as(&bed, &pairs, &[&one, &two], &unfetched).unwrap_err().error,
        "invalid_dpop_proof"
    );
    let next = exchange_as(&bed, &pairs, &[&one], &unfetched).unwrap();
    assert!(next.bound);
    let access = next.access_token.as_str();
    assert_eq!(listed(&bed, "DPoP", access, &key.proof(&mcp, Some(access))).0, 200);
    assert_eq!(listed(&bed, "Bearer", access, "").0, 401);
}

#[test]
fn a_code_for_a_key_is_taken_with_that_key_and_a_grant_without_one_takes_one_on() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (own, _) = ready(&bed);
    let (token_url, mcp) = (token_url(&base(&bed)), resource_url(&base(&bed)));
    let key = Key::ed();
    let client = client_id(&bed);
    let settings = Settings::of(&bed.factory);
    let mut asked = params(&client);
    asked.dpop_jkt = "short".to_string();
    assert!(check_authorize(&bed.facade, &base(&bed), &asked, &settings).is_err());
    asked.dpop_jkt = key.thumbprint();
    let checked = check_authorize(&bed.facade, &base(&bed), &asked, &settings).unwrap();
    let code = issue_code(&bed.facade, USER, &checked, ASK, 60).unwrap();
    let pairs = code_form(&client, &code, VERIFIER);
    // refused without the key, and not used up by it
    assert_eq!(
        exchange_as(&bed, &pairs, &[], &unfetched).unwrap_err().error,
        "invalid_grant"
    );
    let other = Key::ec().proof(&token_url, None);
    assert_eq!(
        exchange_as(&bed, &pairs, &[&other], &unfetched).unwrap_err().error,
        "invalid_grant"
    );
    assert!(
        exchange_as(&bed, &pairs, &[&key.proof(&token_url, None)], &unfetched)
            .unwrap()
            .bound
    );

    // a client that begins to prove a key: its tokens are bound from then on
    let client = client_id(&bed);
    let code = consent(&bed, &client, ASK);
    let plain = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    assert!(!plain.bound && plain.to_json()["token_type"] == "Bearer");
    let access = plain.access_token.as_str();
    assert_eq!(listed(&bed, "Bearer", access, "").0, 200);
    assert_eq!(
        listed(&bed, "DPoP", access, &key.proof(&mcp, Some(access))).0,
        401,
        "it is bound to no key"
    );
    let refresh = [
        ("grant_type", "refresh_token"),
        ("client_id", client.as_str()),
        ("refresh_token", plain.refresh_token.as_str()),
    ];
    let bound = exchange_as(&bed, &refresh, &[&key.proof(&token_url, None)], &unfetched).unwrap();
    assert!(bound.bound);
    assert_eq!(listed(&bed, "Bearer", &bound.access_token, "").0, 401);
    // the account's own login key is no token of a grant, so the scheme is not its
    assert_eq!(listed(&bed, "Bearer", &own, "").0, 200);
    assert_eq!(listed(&bed, "DPoP", &own, &key.proof(&mcp, Some(&own))).0, 401);
}

/// Register a client that signs its token requests: its id.
fn key_client(bed: &Bed, more: &Json) -> String {
    let mut metadata = json!({"redirect_uris": [REDIRECT], "token_endpoint_auth_method": "private_key_jwt"});
    metadata
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    let (status, answer) = register_client(bed, &metadata);
    assert_eq!(status, 201, "{answer}");
    assert_eq!(answer["token_endpoint_auth_method"], "private_key_jwt");
    answer["client_id"].as_str().unwrap().to_string()
}

const JWT_BEARER: &str = "urn:ietf:params:oauth:client-assertion-type:jwt-bearer";

fn signed_form<'a>(client: &'a str, code: &'a str, assertion: &'a str) -> Vec<(&'a str, &'a str)> {
    let mut pairs = code_form(client, code, VERIFIER);
    pairs.push(("client_assertion_type", JWT_BEARER));
    pairs.push(("client_assertion", assertion));
    pairs
}

/// OWASP ASVS 5.0.0 v5.0.0-10.4.16 in-process (over HTTP: `V10OAuth.spec.js`).
#[test]
fn a_client_with_a_key_signs_each_token_request() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let _ = ready(&bed);
    let (issuer, key) = (base(&bed), Key::ec());
    let client = key_client(&bed, &json!({"jwks": {"keys": [key.jwk()]}}));
    let code = consent(&bed, &client, ASK);
    let refused = |assertion: &str, why: &str| {
        let error = exchange_as(&bed, &signed_form(&client, &code, assertion), &[], &unfetched).unwrap_err();
        assert_eq!((error.status, error.error), (401, "invalid_client"), "{why}: {error:?}");
    };
    refused("", "no assertion");
    refused(&Key::ec().assertion(&client, &issuer), "another's key");
    refused(&key.assertion("someone-else", &issuer), "another client's");
    refused(&key.assertion(&client, "https://other.example.com"), "another server's");
    refused(&key.proof(&token_url(&issuer), None), "a DPoP proof is no assertion");
    let at = seconds();
    let claims = json!({"iss": client, "sub": client, "aud": issuer, "jti": "one", "exp": at + 60});
    for (name, value) in [
        ("exp", json!(at - 1)),
        ("exp", json!(at + 3600)),
        ("exp", Json::Null),
        ("nbf", json!(at + 300)),
        ("jti", Json::Null),
        ("aud", json!([issuer, "https://other.example.com"])),
    ] {
        let mut claims = claims.clone();
        claims[name] = value.clone();
        refused(&key.sign(&json!({"alg": "ES256"}), &claims), &format!("{name} {value}"));
    }
    // the control: none of these used up the code
    let assertion = key.assertion(&client, &issuer);
    let tokens = exchange_as(&bed, &signed_form(&client, &code, &assertion), &[], &unfetched).unwrap();
    // a refresh needs one too, and a new one
    let refresh = |assertion: &str| {
        let pairs = [
            ("grant_type", "refresh_token"),
            ("client_assertion_type", JWT_BEARER),
            ("client_assertion", assertion),
            ("refresh_token", tokens.refresh_token.as_str()),
        ];
        exchange_as(&bed, &pairs, &[], &unfetched)
    };
    let again = refresh(&assertion).unwrap_err();
    assert!(
        again.error == "invalid_client" && again.description.contains("used already"),
        "{again:?}"
    );
    // named by the assertion alone, for the token endpoint as its audience
    assert!(refresh(&key.assertion(&client, &token_url(&issuer))).is_ok());

    // a public client has no key to sign with
    let public = client_id(&bed);
    let code = consent(&bed, &public, ASK);
    let assertion = key.assertion(&public, &issuer);
    let error = exchange_as(&bed, &signed_form(&public, &code, &assertion), &[], &unfetched).unwrap_err();
    assert_eq!(error.error, "invalid_client");
}

#[test]
fn a_registration_with_a_key_names_a_public_one() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let refused = |more: Json| {
        let mut metadata = json!({"redirect_uris": [REDIRECT], "token_endpoint_auth_method": "private_key_jwt"});
        metadata
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let (status, answer) = register_client(&bed, &metadata);
        assert_eq!(
            (status, answer["error"].as_str()),
            (400, Some("invalid_client_metadata")),
            "{metadata}"
        );
    };
    let set = json!({"keys": [Key::ed().jwk()]});
    let mut private = Key::ed().jwk();
    private["d"] = json!("AAAA");
    refused(json!({}));
    refused(json!({"jwks": {"keys": []}}));
    refused(json!({"jwks": {"keys": [{"kty": "RSA", "n": "AQAB", "e": "AQAB"}]}}));
    refused(json!({"jwks": {"keys": [private]}}));
    refused(json!({"jwks": set, "jwks_uri": "https://app.example.com/keys.json"}));
    refused(json!({"jwks_uri": "http://app.example.com/keys.json"}));
    refused(json!({"jwks_uri": "https://127.0.0.1/keys.json"}));
    refused(json!({"jwks": set, "token_endpoint_auth_signing_alg": "RS256"}));
    refused(json!({"token_endpoint_auth_method": "client_secret_basic"}));
    key_client(&bed, &json!({"jwks": set}));
}

/// A key set at a `jwks_uri` is read when it is first needed, kept, and read again for a key it does not hold once it is
/// some minutes old; after a day the kept one is not used any more.
#[test]
fn keys_at_a_url_are_kept_and_read_again_when_they_changed() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let _ = ready(&bed);
    let (issuer, first, second) = (base(&bed), Key::ec(), Key::ed());
    let uri = "https://app.example.com/keys.json";
    let client = key_client(&bed, &json!({"jwks_uri": uri}));
    let fetches = std::cell::Cell::new(0);
    let ask = |key: &Key, set: Result<Json, String>| {
        let code = consent(&bed, &client, ASK);
        let assertion = key.assertion(&client, &issuer);
        exchange_as(&bed, &signed_form(&client, &code, &assertion), &[], &|asked| {
            assert_eq!(asked, uri);
            fetches.set(fetches.get() + 1);
            set.clone()
        })
        .map_err(|error| error.error)
    };
    let set = |key: &Key| Ok(json!({"keys": [key.jwk()]}));
    let read_at = |ago: i64| {
        let changed = bed
            .facade
            .find(CLIENT)
            .unwrap()
            .eq("mcpOAuthClientId", Value::string(&client));
        changed
            .disable_authz()
            .update_all([("jwksFetched".to_string(), stamp(now() - ago))])
            .unwrap();
    };
    assert!(ask(&first, set(&first)).is_ok());
    assert!(ask(&first, Err("not asked".to_string())).is_ok());
    assert_eq!(fetches.get(), 1, "kept");
    // the client's new key, a moment after its set was read: refused, with no fetch at whoever's wish
    assert_eq!(ask(&second, set(&second)).unwrap_err(), "invalid_client");
    assert_eq!(fetches.get(), 1);
    read_at(10 * 60_000);
    assert!(ask(&second, set(&second)).is_ok());
    assert_eq!(fetches.get(), 2);
    // the key it withdrew is out
    assert_eq!(ask(&first, set(&second)).unwrap_err(), "invalid_client");
    // a day old, and the set cannot be read: the kept one is not taken for good
    read_at(25 * 3_600_000);
    assert_eq!(ask(&second, Err("down".to_string())).unwrap_err(), "invalid_client");
    assert!(ask(&second, set(&second)).is_ok());
}

#[test]
fn the_settings_refuse_clients_with_no_key() {
    let bed = bed(r#"oauth-enabled="true" oauth-require-dpop="true" oauth-require-client-key="true""#);
    let _entered = bed.ctx.enter();
    let _ = ready(&bed);
    let (issuer, key) = (base(&bed), Key::ec());
    let settings = Settings::of(&bed.factory);
    assert_eq!(
        authorization_server(&issuer, &settings)["token_endpoint_auth_methods_supported"],
        json!(["private_key_jwt"])
    );
    assert_eq!(
        protected_resource(&issuer, &settings)["dpop_bound_access_tokens_required"],
        true
    );
    let (status, answer) = register_client(&bed, &json!({"redirect_uris": [REDIRECT]}));
    assert_eq!(
        (status, answer["error"].as_str()),
        (400, Some("invalid_client_metadata"))
    );
    let client = key_client(&bed, &json!({"jwks": {"keys": [key.jwk()]}}));
    let code = consent(&bed, &client, ASK);
    let assertion = key.assertion(&client, &issuer);
    let pairs = signed_form(&client, &code, &assertion);
    assert_eq!(
        exchange_as(&bed, &pairs, &[], &unfetched).unwrap_err().error,
        "invalid_dpop_proof"
    );
    let proof = key.proof(&token_url(&issuer), None);
    let tokens = exchange_as(&bed, &pairs, &[&proof], &unfetched).unwrap();
    let access = tokens.access_token.as_str();
    assert_eq!(
        listed(&bed, "DPoP", access, &key.proof(&resource_url(&issuer), Some(access))).0,
        200
    );
    // a grant from before the settings: its client is public and its tokens bound to no key
    let public = "PUBLIC_1";
    row(
        &bed.facade,
        CLIENT,
        &[
            ("mcpOAuthClientId", public),
            ("clientKeyHash", &super::super::clients::client_key_hash(public, false)),
            ("redirectUrisJson", &json!([REDIRECT]).to_string()),
        ],
    );
    assert!(check_authorize(&bed.facade, &issuer, &params(public), &settings).is_err());
    let proof = key.proof(&token_url(&issuer), None);
    let error = exchange_as(&bed, &code_form(public, "x", VERIFIER), &[&proof], &unfetched).unwrap_err();
    assert_eq!(error.error, "invalid_client");
    bed.facade
        .find(GRANT)
        .unwrap()
        .eq("mcpOAuthClientId", Value::string(&client))
        .disable_authz()
        .update_all([("dpopThumbprint".to_string(), Value::Null)])
        .unwrap();
    assert_eq!(listed(&bed, "Bearer", access, "").0, 401, "a token bound to no key");
}
