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

//! OAuth 2.1 of the MCP server on the in-memory database: the metadata, the registration and redirect URI rules, the
//! metadata document client's rules, PKCE and the code's single use (a reuse revokes the grant), refresh rotation (a
//! reuse revokes the grant), the resource binding, an `mcp` key taken at `/mcp` and refused by every other login, a
//! read-only grant's tool list and calls, and the 401's `WWW-Authenticate`. The consent page over HTTP is the proof
//! spec `framework/test/proofs/V10OAuth.spec.js`.

use std::collections::BTreeMap;

use serde_json::{json, Value as Json};

use super::*;
use crate::mcp::tests::{bed, meta, ready, request, row, rpc, url_caps, Bed, USER};
use crate::mcp::{Answer, HttpRequest, Origin};
use moqui_lib::object::to_plain_string;

#[path = "key_tests.rs"]
mod key_tests;

const ON: &str = r#"oauth-enabled="true""#;
const VERIFIER: &str = "a-verifier-of-at-least-forty-three-characters-0123456789";

fn base(bed: &Bed) -> String {
    crate::mcp::base_url(&bed.factory, &Origin::default())
}

fn post(path: &str, content_type: &str, body: &[u8]) -> HttpRequest {
    HttpRequest {
        method: "POST".to_string(),
        path: path.to_string(),
        headers: vec![("content-type".to_string(), content_type.to_string())],
        body: body.to_vec(),
        secure: true,
        client_ip: "127.0.0.1".to_string(),
        ..HttpRequest::default()
    }
}

fn json_of(reply: &Reply) -> Json {
    serde_json::from_str(&reply.body).unwrap_or(Json::Null)
}

fn header<'a>(reply: &'a Reply, name: &str) -> Option<&'a str> {
    reply
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Register a client with `metadata`: the status and the answer.
fn register_client(bed: &Bed, metadata: &Json) -> (u16, Json) {
    let reply = register(
        &bed.factory,
        &post(
            "/oauth/mcp/register",
            "application/json",
            metadata.to_string().as_bytes(),
        ),
    );
    (reply.status, json_of(&reply))
}

const REDIRECT: &str = "https://claude.ai/api/mcp/auth_callback";

fn client_id(bed: &Bed) -> String {
    let (status, answer) = register_client(
        bed,
        &json!({"client_name": "Claude", "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "none"}),
    );
    assert_eq!(status, 201, "{answer}");
    answer["client_id"].as_str().unwrap().to_string()
}

fn params(client_id: &str) -> AuthorizeParams {
    AuthorizeParams {
        response_type: "code".to_string(),
        client_id: client_id.to_string(),
        redirect_uri: REDIRECT.to_string(),
        code_challenge: challenge_of(VERIFIER),
        code_challenge_method: "S256".to_string(),
        state: "st-1".to_string(),
        resource: String::new(),
        scope: "mcp".to_string(),
        dpop_jkt: String::new(),
    }
}

/// A consent of `USER` at `access`: the code.
fn consent(bed: &Bed, client_id: &str, access: &str) -> String {
    let settings = Settings::of(&bed.factory);
    let checked = check_authorize(&bed.facade, &base(bed), &params(client_id), &settings).unwrap();
    issue_code(&bed.facade, USER, &checked, access, settings.code_seconds).unwrap()
}

fn form(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect()
}

/// The settings of a server for `registration`, else as shipped.
fn settings(registration: Registration) -> Settings {
    Settings {
        access_minutes: 60,
        refresh_days: 30,
        code_seconds: 60,
        registration,
        redirect_hosts: vec!["claude.ai".to_string()],
        require_dpop: false,
        require_client_key: false,
    }
}

fn exchange_form(bed: &Bed, pairs: &[(&str, &str)]) -> Result<Tokens, OAuthError> {
    let nothing = |url: &str| -> Result<Json, String> { panic!("{url} was fetched") };
    exchange(
        &bed.facade,
        &base(bed),
        &Settings::of(&bed.factory),
        &form(pairs),
        &[],
        &nothing,
    )
}

fn code_form<'a>(client_id: &'a str, code: &'a str, verifier: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("grant_type", "authorization_code"),
        ("client_id", client_id),
        ("code", code),
        ("redirect_uri", REDIRECT),
        ("code_verifier", verifier),
    ]
}

fn grant_row(bed: &Bed, client_id: &str) -> EntityValue {
    bed.facade
        .find(GRANT)
        .unwrap()
        .eq("mcpOAuthClientId", Value::string(client_id))
        .disable_authz()
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap()
}

fn tools_list(bed: &Bed, key: &str) -> (u16, Json) {
    rpc(bed, key, "tools/list", json!({"_meta": meta(json!({}))}))
}

