// One user in a call with two browser tabs, and another person in it (docs/interfaces/WebRTC.md, "Several tabs of one person"), on
// the call page with real media between Chromium's fake devices. calls.client.b joins john.doe's room meeting from the lobby
// and then with Join here too in a second tab, which opens no device and does not hear the first; john.doe sees two tiles of
// "Calls Client B", each with its own microphone and hand; a reload keeps the tab its leg; and one tab leaves while the
// other stays, by the plain name again. Then an end-to-end encrypted call with two tabs of ONE browser: each decrypts the other's
// media and john.doe's, with keys that went between the tabs in the browser.
// Run: ./moq accept basic-comms --spec CallTabs
const USER = "calls.client.b", NAME = "Calls Client B", PASSWORD = "Meadow-quartz-43!"
let host = null, one = null, two = null

const CALL = "/qapps/BasicComms/Calls/Call?callSessionId="
// a room of the two and its meeting, the host in it: {callSessionId, chatRoomId}
const openMeeting = (memberId, encrypted) => {
    const id = host.evaluate(async ([memberId, encrypted]) => {
        const chat = await moqui.request("/apps/BasicComms/Chat/createRoom", {method: "POST",
            params: {roomTypeEnumId: "private", encrypted: false, roomName: "Two tabs " + Date.now(), memberUserIds: memberId}})
        const json = await moqui.call.startCall({chatRoomId: chat.json.chatRoomId, video: true, quiet: true, requireE2ee: encrypted})
        return json.callSessionId
    }, [memberId, encrypted])
    host.waitFor(() => moqui.call.state.phase === "connected", {timeout: 25})
    return id
}
const CONNECTED = () => moqui.call.state.phase === "connected"
const mine = page => page.evaluate(() => ({legId: moqui.call.state.legId, label: moqui.tab.label, listenOnly: moqui.call.state.listenOnly, error: moqui.call.state.error}))
// the people the host's page shows: a tile's words, and what it knows of each leg
const seen = () => host.evaluate(() => ({
    tiles: Array.from(document.querySelectorAll(".m-call-tile .absolute-bottom-left")).map(el => el.firstChild.textContent.trim()).filter(text => text.includes("Calls Client B")).sort(),
    legs: Object.fromEntries(Object.values(moqui.call.state.remotes).map(r => [r.legId, {name: r.name, muted: r.muted, hand: r.hand}]))
}))

spec({
    requires: ["rtc"],
    setupSpec() {
        host = browser.newPage({user: "john.doe", timeout: 30})
        one = browser.newPage({user: USER, password: PASSWORD, timeout: 30})
        two = browser.newPage({user: USER, password: PASSWORD, timeout: 30})
        for (const page of [host, one, two]) page.allowProblems(/userPhoto\?userId=/)
    }
})

