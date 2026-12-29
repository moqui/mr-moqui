// The phone's SIM texts on the server (plans/archive/Comms-Messaging2.md §2, docs/interfaces/SIM.md): the phone APK's /qapps
// calls, a device key's alone with its install id. simBridge makes the user's bridge of the install (the same after a
// new key; refused with chat@sim-sync false, and turned off); simIn takes only the item fields of the design (an item
// with another field, a file address, a file over the limit or another item's refused alone, the rest taken; a post over
// its limits refused whole), makes a pair, a sender and a group room, keeps an old text at its own time (the room dated
// by it and read), stores the owner's echo as the owner's and drops a repeat, and keeps the phone's files itself; a text from
// the desktop waits for the phone (Waiting for your phone), is listed by simOutbox with its file (simFile), and ends by
// simSent as accepted, failed, uncertain or delivered; past chat@sim-send-wait-hours it fails phoneUnreachable, which a
// late send corrects. A SIM room's bridge (get#RoomBridges) says when its phone was last seen and whether it is signed
// out, for Chat's line, and no other text of the bridge. The adapter's push, its status and the phone's place in the push
// worker are cargo tests (moqui-channels sim, moqui-core chat_push).
// Run: ./moq test basic-comms --spec BasicCommsSim
const WEBROOT = "component://webroot/screen/webroot.xml"
const LOGIN_KEY = "moqui.security.UserLoginKey"
const BRIDGE = "moqui.chat.ChatBridge"
const DELIVERY = "moqui.chat.ChatBridgeDelivery"
const CHAT = "org.moqui.chat.ChatServices"
// john.doe's userId
const JOHN = "EX_JOHN_DOE"
const ANA = "+18015550142"
const HOUR = 3600000

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const OTHER = "BASIC_COMMS_SIM_OTHER"
const keyHashes = userId =>
    sys(() =>
        ec.entity
            .find(LOGIN_KEY)
            .condition("userId", userId)
            .list()
            .map(row => row.loginKey)
    )