#[test]
fn the_metadata_names_the_endpoints_and_is_served_only_with_oauth_on() {
    let resource = protected_resource("https://erp.example.com", &settings(Registration::Open));
    assert_eq!(resource["resource"], "https://erp.example.com/mcp");
    assert_eq!(resource["authorization_servers"], json!(["https://erp.example.com"]));
    assert_eq!(resource["scopes_supported"], json!(["mcp"]));
    assert_eq!(resource["bearer_methods_supported"], json!(["header"]));
    let server = authorization_server("https://erp.example.com", &settings(Registration::Open));
    assert_eq!(server["issuer"], "https://erp.example.com");
    assert_eq!(
        server["authorization_endpoint"],
        "https://erp.example.com/oauth/mcp/authorize"
    );
    assert_eq!(server["token_endpoint"], "https://erp.example.com/oauth/mcp/token");
    assert_eq!(
        server["registration_endpoint"],
        "https://erp.example.com/oauth/mcp/register"
    );
    assert_eq!(server["code_challenge_methods_supported"], json!(["S256"]));
    assert_eq!(
        server["token_endpoint_auth_methods_supported"],
        json!(["none", "private_key_jwt"])
    );
    assert_eq!(
        server["grant_types_supported"],
        json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(server["client_id_metadata_document_supported"], true);
    let cimd = authorization_server("https://erp.example.com", &settings(Registration::CimdOnly));
    assert!(cimd.get("registration_endpoint").is_none() && cimd["client_id_metadata_document_supported"] == true);
    let off = authorization_server("https://erp.example.com", &settings(Registration::Off));
    assert!(off.get("registration_endpoint").is_none() && off.get("client_id_metadata_document_supported").is_none());

    let bed_off = bed("");
    {
        let _entered = bed_off.ctx.enter();
        for path in [
            "/.well-known/oauth-protected-resource",
            "/.well-known/oauth-authorization-server",
        ] {
            assert_eq!(
                document(&bed_off.factory, path, &Origin::default()).status,
                404,
                "{path}"
            );
        }
        assert_eq!(register_client(&bed_off, &json!({"redirect_uris": [REDIRECT]})).0, 404);
    }
    let bed_on = bed(ON);
    let _entered = bed_on.ctx.enter();
    let base = base(&bed_on);
    let served = document(
        &bed_on.factory,
        "/.well-known/oauth-protected-resource/mcp",
        &Origin::default(),
    );
    assert_eq!(served.status, 200);
    assert_eq!(json_of(&served)["resource"], json!(format!("{base}/mcp")));
    assert_eq!(header(&served, "access-control-allow-origin"), Some("*"));
    let served = document(
        &bed_on.factory,
        "/.well-known/oauth-authorization-server",
        &Origin::default(),
    );
    assert_eq!(json_of(&served)["issuer"], json!(base));
}

#[test]
fn a_redirect_uri_is_loopback_or_https_to_an_allowed_host() {
    let claude = vec!["claude.ai".to_string()];
    for (uri, hosts) in [
        (REDIRECT, &claude),
        ("http://127.0.0.1:33418/callback", &claude),
        ("http://[::1]:8080/cb", &claude),
        ("http://localhost:6274/oauth/callback", &claude),
        // loopback is always taken, whatever the hosts
        ("http://127.0.0.1:1/cb", &Vec::new()),
        ("https://localhost:8443/cb", &Vec::new()),
    ] {
        assert_eq!(check_redirect(uri, hosts), Ok(()), "{uri}");
    }
    for (uri, hosts) in [
        ("https://app.example.com/cb?x=1", &claude),
        ("http://claude.ai/cb", &claude),
        (REDIRECT, &Vec::new()),
        ("https://user:pw@claude.ai/cb", &claude),
        ("https://claude.ai/cb#frag", &claude),
        ("https://claude.ai/c b", &claude),
        ("cursor://callback", &claude),
        ("javascript:alert(1)", &claude),
        ("/relative", &claude),
        ("", &claude),
    ] {
        assert!(check_redirect(uri, hosts).is_err(), "{uri}");
    }
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    assert_eq!(
        Settings::of(&bed.factory).redirect_hosts,
        vec!["claude.ai".to_string()],
        "claude.ai by default"
    );
}

#[test]
fn registration_takes_public_clients_with_checked_redirect_uris() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let long_name = "N".repeat(300);
    let (status, answer) = register_client(
        &bed,
        &json!({"client_name": long_name, "redirect_uris": [REDIRECT, REDIRECT]}),
    );
    assert_eq!(status, 201, "{answer}");
    assert_eq!(answer["token_endpoint_auth_method"], "none");
    assert_eq!(answer["redirect_uris"], json!([REDIRECT]));
    assert_eq!(answer["client_name"].as_str().map(str::len), Some(100));
    // a name in letters of any script is kept as it is written
    let (status, answer) = register_client(
        &bed,
        &json!({"client_name": "Café  نص 工具", "redirect_uris": [REDIRECT]}),
    );
    assert_eq!(status, 201, "{answer}");
    assert_eq!(answer["client_name"], "Café نص 工具");
    for (metadata, error) in [
        (
            json!({"redirect_uris": ["http://app.example.com/cb"]}),
            "invalid_redirect_uri",
        ),
        (json!({"redirect_uris": []}), "invalid_redirect_uri"),
        (json!({}), "invalid_redirect_uri"),
        (
            json!({"redirect_uris": [REDIRECT], "token_endpoint_auth_method": "client_secret_basic"}),
            "invalid_client_metadata",
        ),
        (
            json!({"redirect_uris": [REDIRECT], "grant_types": ["client_credentials"]}),
            "invalid_client_metadata",
        ),
        (json!([REDIRECT]), "invalid_client_metadata"),
    ] {
        let (status, answer) = register_client(&bed, &metadata);
        assert_eq!(
            (status, answer["error"].as_str()),
            (400, Some(error)),
            "{metadata}: {answer}"
        );
    }
    let wrong_type = register(&bed.factory, &post("/oauth/mcp/register", "text/plain", b"{}"));
    assert_eq!(wrong_type.status, 400);
}