feature("two tabs of one user are two in a call: a tile, a microphone and a hand each; a reload keeps its leg, and one leaves while the other stays", {
    when() {
        host.goto("/qapps/BasicComms/Calls")
        one.goto("/qapps/BasicComms/Home")
        const meeting = openMeeting(one.evaluate(() => moqui.call.me), false)
        host.evaluate(id => { moqui.call.open(id); return true }, meeting)
        host.waitForURL(/\/Calls\/Call/)

        one.goto(CALL + meeting)
        one.getByRole("button", {name: "Join", exact: true}).click()
        one.waitFor(CONNECTED, {timeout: 25})
        host.waitFor(() => Object.values(moqui.call.state.remotes).some(r => r.stream && r.stream.getAudioTracks().length), {timeout: 25})
        const alone = seen()

        two.goto(CALL + meeting)
        const both = two.waitFor(() => !!document.querySelector(".m-call-move") && !!document.querySelector(".m-call .m-call-here-too"), {timeout: 15})
        // the lobby says it: no bar of the same call over it
        const lobby = two.evaluate(() => ({bars: document.querySelectorAll(".m-call-elsewhere").length, leaves: document.querySelectorAll(".m-call-leave-elsewhere").length}))
        two.evaluate(() => {
            const media = navigator.mediaDevices, ask = media.getUserMedia.bind(media)
            window.asked = 0
            media.getUserMedia = wanted => { asked += 1; return ask(wanted) }
            return true
        })
        two.locator(".m-call .m-call-here-too").click()
        two.waitFor(CONNECTED, {timeout: 25})
        host.waitFor(() => Object.keys(moqui.call.state.remotes).length === 2 && Array.from(document.querySelectorAll(".m-call-tile")).length === 3, {timeout: 25})
        const first = mine(one), second = mine(two)
        const joined = seen()
        // the first tab in the second: named as the user's own, its sound there and off, on by its control
        two.waitFor(() => !!document.querySelector(".m-call-hear-tab"), {timeout: 15})
        const volumes = () => two.evaluate(async leg => {
            await new Promise(done => setTimeout(done, 100))
            return Array.from(document.querySelectorAll(".m-call-dock > audio")).filter(el => el.srcObject && el.srcObject === moqui.call.state.remotes[leg].stream).map(el => el.volume)
        }, first.legId)
        two.waitFor(leg => moqui.call.state.remotes[leg] && moqui.call.state.remotes[leg].stream, {timeout: 15, arg: first.legId})
        const own = two.evaluate(leg => ({name: moqui.call.nameOf(leg), asked}), first.legId)
        const unheard = volumes()
        two.locator(".m-call-hear-tab").click()
        const heard = volumes()

        // the second speaks, the first is muted with its hand up
        two.evaluate(() => moqui.call.addAudio())
        one.evaluate(() => { moqui.call.toggleMute(); moqui.call.toggleHand(); return true })
        host.waitFor(([a, b]) => { const r = moqui.call.state.remotes; return r[a].muted && r[a].hand && !r[b].muted && !r[b].hand }, {timeout: 15, arg: [first.legId, second.legId]})
        const apart = seen()

        // the first loaded again: the same tab, the same leg, and no third tile
        one.goto(CALL + meeting)
        one.getByRole("button", {name: "Join", exact: true}).click()
        one.waitFor(CONNECTED, {timeout: 25})
        const reloaded = mine(one)
        host.waitFor(() => Object.values(moqui.call.state.remotes).every(r => r.stream && r.stream.getAudioTracks().length), {timeout: 25})
        const after = seen()

        // the second leaves by its button; the first goes on, by the plain name
        two.getByRole("button", {name: "Leave", exact: true}).click()
        // (the leg goes with the media node's word, the name with the call's view, which comes after it)
        host.waitFor(() => { const r = Object.values(moqui.call.state.remotes); return r.length === 1 && !r[0].name.includes(" · ") }, {timeout: 15})
        const left = seen()
        const stays = one.evaluate(async () => {
            const read = async () => { let n = 0; (await moqui.call.pc.getStats()).forEach(s => { if (s.type === "inbound-rtp" && s.kind === "audio") n += s.packetsReceived || 0 }); return n }
            const before = await read()
            await new Promise(done => setTimeout(done, 1000))
            return {phase: moqui.call.state.phase, more: await read() > before}
        })
        host.evaluate(() => moqui.call.endForAll())
        one.waitFor(() => !moqui.call.state.current, {timeout: 15})
        return {alone, both, lobby, first, second, joined, own, unheard, heard, apart, reloaded, after, left, stays}
    },
    then({alone, both, lobby, first, second, joined, own, unheard, heard, apart, reloaded, after, left, stays}) {
        alone.tiles.join() === NAME
        both === true && lobby.bars === 0 && lobby.leaves === 1
        first.legId !== second.legId && first.label !== second.label
        second.listenOnly === true && second.error === "" && own.asked === 0
        joined.tiles.join() === [first, second].map(tab => NAME + " · " + tab.label).sort().join()
        own.name === "Your tab " + first.label
        unheard.length > 0 && unheard.every(volume => volume === 0) && heard.every(volume => volume === 1)
        apart.legs[first.legId].hand === true && apart.legs[second.legId].hand === false
        reloaded.legId === first.legId && reloaded.label === first.label
        after.tiles.length === 2 && Object.keys(after.legs).length === 2
        left.tiles.join() === NAME && Object.keys(left.legs).join() === first.legId
        stays.phase === "connected" && stays.more === true
    }
})

feature("two tabs of one browser in an encrypted call decrypt each other's media and the other person's, with keys given in the browser", {
    when() {
        host.goto("/qapps/BasicComms/Calls")
        one.goto("/qapps/BasicComms/Home")
        const meeting = openMeeting(one.evaluate(() => moqui.call.me), true)
        const joined = one.evaluate(id => moqui.call.joinCall(id, {video: true}).then(json => json.callLegId), meeting)
        one.waitFor(CONNECTED, {timeout: 25})
        // the second tab, opened by the first in its browser, whose store of the tab is copied with it
        one.evaluate(() => { window.beside = window.open("/qapps/BasicComms/Home"); return !!window.beside })
        one.waitFor(() => { try { return !!(beside.moqui && beside.moqui.webrootVue && beside.moqui.call && beside.moqui.call.me) } catch (err) { return false } }, {timeout: 30})
        const second = one.evaluate(async id => {
            const json = await beside.moqui.call.joinHereToo(id, {})
            await beside.moqui.call.addAudio()
            return {leg: json.callLegId, reason: json.reasonCode || null, label: beside.moqui.tab.label, own: moqui.tab.label, device: beside.moqui.crypto.state.deviceId === moqui.crypto.state.deviceId}
        }, meeting)
        const decrypts = (inTab, legs) => one.waitFor(([inTab, legs]) => {
            const {state} = (inTab ? beside : window).moqui.callKeys
            return legs.every(leg => state.frames[leg] && state.frames[leg].received > 20 && state.frames[leg].failed < state.frames[leg].received)
        }, {timeout: 25, arg: [inTab, legs]})
        const hostLeg = host.evaluate(() => moqui.call.state.legId)
        const secondReads = decrypts(true, [joined, hostLeg])
        const firstReads = decrypts(false, [second.leg, hostLeg])
        const hostReads = host.waitFor(legs => legs.every(leg => (moqui.callKeys.state.frames[leg] || {}).received > 20), {timeout: 25, arg: [joined, second.leg]})
        const errors = one.evaluate(() => [moqui.callKeys.state.error, beside.moqui.callKeys.state.error])
        one.evaluate(() => { beside.close(); return true })
        host.evaluate(() => moqui.call.endForAll())
        return {joined, second, secondReads, firstReads, hostReads, errors}
    },
    then({joined, second, secondReads, firstReads, hostReads, errors}) {
        second.reason === null && !!second.leg && second.leg !== joined
        second.label !== second.own && second.device === true
        secondReads === true && firstReads === true && hostReads === true
        errors.every(error => !error)
    }
})
