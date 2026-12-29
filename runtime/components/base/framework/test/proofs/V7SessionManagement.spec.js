// OWASP ASVS 5.0.0 V7 Session Management: the framework's proofs, each feature filed under the requirement its name
// starts with (docs/security/proofs/V7-Session-Management.md).

// The account a proof signs in with: the one the run's params give (--param user=NAME, with the password in
// MOQUI_TEST_PASSWORD so that it stays out of ps), else in the fixtures profile ClientFixtures' sec.view.only.
const account = () => {
    if (params.user) return { username: params.user, password: params.password ?? "" }
    needsFixtures("an account to sign in with (or --param user=NAME and MOQUI_TEST_PASSWORD)")
    return { username: "sec.view.only", password: "Heath-ridge-83!" }
}
// Whether an answer sends the browser to the sign-in page, as it does a request with no signed-in session.
const toSignIn = (res) => res.status == 302 && (res.location ?? "").includes("/Login")

// The session cookie of a response or a session's jar: __Host- over https, and on a dev instance with its port (.8443).
const SESSION_COOKIE = server.secure ? /^__Host-moqui\.session(\.\d+)?$/ : /^moqui\.session(\.\d+)?$/
const sessionCookie = (from) => (Array.isArray(from) ? from : from.cookies).find((c) => SESSION_COOKIE.test(c.name)) ?? null
// The cookie of a session with `cookies`, as a Cookie header.
const cookieHeader = (cookies) => cookies.map((c) => `${c.name}=${c.value}`).join("; ")

// A protected Tools screen with no data to load until a flow is selected.
const TOOLS_PAGE = "/apps/tools/StatusFlows"

// The session cookie is the session id and a MAC of it under the server's key; a cookie whose MAC or id was changed is
// no session.
// Does not prove: the MAC's algorithm and key (HMAC-SHA256, in-process: session_tests.rs a_bad_mac_is_an_unknown_session).
feature("v5.0.0-7.2.1: a session cookie changed by the client signs nobody in", {
    when() {
        const { username, password } = account()
        const s = session()
        const signIn = s.formLogin(username, password)
        assert(signIn.status == 302 && !toSignIn(signIn), `the sign-in of ${username} did not succeed: HTTP ${signIn.status}`)
        const jar = s.cookies()
        const { name, value } = sessionCookie(jar) ?? { name: "", value: "" }
        assert(value.includes("."), "no session cookie after the sign-in")
        const [id, mac] = [value.slice(0, value.lastIndexOf(".")), value.slice(value.lastIndexOf(".") + 1)]
        const flip = (text) => text.slice(0, -1) + (text.slice(-1) == "A" ? "B" : "A")
        const others = jar.filter((c) => c.name != name)
        const withValue = (v) => cookieHeader(others.concat([{ name, value: v }]))
        const get = (v) => session({ headers: { Cookie: withValue(v) } }).get(TOOLS_PAGE)
        return { same: get(value), badMac: get(`${id}.${flip(mac)}`), badId: get(`${flip(id)}.${mac}`) }
    },
    then({ same, badMac, badId }) {
        // the control: the cookie as the server set it is signed in
        !toSignIn(same)
        toSignIn(badMac)
        toSignIn(badId)
    },
})

// The server makes every session id itself: a session cookie a client makes up is not taken, and the server sets its
// own.
// Does not prove: the generator's randomness, which is 7.2.3's and in-process.
feature("v5.0.0-7.2.2: a session cookie the client makes up is not taken; the server issues its own", {
    when() {
        const made = "0123456789abcdef0123456789abcdef01234567.bWFkZS11cA"
        const { name } = sessionCookie(session().get("/Login"))
        const res = session({ headers: { Cookie: `${name}=${made}` } }).get("/Login")
        return { made, cookie: sessionCookie(res) }
    },
    then({ made, cookie }) {
        cookie != null
        cookie.value != made
        !cookie.value.startsWith(made.split(".")[0])
    },
})

