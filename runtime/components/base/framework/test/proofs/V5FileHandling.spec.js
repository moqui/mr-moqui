// OWASP ASVS 5.0.0 V5 File Handling: the framework's proofs, each feature filed under the requirement its name starts
// with (docs/security/proofs/V5-File-Handling.md). Ported from Moqui Java's pytest proofs; a comment names the Python
// test, as in test/client.

// The account a proof signs in with: the run's (--param user=NAME, its password in MOQUI_TEST_PASSWORD), else in the
// fixtures profile ClientFixtures' sec.view.only.
const account = () => {
    if (params.user) return { username: params.user, password: params.password ?? "" }
    needsFixtures("an account to sign in with (or --param user=NAME and MOQUI_TEST_PASSWORD)")
    return { username: "sec.view.only", password: "Heath-ridge-83!" }
}
// A session signed in through the login form.
const formSession = (username, password) => {
    const s = session()
    const res = s.formLogin(username, password)
    assert(res.status == 302, `the login form did not sign ${username} in: HTTP ${res.status}`)
    return s
}

// test_a01_more.py: test_fop_filename_quote_stays_in_one_content_disposition
// Does not prove: mail attachment names, nor download paths other than the FOP render.
feature("v5.0.0-5.4.2: a quote in a requested file name stays inside one Content-Disposition", {
    when() {
        const { username, password } = account()
        // Print a small Tools page through the real PDF servlet. Status Flows loads no diagram until one is selected.
        const res = formSession(username, password).get("/fop/apps/tools/StatusFlows", {
            params: {filename: 'a"; x=y', lastStandalone: true}
        })
        if (res.status == 401 || res.status == 403) skip(`${username} may not render /fop/apps/tools/StatusFlows`)
        return { res, cd: res.header("Content-Disposition") ?? "" }
    },
    then({ res, cd }) {
        res.status == 200
        res.header("Content-Type").includes("application/pdf")
        cd.toLowerCase().includes("filename=")
        !cd.includes('"; x=')
        !cd.includes("\r")
        !cd.includes("\n")
    },
})

// A text field of a multipart form is held in memory, so it stops at 1 MiB; a file is read to disk past 256 KiB.
// Does not prove: the limit of a whole upload (web-protection/requests@max-upload, 2 GiB as shipped), which a deployment
// sets to what its disk holds, nor the DAV server's own.
feature("v5.0.0-5.2.1: a form's text field past its limit is refused with 413, one within it is read", {
    when() {
        const s = session()
        s.get("/Login")
        const post = (size) => s.post("/Login/login", { multipart: { username: "no.such.user", password: "x", note: "a".repeat(size) } })
        return { over: post(1024 * 1024 + 1), within: post(100 * 1024) }
    },
    then({ over, within }) {
        over.status == 413
        within.status != 413 && within.status < 500
    },
})

// Configuration in the matrix: resource-facade/malware-scan@address names the clamd that each file is sent to as it comes
// in, before it is stored (docs/Run-Deploy.md, "Malware scan"); none is set as shipped. The project's server has a
// stand-in for one (scanner in this suite's server), and a deployment is asked with the EICAR test file, which scanners
// flag by agreement: it fails where no scanner is set. The string is in two halves, so that no scanner on a developer's
// machine takes the repository for infected.
// Does not prove: that a scanner finds real malware (its vendor's claim); the ways in that are not a form's file: WebDAV,
// SFTP and a file sent in chunks, each with the scanner down and off too, are in crates/moqui-host/tests/it/malware_scan.rs,
// and mail in crates/moqui-mail/src/scan_tests.rs.
feature("v5.0.0-5.4.3: an uploaded file that the malware scanner flags is refused, one it passes is taken", {
    when() {
        const EICAR = ["X5O!P%@AP[4\\PZX54(P^)7CC)7}$EICAR", "-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*"].join("")
        // a 1x1 PNG, which the server keeps for good: in a deployment a text in its place, which passes the scan and is then
        // refused as no image
        const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
        const plain = profile == "fixtures" ? { base64: PNG } : { text: "an ordinary text" }
        const { username, password } = account()
        const s = formSession(username, password)
        const upload = (file) => s.post("/richTextImage", {
            multipart: { contentFile: Object.assign({ fileName: "picture.png", contentType: "image/png" }, file) }, accept: "json" })
        const flagged = upload({ text: EICAR })
        const passed = upload(plain)
        return { flagged, passed }
    },
    then({ flagged, passed }) {
        flagged.status == 422
        flagged.text.includes("the check for malware found something in it")
        // the name of what was found is the operators', in the log and moqui.security.MalwareFinding
        !/eicar/i.test(flagged.text)
        profile == "fixtures" ? passed.status == 200 && passed.json().url.includes("/richTextImage/") : passed.status == 400
    },
})
