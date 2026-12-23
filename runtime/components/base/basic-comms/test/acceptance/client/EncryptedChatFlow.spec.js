// Encrypted chat rooms in browsers (plans/archive/Comms-Framework.md §4.5, C7; docs/interfaces/Chat-Keys.md "Encrypted rooms"):
// chat.crypto.a makes an encrypted room with chat.crypto.b and chat.crypto.c (CallClientFixtures). Each page holds its own
// crypto device (moqui.crypto over matrix-sdk-crypto); messages are Megolm-encrypted in the sending page and decrypted in
// the others (moqui.chat.sealMessage, openEvents), an image goes up encrypted and comes back as a decrypted blob, and
// nothing the sender posted, nor its outbox in localStorage, holds the plaintext. When chat.crypto.c leaves, the next
// message is in a new Megolm session that c cannot decrypt. A second tab of the same browser (a window the page opens, which
// shares the browser's storage, Web Locks and BroadcastChannel) reads through the tab that holds the store, and takes the store
// when that one closes it. A new device of chat.crypto.a (a page of its own, so a new store) reads nothing older until it
// restores the key backup with the recovery key, and after "New recovery key" the old key still restores its older version.
// With only verified devices on (the sender's setting, or the room's), an unverified device cannot read the next message: the
// sender's page knows whose device it left out, and the reader's says the sender has not verified it (COM-UI-013). chat.crypto.a
// verifies chat.crypto.b by emoji, so the room's lock gets its check, and b's new device then stops chat.crypto.a's next send
// until it is verified (the send then goes) or let through for the room, which "only verified devices" still leaves out
// (§6.1 rule 3). A
// store re-made under another key is reported and kept, never deleted unasked, until "Start over". A store from before the
// derived store key (its random key stored, set here through Tools) moves to a new device with its room keys. A new device of
// chat.crypto.b, who has no key backup, reads an older message once b's first device verifies it by emoji: that device forwards
// the room key the new one asks for.
// Run: ./moq accept basic-comms --spec EncryptedChatFlow
const PASSWORD = "Meadow-quartz-43!"
const SECRET = "Encrypted lunch plans 7f3a"
const LATER = "After c left 91be"
// a 1x1 PNG
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
let a = null
let b = null
let c = null
const room = {}

// helpers defined in each page: a Chat transition, an encrypted send, a timeline page opened
const HELPERS = `(() => {
    const base = "/apps/BasicComms/Chat/";
    window.__e2ee = {
        post: (name, params) => window.moqui.request(base + name, { method: "POST", params }).then((r) => r.json || {}),
        get: (name, params) => window.moqui.request(base + name, { params }).then((r) => r.json || {}),
        send: (roomId, members, html, files) => window.moqui.chat.sealMessage(roomId, members, html, files || []).then((sealed) =>
            window.__e2ee.post("send", Object.assign({ chatRoomId: roomId, clientRef: window.moqui.chat.newClientRef(),
                chatAttachmentIds: (files || []).map((f) => f.chatAttachmentId).join(",") }, sealed))),
        page: (roomId) => window.__e2ee.get("timeline", { chatRoomId: roomId, limit: 50 }).then((page) =>
            window.moqui.chat.openEvents(roomId, page.eventList || [], (file) => base + "attachment?chatAttachmentId=" + file.chatAttachmentId)
                .then((list) => list.filter((e) => e.type === "message")))
    };
    window.__posted = [];
    const fetch = window.fetch;
    window.fetch = (url, init) => { if (init && init.body && typeof init.body === "string") window.__posted.push(init.body); return fetch(url, init); };
    return true;
})()`

spec({
    setupSpec() {
        a = browser.newPage({user: "chat.crypto.a", password: PASSWORD, timeout: 30})
        b = browser.newPage({user: "chat.crypto.b", password: PASSWORD, timeout: 30})
        c = browser.newPage({user: "chat.crypto.c", password: PASSWORD, timeout: 30})
        for (const page of [a, b, c]) {
            page.allowProblems(/userPhoto\?userId=/)
            page.goto("/qapps/BasicComms/Home")
            page.evaluate(HELPERS)
        }
        room.a = a.evaluate(() => window.moqui.webrootVue.userId)
        room.b = b.evaluate(() => window.moqui.webrootVue.userId)
        room.c = c.evaluate(() => window.moqui.webrootVue.userId)
        room.id = a.evaluate((ids) => window.__e2ee.post("createRoom", {roomTypeEnumId: "private", roomName: "Encrypted spec " + Date.now(),
            memberUserIds: ids.join(","), encrypted: "true"}).then((out) => out.chatRoomId), [room.b, room.c])
        // each device made first, so the room key reaches it
        for (const page of [a, b, c]) page.evaluate(() => window.moqui.crypto.ensureDevice().then(() => true))
    }
})

