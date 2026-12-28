/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// moqui.voice (js/WebrootVoice.js) in the page: the microphone goes off by itself and not on, and what is not known is silent.
"use strict"
const {call} = moqui
const settle = async () => {
    for (let n = 0; n < 40; n++) await null
}

// ---- the made-up browser ----

let time = 0
const real = {Connection: RTCPeerConnection, play: HTMLMediaElement.prototype.play, Context: AudioContext}
// tracks of a connection as it gives them; nothing ever comes on them
const source = new real.Connection()
const tracks = Array.from({length: 8}, () => source.addTransceiver("audio", {direction: "recvonly"}).receiver.track)
const connections = []
class Connection {
    constructor(config) {
        Object.assign(this, {config, transceivers: [], connectionState: "new", restarts: 0, offers: 0})
        connections.push(this)
    }
    addTransceiver(kind, {direction}) {
        const {length} = this.transceivers,
            sender = {track: null, replaceTrack: async track => void (sender.track = track)},
            made = {kind, direction, sender, receiver: {track: tracks[length - 1]}}
        this.transceivers.push(made)
        return made
    }
    async setLocalDescription() {
        this.localDescription = {type: "offer", sdp: "offer " + ++this.offers}
    }
    async setRemoteDescription(answer) {
        this.answer = answer
    }
    restartIce() {
        this.restarts++
    }
    close() {
        this.connectionState = "closed"
    }
    is(state) {
        this.connectionState = state
        this.onconnectionstatechange?.()
    }
}
window.RTCPeerConnection = Connection

// the voices' elements, as each is made to play
const elements = []
let isRefused = false
HTMLMediaElement.prototype.play = async function () {
    if (!elements.includes(this)) elements.push(this)
    if (isRefused) throw new DOMException("press first", "NotAllowedError")
}

const microphones = []
let allow = async () => {}
let plugged = [{kind: "audiooutput", deviceId: "default", groupId: "headset", label: "Headset"}]
navigator.mediaDevices.enumerateDevices = async () => plugged
navigator.mediaDevices.getUserMedia = async constraints => {
    const track = new EventTarget(),
        microphone = {track, constraints, isStopped: false}
    track.stop = () => (microphone.isStopped = true)
    microphones.push(microphone)
    await allow()
    return {getTracks: () => [track], getAudioTracks: () => [track]}
}

let isHidden = false
Object.defineProperty(document, "hidden", {configurable: true, get: () => isHidden})

// ---- one page in a place ----

const line = n => "v" + String(n).padStart(32, "0")
const opened = () => {
    const page = {sent: [], isUp: true, no: 0}
    const listeners = {}
    page.client = {
        isOpen: () => page.isUp,
        send: frame => page.sent.push(frame),
        registerListener: (topic, listener) => ((listeners.all = listener), () => delete listeners.all),
        onState: listener => ((listeners.state = listener), () => delete listeners.state)
    }
    for (const list of [connections, elements, microphones]) list.length = 0
    time = 0
    const voice = (page.voice = moqui.voice.open({client: page.client, now: () => time}))
    Object.assign(page, {
        says: (frame, room = "voice") => listeners.all?.({room, ...frame}),
        socket: is => ((page.isUp = is === "open"), listeners.state(is)),
        // the frames sent since the last look, as text: what they do, and what of it counts
        did: () =>
            page.sent.splice(0).map(({room, do: what, no, sdp, ...rest}) => {
                assert.equal(room, "voice")
                if (no) page.no = no
                return [what, ...Object.values(rest)].join(" ")
            }),
        state: frame => page.says({no: page.no, state: "on", in: 1, listen: true, mic: false, line: line(1), ice: [], ...frame}),
        later: async ms => {
            time += ms
            voice.tick()
            await settle()
        },
        connects: async (of = line(1)) => {
            page.says({line: of, answer: "answer"})
            await settle()
            page.says({line: of, is: "connected"})
            connections.at(-1).is("connected")
        },
        volume: n => elements[n].volume
    })
    return page
}
const listening = async () => {
    const page = opened()
    page.listened = page.voice.listen(true)
    page.did()
    page.state()
    await settle()
    await page.connects()
    page.did()
    return page
}
const talking = async () => {
    const page = await listening()
    page.spoken = page.voice.speak(true)
    await settle()
    assert.deepEqual(page.did(), ["mic true 1"])
    page.state({mic: true})
    await settle()
    assert.deepEqual([await page.spoken, page.voice.state.mic], [{ok: true, why: ""}, true])
    return page
}
const sending = () => connections.at(-1).transceivers[0].sender.track
/** A call the person is in on another device, or was. */
const far = (status = "active") => ({
    ...{callSessionId: "C2", status, myLegStatus: "answered"},
    participants: [{userId: call.me, legs: [{callLegId: "L9", status: "answered", type: "web", live: true}]}]
})

