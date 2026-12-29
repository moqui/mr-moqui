// OWASP ASVS 5.0.0 V8 Authorization: the framework's proofs, each feature filed under the requirement its name starts
// with (docs/security/proofs/V8-Authorization.md). Ported from Moqui Java's pytest proofs; a comment names the Python
// test, as in test/client.
//
// 8.2.1 is deny by default: a signed-in user with no grant, or with one for something else, is refused. 8.3.1 is the
// server enforcing a partial grant: a user who may view a tool is refused what the tool's page or a header set by the
// client would reach. They need the users of test/ClientFixtures.spec.js, so they skip in the deployment profile.

const VIEW_USER = "sec.view.only"
const VIEW_PASSWORD = "Heath-ridge-83!"

// A user of test/ClientFixtures.spec.js, signed in over REST in a session of its own and never logged out (a REST
// logout ends every session of the user); in the deployment profile the feature skips.
const requireFixture = (username, password) => {
    needsFixtures(`the user ${username}`)
    const res = session().post("/rest/login", { form: { username, password }, accept: "json", csrf: false })
    if (res.status == 401) skip(`${username} is not on this server: run test/ClientFixtures.spec.js on its database (moqui test framework --spec ClientFixtures --db existing), or use --serve`)
    return res
}
// A session signed in through the login form, as the Python screen_login.
const formSession = (username, password) => {
    const s = session()
    const res = s.formLogin(username, password)
    assert(res.status == 302, `the login form did not sign ${username} in: HTTP ${res.status}`)
    return s
}
// Exact JSON keys of a user's password fields. resetPasswordSetDate, passwordSetDate and passwordHint may remain.
const SECRET_FIELDS = ["currentPassword", "resetPassword", "passwordSalt", "passwordHashType", "passwordBase64"]
const noUserAccountSecrets = (obj) => {
    if (obj == null || typeof obj != "object") return true
    if (Array.isArray(obj)) {
        for (const item of obj) noUserAccountSecrets(item)
        return true
    }
    for (const field of SECRET_FIELDS) assert(!Object.prototype.hasOwnProperty.call(obj, field), `password field ${field} is in the JSON`)
    for (const value of Object.values(obj)) noUserAccountSecrets(value)
    return true
}

// A protected Tools screen with no data to load until a flow is selected.
const TOOLS_PAGE = "/apps/tools/StatusFlows"

// test_a01_more.py: test_none_user_cannot_open_tools; test_api_rest.py: test_service_rest_no_api_authz_cannot_read_users.
// Does not prove: that a grant in the seed data, or an application's, is no wider than its holder needs, nor that a
// service marked anonymous asks for no user on purpose.
feature("v5.0.0-8.2.1: a signed-in user with no grant is refused #what, and one with a grant is not", {
    where: [
        { what: "a tool's screen", path: TOOLS_PAGE, username: VIEW_USER, password: VIEW_PASSWORD },
        { what: "the tools' home", path: "/apps/tools/Home", username: VIEW_USER, password: VIEW_PASSWORD },
        { what: "a REST service", path: "/rest/s1/moqui/users", username: "sec.api.view", password: "Indigo-ridge-59!" },
    ],
    given({ username, password }) {
        requireFixture("sec.none.only", "Thistle-ridge-70!")
        requireFixture(username, password)
    },
    when({ path, username, password }) {
        return {
            granted: formSession(username, password).get(path),
            res: formSession("sec.none.only", "Thistle-ridge-70!").get(path),
        }
    },
    then({ granted, res }) {
        granted.status == 200
        res.status == 403
        !res.text.toLowerCase().includes("auto screens")
        !res.text.includes("username")
    },
})

// test_api_rest.py: test_entity_rest_narrow_authz_allows_only_its_entity
// Does not prove: which records of its entity a user reads; an EntityFilterSet or a service limits those (8.2.2).
feature("v5.0.0-8.2.1: a grant to view one entity reads that entity, no other, and creates nothing", {
    given() { requireFixture("sec.ent.view", "Kelp-ridge-61!") },
    when() {
        const s = session({ user: "sec.ent.view", password: "Kelp-ridge-61!" })
        return {
            // one known type, not every installed application's enumerations
            allowed: s.get("/rest/e1/moqui.basic.Enumeration", { params: { enumTypeId: "ArtifactType" }, accept: "json" }),
            denied: s.get("/rest/e1/moqui.security.UserAccount", { accept: "json" }),
            created: s.post("/rest/e1/moqui.basic.Enumeration", {
                json: { enumId: "SEC_ENT_VIEW_NOPE", description: "nope" }, accept: "json",
            }),
        }
    },
    then({ allowed, denied, created }) {
        allowed.status == 200
        allowed.text.includes("AT_XML_SCREEN")
        denied.status == 403
        !denied.text.includes("currentPassword")
        created.status == 403
    },
})