feature("an encrypted message and an encrypted image go both ways; the server and the outbox never hold the plaintext", {
    when() {
        const members = [room.a, room.b, room.c]
        // chat.crypto.a: an image encrypted and uploaded, then a message naming it, through the outbox (localStorage)
        const sent = a.evaluate(([roomId, members, secret, png]) => {
            const bytes = Uint8Array.from(atob(png), (ch) => ch.charCodeAt(0))
            return window.moqui.chat.sealFile(new Blob([bytes], {type: "image/png"})).then((sealed) => {
                const form = new FormData()
                form.append("chatRoomId", roomId)
                form.append("file", sealed.blob, "encrypted")
                if (window.moqui.sessionToken) form.append("moquiSessionToken", window.moqui.sessionToken)
                return window.moqui.request("/apps/BasicComms/Chat/upload", {method: "POST", params: form}).then((r) => {
                    const stored = r.json.uploadList[0]
                    const file = {chatAttachmentId: stored.chatAttachmentId, fileName: "dot.png", contentType: "image/png", fileSize: bytes.length, info: sealed.info}
                    return window.moqui.chat.sealMessage(roomId, members, "<p>" + secret + "</p>", [file]).then((params) => {
                        params.chatAttachmentIds = file.chatAttachmentId
                        let outboxSeen = ""
                        const save = window.moqui.chat.saveOutbox
                        window.moqui.chat.saveOutbox = (list) => { outboxSeen += JSON.stringify(list); return save(list) }
                        return window.moqui.chat.send({chatRoomId: roomId, url: "/apps/BasicComms/Chat/send", params, text: "", sealed: true}).then((out) => {
                            window.moqui.chat.saveOutbox = save
                            return {out, stored, outboxSeen}
                        })
                    })
                })
            })
        }, [room.id, members, SECRET, PNG])
        // chat.crypto.b: the room in Chat shows the message, decrypted, and the image from a decrypted blob
        b.goto("/qapps/BasicComms/Chat?chatRoomId=" + room.id)
        const shown = b.waitFor((secret) => document.body.innerText.indexOf(secret) >= 0, {arg: SECRET, timeout: 15})
        const image = b.waitFor(() => { const img = document.querySelector("img[src^='blob:']"); return img && img.naturalWidth > 0 ? img.naturalWidth : 0 }, {timeout: 15})
        b.evaluate(HELPERS)
        const reply = b.evaluate(([roomId, members]) => window.__e2ee.send(roomId, members, "<p>Reply from b</p>"), [room.id, members])
        const atA = a.evaluate((roomId) => window.__e2ee.page(roomId).then((list) => list.map((e) => e.bodyText)), room.id)
        const serverRow = b.evaluate((roomId) => window.__e2ee.get("timeline", {chatRoomId: roomId, limit: 50}).then((page) => JSON.stringify(page)), room.id)
        const posted = a.evaluate(() => window.__posted)
        const stored = a.evaluate(() => JSON.stringify(window.localStorage))
        return {sent, shown, image, reply, atA, serverRow, posted, stored}
    },
    then({sent, shown, image, reply, atA, serverRow, posted, stored}) {
        sent.out.sent == true
        sent.stored.fileName == "encrypted"
        sent.outboxSeen.indexOf("encryptedJson") >= 0
        sent.outboxSeen.indexOf(SECRET) < 0
        shown == true
        image == 1
        reply.eventSeq > 0
        atA.indexOf("Reply from b") >= 0
        atA.indexOf(SECRET) >= 0
        serverRow.indexOf(SECRET) < 0
        serverRow.indexOf("m.megolm.v1.aes-sha2") >= 0
        posted.length > 0
        posted.every((body) => body.indexOf(SECRET) < 0)
        stored.indexOf(SECRET) < 0
    }
})

