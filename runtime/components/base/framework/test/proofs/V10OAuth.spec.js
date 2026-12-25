// OWASP ASVS 5.0.0 V10 OAuth and OIDC: the framework's proofs of the MCP server's OAuth 2.1 authorization server and
// resource server (docs/security/proofs/V10-OAuth-and-OIDC.md, docs/ai/MCP.md "OAuth"), each feature filed under the
// requirement its name starts with. A client registers, a browser session signs in through the login form and consents
// on /oauth/mcp/authorize, and the client takes the code to /oauth/mcp/token, as claude.ai's connector does.
//
// They need the MCP server and its OAuth on (llm-facade/mcp@server-enabled and @oauth-enabled; the suite's server has
// both) and skip when the authorization server metadata is not served; and an account that may use the MCP server
// (McpServerUse, the AGENT_MCP_USERS group): --param user=NAME with MOQUI_TEST_PASSWORD, else the fixtures'
// sec.mcp.oauth. The code's lifetime cap and the refresh token's hard end are proved in-process
// (crates/moqui-llm/src/mcp/oauth/tests.rs).

// A fixed PKCE verifier and its S256 challenge (base64url of its SHA-256), and another verifier.
const VERIFIER = "moqui-proof-verifier-0123456789-abcdefghijklmnopqrstuvwxyz"
const CHALLENGE = "q9g4b3PcUb51iDXAATDsaDgwoZ-vQ5MzTWZV0pPYJPc"
const OTHER_VERIFIER = "moqui-proof-other-verifier-0123456789-abcdefghijklmnopqrstu"
const REDIRECT = "http://127.0.0.1:47011/oauth/callback"
const PROTOCOL = "2026-07-28"

const account = () => {
    if (params.user) return { username: params.user, password: params.password ?? "" }
    needsFixtures("an account that may use the MCP server (or --param user=NAME and MOQUI_TEST_PASSWORD)")
    return { username: "sec.mcp.oauth", password: "Pewter-ridge-66!" }
}
// Skip unless the server serves OAuth for its MCP server.
const needsOAuth = () => {
    const metadata = session().get("/.well-known/oauth-authorization-server", { expect: [200, 404] })
    if (metadata.status != 200) skip("the MCP server's OAuth is off on this server (llm-facade/mcp@oauth-enabled)")
    return metadata.json()
}
const register = (metadata) => session().post("/oauth/mcp/register", { json: metadata, csrf: false, expect: [201, 400, 403] })
const newClient = () => {
    const res = register({ client_name: "Proof client", redirect_uris: [REDIRECT], token_endpoint_auth_method: "none" })
    assert(res.status == 201, `the client was not registered: HTTP ${res.status} ${res.text}`)
    return res.json().client_id
}
const authorizeParams = (clientId, extra = {}) => Object.assign({
    response_type: "code", client_id: clientId, redirect_uri: REDIRECT, code_challenge: CHALLENGE,
    code_challenge_method: "S256", state: "proof-state", scope: "mcp",
}, extra)
// A browser session signed in through the login form.
const signedIn = () => {
    const { username, password } = account()
    const s = session()
    const res = s.formLogin(username, password)
    assert(res.status == 302, `the login form did not sign ${username} in: HTTP ${res.status}`)
    return s
}
// The consent page of a signed-in session, and the session token its form carries.
const consentPage = (s, clientId, extra = {}) => {
    const page = s.get("/oauth/mcp/authorize", { params: authorizeParams(clientId, extra), expect: [200, 302, 400, 403] })
    const token = (/name="moquiSessionToken" value="([^"]+)"/.exec(page.text) ?? [])[1] ?? null
    return { page, token }
}
// Allow (or deny) on the consent page: the redirect to the client.
const decide = (s, clientId, decision = "approve", access = "AgoaAsk") => {
    const { page, token } = consentPage(s, clientId)
    assert(page.status == 200 && token, `no consent page: HTTP ${page.status} ${page.text.slice(0, 200)}`)
    return s.post("/oauth/mcp/authorizeConfirm",
        { form: Object.assign(authorizeParams(clientId), { decision, access, moquiSessionToken: token }), csrf: token, expect: [302] })
}
const codeOf = (s, clientId, access) => {
    const back = decide(s, clientId, "approve", access)
    assert((back.location ?? "").startsWith(REDIRECT), `not sent back to the client: ${back.location}`)
    return back.urlParam("code")
}
const tokenRequest = (form, headers = {}) => session().post("/oauth/mcp/token", { form, headers, csrf: false, expect: [200, 400, 401] })
const exchange = (clientId, code, verifier = VERIFIER) => tokenRequest({
    grant_type: "authorization_code", client_id: clientId, code, redirect_uri: REDIRECT, code_verifier: verifier,
})
const refresh = (clientId, refreshToken) => tokenRequest({ grant_type: "refresh_token", client_id: clientId, refresh_token: refreshToken })
// tools/list at /mcp with a Bearer token: its status.
const toolsList = (accessToken, authorization = {}) => session().post("/mcp", {
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list", params: { _meta: {
        "io.modelcontextprotocol/protocolVersion": PROTOCOL, "io.modelcontextprotocol/clientCapabilities": {} } } }),
    headers: { "Content-Type": "application/json", Accept: "application/json", "MCP-Protocol-Version": PROTOCOL,
        "Mcp-Method": "tools/list", Authorization: `Bearer ${accessToken}`, ...authorization },
    csrf: false, expect: [200, 401, 403],
})
// A connected client: its id, and the tokens of a consent at `access`.
const connected = (access = "AgoaAsk") => {
    const clientId = newClient()
    const s = signedIn()
    const res = exchange(clientId, codeOf(s, clientId, access))
    assert(res.status == 200, `the code was not exchanged: HTTP ${res.status} ${res.text}`)
    return { clientId, s, tokens: res.json() }
}

