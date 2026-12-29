// OWASP ASVS 5.0.0 V14 Data Protection: the framework's proofs, each feature filed under the requirement its name starts
// with (docs/security/proofs/V14-Data-Protection.md). Ported from Moqui Java's pytest proofs; a comment names the Python
// test, as in test/client.

// test_a02_headers.py: test_login_html_is_not_publicly_cacheable
// Does not prove: signed-in pages, /dav and the host routes; the sign-in page stands for the screen chain's header.
feature("v5.0.0-14.3.2: a screen's answer is Cache-Control no-store and never public", {
    when() { return { cc: (session().get("/Login").header("Cache-Control") ?? "").toLowerCase() } },
    then({ cc }) {
        cc.includes("no-store")
        !cc.includes("public")
    },
})

// The account a proof signs in with: the run's (--param user=NAME, its password in MOQUI_TEST_PASSWORD), else in the
// fixtures profile the demo data's john.doe.
const account = () => {
    if (params.user) return { username: params.user, password: params.password ?? "" }
    needsFixtures("an account to sign in with (or --param user=NAME and MOQUI_TEST_PASSWORD)")
    return { username: "john.doe", password: "moqui" }
}
const OWN_ORIGIN = server.url.replace(/^(https?:\/\/[^/]+).*$/i, "$1").toLowerCase()
// Whether a URL a page loads is on another site: absolute or scheme-relative, and not this server's origin.
const offSite = (url) => /^\s*(https?:)?\/\//i.test(url) && !url.trim().toLowerCase().startsWith(OWN_ORIGIN + "/")
// What a page's tags load: script, style sheet and other links, images, frames, media and objects (the first URL of a
// srcset). Inline JSON and text are not loads; a URL there (a font a user may choose) loads only once chosen.
const loads = (html) => [...html.matchAll(/<(script|link|img|iframe|frame|source|audio|video|track|embed|object|input)\b[^>]*?\s(src|href|data|srcset|poster)="([^"]*)"/gi)]
    .map((match) => match[3].split(",")[0].trim().split(/\s+/)[0])