feature("a member who leaves gets no key of the next message: it is in a new session they cannot decrypt", {
    when() {
        const before = a.evaluate(([roomId, members]) => window.__e2ee.send(roomId, members, "<p>Before c leaves</p>"), [room.id, [room.a, room.b, room.c]])
        const cRead = c.evaluate(([roomId, seq]) => window.__e2ee.page(roomId).then((list) => (list.find((e) => e.eventSeq === seq) || {}).bodyText || null),
            [room.id, before.eventSeq])
        c.evaluate((roomId) => window.__e2ee.post("leave", {chatRoomId: roomId}), room.id)
        // chat.crypto.a's page hears the leave (rotateRoom) and sends to the members now in the room
        a.evaluate((roomId) => window.moqui.crypto.rotateRoom(roomId), room.id)
        const after = a.evaluate(([roomId, members, text]) => window.__e2ee.send(roomId, members, "<p>" + text + "</p>"), [room.id, [room.a, room.b], LATER])
        const sealedAfter = a.evaluate(([roomId, seq]) => window.__e2ee.get("timeline", {chatRoomId: roomId, eventSeq: seq}).then((p) => p.eventList[0]),
            [room.id, after.eventSeq])
        const sealedBefore = a.evaluate(([roomId, seq]) => window.__e2ee.get("timeline", {chatRoomId: roomId, eventSeq: seq}).then((p) => p.eventList[0]),
            [room.id, before.eventSeq])
        // c is given the ciphertext (it cannot read the room any more) and still cannot decrypt it
        const cAfter = c.evaluate(([roomId, item]) => window.moqui.crypto.decryptRoom(roomId, item), [room.id, sealedAfter])
        const bAfter = b.evaluate(([roomId, item]) => window.moqui.crypto.decryptRoom(roomId, item), [room.id, sealedAfter])
        return {cRead, sealedBefore, sealedAfter, cAfter, bAfter}
    },
    then({cRead, sealedBefore, sealedAfter, cAfter, bAfter}) {
        cRead == "Before c leaves"
        sealedAfter.encrypted.session_id != sealedBefore.encrypted.session_id
        !!cAfter.error
        bAfter.content.body == LATER
    }
})

feature("a second tab of the same browser reads through the tab that holds the store, and takes the store when that tab closes it", {
    when() {
        const item = a.evaluate(([roomId]) => window.__e2ee.get("timeline", {chatRoomId: roomId, limit: 50})
            .then((p) => p.eventList.filter((e) => e.encrypted).pop()), [room.id])
        b.evaluate(() => { window.__secondTab = window.open("/qapps/BasicComms/Home", "secondTab"); return !!window.__secondTab })
        b.waitFor(() => { const w = window.__secondTab; return !!(w && w.moqui && w.moqui.crypto && w.moqui.webrootVue && w.moqui.webrootVue.userId) }, {timeout: 15})
        const relayed = b.evaluate(([roomId, item]) => {
            const other = window.__secondTab
            return other.moqui.crypto.decryptRoom(roomId, item).then((out) => ({role: other.moqui.crypto.state.role, body: out.content ? out.content.body : null,
                leader: window.moqui.crypto.state.role}))
        }, [room.id, item])
        // a page that knows the user and deviceId (localStorage) but not the store key finds no leader to ask
        const probe = b.evaluate(([roomId, item]) => new Promise((resolve) => {
            const user = window.moqui.webrootVue.userId
            const names = ["moqui-crypto:" + user + ":" + window.moqui.crypto.thisDeviceId(), "moqui-crypto:" + user + ":" + window.moqui.crypto.thisDeviceId() + ":0"]
            const channels = names.map((name) => new BroadcastChannel(name))
            const heard = []
            channels.forEach((ch) => { ch.onmessage = (e) => heard.push(e.data && e.data.op) })
            channels.forEach((ch, i) => ch.postMessage({ op: "call", id: "probe" + i, tab: "probe", name: "decryptRoom", args: [roomId, item] }))
            setTimeout(() => { channels.forEach((ch) => ch.close()); resolve(heard) }, 1000)
        }), [room.id, item])
        // the first tab closes its store: the second takes it and reads on its own
        const taken = b.evaluate(([roomId, item]) => {
            const other = window.__secondTab
            return window.moqui.crypto.close().then(() => new Promise((resolve) => {
                const started = Date.now()
                const look = () => {
                    if (other.moqui.crypto.state.role === "leader" || Date.now() - started > 10000) resolve(other.moqui.crypto.state.role)
                    else setTimeout(look, 100)
                }
                look()
            })).then((role) => other.moqui.crypto.decryptRoom(roomId, item).then((out) => ({role, body: out.content ? out.content.body : null})))
        }, [room.id, item])
        return {item, relayed, probe, taken}
    },
    then({item, relayed, probe, taken}) {
        probe == []
        relayed.leader == "leader"
        relayed.role == "follower"
        relayed.body == LATER
        taken.role == "leader"
        taken.body == LATER
    }
})

