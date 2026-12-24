// OWASP ASVS 5.0.0 V13 Configuration: the framework's proofs, each feature filed under the requirement its name starts
// with (docs/security/proofs/V13-Configuration.md). Ported from Moqui Java's pytest proofs; a comment names the Python
// test, as in test/client.

// A user of test/ClientFixtures.spec.js or of the demo data, signed in over REST in a session of its own and never
// logged out (a REST logout ends every session of the user); in the deployment profile the feature skips.
const requireFixture = (username, password) => {
    needsFixtures(`the user ${username}`)
    const res = session().post("/rest/login", { form: { username, password }, accept: "json", csrf: false })
    if (res.status == 401) skip(`${username} is not on this server: the fixtures profile needs the demo data and the users of test/ClientFixtures.spec.js (moqui test framework --spec ClientFixtures --db existing), or --serve`)
    return res
}

// The matrix has this as Configuration: a deployment from ./moq archive or the binary has no .git, and a checkout's is
// readable by server scripts; a name starting with "." is never served (screen/static_files.rs safe_segments).
// Does not prove: what a proxy in front serves from its own document root.
feature("v5.0.0-13.4.1: no source-control metadata is served: /.git and the like are not found", {
    when() {
        const s = session()
        return {
            page: s.get("/Login"),
            answers: ["/.git/HEAD", "/.git/config", "/.git/index", "/.git/", "/.svn/entries", "/.hg/store/00manifest.i",
                "/static/.git/HEAD"].map((path) => ({ path, res: s.get(path) })),
        }
    },
    then({ page, answers }) {
        // the control: the server serves its pages
        page.status == 200
        answers.every(({ res }) => res.status != 200 || !/ref: refs\/|\[core\]|repositoryformatversion/.test(res.text))
        answers.every(({ res }) => res.status >= 300)
    },
})

// test_api_rest.py: test_rest_schema_without_permission_is_403. The anonymous row stands for
// test_rest_schema_anonymous_is_401, whose /rest/entity.swagger is not built here. /rest/entity.json checks the sign-in,
// then REST_SCHEMA. sec.api.view has MOQUI_API VIEW and not REST_SCHEMA; the seed data grants REST_SCHEMA to ADMIN,
// which the demo data's john.doe holds, and its row reads one entity's document on the same route.
// Does not prove: /status, /health and /metrics off the status list, the next feature's.
feature("v5.0.0-13.4.5: the entity REST schema is served only with REST_SCHEMA: #who", {
    where: [
        { who: "anonymous is 401", username: null, path: "/rest/entity.json", status: 401, marker: "Authentication required for REST schema" },
        { who: "without REST_SCHEMA is 403", username: "sec.api.view", password: "Indigo-ridge-59!", path: "/rest/entity.json", status: 403, marker: "Not authorized for REST schema" },
        { who: "ADMIN with REST_SCHEMA is 200", username: "john.doe", password: "moqui", path: "/rest/entity.json/moqui.basic.Enumeration", status: 200, marker: "enumId" },
    ],
    given({ username, password }) { if (username) requireFixture(username, password) },
    when({ username, password, path }) {
        const s = username ? session({ user: username, password }) : session()
        return { res: s.get(path, { accept: "json" }) }
    },
    then({ res, status, marker }) {
        res.status == status
        res.text.includes(marker)
        status == 200 || !res.text.includes("\"enumId\"")
    },
})

// /status, /health and /metrics answer only loopback and webapp-list/webapp[webroot]@status-ips (127.0.0.1 by default;
// moqui-core web/status.rs). The project's test server takes its clients as loopback, which is allowed, so this is a
// deployment's proof, run from an address that is not one of its monitors', and by ./moq test-limits. That loopback is
// answered is test/client SecurityAccess "A01 /status from loopback is JSON ...".
// Does not prove: what a proxy in front answers itself, nor a deployment that lists the address the run comes from.
feature("v5.0.0-13.4.5: the status pages tell an address off the status list nothing", {
    given() {
        if (profile == "fixtures") skip("the project's test server takes its clients as loopback, which may read the status pages: a deployment's proof (./moq test-limits)")
        if (["127.0.0.1", "localhost", "::1", "[::1]"].includes(server.host)) skip("this run is on the server's own machine, by loopback: a proof for a client elsewhere")
    },
    when() {
        const s = session()
        return {
            page: s.get("/Login"),
            answers: ["/status", "/health", "/metrics"].map((path) => ({ path, res: s.get(path) })),
        }
    },
    then({ page, answers }) {
        // the control: the server serves its pages to this client
        page.status == 200
        // each is refused, as not found
        answers.every(({ res }) => res.status >= 400)
    },
})