// Does not prove: that the ids come from a cryptographic generator (getrandom, in-process); it shows their length and
// that two are never the same.
feature("v5.0.0-7.2.3: a session id is at least 128 bits, a new one for each session", {
    when() {
        const ids = [0, 1, 2].map(() => {
            const cookie = sessionCookie(session().get("/Login"))
            // the cookie is <id>.<key generation>.<mac> (plans/archive/Sealed-Secrets.md S2): the id is its first part
            return cookie == null ? "" : cookie.value.split(".")[0]
        })
        return { ids }
    },
    then({ ids }) {
        // 32 hex digits are 128 bits
        ids.every((id) => /^[0-9a-f]{32,}$/i.test(id))
        new Set(ids).size == 3
    },
})

// A page's dialog that asks who the user is (/ReAuth/password), then the login form again in the same browser. The page
// keeps its session token through both. A request with an ended id is answered 307 to its own address for half a minute
// (the browser sends it again with the cookie it has then), and after that as any signed-out one.
// Does not prove: the same of a second factor, an identity provider or a new password, that an open socket goes on, nor a
// session another server holds (in-process: session_tests.rs, the four tests the matrix names).
feature("v5.0.0-7.2.4: confirming who you are, or signing in again, gives the session a new id and ends the old one", {
    when() {
        const { username, password } = account()
        const s = session()
        const signIn = s.formLogin(username, password)
        assert(signIn.status == 302 && !toSignIn(signIn), `the sign-in of ${username} did not succeed: HTTP ${signIn.status}`)
        const held = () => ({ id: sessionCookie(s.cookies()).value, cookies: cookieHeader(s.cookies()), token: s.token() })
        const page = (cookies) => session({ headers: { Cookie: cookies } }).get(TOOLS_PAGE)
        const confirm = (text) => s.post("/ReAuth/password", { form: { password: text }, csrf: s.token(), accept: "json" })
        s.get(TOOLS_PAGE)
        const first = held()
        const refused = confirm(`${password}-not`)
        const afterRefusal = held()
        const confirmed = confirm(password)
        const second = held()
        // the first request with the new cookie, with the token the page had
        const goesOn = s.post("/ReAuth/sendCode", { form: {}, csrf: first.token, accept: "json" })
        const firstAgain = page(first.cookies)
        s.formLogin(username, password)
        const third = held()
        const signedIn = s.get(TOOLS_PAGE)
        const secondAgain = page(second.cookies)
        return { first, second, third, refused, afterRefusal, confirmed, goesOn, firstAgain, secondAgain, signedIn }
    },
    then({ first, second, third, refused, afterRefusal, confirmed, goesOn, firstAgain, secondAgain, signedIn }) {
        // the controls: a wrong password confirms nothing and keeps the id
        !refused.json().reauthenticated
        afterRefusal.id == first.id
        confirmed.json().reauthenticated
        second.id != first.id
        third.id != second.id
        // the open page's token and the new cookie are taken
        goesOn.status == 200
        !toSignIn(signedIn)
        signedIn.status == 200
        // the old ones are nobody's: no page, and no cookie that would take the new one's place
        for (const old of [firstAgain, secondAgain]) {
            assert(old.status == 307 || toSignIn(old), `an ended session was answered HTTP ${old.status}`)
            assert(old.status != 307 || (old.location.endsWith(TOOLS_PAGE) && old.text == "" && !sessionCookie(old)), "the 307 is not a bare one")
        }
    },
})

// Does not prove: that a session ends when it idles or when the account is disabled (V7.3, in-process); it signs one
// session out with the REST logout and replays its cookies.
feature("v5.0.0-7.4.1: a signed-out session's cookies do not sign in again", {
    when() {
        const { username, password } = account()
        const s = session()
        const signIn = s.formLogin(username, password)
        assert(signIn.status == 302 && !toSignIn(signIn), `the sign-in of ${username} did not succeed: HTTP ${signIn.status}`)
        const cookie = s.cookies().map((c) => `${c.name}=${c.value}`).join("; ")
        const before = s.get(TOOLS_PAGE)
        s.logout()
        const replayed = session({ headers: { Cookie: cookie } }).get(TOOLS_PAGE)
        return { before, replayed }
    },
    then({ before, replayed }) {
        // the control: before the logout the same request was signed in
        !toSignIn(before)
        toSignIn(replayed)
    },
})