#[test]
fn registration_is_refused_when_off_or_metadata_documents_only() {
    for setting in ["off", "cimd-only"] {
        let bed = bed(&format!(r#"{ON} oauth-registration="{setting}""#));
        let _entered = bed.ctx.enter();
        let (status, answer) = register_client(&bed, &json!({"redirect_uris": [REDIRECT]}));
        assert_eq!(
            (status, answer["error"].as_str()),
            (403, Some("access_denied")),
            "{setting}"
        );
    }
    let bed = bed(&format!(r#"{ON} oauth-redirect-hosts="claude.ai""#));
    let _entered = bed.ctx.enter();
    assert_eq!(register_client(&bed, &json!({"redirect_uris": [REDIRECT]})).0, 201);
    let (status, answer) = register_client(&bed, &json!({"redirect_uris": ["https://other.example.com/cb"]}));
    assert_eq!((status, answer["error"].as_str()), (400, Some("invalid_redirect_uri")));
}

#[test]
fn a_metadata_document_client_names_itself_and_is_kept_a_day() {
    let url = "https://app.example.com/oauth/client.json";
    let document = json!({"client_id": url, "client_name": "Example", "redirect_uris": [REDIRECT]});
    let claude = settings(Registration::Open);
    let client = cimd_client(url, &document, &claude).unwrap();
    assert!(client.cimd && client.name == "Example" && client.redirect_uris == vec![REDIRECT.to_string()]);
    let mut other = document.clone();
    other["client_id"] = json!("https://app.example.com/other.json");
    assert!(
        cimd_client(url, &other, &claude).is_err(),
        "its client_id must be its own URL"
    );
    let mut secret = document.clone();
    secret["token_endpoint_auth_method"] = json!("private_key_jwt");
    assert!(cimd_client(url, &secret, &claude).is_err());
    let mut redirect = document.clone();
    redirect["redirect_uris"] = json!(["http://app.example.com/cb"]);
    assert!(cimd_client(url, &redirect, &claude).is_err());
    for refused in [
        "http://app.example.com/client.json",
        "https://app.example.com",
        "https://127.0.0.1/client.json",
        "https://localhost/client.json",
        "https://x.localhost/client.json",
    ] {
        assert!(check_cimd_url(refused).is_err(), "{refused}");
    }

    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    // a document fetched within the day is read from its row, not fetched again
    let now = moqui_core::user::now_millis().to_string();
    row(
        &bed.facade,
        CLIENT,
        &[
            ("mcpOAuthClientId", "CIMD_1"),
            ("clientIdUrl", url),
            ("clientKeyHash", &super::clients::client_key_hash(url, true)),
            ("clientName", "Example"),
            ("redirectUrisJson", &json!([REDIRECT]).to_string()),
            ("metadataFetched", &now),
            ("createdDate", &now),
        ],
    );
    let settings = Settings::of(&bed.factory);
    let found = client_of(&bed.facade, url, &settings).unwrap();
    assert_eq!(found, client);
    // a loopback document is never fetched
    assert!(client_of(&bed.facade, "https://127.0.0.1/c.json", &settings).is_err());
    // a registered client's id is not a metadata document's row
    assert!(client_of(&bed.facade, "CIMD_1", &settings).is_err());
}

/// A metadata document is fetched (here by a fixture: the real fetch takes public https addresses only, so no
/// loopback server can stand in for it) once a day, kept on one row by its URL's hash, and a second first fetch that
/// lost a race updates the row the first made.
#[test]
fn a_metadata_document_is_kept_on_one_row_by_its_hash() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let url = "https://tool.example.com/client-metadata.json";
    let document = json!({"client_id": url, "client_name": "Tool", "redirect_uris": ["http://127.0.0.1:9/cb"]});
    let settings = Settings::of(&bed.factory);
    let fetched = super::clients::client_of_with(&bed.facade, url, &settings, false, &|asked| {
        assert_eq!(asked, url);
        Ok(document.clone())
    })
    .unwrap();
    assert!(fetched.cimd && fetched.name == "Tool");
    // fresh: from the row, not fetched again
    let again =
        super::clients::client_of_with(&bed.facade, url, &settings, false, &|_| panic!("fetched again")).unwrap();
    assert_eq!(again, fetched);
    // a second first fetch (it read no row before the first kept one): the unique hash sends it to the same row
    let mut renamed = document.clone();
    renamed["client_name"] = json!("Tool 2");
    let client = cimd_client(url, &renamed, &settings).unwrap();
    super::clients::keep_cimd(&bed.facade, None, &client, &renamed).unwrap();
    let rows = bed
        .facade
        .find(CLIENT)
        .unwrap()
        .eq("clientIdUrl", Value::string(url))
        .disable_authz()
        .list()
        .unwrap();
    assert_eq!(rows.values().len(), 1, "one row");
    assert_eq!(text_of(&rows.values()[0], "clientName").as_deref(), Some("Tool 2"));
}

#[test]
fn the_authorization_request_is_checked_before_and_after_the_redirect_uri() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let client = client_id(&bed);
    let base = base(&bed);
    let settings = Settings::of(&bed.factory);
    let check = |params: &AuthorizeParams| check_authorize(&bed.facade, &base, params, &settings);
    assert!(check(&params(&client)).is_ok());
    // shown on the page: an unknown client, a redirect URI it did not register
    let mut unknown = params(&client);
    unknown.client_id = "nobody".to_string();
    assert!(matches!(check(&unknown), Err(Refusal::Page(_))));
    let mut elsewhere = params(&client);
    elsewhere.redirect_uri = "https://claude.ai/api/mcp/auth_callback/x".to_string();
    assert!(matches!(check(&elsewhere), Err(Refusal::Page(_))));
    // sent back: no PKCE, plain PKCE, another response type, another resource, another scope
    for (change, error) in [
        (
            &(|p: &mut AuthorizeParams| p.code_challenge.clear()) as &dyn Fn(&mut AuthorizeParams),
            "invalid_request",
        ),
        (
            &|p: &mut AuthorizeParams| p.code_challenge_method = "plain".to_string(),
            "invalid_request",
        ),
        (
            &|p: &mut AuthorizeParams| p.response_type = "token".to_string(),
            "unsupported_response_type",
        ),
        (
            &|p: &mut AuthorizeParams| p.resource = "https://other.example.com/mcp".to_string(),
            "invalid_target",
        ),
        (
            &|p: &mut AuthorizeParams| p.scope = "mcp admin".to_string(),
            "invalid_scope",
        ),
    ] {
        let mut changed = params(&client);
        change(&mut changed);
        match check(&changed) {
            Err(
                refusal @ Refusal::Redirect {
                    error: got, verified, ..
                },
            ) => {
                assert_eq!(got, error);
                assert!(!verified, "a registered client's refusal is shown, not redirected");
                let location = refusal_location(&base, &refusal).unwrap();
                assert!(
                    location.starts_with(REDIRECT) && location.contains("state=st-1"),
                    "{location}"
                );
            }
            other => panic!("{error}: {other:?}"),
        }
    }
    // the resource, when named, is this server's endpoint
    let mut named = params(&client);
    named.resource = format!("{base}/mcp");
    assert!(check(&named).is_ok());
}

#[test]
fn a_code_is_used_once_with_its_verifier_and_a_reuse_revokes_the_grant() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (_, _) = ready(&bed);
    let client = client_id(&bed);
    // a wrong verifier: refused, and the code is spent
    let code = consent(&bed, &client, ASK);
    let wrong = "another-verifier-of-at-least-forty-three-characters-xyz";
    let refused = exchange_form(&bed, &code_form(&client, &code, wrong)).unwrap_err();
    assert_eq!(refused.error, "invalid_grant");
    let again = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap_err();
    assert_eq!(again.error, "invalid_grant", "{again:?}");
    // another client, a missing verifier
    let code = consent(&bed, &client, ASK);
    assert_eq!(
        exchange_form(&bed, &code_form("someone-else", &code, VERIFIER))
            .unwrap_err()
            .error,
        "invalid_grant"
    );
    let code = consent(&bed, &client, ASK);
    assert_eq!(
        exchange_form(&bed, &code_form(&client, &code, "")).unwrap_err().error,
        "invalid_request"
    );
    // the right one: tokens; the same code again revokes the grant and ends its access token
    let code = consent(&bed, &client, ASK);
    let tokens = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    assert_eq!(tokens.expires_in, 3600);
    assert_eq!(
        tools_list(&bed, &tokens.access_token).0,
        200,
        "the access token signs in at /mcp"
    );
    let reused = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap_err();
    assert_eq!(reused.error, "invalid_grant");
    let (status, _) = tools_list(&bed, &tokens.access_token);
    assert_eq!(status, 401, "the grant's access token ended");
    let refresh = exchange_form(
        &bed,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &tokens.refresh_token),
        ],
    );
    assert_eq!(refresh.unwrap_err().error, "invalid_grant");
    // an unknown grant type, a missing client
    assert_eq!(
        exchange_form(&bed, &[("grant_type", "password"), ("client_id", &client)])
            .unwrap_err()
            .error,
        "unsupported_grant_type"
    );
    assert_eq!(
        exchange_form(&bed, &[("grant_type", "authorization_code")])
            .unwrap_err()
            .error,
        "invalid_client"
    );
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-10.4.3 (docs/security/proofs/V10-OAuth-and-OIDC.md), in-process: an
/// authorization code of the MCP server's OAuth ends with `mcp@oauth-code-seconds`, one minute by default, and a conf that
/// asks for more than ten minutes gets the default, not what it asks. The code's end is moved into the past to stand for
/// the wait; the same code with its end ahead is exchanged.
#[test]
fn a_code_ends_after_a_minute_and_no_setting_makes_it_live_past_ten() {
    let millis_of = |bed: &Bed, client: &str| {
        let row = grant_row(bed, client);
        row.get("codeExpireDate")
            .and_then(moqui_core::user::value_millis)
            .expect("the code's end")
    };
    for (seconds, lives) in [("", 60), ("600", 600), ("601", 60), ("86400", 60), ("0", 60)] {
        let bed = bed(&format!(r#"{ON} oauth-code-seconds="{seconds}""#));
        let _entered = bed.ctx.enter();
        let (_, _) = ready(&bed);
        let client = client_id(&bed);
        let before = moqui_core::user::now_millis();
        let code = consent(&bed, &client, ASK);
        let ends = millis_of(&bed, &client);
        let after = moqui_core::user::now_millis();
        assert!(
            (before + lives * 1000..=after + lives * 1000).contains(&ends),
            "{seconds:?}: {} s",
            (ends - before) / 1000
        );
        if seconds.is_empty() {
            let _authz = bed.ctx.disable_authz();
            bed.facade
                .find(GRANT)
                .unwrap()
                .update_all([(
                    "codeExpireDate".to_string(),
                    moqui_core::user::stamp_value(before - 1000),
                )])
                .unwrap();
            let late = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap_err();
            assert_eq!(late.error, "invalid_grant");
            assert_eq!(late.description, "the code expired");
            let code = consent(&bed, &client, ASK);
            assert!(exchange_form(&bed, &code_form(&client, &code, VERIFIER)).is_ok());
        }
    }
}

#[test]
fn a_refresh_token_rotates_and_a_reuse_revokes_the_grant() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (_, _) = ready(&bed);
    let client = client_id(&bed);
    let code = consent(&bed, &client, ASK);
    let first = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    let refresh = |token: &str| {
        exchange_form(
            &bed,
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &client),
                ("refresh_token", token),
            ],
        )
    };
    let second = refresh(&first.refresh_token).unwrap();
    assert_ne!(second.refresh_token, first.refresh_token);
    assert_ne!(second.access_token, first.access_token);
    assert_eq!(tools_list(&bed, &second.access_token).0, 200);
    assert_eq!(
        tools_list(&bed, &first.access_token).0,
        401,
        "the replaced access token ended"
    );
    let ends = grant_row(&bed, &client).get("refreshExpireDate").cloned();
    let third = refresh(&second.refresh_token).unwrap();
    assert_eq!(
        grant_row(&bed, &client).get("refreshExpireDate").cloned(),
        ends,
        "a refresh does not move the grant's end"
    );
    // the second refresh token again: one of its holders is not the client
    assert_eq!(refresh(&second.refresh_token).unwrap_err().error, "invalid_grant");
    assert!(grant_row(&bed, &client)
        .get("revokedDate")
        .is_some_and(|value| !value.is_null()));
    assert_eq!(refresh(&third.refresh_token).unwrap_err().error, "invalid_grant");
    assert_eq!(tools_list(&bed, &third.access_token).0, 401);
    // the resource, when sent, is this server's endpoint
    let code = consent(&bed, &client, ASK);
    let mut pairs = code_form(&client, &code, VERIFIER);
    pairs.push(("resource", "https://other.example.com/mcp"));
    assert_eq!(exchange_form(&bed, &pairs).unwrap_err().error, "invalid_target");
}