feature("only verified devices: with the sender's setting, or the room's, a device nobody verified gets no key of what follows", {
    when() {
        const members = [room.a, room.b]
        const readBy = (page, seq) => page.evaluate(([roomId, seq]) => window.__e2ee.get("timeline", {chatRoomId: roomId, eventSeq: seq})
            .then((p) => window.moqui.crypto.decryptRoom(roomId, p.eventList[0])).then((out) => (out.content ? out.content.body : null)), [room.id, seq])
        const setMine = (page, on) => page.evaluate((on) => window.moqui.request("/apps/BasicComms/Settings/Devices/storeKeySettings",
            {method: "POST", params: {verifiedDevicesOnly: on ? "true" : "false"}}).then(() => window.moqui.crypto.settingsChanged()), on)
        // b's own setting: chat.crypto.a's device is not verified for b, so it cannot read b's next message
        setMine(b, true)
        const mine = b.evaluate(([roomId, members]) => window.__e2ee.send(roomId, members, "<p>Only verified b</p>"), [room.id, members])
        const leftOut = b.evaluate((roomId) => window.moqui.crypto.leftOut(roomId), room.id)
        const aReadsMine = readBy(a, mine.eventSeq)
        const aWhy = a.evaluate(([roomId, seq]) => window.__e2ee.get("timeline", {chatRoomId: roomId, eventSeq: seq})
            .then((p) => window.moqui.crypto.decryptRoom(roomId, p.eventList[0]))
            .then((out) => ({withheld: out.withheld || null, text: window.moqui.chat.undecryptableText(out.withheld, "B")})), [room.id, mine.eventSeq])
        const bReadsMine = readBy(b, mine.eventSeq)
        setMine(b, false)
        const open = b.evaluate(([roomId, members]) => window.__e2ee.send(roomId, members, "<p>To all b</p>"), [room.id, members])
        const aReadsOpen = readBy(a, open.eventSeq)
        const leftOutOpen = b.evaluate((roomId) => window.moqui.crypto.leftOut(roomId), room.id)
        // the room's setting, by its owner chat.crypto.a: b's device is not verified for chat.crypto.a
        const roomOn = a.evaluate((roomId) => window.__e2ee.post("setVerifiedDevicesOnly", {chatRoomId: roomId, verifiedDevicesOnly: "true"})
            .then((out) => { window.moqui.crypto.settingsChanged(); return out }), room.id)
        const notMember = c.evaluate((roomId) => window.__e2ee.post("setVerifiedDevicesOnly", {chatRoomId: roomId, verifiedDevicesOnly: "false"}), room.id)
        const roomMessage = a.evaluate(([roomId, members]) => window.__e2ee.send(roomId, members, "<p>Only verified room</p>"), [room.id, members])
        const bReadsRoom = readBy(b, roomMessage.eventSeq)
        a.evaluate((roomId) => window.__e2ee.post("setVerifiedDevicesOnly", {chatRoomId: roomId, verifiedDevicesOnly: "false"})
            .then(() => window.moqui.crypto.settingsChanged()), room.id)
        return {aReadsMine, bReadsMine, aReadsOpen, roomOn, notMember, bReadsRoom, leftOut, aWhy, leftOutOpen}
    },
    then({aReadsMine, bReadsMine, aReadsOpen, roomOn, notMember, bReadsRoom, leftOut, aWhy, leftOutOpen}) {
        aReadsMine == null
        leftOut.some((device) => device.userId == room.a)
        aWhy.withheld == "m.unverified"
        aWhy.text.startsWith("B has not verified this device")
        leftOutOpen.length == 0
        bReadsMine == "Only verified b"
        aReadsOpen == "To all b"
        roomOn.verifiedDevicesOnly == true
        notMember.reasonCode == "notFound"
        bReadsRoom == null
    }
})

