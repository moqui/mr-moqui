// BasicComms Calls (screen/BasicComms/Calls.xml, Calls/History, Calls/Call and its terminal twin; plans/archive/Comms-Framework.md
// W1): a user with no party calls john.doe through the Calls transitions the page's call store posts to, john.doe answers
// and both see the call in History; a user who is not in the call is refused the same post that works for john.doe, through
// either mount (IronStone's /qapps/Comms when it is installed); a member on hold sees captions off and no Transcript menu
// (the services the terminal twin reads); the terminal twin, rendered once, shows the call with a kept transcript's
// notice and the host's Transcript menu (plans/archive/Machine-Learning.md §2.9), answers, saves and stops it, and john leaves; a
// stored recording (W5) plays for the one who recorded it and is nothing for anyone else; so does a voicemail (V2), for
// its owner. An end-to-end encrypted call (W8) is answered only with the browser's device, refuses recording, and says
// it is encrypted in get#Call. The phone APK (plans/archive/Comms-Messaging2.md §3): find#Calls gives a phone call's
// numbers and pages by beforeDate; silenceUnknown is the user's setting; phoneScreening answers the Blocked list to a
// device key alone.
// Run: ./moq test basic-comms --spec BasicCommsCalls
const root = "component://basic-comms/screen/BasicComms.xml"
const bossRoot = "component://mr-boss/screen/Comms.xml"
const CALLER = "BASIC_COMMS_CALLER"
const STRANGER = "BASIC_COMMS_CALL_STRANGER"
const NODE = "basic-comms-calls-spec"
const bossInstalled = !!ec.resource.getLocationReference(bossRoot)?.getExists()
let callId = null

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function request(rootLocation, path, parameters, method) {
    const str = ec.screen.makeTest().rootScreen(rootLocation).render(path, parameters || {}, method || null)
    const output = String(str.output || "")
    ec.message.clearErrors()
    let json = null
    try {
        json = JSON.parse(output)
    } catch (err) {
        json = null
    }
    return {status: str.status, json: json || {}, output}
}
const post = (rootLocation, name, parameters) => request(rootLocation, "Calls/" + name, parameters, "post")
function makeUser(userId, username) {
    sys(() => {
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() == 0) {
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields({userId, username, userFullName: "Calls " + username, disabled: "N"}, true, null, null)
            account.create()
        }
        // BasicComms is opened by BASIC_COMMS_USERS, not ALL_USERS; IronStone's Comms, when installed, by BOSS_USERS
        for (const group of ["BASIC_COMMS_USERS", "BOSS_USERS"]) {
            if (ec.entity.find("moqui.security.UserGroup").condition("userGroupId", group).count() == 0) continue
            const found = ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", group)
            if (found.condition("userId", userId).count() > 0) continue
            const member = ec.entity.makeValue("moqui.security.UserGroupMember")
            member.setFields({userGroupId: group, userId, fromDate: ec.user.nowTimestamp}, true, null, null)
            member.create()
        }
    })
}
const john = () => sys(() => ec.entity.find("moqui.security.UserAccount").condition("username", "john.doe").one().userId)

spec({
    stepwise: true,
    setupSpec() {
        makeUser(CALLER, "basic.comms.caller")
        makeUser(STRANGER, "basic.comms.call.stranger")
        sys(() => call("org.moqui.call.CallServices.register#MediaNode", {instanceId: NODE, mediaAddress: "127.0.0.1:10000"}))
    },
    cleanupSpec() {
        speechProvider(false)
        sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).deleteAll())
    }
})

feature("call device tests report pending and failed requests and release cancelled or unmounted streams", {
    expect() {
        // Actual component methods with controlled media answers; this is no browser permission or live-media proof.
        const source = ec.resource.getLocationText("component://basic-comms/screen/BasicComms/Settings/Calls.qvue", false)
        const requests = [], timers = new Map()
        let timerId = 0, stopped = 0
        const scope = {
            module: {exports: {}},
            moqui: {t: (text) => text, call: {getMedia: () => ({then: (resolve, reject) => requests.push({resolve, reject})})}},
            window: {navigator: {mediaDevices: {enumerateDevices: () => ({then: resolve => resolve([])})}}},
            setTimeout: callback => { timers.set(++timerId, callback); return timerId },
            clearTimeout: id => timers.delete(id)
        }
        runInContext(/<script>([\s\S]*?)<\/script>/.exec(source)[1], scope)
        const component = scope.module.exports
        const state = Object.assign(component.data(), component.methods)
        const stream = () => ({getTracks: () => [{stop: () => stopped++}], getAudioTracks: () => []})
        state.test()
        assert.equal(state.pending, true, "a pending permission request has visible state immediately")
        assert.equal(state.testing, false, "waiting does not claim that media is running")
        state.stop()
        assert.equal(state.pending, false)
        requests[0].resolve(stream())
        assert.equal(stopped, 1, "media arriving after Cancel is stopped")
        assert.equal(state.stream, null)
        state.test()
        requests[0].reject(new Error("late refusal"))
        assert.equal(state.pending, true, "a stale refusal cannot end a newer request")
        requests[1].resolve(null)
        assert.equal(state.pending, false)
        assert.equal(state.testing, false)
        assert.ok(state.testError.includes("permissions"), "a null result explains how to retry")
        state.test()
        assert.equal(state.testError, null, "retry clears the previous refusal")
        requests[2].reject(new Error("permission refused"))
        assert.ok(state.testError.includes("permissions"), "a rejected request is also visible")
        state.test()
        requests[3].resolve(stream())
        assert.equal(state.pending, false)
        assert.equal(state.testing, true)
        const oldStop = timers.get(state.stopTimer)
        assert.equal(typeof oldStop, "function", "a stream stops even without an AudioContext")
        state.test()
        assert.equal(stopped, 2, "retry releases the earlier stream")
        requests[4].resolve(stream())
        oldStop()
        assert.equal(state.testing, true, "an earlier test's timeout cannot stop its replacement")
        component.beforeUnmount.call(state)
        assert.equal(stopped, 3)
        assert.equal(timers.size, 0, "unmount clears the running test's timer")
        state.test()
        component.beforeUnmount.call(state)
        requests[5].resolve(stream())
        assert.equal(stopped, 4, "media arriving after unmount is stopped too")
        assert.equal(state.testing, false)
        assert.equal(state.stream, null)
    }
})