#[test]
fn an_mcp_key_signs_in_at_mcp_alone_and_a_read_only_grant_sees_no_writes() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (account_key, _) = ready(&bed);
    let client = client_id(&bed);
    let code = consent(&bed, &client, READ_ONLY);
    let tokens = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    // every other login refuses it: the account's (the REST API, the web), A2A's, the gateway's
    assert!(moqui_core::user::login_user_key(&tokens.access_token).is_err());
    assert!(moqui_core::user::login_user_key_for(&tokens.access_token, "gateway").is_err());
    let a2a = crate::a2a::log_in(
        &bed.factory,
        &request(&tokens.access_token, &json!({}), &[]),
        true,
        true,
        None,
    );
    assert_eq!(a2a, crate::a2a::Login::Invalid);
    let _ = moqui_core::user::logout();
    // read only: no tool that may change data is listed, and one is refused
    let names = |key: &str| -> Vec<String> {
        let (status, answer) = tools_list(&bed, key);
        assert_eq!(status, 200, "{answer}");
        answer["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_string))
            .collect()
    };
    let all = names(&account_key);
    let read = names(&tokens.access_token);
    assert!(all.contains(&"enum_update".to_string()) && all.contains(&"enum_find".to_string()));
    assert!(read.contains(&"enum_find".to_string()), "{read:?}");
    assert!(
        !read.contains(&"enum_update".to_string()) && !read.contains(&"screen".to_string()),
        "{read:?}"
    );
    let (status, answer) = rpc(
        &bed,
        &tokens.access_token,
        "tools/call",
        json!({"name": "enum_update", "arguments": {"enumId": "MCP_E1", "description": "New"},
            "_meta": meta(url_caps())}),
    );
    assert_eq!(status, 200);
    assert!(
        answer["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("read-only")),
        "{answer}"
    );
    // revoked from the user's devices: the grant ends with the key
    let hash = moqui_core::user::hash_login_key(&tokens.access_token).unwrap();
    revoke_grant(
        &bed.facade,
        &text_of(&grant_row(&bed, &client), "mcpOAuthGrantId").unwrap(),
    );
    assert_eq!(grant_of_key(&bed.facade, &hash).unwrap(), None);
    assert_eq!(tools_list(&bed, &tokens.access_token).0, 401);
}

#[test]
fn a_401_names_the_resource_metadata_only_with_oauth_on() {
    let challenge = |bed: &Bed, key: &str| -> String {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"_meta": meta(json!({}))}});
        let mut sent = request(key, &body, &[]);
        if key.is_empty() {
            sent.headers.retain(|(name, _)| name != "authorization");
        }
        let Answer::Reply(reply) = crate::mcp::serve(&bed.factory, &sent) else {
            panic!("a 401 is a reply");
        };
        assert_eq!(reply.status, 401);
        header(&reply, "www-authenticate").unwrap_or_default().to_string()
    };
    let off = bed("");
    {
        let _entered = off.ctx.enter();
        let none = challenge(&off, "");
        assert!(
            !none.contains("resource_metadata") && none.contains("Basic realm"),
            "{none}"
        );
        assert!(challenge(&off, "not-a-key").contains("error=\"invalid_token\""));
    }
    let on = bed(ON);
    let _entered = on.ctx.enter();
    let base = base(&on);
    let none = challenge(&on, "");
    assert!(
        none.contains(&format!(
            "resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\""
        )),
        "{none}"
    );
    assert!(
        !none.contains("invalid_token") && none.contains("Basic realm=\"mcp\""),
        "{none}"
    );
    let invalid = challenge(&on, "not-a-key");
    assert!(
        invalid.contains("error=\"invalid_token\"") && invalid.contains("resource_metadata"),
        "{invalid}"
    );
}

