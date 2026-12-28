/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Talking to who is near, in a place of the notification socket (docs/tools/Comms.md, Rooms): moqui.voice, for the page that draws the
 * place. It hears and speaks through the one connection ("line") that the server gives this page. Whom it hears and who hears it is the
 * server's to say; how loud each one is, is the page's (volumes). It shows nothing, keeps nothing and tells the server no distance.
 *
 *     const voice = moqui.voice.open({client})        client: moqui.webrootVue.notificationClient; null where the browser cannot
 *     await voice.listen(true)                        {ok, why}
 *     await voice.speak(true)                         {ok, why}
 *     voice.volumes({[id]: 0..1})                     the ids are those of the place's cards; who is not in it is silent
 *
 * All of it, with the codes of why: docs/ui/Qvt-Client.md, Talking in a place.
 *
 *   - Not known is silent: a slot until the server said whose voice is on it and the page how loud they are, a browser that does not let
 *     the page play yet, and the second after a door (hush).
 *   - The microphone's track is in the connection only while the server says that it is on, for the stay in the place it was pressed in.
 *     Whatever turns it off stops the device, and only a press turns it on again. The one exception is a line that was lost: the device
 *     waits for ten seconds, unheard, for the server to say that it goes on (state.isReturning), and speak(false) ends that too.
 *   - What the page knows first it does first. An answer to what it said earlier changes nothing.
 *   - A call that rings, is entered or has its lobby open comes first (moqui.call, of which only the state, constraints and withDtx are
 *     read).
 *   - All time is that of now(), looked at in tick().
 *
 * It is no script of the shell's: moqui.loadScript("/js/WebrootVoice.js", null, () => !!moqui.voice), and not within a press.
 * Its tests are test/client/WebrootVoice.spec.js.
 */