test("one offer of nine audio lines for a line, and its answer with DTX", async () => {
    window.RTCPeerConnection = real.Connection
    try {
        const page = opened(),
            {voice} = page
        voice.listen(true)
        assert.deepEqual(page.did(), ["want true"])
        page.state()
        for (let n = 0; n < 200 && !page.sent.length; n++) await new Promise(done => setTimeout(done, 2))
        const [{sdp, ...begin}] = page.sent.splice(0),
            lines = sdp.split(/^m=/m).slice(1)
        assert.deepEqual(begin, {room: "voice", do: "begin", line: line(1)})
        assert.ok(lines.every(one => one.startsWith("audio ")))
        assert.deepEqual(
            lines.map(one => /^a=(sendonly|recvonly|sendrecv|inactive)/m.exec(one)[1]),
            ["sendonly", ...Array(8).fill("recvonly")]
        )
        page.state()
        await settle()
        assert.deepEqual(page.did(), [])
        voice.close()
    } finally {
        window.RTCPeerConnection = Connection
    }
    const page = await listening()
    page.says({line: line(1), answer: "a=rtpmap:111 opus/48000/2\r\na=fmtp:111 useinbandfec=1\r\n"})
    assert.equal(connections[0].answer.sdp, "answer")
    page.state({line: line(2)})
    page.says({line: line(2), answer: "a=rtpmap:111 opus/48000/2\r\na=fmtp:111 useinbandfec=1\r\n"})
    await settle()
    assert.deepEqual([connections[0].connectionState, connections.length], ["closed", 2])
    assert.match(connections[1].answer.sdp, /useinbandfec=1;usedtx=1/)
})

test("what holds is what the server answered last: an older word changes nothing, and no line is no connection", async () => {
    const page = opened(),
        {voice} = page,
        {state} = voice
    const listened = voice.listen(true)
    assert.deepEqual([state.state, page.did()], ["joining", ["want true"]])
    page.state({state: "wait", why: "crossing", line: undefined})
    assert.deepEqual([state.state, state.why], ["wait", "crossing"])
    page.state()
    await settle()
    assert.deepEqual([state.state, page.did()], ["joining", ["begin " + line(1)]])
    await page.connects()
    assert.deepEqual([await listened, state.state], [{ok: true, why: ""}, "on"])
    // out of the place's sound the line stays, and goes once the server names none
    page.state({state: "wait", why: "noSound", in: 0})
    assert.deepEqual([state.why, connections[0].connectionState], ["noSound", "connected"])
    assert.deepEqual(await voice.listen(true), {ok: false, why: "noSound"})
    page.state({state: "wait", why: "noSound", in: 0, line: undefined})
    assert.equal(connections[0].connectionState, "closed")
    voice.listen(false)
    voice.listen(true)
    assert.deepEqual(page.did(), ["off", "want true"])
    page.state({no: page.no - 1})
    assert.deepEqual([state.state, connections.length], ["joining", 1])
    page.state({state: "off", why: "none", line: undefined})
    assert.deepEqual([state.state, state.why, state.listen], ["off", "none", false])
})

