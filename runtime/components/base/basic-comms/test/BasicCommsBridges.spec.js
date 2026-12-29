// BasicComms and chat bridges (plans/archive/Comms-Framework.md §4.3, C1): a room mapped to a network that is not connected (no
// adapter of it in this build) shows the bridge and "not connected" in the room list, the room and its terminal twin; an
// external member from that network has its badge and its message its network; a message of the room shows that it waits to
// be sent, and System, Chat Bridges lists the bridge with its last error and the delivery that failed, with Send again, and
// a mesh radio in its Mesh section, for an administrator only; the terminal's Info of the message says its delivery per network and who has read up to it. The
// delivery itself and its failures are crates/moqui-core/src/service/chat_bridge_tests.rs.
// Run: ./moq test basic-comms --spec BasicCommsBridges
const root = "component://basic-comms/screen/BasicComms.xml"
const systemRoot = "component://tools/screen/System.xml"
const BRIDGES = "org.moqui.chat.ChatBridgeServices"
const USER = "BASIC_COMMS_BRIDGES"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
// a service as a screen calls it (the screens' artifact authorization covers it): the service's own checks decide
function call(name, parameters) {
    const out = sys(() => ec.service.sync().name(name).parameters(parameters || {}).call()) || {}
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
function render(rootLocation, path, mode, parameters) {
    let test = ec.screen.makeTest().rootScreen(rootLocation).renderMode(mode)
    if (mode === "qvt") test = test.withStaticData()
    const str = test.render(path, Object.assign({lastStandalone: "-2"}, parameters || {}), null)
    const output = String(str.output || "")
    ec.message.clearErrors()
    return {status: str.status, errors: str.errorMessages.join(" | "), output, broken: /Error rendering|Exception in render/.test(output)}
}
function json(path, parameters) {
    const str = ec.screen.makeTest().rootScreen(root).render("Chat/" + path, parameters || {}, null)
    ec.message.clearErrors()
    try {
        return JSON.parse(String(str.output || ""))
    } catch (err) {
        return null
    }
}

feature("a bridged room that is not connected shows its bridge, its external member and its waiting message, in the browser and the terminal", {
    when() {
        sys(() => {
            if (!ec.entity.find("moqui.security.UserAccount").condition("userId", USER).count()) {
                const account = ec.entity.makeValue("moqui.security.UserAccount")
                account.setFields({userId: USER, username: "basic.comms.bridges", userFullName: "Bridge Neighbor"}, true, null, null)
                account.create()
            }
        })
        ec.user.internalLoginUser("john.doe")
        // a bridge with no adapter in this build, a room mapped to it, and a person on its network
        const bridge = call(BRIDGES + ".store#Bridge", {name: "Spec SMS line", typeEnumId: "CbtSms", adapterName: "sms-spec-missing",
            inboundToken: "spec-token"}).chatBridgeId
        const room = call("org.moqui.chat.ChatServices.create#Room", {roomTypeEnumId: "private", roomName: "Spec bridged room",
            memberUserIdList: [USER]}).chatRoomId
        const mapped = call(BRIDGES + ".store#RoomBridge", {chatRoomId: room, chatBridgeId: bridge, externalRoomId: "+15550142"})
        const again = call(BRIDGES + ".store#RoomBridge", {chatRoomId: room, chatBridgeId: bridge, externalRoomId: "+15550142"})
        // its link is a web address; its name changes alone
        const mapping = () => sys(() => ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatRoomBridgeId", mapped.chatRoomBridgeId).one())
        const change = (fields) => call(BRIDGES + ".store#RoomBridge", Object.assign({chatRoomBridgeId: mapped.chatRoomBridgeId}, fields))
        const linked = change({externalRoomUrl: "https://sms.example.com/rooms/142"})
        const otherScheme = change({externalRoomUrl: "ftp://sms.example.com/rooms/142"})
        const renamed = change({externalRoomName: "Order line"})
        const mappingAfter = {url: mapping().externalRoomUrl, name: mapping().externalRoomName}
        change({externalRoomUrl: "", externalRoomName: ""})
        const ingested = (call(BRIDGES + ".ingest#Event", {chatBridgeId: bridge, token: "spec-token", transactionId: "spec-1",
            itemList: [{itemId: "m1", type: "message", externalRoomId: "+15550142", externalEventId: "sms-1", externalUserId: "+15550199",
                displayName: "Riley Outside", text: "Is the order ready?"}]}))
        const wrongToken = (call(BRIDGES + ".ingest#Event", {chatBridgeId: bridge, token: "not-it", transactionId: "spec-2",
            itemList: [{itemId: "m2", type: "message", externalRoomId: "+15550142", externalEventId: "sms-2", externalUserId: "+15550199",
                text: "again"}]}))
        // Neither internal step accepts a caller-supplied batch or an unverified owner echo.
        const item = {itemId: "m3", type: "message", externalRoomId: "+15550142", externalEventId: "sms-3",
            externalUserId: "+15550199", text: "forged", ownerEcho: true}
        const rawBatch = call(BRIDGES + ".store#Inbound", {chatBridgeId: bridge, transactionId: "spec-3",
            batchJson: JSON.stringify([item]), itemCount: 1})
        const rawItem = call(BRIDGES + ".process#InboundItem", {chatBridgeId: bridge, item})
        const sent = call("org.moqui.chat.ChatServices.send#Message", {chatRoomId: room, body: "<p>Yes, today</p>"})
        // the worker's round: the bridge does not start (no adapter), so it is not connected and the message waits
        call(BRIDGES + ".run#BridgeDeliveries", {})
        const timeline = call("org.moqui.chat.ChatServices.get#Timeline", {chatRoomId: room})
        const roomOut = call("org.moqui.chat.ChatServices.get#Room", {chatRoomId: room})
        const rooms = call("org.moqui.chat.ChatServices.find#Rooms", {})
        const tui = render(root, "ChatTui", "tui", {chatRoomId: room})
        const tuiRooms = render(root, "ChatTui", "tui", {})
        const view = json("roomView", {chatRoomId: room})
        // a delivery that failed, for the admin list: the mapping ended, so the worker fails the waiting one
        sys(() => {
            ec.entity.find("moqui.chat.ChatBridgeDelivery").condition("chatRoomId", room).updateAll({statusId: "CdsFailed",
                reasonCode: "spec", lastError: "Spec refusal", lastAttemptDate: ec.user.nowTimestamp})
        })
        // the neighbor reads it: their read marker is at the message, for its Info
        ec.user.internalLoginUser("basic.comms.bridges")
        call("org.moqui.chat.ChatServices.mark#Read", {chatRoomId: room})
        ec.user.internalLoginUser("john.doe")
        const tuiFailed = render(root, "ChatTui", "tui", {chatRoomId: room, infoSeq: sent.eventSeq})
        // a mesh radio (docs/interfaces/Chat-Mesh.md), on a disabled bridge so nothing opens it: its section shows it, and
        // the rows go after the renders
        sys(() => {
            ec.entity.makeValue("moqui.chat.ChatBridge").setAll({chatBridgeId: "SPEC_MESH", name: "Spec mesh bridge", typeEnumId: "CbtMeshCore",
                adapterName: "meshcore", statusId: "CbsDisabled"}).create()
            ec.entity.makeValue("moqui.chat.MeshRadio").setAll({meshRadioId: "SPEC_MESH_RADIO", chatBridgeId: "SPEC_MESH", networkEnumId: "MnMeshCore",
                connectionKind: "serial", serialPath: "/dev/mesh-spec-none"}).create()
            ec.entity.makeValue("moqui.chat.MeshRadioState").setAll({meshRadioId: "SPEC_MESH_RADIO", statusId: "MrsNotConnected"}).create()
        })
        const adminQvt = render(systemRoot, "ChatBridges", "qvt", {})
        const adminTui = render(systemRoot, "ChatBridges", "tui", {})
        sys(() => {
            ec.entity.find("moqui.chat.MeshRadioState").condition("meshRadioId", "SPEC_MESH_RADIO").deleteAll()
            ec.entity.find("moqui.chat.MeshRadio").condition("meshRadioId", "SPEC_MESH_RADIO").deleteAll()
            ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", "SPEC_MESH").deleteAll()
        })
        const delivery = sys(() => ec.entity.find("moqui.chat.ChatBridgeDelivery").condition("chatRoomId", room).one())
        ec.user.internalLoginUser("basic.comms.bridges")
        const strangerList = call(BRIDGES + ".find#Bridges", {})
        const memberRetry = call(BRIDGES + ".retry#Delivery", {chatBridgeDeliveryId: delivery.chatBridgeDeliveryId})
        const strangerStore = call(BRIDGES + ".store#Bridge", {chatBridgeId: bridge, disabled: "Y"})
        ec.user.internalLoginUser("john.doe")
        const ownerRetry = call(BRIDGES + ".retry#Delivery", {chatBridgeDeliveryId: delivery.chatBridgeDeliveryId})
        return {mapped, again, ingested, wrongToken, sent, timeline, roomOut, rooms, room, tui, tuiRooms, view, tuiFailed, adminQvt, adminTui,
            strangerList, memberRetry, strangerStore, ownerRetry, rawBatch, rawItem, linked, otherScheme, renamed, mappingAfter}
    },
    then({mapped, again, ingested, wrongToken, sent, timeline, roomOut, rooms, room, tui, tuiRooms, view, tuiFailed, adminQvt, adminTui,
            strangerList, memberRetry, strangerStore, ownerRetry, rawBatch, rawItem, linked, otherScheme, renamed, mappingAfter}) {
        mapped.errors == ""
        linked.errors == ""
        otherScheme.reasonCode == "badLink"
        renamed.errors == ""
        mappingAfter.url == "https://sms.example.com/rooms/142" && mappingAfter.name == "Order line"
        again.reasonCode == "mappingExists"
        ingested.errors == ""
        ingested.outcomeList[0].outcome == "accepted"
        wrongToken.reasonCode == "badToken"
        rawBatch.errors.includes("Only verified bridge ingestion")
        rawItem.errors.includes("Only an inbound bridge batch")
        sent.errors == ""
        roomOut.room.bridged === true
        roomOut.room.notConnected === true
        roomOut.memberList.some(member => member.external && member.name == "Riley Outside" && member.networkName == "SMS")
        timeline.eventList.some(event => event.senderName == "Riley Outside" && event.senderExternal && event.senderExternal.networkName == "SMS")
        timeline.eventList.some(event => event.eventSeq == sent.eventSeq && event.delivery && event.delivery.state == "pending")
        rooms.roomList.some(item => item.chatRoomId == room && item.bridged && item.notConnected && item.bridgeNetworkNames.includes("SMS"))
        // each bridge says its network's encryption (its adapter's: SMS None), for the room's label (Comms-Messaging §6.2)
        roomOut.room.bridges.every(bridge => bridge.network == "sms" && bridge.encryption == "None")
        rooms.roomList.some(item => item.chatRoomId == room && item.bridgeNetworks.some(bridge => bridge.network == "sms" && bridge.encryption == "None"))
        view.room.bridged === true
        !tui.broken
        tui.output.includes("Messages here also go to SMS")
        tui.output.includes("Texts go through the phone network and the SMS provider")
        tui.output.includes("Not connected")
        tui.output.includes("Riley Outside (SMS)")
        tui.output.includes("Sending")
        tuiRooms.output.includes("[SMS, not connected]")
        !tuiFailed.broken
        tuiFailed.output.includes("Not delivered: Spec refusal")
        tuiFailed.output.includes("Send again")
        // Info in the terminal (Comms-Messaging §4): sent, the delivery per network from its delivery row, who has read up to it
        tuiFailed.output.includes("Message info")
        /SMS[^\n]*Not delivered: Spec refusal/.test(tuiFailed.output.slice(tuiFailed.output.indexOf("Message info")))
        /Read by[^\n]*Bridge Neighbor/.test(tuiFailed.output)
        tuiFailed.output.includes("not known to the server")
        adminQvt.status == 200
        !adminQvt.broken
        adminQvt.output.includes("Spec SMS line")
        adminQvt.output.includes("No chat bridge adapter sms-spec-missing")
        adminQvt.output.includes("Spec refusal")
        adminQvt.output.includes("Spec mesh bridge") && adminQvt.output.includes("USB /dev/mesh-spec-none") && adminQvt.output.includes("Send a test")
        !adminTui.broken
        adminTui.output.includes("Spec SMS line")
        adminTui.output.includes("Send again")
        strangerList.errors.includes("Chat bridges are for administrators")
        memberRetry.reasonCode == "notAllowed"
        strangerStore.errors.includes("Chat bridges are for administrators")
        ownerRetry.errors == ""
    },
})

feature("a bridge administrator maps a room to a bridge in its settings, changes and ends the mapping; a member is refused with the same parameters", {
    when() {
        const post = (path, parameters) => {
            const str = ec.screen.makeTest().rootScreen(root).render("Chat/" + path, parameters || {}, "post")
            ec.message.clearErrors()
            try { return JSON.parse(String(str.output || "")) } catch (err) { return null }
        }
        // the room's member opens BasicComms (its users group) and is no bridge administrator
        sys(() => {
            if (!ec.entity.find("moqui.security.UserGroupMember").condition({userGroupId: "BASIC_COMMS_USERS", userId: USER}).count()) {
                const member = ec.entity.makeValue("moqui.security.UserGroupMember")
                member.setFields({userGroupId: "BASIC_COMMS_USERS", userId: USER, fromDate: ec.user.nowTimestamp}, true, null, null)
                member.create()
            }
        })
        ec.user.internalLoginUser("john.doe")
        const bridge = call(BRIDGES + ".store#Bridge", {name: "Spec settings line", typeEnumId: "CbtSms", adapterName: "sms-spec-missing",
            inboundToken: "spec-settings-token"}).chatBridgeId
        const room = call("org.moqui.chat.ChatServices.create#Room", {roomTypeEnumId: "private", roomName: "Spec settings room",
            memberUserIdList: [USER]}).chatRoomId
        const adminData = json("chatData", {})
        const choices = json("bridgeChoices", {})
        const added = post("storeRoomBridge", {chatRoomId: room, chatBridgeId: bridge, externalRoomId: "+15550177", externalRoomName: "Front desk line"})
        const changed = post("storeRoomBridge", {chatRoomId: room, chatRoomBridgeId: added.chatRoomBridgeId, externalRoomName: "Front desk", directionEnumId: "CrbOut"})
        const viewed = json("roomView", {chatRoomId: room})
        const tui = render(root, "ChatTui", "tui", {chatRoomId: room})
        // a member of the room who is no bridge administrator, with the same parameters
        ec.user.internalLoginUser("basic.comms.bridges")
        const memberData = json("chatData", {})
        const memberChoices = json("bridgeChoices", {})
        const memberChange = post("storeRoomBridge", {chatRoomId: room, chatRoomBridgeId: added.chatRoomBridgeId, directionEnumId: "CrbBoth"})
        const memberEnd = post("endRoomBridge", {chatRoomBridgeId: added.chatRoomBridgeId})
        ec.user.internalLoginUser("john.doe")
        const ended = post("endRoomBridge", {chatRoomBridgeId: added.chatRoomBridgeId})
        const after = json("roomView", {chatRoomId: room})
        return {adminData, choices, bridge, added, changed, viewed, tui, memberData, memberChoices, memberChange, memberEnd, ended, after}
    },
    then({adminData, choices, bridge, added, changed, viewed, tui, memberData, memberChoices, memberChange, memberEnd, ended, after}) {
        adminData.me.bridgeAdmin === true
        choices.bridgeList.some(b => b.chatBridgeId == bridge && b.networkName == "SMS")
        added.errors == null
        added.chatRoomBridgeId != null
        changed.errors == null
        viewed.room.bridges.length == 1
        viewed.room.bridges[0].externalRoomName == "Front desk"
        viewed.room.bridges[0].directionEnumId == "CrbOut"
        tui.output.includes("Messages here also go to SMS (Front desk, only out)")
        memberData.me.bridgeAdmin === false
        memberChoices.bridgeList.length == 0
        memberChange.errors.includes("Chat bridges are for administrators")
        memberEnd.errors.includes("Chat bridges are for administrators")
        ended.errors == null
        after.room.bridges.length == 0
    },
})

// iMessage through BlueBubbles Server on the user's Mac (plans/archive/Comms-Messaging2.md §5, docs/interfaces/iMessage.md): the
// network's seed and labels; an administrator's plain-http Mac on a public host refused; a user's private address refused (or
// notAvailable in a build without the adapter); the owner's own tapback from their iPhone is theirs and goes back nowhere,
// once by its guid, and our send's echo is left. The adapter's walk is crates/moqui-channels/src/bluebubbles/tests.rs.
feature("an iMessage bridge refuses a Mac it cannot reach safely, and the owner's own tapback is theirs once", {
    when() {
        const IM = "org.moqui.chat.IMessageServices"
        ec.user.internalLoginUser("john.doe")
        const owner = ec.user.userId
        const seed = sys(() => ec.entity.find("moqui.basic.Enumeration").condition("enumId", "CbtIMessage").one())
        const plainHttp = call(BRIDGES + ".store#Bridge", {name: "Spec Mac", typeEnumId: "CbtIMessage",
            configJson: JSON.stringify({serverUrl: "http://mac.example.com", password: "spec-pass", ownerUserId: owner})})
        const built = call("org.moqui.chat.ChatServices.get#BridgeCapabilities", {adapterNameList: ["bluebubbles"]}).adapterMap?.bluebubbles === true
        const privateMac = call(IM + ".connect#MyIMessage", {serverUrl: "https://192.168.1.20:1234", password: "spec-pass"})
        // a bridge with no Mac (it never connects), a direct room, and Riley's message by the bridge's token
        sys(() => {
            if (!ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", "SPEC_IMSG").count()) {
                const hash = ec.service.sync().name(BRIDGES + ".check#BridgeToken").parameters({token: "spec-imsg-token", hashOnly: true}).call().tokenHash
                ec.entity.makeValue("moqui.chat.ChatBridge").setAll({chatBridgeId: "SPEC_IMSG", name: "Spec iMessage", typeEnumId: "CbtIMessage",
                    adapterName: "bluebubbles", ownerUserId: owner, statusId: "CbsNotConnected", inboundTokenHash: hash,
                    configJson: JSON.stringify({ownerUserId: owner})}).create()
            }
        })
        const ensured = call(IM + ".ensure#Room", {chatBridgeId: "SPEC_IMSG", externalRoomId: "dm:+15550123", kind: "direct", chatGuid: "iMessage;-;+15550123"})
        const ingested = call(BRIDGES + ".ingest#Event", {chatBridgeId: "SPEC_IMSG", token: "spec-imsg-token", transactionId: "bb:SPEC-IN-1",
            itemList: [{itemId: "m1", type: "message", externalRoomId: "dm:+15550123", externalEventId: "SPEC-IN-1", externalUserId: "+15550123",
                text: "Lunch?"}]})
        const tapback = (guid, add) => call(IM + ".receive#Tapback", {chatBridgeId: "SPEC_IMSG", externalRoomId: "dm:+15550123", tapbackGuid: guid,
            targetGuid: "SPEC-IN-1", key: "❤️", add, fromMe: true})
        const loved = tapback("SPEC-TB-1", true)
        const again = tapback("SPEC-TB-1", true)
        // our own send's echo: the owner has the heart here already
        const echo = tapback("SPEC-TB-2", true)
        const unknown = call(IM + ".receive#Tapback", {chatBridgeId: "SPEC_IMSG", externalRoomId: "dm:+15550123", tapbackGuid: "SPEC-TB-3",
            targetGuid: "SPEC-NONE", key: "❤️", add: true, fromMe: true})
        const seq = ingested.outcomeList?.[0]?.eventSeq
        const hearts = () => sys(() => Array.from(ec.entity.find("moqui.chat.ChatEvent").condition("chatRoomId", ensured.chatRoomId)
            .condition("eventTypeEnumId", "CetReaction").condition("relatesToEventSeq", seq).condition("redactedDate", null).list())
            .map((row) => row.senderUserId))
        const lovedBy = hearts()
        const deliveries = sys(() => ec.entity.find("moqui.chat.ChatBridgeDelivery").condition("chatRoomId", ensured.chatRoomId).count())
        const removed = tapback("SPEC-TB-4", false)
        const after = hearts()
        ec.user.internalLoginUser("john.doe")
        const rooms = call("org.moqui.chat.ChatServices.find#Rooms", {})
        return {owner, seed, plainHttp, built, privateMac, ensured, ingested, loved, again, echo, unknown, lovedBy, deliveries, removed, after, rooms}
    },
    then({owner, seed, plainHttp, built, privateMac, ensured, ingested, loved, again, echo, unknown, lovedBy, deliveries, removed, after, rooms}) {
        seed.enumCode == "imessage" && seed.description == "iMessage" && Number(seed.sequenceNum) == 15
        plainHttp.errors.includes("https")
        privateMac.reasonCode == (built ? "privateAddress" : "notAvailable")
        ensured.errors == "" && ensured.chatRoomId != null
        ingested.outcomeList[0].outcome == "accepted"
        loved.outcome == "sent"
        again.outcome == "duplicate"
        echo.outcome == "left"
        unknown.outcome == "unknownMessage"
        lovedBy.length == 1 && lovedBy[0] == owner
        // the owner's tapback came from the Mac: it goes back nowhere
        deliveries == 0
        removed.outcome == "sent"
        after.length == 0
        // the room's network and its label's name
        rooms.roomList.some(item => item.chatRoomId == ensured.chatRoomId && item.bridgeNetworks.some(bridge => bridge.network == "imessage"
            && bridge.networkName == "iMessage" && bridge.encryption == (built ? "BridgeDecrypted" : "None")))
    },
})