feature("a user with no party calls john.doe and he answers, through the Calls transitions", {
    when() {
        ec.user.internalLoginUser("basic.comms.caller")
        const caps = request(root, "Calls/capabilities", {}, null)
        const started = post(root, "startCall", {calleeUserIdList: john(), video: "true"})
        callId = started.json.callSessionId
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const ringing = request(root, "Calls/activeCalls", {}, null)
        const answered = post(root, "answerCall", {callSessionId: callId})
        const history = request(root, "Calls/History", {}, null)
        return {caps, started, ringing, answered, history}
    },
    then({caps, started, ringing, answered, history}) {
        caps.json.active == true
        started.json.errors == null
        started.json.call.kind == "direct"
        started.json.callLegId != null
        ringing.json.callList.some(c => c.callSessionId == callId && c.myLegStatus == "offered")
        answered.json.call.status == "active"
        answered.json.callLegId != null
        history.status == 200
        history.output.includes("In the call")
    }
})

feature("a user who is not in the call is refused what works for john.doe, through either mount", {
    when() {
        ec.user.internalLoginUser("basic.comms.call.stranger")
        const roots = bossInstalled ? [root, bossRoot] : [root]
        const refused = roots.map(r => ({
            state: request(r, "Calls/callState", {callSessionId: callId}, null).json,
            join: post(r, "joinCall", {callSessionId: callId}).json,
            end: post(r, "endCall", {callSessionId: callId}).json,
            // Move to this device and call waiting's hold (plans/archive/Comms-Messaging.md phase 4)
            move: post(r, "moveCall", {callSessionId: callId}).json,
            hold: post(r, "holdOwnLeg", {callSessionId: callId}).json
        }))
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const allowed = roots.map(r => request(r, "Calls/callState", {callSessionId: callId}, null).json)
        return {refused, allowed}
    },
    then({refused, allowed}) {
        refused.every(r => r.state.reasonCode == "notFound" && r.state.call == null)
        refused.every(r => r.join.reasonCode == "notFound")
        refused.every(r => r.end.reasonCode == "notFound")
        refused.every(r => r.move.reasonCode == "notFound" && r.move.callLegId == null)
        refused.every(r => r.hold.reasonCode == "notFound")
        allowed.every(a => a.call && a.call.status == "active")
    }
})

feature("a room's meeting starts quietly and is told of through the transitions, to a member and not to a stranger", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const {chatRoomId} = sys(() => ec.service.sync().name("org.moqui.chat.ChatServices.create#Room")
            .parameters({roomTypeEnumId: "CrtPrivate", roomName: "Calls spec meeting", memberUserIdList: [CALLER]}).call())
        const started = post(root, "startCall", {chatRoomId, quiet: "true", video: "true"}).json
        const again = post(root, "startCall", {chatRoomId, quiet: "true", video: "true"}).json
        const rooms = {chatRoomIdList: "NO_SUCH_ROOM," + chatRoomId}
        ec.user.internalLoginUser("basic.comms.caller")
        const member = {rooms: request(root, "Calls/roomCalls", rooms, null).json, ringing: request(root, "Calls/activeCalls", {}, null).json}
        const joined = post(root, "joinCall", {callSessionId: started.callSessionId}).json
        ec.user.internalLoginUser("basic.comms.call.stranger")
        const stranger = request(root, "Calls/roomCalls", rooms, null).json
        assert.ok(ec.user.internalLoginUser("john.doe"))
        post(root, "endCall", {callSessionId: started.callSessionId})
        return {chatRoomId, started, again, member, joined, stranger}
    },
    then({chatRoomId, started, again, member, joined, stranger}) {
        started.callLegId != null && started.call.status == "active"
        again.reasonCode == "callActive" && again.callSessionId == started.callSessionId
        member.rooms.roomCallList.map(r => [r.chatRoomId, r.callSessionId, r.inCount]) == [[chatRoomId, started.callSessionId, 1]]
        !member.ringing.callList.some(c => c.callSessionId == started.callSessionId)
        joined.callLegId != null
        stranger.roomCallList == [] && stranger.errors == null
    }
})