test("the microphone: the browser is asked first, and it is on once the server says so, for the stay it was pressed in", async () => {
    const page = opened(),
        {voice} = page
    let let_
    allow = () => new Promise(done => (let_ = done))
    const spoken = voice.speak(true)
    await settle()
    assert.deepEqual([microphones.length, microphones[0].constraints, page.did()], [1, {audio: true, video: false}, []])
    let_()
    allow = async () => {}
    await settle()
    assert.deepEqual(page.did(), ["want false"])
    page.state({listen: false})
    await settle()
    assert.deepEqual(page.did(), ["begin " + line(1)])
    await page.connects()
    assert.deepEqual([page.did(), sending(), voice.state.mic], [["mic true 1"], null, false])
    // the server's word from before the press
    page.state({listen: false})
    assert.equal(sending(), null)
    page.state({listen: false, mic: true})
    assert.deepEqual([sending(), voice.state.mic, await spoken], [microphones[0].track, true, {ok: true, why: ""}])
    voice.speak(false)
    assert.deepEqual([page.did(), microphones[0].isStopped, voice.state.state], [["off"], true, "off"])

    const moved = await listening()
    allow = () => new Promise(done => (let_ = done))
    const pressed = moved.voice.speak(true)
    await settle()
    moved.state({in: 2})
    let_()
    allow = async () => {}
    await settle()
    assert.deepEqual([await pressed, moved.did(), microphones[0].isStopped], [{ok: false, why: "moved"}, [], true])
})

test("a microphone that is refused or not there sends nothing, no other one is taken, and listening goes on", async () => {
    call.state.settings.audioIn = "desk"
    try {
        for (const [name, why] of [
            ["NotAllowedError", "refused"],
            ["OverconstrainedError", "noDevice"],
            ["NotFoundError", "noDevice"]
        ]) {
            const page = await listening()
            allow = async () => {
                throw Object.assign(new Error(name), {name})
            }
            assert.deepEqual(await page.voice.speak(true), {ok: false, why})
            assert.deepEqual(
                [page.did(), microphones.length, page.voice.state.state, page.voice.state.mic],
                [[], 1, "on", false],
                name
            )
            assert.deepEqual(microphones[0].constraints.audio, {deviceId: {exact: "desk"}})
        }
    } finally {
        allow = async () => {}
        call.state.settings.audioIn = ""
    }
})

