// A page that takes part in a call in its own way (docs/ui/Qvt-Client.md, "Calls on a page of your own"), with real media
// between two browsers and Chromium's fake devices: a member of a room joins its meeting to listen, with no device asked
// for, while the host on the call page hears and sees them come; turns the microphone on, then the camera; hears the host
// more quietly; asks for the host's picture only while a wish wants it; and follows the board on the stage as a picture.
// Then the desktop client's app window (a stand-in host): a call through a screen's transitions is that window's, one
// without them opens in the main window, whose lobby opens no device for one who joins to listen; a muted one on hold comes
// back muted; and after a reload the call is left by the transitions it was joined through.
// Run: ./moq accept basic-comms --spec CallOnOwnPage
const MEMBER = "calls.client.b", PASSWORD = "Meadow-quartz-43!"
let host = null, member = null

// the video frames decoded and the width they have, over a second
const picture = page => page.evaluate(async () => {
    const read = async () => {
        const out = {frames: 0, width: 0}
        ;(await moqui.call.pc.getStats()).forEach(s => {
            if (s.type === "inbound-rtp" && s.kind === "video") { out.frames += s.framesDecoded || 0; out.width = Math.max(out.width, s.frameWidth || 0) }
        })
        return out
    }
    const before = await read()
    await new Promise(done => setTimeout(done, 1000))
    const after = await read()
    return {frames: after.frames - before.frames, width: after.width}
})
const until = (what, read, ready) => {
    let last = null
    for (let i = 0; i < 15; i++) {
        last = read()
        if (ready(last)) return last
    }
    throw new Error(what + ": " + JSON.stringify(last))
}

spec({
    requires: ["rtc"],
    setupSpec() {
        host = browser.newPage({user: "john.doe", timeout: 30})
        member = browser.newPage({user: MEMBER, password: PASSWORD, timeout: 30})
        for (const page of [host, member]) page.allowProblems(/userPhoto\?userId=/)
    }
})

// a meeting of a new room of the two, the host in it; its callSessionId
const openMeeting = memberId => {
    const id = host.evaluate(async (memberId) => {
        const chat = await moqui.request("/apps/BasicComms/Chat/createRoom", {method: "POST",
            params: {roomTypeEnumId: "private", encrypted: false, roomName: "Own page " + Date.now(), memberUserIds: memberId}})
        const link = await moqui.call.request("createCallLink", {name: "Own page", chatRoomId: chat.json.chatRoomId, policy: "link"})
        const opened = await moqui.call.request("openCallLink", {callLinkId: link.callLinkId})
        moqui.call.open(opened.callSessionId)
        await moqui.call.join(opened.callSessionId, opened.callLegId, {video: true})
        return opened.callSessionId
    }, memberId)
    host.waitFor(() => moqui.call.state.phase === "connected", {timeout: 25})
    return id
}
// what the page asks the browser for, from here on
const countAsks = page => page.evaluate(() => {
    const media = navigator.mediaDevices, ask = media.getUserMedia.bind(media)
    window.asked = []
    media.getUserMedia = wanted => { asked.push(Object.keys(wanted).filter(kind => wanted[kind]).join("+")); return ask(wanted) }
    return true
})
const HEARS = () => moqui.call.state.phase === "connected" && Object.values(moqui.call.state.remotes).some(r => r.stream && r.stream.getAudioTracks().length)