feature("a screen of another component takes part in a call with the included transitions, for one without the Comms app, and answers nobody with nothing", {
    when() {
        const door = "component://basic-comms/test/screen/MeetingDoor.xml"
        const visitor = "BASIC_COMMS_DOOR"
        sys(() => {
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields({userId: visitor, username: "basic.comms.door", userFullName: "Calls door", disabled: "N"}, true, null, null).createOrUpdate()
        })
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const {chatRoomId} = sys(() => ec.service.sync().name("org.moqui.chat.ChatServices.create#Room")
            .parameters({roomTypeEnumId: "CrtPrivate", roomName: "Calls spec door", memberUserIdList: [visitor]}).call())
        assert.ok(ec.user.internalLoginUser("basic.comms.door"))
        const comms = request(root, "Calls/startCall", {chatRoomId, quiet: "true"}, "post")
        const started = request(door, "startCall", {chatRoomId, quiet: "true"}, "post").json
        const rooms = request(door, "roomCalls", {chatRoomIdList: chatRoomId}, null).json.roomCallList
        // a refusal is an answer, of a transition with no transaction too
        const refused = request(door, "saveTranscript", {callSessionId: "NO_SUCH_CALL"}, "post")
        const left = request(door, "leaveCall", {callSessionId: started.callSessionId}, "post").json
        ec.user.logoutUser()
        const nobody = [["startCall", {chatRoomId, quiet: "true"}, "post"], ["roomCalls", {chatRoomIdList: chatRoomId}, null], ["callPreferences", {}, null],
            ["saveCallPreferences", {alwaysRelay: "true"}, "post"], ["saveTranscript", {callSessionId: started.callSessionId}, "post"]]
            .map(([name, parameters, method]) => request(door, name, parameters, method))
        return {comms, started, rooms, refused, left, nobody}
    },
    then({comms, started, rooms, refused, left, nobody}) {
        comms.json.callSessionId == null
        started.callLegId != null
        rooms.map(r => [r.callSessionId, r.inCount]) == [[started.callSessionId, 1]]
        refused.json.reasonCode == "notFound" && refused.json.errors != null
        left.call.status == "ended"
        nobody.map(r => r.json.reasonCode || null) == ["notSignedIn", null, null, null, "notSignedIn"]
        nobody[1].json.roomCallList == [] && nobody[2].json.alwaysRelay == false && nobody[3].json.errors != null
    }
})

/** A speech provider for the captions' policy check only: a loopback endpoint nothing here calls. */
const SPEECH = "basic-comms-calls-spec-speech"
function speechProvider(present) {
    sys(() => {
        ec.entity.find("moqui.llm.LlmFeatureBinding").condition({featureId: "transcribe", modelId: SPEECH}).deleteAll()
        ec.entity.find("moqui.llm.LlmModel").condition("modelId", SPEECH).deleteAll()
        ec.entity.find("moqui.llm.LlmEndpoint").condition("llmEndpointId", SPEECH).deleteAll()
        if (!present || ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", "transcribe").count() > 0) return
        for (const [entity, fields] of [
            ["moqui.llm.LlmEndpoint", {llmEndpointId: SPEECH, protocol: "chat-completions", baseUrl: "http://127.0.0.1:9", isLocal: "Y"}],
            ["moqui.llm.LlmModel", {modelId: SPEECH, llmEndpointId: SPEECH, providerModel: "whisper-test", tier: "fast"}],
            ["moqui.llm.LlmFeatureBinding", {featureId: "transcribe", modelId: SPEECH, reasoningLevel: "none"}]]) {
            const row = ec.entity.makeValue(entity)
            row.setFields(fields, true, null, null)
            row.create()
        }
    })
}

/** A captions service as the signed-in user, as the terminal twin's transitions call it: its out, and its reasonCode. */
function captionService(verb, parameters) {
    const out = sys(() => ec.service.sync().name("org.moqui.call.CallCaptionServices." + verb)
        .parameters(Object.assign({callSessionId: callId}, parameters || {})).call()) || {}
    ec.message.clearErrors()
    return out
}

// Before the terminal twin's render, through the services its view reads (in every build): john puts himself on hold;
// captions are off and may be turned on (the view's "Turn on captions"); a member's view has no Transcript menu
// (transcriptAllowed false), and a member asking to keep a transcript is refused.
feature("a person on hold, captions off with Turn on, and a member's view without the Transcript menu", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const held = post(root, "holdOwnLeg", {callSessionId: callId}).json
        return withConf("calls/captions@enabled", "true", () => ({
            held,
            state: captionService("get#CaptionState"),
            memberKeeps: captionService("start#CallTranscript"),
        }))
    },
    then({held, state, memberKeeps}) {
        held.errors == null && held.call.participants.some(p => p.onHold)
        state.captions.allowed == true
        state.captions.on == false
        state.captions.transcriptAllowed == false
        state.captions.transcript == null
        memberKeeps.reasonCode == "notAllowed"
    }
})