test("it goes off by itself, its device too, and no word of the server's turns it on again", async () => {
    const lobbies = []
    const reasons = {
        // [what happens, micWhy, whether listening goes on meanwhile, what ends it]
        ended: [() => microphones[0].track.dispatchEvent(new Event("ended")), "device", true],
        output: [
            () => {
                plugged = [{kind: "audiooutput", deviceId: "default", groupId: "desk", label: "Loudspeaker"}]
                navigator.mediaDevices.dispatchEvent(new Event("devicechange"))
            },
            "device",
            true
        ],
        hidden: [
            () => {
                isHidden = true
                document.dispatchEvent(new Event("visibilitychange"))
            },
            "hidden",
            true,
            () => (isHidden = false)
        ],
        hush: [({voice}) => voice.hush(), "door", true],
        nowhere: [({voice}) => voice.hush("notShown"), "notShown", true],
        rest: [({voice}) => voice.rest(true), "rest", false, ({voice}) => voice.rest(false)],
        lost: [
            ({socket}) => socket("closed"),
            "lost",
            false,
            ({socket, says}) => (socket("open"), says({voice: true}, "joined"))
        ],
        door: [({state}) => state({in: 2, micWhy: "door"}), "door", true],
        elsewhere: [({state}) => state({micWhy: "elsewhere"}), "elsewhere", true],
        ringing: [() => call.state.ringing.push("C1"), "call", false, () => call.state.ringing.splice(0)],
        call: [() => (call.state.current = "C1"), "call", false, () => (call.state.current = null)],
        // answered on another device of theirs, which rings here no more
        elsewhereCall: [() => (call.state.calls.C2 = far()), "call", false, () => (call.state.calls.C2 = far("ended"))],
        lobby: [() => lobbies.push(call.showLobby("C1")), "call", false, () => lobbies.pop()()]
    }
    for (const [name, [happens, micWhy, isHeard, ends]] of Object.entries(reasons)) {
        const page = await talking(),
            {voice} = page,
            [connection] = connections,
            sender = connection.transceivers[0].sender
        happens(page)
        // the ones that ask the browser what is plugged in
        if (name === "output") await settle()
        assert.deepEqual(
            [voice.state.mic, voice.state.micWhy, microphones[0].isStopped, sender.track],
            [false, micWhy, true, null],
            name
        )
        assert.equal(connection.connectionState, isHeard ? "connected" : "closed", name)
        const isSaid = ["lost", "door", "elsewhere"].includes(name)
        assert.deepEqual(page.did(), isSaid ? [] : isHeard ? ["mic false 1"] : ["off"], name)
        ends?.(page)
        assert.deepEqual(page.did(), isHeard ? [] : ["want true"], name)
        // an older word that it is on, and the ones after it
        page.state({in: name === "door" ? 2 : 1, mic: true, line: line(isHeard ? 1 : 2)})
        await page.later(2000)
        page.state({in: 3, line: line(isHeard ? 1 : 2)})
        await settle()
        assert.deepEqual([microphones.length, sending(), voice.state.mic, voice.state.listen], [1, null, false, true], name)
        assert.ok(!page.did().some(did => did.startsWith("mic true")), name)
        plugged = [{kind: "audiooutput", deviceId: "default", groupId: "headset", label: "Headset"}]
        voice.close()
    }
    // the server says "door" for each place's sound that ends, also for who did not move
    for (const why of ["notShown", "call", "noSound"]) {
        const page = await talking()
        page.state({state: "wait", why, in: 2, micWhy: "door", line: undefined})
        assert.deepEqual(
            [page.voice.state.mic, page.voice.state.micWhy, microphones[0].isStopped, page.did()],
            [false, why, true, []]
        )
        page.voice.close()
    }
})

test("a call comes first: nothing is asked for while one rings, and none of its state is written", async () => {
    const was = JSON.stringify(call.state),
        page = await talking()
    // one known from before a lost socket may have ended meanwhile: whether it goes on is the server's word
    call.state.calls.C3 = far()
    assert.equal(page.voice.state.why, "call")
    page.socket("closed")
    page.socket("open")
    page.says({voice: true}, "joined")
    assert.deepEqual(page.did(), ["off", "want true"])
    call.state.calls.C3 = far()
    await page.later(250)
    assert.deepEqual([page.did(), page.voice.state.why], [["off"], "call"])
    delete call.state.calls.C3
    page.did()
    const rung = JSON.stringify([...call.state.ringing, "C1"])
    call.state.ringing.push("C1")
    page.did()
    assert.deepEqual(await page.voice.speak(true), {ok: false, why: "call"})
    assert.deepEqual(await page.voice.listen(true), {ok: false, why: "call"})
    assert.deepEqual([microphones.length, page.did(), page.voice.state.why], [1, [], "call"])
    assert.equal(JSON.stringify(call.state.ringing), rung)
    call.state.ringing.splice(0)
    assert.deepEqual([page.did(), page.voice.state.mic], [["want true"], false])
    page.voice.close()
    assert.equal(JSON.stringify(call.state), was)
})