// Does not prove: that a client registered for another host is refused at the token endpoint (the code is bound to
// its redirect URI there too, in-process: a_code_is_used_once_with_its_verifier_and_a_reuse_revokes_the_grant).
feature("v5.0.0-10.4.1: an authorization request whose redirect URI is not exactly the client's is shown, never redirected", {
    given() { needsOAuth() },
    when() {
        const clientId = newClient()
        const s = signedIn()
        return {
            exact: consentPage(s, clientId).page,
            longer: consentPage(s, clientId, { redirect_uri: `${REDIRECT}/x` }).page,
            otherPort: consentPage(s, clientId, { redirect_uri: "http://127.0.0.1:47012/oauth/callback" }).page,
        }
    },
    then({ exact, longer, otherPort }) {
        // the control: the registered URI gets the consent page
        exact.status == 200
        exact.text.includes("Proof client")
        longer.status == 400
        longer.header("Location") == null
        otherPort.status == 400
        otherPort.header("Location") == null
    },
})

// Does not prove: a code taken by a party other than the client (only that a second use fails and ends the grant).
feature("v5.0.0-10.4.2: a code is used once, and its second use revokes the tokens it gave", {
    given() { needsOAuth() },
    when() {
        const clientId = newClient()
        const s = signedIn()
        const code = codeOf(s, clientId)
        const first = exchange(clientId, code)
        const tokens = first.status == 200 ? first.json() : {}
        const before = toolsList(tokens.access_token)
        const second = exchange(clientId, code)
        return { first, before, second, after: toolsList(tokens.access_token), refreshed: refresh(clientId, tokens.refresh_token) }
    },
    then({ first, before, second, after, refreshed }) {
        first.status == 200
        first.header("Cache-Control") == "no-store"
        // the control: the access token signed in at /mcp before the reuse
        before.status == 200
        second.status == 400
        second.json().error == "invalid_grant"
        after.status == 401
        refreshed.json().error == "invalid_grant"
    },
})

// Does not prove: the implicit and password grants' absence beyond these refusals.
feature("v5.0.0-10.4.4: the authorization server takes only the code flow with PKCE and the refresh grant", {
    given() { needsOAuth() },
    when() {
        const metadata = needsOAuth()
        const clientId = newClient()
        const s = signedIn()
        return {
            metadata,
            implicit: consentPage(s, clientId, { response_type: "token" }).page,
            password: tokenRequest({ grant_type: "password", client_id: clientId, username: "x", password: "y" }),
            credentials: tokenRequest({ grant_type: "client_credentials", client_id: clientId }),
        }
    },
    then({ metadata, implicit, password, credentials }) {
        JSON.stringify(metadata.grant_types_supported) == JSON.stringify(["authorization_code", "refresh_token"])
        JSON.stringify(metadata.response_types_supported) == JSON.stringify(["code"])
        // a registered client's refusal is shown, never redirected (no one registers a client to use it as a redirector)
        implicit.status == 400
        implicit.header("Location") == null
        implicit.text.includes("unsupported_response_type")
        password.json().error == "unsupported_grant_type"
        credentials.json().error == "unsupported_grant_type"
    },
})