#[test]
fn the_token_endpoint_takes_a_form_over_tls_only() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (_, _) = ready(&bed);
    let client = client_id(&bed);
    let code = consent(&bed, &client, ASK);
    let body: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(code_form(&client, &code, VERIFIER))
        .finish();
    let mut plain = post("/oauth/mcp/token", "application/x-www-form-urlencoded", body.as_bytes());
    plain.secure = false;
    let refused = token(&bed.factory, &plain);
    assert_eq!(
        (refused.status, json_of(&refused)["error"].as_str()),
        (400, Some("invalid_request"))
    );
    let answered = token(
        &bed.factory,
        &post("/oauth/mcp/token", "application/x-www-form-urlencoded", body.as_bytes()),
    );
    let tokens = json_of(&answered);
    assert_eq!(answered.status, 200, "{tokens}");
    assert_eq!(tokens["token_type"], "Bearer");
    assert_eq!(tokens["scope"], "mcp");
    assert!(tokens["access_token"].is_string() && tokens["refresh_token"].is_string());
    assert_eq!(header(&answered, "cache-control"), Some("no-store"));
    assert_eq!(header(&answered, "access-control-allow-origin"), Some("*"));
    let options = token(
        &bed.factory,
        &HttpRequest {
            method: "OPTIONS".to_string(),
            ..HttpRequest::default()
        },
    );
    assert_eq!(options.status, 204);
}

#[test]
fn the_upkeep_removes_unused_clients_and_ended_grants_after_a_day() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (_, _) = ready(&bed);
    let used = client_id(&bed);
    let unused = client_id(&bed);
    let code = consent(&bed, &used, ASK);
    exchange_form(&bed, &code_form(&used, &code, VERIFIER)).unwrap();
    let now = moqui_core::user::now_millis();
    assert_eq!(clean(&bed.facade, now).unwrap(), (0, 0), "nothing is a day old");
    let (_, clients) = clean(&bed.facade, now + 25 * 3_600_000).unwrap();
    assert_eq!(clients, 1, "the client no grant uses");
    let exists = |id: &str| {
        bed.facade
            .find(CLIENT)
            .unwrap()
            .eq("mcpOAuthClientId", Value::string(id))
            .disable_authz()
            .count()
            .unwrap()
            > 0
    };
    assert!(exists(&used) && !exists(&unused));
    revoke_grant(
        &bed.facade,
        &text_of(&grant_row(&bed, &used), "mcpOAuthGrantId").unwrap(),
    );
    let (grants, clients) = clean(&bed.facade, now + 49 * 3_600_000).unwrap();
    assert_eq!((grants, clients), (1, 1));
}

#[test]
fn any_refresh_token_of_a_grant_but_its_current_one_revokes_the_grant() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (_, _) = ready(&bed);
    let client = client_id(&bed);
    let refresh = |token: &str| {
        exchange_form(
            &bed,
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &client),
                ("refresh_token", token),
            ],
        )
    };
    let code = consent(&bed, &client, ASK);
    let first = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    let grant_id = text_of(&grant_row(&bed, &client), "mcpOAuthGrantId").unwrap();
    assert!(
        first.refresh_token.starts_with(&format!("{grant_id}.")),
        "the token names its grant"
    );
    let second = refresh(&first.refresh_token).unwrap();
    let third = refresh(&second.refresh_token).unwrap();
    // two generations back
    assert_eq!(refresh(&first.refresh_token).unwrap_err().error, "invalid_grant");
    assert_eq!(
        refresh(&third.refresh_token).unwrap_err().error,
        "invalid_grant",
        "the grant is revoked"
    );
    // a made-up token of an unknown grant revokes nothing and is refused
    assert_eq!(refresh("nogrant.abc").unwrap_err().error, "invalid_grant");
    assert_eq!(refresh("nodot").unwrap_err().error, "invalid_grant");

    // a second use racing the first: its rotation finds the token gone, and that is a reuse as any other
    let code = consent(&bed, &client, ASK);
    let tokens = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    let (grant_id, _) = tokens.refresh_token.split_once('.').unwrap();
    let presented = moqui_core::user::single_use_hash(&tokens.refresh_token).unwrap();
    let now = moqui_core::user::now_millis();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    assert!(super::token::rotate(&bed.facade, grant_id, &presented, "next-1", "key-1", Value::Null, now).unwrap());
    let lost = super::token::rotate(&bed.facade, grant_id, &presented, "next-2", "key-2", Value::Null, now).unwrap();
    assert!(!lost, "the second rotation from the same token finds it gone");
    let refused = super::token::after_rotation(&bed.facade, grant_id, lost, "key-2").unwrap_err();
    assert_eq!(refused.error, "invalid_grant");
    let grant = bed
        .facade
        .find(GRANT)
        .unwrap()
        .eq("mcpOAuthGrantId", Value::string(grant_id))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap();
    assert!(grant.get("revokedDate").is_some_and(|value| !value.is_null()));
}

/// The device list's revoke, by the key it listed, after a refresh replaced that key: the grant still ends.
#[test]
fn a_device_revoke_by_a_key_a_refresh_replaced_still_ends_the_grant() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (_, _) = ready(&bed);
    let client = client_id(&bed);
    let code = consent(&bed, &client, ASK);
    let tokens = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    let service = |name: &str, parameters: &[(&str, Value)]| {
        moqui_core::user::internal_login_user(USER).unwrap();
        let parameters: BTreeMap<String, Value> = parameters
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect();
        let out = moqui_core::service::sync(&format!("org.moqui.impl.UserServices.{name}"), &parameters).unwrap();
        let errors = ExecutionContext::with_current(|ec| {
            let text = ec.message().errors().join("\n");
            ec.message().clear_errors();
            text
        })
        .unwrap_or_default();
        moqui_core::user::logout().unwrap();
        assert!(errors.is_empty(), "{name}: {errors}");
        out
    };
    let listed = service("get#UserDeviceKeys", &[]);
    let Some(Value::List(devices)) = listed.get("deviceList") else {
        panic!("no device list: {listed:?}");
    };
    let device = devices
        .iter()
        .find_map(|device| match device {
            Value::Map(map) if map.get("deviceName").map(to_plain_string).as_deref() == Some("Claude (MCP)") => {
                Some(map.clone())
            }
            _ => None,
        })
        .expect("the connection is listed");
    let grant_id = text_of(&grant_row(&bed, &client), "mcpOAuthGrantId").unwrap();
    assert_eq!(
        device.get("grantId").map(to_plain_string).as_deref(),
        Some(grant_id.as_str())
    );
    // the client refreshes before the user clicks
    let refreshed = exchange_form(
        &bed,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &tokens.refresh_token),
        ],
    )
    .unwrap();
    let listed_key = device.get("loginKey").cloned().unwrap();
    service("revoke#UserDeviceKey", &[("loginKey", listed_key)]);
    assert!(grant_row(&bed, &client)
        .get("revokedDate")
        .is_some_and(|value| !value.is_null()));
    assert_eq!(
        tools_list(&bed, &refreshed.access_token).0,
        401,
        "the newest access token ended too"
    );
    let again = exchange_form(
        &bed,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &refreshed.refresh_token),
        ],
    );
    assert_eq!(again.unwrap_err().error, "invalid_grant");
}

