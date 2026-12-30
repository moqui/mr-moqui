// Encrypted chat rooms on the server (plans/archive/Comms-Framework.md §4.5, C7; docs/interfaces/Chat-Keys.md "Encrypted rooms"):
// a room made encrypted takes only Megolm ciphertext and keeps no plaintext (no bodyText, snippet, search document, link
// preview or notification summary), with the relation targets and the mentioned users in the clear; and it refuses what
// needs the plaintext, each refusal with the very same valid parameters that pass in a plain room: a plaintext send, edit
// or reaction key, a forward in or out, records, polls, agents, search, a bridge, a public or record room, Create from and
// File on record, and the terminal's send. No crypto runs here: the ciphertext is an opaque string, as the server treats
// it (the browsers' encryption is the client spec EncryptedChat).
// Run: ./moq test basic-comms --spec BasicCommsEncrypted
const root = "component://basic-comms/screen/BasicComms.xml"
const CHAT = "org.moqui.chat.ChatServices."
const A = "CHAT_E2EE_SPEC_A"
const B = "CHAT_E2EE_SPEC_B"
const C = "CHAT_E2EE_SPEC_C"
const SECRET = "Plaintext that never reaches the server"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
// a service as the screens call it, as a user (the service's own checks decide)
function as(userId, name, parameters) {
    if (userId) ec.user.internalLoginUser(userId.includes(".") ? userId : username(userId))
    let out = {}
    let thrown = ""
    try {
        out = sys(() => ec.service.sync().name(name.includes(".") ? name : CHAT + name).parameters(parameters || {}).call()) || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
function makeUser(userId) {
    sys(() => {
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() === 0) {
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields({userId, username: username(userId), userFullName: "E2EE " + userId.slice(-1), disabled: "N"}, true, null, null)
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
function json(path, parameters, method) {
    const str = ec.screen.makeTest().rootScreen(root).render("Chat/" + path, parameters || {}, method || null)
    ec.message.clearErrors()
    try { return JSON.parse(String(str.output || "")) } catch (err) { return null }
}
function tui(path, parameters) {
    const str = ec.screen.makeTest().rootScreen(root).renderMode("tui").render(path, Object.assign({lastStandalone: "-2"}, parameters || {}), null)
    ec.message.clearErrors()
    return String(str.output || "")
}
/** A Megolm ciphertext as a browser's OlmMachine makes one (opaque here). */
const sealed = (tag) => ({algorithm: "m.megolm.v1.aes-sha2", ciphertext: "AwgAEn" + tag, session_id: "session-" + tag,
    sender_key: "curve-" + tag, device_id: "DEVICEAAAA"})
const row = (roomId, seq) => sys(() => ec.entity.find("moqui.chat.ChatEvent").condition({chatRoomId: roomId, eventSeq: seq}).one())
const roomRow = (roomId) => sys(() => ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", roomId).one())

let plain = null
let secret = null

spec({
    setupSpec() {
        for (const u of [A, B, C]) makeUser(u)
        plain = as(A, "create#Room", {roomTypeEnumId: "private", roomName: "E2EE spec plain", memberUserIdList: [B]}).chatRoomId
        secret = as(A, "create#Room", {roomTypeEnumId: "private", roomName: "E2EE spec encrypted", memberUserIdList: [B], encrypted: true}).chatRoomId
    }
})

feature("an encrypted room is direct or private, set at creation and members only; its own direct room beside the plain one", {
    when() {
        const room = as(A, "get#Room", {chatRoomId: secret}).room
        const plainRoom = as(A, "get#Room", {chatRoomId: plain}).room
        const publicRoom = as(A, "create#Room", {roomTypeEnumId: "public", roomName: "E2EE spec public", encrypted: true})
        const publicPlain = as(A, "create#Room", {roomTypeEnumId: "public", roomName: "E2EE spec public", encrypted: false})
        const recordRoom = as(A, "create#Room", {roomTypeEnumId: "record", recordEntityName: "moqui.security.UserAccount", recordId: A, encrypted: true})
        const directPlain = as(A, "create#Room", {roomTypeEnumId: "direct", memberUserIdList: [B]})
        const directSealed = as(A, "create#Room", {roomTypeEnumId: "direct", memberUserIdList: [B], encrypted: true})
        const directAgain = as(A, "create#Room", {roomTypeEnumId: "direct", memberUserIdList: [B], encrypted: true})
        const toPublic = as(A, "update#Room", {chatRoomId: secret, visibilityEnumId: "CrvUsers"})
        const plainToPublic = as(A, "update#Room", {chatRoomId: plain, visibilityEnumId: "CrvUsers"})
        as(A, "update#Room", {chatRoomId: plain, visibilityEnumId: "CrvMembers"})
        if (publicPlain.chatRoomId) as(A, "update#Room", {chatRoomId: publicPlain.chatRoomId, archived: true})
        return {room, plainRoom, publicRoom, publicPlain, recordRoom, directPlain, directSealed, directAgain, toPublic, plainToPublic}
    },
    then({room, plainRoom, publicRoom, publicPlain, recordRoom, directPlain, directSealed, directAgain, toPublic, plainToPublic}) {
        room.encrypted == true
        plainRoom.encrypted == false
        publicRoom.reasonCode == "encryptedRoom"
        publicPlain.errors == ""
        recordRoom.reasonCode == "encryptedRoom"
        directSealed.errors == ""
        directSealed.chatRoomId != directPlain.chatRoomId
        directAgain.chatRoomId == directSealed.chatRoomId
        toPublic.errors == "An encrypted room is for its members only"
        plainToPublic.errors == ""
    }
})

feature("an encrypted message is kept as ciphertext only, with its mentions in the clear: no bodyText, snippet, search or summary", {
    when() {
        const capture = ec.factory.getTool("NotificationCapture")
        capture.enable()
        try {
            capture.clear()
            const sent = as(A, "send#Message", {chatRoomId: secret, encrypted: sealed("m1"), mentionUserIdList: [B, "NOBODY_HERE"]})
            const stored = row(secret, sent.eventSeq)
            const room = roomRow(secret)
            const list = as(B, "find#Rooms", {}).roomList.find((item) => item.chatRoomId === secret)
            const page = as(B, "get#Timeline", {chatRoomId: secret, eventSeq: sent.eventSeq}).eventList[0]
            const searched = as(B, "search#ChatEvents", {searchText: "AwgAEnm1"})
            const searchedRoom = as(B, "search#ChatEvents", {searchText: "AwgAEnm1", chatRoomId: secret})
            const mentions = sys(() => ec.entity.find("moqui.chat.ChatEventMention").condition({chatRoomId: secret, eventSeq: sent.eventSeq}).list())
                    .map((m) => m.userId)
            ec.factory.waitWorkerPoolEmpty(50)
            const notices = capture.getMessages("ChatMention").map((m) => typeof m.message === "string" ? m.message : JSON.stringify(m.message))
            return {sent, stored, room, list, page, searched, searchedRoom, mentions, notices}
        } finally {
            capture.disable()
            capture.clear()
        }
    },
    then({sent, stored, room, list, page, searched, searchedRoom, mentions, notices}) {
        sent.errors == ""
        stored.encrypted == "Y"
        stored.bodyText == null
        JSON.parse(stored.contentJson).body == null
        JSON.parse(stored.contentJson).encrypted.session_id == "session-m1"
        room.lastMessageSnippet == null
        Number(room.lastMessageSeq) == sent.eventSeq
        list.encrypted == true
        list.lastMessage.encrypted == true
        list.lastMessage.redacted == false
        list.mentionCount == 1
        page.body == null
        page.bodyText == null
        page.encrypted.ciphertext == "AwgAEnm1"
        page.encryptedEventSeq == sent.eventSeq
        mentions.join(",") == B
        searched.eventList.length == 0
        searchedRoom.reasonCode == "encryptedRoom"
        notices.length === 1
        notices.every((text) => text.indexOf("summary") < 0 && text.indexOf("AwgAEn") < 0)
    }
})

feature("a plaintext body, a forward in or out and records are refused in an encrypted room, as they pass in a plain one", {
    when() {
        const body = "<p>" + SECRET + "</p>"
        const plainSend = as(A, "send#Message", {chatRoomId: plain, body})
        const sealedSend = as(A, "send#Message", {chatRoomId: secret, body})
        const cipherInPlain = as(A, "send#Message", {chatRoomId: plain, encrypted: sealed("x")})
        const noCipher = as(A, "send#Message", {chatRoomId: secret, encrypted: {algorithm: "m.olm.v1.curve25519-aes-sha2", ciphertext: "x"}})
        const forwardIn = as(A, "send#Message", {chatRoomId: secret, encrypted: sealed("f"), forwardOfChatRoomId: plain, forwardOfEventSeq: plainSend.eventSeq})
        const forwardPlain = as(A, "send#Message", {chatRoomId: plain, forwardOfChatRoomId: plain, forwardOfEventSeq: plainSend.eventSeq})
        const lastSealed = Number(roomRow(secret).lastMessageSeq)
        const forwardOut = as(A, "send#Message", {chatRoomId: plain, forwardOfChatRoomId: secret, forwardOfEventSeq: lastSealed})
        const recordsPlain = as(A, "send#Message", {chatRoomId: plain, body, recordList: [{entity: "moqui.security.UserAccount", id: A}]})
        const records = as(A, "send#Message", {chatRoomId: secret, encrypted: sealed("r"), recordList: [{entity: "moqui.security.UserAccount", id: A}]})
        const leaked = sys(() => ec.entity.find("moqui.chat.ChatEvent").condition("chatRoomId", secret).list())
                .some((event) => String(event.contentJson || "").indexOf(SECRET) >= 0 || String(event.bodyText || "").indexOf(SECRET) >= 0)
        return {plainSend, sealedSend, cipherInPlain, noCipher, forwardIn, forwardPlain, forwardOut, recordsPlain, records, leaked}
    },
    then({plainSend, sealedSend, cipherInPlain, noCipher, forwardIn, forwardPlain, forwardOut, recordsPlain, records, leaked}) {
        plainSend.errors == ""
        sealedSend.reasonCode == "encryptedRoom"
        cipherInPlain.reasonCode == "notEncrypted"
        noCipher.reasonCode == "encryptedRoom"
        forwardIn.reasonCode == "encryptedRoom"
        forwardPlain.errors == ""
        forwardOut.reasonCode == "encryptedRoom"
        recordsPlain.errors == ""
        records.reasonCode == "encryptedRoom"
        leaked == false
    }
})

feature("an edit and a reaction are ciphertext too: the timeline gives the edit's ciphertext and the reactions to decrypt", {
    when() {
        const sent = as(A, "send#Message", {chatRoomId: secret, encrypted: sealed("e0")})
        const plainEdit = as(A, "edit#Message", {chatRoomId: secret, eventSeq: sent.eventSeq, body: "<p>" + SECRET + "</p>"})
        const edit = as(A, "edit#Message", {chatRoomId: secret, eventSeq: sent.eventSeq, encrypted: sealed("e1"), mentionUserIdList: [B]})
        const plainSent = as(A, "send#Message", {chatRoomId: plain, body: "<p>edit me</p>"})
        const cipherEditPlain = as(A, "edit#Message", {chatRoomId: plain, eventSeq: plainSent.eventSeq, encrypted: sealed("e1")})
        const plainKey = as(B, "react#Message", {chatRoomId: secret, eventSeq: sent.eventSeq, key: "👍"})
        const plainKeyPlain = as(B, "react#Message", {chatRoomId: plain, eventSeq: plainSent.eventSeq, key: "👍"})
        const reaction = as(B, "react#Message", {chatRoomId: secret, eventSeq: sent.eventSeq, encrypted: sealed("k1")})
        const second = as(B, "react#Message", {chatRoomId: secret, eventSeq: sent.eventSeq, encrypted: sealed("k2")})
        const othersBack = as(A, "react#Message", {chatRoomId: secret, eventSeq: sent.eventSeq, reactionEventSeq: second.reactionEventSeq})
        const takeBack = as(B, "react#Message", {chatRoomId: secret, eventSeq: sent.eventSeq, reactionEventSeq: second.reactionEventSeq})
        const page = as(A, "get#Timeline", {chatRoomId: secret, eventSeq: sent.eventSeq}).eventList[0]
        const original = row(secret, sent.eventSeq)
        return {plainEdit, edit, cipherEditPlain, plainKey, plainKeyPlain, reaction, othersBack, takeBack, page, original}
    },
    then({plainEdit, edit, cipherEditPlain, plainKey, plainKeyPlain, reaction, othersBack, takeBack, page, original}) {
        plainEdit.reasonCode == "encryptedRoom"
        edit.errors == ""
        cipherEditPlain.reasonCode == "notEncrypted"
        plainKey.reasonCode == "encryptedRoom"
        plainKeyPlain.errors == ""
        reaction.added == true
        othersBack.errors.indexOf("not found") >= 0
        takeBack.errors == ""
        original.bodyText == null
        page.edited == true
        page.encrypted.ciphertext == "AwgAEne1"
        page.encryptedEventSeq == edit.editEventSeq
        page.reactions.length == 0
        page.encryptedReactions.length == 1
        page.encryptedReactions[0].eventSeq == reaction.reactionEventSeq
        page.encryptedReactions[0].senderUserId == B
    }
})

feature("polls, agents, link previews and bridges are refused in an encrypted room, as they pass in a plain one", {
    when() {
        const poll = {question: "Lunch?", optionList: ["Soup", "Salad"]}
        const pollPlain = as(A, "create#Poll", Object.assign({chatRoomId: plain}, poll))
        const pollSealed = as(A, "create#Poll", Object.assign({chatRoomId: secret}, poll))
        const agentSealed = as(A, "add#Member", {chatRoomId: secret, userIdList: [B], roleEnumId: "CmrAgent"})
        const agentRole = as(A, "set#MemberRole", {chatRoomId: secret, userId: B, roleEnumId: "CmrAgent"})
        const files = as(B, "find#RoomFiles", {chatRoomId: secret})
        // a bridge: an administrator maps a plain room, and is refused the encrypted one
        ec.user.internalLoginUser("john.doe")
        const bridge = as(null, "org.moqui.chat.ChatBridgeServices.store#Bridge", {name: "E2EE spec line", typeEnumId: "CbtSms",
            adapterName: "sms-spec-missing", inboundToken: "e2ee-spec-token"}).chatBridgeId
        const johnPlain = as(null, "create#Room", {roomTypeEnumId: "private", roomName: "E2EE spec bridged"}).chatRoomId
        const johnSealed = as(null, "create#Room", {roomTypeEnumId: "private", roomName: "E2EE spec bridged", encrypted: true}).chatRoomId
        const mapPlain = as(null, "org.moqui.chat.ChatBridgeServices.store#RoomBridge", {chatRoomId: johnPlain, chatBridgeId: bridge, externalRoomId: "+15550199"})
        const mapSealed = as(null, "org.moqui.chat.ChatBridgeServices.store#RoomBridge", {chatRoomId: johnSealed, chatBridgeId: bridge, externalRoomId: "+15550198"})
        return {pollPlain, pollSealed, agentSealed, agentRole, files, mapPlain, mapSealed}
    },
    then({pollPlain, pollSealed, agentSealed, agentRole, files, mapPlain, mapSealed}) {
        pollPlain.errors == ""
        pollSealed.reasonCode == "encryptedRoom"
        agentSealed.errors == "An agent cannot read an encrypted room"
        agentRole.errors == "An agent cannot read an encrypted room"
        files.errors == ""
        mapPlain.errors == ""
        mapSealed.reasonCode == "encryptedRoom"
    }
})

feature("Create from, File on record and the terminal's send refuse an encrypted room's message; the terminal shows Encrypted message", {
    when() {
        ec.user.internalLoginUser(username(A))
        const last = Number(roomRow(secret).lastMessageSeq)
        const made = json("createFrom", {chatRoomId: secret, eventSeq: last, kind: "task"}, "post")
        const filed = json("fileOnRecord", {chatRoomId: secret, eventSeq: last, recordEntityName: "moqui.security.UserAccount", recordId: A}, "post")
        const before = Number(roomRow(secret).lastEventSeq)
        ec.screen.makeTest().rootScreen(root).renderMode("tui").render("ChatTui/send", {chatRoomId: secret, bodyText: SECRET}, "post")
        ec.message.clearErrors()
        const after = Number(roomRow(secret).lastEventSeq)
        const page = tui("ChatTui", {chatRoomId: secret})
        const list = tui("ChatTui", {})
        return {made, filed, before, after, page, list}
    },
    then({made, filed, before, after, page, list}) {
        made.reasonCode == "encryptedRoom"
        filed.reasonCode == "encryptedRoom"
        after == before
        page.indexOf("Encrypted message") >= 0
        page.indexOf("open it in a browser") >= 0
        page.indexOf("End-to-end encrypted") >= 0
        page.indexOf(SECRET) < 0
        list.indexOf("Encrypted message") >= 0
    }
})

// One who is not in the room learns nothing of it: the same calls a member is refused with encryptedRoom answer the outsider
// as for any room it cannot see (not found), never that the room is encrypted.
feature("an outsider sending the same reaction, Create from or File on record to an encrypted room hears only that it is not found", {
    when() {
        const sent = as(A, "send#Message", {chatRoomId: secret, encrypted: sealed("o1")})
        const memberKey = as(B, "react#Message", {chatRoomId: secret, eventSeq: sent.eventSeq, key: "👍"})
        const outsiderKey = as(C, "react#Message", {chatRoomId: secret, eventSeq: sent.eventSeq, key: "👍"})
        const outsiderSealed = as(C, "react#Message", {chatRoomId: secret, eventSeq: sent.eventSeq, encrypted: sealed("o2")})
        ec.user.internalLoginUser(username(C))
        const made = json("createFrom", {chatRoomId: secret, eventSeq: sent.eventSeq, kind: "task"}, "post")
        const filed = json("fileOnRecord", {chatRoomId: secret, eventSeq: sent.eventSeq, recordEntityName: "moqui.security.UserAccount", recordId: C}, "post")
        const before = Number(roomRow(secret).lastEventSeq)
        ec.screen.makeTest().rootScreen(root).renderMode("tui").render("ChatTui/send", {chatRoomId: secret, bodyText: SECRET}, "post")
        const tuiErrors = ec.message.hasError() ? ec.message.errorsString : ""
        ec.message.clearErrors()
        return {memberKey, outsiderKey, outsiderSealed, made, filed, tuiErrors, before, after: Number(roomRow(secret).lastEventSeq)}
    },
    then({memberKey, outsiderKey, outsiderSealed, made, filed, tuiErrors, before, after}) {
        memberKey.reasonCode == "encryptedRoom"
        outsiderKey.reasonCode == null
        outsiderKey.errors.indexOf("not found") >= 0
        outsiderSealed.reasonCode == null
        outsiderSealed.errors.indexOf("not found") >= 0
        made == null || made.reasonCode != "encryptedRoom"
        filed == null || filed.reasonCode != "encryptedRoom"
        tuiErrors.indexOf("encrypted") < 0
        after == before
    }
})

// E2EE by default (plans/archive/Comms-Messaging.md §6.5): Chat's create#ChatRoom with no encrypted makes a direct room (one person
// or several) and a private room encrypted when the user and every member have a crypto device in use, plain otherwise; a
// direct room answers the encrypted room of these people first, then the plain one there is (which keeps opening though
// everyone now has a device), and encrypted true (Start an encrypted chat) makes the encrypted one beside it. A public room is
// never encrypted, and create#Room's own default stays plain. Chat's encryptionDefault answers one bit, false for a person an
// external user's reach leaves out.
const D = "CHAT_E2EE_SPEC_D"
const E = "CHAT_E2EE_SPEC_E"
const X = "CHAT_E2EE_SPEC_X"
const EXTERNAL_GROUP = "CHAT_E2EE_SPEC_EXTERNAL"
const SCREEN = "org.moqui.comms.ChatScreenServices.create#ChatRoom"
const KEYS = "org.moqui.chat.ChatKeyServices."
/** A device of userId with its identity keys uploaded, as a browser makes it (opaque keys here); its deviceId. */
function cryptoDevice(userId) {
    const made = as(userId, KEYS + "create#ChatDevice", {displayName: "E2EE spec"})
    const mx = as(null, KEYS + "map#ChatKeyUserIds", {userIdList: [userId]}).matrixIds[userId]
    as(userId, KEYS + "upload#Keys", {deviceId: made.deviceId, device_keys: {user_id: mx, device_id: made.deviceId, algorithms: ["m.olm.v1.curve25519-aes-sha2"],
        keys: {["curve25519:" + made.deviceId]: "curve-" + userId, ["ed25519:" + made.deviceId]: "ed-" + userId}, signatures: {}}})
    return made.deviceId
}
/** Writes rows of a fixture without entity rules: Mantle, where it is installed, gives a group for people from outside to customers' accounts alone. */
const unruled = (run) => {
    const wasOff = ec.artifactExecution.disableEntityEca()
    try { return run() } finally { if (!wasOff) ec.artifactExecution.enableEntityEca() }
}
function prepareDefault() {
    sys(() => {
        if (!ec.entity.find("moqui.security.UserGroup").condition("userGroupId", EXTERNAL_GROUP).one()) {
            const row = ec.entity.makeValue("moqui.security.UserGroup")
            row.setFields({userGroupId: EXTERNAL_GROUP, description: "E2EE spec external"}, true, null, null)
            row.create()
            const grant = ec.entity.makeValue("moqui.security.UserGroupPermission")
            grant.setFields({userGroupId: EXTERNAL_GROUP, userPermissionId: "EXTERNAL_USER", fromDate: new Date(Date.now() - 60000)}, true, null, null)
            grant.create()
        }
    })
    for (const u of [D, E, X]) makeUser(u)
    sys(() => {
        if (ec.entity.find("moqui.security.UserGroupMember").condition({userGroupId: EXTERNAL_GROUP, userId: X}).count() === 0) {
            const member = ec.entity.makeValue("moqui.security.UserGroupMember")
            member.setFields({userGroupId: EXTERNAL_GROUP, userId: X, fromDate: new Date(Date.now() - 60000)}, true, null, null)
            unruled(() => member.create())
        }
        for (const entity of ["moqui.chat.ChatToDevice", "moqui.chat.ChatDeviceKey", "moqui.chat.ChatDevice"]) {
            ec.entity.find(entity).condition("userId", "in", [A, C, D, E, X]).deleteAll()
        }
        // the direct rooms of an earlier run are not found again: each run starts with none of C, D or E
        const earlier = Array.from(ec.entity.find("moqui.chat.ChatRoomMember").condition("userId", "in", [C, D, E])
            .selectField("chatRoomId").list()).map((row) => row.chatRoomId)
        if (earlier.length) ec.entity.find("moqui.chat.ChatRoom").condition("roomTypeEnumId", "CrtDirect")
            .condition("chatRoomId", "in", earlier).updateAll({directKeyHash: null})
    })
    for (const u of [A, D, E, X]) cryptoDevice(u)
}

feature("a new direct or private room is encrypted when everyone in it has a device; a plain direct room there is keeps opening", {
    when() {
        prepareDefault()
        const direct = as(A, SCREEN, {roomTypeEnumId: "direct", memberUserIdList: [D]})
        const directAgain = as(A, SCREEN, {roomTypeEnumId: "direct", memberUserIdList: [D]})
        const group = as(A, SCREEN, {roomTypeEnumId: "direct", memberUserIdList: [D, E]})
        const privateRoom = as(A, SCREEN, {roomTypeEnumId: "private", roomName: "E2EE spec default", memberUserIdList: [D, E]})
        const privateNoDevice = as(A, SCREEN, {roomTypeEnumId: "private", roomName: "E2EE spec default plain", memberUserIdList: [D, C]})
        const privateChosen = as(A, SCREEN, {roomTypeEnumId: "private", roomName: "E2EE spec chosen plain", memberUserIdList: [D], encrypted: false})
        const publicRoom = as(A, SCREEN, {roomTypeEnumId: "public", roomName: "E2EE spec default public"})
        const noDevice = as(A, SCREEN, {roomTypeEnumId: "direct", memberUserIdList: [C]})
        const ownDefault = as(A, "create#Room", {roomTypeEnumId: "private", roomName: "E2EE spec own default", memberUserIdList: [D, E]})
        // a plain direct room there is keeps opening though both have devices; Start an encrypted chat makes the other
        const plainFirst = as(A, SCREEN, {roomTypeEnumId: "direct", memberUserIdList: [E], encrypted: false})
        const plainAgain = as(A, SCREEN, {roomTypeEnumId: "direct", memberUserIdList: [E]})
        ec.user.internalLoginUser(username(A))
        const switched = json("createDirect", {userIds: E, encrypted: "true"}, "post")
        const afterSwitch = json("createDirect", {userIds: E}, "post")
        // a second encrypted room of the same people (a writer that did not wait for the lock): the unique index refuses
        // it, and the open answers the first
        const twin = sys(() => {
            const first = ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", switched.chatRoomId).one()
            const row = ec.entity.makeValue("moqui.chat.ChatRoom")
            row.setSequencedIdPrimary()
            row.setFields({roomTypeEnumId: "CrtDirect", visibilityEnumId: "CrvMembers", directKeyHash: first.directKeyHash, encrypted: "Y",
                createdByUserId: A, createdDate: new Date(Date.now() + 1000), lastEventSeq: 0, lastEventDate: ec.user.nowTimestamp}, true, null, null)
            try {
                ec.transaction.runRequireNew(10, "spec twin direct room", () => row.create())
                return "made"
            } catch (e) {
                ec.message.clearErrors()
                return "refused"
            }
        })
        ec.user.internalLoginUser(username(A))
        const withTwin = json("createDirect", {userIds: E}, "post")
        // the encrypted direct room is answered after a device of theirs went
        sys(() => ec.entity.find("moqui.chat.ChatDevice").condition("userId", D).updateAll({revokedDate: ec.user.nowTimestamp}))
        const afterRevoke = as(A, SCREEN, {roomTypeEnumId: "direct", memberUserIdList: [D]})
        ec.user.internalLoginUser(username(A))
        const bitE = json("encryptionDefault", {userIds: E})
        const bitD = json("encryptionDefault", {userIds: D})
        const bitC = json("encryptionDefault", {userIds: C})
        // X (EXTERNAL_USER) shares no room with E: E counts as one with no device
        ec.user.internalLoginUser(username(X))
        const bitOutside = json("encryptionDefault", {userIds: E})
        // the same ask of no one but X answers: X's own device counts
        const bitSelf = json("encryptionDefault", {userIds: ""})
        const encryptedOf = (out) => (out && out.chatRoomId ? roomRow(out.chatRoomId).encrypted === "Y" : null)
        return {direct, directAgain, group, privateRoom, privateNoDevice, privateChosen, publicRoom, noDevice, plainFirst,
            plainAgain, switched, afterSwitch, withTwin, twin, afterRevoke, bitE, bitD, bitC, bitOutside, bitSelf,
            stored: {direct: encryptedOf(direct), privateRoom: encryptedOf(privateRoom), noDevice: encryptedOf(noDevice), ownDefault: encryptedOf(ownDefault),
                plainFirst: encryptedOf(plainFirst), switched: encryptedOf(switched)}}
    },
    then({direct, directAgain, group, privateRoom, privateNoDevice, privateChosen, publicRoom, noDevice, plainFirst,
          plainAgain, switched, afterSwitch, withTwin, twin, afterRevoke, bitE, bitD, bitC, bitOutside, bitSelf, stored}) {
        direct.errors == "" && direct.created == true && direct.encrypted == true && stored.direct == true
        directAgain.chatRoomId == direct.chatRoomId && directAgain.created == false && directAgain.encrypted == true
        group.encrypted == true && group.chatRoomId != direct.chatRoomId
        privateRoom.encrypted == true && stored.privateRoom == true
        privateNoDevice.encrypted == false
        privateChosen.encrypted == false
        publicRoom.errors == "" && publicRoom.encrypted == false
        noDevice.encrypted == false && stored.noDevice == false
        stored.ownDefault == false
        plainFirst.encrypted == false && stored.plainFirst == false
        plainAgain.chatRoomId == plainFirst.chatRoomId && plainAgain.encrypted == false
        switched.encrypted == true && switched.created == true && switched.chatRoomId != plainFirst.chatRoomId && stored.switched == true
        afterSwitch.chatRoomId == switched.chatRoomId && afterSwitch.encrypted == true
        twin == "refused" && withTwin.chatRoomId == switched.chatRoomId
        afterRevoke.chatRoomId == direct.chatRoomId && afterRevoke.encrypted == true
        bitE.encrypted == true
        // what the link's own message says of whom it goes to, and nothing of one whom chat may not reach
        ["E2EE E", username(E)].includes(bitE.names.join())
        bitOutside.names == []
        bitD.encrypted == false
        bitC.encrypted == false
        bitOutside.encrypted == false
        bitSelf.encrypted == true
    }
})
