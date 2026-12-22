// BasicComms Chat (screen/BasicComms/Chat.xml and Chat.qvue, org.moqui.comms.ChatScreenServices; plans/archive/Comms-Framework.md
// A2): a user with no party and john.doe make a room and talk in it through the framework's screens; the records of rooms
// and messages come only from the record-lookup, record-link and create-from providers of the apps a user may open
// (IronStone's, when it is installed), and its message actions (ext-action, hook create-from) reach only a user who has them,
// through either mount; a user without them is refused the same post that works for john.doe.
// Run: ./moq test basic-comms --spec BasicCommsChat
const root = "component://basic-comms/screen/BasicComms.xml"
const webroot = "component://webroot/screen/webroot.xml"
const USER = "BASIC_COMMS_CHAT"
const CLIENT = "BASIC_COMMS_CHAT_CLIENT"
const bossInstalled = !!ec.resource.getLocationReference("component://mr-boss/screen/Comms.xml")?.getExists()
let roomId = null
let firstSeq = null

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function request(rootLocation, path, parameters, method) {
    const str = ec.screen
        .makeTest()
        .rootScreen(rootLocation)
        .render(path, parameters || {}, method || null)
    const output = String(str.output || "")
    ec.message.clearErrors()
    let json = null
    try {
        json = JSON.parse(output)
    } catch (err) {
        json = null
    }
    return {status: str.status, errors: str.errorMessages.join(" | "), json, output}
}
const post = (path, parameters) => request(root, "Chat/" + path, parameters, "post")
// the terminal's room page (ChatTui.xml), as the tui client asks for it
function tuiPage(parameters) {
    const str = ec.screen.makeTest().rootScreen(root).renderMode("tui").render("ChatTui", Object.assign({lastStandalone: "-2"}, parameters), null)
    ec.message.clearErrors()
    return String(str.output || "")
}
const get = path => request(root, "Chat/" + path, {}, null)
function makeUser(userId, username, groupId) {
    sys(() => {
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() == 0) {
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields({userId, username, userFullName: "Chat " + username, disabled: "N"}, true, null, null)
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
        if (groupId && ec.entity.find("moqui.security.UserGroup").condition("userGroupId", groupId).count() > 0) {
            const member = ec.entity.makeValue("moqui.security.UserGroupMember")
            member.setFields({userGroupId: groupId, userId, fromDate: ec.user.nowTimestamp}, true, null, null)
            if (
                ec.entity
                    .find("moqui.security.UserGroupMember")
                    .condition("userGroupId", groupId)
                    .condition("userId", userId)
                    .count() == 0
            )
                member.create()
        }
    })
}
const actionNames = items => Array.from((items && items.actions) || []).map(action => action.name)

spec({
    stepwise: true,
    setupSpec() {
        makeUser(USER, "basic.comms.chat", null)
        makeUser(CLIENT, "basic.comms.chat.client", "BOSS_PROJECT_CLIENT")
    }
})