feature("a member of a room's meeting listens first, speaks and shows themself later, and takes only what the page shows", {
    when() {
        host.goto("/qapps/BasicComms/Calls")
        member.goto("/qapps/BasicComms/Home")
        const memberId = member.evaluate(() => moqui.call.me)
        const meeting = openMeeting(memberId)

        countAsks(member)
        const joined = member.evaluate(async (id) => {
            const json = await moqui.call.joinCall(id, {through: "/apps/BasicComms/Calls", listenOnly: true})
            return {leg: !!json.callLegId, error: moqui.call.state.error}
        }, meeting)
        member.waitFor(() => Object.values(moqui.call.state.remotes).some(r => r.stream && r.stream.getVideoTracks().length && r.stream.getAudioTracks().length), {timeout: 25})
        const seenMuted = host.waitFor(() => Object.values(moqui.call.state.remotes).some(r => r.muted && !r.stream), {timeout: 10})
        const askedToListen = member.evaluate(() => asked.slice())

        // the host's voice at three tenths, on the element the call's dock plays it with
        const heard = member.evaluate(async () => {
            const leg = Object.keys(moqui.call.state.remotes)[0]
            moqui.call.setVolume(leg, 0.3)
            await new Promise(done => setTimeout(done, 50))
            return Array.from(document.querySelectorAll(".m-call-dock > audio")).filter(el => el.srcObject).map(el => el.volume)
        })

        // the call's window put away and nothing wished for: no picture; then a small one, then the large one
        member.evaluate(() => {
            window.leg = Object.keys(moqui.call.state.remotes)[0]
            const float = moqui.floats.find("call", moqui.call.state.current)
            if (float) moqui.floats.close(float.id)
            window.wish = moqui.call.wish("test")
            wish.set({})
            return true
        })
        const none = until("no picture", () => picture(member), p => p.frames === 0)
        member.evaluate(() => { wish.set({[leg]: {camera: "low"}}); return true })
        const small = until("a small picture", () => picture(member), p => p.frames > 0)
        member.evaluate(() => { wish.set({[leg]: {camera: "high"}}); return true })
        const large = until("a large picture", () => picture(member), p => p.frames > 0 && p.width > small.width)

        const spoke = member.evaluate(() => moqui.call.addAudio())
        const heardAtHost = host.waitFor(() => Object.values(moqui.call.state.remotes).some(r => !r.muted && r.stream && r.stream.getAudioTracks().length), {timeout: 15})
        member.evaluate(() => moqui.call.toggleVideo())
        const seenAtHost = host.waitFor(async () => {
            let frames = 0
            ;(await moqui.call.pc.getStats()).forEach(s => { if (s.type === "inbound-rtp" && s.kind === "video") frames += s.framesDecoded || 0 })
            return frames > 5
        }, {timeout: 20})
        const askedLater = member.evaluate(() => asked)

        // the board on the stage, as a picture on the member's page
        host.evaluate(async (id) => {
            const board = await moqui.call.request("createMeetingBoard", {callSessionId: id, pageName: "Own page board"})
            await moqui.call.requestPresentation("board", board.wikiPageId)
            return true
        }, meeting)
        member.waitFor(() => moqui.call.state.stage.kind === "board", {timeout: 15})
        const before = member.evaluate(async () => {
            const state = moqui.call.state, loaded = !!window.MoquiBoardEditor
            window.address = "/apps/BasicComms/Boards/Board?wikiPageId=" + state.stage.wikiPageId + "&callSessionId=" + state.current + "&callLegId=" + state.legId
            window.wall = document.createElement("canvas")
            window.told = []
            window.endBoard = moqui.board.watch(address, news => told.push(news))
            const drawn = await moqui.board.paint(address, wall, {width: 640})
            return {loaded, isEmpty: drawn.isEmpty, width: wall.width}
        })
        host.waitFor(() => !!document.querySelector(".m-meeting-board canvas.interactive"), {timeout: 20})
        host.evaluate(() => {
            const find = v => {
                if (!v) return null
                if (v.component) return v.component.type.name === "mWhiteboard" ? v.component.proxy : find(v.component.subTree)
                for (const child of Array.isArray(v.children) ? v.children : []) { const found = child && typeof child === "object" && find(child); if (found) return found }
                return null
            }
            const board = find(moqui.webrootVue.$.subTree)
            board.api.updateScene({elements: MoquiBoardEditor.convertToExcalidrawElements([{type: "rectangle", x: 0, y: 0, width: 300, height: 200, backgroundColor: "#1971c2",
                fillStyle: "solid", label: {text: "Millrace"}}])})
            return true
        })
        member.waitFor(() => told.length > 1, {timeout: 15})
        const drawn = member.evaluate(async () => {
            const out = await moqui.board.paint(address, wall, {width: 640})
            const at = wall.getContext("2d").getImageData(80, Math.round(wall.height / 2), 1, 1).data
            return {isEmpty: out.isEmpty, blue: at[2] > 150 && at[0] < 80, errors: told.filter(news => news.error).length}
        })
        member.evaluate(async () => { endBoard(); wish.end(); await moqui.call.leave(); return true })
        host.waitFor(() => !Object.keys(moqui.call.state.remotes).length, {timeout: 15})
        host.evaluate(() => moqui.call.endForAll())
        return {joined, seenMuted: !!seenMuted, askedToListen, heard, none, small, large, spoke, heardAtHost: !!heardAtHost, seenAtHost: !!seenAtHost, askedLater, before, drawn}
    },
    then({joined, seenMuted, askedToListen, heard, none, small, large, spoke, heardAtHost, seenAtHost, askedLater, before, drawn}) {
        joined.leg === true && joined.error === ""
        seenMuted === true
        askedToListen.length === 0
        heard.length > 0 && heard.every(volume => Math.abs(volume - 0.3) < 0.01)
        none.frames === 0
        large.width > small.width
        spoke === true && heardAtHost === true && seenAtHost === true
        askedLater.join() === "audio,video"
        before.loaded === false && before.isEmpty === true && before.width === 640
        drawn.isEmpty === false && drawn.blue === true && drawn.errors === 0
    }
})