// test_a01_more.py: test_view_only_cannot_open_sql_runner
// Does not prove: that every service checks its own permission; only the SQL Runner under a VIEW grant.
feature("v5.0.0-8.3.1: a user who may view Tools is refused the SQL Runner on direct request", {
    given() { requireFixture(VIEW_USER, VIEW_PASSWORD) },
    when() {
        const s = formSession(VIEW_USER, VIEW_PASSWORD)
        return {
            tools: s.get(TOOLS_PAGE),
            res: s.get("/apps/tools/SqlTui", { params: { db: "group:transactional", sql: "SELECT 1" } }),
        }
    },
    then({ tools, res }) {
        // the control: the user is signed in and may view Tools
        tools.status == 200
        // the screen's actions refuse the user (SQL_RUNNER_WEB) and the page shows why, as in Java; no query ran
        res.status == 403 || res.text.includes("does not have permission to use the SQL Runner")
        !res.text.includes("Showing all")
        !res.text.includes("Query altered")
    },
})

// test_a01_more.py: test_view_only_cannot_run_service_run_over_http. A run that is allowed redirects (302), so a
// redirect is not a denial.
// Does not prove: that every service checks its own permission; only Service Run under a VIEW grant.
feature("v5.0.0-8.3.1: a user who may view Tools is refused a service run posted directly", {
    given() { requireFixture(VIEW_USER, VIEW_PASSWORD) },
    when() {
        const s = formSession(VIEW_USER, VIEW_PASSWORD)
        const tools = s.get(TOOLS_PAGE)
        if (!s.token()) skip("no session token after the VIEW-only sign-in")
        const res = s.post("/apps/tools/Service/ServiceRun/run", {
            form: {
                serviceName: "org.moqui.impl.BasicServices.get#GeoRegionsForDropDown",
                moquiSessionToken: s.token(),
            },
        })
        return { tools, res, body: res.text.toLowerCase() }
    },
    then({ tools, res, body }) {
        // the control: the user is signed in and may view Tools
        tools.status == 200
        res.status == 401 || res.status == 403
        !body.includes("session token required")
        !body.includes("session token is missing")
    },
})

// test_a01_more.py: test_datasnapshot_view_cannot_download
// Does not prove: other download transitions; only the snapshot download under a VIEW grant.
feature("v5.0.0-8.3.1: a user who may view Tools is refused a data snapshot download", {
    given() { requireFixture(VIEW_USER, VIEW_PASSWORD) },
    when() {
        const s = formSession(VIEW_USER, VIEW_PASSWORD)
        return {
            tools: s.get(TOOLS_PAGE),
            res: s.get("/apps/tools/Data/Snapshots/downloadSnapshot", { params: { filename: "anything.zip" } }),
        }
    },
    then({ tools, res }) {
        // the control: the user is signed in and may view Tools
        tools.status == 200
        res.status == 401 || res.status == 403
    },
})

// test_api_rest.py: test_x_http_method_override_authz_uses_override_action. The GET row is the control: a VIEW user may
// read through the override, so a refusal of every override does not pass.
// Does not prove: other services' own permission checks; only the users update under a MOQUI_API VIEW grant.
feature("v5.0.0-8.3.1: a method-override header is authorized as the action it names (#action)", {
    where: [
        { action: "view", method: "GET", path: "/rest/s1/moqui/users", status: 200 },
        { action: "update", method: "PATCH", path: "/rest/s1/moqui/users/SEC_API_VIEW", status: 403 },
    ],
    given() { requireFixture("sec.api.view", "Indigo-ridge-59!") },
    when({ method, path, action }) {
        const opts = { headers: { "X-HTTP-Method-Override": method }, accept: "json" }
        if (action == "update") opts.json = { emailAddress: "sec-should-not-write@example.com" }
        return { res: session({ user: "sec.api.view", password: "Indigo-ridge-59!" }).post(path, opts) }
    },
    then({ res, status, action }) {
        res.status == status
        action != "update" || res.text.toLowerCase().includes("update") || res.text.toLowerCase().includes("not authorized")
        action != "update" || !res.text.toLowerCase().includes("create")
        action != "view" || noUserAccountSecrets(res.json())
    },
})

// An administrator may not save a list of allowed addresses on their own account that leaves out the address they work
// from: it holds for the open session too, so they would be signed out here and could not come back to mend it. A list that
// takes any address is the control, and is taken away again.
// Does not prove: the refusal of a list on a group, which asks for an administrator who can still sign in from here
// (framework AdminAccessServices), nor that an open session ends when its address leaves the list (session_tests.rs).
feature("v5.0.0-8.2.4: an administrator cannot shut their own address out of their account", {
    given() { requireFixture("john.doe", "moqui") },
    when() {
        const s = session({ user: "john.doe", password: "moqui" })
        const path = "/rest/s1/moqui/users/EX_JOHN_DOE"
        const set = (ipAllowed) => s.patch(path, { json: { ipAllowed }, accept: "json" })
        const refused = set("10.99.99.99")
        const after = s.get(path, { accept: "json" })
        try {
            return { refused, after, any: set("*.*.*.*") }
        } finally {
            set("")
        }
    },
    then({ refused, after, any }) {
        refused.status != 200
        refused.text.includes("Your own address is not among the allowed IPs")
        after.status == 200 && !after.json().ipAllowed
        any.status == 200
    },
})