// Read over HTTP: the html shell's link, and the address the Quasar client's account menu is given. That the menu shows it
// and that it signs out is V14DataProtection's 14.3.1, which signs out through it in a browser.
// Does not prove: an application's own shell, nor a page opened with no shell around it (a print, a dialog).
feature("v5.0.0-7.4.4: the signed-in shell shows a sign-out, in the html and the Quasar client", {
    when() {
        const { username, password } = account()
        const s = session()
        s.formLogin(username, password)
        return { html: s.get("/apps").text, qvt: s.get("/qapps").text }
    },
    then({ html, qvt }) {
        /<a\b[^>]*href="[^"]*\/Login\/logout"/i.test(html)
        /"logoutUrl"\s*:\s*"[^"]*\/Login\/logout"/.test(qvt)
    },
})

// The caller's sign-in is one that proves nothing about who is there now: a login key of the account, as a stolen session
// is once its sign-in is five minutes old. The page's own form asks as it reads the answer's header and sends again.
// Does not prove: that five minutes make a sign-in old, nor the other operations that ask (a backup, the SQL Runner, the
// command line, a component deploy, a conf edit): in-process, RecentAuthOperations and the Rust tests the matrix names.
const operator = () => {
    needsFixtures("sec.all.only, who may do anything in Tools and System")
    const s = session()
    const signIn = s.formLogin("sec.all.only", "Garnet-ridge-57!")
    assert(signIn.status == 302 && !toSignIn(signIn), `the sign-in did not succeed: HTTP ${signIn.status}`)
    const { loginKey } = session().post("/rest/login",
        { json: { username: "sec.all.only", password: "Garnet-ridge-57!", createLoginKey: true }, csrf: false }).json()
    assert(loginKey, "no login key")
    return { s, post: (path, form) => ({
        byKey: session().post(path, { form, loginKey, expect: null }),
        signedIn: s.post(path, { form, csrf: s.token(), expect: null }),
    }), get: (path) => ({ byKey: session().get(path, { loginKey, expect: null }), signedIn: s.get(path, { expect: null }) }) }
}
const askedFor = (res) => res.header("X-Moqui-Reauth") == "required"

feature("v5.0.0-7.5.3: records are exported only to a caller who signed in a moment ago", {
    when() {
        const { s, post } = operator()
        s.get(TOOLS_PAGE)
        return post("/apps/tools/Data/Export/EntityExport", { entityNames: "moqui.basic.Uom", output: "browser", fileType: "XML" })
    },
    then({ byKey, signedIn }) {
        askedFor(byKey)
        !byKey.text.includes("uomId=")
        // the control: the same account and request after a password
        !askedFor(signedIn)
        signedIn.text.includes("uomId=\"")
    },
})

// The other way to every record of an entity, by an address alone: Browse's list as a file.
feature("v5.0.0-7.5.3: a list of an entity's records is a file only for a caller who signed in a moment ago", {
    when() {
        const { get } = operator()
        const list = "/apps/tools/Data/Browse/AutoFind?aen=moqui.basic.Uom"
        const file = (mode) => get(`${list}&renderMode=${mode}&pageNoLimit=true&lastStandalone=true&saveFilename=ListEntityValue.${mode}`)
        return { csv: file("csv"), xlsx: file("xlsx").byKey, page: get(`${list}&renderMode=html`).byKey }
    },
    then({ csv, xlsx, page }) {
        // an error, not a file that holds the refusal
        askedFor(csv.byKey) && csv.byKey.status == 400
        !csv.byKey.text.includes("Kilogram")
        askedFor(xlsx) && xlsx.status == 400
        // the controls: the same address after a password, and the list a page at a time
        !askedFor(csv.signedIn)
        csv.signedIn.text.includes("Kilogram")
        !askedFor(page)
        page.status == 200
    },
})

feature("v5.0.0-7.5.3: access is given only by a caller who signed in a moment ago", {
    when() {
        const { s, post } = operator()
        s.get(TOOLS_PAGE)
        // a grant that ended long ago gives nothing; making one asks all the same
        return post("/apps/system/Access/GroupDetail/createUserGroupPermission", { userGroupId: "SEC_NONE_GROUP",
            userPermissionId: "AgentUse", fromDate: "2001-01-01 00:00:00", thruDate: "2001-01-02 00:00:00" })
    },
    then({ byKey, signedIn }) {
        askedFor(byKey)
        !askedFor(signedIn)
        signedIn.status < 400
    },
})