test("through a door: silent before the server knows, whichever word comes first", async () => {
    const page = await listening(),
        {voice} = page
    voice.volumes({7: 1})
    page.says({line: line(1), slots: [7, 0, 0, 0, 0, 0, 0, 0]})
    assert.equal(page.volume(0), 1)
    voice.hush()
    assert.equal(page.volume(0), 0)
    // who has that number behind the door is another; the voice is still the old one's
    voice.volumes({7: 1})
    page.state()
    assert.equal(page.volume(0), 0)
    // pressed at once: not for where one was. The server counts the end of the one sound and the beginning of the next
    voice.speak(true)
    await page.later(300)
    assert.deepEqual(page.did(), [])
    page.state({state: "wait", why: "crossing", in: 2})
    page.state({in: 3})
    assert.deepEqual([page.did(), page.volume(0), voice.state.slots[0]], [["mic true 3"], 0, 0])
    page.says({line: line(1), slots: [7, 0, 0, 0, 0, 0, 0, 0]})
    assert.equal(page.volume(0), 1)
    // pressed between the two, and gone on to another place before the browser gave the microphone
    for (const isMoved of [false, true]) {
        const between = await listening()
        between.voice.hush()
        between.state({state: "wait", why: "crossing", in: 2})
        await between.later(500)
        let let_
        allow = () => new Promise(done => (let_ = done))
        const pressed = between.voice.speak(true)
        await settle()
        between.state({in: 3})
        if (isMoved) between.state({in: 5})
        let_()
        allow = async () => {}
        await settle()
        assert.deepEqual(between.did(), isMoved ? [] : ["mic true 3"])
        if (isMoved) assert.deepEqual(await pressed, {ok: false, why: "moved"})
        between.voice.close()
    }

    // in no place until the server has let them into the next one, which may have no sound at all
    for (const hasSound of [true, false]) {
        const arriving = await listening()
        arriving.voice.hush()
        arriving.state({state: "wait", why: "noSound", in: 2})
        const [listened, pressed] = [arriving.voice.listen(true), arriving.voice.speak(true)]
        await settle()
        await arriving.later(900)
        assert.deepEqual(arriving.did(), [])
        if (hasSound) {
            arriving.state({state: "wait", why: "crossing", in: 2})
            arriving.state({in: 3})
        } else await arriving.later(2100)
        assert.deepEqual(arriving.did(), hasSound ? ["mic true 3"] : [])
        assert.deepEqual(await listened, hasSound ? {ok: true, why: ""} : {ok: false, why: "noSound"})
        if (!hasSound) assert.deepEqual(await pressed, {ok: false, why: "noSound"})
        arriving.voice.close()
    }

    // the server's word first
    const other = await talking()
    other.state({state: "wait", why: "crossing", in: 2, micWhy: "door"})
    other.voice.volumes({7: 1})
    other.voice.hush()
    other.state({in: 2})
    assert.deepEqual([other.voice.state.mic, sending(), other.did()], [false, null, []])
    // a door within one place's sound: heard again after a second
    other.says({line: line(1), slots: [7]})
    await other.later(1000)
    assert.equal(other.volume(0), 0)
    other.voice.volumes({7: 0.5})
    assert.equal(other.volume(0), 0.5)
    // a word that it is on behind the door is not taken
    const third = await talking()
    third.state({in: 2, mic: true})
    assert.deepEqual([third.voice.state.mic, sending(), third.did()], [false, null, ["mic false 2"]])
})

test("not known is silent: a slot not told of, a voice without a volume, another line's word", async () => {
    const page = await listening(),
        {voice} = page,
        heard = () => elements.map(({volume}) => volume).join(" ")
    voice.volumes({7: 1, 8: 0.25, 9: "loud"})
    assert.equal(heard(), "0 0 0 0 0 0 0 0")
    page.says({line: line(2), slots: [7, 7, 7, 7, 7, 7, 7, 7]})
    assert.equal(heard(), "0 0 0 0 0 0 0 0")
    page.says({line: line(1), slots: [7, 8, 9, 10, 0, 0, 0, 0]})
    assert.equal(heard(), "1 0.25 0 0 0 0 0 0")
    // the end of the far one's voice is not as loud as the near one
    page.says({line: line(1), slots: [7, 7, 9, 10, 0, 0, 0, 0]})
    assert.equal(heard(), "1 0.25 0 0 0 0 0 0")
    voice.volumes({7: 1})
    assert.equal(heard(), "1 1 0 0 0 0 0 0")
    voice.volumes({})
    assert.equal(heard(), "0 0 0 0 0 0 0 0")
    // one who goes on speaking hears nobody as they turn listening off
    const other = await talking()
    other.says({line: line(1), slots: [7]})
    other.voice.volumes({7: 1})
    assert.equal(other.volume(0), 1)
    other.voice.listen(false)
    assert.deepEqual([other.volume(0), other.did(), other.voice.state.mic], [0, ["want false"], true])
})