#[test]
fn registration_is_limited_per_address_and_refused_when_it_cannot_be_counted() {
    let bed = crate::mcp::tests::bed_with(
        ON,
        r#"<artifact-execution-facade><artifact-execution type="AT_LLM" authz-enabled="true" tarpit-enabled="true"/>
            </artifact-execution-facade>"#,
    );
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        "moqui.security.ArtifactGroup",
        &[("artifactGroupId", "McpOAuthRegistrations")],
    );
    row(
        &bed.facade,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", "McpOAuthRegistrations"),
            ("artifactName", "oauth:mcp/.*"),
            ("nameIsPattern", "Y"),
            ("artifactTypeEnumId", "AT_LLM"),
        ],
    );
    row(
        &bed.facade,
        "moqui.security.ArtifactTarpit",
        &[
            ("userGroupId", "ALL_USERS"),
            ("artifactGroupId", "McpOAuthRegistrations"),
            ("maxHitsCount", "20"),
            ("maxHitsDuration", "3600"),
            ("tarpitDuration", "3600"),
        ],
    );
    let metadata = json!({"client_name": "Claude", "redirect_uris": [REDIRECT]});
    for n in 0..20 {
        assert_eq!(register_client(&bed, &metadata).0, 201, "registration {n}");
    }
    // the hit past the limit locks the address (the tarpit's rule), so the next is refused
    let past: Vec<u16> = (0..2).map(|_| register_client(&bed, &metadata).0).collect();
    assert!(past.contains(&429), "past 20 in the hour: {past:?}");
    // another address has its own count
    let other = register(
        &bed.factory,
        &HttpRequest {
            client_ip: "203.0.113.9".to_string(),
            ..post(
                "/oauth/mcp/register",
                "application/json",
                metadata.to_string().as_bytes(),
            )
        },
    );
    assert_eq!(other.status, 201);
}

#[test]
fn a_refresh_for_an_account_that_may_not_sign_in_revokes_the_grant() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (_, _) = ready(&bed);
    let client = client_id(&bed);
    let code = consent(&bed, &client, ASK);
    let tokens = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find("moqui.security.UserAccount")
            .unwrap()
            .eq("userId", Value::string(USER))
            .update_all([("disabled".to_string(), Value::string("Y"))])
            .unwrap();
    }
    let refused = exchange_form(
        &bed,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &tokens.refresh_token),
        ],
    )
    .unwrap_err();
    assert_eq!(refused.error, "invalid_grant");
    assert!(grant_row(&bed, &client)
        .get("revokedDate")
        .is_some_and(|value| !value.is_null()));
}

#[test]
fn a_read_only_grant_runs_read_services_through_run_tool_and_no_write() {
    let bed = bed(&format!(r#"{ON} max-direct-tools="2""#));
    let _entered = bed.ctx.enter();
    let (_, _) = ready(&bed);
    let client = client_id(&bed);
    let code = consent(&bed, &client, READ_ONLY);
    let tokens = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    let (_, listed) = tools_list(&bed, &tokens.access_token);
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(names.contains(&"run_tool"), "{names:?}");
    let run = |name: &str, parameters: Json| {
        rpc(
            &bed,
            &tokens.access_token,
            "tools/call",
            json!({"name": "run_tool", "arguments": {"name": name, "parameters": parameters},
                "_meta": meta(url_caps())}),
        )
        .1
    };
    let found = run("enum_find", json!({"enumTypeId": "McpType"}));
    assert_eq!(found["result"]["isError"], false, "{found}");
    let refused = run("enum_update", json!({"enumId": "MCP_E1", "description": "New"}));
    assert!(
        refused["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("read-only")),
        "{refused}"
    );
}

#[test]
fn oauth_is_off_when_the_public_url_has_a_path() {
    {
        let rooted = bed(&format!(r#"{ON} public-url="https://erp.example.com""#));
        assert!(enabled(&rooted.factory));
    }
    let pathed = bed(&format!(r#"{ON} public-url="https://erp.example.com/moqui""#));
    assert!(!enabled(&pathed.factory));
}

// ---- the consent page, through its services as the screen calls them ----

const PASSWORD: &str = "Secret1!";

/// A user with a password (and the MCP permissions unless `agent_use` is false), signed in by an internal login: no
/// recent sign-in, as a session signed in long ago.
fn password_user(bed: &Bed, username: &str, agent_use: bool) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let hashed = moqui_core::user::hash_password(PASSWORD).unwrap();
    row(
        &bed.facade,
        "moqui.security.UserAccount",
        &[
            ("userId", username),
            ("username", username),
            ("currentPassword", &hashed),
            ("passwordHashType", "argon2"),
        ],
    );
    crate::mcp::tests::grant(bed, username, "McpServerUse");
    if agent_use {
        crate::mcp::tests::grant(bed, username, "AgentUse");
    }
}

/// Call a consent service with the web slot in place: the status, the `Location` and the page.
fn page(name: &str, parameters: &[(&str, &str)]) -> (u16, Option<String>, String) {
    let map: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), Value::string(*value)))
        .collect();
    let _web = moqui_core::web::install(map.clone());
    let called = moqui_core::service::sync(&format!("org.moqui.agent.McpOAuthServices.{name}"), &map);
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    assert!(called.is_ok() && errors.is_empty(), "{name}: {called:?} {errors}");
    let (status, headers, body, _) = moqui_core::web::take_output();
    let location = headers
        .iter()
        .find(|(header, _)| header.eq_ignore_ascii_case("location"))
        .map(|(_, value)| value.clone());
    (status, location, String::from_utf8_lossy(&body).to_string())
}

fn request_pairs(client_id: &str) -> Vec<(&'static str, String)> {
    let p = params(client_id);
    vec![
        ("response_type", p.response_type),
        ("client_id", p.client_id),
        ("redirect_uri", p.redirect_uri),
        ("code_challenge", p.code_challenge),
        ("code_challenge_method", p.code_challenge_method),
        ("state", p.state),
        ("scope", p.scope),
    ]
}

fn with<'a>(base: &'a [(&'static str, String)], more: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut pairs: Vec<(&str, &str)> = base.iter().map(|(key, value)| (*key, value.as_str())).collect();
    pairs.extend_from_slice(more);
    pairs
}

fn grants_of(bed: &Bed, username: &str) -> usize {
    bed.facade
        .find(GRANT)
        .unwrap()
        .eq("userId", Value::string(username))
        .disable_authz()
        .use_cache(false)
        .list()
        .unwrap()
        .values()
        .len()
}

#[test]
fn the_consent_page_signs_in_first_and_confirms_a_stale_sign_in_by_password() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    password_user(&bed, "oauth.pw", true);
    let client = client_id(&bed);
    let request = request_pairs(&client);
    // nobody signed in: kept, and to the sign-in
    let (status, location, _) = page("show#Authorize", &with(&request, &[]));
    assert_eq!(status, 302);
    assert!(location.unwrap_or_default().starts_with("/Login?returnTo="));
    assert!(moqui_core::user::session::session_attribute("moquiMcpOAuthPending").is_some());
    // back after the sign-in (an internal one: not recent): the kept request, and the password asked
    moqui_core::user::internal_login_user("oauth.pw").unwrap();
    let (status, _, body) = page("show#Authorize", &[]);
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("Claude") && body.contains("name=\"password\""), "{body}");
    // Allow with no password, and with a wrong one: the page again, no grant
    let (status, location, body) = page("decide#Authorize", &with(&request, &[("decision", "approve")]));
    assert_eq!((status, location), (200, None), "{body}");
    assert!(body.contains("Confirm it is you first"));
    let (status, location, _) = page(
        "decide#Authorize",
        &with(&request, &[("decision", "approve"), ("password", "wrong")]),
    );
    assert_eq!((status, location), (200, None));
    assert_eq!(grants_of(&bed, "oauth.pw"), 0);
    // the right password: the code goes to the client
    let (status, location, _) = page(
        "decide#Authorize",
        &with(
            &request,
            &[("decision", "approve"), ("access", READ_ONLY), ("password", PASSWORD)],
        ),
    );
    assert_eq!(status, 302);
    let location = location.unwrap();
    assert!(
        location.starts_with(REDIRECT) && location.contains("code="),
        "{location}"
    );
    assert_eq!(grants_of(&bed, "oauth.pw"), 1);
    // signed in again now: Allow needs no password
    let (status, location, _) = page("decide#Authorize", &with(&request, &[("decision", "approve")]));
    assert_eq!(status, 302, "{location:?}");
    // Sign out: the request kept, and to the sign-in
    let (status, location, _) = page("decide#Authorize", &with(&request, &[("decision", "signOut")]));
    assert_eq!(status, 302);
    assert!(location.unwrap_or_default().starts_with("/Login?returnTo="));
    assert!(moqui_core::user::current_user_id().unwrap().is_none());
    assert!(moqui_core::user::session::session_attribute("moquiMcpOAuthPending").is_some());
}

#[test]
fn a_stale_sign_in_with_an_authenticator_confirms_by_password_then_code() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    password_user(&bed, "oauth.totp", true);
    let secret = moqui_core::user::totp_secret();
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        row(
            &bed.facade,
            "moqui.security.UserAuthcFactor",
            &[
                ("factorId", "OAUTH_TOTP"),
                ("userId", "oauth.totp"),
                ("factorTypeEnumId", "UafTotp"),
                ("factorOption", &secret),
                ("fromDate", "1265184000000"),
                ("needsValidation", "N"),
            ],
        );
    }
    let client = client_id(&bed);
    let request = request_pairs(&client);
    moqui_core::user::internal_login_user("oauth.totp").unwrap();
    let (status, location, body) = page(
        "decide#Authorize",
        &with(&request, &[("decision", "approve"), ("password", PASSWORD)]),
    );
    assert_eq!((status, location), (200, None), "{body}");
    assert!(body.contains("name=\"code\""), "the code is asked: {body}");
    let code = moqui_core::user::totp_code_now(&secret);
    let (status, location, body) = page(
        "decide#Authorize",
        &with(&request, &[("decision", "approve"), ("code", &code)]),
    );
    assert_eq!(status, 302, "{body}");
    assert!(location.unwrap_or_default().contains("code="));
}