// Does not prove: a refresh token bound to a key (v5.0.0-10.3.5, below): one that is not rotates instead.
feature("v5.0.0-10.4.5: a refresh token rotates, and a replayed one revokes the grant", {
    given() { needsOAuth() },
    when() {
        const { clientId, tokens } = connected()
        const rotated = refresh(clientId, tokens.refresh_token)
        const next = rotated.status == 200 ? rotated.json() : {}
        const replayed = refresh(clientId, tokens.refresh_token)
        return { tokens, rotated, next, replayed, nextAfter: refresh(clientId, next.refresh_token), access: toolsList(next.access_token) }
    },
    then({ tokens, rotated, next, replayed, nextAfter, access }) {
        rotated.status == 200
        next.refresh_token != tokens.refresh_token
        replayed.json().error == "invalid_grant"
        // the grant is revoked: its newest refresh and access tokens stop too
        nextAfter.json().error == "invalid_grant"
        access.status == 401
    },
})

// Does not prove: the challenge's length and alphabet checks beyond a missing and a plain one.
feature("v5.0.0-10.4.6: PKCE with S256 is required, and the code needs its verifier", {
    given() { needsOAuth() },
    when() {
        const metadata = needsOAuth()
        const clientId = newClient()
        const s = signedIn()
        const code = codeOf(s, clientId)
        return {
            metadata,
            missing: consentPage(s, clientId, { code_challenge: "", code_challenge_method: "" }).page,
            plain: consentPage(s, clientId, { code_challenge: VERIFIER, code_challenge_method: "plain" }).page,
            wrong: exchange(clientId, code, OTHER_VERIFIER),
        }
    },
    then({ metadata, missing, plain, wrong }) {
        JSON.stringify(metadata.code_challenge_methods_supported) == JSON.stringify(["S256"])
        missing.status == 400
        missing.text.includes("invalid_request")
        plain.status == 400
        plain.text.includes("invalid_request")
        wrong.status == 400
        wrong.json().error == "invalid_grant"
    },
})

// Does not prove: the registration's rate limit (the client address's tarpit, 20 an hour, in-process:
// registration_is_limited_per_address_and_refused_when_it_cannot_be_counted) or a metadata document client's fetch.
feature("v5.0.0-10.4.7: an open registration takes only public clients with safe redirect URIs, named as unverified", {
    given() { needsOAuth() },
    when() {
        const clientId = newClient()
        return {
            plainHttp: register({ redirect_uris: ["http://app.example.com/callback"] }),
            otherHost: register({ redirect_uris: ["https://app.example.com/callback"] }),
            fragment: register({ redirect_uris: ["https://app.example.com/callback#x"] }),
            secret: register({ redirect_uris: ["https://app.example.com/callback"], token_endpoint_auth_method: "client_secret_basic" }),
            page: consentPage(signedIn(), clientId).page,
        }
    },
    then({ plainHttp, otherHost, fragment, secret, page }) {
        plainHttp.json().error == "invalid_redirect_uri"
        // https only to the hosts oauth-redirect-hosts names (claude.ai by default), beside loopback
        otherHost.json().error == "invalid_redirect_uri"
        fragment.json().error == "invalid_redirect_uri"
        secret.json().error == "invalid_client_metadata"
        page.status == 200
        page.text.includes("not verified")
    },
})

// Does not prove: an admin's revocation (System › LLM › MCP OAuth), only the user's own.
feature("v5.0.0-10.4.9: the user ends a client's connection from their devices, and its refresh stops", {
    given() { needsOAuth() },
    when() {
        const { clientId, s, tokens } = connected()
        const devices = s.get("/qapps/clientDevices").json().deviceList ?? []
        const device = devices.find((d) => (d.deviceName ?? "").includes("Proof client (MCP)"))
        const revoked = device ? s.post("/qapps/revokeClientDevice", { form: { loginKey: device.loginKey } }) : null
        return { device, revoked, access: toolsList(tokens.access_token), refreshed: refresh(clientId, tokens.refresh_token) }
    },
    then({ device, revoked, access, refreshed }) {
        device != null
        revoked.status == 200
        access.status == 401
        refreshed.json().error == "invalid_grant"
    },
})

