// System's XMPP servers screen (screen/System/Protocols/XmppServers.xml): a server blocked and its block lifted by the screen's
// transition, and the list as it reads.
const DOMAIN = "moqui.xmpp.XmppRemoteDomain"
const post = parameters =>
    ec.screen
        .makeTest()
        .rootScreen("component://tools/screen/System.xml")
        .render("Protocols/XmppServers/storeBlock", parameters, "post")
const row = remoteDomain => {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return ec.entity.find(DOMAIN).condition("remoteDomain", remoteDomain).one()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}

spec({
    setupSpec() {
        login("john.doe")
    },
    cleanupSpec() {
        ec.message.clearErrors()
        ec.artifactExecution.disableAuthz()
        ec.entity.find(DOMAIN).condition("remoteDomain", "like", "%.xmpp-servers.test").deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("an administrator blocks a server with a comment, lifts another's block, and the list shows both", {
    expect() {
        post({remoteDomain: "bad.xmpp-servers.test", comments: "Sends what nobody asked for"})
        post({remoteDomain: "was.xmpp-servers.test"})
        post({remoteDomain: "was.xmpp-servers.test", lift: "Y"})
        assert.ok(row("bad.xmpp-servers.test").blockedDate, "blocked")
        assert.equal(row("was.xmpp-servers.test").blockedDate, null, "lifted, and kept in the list")
        const page = ec.screen
            .makeTest()
            .rootScreen("component://tools/screen/System.xml")
            .render("Protocols/XmppServers", {})
        assert.equal(page.errorMessages.length, 0, page.errorMessages.join(" | "))
        for (const shown of ["bad.xmpp-servers.test", "Sends what nobody asked for", "was.xmpp-servers.test", "Not blocked", "Block a server"])
            assert.ok(page.output.includes(shown), "the page shows " + shown)
    }
})