// The terminal twin rendered once, as the host while a transcript is kept (plans/archive/Machine-Learning.md §2.9): the
// call, its captions, the person on hold, the transcript's notice with Withdraw consent, and the Transcript menu with
// Stop keeping and the save dialog (Knowledge or Files, no summary model, the copy outliving the call's). Its
// transitions: john withdraws and consents again, the host saves to Knowledge and stops keeping. A speech provider is a
// row of the agent runtime, so this part needs llm.
feature("the terminal twin shows the call, its captions, a kept transcript's notice and the host's Transcript menu, and a person on hold", {
    requires: ["llm"],
    when() {
        speechProvider(true)
        return withConf("calls/captions@enabled", "true", () => {
            const tui = (name, parameters) => request(root, "Calls/CallTui/" + name, Object.assign({callSessionId: callId}, parameters || {}), "post")
            const consent = () => sys(() => {
                const johnLeg = Array.from(ec.entity.find("moqui.call.CallLeg").condition({callSessionId: callId, statusId: "ClsAnswered"}).list())
                    .find((leg) => ec.entity.find("moqui.call.CallParticipant").condition("callParticipantId", leg.callParticipantId).one()?.userId === john())
                return johnLeg ? ec.entity.find("moqui.call.CallNoticeConsent").condition({noticeKindEnumId: "CnkTranscript", callSessionId: callId, callLegId: johnLeg.callLegId}).one() : null
            })
            ec.user.internalLoginUser("basic.comms.caller")
            tui("startTranscript")
            // Assist listens, and looked at John's shared screen once
            const assist = (assistOn) => sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", callId).updateAll({assistOn}))
            assist("Y")
            sys(() => {
                const look = ec.entity.makeValue("moqui.call.CallAssistLook")
                look.setSequencedIdPrimary()
                const sharer = ec.entity.find("moqui.call.CallParticipant").condition({callSessionId: callId, userId: john()}).one()
                look.setFields({callSessionId: callId, callParticipantId: sharer.callParticipantId, askedByUserId: ec.user.userId, askedDate: ec.user.nowTimestamp,
                    takenDate: ec.user.nowTimestamp}, true, null, null)
                look.create()
            })
            // the caller in the call with a second browser tab too
            for (const tab of ["a3f200000001", "9b7e00000002"]) post(root, "joinCall", {callSessionId: callId, tab})
            const shown = sys(() => ec.screen.makeTest().rootScreen(root).renderMode("tui").render("Calls/CallTui", {callSessionId: callId}, null))
            const text = String(shown.output || "")
            ec.message.clearErrors()
            assist("N")
            sys(() => ec.entity.find("moqui.call.CallAssistLook").condition("callSessionId", callId).deleteAll())
            assert.ok(ec.user.internalLoginUser("john.doe"))
            tui("withdrawTranscript")
            const withdrawn = consent()
            tui("ackTranscript")
            const again = consent()
            ec.user.internalLoginUser("basic.comms.caller")
            const callerId = ec.user.userId
            tui("saveTranscript", {target: "knowledge", pageName: "Spec call transcript", summary: "false"})
            const page = sys(() => ec.entity.find("moqui.resource.wiki.WikiPage").condition({wikiSpaceId: "NOTES_" + callerId}).list())
            tui("stopTranscript")
            const stopped = sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", callId).one())
            return {text, withdrawn, again, page: Array.from(page).map((p) => String(p.pagePath || "")), stopped}
        })
    },
    then({text, withdrawn, again, page, stopped}) {
        text.includes("On hold")
        text.includes("not live in the terminal")
        text.includes("Calls basic.comms.caller · a3f2") && text.includes("Calls basic.comms.caller · 9b7e")
        text.includes("Captions are on")
        text.includes("Turn off captions")
        /[AP]M: Assist looked at the screen of John Doe, Calls .+ asked/.test(text)
        text.includes("The hosts of this call keep a transcript of it (Calls basic.comms.caller turned it on).")
        text.includes("Withdraw consent")
        text.includes("Stop keeping the transcript")
        !text.includes("Keep a transcript")
        text.includes("Save the transcript")
        text.includes("A page in Knowledge")
        text.includes("A Markdown file in your Files")
        text.includes("No model is set up to summarize.")
        text.includes("it stays when the call's transcript expires")
        withdrawn.withdrawnDate != null
        again.withdrawnDate == null
        page.some(p => p.includes("Spec call transcript"))
        stopped.transcriptOn == "N"
    }
})

feature("john leaves the call through the terminal twin with each of his browser tabs, which ends it", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        for (const tab of ["c1d200000003", "d4e500000004"]) post(root, "joinCall", {callSessionId: callId, tab})
        request(root, "Calls/CallTui/leave", {callSessionId: callId}, "post")
        return {after: request(root, "Calls/callState", {callSessionId: callId}, null).json}
    },
    then({after}) {
        after.call.status == "ended"
    }
})