// Does not prove: JWT audience checks (the access token is an opaque key, bound to /mcp by its scope).
feature("v5.0.0-10.3.1: an access token is taken at /mcp alone, and a 401 there names its resource metadata", {
    given() { needsOAuth() },
    when() {
        const { tokens } = connected()
        const { username, password } = account()
        // the control: the account's own key, which every login takes
        const login = session().post("/rest/login", { json: { username, password, createLoginKey: true }, csrf: false })
        const fullKey = login.json().loginKey
        const devices = (key) => session().get("/qapps/clientDevices", { loginKey: key, expect: [200, 302, 401, 403] })
        const rest = (opts) => session().get("/rest/s1/moqui/reports/datasets", Object.assign({ expect: [200, 401, 403] }, opts))
        return {
            mcp: toolsList(tokens.access_token),
            webFull: devices(fullKey),
            web: devices(tokens.access_token),
            restFull: rest({ apiKey: fullKey }),
            restApiKey: rest({ apiKey: tokens.access_token }),
            restBasic: rest({ basic: [username, tokens.access_token] }),
            unauthenticated: toolsList("not-a-token"),
            resource: session().get("/.well-known/oauth-protected-resource/mcp").json(),
        }
    },
    then({ mcp, webFull, web, restFull, restApiKey, restBasic, unauthenticated, resource }) {
        mcp.status == 200
        // the same request signed in by the account's key passes, by the MCP access token it does not
        webFull.status == 200
        web.status != 200
        restFull.status != 401
        restApiKey.status == 401
        restBasic.status == 401
        unauthenticated.status == 401
        String(unauthenticated.header("WWW-Authenticate")).includes("resource_metadata=")
        String(unauthenticated.header("WWW-Authenticate")).includes('error="invalid_token"')
        resource.resource == `${server.url.replace(/\/$/, "")}/mcp`
    },
})

// Does not prove: that a remembered consent is never used (there is none: every authorization asks).
feature("v5.0.0-10.7.1: a code is given only on the user's own POST, with the session token; Deny sends access_denied", {
    given() { needsOAuth() },
    when() {
        const clientId = newClient()
        const s = signedIn()
        const { token } = consentPage(s, clientId)
        const form = Object.assign(authorizeParams(clientId), { decision: "approve", access: "AgoaAsk" })
        return {
            anonymous: session().get("/oauth/mcp/authorize", { params: authorizeParams(clientId) }),
            noToken: s.post("/oauth/mcp/authorizeConfirm", { form, csrf: false, expect: [400, 401, 403] }),
            denied: decide(s, clientId, "deny"),
            token,
        }
    },
    then({ anonymous, noToken, denied }) {
        // a browser that is not signed in goes to the sign-in first
        anonymous.status == 302
        String(anonymous.location).includes("/Login")
        // refused before the service runs: no redirect to the client at all
        noToken.status >= 400
        noToken.header("Location") == null
        denied.urlParam("error") == "access_denied"
        denied.urlParam("state") == "proof-state"
    },
})

// Does not prove: that the user reads it.
feature("v5.0.0-10.7.2: the consent page names the client, where it goes back to, the user, the access and its length, and is never framed", {
    given() { needsOAuth() },
    when() { return { page: consentPage(signedIn(), newClient()).page } },
    then({ page }) {
        const { username } = account()
        page.status == 200
        page.text.includes("Proof client")
        page.text.includes("127.0.0.1")
        page.text.includes(username)
        page.text.includes("Read only")
        page.text.includes("Ask before changes")
        page.text.includes("days")
        String(page.header("Content-Security-Policy")).includes("frame-ancestors 'none'")
        page.header("X-Frame-Options") == "DENY"
    },
})

// Two P-256 keys of a client ("own" and "other") in a browser page, which signs with them: `jwk(which)` is the public key
// and `sign(which, header, claims, token)` a compact JWS with a jti and an iat of its own, and the ath of `token`.
const signer = () => {
    const page = browser.newPage()
    page.goto("/Login")
    page.evaluate(async () => {
        const make = () => crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, false, ["sign", "verify"])
        window.proofKeys = { own: await make(), other: await make() }
        return true
    })
    const jwk = (which) => page.evaluate(async (which) => {
        const { kty, crv, x, y } = await crypto.subtle.exportKey("jwk", window.proofKeys[which].publicKey)
        return { kty, crv, x, y }
    }, which)
    const sign = (which, header, claims, token = null) => page.evaluate(async ({ which, header, claims, token }) => {
        const bytes = (text) => new TextEncoder().encode(text)
        const base64url = (data) => btoa(String.fromCharCode(...new Uint8Array(data))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=/g, "")
        const ath = token ? { ath: base64url(await crypto.subtle.digest("SHA-256", bytes(token))) } : {}
        const full = { jti: crypto.randomUUID(), iat: Math.floor(Date.now() / 1000), ...ath, ...claims }
        const input = [header, full].map((part) => base64url(bytes(JSON.stringify(part)))).join(".")
        const signature = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, window.proofKeys[which].privateKey, bytes(input))
        return `${input}.${base64url(signature)}`
    }, { which, header, claims, token })
    return { jwk, sign }
}
const serverUrl = (path) => server.url.replace(/\/$/, "") + path