feature("in an app window a call through a screen's own transitions is that window's; the main window's lobby opens no device to listen; a hold keeps the microphone off, and a reload the way to leave", {
    when() {
        host.goto("/qapps/BasicComms/Calls")
        member.goto("/qapps/BasicComms/Home")
        const meeting = openMeeting(member.evaluate(() => moqui.call.me))
        countAsks(member)
        const started = member.evaluate(async (id) => {
            window.shell = []
            const host = window.moquiDesktop
            window.moquiDesktop = {openInShell: path => { shell.push(path); return Promise.resolve() }}
            const away = await moqui.call.joinCall(id, {listenOnly: true})
            const here = await moqui.call.joinCall(id, {through: "/apps/BasicComms/Calls", listenOnly: true})
            window.moquiDesktop = host
            return {away: away.reasonCode, here: !!here.callLegId, path: shell[0], opened: shell.length}
        }, meeting)
        member.waitFor(HEARS, {timeout: 25})
        const askedInWindow = member.evaluate(() => asked.slice())

        // the microphone on and muted, the call on hold and back
        member.evaluate(async () => { await moqui.call.addAudio(); moqui.call.toggleMute(); await moqui.call.hold(); await moqui.call.resume(); return true })
        member.waitFor(HEARS, {timeout: 25})
        const back = member.evaluate(() => ({muted: moqui.call.state.muted, on: moqui.call.state.localStream.getAudioTracks()[0].enabled, asked: asked.slice(), panel: moqui.call.state.panel}))

        // the page loaded again: the call is left by what the tab kept
        member.goto("/qapps/BasicComms/Home")
        const left = member.evaluate(async (id) => {
            const base = moqui.call.paths[id], json = await moqui.call.request("leaveCall", {callSessionId: id})
            return {base, refused: json.reasonCode || json.errors || null}
        }, meeting)

        // the address the main window was given
        member.goto("/qapps/BasicComms/Home")
        countAsks(member)
        member.evaluate((path) => { moqui.webrootVue.setUrl(path); return true }, started.path)
        member.waitFor(() => !!document.querySelector(".m-call .q-toggle"), {timeout: 15})
        member.getByRole("button", {name: "Join", exact: true}).click()
        member.waitFor(HEARS, {timeout: 25})
        const listening = member.evaluate(() => ({asked, listenOnly: moqui.call.state.listenOnly, error: moqui.call.state.error}))
        member.evaluate(async () => { await moqui.call.leave(); return true })
        host.evaluate(() => moqui.call.endForAll())
        return {started, askedInWindow, back, left, listening}
    },
    then({started, askedInWindow, back, left, listening}) {
        started.away === "elsewhere" && started.here === true && started.opened === 1
        started.path.endsWith("&listenOnly=true")
        askedInWindow.length === 0
        back.muted === true && back.on === false && back.asked.join() === "audio,audio" && back.panel === null
        left.base === "/apps/BasicComms/Calls" && left.refused === null
        listening.asked.length === 0 && listening.listenOnly === true && listening.error === ""
    }
})