feature("an end-to-end encrypted call through the transitions: john's view of it says it is encrypted; a browser without its device does not answer; Call back from History is encrypted again", {
    when() {
        // a device of john.doe's with its keys uploaded (opaque here); the browser names it with RTCRtpScriptTransform
        const johnId = john()
        sys(() => {
            if (ec.entity.find("moqui.chat.ChatDevice").condition({userId: johnId, deviceId: "BCCSPECDEV"}).count() === 0) {
                const device = ec.entity.makeValue("moqui.chat.ChatDevice")
                device.setFields({userId: johnId, deviceId: "BCCSPECDEV", ed25519Key: "ed-spec", curve25519Key: "curve-spec", listRevision: 1,
                    lastToDevicePos: 0, ackedToDevicePos: 0, createdDate: ec.user.nowTimestamp}, true, null, null)
                device.create()
            }
        })
        ec.user.internalLoginUser("basic.comms.caller")
        const started = post(root, "startCall", {calleeUserIdList: johnId, video: "true", requireE2ee: "true"})
        const encryptedId = started.json.callSessionId
        assert.ok(ec.user.internalLoginUser("john.doe"))
        // the call as john's views read it (get#Call): the terminal twin's encrypted state is its render's, checked once above
        const view = request(root, "Calls/callState", {callSessionId: encryptedId}, null).json
        const plainly = post(root, "answerCall", {callSessionId: encryptedId})
        const answered = post(root, "answerCall", {callSessionId: encryptedId, cryptoDeviceId: "BCCSPECDEV", scriptTransform: "true"})
        const recording = post(root, "startRecording", {callSessionId: encryptedId})
        post(root, "leaveCall", {callSessionId: encryptedId})
        sys(() => {
            const s = ec.entity.find("moqui.call.CallSession").condition("callSessionId", encryptedId).one()
            if (s.statusId !== "CssEnded") { s.set("statusId", "CssEnded"); s.update() }
        })
        // History's Call back of the encrypted call starts an encrypted call again, with the row's own parameters
        const row = (sys(() => call("org.moqui.call.CallServices.find#Calls", {pageSize: 25})).callList || []).find((c) => c.callSessionId == encryptedId)
        const before = Date.now() - 1000
        request(root, "Calls/History/callBack", {otherUserIds: row.otherUserIdList.join(","), chatRoomId: row.chatRoomId || "",
            isRoomCall: "false", video: row.video ? "true" : "false", e2ee: row.e2ee ? "true" : "false"}, "post")
        const calledBack = sys(() => Array.from(ec.entity.find("moqui.call.CallSession").condition("startedByUserId", johnId)
            .condition("startedDate", ">=", new Date(before)).orderBy("-startedDate").limit(1).list())[0])
        if (calledBack) post(root, "endCall", {callSessionId: calledBack.callSessionId})
        return {started, view, plainly, answered, recording, row, calledBack}
    },
    then({started, view, plainly, answered, recording, row, calledBack}) {
        row.e2ee == true
        calledBack.callSessionId != encryptedId
        calledBack.encryptionMode == "e2ee-sframe"
        started.json.call.e2ee == true
        started.json.call.encryptionMode == "e2ee-sframe"
        view.call.e2ee == true
        view.call.encryptionMode == "e2ee-sframe"
        view.call.status != "ended"
        plainly.json.reasonCode == "unsupportedClient"
        answered.json.errors == null
        answered.json.call.e2ee == true
        recording.json.reasonCode == "encrypted"
    }
})

feature("History has Call links, and the Meetings of an app's meetings-source through either mount", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const own = request(root, "Calls/History", {}, null)
        const app = bossInstalled ? request(bossRoot, "Calls/History", {}, null) : null
        const meetings = sys(() => call("org.moqui.ui.ShellServices.call#Providers", {hook: "meetings-source",
            parameters: {fromDate: new Date(), thruDate: new Date(Date.now() + 7 * 86400000)}})) || {}
        return {own, app, meetings}
    },
    then({own, app, meetings}) {
        own.status == 200
        own.output.includes("Call links")
        !bossInstalled || app.output.includes("Meetings")
        !bossInstalled || meetings.results.map(r => r.sourceId).includes("boss.calendar")
        !bossInstalled || meetings.failedParts.length == 0
        bossInstalled || meetings.unavailable == true
    }
})

// W5: a stored recording of the call (rows and a file made here, as the media node's recorder would store them) plays only
// for the one who recorded it; john.doe, in the call but not its host, and a stranger get nothing for the same file
feature("Recordings lists a recording for its owner, and its file is nothing for anyone else", {
    when() {
        const location = "dbresource://moqui/call/recording/BCC_SPEC_REC/BCC_SPEC_SEG.ogg"
        sys(() => {
            ec.resource.getLocationReference(location).putText("OggS-spec")
            const rows = [
                ["moqui.call.CallRecording", {callRecordingId: "BCC_SPEC_REC", callSessionId: callId, ownerUserId: CALLER, kindEnumId: "CrkPerTrack",
                    statusId: "CrsStopped", segmentPeriod: 1, startedDate: new Date(), endedDate: new Date()}],
                ["moqui.call.CallRecordingTrack", {callRecordingTrackId: "BCC_SPEC_TRK", callRecordingId: "BCC_SPEC_REC", trackKindEnumId: "CrtMix",
                    codec: "opus", contentType: "audio/ogg"}],
                ["moqui.call.CallRecordingSegment", {callRecordingSegmentId: "BCC_SPEC_SEG", callRecordingId: "BCC_SPEC_REC",
                    callRecordingTrackId: "BCC_SPEC_TRK", segmentPeriod: 1, segmentSeq: 1, startOffsetMs: 0, durationMs: 1000,
                    contentLocation: location, contentType: "audio/ogg", byteSize: 9, processingStatusId: "CrgStored"}]
            ]
            for (const [entity, fields] of rows) {
                const value = ec.entity.makeValue(entity)
                value.setFields(fields, true, null, null)
                value.create()
            }
        })
        const file = {callRecordingSegmentId: "BCC_SPEC_SEG"}
        ec.user.internalLoginUser("basic.comms.caller")
        const list = request(root, "Calls/Recordings/recordings", {}, null).json
        const tui = sys(() => ec.screen.makeTest().rootScreen(root).renderMode("tui").render("Calls/RecordingsTui", {}, null))
        const tuiText = String(tui.output || "")
        ec.message.clearErrors()
        const owner = request(root, "Calls/Recordings/recordingFile", file, null)
        // a player seeking: one byte range of the file, 206 with its Content-Range
        const ranged = sys(() => ec.screen.makeTest().rootScreen(root).header("Range", "bytes=2-5").render("Calls/Recordings/recordingFile", file, null))
        const rangedOut = {status: ranged.status, output: String(ranged.output || ""), contentRange: ranged.header("Content-Range"),
            acceptRanges: owner.status == 200 ? sys(() => ec.screen.makeTest().rootScreen(root).render("Calls/Recordings/recordingFile", file, null)).header("Accept-Ranges") : null}
        ec.message.clearErrors()
        ec.user.internalLoginUser("basic.comms.call.stranger")
        const stranger = request(root, "Calls/Recordings/recordingFile", file, null)
        const strangerList = request(root, "Calls/Recordings/recordings", {}, null).json
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const member = request(root, "Calls/Recordings/recordingFile", file, null)
        return {list, tuiText, owner, rangedOut, stranger, strangerList, member}
    },
    then({list, tuiText, owner, rangedOut, stranger, strangerList, member}) {
        list.recordingList.some(r => r.callRecordingId == "BCC_SPEC_REC" && r.canDelete && r.periods.length == 1)
        tuiText.includes("They play in the browser")
        owner.output.includes("OggS-spec")
        rangedOut.status == 206
        rangedOut.output == "gS-s"
        rangedOut.contentRange == "bytes 2-5/9"
        rangedOut.acceptRanges == "bytes"
        Object.keys(stranger.json ?? {}).length == 0
        !stranger.output.includes("OggS")
        Object.keys(member.json ?? {}).length == 0
        !member.output.includes("OggS")
        !strangerList.recordingList.some(r => r.callRecordingId == "BCC_SPEC_REC")
    },
    cleanup() {
        sys(() => {
            for (const entity of ["moqui.call.CallRecordingSegment", "moqui.call.CallRecordingTrack", "moqui.call.CallRecording"])
                ec.entity.find(entity).condition("callRecordingId", "BCC_SPEC_REC").deleteAll()
            ec.resource.getLocationReference("dbresource://moqui/call/recording/BCC_SPEC_REC/BCC_SPEC_SEG.ogg").delete()
            ec.resource.getLocationReference("dbresource://moqui/call/recording/BCC_SPEC_REC").delete()
        })
    }
})