// COM-UI-013, §6.1 rule 3: another person verified by emoji (Chat's Verify), so the room's lock gets its check; then a new
// device of that verified person is said before the next send, and Send anyway lets it through
feature("chat.crypto.a verifies chat.crypto.b by emoji: the room's label has its check; b's new device stops the next send until verified (then it goes) or let through for the room, which only verified devices still leaves out", {
    when() {
        const members = [room.a, room.b]
        // cross-signing on both: the emoji comparison then verifies b's identity, so b's signed devices too
        for (const page of [a, b]) page.evaluate(() => window.moqui.crypto.setupCrossSigning(false).then(() => true))
        const bDevice = b.evaluate(() => window.moqui.crypto.thisDeviceId())
        const flowId = a.waitFor(async (d) => {
            await window.moqui.crypto.sync()
            try { return await window.moqui.crypto.verifyDevice(d.userId, d.deviceId) } catch (err) { return null }
        }, {arg: {userId: room.b, deviceId: bDevice}, timeout: 15})
        const shown = (page, check) => page.waitFor(([id, test]) => {
            const v = (window.moqui.crypto.state.verifications || []).find((item) => item.flowId === id)
            const checks = {requested: (x) => x.phase === "requested", ready: (x) => x.ready, emoji: (x) => x.emojis && x.emojis.length === 7, done: (x) => x.done}
            return v && checks[test](v) ? JSON.parse(JSON.stringify(v)) : null
        }, {arg: [flowId, check], timeout: 15})
        const asked = shown(b, "requested")
        b.evaluate((id) => window.moqui.crypto.verification(id, "accept").then(() => true), flowId)
        shown(a, "ready")
        a.evaluate((id) => window.moqui.crypto.verification(id, "sas").then(() => true), flowId)
        const aEmoji = shown(a, "emoji").emojis.map((e) => e.symbol)
        const bEmoji = shown(b, "emoji").emojis.map((e) => e.symbol)
        for (const page of [a, b]) page.evaluate((id) => window.moqui.crypto.verification(id, "confirm").then(() => true), flowId)
        shown(a, "done")
        shown(b, "done")
        // the room as chat.crypto.a's Chat shows it (moqui.chat.trustOf, e2eeLabel)
        const seen = a.waitFor(async ([roomId, members, me, other]) => {
            const trust = window.moqui.chat.trustOf(await window.moqui.crypto.roomTrust(roomId, members), me)
            const label = window.moqui.chat.e2eeLabel({ encrypted: true, roomTypeEnumId: "CrtPrivate" }, trust)
            return trust.people[other] && trust.people[other].verified ? { label: label.state, person: trust.people[other].verified } : null
        }, {arg: [room.id, members, room.a, room.b], timeout: 15})
        // b on a new browser: a device b did not sign, of a person chat.crypto.a verified
        const b2 = browser.newPage({user: "chat.crypto.b", password: PASSWORD, timeout: 30})
        b2.allowProblems(/userPhoto\?userId=/)
        b2.goto("/qapps/BasicComms/Home")
        b2.evaluate(HELPERS)
        const newDevice = b2.evaluate(() => window.moqui.crypto.ensureDevice().then((d) => d.deviceId))
        const refused = a.waitFor(async ([roomId, members]) => {
            await window.moqui.crypto.sync()
            try { await window.__e2ee.send(roomId, members, "<p>To verified b</p>"); return null } catch (err) {
                return err && err.reasonCode === "verifiedUserProblem" ? { reasonCode: err.reasonCode, problems: err.problems } : null }
        }, {arg: [room.id, members], timeout: 20})
        // Verify, then send: chat.crypto.a verifies b's new device by emoji (b did not sign it), and the send goes with no question
        // b's new browser opens the room (Chat reads its trust), so it knows chat.crypto.a's devices
        b2.evaluate(([roomId, members]) => window.moqui.crypto.roomTrust(roomId, members).then(() => true), [room.id, members])
        const flow2 = a.waitFor(async (d) => {
            await window.moqui.crypto.sync()
            try { return await window.moqui.crypto.verifyDevice(d.userId, d.deviceId) } catch (err) { return null }
        }, {arg: {userId: room.b, deviceId: newDevice}, timeout: 15})
        // a page opened late may not hear its pushes yet: each look syncs first
        const shown2 = (page, check) => page.waitFor(async ([id, test]) => {
            await window.moqui.crypto.sync().catch(() => null)
            const v = (window.moqui.crypto.state.verifications || []).find((item) => item.flowId === id)
            const checks = {requested: (x) => x.phase === "requested", ready: (x) => x.ready, emoji: (x) => x.emojis && x.emojis.length === 7, done: (x) => x.done}
            return v && checks[test](v) ? JSON.parse(JSON.stringify(v)) : null
        }, {arg: [flow2, check], timeout: 15})
        shown2(b2, "requested")
        b2.evaluate((id) => window.moqui.crypto.verification(id, "accept").then(() => true), flow2)
        shown2(a, "ready")
        a.evaluate((id) => window.moqui.crypto.verification(id, "sas").then(() => true), flow2)
        shown2(a, "emoji")
        shown2(b2, "emoji")
        for (const page of [a, b2]) page.evaluate((id) => window.moqui.crypto.verification(id, "confirm").then(() => true), flow2)
        shown2(a, "done")
        const verifiedThenSent = a.evaluate(([roomId, members]) => window.__e2ee.send(roomId, members, "<p>After Verify</p>")
            .then((out) => ({eventSeq: out.eventSeq}), (err) => ({reasonCode: err && err.reasonCode, errors: err && err.errors})), [room.id, members])
        // Send anyway: a third device of b, let through for this room by its key, not as the SDK's trust
        const b3 = browser.newPage({user: "chat.crypto.b", password: PASSWORD, timeout: 30})
        b3.allowProblems(/userPhoto\?userId=/)
        b3.goto("/qapps/BasicComms/Home")
        const thirdDevice = b3.evaluate(() => window.moqui.crypto.ensureDevice().then((d) => d.deviceId))
        const refusedAgain = a.waitFor(async ([roomId, members]) => {
            await window.moqui.crypto.sync()
            try { await window.__e2ee.send(roomId, members, "<p>To b again</p>"); return null } catch (err) {
                return err && err.reasonCode === "verifiedUserProblem" ? { problems: err.problems } : null }
        }, {arg: [room.id, members], timeout: 20})
        const sent = a.evaluate(([roomId, members, problems]) => window.moqui.crypto.acceptProblems(roomId, problems)
            .then(() => window.__e2ee.send(roomId, members, "<p>Sent anyway</p>")), [room.id, members, refusedAgain.problems])
        // only verified devices stays strict: the device let through is not verified, so it is left out there
        const setMine = (on) => a.evaluate((on) => window.moqui.request("/apps/BasicComms/Settings/Devices/storeKeySettings",
            {method: "POST", params: {verifiedDevicesOnly: on ? "true" : "false"}}).then(() => window.moqui.crypto.settingsChanged()), on)
        setMine(true)
        a.evaluate(([roomId, members]) => window.__e2ee.send(roomId, members, "<p>Only verified a</p>"), [room.id, members])
        const strictLeftOut = a.evaluate((roomId) => window.moqui.crypto.leftOut(roomId), room.id)
        setMine(false)
        const trustAfter = a.evaluate(([roomId, members]) => window.moqui.crypto.roomTrust(roomId, members), [room.id, members])
        return {asked, aEmoji, bEmoji, seen, newDevice, refused, verifiedThenSent, thirdDevice, refusedAgain, sent, strictLeftOut, trustAfter,
            problemText: a.evaluate((problems) => window.moqui.chat.problemsText(problems, () => "B")[0], refused.problems)}
    },
    then({asked, aEmoji, bEmoji, seen, newDevice, refused, verifiedThenSent, thirdDevice, refusedAgain, sent, strictLeftOut, trustAfter, problemText}) {
        asked.otherUserId == room.a
        aEmoji.length == 7
        aEmoji.join(" ") == bEmoji.join(" ")
        seen.person == true
        seen.label == "verified"
        refused.reasonCode == "verifiedUserProblem"
        refused.problems.some((problem) => problem.userId == room.b && problem.deviceId == newDevice && problem.kind == "newDevice")
        problemText.startsWith("B has a new device that is not verified")
        verifiedThenSent.eventSeq > 0
        refusedAgain.problems.length == 1 && refusedAgain.problems[0].deviceId == thirdDevice
        sent.eventSeq > 0
        strictLeftOut.some((device) => device.deviceId == thirdDevice)
        !strictLeftOut.some((device) => device.deviceId == newDevice)
        trustAfter.users.find((user) => user.userId == room.b).devices.find((device) => device.deviceId == thirdDevice).verified == false
    }
})