feature("a user with no party makes a room with john.doe and they talk in it", {
    when() {
        ec.user.internalLoginUser("basic.comms.chat")
        // m-drop-down options use POST; direct/TUI readers retain GET. These are data requests, not screen renders.
        const people = post("searchUsers", {term: "john.doe"})
        const peopleGet = request(root, "Chat/searchUsers", {term: "john.doe"}, "get")
        const selfSearch = post("searchUsers", {term: "basic.comms.chat"})
        const made = post("createRoom", {roomTypeEnumId: "private", roomName: "Basic chat", memberUserIds: "EX_JOHN_DOE"})
        roomId = made.json && made.json.chatRoomId
        const sent = post("send", {chatRoomId: roomId, body: "<p>Hello from the framework</p>", clientRef: "bc-1"})
        firstSeq = sent.json && sent.json.eventSeq
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const rail = get("chatData")
        const view = request(root, "Chat/roomView", {chatRoomId: roomId}, null)
        const forwardRooms = post("forwardRooms", {term: "Basic chat"})
        const records = post("searchRecords", {term: "ui093-no-record-match"})
        const terminal = tuiPage({chatRoomId: roomId})
        return {made, sent, rail, view, people, peopleGet, selfSearch, forwardRooms, records, terminal}
    },
    then({made, sent, rail, view, people, peopleGet, selfSearch, forwardRooms, records, terminal}) {
        people.status == 200
        people.errors == ""
        Array.isArray(people.json) && people.json.some(person => person.value === "EX_JOHN_DOE" && person.label)
        peopleGet.status == 200
        peopleGet.errors == ""
        JSON.stringify(peopleGet.json) == JSON.stringify(people.json)
        selfSearch.status == 200
        selfSearch.errors == ""
        Array.isArray(selfSearch.json) && !selfSearch.json.some(person => person.value === USER)
        forwardRooms.status == 200
        forwardRooms.errors == ""
        Array.isArray(forwardRooms.json) && forwardRooms.json.some(room => room.value === roomId)
        records.status == 200
        records.errors == ""
        Array.isArray(records.json)
        made.errors == ""
        roomId != null
        sent.errors == ""
        firstSeq > 0
        Array.from(rail.json.roomList).some(room => room.chatRoomId === roomId && room.url.endsWith("/Chat?chatRoomId=" + roomId))
        view.status == 200
        JSON.stringify(view.json).includes("Hello from the framework")
        // the terminal says a room's events in words, as the browser does, not by their type
        terminal.includes("Hello from the framework")
        terminal.includes("Chat basic.comms.chat created the room")
        // and its E2EE label in one line (Comms-Messaging §6.2): a plain private room
        terminal.includes("Not end-to-end encrypted. The server can read these messages.")
        !terminal.includes("(system")
    }
})

// MD5-5: a refusal is a 4xx, so an outbox (WebrootChat.js and moqui-client classify) shows it not sent instead of
// retrying it, and posting it once the user is in the room again
feature("a send to a room the user is not in is refused with a 400, and nothing is posted", {
    when() {
        ec.user.internalLoginUser("basic.comms.chat.client")
        const refused = post("send", {chatRoomId: roomId, body: "<p>Not a member</p>", clientRef: "bc-refused-1"})
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const posted = sys(() => ec.entity.find("moqui.chat.ChatEvent").condition("chatRoomId", roomId).condition("clientRef", "bc-refused-1").count())
        return {refused, posted}
    },
    then({refused, posted}) {
        refused.status == 400
        refused.errors.includes(roomId)
        refused.json != null && refused.json.eventSeq == null
        posted == 0
    }
})

feature("john.doe gets the app's message actions and record providers through either mount", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        if (!bossInstalled) return {skip: true}
        const own = request(webroot, "extItems/apps/BasicComms/Chat", {}, null).json
        const app = request(webroot, "extItems/apps/Comms/Chat", {}, null).json
        const prefs = get("chatData").json.prefs
        const made = post("createFrom", {chatRoomId: roomId, eventSeq: firstSeq, kind: "task"})
        return {own, app, prefs, made}
    },
    then({skip, own, app, prefs, made}) {
        skip || actionNames(own).includes("boss.createTask")
        skip || actionNames(app).includes("boss.createTask")
        skip || JSON.stringify(own.actions[0].parameters).includes('"value":"task"')
        skip || prefs.recordLink == true
        skip || made.errors == ""
        skip || made.json.recordId != null
    }
})

feature("a user no app answers the record hooks for gets no record actions, and the same post is refused", {
    when() {
        if (!bossInstalled) return {skip: true}
        // a member of the room, whom IronStone denies its Comms (a project client)
        assert.ok(ec.user.internalLoginUser("john.doe"))
        post("addMembers", {chatRoomId: roomId, userIds: CLIENT})
        ec.user.internalLoginUser("basic.comms.chat.client")
        const own = request(webroot, "extItems/apps/BasicComms/Chat", {}, null).json
        const prefs = get("chatData").json.prefs
        const made = post("createFrom", {chatRoomId: roomId, eventSeq: firstSeq, kind: "task"})
        const filed = post("fileOnRecord", {chatRoomId: roomId, eventSeq: firstSeq, recordEntityName: "x", recordId: "y"})
        assert.ok(ec.user.internalLoginUser("john.doe"))
        return {own, prefs, made, filed}
    },
    then({skip, own, prefs, made, filed}) {
        skip || !actionNames(own).includes("boss.createTask")
        skip || prefs.recordLink == false
        skip || made.errors.includes("Nothing here makes records from messages")
        skip || filed.errors.includes("Nothing here files messages on records")
    }
})
