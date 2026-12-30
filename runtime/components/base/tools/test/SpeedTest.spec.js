// The database speed test (Tools, Database) runs on its button's POST alone, for a number of calls that is not too many: a page
// that another site has an administrator's browser load does none of it. A run's results show once.
// Does not prove: that a run measures anything (the smallest renders two dashboards, seconds of work); its results are made here.
// Run: ./moq test tools --spec SpeedTest
function render(path, parameters, method) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        const str = ec.screen.makeTest().rootScreen("component://tools/screen/Tools/Database/SpeedTest.xml").render(path, parameters, method)
        const errors = (str.errorMessages || []).join("; ")
        ec.message.clearErrors()
        return { output: String(str.output || ""), errors, status: str.status, kept: ec.web.sessionAttributes.get("speedTestResults") ?? null }
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}

spec({
    setupSpec() { ec.user.internalLoginUser("john.doe") },
    cleanupSpec() { ec.user.logoutUser() },
})

feature("the speed test runs on its POST alone, for 2,000 calls at most, and shows its results once", {
    when() {
        const opened = render("", { baseCalls: "1" }, null)
        const asked = render("speedTest", { baseCalls: "1" }, "get")
        const refused = ["2001", "0", "many"].map((baseCalls) => render("speedTest", { baseCalls }, "post"))
        ec.web.sessionAttributes.speedTestResults = JSON.stringify({ baseCalls: 20, seconds: 1.5, results: [{ operation: "one PK", entity: "a.Row", calls: 20,
            milliseconds: 5, msPerCall: 0.25, callsPerSecond: 4000 }] })
        return { opened, asked, refused, shown: render("", {}, null), again: render("", {}, null) }
    },
    then({ opened, asked, refused, shown, again }) {
        opened.errors == ""
        opened.output.includes(">Run</button>")
        !opened.output.includes("Total Time")
        opened.kept == null
        asked.status == 405
        asked.kept == null
        refused.every((one) => one.errors.includes("from 1 to 2,000") && one.kept == null)
        shown.output.includes("Total Time 1.50s")
        // the mark by which the browser offers them to be copied when an answer the user did not ask for takes them away; not on the page without results
        shown.output.includes("m-shown-once")
        !again.output.includes("m-shown-once")
        shown.output.includes("4,000.00")
        !again.output.includes("Total Time")
    },
})