// a key of john's (or another user's) as the REST login's createLoginKey with deviceName makes it: the key, and the hash
// that is stored
function deviceKey(deviceName, username, userId) {
    ec.user.logoutLocal()
    ec.user.internalLoginUser(username || "john.doe")
    const before = keyHashes(userId || JOHN)
    const key = ec.user.getLoginKey()
    const hash = keyHashes(userId || JOHN).find(found => !before.includes(found))
    sys(() => {
        const row = ec.entity.find(LOGIN_KEY).condition("loginKey", hash).one()
        row.deviceName = deviceName
        row.update()
    })
    return {key, hash}
}
const installId = () => String(ec.resource.digestText(String(Date.now()) + Math.random(), "sha256")).slice(0, 32)
// a /qapps call as the phone sends it, signed in by its device key (the header given too), or by john's internal login
// alone: the status and the JSON answer
function post(transition, parameters, key) {
    ec.user.logoutLocal()
    ec.user.internalLoginUser("john.doe")
    if (key && !ec.user.loginUserKey(key)) {
        ec.message.clearErrors()
        return {status: 401, json: null}
    }
    let test = ec.screen.makeTest().rootScreen(WEBROOT)
    if (key) test = test.header("login_key", key)
    const str = test.render("qapps/" + transition, parameters || {}, "post")
    ec.message.clearErrors()
    let json = null
    try {
        json = JSON.parse(String(str.output || ""))
    } catch (err) {
        json = null
    }
    return {status: str.status, json, output: str.output}
}
// a service as the phone's request calls it, signed in by the key (for an upload, which a screen test does not post)
function asPhone(key, name, parameters) {
    ec.user.logoutLocal()
    ec.user.internalLoginUser("john.doe")
    ec.user.loginUserKey(key)
    const out = sys(() => ec.service.sync().name(name).parameters(parameters).call()) || {}
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const items = list => JSON.stringify(list)
const text = (room, id, body, more) =>
    Object.assign(
        {
            type: "message",
            externalRoomId: room,
            externalEventId: id,
            externalUserId: room,
            text: body,
            originDate: Date.now(),
            subId: 1
        },
        more || {}
    )
const groupKey = keys => "g:" + String(ec.resource.digestText(keys.slice().sort().join(","), "sha256")).slice(0, 32)
const one = (entity, fields) => sys(() => ec.entity.find(entity).condition(fields).one())
const mappingOf = (bridge, room) =>
    sys(() =>
        ec.entity
            .find("moqui.chat.ChatRoomBridge")
            .condition({chatBridgeId: bridge, externalRoomId: room})
            .condition("thruDate", null)
            .one()
    )
const lastEvent = chatRoomId =>
    sys(
        () =>
            ec.entity
                .find("moqui.chat.ChatEvent")
                .condition("chatRoomId", chatRoomId)
                .condition("eventTypeEnumId", "CetMessage")
                .orderBy("-eventSeq")
                .limit(1)
                .list()[0]
    )
const deliveryOf = (chatRoomId, eventSeq) => sys(() => ec.entity.find(DELIVERY).condition({chatRoomId, eventSeq}).one())

// what later features share: the phone, its install and bridge, and Ana's room
let phone = null
let install = null
let bridgeId = null
let anaRoom = null
let secondInstall = null

feature(
    "simBridge: a device key's alone; the same install after a new key is the same bridge; chat@sim-sync false and sync off",
    {
        when() {
            phone = deviceKey("Sim spec phone")
            install = installId()
            const lines = JSON.stringify([{subId: 1, number: "+18015550100", carrier: "Spec Mobile", countryIso: "us"}])
            const browser = post("simBridge", {installId: install, phoneName: "Pixel", lines})
            const off = withConf("chat@sim-sync", "false", () => post("simBridge", {installId: install, lines}, phone.key))
            const first = post("simBridge", {installId: install, phoneName: "Pixel", lines}, phone.key)
            const renewed = deviceKey("Sim spec phone renewed")
            const again = post("simBridge", {installId: install, phoneName: "Pixel 9", lines}, renewed.key)
            const row = one(BRIDGE, {chatBridgeId: first.json.chatBridgeId})
            secondInstall = installId()
            const other = post("simBridge", {installId: secondInstall, phoneName: "Tablet", lines: "[]"}, renewed.key)
            const turnedOff = post("simBridge", {installId: install, sync: "false"}, renewed.key)
            const offRow = one(BRIDGE, {chatBridgeId: first.json.chatBridgeId})
            const refusedOff = post("simIn", {installId: install, items: items([text(ANA, "s:1:1", "Hi")])}, renewed.key)
            const back = post("simBridge", {installId: install, phoneName: "Pixel 9", lines}, phone.key)
            bridgeId = back.json.chatBridgeId
            return {browser, off, first, again, row, other, turnedOff, offRow, refusedOff, back, renewed}
        },
        then({browser, off, first, again, row, other, turnedOff, offRow, refusedOff, back, renewed}) {
            browser.status == 403
            off.json.reasonCode == "syncOff"
            first.status == 200
            first.json.created == true
            again.json.created == false
            again.json.chatBridgeId == first.json.chatBridgeId
            row.typeEnumId == "CbtSim"
            row.adapterName == "sim"
            row.ownerUserId == JOHN
            row.deviceInstallId == install
            row.deviceLoginKey == renewed.hash
            row.statusId == "CbsConnected"
            JSON.parse(row.configJson).lines[0].number == "+18015550100"
            other.json.chatBridgeId != first.json.chatBridgeId
            turnedOff.json.chatBridgeId == first.json.chatBridgeId
            offRow.statusId == "CbsDisabled"
            refusedOff.json.reasonCode == "bridgeDisabled"
            back.json.chatBridgeId == first.json.chatBridgeId
        }
    }
)

feature("an administrator's disable of a SIM bridge holds for its phone and for a new install of its user, not for a phone they have already", {
    when() {
        const renewed = deviceKey("Sim spec phone stopped")
        const set = fields => sys(() => ec.entity.find(BRIDGE).condition("chatBridgeId", bridgeId).updateAll(fields))
        const checkIn = installId => post("simBridge", {installId, phoneName: "Pixel 9", lines: "[]"}, renewed.key).json
        const fresh = installId()
        const own = post("simBridge", {installId: install, sync: "false"}, renewed.key).json
        const turnedOff = installId()
        const byOwner = checkIn(turnedOff)
        set({statusId: "CbsDisabled", lastError: "Disabled by an administrator"})
        const same = checkIn(install)
        const made = checkIn(fresh)
        const existing = checkIn(secondInstall)
        const count = sys(() => ec.entity.find(BRIDGE).condition("deviceInstallId", fresh).count())
        set({statusId: "CbsConnected", lastError: null})
        const after = checkIn(install)
        return {own, byOwner, same, made, existing, count, after}
    },
    then({own, byOwner, same, made, existing, count, after}) {
        own.chatBridgeId == bridgeId
        byOwner.created == true
        same.reasonCode == "syncOff"
        made.reasonCode == "syncOff" && count == 0
        existing.reasonCode == null && existing.chatBridgeId != null
        after.chatBridgeId == bridgeId
    }
})

feature(
    "simIn: only the phone of the install, only the design's fields, its rooms, an old text at its own time, the owner's echo, no repeat",
    {
        when() {
            const old = Date.now() - 3 * 24 * HOUR
            const group = ["+18015550143", "+18015550144"]
            const posted = [
                text(ANA, "s:10:" + old, "From last week", {originDate: old}),
                text(ANA, "s:11:" + (old + 1000), "My answer", {originDate: old + 1000, ownerEcho: true, externalUserId: ""}),
                text("x:amazon", "s:12:" + Date.now(), "Your parcel is on its way", {externalUserId: "x:amazon"}),
                text(groupKey(group), "m:13:" + Date.now(), "Dinner at 7?", {externalUserId: group[0], members: group}),
                text(ANA, "s:14:" + Date.now(), "And now")
            ]
            const browser = post("simIn", {installId: install, items: items(posted)})
            const otherInstall = post("simIn", {installId: installId(), items: items(posted)}, phone.key)
            // another user's device key with the owner's install
            sys(() => {
                if (!ec.entity.find("moqui.security.UserAccount").condition("userId", OTHER).count())
                    ec.entity
                        .makeValue("moqui.security.UserAccount")
                        .setAll({userId: OTHER, username: "basic.comms.sim.other", userFullName: "Sim Other"})
                        .create()
            })
            const stranger = deviceKey("Sim spec stranger", "basic.comms.sim.other", OTHER)
            const strangerPost = post("simIn", {installId: install, items: items(posted)}, stranger.key)
            const tooMany = post(
                "simIn",
                {installId: install, items: items(Array.from({length: 51}, (_, at) => text(ANA, "s:9" + at + ":1", "x")))},
                phone.key
            )
            // each item on its own: another field or a file address refused alone, an import's old texts and a date ahead
            // of the server's clock taken
            const imported = "+18015550150"
            const ahead = "+18015550151"
            const mixed = post(
                "simIn",
                {
                    installId: install,
                    items: items([
                        text(ANA, "s:15:1", "x", {color: "red"}),
                        text(ANA, "s:16:1", "x", {media: [{url: "https://example.com/a.jpg"}]}),
                        text(imported, "s:17:" + old, "Old one", {originDate: old}),
                        text(imported, "s:18:" + (old + 1000), "Old two", {originDate: old + 1000}),
                        text(ahead, "s:19:1", "From the future", {originDate: Date.now() + 3 * 24 * HOUR})
                    ])
                },
                phone.key
            )
            const taken = post("simIn", {installId: install, items: items(posted)}, phone.key)
            const twice = post("simIn", {installId: install, items: items(posted), importDone: "true"}, phone.key)
            anaRoom = mappingOf(bridgeId, ANA).chatRoomId
            const room = one("moqui.chat.ChatRoom", {chatRoomId: anaRoom})
            const owner = one("moqui.chat.ChatRoomMember", {chatRoomId: anaRoom, userId: JOHN})
            const events = sys(() =>
                ec.entity
                    .find("moqui.chat.ChatEvent")
                    .condition("chatRoomId", anaRoom)
                    .condition("eventTypeEnumId", "CetMessage")
                    .orderBy("eventSeq")
                    .list()
            )
            const groupMapping = mappingOf(bridgeId, groupKey(group))
            const named = mappingOf(bridgeId, "x:amazon")
            const bridge = one(BRIDGE, {chatBridgeId: bridgeId})
            const importedRoom = one("moqui.chat.ChatRoom", {chatRoomId: mappingOf(bridgeId, imported).chatRoomId})
            const importedOwner = one("moqui.chat.ChatRoomMember", {chatRoomId: importedRoom.chatRoomId, userId: JOHN})
            const aheadEvent = lastEvent(mappingOf(bridgeId, ahead).chatRoomId)
            // the room list: the import's room below Ana's, which has a text of now, and nothing unread in it
            ec.user.logoutLocal()
            ec.user.internalLoginUser("john.doe")
            const roomList = sys(() =>
                ec.service
                    .sync()
                    .name(CHAT + ".find#Rooms")
                    .parameters({})
                    .call()
            ).roomList
            const at = id => roomList.findIndex(row => row.chatRoomId == id)
            const listed = roomList.find(row => row.chatRoomId == importedRoom.chatRoomId)
            return {
                browser,
                otherInstall,
                strangerPost,
                tooMany,
                mixed,
                taken,
                twice,
                room,
                owner,
                events,
                old,
                groupMapping,
                named,
                bridge,
                importedRoom,
                importedOwner,
                aheadEvent,
                anaAt: at(anaRoom),
                importedAt: at(importedRoom.chatRoomId),
                listed
            }
        },
        then({
            browser,
            otherInstall,
            strangerPost,
            tooMany,
            mixed,
            taken,
            twice,
            room,
            owner,
            events,
            old,
            groupMapping,
            named,
            bridge,
            importedRoom,
            importedOwner,
            aheadEvent,
            anaAt,
            importedAt,
            listed
        }) {
            browser.status == 403
            otherInstall.status == 403
            otherInstall.json.reasonCode == "notThisPhone"
            strangerPost.status == 403
            strangerPost.json.reasonCode == "notThisPhone"
            tooMany.status == 400
            tooMany.json.reasonCode == "tooMany"
            mixed.status == 200
            mixed.json.outcomeList.filter(outcome => outcome.outcome == "rejected" && outcome.reasonCode == "unknownField")
                .length == 2
            mixed.json.outcomeList.filter(outcome => outcome.outcome == "accepted").length == 3
            Number(importedRoom.lastEventDate) == old + 1000
            Number(importedOwner.lastReadEventSeq) == Number(importedRoom.lastEventSeq)
            Number(aheadEvent.sentDate) <= Date.now()
            anaAt >= 0
            importedAt > anaAt
            listed.unreadCount == 0
            taken.status == 200
            taken.json.outcomeList.filter(outcome => outcome.outcome == "accepted").length == 5
            twice.json.outcomeList.every(outcome => outcome.outcome == "duplicate")
            room.roomTypeEnumId == "CrtExternal"
            owner.roleEnumId == "CmrOwner"
            events.length == 3
            // the import's text at its own time; the owner's echo as the owner's
            Number(events[0].sentDate) == old
            events[0].senderUserId == null
            events[1].senderUserId == JOHN
            JSON.parse(groupMapping.metadataJson).members.length == 2
            named.externalRoomName == "amazon"
            JSON.parse(bridge.configJson).importDone == true
        }
    }
)

feature("simIn: a picture from the phone is kept by the server and becomes the message's file", {
    when() {
        const picture = uploadedFile("IMG_1.jpg", "ÿØÿà spec picture", "image/jpeg", true)
        const out = asPhone(phone.key, "org.moqui.chat.SimServices.receive#SimItems", {
            installId: install,
            itemList: [text(ANA, "m:20:" + Date.now(), "", {files: [0]})],
            fileList: [picture]
        })
        const event = lastEvent(anaRoom)
        const now = Date.now()
        const shared = asPhone(phone.key, "org.moqui.chat.SimServices.receive#SimItems", {
            installId: install,
            itemList: [
                text(ANA, "m:21:" + now, "Second", {files: [0]}),
                text(ANA, "m:22:" + now, "Eleven", {files: [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]}),
                text(ANA, "m:23:" + now, "First", {files: [0]})
            ].reverse(),
            fileList: [
                uploadedFile("IMG_2.jpg", "ÿØÿà two", "image/jpeg", true),
                uploadedFile("IMG_3.jpg", "ÿØÿà three", "image/jpeg", true)
            ]
        })
        const large = withConf("chat@attachment-max-bytes", "4", () =>
            asPhone(phone.key, "org.moqui.chat.SimServices.receive#SimItems", {
                installId: install,
                itemList: [text(ANA, "m:24:" + now, "", {files: [0]})],
                fileList: [uploadedFile("IMG_4.jpg", "ÿØÿà too large", "image/jpeg", true)]
            })
        )
        return {out, attachments: JSON.parse(event.contentJson).attachments, shared, large}
    },
    then({out, attachments, shared, large}) {
        out.errors == ""
        out.outcomeList[0].outcome == "accepted"
        attachments.length == 1
        attachments[0].contentType == "image/jpeg"
        // a file is one item's, an item has at most 10, and none is over chat@attachment-max-bytes: each refused alone
        shared.outcomeList.map(outcome => outcome.outcome + ":" + (outcome.reasonCode || "")).join(" ") ==
            "rejected:badFiles rejected:fileReused accepted:"
        large.outcomeList[0].reasonCode == "fileTooLarge"
    }
})

feature("a text from the desktop waits for the phone, is in its outbox with its file, and ends by simSent", {
    when() {
        ec.user.logoutLocal()
        ec.user.internalLoginUser("john.doe")
        const upload = sys(() =>
            ec.service
                .sync()
                .name(CHAT + ".upload#Attachment")
                .parameters({chatRoomId: anaRoom, file: uploadedFile("map.png", "\u0089PNG spec map", "image/png", true)})
                .call()
        )
        const sent = sys(() =>
            ec.service
                .sync()
                .name(CHAT + ".send#Message")
                .parameters({chatRoomId: anaRoom, body: "<p>On my way</p>", chatAttachmentIdList: [upload.chatAttachmentId]})
                .call()
        )
        const failing = sys(() =>
            ec.service
                .sync()
                .name(CHAT + ".send#Message")
                .parameters({chatRoomId: anaRoom, body: "<p>Second</p>"})
                .call()
        )
        const unsure = sys(() =>
            ec.service
                .sync()
                .name(CHAT + ".send#Message")
                .parameters({chatRoomId: anaRoom, body: "<p>Third</p>"})
                .call()
        )
        ec.message.clearErrors()
        sys(() => ec.service.sync().name("org.moqui.chat.ChatBridgeServices.run#BridgeDeliveries").call())
        const waiting = deliveryOf(anaRoom, sent.eventSeq)
        const outbox = post("simOutbox", {installId: install}, phone.key)
        const listed = outbox.json.deliveryList.find(row => row.chatBridgeDeliveryId == waiting.chatBridgeDeliveryId)
        const file = post(
            "simFile",
            {installId: install, chatBridgeDeliveryId: waiting.chatBridgeDeliveryId, index: 0},
            phone.key
        )
        const noFile = post(
            "simFile",
            {installId: install, chatBridgeDeliveryId: waiting.chatBridgeDeliveryId, index: 3},
            phone.key
        )
        // another bridge's delivery (john's other phone install) is no file of its
        const otherBridge = post(
            "simFile",
            {installId: secondInstall, chatBridgeDeliveryId: waiting.chatBridgeDeliveryId, index: 0},
            phone.key
        )
        // a room mapped by hand to a person's own bridge would send from their SIM: refused
        const mapped = sys(() =>
            ec.service
                .sync()
                .name("org.moqui.chat.ChatBridgeServices.store#RoomBridge")
                .parameters({chatRoomId: anaRoom, chatBridgeId: bridgeId, externalRoomId: "+18015550199"})
                .call()
        )
        ec.message.clearErrors()
        const accepted = post(
            "simSent",
            {
                installId: install,
                chatBridgeDeliveryId: waiting.chatBridgeDeliveryId,
                status: "sent",
                externalEventId: "m:30:" + Date.now()
            },
            phone.key
        )
        const acceptedRow = deliveryOf(anaRoom, sent.eventSeq)
        const notPending = post(
            "simFile",
            {installId: install, chatBridgeDeliveryId: waiting.chatBridgeDeliveryId, index: 0},
            phone.key
        )
        // the phone's own row of the send never comes back as its text
        const echo = post(
            "simIn",
            {
                installId: install,
                items: items([text(ANA, acceptedRow.remoteEventId, "On my way", {ownerEcho: true, externalUserId: ""})])
            },
            phone.key
        )
        const delivered = post(
            "simSent",
            {installId: install, chatBridgeDeliveryId: waiting.chatBridgeDeliveryId, status: "delivered"},
            phone.key
        )
        const failedId = deliveryOf(anaRoom, failing.eventSeq).chatBridgeDeliveryId
        const failed = post(
            "simSent",
            {installId: install, chatBridgeDeliveryId: failedId, status: "failed", errorCode: "4"},
            phone.key
        )
        const unsureId = deliveryOf(anaRoom, unsure.eventSeq).chatBridgeDeliveryId
        const uncertain = post("simSent", {installId: install, chatBridgeDeliveryId: unsureId, status: "uncertain"}, phone.key)
        return {
            waiting,
            listed,
            file,
            noFile,
            otherBridge,
            mapped,
            notPending,
            accepted,
            acceptedRow,
            echo,
            delivered,
            failed,
            uncertain,
            deliveredRow: deliveryOf(anaRoom, sent.eventSeq),
            failedRow: deliveryOf(anaRoom, failing.eventSeq),
            unsureRow: deliveryOf(anaRoom, unsure.eventSeq)
        }
    },
    then({
        waiting,
        listed,
        file,
        noFile,
        otherBridge,
        mapped,
        notPending,
        accepted,
        acceptedRow,
        echo,
        delivered,
        failed,
        uncertain,
        deliveredRow,
        failedRow,
        unsureRow
    }) {
        otherBridge.status == 404
        notPending.status == 404
        mapped.reasonCode == "personalBridge"
        waiting.statusId == "CdsPending"
        waiting.lastError == "Waiting for your phone"
        Number(waiting.attemptCount) == 0
        listed.numbers[0] == ANA
        listed.subId == 1
        listed.text == "On my way"
        listed.files[0].contentType == "image/png"
        file.status == 200
        String(file.output).includes("spec map")
        noFile.status == 404
        accepted.json.outcome == "accepted"
        acceptedRow.statusId == "CdsAccepted"
        echo.json.outcomeList[0].outcome == "echo"
        delivered.json.outcome == "delivered"
        deliveredRow.receiptStatus == "delivered"
        failed.json.outcome == "failed"
        failedRow.statusId == "CdsFailed"
        failedRow.reasonCode == "simFailed"
        uncertain.json.outcome == "uncertain"
        unsureRow.statusId == "CdsUncertain"
    }
})

feature(
    "past chat@sim-send-wait-hours a text fails phoneUnreachable, and the phone's late send corrects it; a signed-out key posts nothing",
    {
        when() {
            ec.user.logoutLocal()
            ec.user.internalLoginUser("john.doe")
            const sent = sys(() =>
                ec.service
                    .sync()
                    .name(CHAT + ".send#Message")
                    .parameters({chatRoomId: anaRoom, body: "<p>Late</p>"})
                    .call()
            )
            const id = deliveryOf(anaRoom, sent.eventSeq).chatBridgeDeliveryId
            // The phone worker uses wall time. Reinsert the test delivery as a historical row.
            sys(() => {
                const delivery = ec.entity.find(DELIVERY).condition("chatBridgeDeliveryId", id).one()
                delivery.delete()
                delivery.set("createdDate", new Date(Date.now() - 73 * HOUR))
                delivery.set("nextAttemptDate", null)
                delivery.create()
            })
            sys(() => ec.service.sync().name("org.moqui.chat.ChatBridgeServices.run#BridgeDeliveries").call())
            const unreachable = deliveryOf(anaRoom, sent.eventSeq)
            const late = post(
                "simSent",
                {installId: install, chatBridgeDeliveryId: id, status: "sent", externalEventId: "s:40:" + Date.now()},
                phone.key
            )
            const corrected = deliveryOf(anaRoom, sent.eventSeq)
            sys(() => {
                const row = ec.entity.find(LOGIN_KEY).condition("loginKey", phone.hash).one()
                row.thruDate = new Date(Date.now() - 60000)
                row.update()
            })
            const signedOut = post("simOutbox", {installId: install}, phone.key)
            return {unreachable, late, corrected, signedOut}
        },
        then({unreachable, late, corrected, signedOut}) {
            unreachable.statusId == "CdsFailed"
            unreachable.reasonCode == "phoneUnreachable"
            late.json.outcome == "accepted"
            corrected.statusId == "CdsAccepted"
            signedOut.status == 401
        }
    }
)

feature(
    "a SIM room's bridge says when its phone was last seen, whether it is signed out and whether it has a push service, for the room's line; no other text of the bridge",
    {
        when() {
            const seen = new Date(Date.now() - 5 * 60000)
            const bridgesOf = () =>
                sys(() =>
                    ec.service
                        .sync()
                        .name(CHAT + ".get#RoomBridges")
                        .parameter("chatRoomIdList", [anaRoom])
                        .call()
                ).bridgeMap[anaRoom].find(bridge => bridge.chatBridgeId == bridgeId)
            const state = fields => sys(() => ec.entity.find(BRIDGE).condition("chatBridgeId", bridgeId).updateAll(fields))
            // a check-in that says nothing of a push service keeps one; a phone with none says so (pushService false)
            const pushed = bridgesOf()
            const signedIn = deviceKey("Sim spec phone without push")
            const noPush = post(
                "simBridge",
                {installId: install, phoneName: "Pixel 9", lines: "[]", pushService: "false"},
                signedIn.key
            )
            const unpushed = bridgesOf()
            state({statusId: "CbsNotConnected", lastError: "Waiting for your phone", lastStatusDate: seen})
            const waiting = bridgesOf()
            state({lastError: "Your phone is signed out of this account"})
            const out = bridgesOf()
            state({statusId: "CbsConnected", lastError: null})
            return {seen: seen.getTime(), waiting, out, pushed, noPush, unpushed}
        },
        then({seen, waiting, out, pushed, noPush, unpushed}) {
            pushed.phone.pushService == true
            noPush.json.chatBridgeId == bridgeId
            unpushed.connected == true && unpushed.phone.pushService == false
            waiting.network == "sim" && waiting.connected == false
            waiting.phone.lastSeenDate == seen
            waiting.phone.signedOut == false
            out.phone.signedOut == true
            waiting.lastError == null
        }
    }
)