feature("a store this browser cannot open is kept and reported, never deleted unasked; Start over makes a new device", {
    when() {
        const page = browser.newPage({user: "chat.crypto.c", password: PASSWORD, timeout: 30})
        page.allowProblems(/userPhoto\?userId=|crypto store|encryption keys/)
        page.goto("/qapps/BasicComms/Home")
        const result = page.evaluate(async () => {
            const crypto = window.moqui.crypto
            const first = await crypto.ensureDevice()
            const prefix = "moqui-crypto-" + first.userId + "-" + first.deviceId
            await crypto.close()
            // the store made again under another key: what a wrong key, or a store spoilt on disk, is to this browser
            const drop = (name) => new Promise((resolve) => { const req = indexedDB.deleteDatabase(name); req.onsuccess = req.onerror = req.onblocked = () => resolve() })
            await drop(prefix + "::matrix-sdk-crypto")
            await drop(prefix + "::matrix-sdk-crypto-meta")
            const sdk = await import("/libs/matrix-sdk-crypto/index.mjs")
            await sdk.initAsync()
            const other = await sdk.OlmMachine.initialize(new sdk.UserId(first.matrixUserId), new sdk.DeviceId(first.deviceId), prefix, "not-this-device-key")
            other.close()
            const refused = await crypto.ensureDevice().then(() => null, (err) => err)
            const kept = (await indexedDB.databases()).map((d) => d.name).filter((name) => name && name.indexOf(prefix) === 0).length
            const problem = crypto.state.problem ? crypto.state.problem.reasonCode : null
            const again = await crypto.ensureDevice().then(() => null, (err) => err && err.reasonCode)
            const started = await crypto.startOver()
            const next = await crypto.ensureDevice()
            const keptAfter = (await indexedDB.databases()).map((d) => d.name).filter((name) => name && name.indexOf(prefix) === 0).length
            return {first: first.deviceId, refused: refused && refused.reasonCode, kept, problem, again, started, next: next.deviceId, keptAfter,
                problemAfter: crypto.state.problem}
        })
        const listed = page.evaluate(() => window.moqui.request("/apps/BasicComms/Settings/Devices/devices").then((r) => (r.json.deviceList || []).map((d) => d.deviceId)))
        page.close()
        return {result, listed}
    },
    then({result, listed}) {
        result.refused == "storeUnreadable"
        result.kept > 0
        result.problem == "storeUnreadable"
        result.again == "storeUnreadable"
        result.started == true
        result.next != result.first
        // the delete is asked; a database the failed open still holds goes when that connection closes
        result.keptAfter < result.kept
        result.problemAfter == null
        listed.indexOf(result.first) < 0
        listed.indexOf(result.next) >= 0
    }
})