// V2: a voicemail (its rows and file made here, as the SIP engine would store them) is in its owner's Voicemail tab and
// plays only for them through the audio transition; a stranger gets nothing for the same id. Settings Phone renders.
feature("Voicemail lists a message for its owner, and its audio is nothing for anyone else", {
    when() {
        const location = "dbresource://moqui/call/voicemail/BCC_SPEC_BOX/BCC_SPEC_VM.ogg"
        sys(() => {
            ec.resource.getLocationReference(location).putText("OggS-voicemail-spec")
            const rows = [
                ["moqui.call.VoicemailBox", {voicemailBoxId: "BCC_SPEC_BOX", userId: CALLER, attachAudio: "N", attachTranscript: "N"}],
                ["moqui.call.Voicemail", {voicemailId: "BCC_SPEC_VM", voicemailBoxId: "BCC_SPEC_BOX", fromNumber: "+15557770999",
                    receivedDate: new Date(), durationMs: 3000, audioLocation: location, folder: "inbox", statusId: "VmsStored"}],
                ["moqui.call.CallTranscript", {callTranscriptId: "BCC_SPEC_VMT", voicemailId: "BCC_SPEC_VM", segment: 1,
                    statusId: "CtsDone", text: "Call me back about the spec", createdDate: new Date()}]
            ]
            for (const [entity, fields] of rows) {
                const value = ec.entity.makeValue(entity)
                value.setFields(fields, true, null, null)
                value.create()
            }
        })
        const file = {voicemailId: "BCC_SPEC_VM"}
        ec.user.internalLoginUser("basic.comms.caller")
        const tab = request(root, "Calls/History", {outcome: "voicemail"}, null)
        const detail = request(root, "Calls/Voicemail/voicemail", file, null).json
        const tui = sys(() => ec.screen.makeTest().rootScreen(root).renderMode("tui").render("Calls/VoicemailTui", file, null))
        const tuiText = String(tui.output || "")
        const owner = request(root, "Calls/Voicemail/audio", file, null)
        const phone = request(root, "Settings/Phone/settings", {}, null).json
        ec.user.internalLoginUser("basic.comms.call.stranger")
        const stranger = request(root, "Calls/Voicemail/audio", file, null)
        const strangerDetail = request(root, "Calls/Voicemail/voicemail", file, null).json
        const strangerTab = request(root, "Calls/History", {outcome: "voicemail"}, null)
        return {tab, detail, tuiText, owner, phone, stranger, strangerDetail, strangerTab}
    },
    then({tab, detail, tuiText, owner, phone, stranger, strangerDetail, strangerTab}) {
        tab.status == 200
        tab.output.includes("+15557770999")
        tab.output.includes("Call me back about the spec")
        detail.voicemail.transcriptText == "Call me back about the spec"
        tuiText.includes("Call me back about the spec")
        owner.output.includes("OggS-voicemail-spec")
        phone.box.voicemailBoxId == "BCC_SPEC_BOX"
        phone.box.attachAudio == false
        Object.keys(stranger.json ?? {}).length == 0
        !stranger.output.includes("OggS")
        strangerDetail.voicemail == null
        strangerDetail.reasonCode == "notFound"
        !strangerTab.output.includes("+15557770999")
    },
    cleanup() {
        sys(() => {
            ec.entity.find("moqui.call.CallTranscript").condition("voicemailId", "BCC_SPEC_VM").deleteAll()
            ec.entity.find("moqui.call.Voicemail").condition("voicemailId", "BCC_SPEC_VM").deleteAll()
            ec.entity.find("moqui.call.VoicemailBox").condition("voicemailBoxId", "BCC_SPEC_BOX").deleteAll()
            ec.resource.getLocationReference("dbresource://moqui/call/voicemail/BCC_SPEC_BOX/BCC_SPEC_VM.ogg").delete()
            ec.resource.getLocationReference("dbresource://moqui/call/voicemail/BCC_SPEC_BOX").delete()
        })
    }
})