// Does not prove: that every token is bound (llm-facade/mcp@oauth-require-dpop, in-process:
// the_settings_refuse_clients_with_no_key), nor that a used proof is refused on another member of a cluster.
feature("v5.0.0-10.3.5: an access token bound to a client's key is refused without it", {
    given() { needsOAuth() },
    when() {
        const { jwk, sign } = signer()
        const proof = (which, path, token) =>
            sign(which, { typ: "dpop+jwt", alg: "ES256", jwk: jwk(which) }, { htm: "POST", htu: serverUrl(path) }, token)
        const clientId = newClient()
        const code = codeOf(signedIn(), clientId)
        const form = { grant_type: "authorization_code", client_id: clientId, code, redirect_uri: REDIRECT, code_verifier: VERIFIER }
        const given = tokenRequest(form, { DPoP: proof("own", "/oauth/mcp/token") })
        const tokens = given.status == 200 ? given.json() : {}
        const withProof = (DPoP) => toolsList(tokens.access_token, { Authorization: `DPoP ${tokens.access_token}`, DPoP })
        const used = proof("own", "/mcp", tokens.access_token)
        const refreshed = (headers) => tokenRequest({ grant_type: "refresh_token", client_id: clientId, refresh_token: tokens.refresh_token }, headers)
        return {
            type: tokens.token_type,
            own: withProof(used),
            replayed: withProof(used),
            bearer: toolsList(tokens.access_token),
            thief: withProof(proof("other", "/mcp", tokens.access_token)),
            otherToken: withProof(proof("own", "/mcp", "another-token")),
            refreshPlain: refreshed({}),
            refreshThief: refreshed({ DPoP: proof("other", "/oauth/mcp/token") }),
            refreshOwn: refreshed({ DPoP: proof("own", "/oauth/mcp/token") }),
        }
    },
    then({ type, own, replayed, bearer, thief, otherToken, refreshPlain, refreshThief, refreshOwn }) {
        type == "DPoP"
        // the control: the client's own proof
        own.status == 200
        replayed.status == 401
        bearer.status == 401
        thief.status == 401
        otherToken.status == 401
        String(bearer.header("WWW-Authenticate")).startsWith("DPoP ")
        refreshPlain.json().error == "invalid_grant"
        refreshThief.json().error == "invalid_grant"
        refreshOwn.status == 200
        refreshOwn.json().token_type == "DPoP"
    },
})

// Does not prove: that every client has a key (llm-facade/mcp@oauth-require-client-key, in-process:
// the_settings_refuse_clients_with_no_key), nor a key set at a jwks_uri, which must be at a public address.
feature("v5.0.0-10.4.16: a client registered with a key gets tokens only for requests it signed", {
    given() { needsOAuth() },
    when() {
        const { jwk, sign } = signer()
        const registered = register({ redirect_uris: [REDIRECT], token_endpoint_auth_method: "private_key_jwt", jwks: { keys: [jwk("own")] } })
        const clientId = registered.json().client_id
        const code = codeOf(signedIn(), clientId)
        const assertion = (which, claims = {}) => sign(which, { alg: "ES256" },
            { iss: clientId, sub: clientId, aud: serverUrl(""), exp: Math.floor(Date.now() / 1000) + 60, ...claims })
        const exchangeWith = (client_assertion) => tokenRequest({ grant_type: "authorization_code", client_id: clientId, code,
            redirect_uri: REDIRECT, code_verifier: VERIFIER,
            ...(client_assertion ? { client_assertion_type: "urn:ietf:params:oauth:client-assertion-type:jwt-bearer", client_assertion } : {}) })
        return {
            registered,
            none: exchangeWith(null),
            other: exchangeWith(assertion("other")),
            elsewhere: exchangeWith(assertion("own", { aud: "https://other.example.com" })),
            own: exchangeWith(assertion("own")),
        }
    },
    then({ registered, none, other, elsewhere, own }) {
        registered.json().token_endpoint_auth_method == "private_key_jwt"
        none.json().error == "invalid_client"
        other.json().error == "invalid_client"
        elsewhere.json().error == "invalid_client"
        // the control: the client's own signature, for this server; the refusals did not use up the code
        own.status == 200
    },
})