// A static file is sent only when the path names a regular file (screen/static_files.rs file_under); a directory of
// /js, /css, /libs or /images has no index page. WebDAV lists folders, but only to a signed-in user, by design.
// Does not prove: the WebDAV and /resources listings for signed-in users (intended), nor what a proxy in front serves from
// a document root of its own.
feature("v5.0.0-13.4.3: a static directory's path lists nothing; its files are served", {
    when() {
        const s = session()
        return {
            files: ["/js/MoquiLib.js", "/favicon.ico"].map((path) => ({ path, res: s.get(path) })),
            dirs: ["/js", "/js/", "/css/", "/libs/", "/libs/vue/", "/libs/quasar/lang/", "/libs/fontawesome/css/", "/images/"]
                .map((path) => ({ path, res: s.get(path) })),
            dav: s.request("PROPFIND", "/dav/", { headers: { Depth: "1" } }),
        }
    },
    then({ files, dirs, dav }) {
        // the control: the files in those directories are served
        files.every(({ res }) => res.status == 200)
        dirs.every(({ res }) => res.status >= 400)
        dirs.every(({ res }) => !/MoquiLib\.js|vue\.global|Index of|<a href=/i.test(res.text))
        dav.status >= 400
        !dav.text.includes("multistatus")
    },
})

// No route answers TRACE: a screen and a transition refuse it themselves (render.rs refused_method: SEC-WEB-89), REST and
// the static files take only their own methods, and the host's routes only theirs. Web protection's requests@methods list
// refuses it before any of them where it is on; that list by itself is test/client ClientLimits "a method ..."
// (./moq test-limits).
// Does not prove: the other listeners (gRPC, the cluster's), nor what a proxy in front answers itself.
feature("v5.0.0-13.4.4: a TRACE request is refused, not answered with the page or the request", {
    when() {
        const marker = `proof-trace-${Date.now()}`
        const s = session()
        return {
            page: s.get("/Login"),
            traces: ["/Login", "/", "/apps", "/status", "/health", "/rest/login", "/js/MoquiLib.js"].map((path) =>
                ({ path, res: s.request("TRACE", path, { headers: { "X-Proof-Trace": marker } }) })),
            marker,
        }
    },
    then({ page, traces, marker }) {
        // the control: the page is there for a GET
        page.status == 200
        traces.every(({ res }) => res.status == 405)
        traces.every(({ res }) => !res.text.includes(marker) && !res.text.includes("<title>"))
    },
})

// On an instance whose purpose is dev these are served, so the proof fails there, as it should. That a conf that names no
// purpose is production is the Rust proof's (context::component::tests).
// Does not prove: that no debug setting of an application is on.
feature("v5.0.0-13.4.2: a production instance serves none of the development app, its files or its tools", {
    when() {
        const s = session()
        return {
            page: s.get("/Login"),
            answers: ["/devstatic/DevAide.js", "/devstatic", "/apps/dev", "/qapps/dev", "/rest/s1/dev"].map((path) => ({ path, res: s.get(path) })),
        }
    },
    then({ page, answers }) {
        page.status == 200
        // not there, or a sign-in first, never its content
        answers.filter(({ res }) => res.status < 300).map(({ path }) => path) == []
        answers.filter(({ path }) => path.startsWith("/devstatic")).every(({ res }) => res.status == 404)
    },
})

// Each of these files is in the framework's own web directory: the version of a library, the notes of a directory and the
// list of the libraries with their versions and hashes. The libraries' licence notices are served, which their licences ask
// for, though Markdown is a type no page loads. The Rust test has the types and the setting that adds
// one (screen::tests::files a_file_of_a_type_no_page_loads_...).
// Does not prove: a type the deployment added (webapp@static-types-append), nor what a proxy in front serves itself.
feature("v5.0.0-13.4.7: a file of a type no page loads is not served from the web directory", {
    when() {
        const s = session()
        const status = (paths) => paths.map((path) => `${path} ${s.get(path).status}`)
        return {
            served: status(["/js/MoquiLib.js", "/css/WebrootVue.qvt.css", "/favicon.ico", "/manifest.webmanifest", "/libs/licenses/OFL-1.1.txt", "/libs/NOTICES.md",
                "/libs/excalidraw/library/flowchart.excalidrawlib"]),
            refused: status(["/libs/vue/VERSION", "/README.md", "/js/README.md", "/libs/MANIFEST.json"]),
        }
    },
    then({ served, refused }) {
        served.filter((line) => !line.endsWith(" 200")) == []
        refused.filter((line) => !line.endsWith(" 404")) == []
    },
})

// What a server says of itself to anyone: the headers of its answers, and the MCP server's public card where that is on,
// whose schema requires a version (the major number alone). The SSH greeting, Git's agent and the XMPP version query are
// the Rust tests' (ssh_is_switched_off_and_on_..., push_tests, a_node_has_no_software_version_to_answer).
// Does not prove: the version a signed-in user sees in the account menu, which webapp@show-version turns off.
feature("v5.0.0-13.4.6: no answer to a stranger names the version of a server part", {
    when() {
        const s = session()
        const answers = ["/Login", "/js/MoquiLib.js", "/no/such/page", "/rest/s1/moqui/basic/enums", "/dav/", "/mcp"].map((path) => s.get(path))
        const card = s.get("/mcp/server-card", { accept: "json" })
        return {
            named: answers.flatMap((res) => ["Server", "X-Powered-By", "X-Runtime", "Via"].filter((name) => res.header(name) != null)
                .map((name) => `${res.url} ${name}: ${res.header(name)}`)),
            card: card.status == 200 ? String(card.json().version) : "",
            checked: answers.every((res) => res.status > 0),
        }
    },
    then({ named, card, checked }) {
        checked
        named == []
        /^\d*$/.test(card)
    },
})
