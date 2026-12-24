// OWASP ASVS v5.0.0-6.4.6: with user-facade/password@admin-reset-only the two account screens offer an administrator no
// field for another's password, but the reset by mail, and say why. The services' refusals, and the setting as it ships,
// are in framework CredentialGuards.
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

feature("with password@admin-reset-only the account screens offer the reset and no password field", {
    when() {
        ec.artifactExecution.disableAuthz()
        const userId = ec.entity.find("moqui.security.UserAccount").condition("username", "john.doe").one().userId
        return withConf("user-facade/password@admin-reset-only", "true", () => ({
            detail: render("Security/UserAccount/UserAccountDetail", {userId}),
            list: render("Security/UserAccount/UserAccountList", {})
        }))
    },
    then({detail, list}) {
        detail.errors == "" && list.errors == ""
        detail.text.includes("Administrators choose no password here") && list.text.includes("Administrators choose no password here")
        !/name="newPassword/.test(detail.text) && !/name="newPassword/.test(list.text)
        // the control: both pages are there with the way that is left
        detail.text.includes("resetPassword") && list.text.includes("createUserAccountForReset") && list.text.includes('name="emailAddress"')
    }
})
