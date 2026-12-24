// OWASP ASVS 5.0.0 V1 Encoding and Sanitization: the framework's proofs, each feature filed under the requirement its
// name starts with (docs/security/proofs/V1-Encoding-and-Sanitization.md). Ported from Moqui Java's pytest proofs; a
// comment names the Python test, as in test/client.

// The account a proof signs in with: the run's (--param user=NAME, its password in MOQUI_TEST_PASSWORD), else in the
// fixtures profile the demo data's john.doe.
const account = () => {
    if (params.user) return { username: params.user, password: params.password ?? "" }
    needsFixtures("an account to sign in with (or --param user=NAME and MOQUI_TEST_PASSWORD)")
    return { username: "john.doe", password: "moqui" }
}

// test_a05_injection.py: test_sql_looking_preference_is_stored_as_data
// Does not prove: any query but the preference store's; the raw SQL paths are proved in-process.
feature("v5.0.0-1.2.4: a SQL-looking value is stored and read back as data", {
    when() {
        const { username, password } = account()
        const s = session()
        s.login(username, password)
        const key = "secSqliHttp"
        const sqli = "' OR '1'='1"
        const set = s.post("/apps/setPreference", { form: { preferenceKey: key, preferenceValue: sqli } })
        const prefs = s.get("/apps/getPreferences", { params: { keyRegexp: key } })
        s.post("/apps/setPreference", { form: { preferenceKey: key, preferenceValue: "" } })
        return { set, prefs, key, sqli }
    },
    then({ set, prefs, key, sqli }) {
        set.status != 401
        set.status != 403
        prefs.status == 200
        prefs.text.includes(sqli)
        prefs.json()[key] == sqli
        !prefs.text.toLowerCase().includes("syntax error")
        !prefs.text.toLowerCase().includes("sql exception")
    },
})

// The page's settings are one JSON block in a script element (webroot/screen/includes/WebrootVue.qvt.html.fancy), with the
// user's own preferences in it; /apps/getPreferences answers the same as JSON. The value ends a string, an object and a
// script element, so written as it is it would add a member to either and a script to the page.
// Does not prove: a page of an application that writes its own script, nor JSON kept in a record (the ETL run's audit
// row, which names a target of the caller's: `the_run_audit_detail_is_json_with_each_value_under_its_key`).
feature("v5.0.0-1.2.3: a value with quotes and a script tag stays one value of the page's JSON and of an answer's", {
    when() {
        const { username, password } = account()
        const s = session()
        s.login(username, password)
        const key = "secJsonHttp"
        const value = `","admin":true,"x":"{\\"</script><script>window.proof=1</script>\u2028`
        const set = (preferenceValue) => s.post("/apps/setPreference", { form: { preferenceKey: key, preferenceValue } })
        set(value)
        const answer = s.get("/apps/getPreferences", { params: { keyRegexp: key } })
        const page = s.get("/qapps")
        set("")
        const [, block] = page.text.match(/<script type="application\/json" id="moqui-config">([\s\S]*?)<\/script>/) ?? []
        return { answer, page, key, value, config: block ? JSON.parse(block) : null }
    },
    then({ answer, page, key, value, config }) {
        answer.status == 200
        answer.json()[key] == value
        Object.keys(answer.json()).join() == key
        page.status == 200
        config != null
        config.preferences[key] == value
        config.admin === undefined
        !page.text.includes("window.proof=1</script>")
    },
})