;(function (root) {
    "use strict"
    const moqui = (root.moqui = root.moqui || {})

    /** How many voices a line brings at once. */
    const SLOTS = 8
    const TICK = 250
    /** So long after a door the server may not know of it yet: nothing is heard, and no microphone turned on for where one was. */
    const AT_DOOR = 1000
    /** So long after a door "noSound" may only mean that the server has not let them into the next place yet. */
    const ARRIVES = 3000
    /** A path that is lost: the time until new credentials are tried, and that they, or a first connection, are given. */
    const BROKEN = 1500
    const CONNECTS = 8000
    /** The waits before each new line is asked for, one after another; the last goes on. */
    const AGAIN = [0, 5000, 15000, 60000]
    /** The longest a press is waited for, and a microphone whose line was lost. */
    const ANSWERS = 10000
    const PRESSES = ["pointerdown", "pointerup", "touchend", "click", "keydown"]
    /** Why somebody is not heard any more who did not move. The server says "door" of the microphone for each place's sound that ends. */
    const UNMOVED = ["call", "notShown", "noSound"]

    const nothing = () => null
    const silence = () => Array(SLOTS).fill(0)
    const callState = () => (moqui.call && moqui.call.state) || null
    const chosenOutput = () => (callState() && callState().settings && callState().settings.audioOut) || ""
    /** Whether a call rings here, is entered or has its lobby open, or the person is in one by another window or device; not by a view of `old`,
     *  of which this page may have missed the end. */
    const isInCall = old => {
        const state = callState()
        if (!state) return false
        if (state.ringing.length > 0 || state.current || Object.keys(state.lobbies).length > 0) return true
        return Object.values(state.calls || {}).some(view => !old.has(view) && moqui.call.legElsewhere(view))
    }
    /** Whether an element is as loud as the page says: an iPhone keeps each at 1. */
    const setsVolume = () => {
        const element = root.document.createElement("audio")
        element.volume = 0.5
        return element.volume === 0.5
    }

    /** What plays the voices of a line, each at a volume of its own, at first 0. By the elements' volume, or where the page has none by a gain,
     *  with the element muted. */
    class Player {
        constructor(changed) {
            this.changed = changed
            this.isByElement = setsVolume()
            this.refused = new Set()
            this.parts = []
            this.output = ""
            this.ctx = null
        }
        /** Whether the browser does not let it play yet. */
        get isBlocked() {
            return this.isByElement ? this.refused.size > 0 : !this.ctx || this.ctx.state !== "running"
        }
        make() {
            if (this.parts.length) return
            const Ctx = root.AudioContext || root.webkitAudioContext
            if (!this.isByElement && Ctx) {
                this.ctx = new Ctx()
                this.ctx.addEventListener("statechange", this.changed)
            }
            this.parts = silence().map(() => {
                const element = root.document.createElement("audio")
                element.autoplay = true
                // not muted where its volume counts: the browser would let it play unheard, and stop it as it is to be heard
                element.muted = !this.isByElement
                element.volume = 0
                return {element, volume: 0, source: null, gain: null}
            })
            this.send(this.output)
        }
        /** Begins all of them. Within a press the browser lets each play from then on, also what it is given later. */
        start() {
            this.make()
            if (this.ctx && this.ctx.state !== "running") Promise.resolve(this.ctx.resume()).then(this.changed, nothing)
            for (const {element} of this.parts)
                Promise.resolve(element.play()).then(
                    () => {
                        if (this.refused.delete(element)) this.changed()
                    },
                    err => {
                        // any other is of what it played before
                        if (!err || err.name !== "NotAllowedError") return
                        this.refused.add(element)
                        this.changed()
                    }
                )
        }
        take(tracks) {
            this.make()
            this.parts.forEach((part, n) => {
                const stream = new root.MediaStream([tracks[n]])
                part.element.srcObject = stream
                if (!this.ctx) return
                part.source = this.ctx.createMediaStreamSource(stream)
                part.gain = this.ctx.createGain()
                part.gain.gain.value = 0
                part.source.connect(part.gain).connect(this.ctx.destination)
            })
            this.start()
        }
        set(n, volume) {
            const part = this.parts[n]
            if (!part || part.volume === volume) return
            part.volume = volume
            if (this.isByElement) part.element.volume = volume
            else if (part.gain) {
                const {gain} = part.gain
                gain.cancelScheduledValues(0)
                // down to nothing at once, to any other without a click
                if (volume === 0) gain.value = 0
                else gain.setTargetAtTime(volume, this.ctx.currentTime, 0.05)
            }
        }
        /** To the device of that id, "" for the browser's own; one that is not there leaves it where it is, as in a call. */
        send(output) {
            this.output = output
            const players = this.ctx ? [this.ctx] : this.parts.map(({element}) => element)
            for (const player of players)
                if (player.setSinkId && (output || player.sinkId)) Promise.resolve(player.setSinkId(output)).catch(nothing)
        }
        drop() {
            this.parts.forEach((part, n) => {
                this.set(n, 0)
                if (part.source) part.source.disconnect()
                if (part.gain) part.gain.disconnect()
                part.source = part.gain = null
                part.element.srcObject = null
            })
        }
        close() {
            this.drop()
            if (this.ctx) Promise.resolve(this.ctx.close()).catch(nothing)
            this.ctx = null
            this.parts = []
            this.refused.clear()
        }
    }

    class Voice {
        constructor({client, now}) {
            const state = {
                state: "off",
                why: "asked",
                listen: false,
                mic: false,
                micWhy: "",
                isReturning: false,
                isSilent: false,
                slots: silence()
            }
            Object.assign(this, {
                client,
                now,
                state: root.Vue && root.Vue.reactive ? root.Vue.reactive(state) : state,
                listeners: new Set(),
                player: new Player(() => this.refresh()),
                output: chosenOutput(),
                // what the person chose; mic: {stage: "asking" (the browser), "waiting" (for a line), "sent", "on" or "lost", in, stream, ...}
                wantsListen: false,
                mic: null,
                micWhy: "",
                offWhy: "asked",
                // what the server was told on this socket, {listen}, its number, and the last state it answered
                told: null,
                no: 0,
                frame: null,
                // whether the socket is in a place as far as is known, and why it says nothing where it is not
                isPlaced: true,
                outWhy: "",
                isResting: false,
                asideWhy: "",
                volumeOf: new Map(),
                slots: silence(),
                before: silence(),
                doorAt: null,
                doorIn: 0,
                // a line that is given up, and when the server is asked for another
                spent: "",
                isUnknown: false,
                tries: 0,
                againAt: null,
                // the calls as they were known when a socket was lost
                oldCalls: new WeakSet()
            })
            this.player.output = this.output
            this.forget()
            const {document, navigator} = root,
                seen = () => document.hidden && this.endMic("hidden", "hidden"),
                devices = () => this.devicesChanged(),
                press = () => this.wantsListen && this.player.isBlocked && this.player.start()
            document.addEventListener("visibilitychange", seen)
            navigator.mediaDevices.addEventListener("devicechange", devices)
            for (const type of PRESSES) root.addEventListener(type, press, true)
            this.offs = [
                client.registerListener("ALL", message => this.hear(message)),
                client.onState(is => is === "closed" && this.lose()),
                () => document.removeEventListener("visibilitychange", seen),
                () => navigator.mediaDevices.removeEventListener("devicechange", devices),
                () => PRESSES.forEach(type => root.removeEventListener(type, press, true))
            ]
            // as a call rings, and not with the next look at the time
            if (root.Vue && root.Vue.watch) this.offs.push(root.Vue.watch(() => isInCall(this.oldCalls), () => this.lookAside(), {flush: "sync"}))
            this.lookAside()
        }

        // ---- what the page asks ----

        /** Resolves {ok, why} once voices can come, or with why they cannot now; the choice holds, and they come as soon as they can. */
        listen(isOn) {
            this.wantsListen = !!isOn && !this.isClosed
            if (!this.wantsListen) {
                this.offWhy = "asked"
                this.sync()
                this.refresh()
                return Promise.resolve({ok: !isOn, why: isOn ? "asked" : ""})
            }
            this.player.start()
            this.sync()
            if (!this.listening) {
                this.listening = {until: this.now() + ANSWERS}
                this.listening.promise = new Promise(settle => (this.listening.settle = settle))
            }
            const {promise} = this.listening
            this.refresh()
            return promise
        }
        /** Resolves {ok, why} once the microphone is on, or with why it is not. Within a press. */
        speak(isOn) {
            if (!isOn) {
                this.endMic("asked")
                return Promise.resolve({ok: true, why: ""})
            }
            const why = this.whyNoMic()
            if (why) return Promise.resolve({ok: false, why})
            if (this.mic && this.mic.stage !== "lost") return this.mic.promise
            this.endMic("lost")
            const mic = {stage: "asking", in: this.stayNow(), stream: null, output: null, since: null}
            mic.promise = new Promise(settle => (mic.settle = settle))
            this.mic = mic
            this.micWhy = ""
            this.askDevice().then(
                stream => this.hasDevice(mic, stream),
                err => {
                    if (mic !== this.mic) return
                    const isRefused = !!err && (err.name === "NotAllowedError" || err.name === "SecurityError")
                    this.endMic(isRefused ? "refused" : "noDevice")
                }
            )
            this.refresh()
            return mic.promise
        }
        whyNoMic() {
            if (this.isClosed) return "asked"
            if (this.asideWhy) return this.asideWhy
            if (root.document.hidden) return "hidden"
            if (!this.client.isOpen()) return "later"
            return this.isPlaced ? "" : this.outWhy
        }
        /** The whole of who is heard and how loud, by the ids of the place's cards. */
        volumes(volumes) {
            this.volumeOf = new Map(
                Object.entries(volumes || {}).map(([id, volume]) => [id, Math.max(0, Math.min(1, Number(volume) || 0))])
            )
            this.before = silence()
            this.play()
        }
        /** The person goes through a door, or is not shown to the others any more ("notShown"), of which the server does not know yet. */
        hush(micWhy = "door") {
            this.doorAt = this.now()
            this.doorIn = this.inNow()
            this.volumeOf = new Map()
            this.play()
            this.endMic(micWhy === "door" ? "moved" : micWhy, micWhy)
            this.refresh()
        }
        rest(isResting) {
            this.isResting = !!isResting
            this.lookAside()
        }
        /** listener(state, was) after each change; was is a copy of what it was. */
        on(listener) {
            this.listeners.add(listener)
            return () => this.listeners.delete(listener)
        }
        close() {
            if (this.isClosed) return
            this.wantsListen = false
            this.offWhy = "asked"
            this.endMic("asked")
            this.sync()
            this.refresh()
            this.isClosed = true
            this.player.close()
            for (const off of this.offs) off()
            clearInterval(this.timer)
            this.listeners.clear()
            if (moqui.voice.current === this) moqui.voice.current = null
        }

        // ---- what is told and asked for ----

        send(frame) {
            // nothing waits for a socket that is not open: it would be said when it is no longer true. The server knows the family by its first member
            if (!this.client.isOpen()) return false
            this.client.send({room: "voice", ...frame})
            return true
        }
        /** Tells the server what is wanted now, where that is another than what it was told. */
        sync() {
            const isWanted = (this.wantsListen || this.holdsMic()) && !this.asideWhy && this.isPlaced && this.client.isOpen()
            if (isWanted) {
                if (this.told && this.told.listen === this.wantsListen) return
                this.told = {listen: this.wantsListen}
                this.askAt = null
                this.send({do: "want", listen: this.wantsListen, no: ++this.no})
                return
            }
            if (this.told) this.send({do: "off", no: ++this.no})
            this.told = this.frame = this.againAt = null
            this.drop()
        }
        /** A call or a rest: all of it is off meanwhile, and listening comes back. */
        lookAside() {
            const why = isInCall(this.oldCalls) ? "call" : this.isResting ? "rest" : ""
            if (this.isClosed || why === this.asideWhy) return
            this.asideWhy = why
            if (why) this.endMic(why, why)
            this.sync()
            this.refresh()
        }
        /** The socket is gone, and with it the line. As the place is joined again the page wants to listen, not to speak. */
        lose() {
            Object.assign(this, {told: null, frame: null, againAt: null, isPlaced: false, outWhy: "later"})
            this.drop()
            this.endMic("later", "lost")
            // that one of them ends is not heard until there is another: the server knows, and says "call" for one that goes on
            for (const view of Object.values((callState() && callState().calls) || {})) this.oldCalls.add(view)
            this.lookAside()
            this.refresh()
        }

        // ---- what the server says ----

        hear(message) {
            if (this.isClosed || !message) return
            const {room, line, error} = message
            if (room === "joined") this.joined(message)
            else if (room !== "voice") return
            else if (message.state) this.stated(message)
            else if (error) this.failed(line || "", error)
            else if (!line || line !== this.line) return
            else if (message.answer) this.answered(message.answer)
            else if (message.slots) this.slotted(message.slots)
            else if (message.is === "connected") {
                this.isThere = true
                this.pathChanged()
            } else if (message.is === "lost") {
                // it gives another by itself
                this.giveUp()
                if (this.told) this.againAt = this.now() + AGAIN[AGAIN.length - 1]
                this.refresh()
            }
        }
        joined({voice}) {
            this.isPlaced = true
            if (voice === false) this.none()
            this.sync()
            this.refresh()
        }
        none() {
            this.wantsListen = false
            this.offWhy = "none"
            this.told = this.frame = this.againAt = null
            this.drop()
            this.endMic("none")
        }
        stated(frame) {
            if (!this.told || !(frame.no >= this.no)) return
            const line = frame.line && frame.line !== this.spent ? frame.line : "",
                was = this.inNow()
            if (line !== this.line) this.drop()
            this.frame = frame
            if (this.inNow() !== was) this.slots = silence()
            if (!frame.line) this.againAt = null
            if (frame.state === "off") {
                if (frame.why === "none") this.none()
                else {
                    // too long in no place: it is wanted again in the next one
                    Object.assign(this, {told: null, frame: null, againAt: null, isPlaced: false, outWhy: "noSound"})
                    this.drop()
                    this.endMic("noSound")
                }
            } else {
                if (line && !this.pc) this.begin(line, frame.ice)
                this.heardMic(frame)
            }
            this.refresh()
        }
        slotted(slots) {
            const ids = silence().map((none, n) => Number(slots[n]) || none)
            // what is still on its way is the voice of who was there
            this.before = ids.map((id, n) => (id && this.slots[n] && id !== this.slots[n] ? this.slots[n] : this.before[n]))
            this.slots = ids
            this.refresh()
        }
        failed(line, error) {
            const now = this.now()
            if (!line) {
                // too much was asked
                if (error !== "rate") return
                if (!this.isAnswered()) this.askAt = now + ANSWERS
                this.isMicOff = false
                if (this.mic && this.mic.stage === "sent") this.endMic("later")
            } else if (line === this.spent) {
                if (error === "unknown") this.isUnknown = true
            } else if (line === this.line && (error === "unknown" || this.isAsking)) {
                this.isUnknown = error === "unknown"
                this.fail()
            }
        }

        // ---- the line ----

        begin(line, iceServers) {
            this.spent = ""
            this.isUnknown = false
            this.againAt = null
            this.line = line
            this.askedAt = this.now()
            try {
                const pc = (this.pc = new root.RTCPeerConnection({iceServers: iceServers || [], bundlePolicy: "max-bundle"}))
                pc.onconnectionstatechange = () => pc === this.pc && this.pathChanged()
                // the order is the server's: what this page says, then its slots
                this.sender = pc.addTransceiver("audio", {direction: "sendonly"}).sender
                this.player.take(silence().map(() => pc.addTransceiver("audio", {direction: "recvonly"}).receiver.track))
            } catch (err) {
                console.warn("voice: no connection", err && err.name)
                this.fail()
                return
            }
            this.offer("begin")
        }
        async offer(what) {
            const {pc, line} = this
            this.isAsking = true
            try {
                await pc.setLocalDescription()
                if (pc === this.pc) this.send({do: what, line, sdp: pc.localDescription.sdp})
            } catch (err) {
                this.brokeOff(pc, err)
            }
        }
        async answered(answer) {
            const {pc} = this
            if (!pc || !this.isAsking) return
            this.isAsking = false
            try {
                const sdp = moqui.call && moqui.call.withDtx ? moqui.call.withDtx(answer) : answer
                await pc.setRemoteDescription({type: "answer", sdp})
            } catch (err) {
                this.brokeOff(pc, err)
            }
        }
        brokeOff(pc, err) {
            if (pc !== this.pc) return
            console.warn("voice: the line failed", err && err.name)
            this.fail()
        }
        isConnected() {
            return !!this.pc && this.isThere && this.pc.connectionState === "connected"
        }
        pathChanged() {
            const {connectionState} = this.pc
            if (connectionState === "connected") {
                this.brokenAt = this.restartedAt = null
                if (this.isConnected()) {
                    this.askedAt = null
                    this.tries = 0
                }
                this.tryMic()
            } else if (connectionState === "disconnected" || connectionState === "failed") {
                if (this.brokenAt === null) this.brokenAt = this.now()
                if (connectionState === "failed" && this.restartedAt === null) this.restart()
            }
            this.refresh()
        }
        restart() {
            this.restartedAt = this.now()
            this.pc.restartIce()
            this.offer("restart")
        }
        lookAtPath(now) {
            if (!this.pc) {
                if (this.againAt !== null && now >= this.againAt) this.again()
                return
            }
            if (this.brokenAt !== null && this.restartedAt === null && now - this.brokenAt >= BROKEN) this.restart()
            const since = this.restartedAt !== null ? this.restartedAt : this.brokenAt === null ? this.askedAt : null
            if (since !== null && now - since >= CONNECTS) this.fail()
        }
        /** The line is no good: another is asked for, later each time that one was none either. */
        fail() {
            this.giveUp()
            // where only the microphone wanted it, nothing does now
            if (!this.told) return
            this.againAt = this.now() + AGAIN[Math.min(this.tries, AGAIN.length - 1)]
            this.tries++
            this.lookAtPath(this.now())
            this.refresh()
        }
        giveUp() {
            const {line, mic} = this
            this.drop()
            this.spent = line
            if (mic && mic.stage === "on") this.loseMic()
            else if (this.holdsMic() && mic.stage !== "lost") this.endMic("later")
        }
        again() {
            // it may be refused too: asked for once more, but not soon
            this.againAt = this.now() + AGAIN[AGAIN.length - 1]
            if (!this.isUnknown) this.send({do: "again", line: this.spent})
            else {
                this.told = this.frame = null
                this.sync()
            }
        }
        drop() {
            const {pc} = this
            this.unplug()
            this.forget()
            this.player.drop()
            if (!pc) return
            pc.onconnectionstatechange = null
            pc.close()
        }
        forget() {
            Object.assign(this, {line: "", pc: null, sender: null, isThere: false, isAsking: false})
            Object.assign(this, {askedAt: null, brokenAt: null, restartedAt: null, slots: silence(), before: silence()})
        }

        // ---- the microphone ----

        async askDevice() {
            const {call} = moqui
            return root.navigator.mediaDevices.getUserMedia(
                call && call.constraints ? call.constraints(false) : {audio: true, video: false}
            )
        }
        hasDevice(mic, stream) {
            const [track] = stream.getAudioTracks()
            if (mic !== this.mic || !track) {
                stream.getTracks().forEach(one => one.stop())
                if (mic === this.mic) this.endMic("noDevice")
                return
            }
            Object.assign(mic, {stage: "waiting", stream, track, since: this.now(), output: this.outputNow()})
            track.addEventListener("ended", () => mic === this.mic && this.endMic("noDevice", "device"))
            this.sync()
            if (this.frame) this.heardMic(this.frame)
            this.refresh()
        }
        holdsMic() {
            return !!this.mic && this.mic.stage !== "asking"
        }
        /** Asks for it, once a line is there, for the stay it was pressed in. */
        tryMic() {
            const {mic, frame} = this
            if (!mic || mic.stage !== "waiting" || !this.isAnswered() || frame.state !== "on") return
            if (!this.isConnected() || this.isAtDoor()) return
            mic.in = mic.in || this.inNow()
            mic.stage = "sent"
            this.isMicOff = false
            this.send({do: "mic", on: true, in: mic.in})
        }
        heardMic(frame) {
            const {mic} = this,
                stay = this.inNow()
            if (mic && !mic.in) mic.in = this.stayNow()
            if (mic && mic.in && stay && stay !== mic.in) {
                const isUnmoved = frame.state === "wait" && UNMOVED.includes(frame.why),
                    micWhy = frame.micWhy === "elsewhere" ? "elsewhere" : isUnmoved ? frame.why : "door"
                this.endMic(micWhy === "door" ? "moved" : micWhy, micWhy, true)
            }
            if (!this.holdsMic()) {
                // it is on there and not here: what was said was not heard, or is on its way, or it is for a stay it was not pressed in
                if (frame.mic && !this.isMicOff) this.micOff(stay)
                return
            }
            const isPassing = frame.state === "on" || this.isBetween()
            const isLate = mic.stage === "lost" && this.now() - mic.since >= ANSWERS
            if (frame.mic && mic.stage !== "waiting" && !isLate) this.micOn(mic)
            else if (mic.stage === "on") {
                if (frame.micWhy === "lost") this.loseMic()
                else this.endMic(frame.micWhy || frame.why || "", frame.micWhy || frame.why || "", true)
            } else if (mic.stage === "lost") {
                if (frame.micWhy && frame.micWhy !== "lost") this.endMic(frame.micWhy, frame.micWhy, true)
            } else if (!isPassing) this.endMic(frame.why, "", true)
            else this.tryMic()
        }
        micOn(mic) {
            const {sender} = this
            if (!sender) return
            mic.stage = "on"
            if (sender.track !== mic.track)
                sender.replaceTrack(mic.track).catch(() => mic === this.mic && this.endMic("noDevice", "device"))
            mic.settle({ok: true, why: ""})
        }
        micOff(stay) {
            this.isMicOff = true
            this.send({do: "mic", on: false, in: stay})
        }
        unplug() {
            if (this.sender) this.sender.replaceTrack(null).catch(nothing)
        }
        loseMic() {
            this.unplug()
            this.mic.stage = "lost"
            this.mic.since = this.now()
        }
        /** Off, whatever it was at; why is for who waits for the press, micWhy for who looks. isSaid: the server knows. */
        endMic(why, micWhy = "", isSaid = false) {
            const {mic} = this
            if (!mic) return
            this.mic = null
            this.micWhy = micWhy
            if (mic.stream) mic.stream.getTracks().forEach(track => track.stop())
            if (["on", "sent", "lost"].includes(mic.stage)) {
                this.unplug()
                // without listening the line goes as well (sync), which says it too
                if (!isSaid && this.told && this.wantsListen && !this.asideWhy) this.micOff(mic.in)
            }
            mic.settle({ok: false, why})
            this.sync()
            this.refresh()
        }
        /** What the voices come out of, as text; where the browser does not say, all that is plugged in. */
        async outputNow() {
            const {mediaDevices} = root.navigator,
                devices = await mediaDevices.enumerateDevices().catch(() => []),
                outputs = devices.filter(({kind}) => kind === "audiooutput"),
                chosen = outputs.find(({deviceId}) => deviceId === (this.output || "default")),
                said = outputs.length
                    ? [chosen || (this.output ? {} : outputs[0])]
                    : devices.filter(({kind}) => kind === "audioinput")
            return JSON.stringify(said.map(({deviceId, groupId, label}) => [deviceId, groupId, label]))
        }
        /** A headset that is unplugged leaves its voices to the loudspeaker, which an open microphone hears. */
        async devicesChanged() {
            const {mic} = this
            if (!this.holdsMic()) return
            const [was, is] = await Promise.all([mic.output, this.outputNow()])
            if (mic === this.mic && was !== is) this.endMic("noDevice", "device")
        }

        // ---- what holds ----

        inNow() {
            return (this.frame && this.frame.in) || 0
        }
        /** The number of the stay a press is for; 0 while that is not known: at a door the server counts one up as the sound of the one
         *  place ends, and one more as that of the next begins. */
        stayNow() {
            return this.isAtDoor() || this.isBetween() ? 0 : this.inNow()
        }
        /** Whether the sound of the one place is over and that of the next is still to begin. */
        isBetween() {
            const {state, why} = this.frame || {}
            if (state !== "wait") return false
            return why === "crossing" || (why === "noSound" && this.doorAt !== null && this.now() - this.doorAt < ARRIVES)
        }
        isAnswered() {
            return !!this.told && !!this.frame && this.frame.no >= this.no
        }
        isAtDoor() {
            return this.doorAt !== null && this.now() - this.doorAt < AT_DOOR && this.inNow() === this.doorIn
        }
        stateNow() {
            if (!this.wantsListen && !this.holdsMic()) return ["off", this.offWhy]
            if (this.asideWhy) return ["wait", this.asideWhy]
            if (!this.client.isOpen()) return ["wait", "later"]
            if (!this.isPlaced) return ["wait", this.outWhy]
            if (!this.frame) return ["joining", ""]
            if (this.frame.state === "wait") return ["wait", this.frame.why || "later"]
            if (this.isConnected()) return ["on", ""]
            return this.pc && !this.tries ? ["joining", ""] : ["wait", "later"]
        }
        play() {
            const isHeard = this.wantsListen && !!this.frame && this.frame.state === "on" && !this.isAtDoor(),
                volumeOf = id => this.volumeOf.get(String(id)) || 0
            this.slots.forEach((id, n) => {
                const was = this.before[n]
                this.player.set(n, isHeard && id ? Math.min(volumeOf(id), was ? volumeOf(was) : 1) : 0)
            })
        }
        refresh() {
            if (this.isClosed) return
            this.play()
            const {state, mic} = this,
                [is, why] = this.stateNow(),
                holds = {
                    state: is,
                    why,
                    listen: this.wantsListen,
                    mic: !!mic && mic.stage === "on",
                    micWhy: !mic ? this.micWhy : mic.stage === "lost" ? "lost" : "",
                    isReturning: !!mic && mic.stage === "lost",
                    isSilent: this.wantsListen && is === "on" && this.player.isBlocked,
                    slots: this.slots
                },
                was = {...state},
                changed = Object.keys(holds).filter(key => String(holds[key]) !== String(state[key]))
            for (const key of changed) state[key] = key === "slots" ? [...holds.slots] : holds[key]
            this.settleListen(is, why)
            const isBusy = this.wantsListen || !!mic || !!this.pc
            if (isBusy && !this.timer) this.timer = setInterval(() => this.tick(), TICK)
            else if (!isBusy && this.timer) this.timer = clearInterval(this.timer)
            if (!changed.length) return
            for (const listener of [...this.listeners])
                try {
                    listener(state, was)
                } catch (err) {
                    console.error("voice", err)
                }
        }
        settleListen(is, why) {
            const {listening} = this
            if (!listening) return
            const isLate = this.now() >= listening.until,
                isOn = is === "on" && this.isAnswered(),
                // what was asked just now has no answer yet
                isUnanswered = !!this.told && !this.isAnswered(),
                isPending = is === "on" || is === "joining" || this.isBetween() || isUnanswered
            if (!isOn && isPending && !isLate && this.wantsListen) return
            this.listening = null
            listening.settle(isOn ? {ok: true, why: ""} : {ok: false, why: isPending && this.wantsListen ? "later" : why})
        }
        tick() {
            if (this.isClosed) return
            const now = this.now(),
                {mic} = this,
                output = chosenOutput()
            this.lookAside()
            if (this.told && !this.client.isOpen()) this.lose()
            if (output !== this.output) {
                // another device than the one the microphone was turned on beside
                if (this.holdsMic()) this.endMic("noDevice", "device")
                this.output = output
                this.player.send(output)
            }
            if (this.holdsMic() && mic.stage !== "on" && now - mic.since >= ANSWERS)
                if (mic.stage === "lost") this.endMic("lost", "lost")
                else this.endMic("later")
            if (this.askAt && now >= this.askAt) {
                this.told = null
                this.sync()
            }
            this.lookAtPath(now)
            // on, once it can be; or off, where there is no sound behind the door
            if (mic && mic === this.mic && mic.stage === "waiting" && this.isAnswered()) this.heardMic(this.frame)
            this.before = silence()
            this.refresh()
        }
    }

    moqui.voice = {
        /** The page's one, which ends when another is opened. */
        current: null,
        open({client, now = () => root.performance.now()} = {}) {
            const {mediaDevices} = root.navigator
            if (!client || !root.RTCPeerConnection || !mediaDevices || !mediaDevices.getUserMedia) return null
            if (moqui.voice.current) moqui.voice.current.close()
            moqui.voice.current = new Voice({client, now})
            return moqui.voice.current
        }
    }
})(typeof window !== "undefined" ? window : globalThis)
