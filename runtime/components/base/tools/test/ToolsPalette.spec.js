// The palette's entity and service names (Big-Reviews1, Easy-Wins A1-15; Tools.xml shell-providers,
// moqui.tools.ToolsHomeServices.search#Artifacts): a user whose own grant opens Tools finds an entity and a service by part of
// the name, each opening its Tools page; a user Tools does not open gets nothing, whatever they type, by the service's own
// check (called here with artifact authorization off), and a text under three characters finds nothing; the shell's own
// search, with authorization on, runs it under Tools' root.
// Run: ./moq test tools --spec ToolsPalette
const SERVICE = "moqui.tools.ToolsHomeServices.search#Artifacts"
const USER = "TOOLS_PALETTE_SPEC"
const USERNAME = "tools.palette.spec"
function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function search(username, text, limit) {
    ec.user.internalLoginUser(username)
    try {
        return sys(() => Array.from(ec.service.sync().name(SERVICE).parameters({text, limit}).call()?.rows || []))
    } finally {
        ec.user.internalLoginUser("john.doe")
    }
}

spec({
    setupSpec() {
        sys(() => {
            if (ec.entity.find("moqui.security.UserAccount").condition("userId", USER).count() === 0) {
                const row = ec.entity.makeValue("moqui.security.UserAccount")
                row.setFields(
                    {userId: USER, username: USERNAME, userFullName: "Tools Palette Spec", disabled: "N"},
                    true,
                    null,
                    null
                )
                row.create()
            }
        })
    }
})

feature("a Tools user finds an entity and a service by part of the name; another user and a short text find nothing", {
    when() {
        const entity = search("john.doe", "useraccount", 5)
        const service = search("john.doe", "search#artifacts", 5)
        // the shell's palette search, as the browser asks it with authorization on: the source runs under Tools' root frame
        ec.artifactExecution.enableAuthz()
        const searched = ec.screen
            .makeTest()
            .rootScreen("component://webroot/screen/webroot.xml")
            .render("shellSearch", {text: "useraccount", groups: "Artifacts"}, null)
        const shell = JSON.parse(String(searched.output || "{}"))
        return {
            shell: Array.from(shell.groups || [])
                .filter(group => group.group == "Artifacts")
                .flatMap(group => Array.from(group.rows || []).map(row => row.title)),
            entity: entity.find(row => row.subtitle.endsWith("moqui.security.UserAccount")) || {},
            service: service.find(row => row.subtitle.endsWith(SERVICE)) || {},
            capped: search("john.doe", "moqui", 3).length,
            outsider: search(USERNAME, "useraccount", 5).length,
            short: search("john.doe", "us", 5).length
        }
    },
    then(r) {
        r.shell.includes("UserAccount")
        r.entity.title == "UserAccount"
        r.entity.url == "/qapps/tools/Schema/Entity?selectedEntity=moqui.security.UserAccount"
        r.service.title == "ToolsHomeServices.search#Artifacts"
        r.service.url == "/qapps/tools/Service/ServiceDetail?serviceName=" + encodeURIComponent(SERVICE)
        r.capped == 3
        r.outsider == 0
        r.short == 0
    }
})
