// Web protection's limits on one client, met from outside with no proxy between (webapp-list/webapp[webroot]/web-protection):
// connections, methods, uploads, anonymous git and the ban for failed sign-ins. ./moq test-limits runs this spec, against a server
// whose client is not on loopback, which the default client-rule exempts; the values are the default conf's. Anywhere
// else it skips: it is opt-in (--param limits=yes), as its last feature gets this client banned for fifteen minutes.
//
// The limits an ASVS requirement names are proofs (test/proofs: requests 2.4.1, sign-ins 6.3.1, and the client's address
// 15.3.4), and the tarpits are test/acceptance/client/SecurityTarpit; ./moq test-limits runs both. How
// each limit counts is tested in Rust (crates/moqui-host/src/guard_tests.rs, http/upload_tests.rs), and the same ban
// behind a trusted proxy in crates/moqui-host/tests/it/web_protection.rs.

spec({
    setupSpec() {
        if (params.limits != "yes") skip("opt-in, as it gets this client banned: ./moq test-limits (--param limits=yes)")
    },
})

const page = () => session().get("/Login")
// What became of `count` raw requests sent at once, each on a connection of its own and none ever finished: "held" when
// the server was still waiting for the rest of it after `hold` seconds, else the status it answered, or "closed".
const unfinished = (count, text, hold) => parallel(count, (index, args) => {
    try {
        const res = http.raw(args.text, { cookies: false, timeout: args.hold })
        return res.status == 0 ? "closed" : res.status
    } catch (e) {
        return /no answer/.test(e.message) ? "held" : "closed"
    }
}, { text, hold }, { timeout: 60 })
const count = (results, what) => results.filter((result) => result == what).length

// connections@max-per-client 64. A connection past it is closed before it is read, and one that ends gives its place
// back.
feature("a client's connections past 64 at once are closed, and it is served again when they end", {
    when() {
        const { results, errors } = unfinished(80, `GET /Login HTTP/1.1\r\nHost: ${server.host}\r\n`, 3)
        return { results, errors, after: page() }
    },
    then({ results, errors, after }) {
        errors.length == 0
        count(results, "held") <= 64
        count(results, "held") >= 56
        count(results, "closed") >= 16
        after.status == 200
    },
})

// requests@methods. The list alone refuses SEARCH of /dav/: without web protection the DAV server asks it to sign in, as
// it does here for PROPFIND, which is on the list. The refusal names the list in Allow.
feature("a method that is not on web protection's list is answered 405 before the route that would take it", {
    when() {
        const s = session()
        return { listed: s.request("PROPFIND", "/dav/"), other: s.request("SEARCH", "/dav/") }
    },
    then({ listed, other }) {
        // the control: a method on the list reaches the DAV server
        listed.status == 401
        other.status == 405
        (other.header("Allow") ?? "").split(", ").includes("PROPFIND")
        !(other.header("Allow") ?? "").includes("SEARCH")
    },
})

// requests@max-uploads-per-client 16, for uploads with no user: each here says 1000 bytes follow and sends the first
// part's head. The ones past the limit are refused at once, while the others are still arriving.
feature("a client's uploads past 16 at once are answered 503, and it uploads again when they end", {
    when() {
        const boundary = "limit-proof"
        const part = `--${boundary}\r\nContent-Disposition: form-data; name="a"\r\n\r\n`
        const { results, errors } = unfinished(24, `POST /upload HTTP/1.1\r\nHost: ${server.host}\r\n` +
            `Content-Type: multipart/form-data; boundary=${boundary}\r\nContent-Length: 1000\r\n\r\n${part}`, 3)
        const after = session().post("/upload", { multipart: { a: "1" }, csrf: false })
        return { results, errors, after }
    },
    then({ results, errors, after }) {
        errors.length == 0
        count(results, "held") == 16
        count(results, 503) == 8
        // the control: a whole upload is read, and answered as the path that is not there
        after.status != 503
    },
})

// rate-limit git-anonymous: 120 a minute with a burst of 240, of requests with no credentials to a repository's paths.
// Each of the 20 clients stops at its first 429, so the refusals stay far under the abuse ban.
feature("anonymous git requests are answered 429 past their limit; other requests and a signed-in client are not", {
    when() {
        const path = "/git/limit/none.git/info/refs?service=git-upload-pack"
        const { results, errors } = parallel(20, (index, args) => {
            for (let i = 0; i < 40; i++) {
                const res = http.get(args.path)
                if (res.status == 429) return { sent: i, retry: Number(res.header("Retry-After")) }
            }
            return { sent: 40, retry: null }
        }, { path }, { timeout: 60 })
        return {
            results, errors,
            again: session().get(path),
            signedIn: session().get(path, { basic: ["john.doe", "moqui"] }),
            other: page(),
        }
    },
    then({ results, errors, again, signedIn, other }) {
        errors.length == 0
        results.reduce((total, result) => total + result.sent, 0) >= 240
        results.some((result) => result.retry > 0)
        again.status == 429
        signedIn.status != 429
        other.status == 200
    },
})

// ban auth-failure: 20 failed sign-ins in ten minutes, however they come, here wrong Basic credentials of users that do
// not exist, which the sign-in limit (POST of the sign-in paths) does not count. Last: the client stays banned.
feature("a client whose sign-ins keep failing is banned, for the sign-in page and the right password too", {
    when() {
        const statusOf = (send) => { try { return send().status } catch (e) { return `closed: ${e.message}` } }
        const read = (basic) => statusOf(() => session().get("/rest/s1/moqui/basic/enumTypes", { basic }))
        const before = statusOf(page)
        const tries = []
        while (tries.length < 25 && tries.every((status) => status == 401)) {
            tries.push(read([`limit.unknown.${Date.now()}.${tries.length}`, "NotAPassword1!"]))
        }
        return { before, tries, page: statusOf(page), right: read(["john.doe", "moqui"]) }
    },
    then({ before, tries, page, right }) {
        // the control: served until its failures are counted
        before == 200
        tries[0] == 401
        tries.length <= 21
        tries[tries.length - 1] != 401
        page != 200
        right != 200
    },
})
