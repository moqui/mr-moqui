// The Assist presenter in a call (plans/archive/Assist-Presenter.md §4): john.doe meets calls.client.b in a room's meeting
// and lets a guest in by its link, then adds the walk's presenter (test/acceptance/PresenterWalkFixtures): a child
// browser worker's Chromium signs in as the profile's view-only user, its call tab joins publish-only and captures the
// content tab, and the browser stage reaches the member's page; the guest gets no picture until the host lets guests
// watch. A request from the host's panel and a member's ask a host approves run on the scripted model, which works the
// browser tool, and their acts reach the panel. The member, named a director, pauses it; the host resumes, stops the
// presentation and presents again, changes the size, and ends it. External sites wait for AP5; a write approved in the
// room and a worker killed are live checks (plans/Testing-Needed.md). Needs a binary with the rtc and presenter
// features, a Chromium that runs with its sandbox, and the suite's server (the presenter on, call media on loopback).
// Run: ./moq accept basic-comms --spec PresenterFlow
const MEMBER = "calls.client.b"
const PASSWORD = "Meadow-quartz-43!"
const PROFILE = "PRESENTER_WALK"
let host = null
let member = null
let guest = null
let callId = null

// the frames the page decoded of the stage's screen, and the stage's kind
const screenOf = page =>
    page.evaluate(() => {
        const call = window.moqui && window.moqui.call
        const leg = call && call.state.stage && call.state.stage.callLegId
        const remote = leg && call.state.remotes[leg]
        const track = remote && remote.screen && remote.screen.getVideoTracks()[0]
        const kind = call && call.state.stage ? call.state.stage.kind : null
        if (!track || !call.pc) return {kind, frames: 0}
        return call.pc.getStats(track).then(stats => {
            let frames = 0
            stats.forEach(s => { if (s.type === "inbound-rtp") frames += s.framesDecoded || 0 })
            return {kind, frames}
        })
    })
// until the page decodes more than `frames` frames of the browser stage's screen
const seesScreen = (page, frames, timeout) => {
    try {
        return page.waitFor(frames => {
            const call = window.moqui.call
            const leg = call.state.stage && call.state.stage.kind === "browser" && call.state.stage.callLegId
            const track = leg && call.state.remotes[leg] && call.state.remotes[leg].screen && call.state.remotes[leg].screen.getVideoTracks()[0]
            if (!track || !call.pc) return false
            return call.pc.getStats(track).then(stats => {
                let n = 0
                stats.forEach(s => { if (s.type === "inbound-rtp") n += s.framesDecoded || 0 })
                return n > frames
            })
        }, {arg: frames, timeout: timeout || 30})
    } catch (err) {
        return false
    }
}
// the presenter's state as this page's notice has it
const presenterState = page => page.evaluate(() => {
    const p = window.moqui.call.state.presenter
    return p ? {state: p.state, pauseReason: p.pauseReason, size: p.size, guestsView: p.guestsView, stageFree: !!p.stageFree} : null
})
const until = (page, test, arg, timeout) => {
    try {
        return page.waitFor(test, {arg, timeout: timeout || 30})
    } catch (err) {
        return false
    }
}
const presenterIs = (page, state, timeout) => until(page, state => {
    const p = window.moqui.call.state.presenter
    return state === null ? !p : !!p && p.state === state
}, state, timeout)
// a presenter service through the call page's transitions, as the panel calls them
const presenterCall = (page, name, params) => page.evaluate(([name, params]) =>
    window.moqui.call.presenterRequest(name, params), [name, params || {}])
const panelOf = page => page.evaluate(() => window.moqui.call.request("presenterPanel", {callSessionId: window.moqui.call.state.current,
    presenterSessionId: window.moqui.call.state.presenter && window.moqui.call.state.presenter.presenterSessionId}, "GET", true))
const button = (page, name) => page.getByRole("button", {name, exact: true})

spec({
    requires: ["rtc", "presenter"],
    setupSpec() {
        host = browser.newPage({user: "john.doe", timeout: 30})
        member = browser.newPage({user: MEMBER, password: PASSWORD, timeout: 30})
        guest = browser.newPage({timeout: 30})
        for (const page of [host, member]) page.allowProblems(/userPhoto\?userId=/)
    }
})