test("listening off: silent, and the line ends", async () => {
    const page = await listening(),
        {voice} = page,
        heard = () => elements.map(({volume}) => volume).join(" ")
    page.says({line: line(1), slots: [7]})
    voice.volumes({7: 1})
    voice.listen(false)
    assert.deepEqual([heard(), page.did()], ["0 0 0 0 0 0 0 0", ["off"]])
})

test("the browser does not let it play yet: said, and one press plays all", async () => {
    isRefused = true
    const page = await listening()
    await settle()
    assert.equal(page.voice.state.isSilent, true)
    isRefused = false
    window.dispatchEvent(new Event("pointerup"))
    await settle()
    assert.deepEqual([page.voice.state.isSilent, elements.length], [false, 8])
    page.voice.close()

    // an iPhone: a gain, whose context does not run
    const {volume} = Object.getOwnPropertyDescriptors(HTMLMediaElement.prototype),
        gains = []
    let context
    Object.defineProperty(HTMLMediaElement.prototype, "volume", {configurable: true, get: () => 1, set() {}})
    window.AudioContext = class extends EventTarget {
        constructor() {
            super()
            Object.assign(this, {state: "suspended", currentTime: 0, destination: {}})
            context = this
        }
        createMediaStreamSource() {
            return {connect: to => to, disconnect() {}}
        }
        createGain() {
            const gain = {value: 1, cancelScheduledValues() {}, setTargetAtTime: value => (gain.value = value)}
            gains.push(gain)
            return {gain, connect: to => to, disconnect() {}}
        }
        async resume() {}
        async close() {}
    }
    try {
        const phone = await listening()
        phone.says({line: line(1), slots: [7, 8]})
        phone.voice.volumes({7: 0.5})
        assert.deepEqual([phone.voice.state.isSilent, elements.every(({muted}) => muted)], [true, true])
        assert.deepEqual(gains.map(({value}) => value).join(" "), "0.5 0 0 0 0 0 0 0")
        context.state = "running"
        context.dispatchEvent(new Event("statechange"))
        assert.deepEqual([phone.voice.state.isSilent, elements.every(({muted}) => muted)], [false, true])
        phone.voice.close()
    } finally {
        Object.defineProperty(HTMLMediaElement.prototype, "volume", volume)
        window.AudioContext = real.Context
    }
})

