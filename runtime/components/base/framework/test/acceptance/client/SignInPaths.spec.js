// The sign-in matrix (plans/archive/Sealed-Secrets.md §4 S7, §2.1, §3.6): each sign-in path over HTTP × the cases the core
// decides one way on every path, against a server with the users of test/ClientFixtures.spec.js (sec.signin.*,
// sec.mfa.totp). The paths over HTTP: the REST login (/rest/login), HTTP Basic, the authUsername and authPassword
// parameters, and the api_key and login_key headers. The cases: the right credential (the control), a wrong one, an
// expired key, an account disabled for good, one past its end date, the username in another case and in another Unicode
// form (full-width letters, which NFKC folds), and a second factor the path skips.
//
// Not covered here, with where each is: SSH (password, key and dialog), XMPP, SIP and the sockets, which need a protocol
// client (crates/moqui-host/tests/it ssh, xmpp, sip, notws); Git over HTTP and DAV with the account password (the
// factor table's rows, crates/moqui-core/src/user/signin_core_tests.rs, and moqui-git's and moqui-dav's own tests);
// SSO (tests/it sso); PASS's account sign-in (mr-pass's specs); a machine peer on /rest/sm and a PASS client
// (crates/moqui-core/src/service/system_sync/tests.rs, pass_authority_tests.rs). Replay applies to no path here: a
// password or a key is not single use, and a single-use code's replay is SecurityAuthn's. An organization does not
// take part in a sign-in: an account signs in to the server, and what it may reach in an organization is
// authorization's, not this matrix's.

const PASSWORD = "Walnut-ridge-73!"
const KEYS = {
    expired: "sec-signin-expired-key-fixed-40-chars-v1",
    closed: "sec-signin-closed-key-fixed-40-chars-v01",
    ended: "sec-signin-ended-key-fixed-40-chars-val1",
}
const ENTITY = "/rest/e1/moqui.basic.Enumeration"
const MFA_USER = "sec.mfa.totp"
const MFA_PASSWORD = "Saffron-ridge-69!"

// The matrix's users are on this server, else every feature skips.
const requireFixtures = () => {
    const res = session().post("/rest/login", {
        form: { username: "sec.signin.open", password: PASSWORD }, accept: "json", csrf: false,
    })
    if (res.status == 401) {
        skip("sec.signin.open is not on this server: run test/ClientFixtures.spec.js on its database "
            + "(moqui test framework --spec ClientFixtures --db existing), or use --serve")
    }
}

const loggedIn = (res) => res.status == 200 && res.text.replace(/\s/g, "").toLowerCase().includes('"loggedin":true')

// Each path, given a username and a secret (a password, or a key for the key paths): signed in or not.
const PATHS = {
    "the REST login": (username, password) => loggedIn(session().post("/rest/login", {
        json: { username, password }, accept: "json", csrf: false,
    })),
    "HTTP Basic": (username, password) => session().get(ENTITY, { basic: [username, password], accept: "json" }).status == 200,
    // in the request's body, never its query
    "the authUsername parameters": (username, password) => session().post(ENTITY, {
        json: { authUsername: username, authPassword: password }, headers: { "X-HTTP-Method-Override": "GET" }, accept: "json",
        csrf: false,
    }).status == 200,
}
const KEY_PATHS = {
    "the api_key header": (key) => session().get(ENTITY, { apiKey: key, accept: "json" }).status == 200,
    "the login_key header": (key) => session().get(ENTITY, { loginKey: key, accept: "json" }).status == 200,
}

const each = (paths) => Object.keys(paths).map((path) => ({ path }))

feature("#path signs in an open account with its password, and in another case or Unicode form of its name", {
    given() { requireFixtures() },
    where: each(PATHS),
    when({ path }) {
        const signIn = PATHS[path]
        return {
            exact: signIn("sec.signin.open", PASSWORD),
            upper: signIn("SEC.SIGNIN.OPEN", PASSWORD),
            // full-width "ｓｅｃ": NFKC folds it to "sec"
            wide: signIn("ｓｅｃ.signin.open", PASSWORD),
        }
    },
    then({ exact, upper, wide }) {
        exact == true
        upper == true
        wide == true
    },
})

feature("#path refuses a wrong password", {
    given() { requireFixtures() },
    where: each(PATHS),
    when({ path }) { return { signedIn: PATHS[path]("sec.signin.wrong", "not the password") } },
    then({ signedIn }) { signedIn == false },
})

feature("#path refuses an account disabled for good and one past its end date", {
    given() { requireFixtures() },
    where: each(PATHS),
    when({ path }) {
        const signIn = PATHS[path]
        return { closed: signIn("sec.signin.closed", PASSWORD), ended: signIn("sec.signin.ended", PASSWORD) }
    },
    then({ closed, ended }) {
        closed == false
        ended == false
    },
})

feature("#path refuses an expired key, and a good key of an account disabled for good or past its end date", {
    given() { requireFixtures() },
    where: each(KEY_PATHS),
    when({ path }) {
        const signIn = KEY_PATHS[path]
        return { expired: signIn(KEYS.expired), closed: signIn(KEYS.closed), ended: signIn(KEYS.ended) }
    },
    then({ expired, closed, ended }) {
        expired == false
        closed == false
        ended == false
    },
})

// The factor table's rows (signin_core.rs FACTOR_RULES): the REST login asks for the code, so the password alone signs
// nobody in; Basic and the parameters leave the request signed out.
feature("#path does not sign in an account that needs a second factor on its password alone", {
    given() {
        requireFixtures()
        const res = session().post("/rest/login", {
            form: { username: MFA_USER, password: MFA_PASSWORD }, accept: "json", csrf: false,
        })
        if (res.status == 401) skip(`${MFA_USER} is not on this server`)
    },
    where: each(PATHS),
    when({ path }) { return { signedIn: PATHS[path](MFA_USER, MFA_PASSWORD) } },
    then({ signedIn }) { signedIn == false },
})
