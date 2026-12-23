// The shared-device credential over HTTP (docs/security/Shared-Devices.md; crates/moqui-core/src/user/device.rs): a
// registration code makes one browser the device, once, with a cookie no script reads; the device opens only its route
// group, signs in as no one, reads no key, and its web session holds no user; a forged or revoked device cookie is refused
// and removed. The fixtures are test/ClientFixtures.spec.js's (a code and a secret known to the tests, stored only as
// hashes). The rules of registering are the server spec DeviceCredential's. No Java counterpart.

const CODE = "secd-evic-ecod-e234-5678"
// the device's cookie: __Host- over https, where the plain name is still read once
const DEVICE_COOKIE = server.secure ? "__Host-moqui.device" : "moqui.device"
const REVOKED_SECRET = "sec-device-fixed-secret-of-43-characters-00"
const refused = (res) => res.status == 403
let device

// The session cookie of a response or a session's jar: __Host- over https, and on a dev instance with its port (.8443).
const SESSION_COOKIE = server.secure ? /^__Host-moqui\.session(\.\d+)?$/ : /^moqui\.session(\.\d+)?$/
const sessionCookie = (from) => (Array.isArray(from) ? from : from.cookies).find((c) => SESSION_COOKIE.test(c.name)) ?? null

feature("a registration code makes one browser the device, once, with an HttpOnly SameSite=Strict cookie", {
    when() {
        device = session()
        device.get("/Device")
        const redeemed = device.post("/Device/redeem", { form: { code: CODE } })
        const other = session()
        other.get("/Device")
        return { redeemed, again: other.post("/Device/redeem", { form: { code: CODE } }) }
    },
    then({ redeemed, again }) {
        const cookie = redeemed.cookie(DEVICE_COOKIE)
        cookie != null && cookie.httpOnly && cookie.sameSite == "Strict" && cookie.path == "/"
        cookie.secure == server.secure
        cookie.value.startsWith("SEC_DEV_1.") && !cookie.value.includes("secd")
        redeemed.status == 302 && String(redeemed.location).endsWith("/apps/AppList")
        again.cookie(DEVICE_COOKIE) == null
        // what the browser's users left in it goes (chat keys, drafts); a code that made no device removes nothing
        redeemed.header("Clear-Site-Data") == '"storage"' && again.header("Clear-Site-Data") == null
    },
})

feature("the device opens only its route group, signs in as no one, and its session holds no user", {
    when() {
        const held = sessionCookie(device.cookies())
        const signedIn = session()
        signedIn.login(params.user ?? "john.doe", params.password ?? "moqui")
        return {
            home: device.get("/apps/AppList"),
            page: device.get("/Device"),
            other: device.get("/apps/Terminal"),
            terminal: signedIn.get("/apps/Terminal"),
            preferences: device.get("/apps/getPreferences"),
            rest: device.get("/rest/s1/moqui/basic/geos/USA", { loginKey: "sec-test-login-key-fixed-40-chars-value", accept: "json" }),
            login: device.post("/rest/login", { form: { username: params.user ?? "john.doe", password: params.password ?? "moqui" }, accept: "json", csrf: false }),
            after: device.get("/apps/Terminal"),
            // the browser's session cookie alone, without the device cookie: nobody is signed in on it
            sessionOnly: session().get("/apps/AppList", { headers: { Cookie: held ? held.name + "=" + held.value : "" } }),
            socket: ws.connect("/notws", { session: device, timeout: 5 }),
        }
    },
    then({ home, page, other, terminal, preferences, rest, login, after, sessionOnly, socket }) {
        home.status == 200
        terminal.status == 200 && terminal.text.includes("/qapps/Terminal")
        page.status == 200 && page.text.includes("registered as Security test wall")
        refused(other) && refused(preferences) && refused(rest) && refused(login) && refused(after)
        other.text.includes("This device opens only SEC_DEV_WALLS")
        sessionOnly.status != 200
        !socket.open
    },
})

feature("a forged or revoked device cookie is refused and removed (#name)", {
    where: [
        { name: "forged", cookie: "SEC_DEV_1." + "x".repeat(43), text: "not a registered device" },
        { name: "revoked", cookie: "SEC_DEV_REVOKED." + REVOKED_SECRET, text: "registration was revoked" },
    ],
    when({ cookie }) {
        return { res: session().get("/apps/AppList", { headers: { Cookie: DEVICE_COOKIE + "=" + cookie } }) }
    },
    then({ res, text }) {
        res.status == 403
        res.text.includes(text)
        res.cookie(DEVICE_COOKIE) != null && res.cookie(DEVICE_COOKIE).maxAge == 0
        sessionCookie(res) == null
    },
})

feature("a device's daily new secret reaches its browser on any answer it may keep, a refusal too", {
    when() {
        const res = session().get("/apps/Terminal", { headers: { Cookie: DEVICE_COOKIE + "=SEC_DEV_ROTATE." + REVOKED_SECRET } })
        const renewed = res.cookie(DEVICE_COOKIE)
        return { res, renewed, next: renewed && session().get("/apps/AppList", { headers: { Cookie: DEVICE_COOKIE + "=" + renewed.value } }) }
    },
    then({ res, renewed, next }) {
        res.status == 403
        renewed != null && renewed.httpOnly && renewed.value.startsWith("SEC_DEV_ROTATE.") && !renewed.value.endsWith(REVOKED_SECRET)
        next.status == 200
    },
})

// A wall display's browser asks for pages: a refused device, and a page outside its route group, get a plain page that says so
// and nothing of the instance (no route group, device, title, script or style sheet), never cached. Insights P11.
feature("a refused display's page and a page outside its route group are a plain page with nothing of the instance", {
    when() {
        return {
            revoked: session().get("/apps/AppList", { accept: "html", headers: { Cookie: DEVICE_COOKIE + "=SEC_DEV_REVOKED." + REVOKED_SECRET } }),
            outside: device.get("/apps/Terminal", { accept: "html" }),
        }
    },
    then({ revoked, outside }) {
        revoked.status == 403 && revoked.text.includes("registration was revoked.")
        revoked.cookie(DEVICE_COOKIE) != null && revoked.cookie(DEVICE_COOKIE).maxAge == 0
        outside.status == 403 && outside.text.includes("This page is not part of this display.")
        const plain = (page) => String(page.header("Content-Type")).startsWith("text/html") && String(page.header("Cache-Control")).includes("no-store")
            && !page.text.includes("SEC_DEV") && !page.text.includes("<script") && !page.text.includes("<link") && page.text.includes('href="/Device"')
        plain(revoked) && plain(outside)
    },
})