test("a lost path: new credentials, then another line, asked for later each time; the microphone waits ten seconds", async () => {
    const page = await talking(),
        {voice} = page,
        [connection] = connections
    connection.is("disconnected")
    await page.later(1400)
    assert.deepEqual([page.did(), voice.state.state], [[], "joining"])
    await page.later(100)
    assert.deepEqual([page.did(), connection.restarts], [["restart " + line(1)], 1])
    await page.later(7900)
    assert.deepEqual(page.did(), [])
    await page.later(100)
    assert.deepEqual([page.did(), connection.connectionState], [["again " + line(1)], "closed"])
    assert.deepEqual(
        [voice.state.why, voice.state.mic, voice.state.micWhy, voice.state.isReturning, microphones[0].isStopped],
        ["later", false, "lost", true, false]
    )
    // a word from before that names the line still
    page.state({mic: true})
    assert.deepEqual([connections.length, voice.state.mic], [1, false])
    page.state({state: "wait", why: "later", micWhy: "lost", line: undefined})
    page.state({line: line(2), micWhy: "lost"})
    await settle()
    await page.connects(line(2))
    assert.equal(sending(), null)
    page.state({line: line(2), mic: true})
    assert.deepEqual(
        [sending(), voice.state.mic, voice.state.isReturning, page.did()],
        [microphones[0].track, true, false, ["begin " + line(2)]]
    )
    // lost once more, for longer than ten seconds
    page.says({line: line(2), is: "lost"})
    time += 10000
    page.state({line: line(3), mic: true})
    assert.equal(voice.state.mic, false)
    await page.later(0)
    assert.deepEqual(
        [microphones[0].isStopped, voice.state.mic, voice.state.isReturning, voice.state.micWhy, sending()],
        [true, false, false, "lost", null]
    )
    // each new line fails: at once, then 5, 15 and 60 seconds later
    page.did()
    const waits = [0, 5000, 15000, 60000, 60000]
    for (const [n, wait] of waits.entries()) {
        await settle()
        page.did()
        page.says({line: line(3 + n), error: "badSdp"})
        if (wait) {
            await page.later(wait - 1)
            assert.deepEqual(page.did(), [], wait + " ms")
            await page.later(1)
        }
        assert.deepEqual(page.did(), ["again " + line(3 + n)], wait + " ms")
        page.state({line: line(4 + n)})
    }
    voice.close()

    // turned off while it is to come back: the server is told, and what it said before that does not turn it on
    const other = await talking()
    other.says({line: line(1), is: "lost"})
    other.voice.speak(false)
    assert.deepEqual(
        [other.voice.state.isReturning, other.voice.state.micWhy, microphones[0].isStopped, other.did()],
        [false, "", true, ["mic false 1"]]
    )
    other.state({line: line(2), mic: true})
    await settle()
    await other.connects(line(2))
    assert.deepEqual([other.voice.state.mic, sending(), microphones.length], [false, null, 1])
    other.voice.close()
})

test("what the server has no time for is asked again later, and a line it does not know is wanted anew", async () => {
    const page = opened()
    const listened = page.voice.listen(true)
    page.did()
    page.says({error: "rate"})
    await page.later(9999)
    assert.deepEqual(page.did(), [])
    await page.later(1)
    assert.deepEqual([await listened, page.did()], [{ok: false, why: "later"}, ["want true"]])
    page.state()
    await settle()
    page.did()
    page.says({line: line(1), error: "unknown"})
    assert.deepEqual([page.did(), connections[0].connectionState], [["want true"], "closed"])
    page.state({line: line(2)})
    assert.equal(connections.length, 2)
    page.voice.close()

    // a microphone alone wants no other line once it is given up
    const alone = opened(),
        spoken = alone.voice.speak(true)
    await settle()
    alone.did()
    alone.state({listen: false})
    await settle()
    alone.did()
    alone.says({line: line(1), error: "badSdp"})
    await alone.later(60000)
    assert.deepEqual([await spoken, alone.did()], [{ok: false, why: "later"}, ["off"]])
    alone.voice.close()
})

test("a lost socket ends the line; as the place is joined again it wants to listen", async () => {
    const page = await listening(),
        {voice} = page
    page.socket("closed")
    assert.deepEqual([connections[0].connectionState, voice.state.state, voice.state.why], ["closed", "wait", "later"])
    page.socket("open")
    assert.deepEqual(page.did(), [])
    page.says({voice: true}, "joined")
    assert.deepEqual([page.did(), voice.state.state], [["want true"], "joining"])
    // the page closes it, and nothing of it is left
    voice.close()
    page.says({voice: true}, "joined")
    window.dispatchEvent(new Event("pointerup"))
    assert.deepEqual([page.did(), moqui.voice.current], [["off"], null])
    assert.equal(moqui.voice.open({client: null}), null)
})