feature("a new device of the same user reads older messages only after restoring the key backup with the recovery key", {
    when() {
        const backup = a.evaluate(() => window.moqui.crypto.enableBackup().then((out) => window.moqui.crypto.backupStatus().then((status) => ({out, status}))))
        const item = a.evaluate(([roomId]) => window.__e2ee.get("timeline", {chatRoomId: roomId, limit: 50})
            .then((p) => p.eventList.filter((e) => e.encrypted).pop()), [room.id])
        // a new browser of chat.crypto.a: a new store, so a new device
        const fresh = browser.newPage({user: "chat.crypto.a", password: PASSWORD, timeout: 30})
        fresh.allowProblems(/userPhoto\?userId=/)
        fresh.goto("/qapps/BasicComms/Home")
        const device = fresh.evaluate(() => window.moqui.crypto.ensureDevice())
        const before = fresh.evaluate(([roomId, item]) => window.moqui.crypto.decryptRoom(roomId, item), [room.id, item])
        const wrong = fresh.evaluate(() => window.moqui.crypto.restoreBackup("EsTc 1jgL yjxH uy2t 4ZJG 9FmB zmbV ZgCp 7Fku nYbp sk6y 3PeW").then(() => null, (err) => err.reasonCode))
        const restored = fresh.evaluate((key) => window.moqui.crypto.restoreBackup(key), backup.out.recoveryKey)
        const after = fresh.evaluate(([roomId, item]) => window.moqui.crypto.decryptRoom(roomId, item), [room.id, item])
        const firstDevice = a.evaluate(() => window.moqui.crypto.state.deviceId)
        // the newest encrypted message, as its sender reads it
        const expected = a.evaluate(([roomId, item]) => window.moqui.crypto.decryptRoom(roomId, item).then((out) => out.content.body), [room.id, item])
        // "New recovery key": a new backup version; the old one keeps its keys, and the old recovery key still restores them
        const second = a.evaluate(() => window.moqui.crypto.enableBackup())
        const later = browser.newPage({user: "chat.crypto.a", password: PASSWORD, timeout: 30})
        later.allowProblems(/userPhoto\?userId=/)
        later.goto("/qapps/BasicComms/Home")
        later.evaluate(() => window.moqui.crypto.ensureDevice().then(() => true))
        const older = later.evaluate((key) => window.moqui.crypto.restoreBackup(key), backup.out.recoveryKey)
        const olderRead = later.evaluate(([roomId, item]) => window.moqui.crypto.decryptRoom(roomId, item), [room.id, item])
        return {backup, device, before, wrong, restored, after, firstDevice, second, older, olderRead, expected}
    },
    then({backup, device, before, wrong, restored, after, firstDevice, second, older, olderRead, expected}) {
        second.version != backup.out.version
        older.version == backup.out.version
        older.current == false
        older.imported > 0
        olderRead.content.body == expected
        backup.out.recoveryKey.split(" ").length == 12
        backup.status.enabled == true
        backup.status.backedUp == backup.status.total
        device.deviceId != firstDevice
        !!before.error
        wrong == "wrongRecoveryKey" || wrong == "badRecoveryKey"
        restored.imported > 0
        after.content.body == expected
    }
})