// V5: the call-context providers' screen pop for a phone caller, as the user rung (Calls/callContext): two providers of the
// example gallery, one answering and one failing on purpose for this number, left out and named in failedParts; a user
// not in the call gets not found with the same post. Skipped when the example component is not loaded.
const exampleInstalled = ec.resource.getLocationReference("component://example/screen/Gallery.xml").getExists()
feature("call-context: a phone caller's providers answer for the user rung, one failing is left out; another user is refused", {
    when() {
        if (!exampleInstalled) return {skip: true}
        const NUMBER = "+15550109101"
        const TRUNK = "BASIC_COMMS_CTX_TRUNK"
        sys(() => {
            call("org.moqui.call.VoiceServices.register#SipNode", {instanceId: NODE, sipAddress: "127.0.0.1:5060"})
            ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", NUMBER).deleteAll()
            ec.entity.find("moqui.call.VoiceTrunk").condition("voiceTrunkId", TRUNK).deleteAll()
            const trunk = ec.entity.makeValue("moqui.call.VoiceTrunk")
            trunk.setFields({voiceTrunkId: TRUNK, name: "Context trunk", host: "sip.example.invalid", transportEnumId: "VtrTls",
                mediaEncryptionEnumId: "VmeSrtp", providerProfileEnumId: "VppGeneric", disabled: "N"}, true, null, null)
            trunk.create()
            const number = ec.entity.makeValue("moqui.call.PhoneNumber")
            number.setFields({phoneNumber: NUMBER, voiceTrunkId: TRUNK, routeTypeEnumId: "PnrUser", routeId: john()}, true, null, null)
            number.create()
        })
        const ring = sys(() => call("org.moqui.call.VoiceServices.receive#PhoneCall", {toNumber: NUMBER, fromNumber: "+15550100666", instanceId: NODE})) || {}
        ec.user.internalLoginUser("john.doe")
        const mine = request(root, "Calls/callContext", {callSessionId: ring.callSessionId}, "get")
        ec.user.internalLoginUser("basic.comms.call.stranger")
        const stranger = request(root, "Calls/callContext", {callSessionId: ring.callSessionId}, "get")
        ec.user.internalLoginUser("john.doe")
        sys(() => {
            const s = ec.entity.find("moqui.call.CallSession").condition("callSessionId", ring.callSessionId).one()
            if (s) { s.set("statusId", "CssEnded"); s.update() }
            ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", NUMBER).deleteAll()
            ec.entity.find("moqui.call.VoiceTrunk").condition("voiceTrunkId", TRUNK).deleteAll()
            ec.entity.find("moqui.call.SipNode").condition("instanceId", NODE).deleteAll()
        })
        return {ring, mine: mine.json, stranger: stranger.json}
    },
    then({skip, ring, mine, stranger}) {
        skip || ring.callSessionId != null
        skip || mine.number == "+15550100666"
        skip || mine.contactList.some((c) => c.sourceId == "gallery.callContext" && c.name == "Gallery caller 0666")
        skip || mine.recordList.some((r) => r.sourceId == "gallery.callContext")
        skip || mine.failedParts.map((f) => f.sourceId).includes("gallery.callContextFailing")
        skip || !mine.contactList.some((c) => c.sourceId == "gallery.callContextFailing")
        skip || stranger.reasonCode == "notFound"
        skip || JSON.stringify(stranger.contactList) == "[]"
    }
})

