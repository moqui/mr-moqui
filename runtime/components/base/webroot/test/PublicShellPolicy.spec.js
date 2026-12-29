// The page policy of a shared page (PublicShell.xml): a page whose link's check gave a reCAPTCHA site key, as mr-boss's
// request form does, may run Google's script; any other shared page may not (v5.0.0-3.4.3).

const WEBROOT = "component://webroot/screen/webroot.xml"
const policy = (context) => {
    const res = screenTest().rootScreen(WEBROOT).render("PublicShell", { tokenRoute: { name: "r", basePath: "/r/Token", context } })
    return { errors: Array.from(res.errorMessages || []), value: res.header("Content-Security-Policy") }
}

feature("only a shared page with a reCAPTCHA site key lets Google's script in", {
    when() { return { asked: policy({ captchaSiteKey: "site-key" }), plain: policy({}) } },
    then({ asked, plain }) {
        asked.errors.length == 0 && plain.errors.length == 0
        /(^|; )script-src 'self' [^;]*https:\/\/www\.google\.com\/recaptcha\/ https:\/\/www\.gstatic\.com\/recaptcha\/(;|$)/.test(asked.value)
        // the rest of the site's policy stands
        ["object-src 'none'", "base-uri 'none'", "frame-ancestors 'none'"].every((part) => asked.value.includes(part))
        !(plain.value ?? "").includes("google")
    },
})
