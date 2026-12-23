// The second factors of a user's page (System, Security, User Account, the user): a factor that passed its end date with
// nobody ending it is still asked for at a sign-in with no other (docs/security/Sign-In-Pathways.md), so the page lists it,
// to be removed. Which factors those are is the framework's factor_tests.rs and SignInCodes spec.
// Run: ./moq test tools --spec UserFactors
const USER = "USERFACTORS_SPEC", FACTOR = "moqui.security.UserAuthcFactor"
const day = days => new Date(Date.now() + days * 86400000)
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.createOrUpdate()
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserAccount", {userId: USER, username: "userfactors.spec", userFullName: "Factors Person", disabled: "N"})
        const factor = (factorId, thruDate) => make(FACTOR, {factorId, userId: USER, factorTypeEnumId: "UafTotp", needsValidation: "N",
            factorOption: ec.user.totpSecret(), fromDate: day(-400), thruDate})
        factor("USERFACTORS_RAN_OUT", day(-35)) // a year after its setup, which nobody chose
        factor("USERFACTORS_ENDED", day(-30)) // an end somebody gave it
    },
    cleanupSpec() {
        ec.entity.find(FACTOR).condition("userId", USER).deleteAll()
        ec.entity.find("moqui.security.UserAccount").condition("userId", USER).deleteAll()
    },
})

feature("the user page lists a factor that only ran out, and not one that was ended", {
    when() {
        const page = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").renderMode("html")
            .render("Security/UserAccount/UserAccountDetail", {userId: USER}, null)
        return {output: page.output, errors: Array.from(page.errorMessages || [])}
    },
    then({output, errors}) {
        errors == []
        output.includes("USERFACTORS_RAN_OUT")
        !output.includes("USERFACTORS_ENDED")
    },
})