feature("a host adds the presenter: a member sees its browser on the stage, a guest only once the host lets guests watch", {
    when() {
        host.goto("/qapps/BasicComms/Calls")
        member.goto("/qapps/BasicComms/Calls")
        const made = host.evaluate(memberName => {
            const call = window.moqui.call
            return window.moqui.request("/apps/BasicComms/Calls/searchUsers", {params: {term: memberName}}).then(found => {
                const memberId = ((found.json || []).find(user => user.label && user.label.indexOf(memberName) >= 0) || {}).value
                return window.moqui.request("/apps/BasicComms/Chat/createRoom", {method: "POST",
                    // not encrypted, or a guest could not join: it would be where an earlier spec set the two up for it
                    params: {roomName: "Presenter walk", memberUserIds: memberId, encrypted: false}})
            }).then(room => call.request("createCallLink", {name: "Presenter walk", chatRoomId: room.json.chatRoomId}))
                .then(link => call.request("openCallLink", {callLinkId: link.callLinkId}).then(opened => {
                    call.open(opened.callSessionId)
                    return call.join(opened.callSessionId, opened.callLegId, {video: true})
                        .then(() => ({path: link.path, callSessionId: opened.callSessionId}))
                }))
        }, "Calls Client B")
        callId = made.callSessionId
        member.evaluate(id => window.moqui.call.joinCall(id, {video: true}), callId)
        guest.goto(made.path)
        guest.getByLabel("Your name").fill("Visitor")
        guest.getByRole("button", {name: "Ask to join"}).click()
        host.getByText("is waiting to join").waitFor({timeout: 15})
        button(host, "Let in").click()
        until(guest, () => window.moqui.call.state.phase === "connected", null, 20)

        const started = host.evaluate(([id, agentId]) => window.moqui.call.request("startPresenter",
            {callSessionId: id, agentId, size: "1024"}), [callId, PROFILE])
        const live = presenterIs(host, "live", 120)
        const memberSees = seesScreen(member, 5, 60)
        // the guest is offered nothing to decode while the host has not let guests watch
        sleep(5000)
        const guestBefore = screenOf(guest)
        const banner = guest.getByText("The host has not shared the presenter with guests").count()
        host.getByRole("switch", {name: "Guests may watch"}).click()
        const guestSees = seesScreen(guest, 5, 60)
        return {made, started, live, memberSees, guestBefore, banner, guestSees, state: presenterState(member)}
    },
    then({made, started, live, memberSees, guestBefore, banner, guestSees, state}) {
        made.path.startsWith("/call/")
        started.reasonCode == null
        live == true
        memberSees == true
        guestBefore.frames == 0
        banner > 0
        guestSees == true
        state.guestsView == true
    }
})

feature("a host's request and a member's approved ask work the browser, and their acts reach the panel", {
    when() {
        host.getByLabel("Ask Assist to…").fill("use the browser")
        button(host, "Send").click()
        const hostDone = until(host, () => window.moqui.call.request("presenterPanel", {callSessionId: window.moqui.call.state.current,
            presenterSessionId: window.moqui.call.state.presenter.presenterSessionId}, "GET", true)
            .then(json => (json.acts || []).some(act => act.tool === "browser") && !(json.queue || []).length), null, 60)
        member.getByLabel("Ask the presenter").fill("browser, please")
        button(member, "Ask").click()
        host.getByText("browser, please").waitFor({timeout: 15})
        button(host, "Approve once").click()
        const askDone = until(host, () => window.moqui.call.request("presenterPanel", {callSessionId: window.moqui.call.state.current,
            presenterSessionId: window.moqui.call.state.presenter.presenterSessionId}, "GET", true)
            .then(json => (json.acts || []).filter(act => act.tool === "browser").length >= 2 && !(json.queue || []).length), null, 60)
        const memberPanel = panelOf(member)
        return {hostDone, askDone, memberPanel, acts: panelOf(host).acts || []}
    },
    then({hostDone, askDone, memberPanel, acts}) {
        hostDone == true
        askDone == true
        // the panel's data is the hosts' and the directors'
        memberPanel.reasonCode == "notFound"
        acts.some(act => act.by && act.tool === "browser")
    }
})

feature("a director pauses; the host resumes, stops the presentation and presents again, changes the size, and ends it", {
    when() {
        const memberId = member.evaluate(() => window.moqui.call.me)
        presenterCall(host, "grantPresenterDirector", {userId: memberId})
        button(member, "Pause").waitFor({timeout: 15})
        button(member, "Pause").click()
        const paused = until(host, () => (window.moqui.call.state.presenter || {}).pauseReason === "paused", null, 15)
        const memberResume = button(member, "Resume").count()
        button(host, "Resume").click()
        const resumed = presenterIs(host, "live", 15)
        button(host, "Stop presentation").click()
        const stopped = until(host, () => {
            const p = window.moqui.call.state.presenter || {}
            return p.state === "paused" && p.pauseReason === "stopped" && p.stageFree
        }, null, 15)
        button(host, "Present again").click()
        const back = presenterIs(host, "live", 15)
        const memberSeesAgain = seesScreen(member, 0, 30)
        const resized = presenterCall(host, "updatePresenter", {size: "390"})
        const size = until(host, () => (window.moqui.call.state.presenter || {}).size === "844x390x1", null, 15)
        const ended = presenterCall(host, "endPresenter")
        const gone = [host, member].every(page => presenterIs(page, null, 30))
        const stage = screenOf(member)
        return {paused, memberResume, resumed, stopped, back, memberSeesAgain, resized, size, ended, gone, stage}
    },
    then(r) {
        r.paused == true
        // only a host resumes
        r.memberResume == 0
        r.resumed == true
        r.stopped == true
        r.back == true
        r.memberSeesAgain == true
        r.resized.reasonCode == null
        r.size == true
        r.ended.reasonCode == null
        r.gone == true
        r.stage.kind != "browser"
    }
})