#[test]
fn consent_needs_agent_use_before_any_client_is_looked_at() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    password_user(&bed, "oauth.noagent", false);
    moqui_core::user::internal_login_user("oauth.noagent").unwrap();
    // a client that would be refused as a page (a loopback metadata document) is not even looked at
    let mut request = request_pairs("https://127.0.0.1/client.json");
    request.retain(|(key, _)| *key != "redirect_uri");
    for name in ["show#Authorize", "decide#Authorize"] {
        let (status, location, body) = page(name, &with(&request, &[("decision", "approve")]));
        assert_eq!((status, location), (403, None), "{name}: {body}");
        assert!(body.contains("AgentUse"), "{body}");
    }
}

#[test]
fn a_metadata_fetch_counts_against_the_users_tarpit() {
    let bed = crate::mcp::tests::bed_with(
        ON,
        r#"<artifact-execution-facade><artifact-execution type="AT_LLM" authz-enabled="true" tarpit-enabled="true"/>
            </artifact-execution-facade>"#,
    );
    let _entered = bed.ctx.enter();
    for (entity, fields) in [
        (
            "moqui.security.ArtifactGroup",
            vec![("artifactGroupId", "McpOAuthRegistrations")],
        ),
        (
            "moqui.security.ArtifactGroupMember",
            vec![
                ("artifactGroupId", "McpOAuthRegistrations"),
                ("artifactName", "oauth:mcp/.*"),
                ("nameIsPattern", "Y"),
                ("artifactTypeEnumId", "AT_LLM"),
            ],
        ),
        (
            "moqui.security.ArtifactTarpit",
            vec![
                ("userGroupId", "ALL_USERS"),
                ("artifactGroupId", "McpOAuthRegistrations"),
                ("maxHitsCount", "20"),
                ("maxHitsDuration", "3600"),
                ("tarpitDuration", "3600"),
            ],
        ),
    ] {
        row(&bed.facade, entity, &fields);
    }
    moqui_core::user::internal_login_user(USER).unwrap();
    let settings = Settings::of(&bed.factory);
    let mut refused = None;
    for n in 0..22 {
        let url = format!("https://tool{n}.example.com/client.json");
        let document = json!({"client_id": url, "redirect_uris": ["http://127.0.0.1:9/cb"]});
        if let Err(why) = super::clients::client_of_with(&bed.facade, &url, &settings, false, &|_| Ok(document.clone()))
        {
            refused = Some((n, why));
            break;
        }
    }
    let (n, why) = refused.expect("the fetches were limited");
    assert!(n >= 20 && why.contains("too many"), "{n}: {why}");
}

#[test]
fn a_device_revoke_naming_another_users_grant_ends_nothing() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (_, _) = ready(&bed);
    let client = client_id(&bed);
    let code = consent(&bed, &client, ASK);
    exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    let grant_id = text_of(&grant_row(&bed, &client), "mcpOAuthGrantId").unwrap();
    moqui_core::user::internal_login_user(crate::mcp::tests::OTHER).unwrap();
    let parameters = BTreeMap::from([
        ("loginKey".to_string(), Value::string("not-a-key-of-theirs")),
        ("grantId".to_string(), Value::string(&grant_id)),
    ]);
    let _ = moqui_core::service::sync("org.moqui.impl.UserServices.revoke#UserDeviceKey", &parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    moqui_core::user::logout().unwrap();
    assert!(errors.contains("no such device"), "{errors}");
    assert!(grant_row(&bed, &client).get("revokedDate").is_none_or(Value::is_null));
}

