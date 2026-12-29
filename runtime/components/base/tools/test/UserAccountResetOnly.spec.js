// OWASP ASVS v5.0.0-6.4.6: with user-facade/password@admin-reset-only the two account screens offer an administrator no
// field for another's password, but the reset by mail, and say why. The services' refusals, and the setting as it ships,
// are in framework CredentialGuards. On the same render, what stands beside a private topic is in the reader's language.
// And Login As on the same screen answers with an address the browser loads.
// Run: ./moq test tools --spec UserAccountResetOnly
function render(path, parameters) {
    const result = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").renderMode("html").render(path, parameters, null)
    return {errors: (result.errorMessages || []).join("\n"), text: String(result.output || "")}
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
    },
    cleanupSpec() {
        ec.user.logoutUser()
    }
})

feature("with password@admin-reset-only the account screens offer the reset and no password field, and a private topic says so in the reader's language", {
    when() {
        ec.artifactExecution.disableAuthz()
        const userId = ec.entity.find("moqui.security.UserAccount").condition("username", "john.doe").one().userId
        const words = {original: "(private: All only for a user in its audience)", locale: "xx"}
        ec.entity.makeValue("moqui.basic.LocalizedMessage").setAll({...words, localized: "(xx private)"}).createOrUpdate()
        try {
            ec.user.setLocale("xx")
            return withConf("user-facade/password@admin-reset-only", "true", () => ({
                detail: render("Security/UserAccount/UserAccountDetail", {userId}),
                list: render("Security/UserAccount/UserAccountList", {})
            }))
        } finally {
            ec.user.setLocale(null)
            ec.entity.find("moqui.basic.LocalizedMessage").condition(words).deleteAll()
        }
    },
    then({detail, list}) {
        detail.errors == "" && list.errors == ""
        detail.text.includes("Administrators choose no password here") && list.text.includes("Administrators choose no password here")
        !/name="newPassword/.test(detail.text) && !/name="newPassword/.test(list.text)
        detail.text.includes(" (xx private)") && !detail.text.includes("(private:")
        // the control: both pages are there with the way that is left
        detail.text.includes("resetPassword") && list.text.includes("createUserAccountForReset") && list.text.includes('name="emailAddress"')
    }
})

feature("Login As answers with an address the browser loads, so the page is the other user's", {
    when() {
        ec.artifactExecution.disableAuthz()
        const target = "login.as.spec"
        ec.service.sync().name("create#moqui.security.UserAccount").parameters({userId: "LOGIN_AS_SPEC", username: target, userFullName: "Login As", disabled: "N"}).call()
        // the administrator confirmed who they are, which the login asks for
        ec.service.sync().name("org.moqui.sso.RecentAuthServices.reauthenticate#User").parameters({password: "moqui"}).call()
        // as the shell asks
        const out = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").header("Accept", "application/json")
            .render("Security/UserAccount/UserAccountDetail/loginAs", {loginAsUsername: target}, "post")
        const now = ec.user.username
        ec.user.internalLoginUser("john.doe")
        return {target, now, errors: (out.errorMessages || []).join("; "), answer: JSON.parse(String(out.output || "{}"))}
    },
    then({target, now, errors, answer}) {
        errors == ""
        now == target
        answer.redirectUrl.endsWith("/")
        answer.screenUrl == null
    }
})