// What a style sheet loads: its @import and url() targets.
const sheetLoads = (css) => [...css.matchAll(/@import\s+(?:url\()?\s*["']?([^"')\s;]+)|url\(\s*["']?([^"')]+)/gi)].map((match) => match[1] ?? match[2])
// A page's loads, with those of the style sheets it links on this server.
const pageLoads = (s, res) => {
    const own = loads(res.text)
    const sheets = [...res.text.matchAll(/<link\b[^>]*\brel="stylesheet"[^>]*\bhref="([^"]+)"/gi)].map((match) => match[1]).filter((href) => !offSite(href))
    return own.concat(sheets.flatMap((href) => sheetLoads(s.get(href).text)))
}

// No third-party script, analytics, tag manager, font or pixel is on the framework's pages: their scripts, style sheets,
// fonts and images are the server's own (webroot/libs), and the browser telemetry (RUM, off by default) posts to the
// server's /rum. So no request of these pages tells another site who is using them.
// Does not prove: what a script loads at run time (a font a user chooses from Google Fonts loads from there once chosen,
// as the Appearance panel says), nor the links a user follows, nor an application's own pages.
feature("v5.0.0-14.2.3: the sign-in page loads nothing from another site", {
    when() {
        const s = session()
        const res = s.get("/Login")
        return { res, loaded: pageLoads(s, res) }
    },
    then({ res, loaded }) {
        res.status == 200
        // the control: the page does load scripts and style sheets, from this server
        loaded.length > 0
        loaded.filter(offSite).length == 0
    },
})

// Does not prove: as above; the app pages are the shell (/qapps) and the plain HTML app list (/apps/AppList).
feature("v5.0.0-14.2.3: the signed-in shell and app pages load nothing from another site", {
    when() {
        const { username, password } = account()
        const s = session({ user: username, password })
        const pages = ["/qapps", "/apps/AppList"].map((path) => ({ path, res: s.get(path) }))
        return { pages, loaded: pages.flatMap(({ res }) => pageLoads(s, res)) }
    },
    then({ pages, loaded }) {
        pages.every(({ res }) => res.status == 200)
        loaded.length > 0
        loaded.filter(offSite).length == 0
    },
})

// A user name and password are credentials of a body or a header: in the address they would stay in histories and in the
// logs of proxies. The same request signs in with them in its form.
// Does not prove: the links of mails and shares, whose token is the address. A terminal's ticket in the address opens
// nothing: moqui-host's tests/it/termws.rs.
feature("v5.0.0-14.2.1: a password in the query string signs nobody in; in the body it does", {
    given() { needsFixtures("the user john.doe") },
    when() {
        const path = "/rest/s1/moqui/basic/geos/USA"
        const credentials = { authUsername: "john.doe", authPassword: "moqui" }
        const inQuery = session().get(path, { params: credentials, accept: "json" })
        const inBody = session().post(path, { form: credentials, headers: { "X-HTTP-Method-Override": "GET" }, accept: "json" })
        const key = session().get(path, { params: { api_key: "sec-test-login-key-fixed-40-chars-value" }, accept: "json" })
        const names = { username: "john.doe", password: "moqui" }
        const loginInQuery = session().post("/rest/login", { params: names, accept: "json", csrf: false })
        const loginInBody = session().post("/rest/login", { json: names, accept: "json", csrf: false })
        return { inQuery, inBody, loginInQuery, loginInBody, key }
    },
    then({ inQuery, inBody, loginInQuery, loginInBody, key }) {
        inQuery.status == 401
        inBody.status == 200
        loginInQuery.status == 400
        loginInBody.status == 200 && loginInBody.json().loggedIn
        key.status == 401
    },
})

// In a browser: a chat draft and an unsent message kept under the signed-in user, then the account menu's sign-out, which
// asks first. The keys of encrypted chat stay, by the project's decision: they are encrypted, and without them the user's
// own past messages would not open (a browser made a shared device loses them: test/client SecurityDevice).
// Does not prove: the html client's sign-out, which runs no script: what that browser keeps goes at the next sign-in as
// another user (test/client MoquiLib); nor what an application's own screen keeps.
feature("v5.0.0-14.3.1: signing out removes the drafts and unsent messages the browser keeps, after asking", {
    when() {
        const { username, password } = params.user
            ? { username: params.user, password: params.password ?? "" }
            : (needsFixtures("an account to sign out (or --param user=NAME)"), { username: "sec.view.only", password: "Heath-ridge-83!" })
        const page = browser.newPage({ user: username, password })
        // the fixture user has no application: the shell's calls count and the photo are refused
        page.allowProblems(/activeCalls|userPhoto\?userId=/)
        page.goto("/qapps")
        const text = "a draft nobody sent"
        const kept = page.evaluate(async (text) => {
            const user = moqui.webrootVue.userId
            await moqui.drafts.put("boss.chat.draft.PROOF", text)
            moqui.chat.state.online = false
            await moqui.chat.send({ chatRoomId: "PROOF", url: "/qapps/none", params: { body: text }, text })
            localStorage.setItem("moqui.crypto.device." + user, "proof")
            const stored = [localStorage, sessionStorage].flatMap((storage) => Object.entries(storage))
            return { count: moqui.unsentCount(), clear: stored.filter(([, value]) => value.includes(text)).map(([key]) => key) }
        }, text)
        page.locator("#m-account").click()
        page.locator("a[href$='/Login/logout']").click()
        // whether to sign out, as always, then what would be lost
        page.getByRole("button", { name: "Confirm" }).click()
        page.waitFor(() => /not sent/.test(document.querySelector(".q-dialog")?.innerText ?? ""))
        const asked = page.text()
        page.getByRole("button", { name: "Confirm" }).click()
        page.waitForURL(/\/Login/)
        const after = page.evaluate(() => ({
            unsent: Object.keys(localStorage).filter((key) => /chat\.draft|chat\.outbox|ironstone\.compose/.test(key)),
            keys: Object.keys(localStorage).filter((key) => key.startsWith("moqui.crypto.device.")).length,
        }))
        page.evaluate(() => { localStorage.clear(); return true })
        return { kept, asked, after }
    },
    then({ kept, asked, after }) {
        // the control: both were there, and neither in the clear (14.3.3)
        kept.count == 2
        kept.clear == []
        asked.includes("signing out removes them: 2")
        after.unsent == []
        after.keys == 1
    },
})

// The shell answers any path under /qapps, for the screens there, and menuData the user's menu for it; a path that ends in a
// file's name and is no screen's is not found, so neither a browser nor a cache takes the answer for the file. Also when the
// name is written another way that a cache may read as the file's: escaped, with a path parameter or with a slash at its end.
// A transition that takes no name after its own, such as the user's JSON of /shellData and /userStatus, answers none either.
// Does not prove: a screen or transition that takes extra path of its own (a wiki page, a file of a repository, a REST
// resource), which answers for it.
feature("v5.0.0-14.2.5: a missing file is a 404 that no cache keeps, not the shell's page", {
    when() {
        const { username, password } = account()
        const s = session({ user: username, password })
        const names = ["none.css", "AppList/none.js", "none%2Ecss", "none.css;x", "none.css%3Bx", "none.css/", "none.css%2F", "none.css%3Fx",
            "none.css%23x", "none.css%3Fa/b", "none.css%00", "AppList;none.css"]
        // one script decides for the page and for menuData, so menuData is asked with a few
        const menu = ["none.css", "none.css;x", "none.css%3Fx"].map((name) => "/menuData/qapps/" + name)
        const under = ["/shellData/none.css", "/userStatus/none.css"]
        const missing = ["/js/none.js", "/none.png", ...under, ...names.map((name) => "/qapps/" + name), ...menu].map((path) => s.get(path))
        return {
            missing: missing.map((res) => `${res.url} ${res.status}`),
            kept: missing.filter((res) => /public|max-age=[1-9]/i.test(res.header("Cache-Control") ?? "")).map((res) => res.url),
            shell: ["/qapps", "/qapps/AppList", "/qapps/AppList/", "/menuData/qapps", "/menuData/qapps/AppList", "/shellData", "/userStatus"].map((path) => s.get(path).status),
        }
    },
    then({ missing, kept, shell }) {
        missing.filter((line) => !line.endsWith(" 404")) == []
        kept == []
        // the control: the shell and a screen in it
        shell.every((status) => status == 200)
    },
})