#[test]
fn registration_with_no_execution_context_is_refused() {
    let bed = bed(ON);
    // not entered: the tarpit cannot be counted, so nothing is registered
    let reply = register(
        &bed.factory,
        &post(
            "/oauth/mcp/register",
            "application/json",
            json!({"redirect_uris": [REDIRECT]}).to_string().as_bytes(),
        ),
    );
    assert_eq!(reply.status, 500, "{}", reply.body);
    assert_eq!(json_of(&reply)["error"], "server_error");
}

/// A code of a re-authentication from `factor_id` (an email factor, or `UserAccountEmail`), as the send made one: the
/// sent code is kept only hashed, so the test makes another the same way to type.
fn email_factor_code(user_id: &str, factor_id: &str) -> String {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let made = moqui_core::service::sync(
        "org.moqui.impl.UserServices.create#SingleUseAuthcFactor",
        &BTreeMap::from([
            ("userId".to_string(), Value::string(user_id)),
            ("fromFactorId".to_string(), Value::string(factor_id)),
        ]),
    )
    .unwrap();
    to_plain_string(&made["code"])
}

#[test]
fn a_code_sent_to_an_email_factor_confirms_and_the_send_keeps_its_own_form() {
    // the code's mail is sent asynchronously: an inline pool takes it
    let bed = crate::mcp::tests::bed_with_pools(ON, "", moqui_core::service::ServicePools::inline());
    let _entered = bed.ctx.enter();
    password_user(&bed, "oauth.email", true);
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        row(
            &bed.facade,
            "moqui.security.UserAuthcFactor",
            &[
                ("factorId", "OAUTH_EMAIL"),
                ("userId", "oauth.email"),
                ("factorTypeEnumId", "UafEmail"),
                ("factorOption", "oauth.email@example.com"),
                ("fromDate", "1265184000000"),
                ("needsValidation", "N"),
            ],
        );
    }
    let client = client_id(&bed);
    let request = request_pairs(&client);
    moqui_core::user::internal_login_user("oauth.email").unwrap();
    // the access chosen survives the confirmation's rounds
    let (status, _, body) = page(
        "decide#Authorize",
        &with(&request, &[("decision", "approve"), ("access", READ_ONLY)]),
    );
    assert_eq!(status, 200);
    assert!(body.contains(&format!("value=\"{READ_ONLY}\" checked")), "{body}");
    let (status, location, body) = page(
        "decide#Authorize",
        &with(
            &request,
            &[("decision", "approve"), ("access", READ_ONLY), ("password", PASSWORD)],
        ),
    );
    assert_eq!((status, location), (200, None), "{body}");
    let send = body.find("name=\"sendFactor\"").expect("a Send button");
    let allow = body.find("value=\"approve\"").expect("Allow");
    assert!(
        allow < send,
        "Send comes after Allow, in its own form: Enter in the code submits Allow"
    );
    assert!(body.contains(&format!("value=\"{READ_ONLY}\" checked")));
    // a send: the code asked, the Send buttons still there, the access kept in the send form
    let (status, _, body) = page(
        "decide#Authorize",
        &with(&request, &[("sendFactor", "OAUTH_EMAIL"), ("access", READ_ONLY)]),
    );
    assert_eq!(status, 200);
    assert!(body.contains("A code was sent"), "{body}");
    assert!(
        body.contains("name=\"code\"") && body.contains("name=\"sendFactor\""),
        "{body}"
    );
    assert!(
        body.contains(&format!("name=\"access\" value=\"{READ_ONLY}\"")),
        "{body}"
    );
    let code = email_factor_code("oauth.email", "OAUTH_EMAIL");
    let (status, location, body) = page(
        "decide#Authorize",
        &with(
            &request,
            &[("decision", "approve"), ("access", READ_ONLY), ("code", &code)],
        ),
    );
    assert_eq!(status, 302, "{body}");
    assert!(location.unwrap_or_default().contains("code="));
    let grant = grant_row(&bed, &client);
    assert_eq!(text_of(&grant, "accessLevelEnumId").as_deref(), Some(READ_ONLY));
}

#[test]
fn an_account_with_no_password_confirms_by_a_mailed_code() {
    // the code's mail is sent asynchronously: an inline pool takes it
    let bed = crate::mcp::tests::bed_with_pools(ON, "", moqui_core::service::ServicePools::inline());
    let _entered = bed.ctx.enter();
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        row(
            &bed.facade,
            "moqui.security.UserAccount",
            &[
                ("userId", "oauth.sso"),
                ("username", "oauth.sso"),
                ("emailAddress", "oauth.sso@example.com"),
            ],
        );
        row(
            &bed.facade,
            "moqui.security.public.VerifiedAddress",
            &[
                ("userId", "oauth.sso"),
                ("emailAddress", "oauth.sso@example.com"),
                ("verifiedDate", "1265184000000"),
            ],
        );
    }
    crate::mcp::tests::grant(&bed, "oauth.sso", "McpServerUse");
    crate::mcp::tests::grant(&bed, "oauth.sso", "AgentUse");
    let client = client_id(&bed);
    let request = request_pairs(&client);
    moqui_core::user::internal_login_user("oauth.sso").unwrap();
    let (status, _, body) = page("show#Authorize", &with(&request, &[]));
    assert_eq!(status, 200);
    assert!(
        body.contains("Mail me a code") && !body.contains("name=\"password\""),
        "{body}"
    );
    let (status, _, body) = page("decide#Authorize", &with(&request, &[("decision", "sendEmailCode")]));
    assert_eq!(status, 200);
    assert!(body.contains("A code was sent"), "{body}");
    let code = email_factor_code("oauth.sso", "UserAccountEmail");
    let (status, location, body) = page(
        "decide#Authorize",
        &with(&request, &[("decision", "approve"), ("code", &code)]),
    );
    assert_eq!(status, 302, "{body}");
    assert!(location.unwrap_or_default().contains("code="));
}

#[test]
fn an_account_that_cannot_be_read_keeps_its_grant_and_the_token_presented() {
    let bed = bed(ON);
    let _entered = bed.ctx.enter();
    let (_, _) = ready(&bed);
    let client = client_id(&bed);
    let failing = |on: bool| super::token::FAIL_ACCOUNT_READ.with(|cell| cell.set(on));
    // the code exchange: refused for now, the code not taken, so the retry is a first use
    let code = consent(&bed, &client, ASK);
    failing(true);
    let refused = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap_err();
    failing(false);
    assert_eq!(refused.error, "server_error");
    let tokens = exchange_form(&bed, &code_form(&client, &code, VERIFIER)).unwrap();
    // a refresh: refused for now, the grant and the token presented kept
    let refresh = |token: &str| {
        exchange_form(
            &bed,
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &client),
                ("refresh_token", token),
            ],
        )
    };
    failing(true);
    let refused = refresh(&tokens.refresh_token).unwrap_err();
    failing(false);
    assert_eq!(refused.error, "server_error");
    assert!(grant_row(&bed, &client).get("revokedDate").is_none_or(Value::is_null));
    refresh(&tokens.refresh_token).unwrap();
}
