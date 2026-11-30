// The quick switcher on the web (plans/archive/Comms-Messaging.md §3, "Done when"): in Comms, Mod+K, two letters and Enter open a
// room. The room created for this walk is found by its two-letter prefix through the server's palette
// (shellSearch, search#PaletteRooms), whose Chat rooms lead while Comms is the current app, with no # prefix. The same
// walk in the desktop app's shell is ChatDesktop. Comms is the server's comms app (calls.appRoot of the page's config):
// BasicComms alone, or an app that mounts it, such as BOSS's Comms, which hides BasicComms from the launcher, so BasicComms
// is then no app of the shell's and has no lead group. An acceptance test (a walk against the suite's server):
// ./moq accept basic-comms --spec ChatPalette
let page = null

spec({
    timeout: 60,
    setupSpec() {
        page = browser.newPage({user: "john.doe", timeout: 30})
        page.allowProblems(/userPhoto\?userId=/)
    }
})

feature("in Comms, Mod+K, two letters and Enter open a room", {
    when() {
        // the comms app of this server (/qapps/BasicComms, or /qapps/Comms with BOSS)
        page.goto("/qapps/BasicComms/Chat")
        page.locator(".m-chat-root").waitFor({timeout: 20})
        const appRoot = page.evaluate(() => (window.moqui.config && window.moqui.config.calls && window.moqui.config.calls.appRoot) || "/qapps/BasicComms")
        if (appRoot !== "/qapps/BasicComms") {
            page.goto(appRoot + "/Chat")
            page.locator(".m-chat-root").waitFor({timeout: 20})
        }
        const expected = page.evaluate(async root => {
            const name = "Qz palette " + Date.now()
            const result = await window.moqui.request(root.replace(/^\/qapps/, "/apps") + "/Chat/createRoom", {
                method: "POST", params: {roomName: name, roomTypeEnumId: "private", encrypted: false}
            })
            if (!result.json.chatRoomId) throw new Error("Could not create the palette room")
            return {id: result.json.chatRoomId, name}
        }, appRoot)
        const lead = page.evaluate(() => window.moqui.webrootVue.paletteLead.slice())
        page.keyboard.press("Control+K")
        page.waitFor(() => document.getElementById("m-palette-input") === document.activeElement, {timeout: 10})
        page.keyboard.type("qz")
        page.keyboard.press("Enter")
        page.waitForURL(/chatRoomId=/, {timeout: 15})
        const url = page.url()
        const roomId = decodeURIComponent((/[?&]chatRoomId=([^&#]*)/.exec(url) || [])[1] || "") || null
        const roomName = page.evaluate(id => window.moqui.request(id[1].replace(/^\/qapps/, "/apps") + "/Chat/room", {params: {chatRoomId: id[0]}})
            .then(result => (result.json && result.json.room && result.json.room.roomName) || null), [roomId, appRoot])
        return {lead, expected, roomId, roomName, appRoot, path: url.replace(/^[a-z]+:\/\/[^/]+/, "").split("?")[0]}
    },
    then({lead, expected, roomId, roomName, appRoot, path}) {
        lead.includes("Rooms")
        roomId == expected.id
        roomName == expected.name
        path == appRoot + "/Chat"
    }
})