// The phone APK's one call log (plans/archive/Comms-Messaging2.md §3): find#Calls gives a phone call's numbers (its phone legs',
// not a forward's) in otherNumberList, so the phone meets a provider call with the same number's SIM calls, and pages by
// time with beforeDate (only rows logged earlier).
feature("find#Calls has a phone call's numbers in otherNumberList and pages by beforeDate", {
    when() {
        const me = john()
        // two calls of john's at a time no other call of his has
        const at = Date.UTC(2001, 0, 1) + Math.floor(Math.random() * 1e9)
        const ids = ["BCC_PHONE_NEW", "BCC_PHONE_OLD"]
        const make = (entity, fields) => {
            const value = ec.entity.makeValue(entity)
            value.setFields(fields, true, null, null)
            value.create()
        }
        const clean = () => {
            for (const entity of [
                "moqui.call.CallUserLog",
                "moqui.call.CallLeg",
                "moqui.call.CallParticipant",
                "moqui.call.CallSession"
            ]) {
                ec.entity.find(entity).condition("callSessionId", "in", ids).deleteAll()
            }
        }
        sys(() => {
            clean()
            ids.forEach((id, index) => {
                const when = new Date(at - index * 1000)
                make("moqui.call.CallSession", {
                    callSessionId: id,
                    kindEnumId: "CskPhone",
                    statusId: "CssEnded",
                    startedDate: when
                })
                make("moqui.call.CallParticipant", {
                    callParticipantId: id + "_ME",
                    callSessionId: id,
                    identityKindEnumId: "CikLocal",
                    userId: me,
                    roleEnumId: "CprMember"
                })
                make("moqui.call.CallParticipant", {
                    callParticipantId: id + "_PH",
                    callSessionId: id,
                    identityKindEnumId: "CikPhone",
                    displayName: "Ana",
                    roleEnumId: "CprMember"
                })
                make("moqui.call.CallParticipant", {
                    callParticipantId: id + "_FW",
                    callSessionId: id,
                    identityKindEnumId: "CikPhone",
                    displayName: "Fwd",
                    roleEnumId: "CprForward"
                })
                make("moqui.call.CallLeg", {
                    callLegId: id + "_L1",
                    callSessionId: id,
                    callParticipantId: id + "_PH",
                    legTypeEnumId: "CltPstn",
                    phoneNumber: "+18015550142",
                    offeredDate: when,
                    statusId: "ClsLeft"
                })
                make("moqui.call.CallLeg", {
                    callLegId: id + "_L2",
                    callSessionId: id,
                    callParticipantId: id + "_FW",
                    legTypeEnumId: "CltPstn",
                    phoneNumber: "+18015550177",
                    offeredDate: when,
                    statusId: "ClsCanceled"
                })
                make("moqui.call.CallUserLog", {
                    callSessionId: id,
                    userId: me,
                    roleEnumId: "CurCaller",
                    outcomeEnumId: "CuoPlaced",
                    logDate: when,
                    durationSeconds: 30
                })
            })
        })
        ec.user.internalLoginUser("john.doe")
        // through the Dialer's dialRecents, as the phone's Recents ask it
        const page = beforeDate =>
            request(root, "Calls/Dialer/dialRecents", {beforeDate: String(beforeDate), pageSize: "1"}, "get").json
        const first = page(at + 1)
        const next = page(at)
        sys(clean)
        return {first: first.callList || [], next: next.callList || []}
    },
    then({first, next}) {
        first.length == 1
        first[0].callSessionId == "BCC_PHONE_NEW"
        JSON.stringify(first[0].otherNumberList) == '["+18015550142"]'
        first[0].otherNames.includes("Ana")
        next.length == 1
        next[0].callSessionId == "BCC_PHONE_OLD"
    }
})

const LOGIN_KEY = "moqui.security.UserLoginKey"
// a key of john's as the REST login's createLoginKey with deviceName makes it: the key, and the hash that is stored
function deviceKey(deviceName) {
    ec.user.logoutLocal()
    ec.user.internalLoginUser("john.doe")
    const hashes = () =>
        sys(() =>
            ec.entity
                .find(LOGIN_KEY)
                .condition("userId", john())
                .list()
                .map(row => row.loginKey)
        )
    const before = hashes()
    const key = ec.user.getLoginKey()
    const hash = hashes().find(found => !before.includes(found))
    sys(() => {
        const row = ec.entity.find(LOGIN_KEY).condition("loginKey", hash).one()
        row.deviceName = deviceName
        row.update()
    })
    return {key, hash}
}
// a /qapps post as the phone sends it, signed in by its device key, or by john's internal login alone
function qapps(transition, key) {
    ec.user.logoutLocal()
    ec.user.internalLoginUser("john.doe")
    if (key && !ec.user.loginUserKey(key)) {
        ec.message.clearErrors()
        return {status: 401, json: null}
    }
    let test = ec.screen.makeTest().rootScreen("component://webroot/screen/webroot.xml")
    if (key) test = test.header("login_key", key)
    const str = test.render("qapps/" + transition, {}, "post")
    ec.message.clearErrors()
    let json = null
    try {
        json = JSON.parse(String(str.output || ""))
    } catch (err) {
        json = null
    }
    return {status: str.status, json}
}

// The phone's call screening (plans/archive/Comms-Messaging2.md §3): silenceUnknown is the user's own setting, off by default;
// phoneScreening answers the user's Blocked list and it to the phone app's device key alone.
feature("silenceUnknown is the user's setting, and phoneScreening answers the Blocked list and it to a device key alone", {
    when() {
        const BLOCKED = "+18015550199"
        ec.user.internalLoginUser("john.doe")
        const handling = (name, parameters) =>
            ec.service
                .sync()
                .name("org.moqui.call.CallHandlingServices." + name)
                .parameters(parameters || {})
                // as the Call handling screen calls them: they act for the current user alone
                .disableAuthz()
                .call() || {}
        const before = handling("get#CallHandling").settings || {}
        const on = handling("update#CallHandlingSetting", {silenceUnknown: "true"}).settings || {}
        handling("block#PhoneNumber", {phoneNumber: BLOCKED})
        const phone = deviceKey("Calls spec phone")
        const plain = qapps("phoneScreening", null)
        const keyed = qapps("phoneScreening", phone.key)
        ec.user.logoutLocal()
        ec.user.internalLoginUser("john.doe")
        handling("unblock#PhoneNumber", {phoneNumber: BLOCKED})
        const off = handling("update#CallHandlingSetting", {silenceUnknown: "false"}).settings || {}
        ec.message.clearErrors()
        sys(() => ec.entity.find(LOGIN_KEY).condition("loginKey", phone.hash).deleteAll())
        return {before, on, off, plain, keyed, blocked: BLOCKED}
    },
    then({before, on, off, plain, keyed, blocked}) {
        before.silenceUnknown == false
        on.silenceUnknown == true
        off.silenceUnknown == false
        plain.status == 403
        keyed.status == 200
        keyed.json.silenceUnknown == true
        keyed.json.blockedList.some(entry => entry.phoneNumber == blocked)
        keyed.json.blockedList.every(entry => Object.keys(entry).join() == "phoneNumber")
    }
})
