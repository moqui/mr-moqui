// What one's own pages report (screen/webroot/apps/ReportsOfUse.xml; docs/tools/Monitoring.md, Client events): everyone who is
// signed in may choose, whatever apps they have, and their choice is their own.
// Run: ./moq test webroot --spec ReportsOfUse
const page = (path, parameters, method) => {
    const str = ec.screen
        .makeTest()
        .rootScreen("component://webroot/screen/webroot.xml")
        .renderMode("qvt")
        .render("apps/ReportsOfUse" + path, Object.assign({lastStandalone: "true"}, parameters), method || null)
    ec.message.clearErrors()
    return {output: String(str.output || ""), errors: str.errorMessages.join(" | ")}
}
const system = run => {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}

feature("somebody with no app of their own chooses what their pages report", {
    when() {
        system(() =>
            ec.entity
                .makeValue("moqui.security.UserAccount")
                .setAll({userId: "REPORTS_CAROL", username: "reports.carol", userFullName: "Carol Jones", disabled: "N"})
                .createOrUpdate()
        )
        ec.user.internalLoginUser("reports.carol")
        try {
            // a server that traces browsers and collects no client events offers the tracing or nothing
            setConf("telemetry/client@level", "off")
            return withConf("telemetry/browser@enabled", "true", () => {
                const shown = page("")
                const saved = page("/saveReports", {level: "off"}, "post")
                return {
                    shown,
                    saved,
                    level: ec.user.getPreference("telemetry.client.level"),
                    choice: system(() => call("org.moqui.monitor.MonitorServices.get#ClientTelemetryChoice"))
                }
            })
        } finally {
            login("john.doe")
            system(() => {
                ec.entity.find("moqui.security.UserPreference").condition("userId", "REPORTS_CAROL").deleteAll()
                ec.entity.find("moqui.security.UserAccount").condition("userId", "REPORTS_CAROL").deleteAll()
            })
        }
    },
    then({shown, saved, level, choice}) {
        shown.errors == ""
        shown.output.includes("ClientTelemetry")
        !shown.output.includes("You do not have permission to submit this form")
        // what the tracing records is said beside the choices
        shown.output.includes("page loads, requests, moves between pages and errors")
        saved.errors == ""
        level == "off"
        choice.levelList.length == 2
        choice.level == "off"
    }
})