// The SDK's key forwarding (plans/archive/Comms-Messaging2.md §1 Tests, T1; the gap of Comms-Messaging phase 12): chat.crypto.b has no key
// backup. A message chat.crypto.a sent before b's newest device existed reaches that device once b's first device verifies it by
// emoji: as the new device fails to read it, the SDK asks b's devices for the room key (m.room_key_request), and the first, now
// verified, forwards it (m.forwarded_room_key) over Olm. Nothing is restored from a backup: b has none. The new device does not
// try the message before the verification: the SDK does not ask again for a key it asked for once
feature("a new device of a user with no key backup reads an older message once their first device verifies it: the first device forwards the room key", {
    when() {
        const members = [room.a, room.b]
        // chat.crypto.a's own new devices of the backup feature are let through for the room first (Send anyway)
        const older = a.evaluate(([roomId, members]) => {
            const send = () => window.__e2ee.send(roomId, members, "<p>Before b's newest device</p>")
            return send().catch((err) => {
                if (!err || err.reasonCode !== "verifiedUserProblem") throw err
                return window.moqui.crypto.acceptProblems(roomId, err.problems).then(send)
            })
        }, [room.id, members])
        const item = a.evaluate(([roomId, seq]) => window.__e2ee.get("timeline", {chatRoomId: roomId, eventSeq: seq}).then((p) => p.eventList[0]),
            [room.id, older.eventSeq])
        const firstReads = b.evaluate(([roomId, item]) => window.moqui.crypto.decryptRoom(roomId, item).then((out) => (out.content ? out.content.body : null)),
            [room.id, item])
        // b's newest browser: a new store, so a new device, which notes each to-device event it decrypts
        const fresh = browser.newPage({user: "chat.crypto.b", password: PASSWORD, timeout: 30})
        fresh.allowProblems(/userPhoto\?userId=/)
        fresh.goto("/qapps/BasicComms/Home")
        const device = fresh.evaluate(() => {
            window.__received = []
            window.moqui.crypto.onToDevice((event) => window.__received.push(event.type))
            return window.moqui.crypto.ensureDevice()
        })
        const setupBefore = fresh.evaluate(() => window.moqui.crypto.setupStatus().then((status) => JSON.parse(JSON.stringify(status))))
        // b's first device asks to verify the new one, once it knows it (its own user's device list, by a sync)
        const flowId = b.waitFor(async (d) => {
            await window.moqui.crypto.sync()
            try { return await window.moqui.crypto.verifyDevice(d.userId, d.deviceId) } catch (err) { return null }
        }, {arg: device, timeout: 15})
        // a page opened late may not hear its pushes yet: each look syncs first
        const shown = (page, check) => page.waitFor(async ([id, test]) => {
            await window.moqui.crypto.sync().catch(() => null)
            const v = (window.moqui.crypto.state.verifications || []).find((item) => item.flowId === id)
            const checks = {requested: (x) => x.phase === "requested", ready: (x) => x.ready, emoji: (x) => x.emojis && x.emojis.length === 7, done: (x) => x.done}
            return v && checks[test](v) ? JSON.parse(JSON.stringify(v)) : null
        }, {arg: [flowId, check], timeout: 15})
        shown(fresh, "requested")
        fresh.evaluate((id) => window.moqui.crypto.verification(id, "accept").then(() => true), flowId)
        shown(b, "ready")
        b.evaluate((id) => window.moqui.crypto.verification(id, "sas").then(() => true), flowId)
        const firstEmoji = shown(b, "emoji").emojis.map((e) => e.symbol)
        const newEmoji = shown(fresh, "emoji").emojis.map((e) => e.symbol)
        for (const page of [b, fresh]) page.evaluate((id) => window.moqui.crypto.verification(id, "confirm").then(() => true), flowId)
        shown(b, "done")
        shown(fresh, "done")
        // the new device reads (its failed decrypt asks for the key) and the first answers on its sync, each page in turn, so a
        // push lost between them does not stall this
        let after = null
        for (let round = 0; round < 12 && !(after && after.content); round++) {
            if (round > 0) b.evaluate(() => window.moqui.crypto.sync().then(() => true))
            after = fresh.evaluate(([roomId, item]) => window.moqui.crypto.decryptRoom(roomId, item).then((out) => JSON.parse(JSON.stringify(out))),
                [room.id, item])
            if (!(after && after.content)) sleep(500)
        }
        const received = fresh.evaluate(() => window.__received.slice())
        const setupAfter = fresh.evaluate(() => window.moqui.crypto.setupStatus().then((status) => JSON.parse(JSON.stringify(status))))
        return {older, firstReads, device, setupBefore, firstEmoji, newEmoji, after, received, setupAfter}
    },
    then({older, firstReads, device, setupBefore, firstEmoji, newEmoji, after, received, setupAfter}) {
        older.eventSeq > 0
        firstReads == "Before b's newest device"
        device.userId == room.b
        // chat.crypto.b has no key backup: nothing to restore from
        setupBefore.backup == null && setupBefore.restored == false
        firstEmoji.length == 7
        firstEmoji.join(" ") == newEmoji.join(" ")
        after.content.body == "Before b's newest device"
        received.includes("m.forwarded_room_key")
        setupAfter.backup == null && setupAfter.restored == false && setupAfter.verified == true
    }
})
