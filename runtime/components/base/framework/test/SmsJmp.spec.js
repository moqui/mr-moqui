// A JMP number (plans/archive/JMP-Chat.md J3, D-J6; Voice.js, Sms.js, SmsRoom.js, ChatBridgeServices store#Bridge, Jmp.js): a
// person's own number, never automation. A number on an sms-jmp bridge is refused jmpNoAutomation as the system's text
// sender (store#PhoneNumber, update#VoicePolicy, store#Bridge) and as a rooms' text member (store#PhoneNumber,
// check#SmsSend); and the user's own: connect#MyJmp makes the bridge
// of a number routed to them and gives the address to register at JMP, refused for another's number, one on another
// bridge, the system's sender, or with self-service off; disconnect#MyJmp ends it, and so does the number going
// to another person or another bridge (numberPassed). connect#MyJmpElsewhere (plans/JMP-Chat2.md
// JC1) makes an sms-jmp-client bridge for a JID on another server, its password kept and never shown; an ownerEcho item is
// refused but from the adapter. Every refusal has its positive case.
// The system's sender on an SMS bridge is the one check#SystemSender answers for (a sign-in code by text, offered only then).
// The adapter itself is crates/moqui-channels/src/jmp_tests.rs. Run: ./moq test framework --spec SmsJmp
const ADMIN = "SMS_JMP_ADMIN"
const OWNER = "SMS_JMP_OWNER"
const OTHER_USER = "SMS_JMP_OTHER"
const USERS = [ADMIN, OWNER, OTHER_USER]
const SMS = "SMS_JMP_SMS"
const JMP = "SMS_JMP_JMP"
const NUM_JMP = "+15550009101"
const NUM_SMS = "+15550009102"
const NUM_MINE = "+15550009103"
const NUM_THEIRS = "+15550009104"
const NUMBERS = [NUM_JMP, NUM_SMS, NUM_MINE, NUM_THEIRS]
const VOICE = "org.moqui.call.VoiceServices."
const JMPS = "org.moqui.chat.JmpServices."

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
function as(userId, name, parameters) {
    ec.user.internalLoginUser(username(userId))
    let out = {}
    let thrown = ""
    try {
        out = sys(() => ec.service.sync().name(name).parameters(parameters || {}).call()) || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const admin = (name, parameters) => as(ADMIN, name, parameters)
const make = (entity, fields) => sys(() => ec.entity.makeValue(entity).setFields(fields, true, null, null).createOrUpdate())
const numberRow = (phoneNumber) => sys(() => ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", phoneNumber).one())
const bridgeRow = (chatBridgeId) => sys(() => ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", chatBridgeId).one())
const systemNumber = () => (sys(() => ec.entity.find("moqui.call.VoicePolicy").condition("voicePolicyId", "DEFAULT").one()) || {}).smsSystemNumber || null
function setSystemNumber(number) {
    sys(() => {
        const row = ec.entity.find("moqui.call.VoicePolicy").condition("voicePolicyId", "DEFAULT").one()
        if (row) { row.set("smsSystemNumber", number); row.update() }
        else make("moqui.call.VoicePolicy", {voicePolicyId: "DEFAULT", smsSystemNumber: number})
    })
}
const shared = {}
// the server's XMPP domain, which a number's JID is on
const xmpp = (run) => withConf("xmpp-server@enabled", "true", () => withConf("xmpp-server@domain", "moqui.test", run))

function clean() {
    sys(() => {
        for (const phoneNumber of NUMBERS) {
            ec.entity.find("moqui.call.PhoneNumberUser").condition("phoneNumber", phoneNumber).deleteAll()
            ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", phoneNumber).deleteAll()
        }
        const owned = Array.from(ec.entity.find("moqui.chat.ChatBridge").condition("ownerUserId", OWNER).list()).map((row) => row.chatBridgeId)
        for (const chatBridgeId of [SMS, JMP].concat(owned)) {
            ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatBridgeId", chatBridgeId).deleteAll()
            ec.entity.find("moqui.chat.ChatBridgeInbound").condition("chatBridgeId", chatBridgeId).deleteAll()
            ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", chatBridgeId).deleteAll()
        }
    })
}

spec({
    stepwise: true,
    setupSpec() {
        for (const userId of USERS) make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "JMP " + userId.slice(8), disabled: "N"})
        ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
            make("moqui.security.UserGroupMember", {userId: ADMIN, userGroupId: "ADMIN", fromDate: new Date(Date.now() - 60000)})
        })
        clean()
        shared.system = systemNumber()
        make("moqui.chat.ChatBridge", {chatBridgeId: SMS, typeEnumId: "CbtSms", adapterName: "sms", name: "JMP spec SMS",
            configJson: JSON.stringify({apiKey: "spec", apiBaseUrl: "http://127.0.0.1:9", allowInternalAddresses: true})})
        make("moqui.chat.ChatBridge", {chatBridgeId: JMP, typeEnumId: "CbtSms", adapterName: "sms-jmp", name: "JMP spec",
            configJson: JSON.stringify({number: NUM_JMP, gateway: "cheogram.com"})})
        make("moqui.call.PhoneNumber", {phoneNumber: NUM_SMS, messagingBridgeId: SMS, routeTypeEnumId: "PnrUser", routeId: OWNER})
        make("moqui.call.PhoneNumber", {phoneNumber: NUM_MINE, routeTypeEnumId: "PnrUser", routeId: OWNER})
        make("moqui.call.PhoneNumber", {phoneNumber: NUM_THEIRS, routeTypeEnumId: "PnrUser", routeId: OTHER_USER})
    },
    cleanupSpec() {
        setSystemNumber(shared.system)
        clean()
        ec.user.logoutUser()
    }
})

feature("a number on a JMP bridge carries no rooms' text members, and one with none saves", {
    when() {
        const refused = admin(VOICE + "store#PhoneNumber", {phoneNumber: NUM_JMP, messagingBridgeId: JMP, routeTypeEnumId: "PnrUser", routeId: OWNER, roomTextsEnabled: "Y"})
        const saved = admin(VOICE + "store#PhoneNumber", {phoneNumber: NUM_JMP, messagingBridgeId: JMP, routeTypeEnumId: "PnrUser", routeId: OWNER, roomTextsEnabled: "N"})
        // on an SMS bridge the same number may carry them
        const onSms = admin(VOICE + "store#PhoneNumber", {phoneNumber: NUM_SMS, messagingBridgeId: SMS, routeTypeEnumId: "PnrUser", routeId: OWNER, roomTextsEnabled: "Y"})
        return {refused, saved, onSms, row: numberRow(NUM_JMP)}
    },
    then({refused, saved, onSms, row}) {
        refused.reasonCode == "jmpNoAutomation"
        saved.errors == ""
        onSms.errors == ""
        row.messagingBridgeId == JMP
        row.roomTextsEnabled != "Y"
    }
})

feature("the system never texts from a JMP number: the policy, the number and the bridge each refuse it", {
    when() {
        const policyRefused = admin(VOICE + "update#VoicePolicy", {smsSystemNumber: NUM_JMP})
        const policySaved = admin(VOICE + "update#VoicePolicy", {smsSystemNumber: NUM_SMS})
        // the system's number moved onto the JMP bridge
        const moveRefused = admin(VOICE + "store#PhoneNumber", {phoneNumber: NUM_SMS, messagingBridgeId: JMP, routeTypeEnumId: "PnrUser", routeId: OWNER, roomTextsEnabled: "N"})
        // a row put there by hand: the bridge's change is refused while it holds the system's number
        sys(() => ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", NUM_SMS).updateAll({messagingBridgeId: JMP, roomTextsEnabled: "N"}))
        const bridgeRefused = admin("org.moqui.chat.ChatBridgeServices.store#Bridge", {chatBridgeId: JMP, name: "JMP spec renamed"})
        sys(() => ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", NUM_SMS).updateAll({messagingBridgeId: SMS}))
        const bridgeSaved = admin("org.moqui.chat.ChatBridgeServices.store#Bridge", {chatBridgeId: JMP, name: "JMP spec renamed"})
        // whether a sign-in code can go by text (check#SystemSender): with the number set, with its bridge off, and with none
        const canText = () => as(OTHER_USER, "org.moqui.SmsServices.check#SystemSender").available
        const system = systemNumber()
        const set = canText()
        const bridgeStatus = (statusId) => sys(() => ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", SMS).updateAll({statusId}))
        const statusId = bridgeRow(SMS).statusId
        bridgeStatus("CbsDisabled")
        const bridgeOff = canText()
        bridgeStatus(statusId)
        setSystemNumber(null)
        const none = canText()
        setSystemNumber(system)
        return {policyRefused, policySaved, moveRefused, bridgeRefused, bridgeSaved, system, sender: [set, bridgeOff, none]}
    },
    then({policyRefused, policySaved, moveRefused, bridgeRefused, bridgeSaved, system, sender}) {
        sender == [true, false, false]
        policyRefused.reasonCode == "jmpNoAutomation"
        policySaved.errors == ""
        moveRefused.reasonCode == "jmpNoAutomation"
        bridgeRefused.errors.includes("JMP")
        bridgeSaved.errors == ""
        system == NUM_SMS
    }
})

feature("a room's texts never go from a JMP number, whatever its row says", {
    when() {
        // a row set by hand past store#PhoneNumber's check
        sys(() => ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", NUM_JMP).updateAll({roomTextsEnabled: "Y"}))
        make("moqui.call.PhoneNumberUser", {phoneNumber: NUM_JMP, userId: OWNER, fromDate: new Date(Date.now() - 60000)})
        make("moqui.call.PhoneNumberUser", {phoneNumber: NUM_SMS, userId: OWNER, fromDate: new Date(Date.now() - 60000)})
        const check = (fromNumber) => sys(() => ec.service.sync().name("org.moqui.call.SmsServices.check#SmsSend").parameters({fromNumber,
            toNumber: "+15552229101", userId: OWNER, chatRoomId: "SMS_JMP_ROOM"}).call()) || {}
        const jmp = check(NUM_JMP)
        const sms = check(NUM_SMS)
        ec.message.clearErrors()
        sys(() => ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", NUM_JMP).updateAll({roomTextsEnabled: "N"}))
        return {jmp, sms}
    },
    then({jmp, sms}) {
        jmp.allowed == false
        jmp.reasonCode == "jmpNoAutomation"
        sms.reasonCode != "jmpNoAutomation"
    }
})

function connectAll() {
    const listed = as(OWNER, JMPS + "get#MyJmp")
    const notMine = as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_THEIRS})
    const taken = as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_SMS})
    setSystemNumber(NUM_MINE)
    const system = as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_MINE})
    setSystemNumber(NUM_SMS)
    const connected = as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_MINE})
    const bridge = connected.chatBridgeId ? bridgeRow(connected.chatBridgeId) : null
    const after = as(OWNER, JMPS + "get#MyJmp")
    const again = as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_MINE})
    return {listed, notMine, taken, system, connected, bridge, number: numberRow(NUM_MINE), after, again}
}

feature("a user connects their own number's texts through JMP and gets its address; another's, one on another bridge or the system's is refused", {
    when() {
        const xmppOff = withConf("xmpp-server@enabled", "false", () => as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_MINE}))
        return Object.assign({xmppOff}, xmpp(() => connectAll()))
    },
    then({xmppOff, listed, notMine, taken, system, connected, bridge, number, after, again}) {
        xmppOff.reasonCode == "xmppOff"
        listed.numberList.some((row) => row.phoneNumber == NUM_MINE && row.available && !row.jmp)
        listed.numberList.some((row) => row.phoneNumber == NUM_SMS && !row.available)
        !listed.numberList.some((row) => row.phoneNumber == NUM_THEIRS)
        notMine.reasonCode == "notMine"
        taken.reasonCode == "numberTaken"
        system.reasonCode == "jmpNoAutomation"
        connected.errors == ""
        connected.jid == NUM_MINE + "@moqui.test"
        bridge.typeEnumId == "CbtSms"
        bridge.adapterName == "sms-jmp"
        bridge.ownerUserId == OWNER
        JSON.parse(bridge.configJson).number == NUM_MINE
        number.messagingBridgeId == connected.chatBridgeId
        after.numberList.some((row) => row.phoneNumber == NUM_MINE && row.jmp)
        again.chatBridgeId == connected.chatBridgeId
    }
})

feature("disconnecting ends the number's JMP texts, and self-service off refuses a connect", {
    when() {
        const bridgeId = numberRow(NUM_MINE).messagingBridgeId
        const notMine = as(OTHER_USER, JMPS + "disconnect#MyJmp", {phoneNumber: NUM_MINE})
        const done = as(OWNER, JMPS + "disconnect#MyJmp", {phoneNumber: NUM_MINE})
        const after = {number: numberRow(NUM_MINE), bridge: bridgeRow(bridgeId)}
        const off = withConf("chat@jmp-self-service", "false", () => as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_MINE}))
        return {notMine, done, after, off}
    },
    then({notMine, done, after, off}) {
        notMine.reasonCode == "notMine"
        done.errors == ""
        !after.number.messagingBridgeId
        after.bridge.statusId == "CbsDisabled"
        off.reasonCode == "selfServiceOff"
    }
})

feature("a number's calls are by its JMP bridge only on one, and a Jingle call is taken only from that bridge's gateway", {
    when() {
        const store = (phoneNumber, messagingBridgeId) => admin(VOICE + "store#PhoneNumber", {phoneNumber, messagingBridgeId,
            routeTypeEnumId: "PnrUser", routeId: OWNER, roomTextsEnabled: "N", callsByEnumId: "PcbBridge"})
        const onSms = store(NUM_SMS, SMS)
        const onJmp = store(NUM_JMP, JMP)
        const receive = (toNumber, fromDomain) => sys(() => ec.service.sync().name(VOICE + "receive#PhoneCall").parameters({toNumber,
            fromNumber: "+15552229109", instanceId: "sms-jmp-spec-node", jingle: true, fromDomain}).call()) || {}
        // another domain than the bridge's gateway, and a number whose calls are by its trunk, are not found
        const otherDomain = receive(NUM_JMP, "evil.example")
        const byTrunk = receive(NUM_SMS, "cheogram.com")
        // from the gateway the call goes on past the number (no SIP engine runs here: voiceUnavailable)
        const fromGateway = receive(NUM_JMP, "cheogram.com")
        ec.message.clearErrors()
        const back = admin(VOICE + "store#PhoneNumber", {phoneNumber: NUM_JMP, messagingBridgeId: JMP, routeTypeEnumId: "PnrUser",
            routeId: OWNER, roomTextsEnabled: "N", callsByEnumId: "PcbTrunk"})
        return {onSms, onJmp, otherDomain, byTrunk, fromGateway, back, row: numberRow(NUM_JMP)}
    },
    then({onSms, onJmp, otherDomain, byTrunk, fromGateway, back, row}) {
        onSms.reasonCode == "notJmp"
        onJmp.errors == ""
        otherDomain.reasonCode == "notFound"
        byTrunk.reasonCode == "notFound"
        fromGateway.reasonCode == "voiceUnavailable"
        back.errors == ""
        !row.callsByEnumId
    }
})

feature("a JMP command's SIP account becomes the number's JMP trunk, the same trunk changed next time; only the owner lists commands", {
    when() {
        // the owner's own number, its texts through JMP (connected as in Settings, Chat)
        const bridgeId = xmpp(() => as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_MINE})).chatBridgeId
        const apply = (password, server) => sys(() => ec.service.sync().name(JMPS + "apply#SipAccount").parameters({chatBridgeId: bridgeId,
            username: "15550009103", password, server}).call()) || {}
        const first = apply("apple banana cherry", "jmp.example.auth.bandwidth.com:5008")
        const second = apply("delta echo foxtrot", "jmp2.example.auth.bandwidth.com:5008")
        ec.message.clearErrors()
        const trunk = sys(() => ec.entity.find("moqui.call.VoiceTrunk").condition("voiceTrunkId", second.voiceTrunkId).one())
        const notJmp = sys(() => ec.service.sync().name(JMPS + "apply#SipAccount").parameters({chatBridgeId: SMS, username: "1",
            password: "x", server: "h:1"}).call()) || {}
        ec.message.clearErrors()
        // the commands are the owner's: another user is refused, and with federation off the owner hears so
        const other = as(OTHER_USER, JMPS + "list#Commands", {chatBridgeId: bridgeId})
        const owner = as(OWNER, JMPS + "list#Commands", {chatBridgeId: bridgeId})
        const presets = admin(VOICE + "get#TrunkPresets").presetList || []
        const cleanup = () => sys(() => {
            ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", NUM_MINE).updateAll({voiceTrunkId: null})
            ec.entity.find("moqui.call.VoiceTrunk").condition("voiceTrunkId", second.voiceTrunkId).deleteAll()
        })
        cleanup()
        return {first, second, trunk, number: numberRow(NUM_MINE), notJmp, other, owner, jmp: presets.find((p) => p.providerProfileEnumId == "VppJmp")}
    },
    then({first, second, trunk, notJmp, other, owner, jmp}) {
        first.voiceTrunkId && second.voiceTrunkId == first.voiceTrunkId
        trunk.providerProfileEnumId == "VppJmp"
        trunk.host == "jmp2.example.auth.bandwidth.com" && Number(trunk.port) == 5008
        trunk.transportEnumId == "VtrUdp" && trunk.mediaEncryptionEnumId == "VmePlain"
        trunk.isRegister == "Y" && trunk.emergencyCapable == "N"
        trunk.ownPhoneNumber == NUM_MINE
        notJmp.reasonCode == "notJmp"
        other.reasonCode == "notMine"
        owner.reasonCode == "federationOff"
        jmp.transportEnumId == "VtrUdp" && jmp.mediaEncryptionEnumId == "VmePlain" && jmp.isRegister == "Y" && jmp.port == 5008
    }
})

feature("a trunk set up from a number's own account is that number's alone, and goes when the number is routed elsewhere", {
    when() {
        const bridgeId = xmpp(() => as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_MINE})).chatBridgeId
        const apply = () => sys(() => ec.service.sync().name(JMPS + "apply#SipAccount").parameters({chatBridgeId: bridgeId,
            username: "15550009103", password: "golf hotel india", server: "jmp.example.auth.bandwidth.com:5008"}).call()) || {}
        const trunkRow = (voiceTrunkId) => sys(() => ec.entity.find("moqui.call.VoiceTrunk").condition("voiceTrunkId", voiceTrunkId).one())
        // as the Numbers screen saves it, its texts' bridge with it
        const store = (routeId, voiceTrunkId) => admin(VOICE + "store#PhoneNumber", {phoneNumber: NUM_MINE, routeTypeEnumId: "PnrUser", routeId,
            voiceTrunkId, messagingBridgeId: bridgeId})
        const own = apply().voiceTrunkId
        // its number's call goes on past the number (no SIP engine runs here)
        const received = sys(() => ec.service.sync().name(VOICE + "receive#PhoneCall").parameters({voiceTrunkId: own, toNumber: NUM_MINE,
            fromNumber: "+15552229109", instanceId: "sms-jmp-spec-node"}).call()) || {}
        ec.message.clearErrors()
        const saved = store(OWNER, own)
        const kept = {number: numberRow(NUM_MINE).voiceTrunkId, trunk: !!trunkRow(own)}
        const moved = store(OTHER_USER, own)
        const after = {number: numberRow(NUM_MINE).voiceTrunkId, trunk: !!trunkRow(own)}
        // an administrator's JMP trunk of the number, at the account's host, keeps its settings and takes the new password
        const made = admin(VOICE + "store#VoiceTrunk", {name: "Our JMP line", host: "jmp.example.auth.bandwidth.com", port: 5008,
            providerProfileEnumId: "VppJmp", transportEnumId: "VtrUdp", mediaEncryptionEnumId: "VmePlain", isRegister: "Y",
            username: "15550009103", password: "an earlier one"}).voiceTrunkId
        store(OWNER, made)
        const again = apply().voiceTrunkId
        ec.message.clearErrors()
        const trunk = trunkRow(again)
        const password = JSON.parse(String(trunk.authJson)).password
        // routed elsewhere it stays the number's, and the administrator is told which it is
        ec.message.clearAll()
        const passed = store(OTHER_USER, made)
        const told = {messages: String(ec.message.messagesString || ""), number: numberRow(NUM_MINE).voiceTrunkId}
        ec.message.clearAll()
        store(OWNER, made)
        sys(() => {
            ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", NUM_MINE).updateAll({voiceTrunkId: null})
            ec.entity.find("moqui.call.VoiceTrunk").condition("voiceTrunkId", made).deleteAll()
        })
        return {own, received, saved, kept, moved, after, made, again, trunk, password, passed, told}
    },
    then({own, received, saved, kept, moved, after, made, again, trunk, password, passed, told}) {
        received.reasonCode == "voiceUnavailable"
        saved.errors == "" && saved.trunkCleared == false
        kept.number == own && kept.trunk
        moved.errors == "" && moved.trunkCleared == true
        !after.number && !after.trunk
        again == made
        trunk.name == "Our JMP line" && !trunk.ownPhoneNumber
        password == "golf hotel india"
        passed.errors == "" && told.number == made && told.messages.includes("Our JMP line")
    }
})

feature("a user's JMP number at a JID on another server: its password kept, never shown, and forgotten on disconnect", {
    when() {
        const elsewhere = (parameters) => as(OWNER, JMPS + "connect#MyJmpElsewhere", Object.assign({phoneNumber: NUM_MINE}, parameters))
        const badJid = elsewhere({jid: "not a jid", password: "pw-1"})
        const noPassword = elsewhere({jid: "person@example.org"})
        const badHost = elsewhere({jid: "person@example.org", password: "pw-1", host: "bad host!"})
        const notMine = as(OWNER, JMPS + "connect#MyJmpElsewhere", {phoneNumber: NUM_THEIRS, jid: "person@example.org", password: "pw-1"})
        const taken = as(OWNER, JMPS + "connect#MyJmpElsewhere", {phoneNumber: NUM_SMS, jid: "person@example.org", password: "pw-1"})
        const connected = elsewhere({jid: "Person@Example.org", password: "pw-1", host: "xmpp.example.org"})
        const bridge = connected.chatBridgeId ? bridgeRow(connected.chatBridgeId) : null
        const listed = as(OWNER, JMPS + "get#MyJmp")
        // the same JID again keeps the password kept; another JID needs its own
        const again = elsewhere({jid: "person@example.org"})
        const kept = JSON.parse(bridgeRow(connected.chatBridgeId).configJson)
        const otherJid = elsewhere({jid: "someone@example.org"})
        // its commands go on the account's session, which no node runs here
        const commands = as(OWNER, JMPS + "list#Commands", {chatBridgeId: connected.chatBridgeId})
        // through federation instead: the same bridge, its account forgotten; then elsewhere again
        const back = xmpp(() => as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_MINE}))
        const federated = bridgeRow(back.chatBridgeId)
        const elsewhereAgain = elsewhere({jid: "person@example.org", password: "pw-2"})
        // disconnecting forgets the password
        const done = as(OWNER, JMPS + "disconnect#MyJmp", {phoneNumber: NUM_MINE})
        const forgotten = JSON.parse(bridgeRow(connected.chatBridgeId).configJson)
        return {badJid, noPassword, badHost, notMine, taken, connected, bridge, listed, again, kept, otherJid, commands, back, federated,
            elsewhereAgain, done, forgotten}
    },
    then({badJid, noPassword, badHost, notMine, taken, connected, bridge, listed, again, kept, otherJid, commands, back, federated,
            elsewhereAgain, done, forgotten}) {
        badJid.reasonCode == "badJid"
        noPassword.reasonCode == "passwordRequired"
        badHost.reasonCode == "badHost"
        notMine.reasonCode == "notMine"
        taken.reasonCode == "numberTaken"
        connected.errors == ""
        bridge.adapterName == "sms-jmp-client" && bridge.ownerUserId == OWNER && bridge.typeEnumId == "CbtSms"
        JSON.parse(bridge.configJson).jid == "person@example.org"
        JSON.parse(bridge.configJson).host == "xmpp.example.org"
        JSON.parse(bridge.configJson).number == NUM_MINE
        listed.numberList.some((row) => row.phoneNumber == NUM_MINE && row.elsewhere && row.accountJid == "person@example.org")
        !JSON.stringify(listed).includes("pw-1")
        again.errors == "" && kept.password == "pw-1"
        otherJid.reasonCode == "passwordRequired"
        commands.reasonCode == "notConnected"
        back.chatBridgeId == connected.chatBridgeId
        federated.adapterName == "sms-jmp" && JSON.parse(federated.configJson).jid == null && JSON.parse(federated.configJson).password == null
        elsewhereAgain.chatBridgeId == connected.chatBridgeId
        done.errors == "" && forgotten.password == null && forgotten.jid == "person@example.org"
    }
})

feature("a number that goes to another person takes no JMP bridge along: the first one's ends, the next connects their own", {
    when() {
        const route = (routeId, parameters) => admin(VOICE + "store#PhoneNumber", Object.assign({phoneNumber: NUM_MINE, routeTypeEnumId: "PnrUser",
            routeId, messagingBridgeId: numberRow(NUM_MINE).messagingBridgeId, roomTextsEnabled: "N"}, parameters))
        const botRoom = (chatBridgeId) => sys(() => ec.service.sync().name(JMPS + "ensure#BotRoom").parameters({chatBridgeId}).call())
        const mappings = (chatBridgeId) => sys(() => ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatBridgeId", chatBridgeId)
            .condition("externalRoomId", "bot").condition("thruDate", null).count())
        const first = as(OWNER, JMPS + "connect#MyJmpElsewhere", {phoneNumber: NUM_MINE, jid: "person@example.org", password: "pw-1"}).chatBridgeId
        botRoom(first)
        // saved again for the same person: all as it was
        const same = route(OWNER)
        const kept = {number: numberRow(NUM_MINE).messagingBridgeId, statusId: bridgeRow(first).statusId, mappings: mappings(first)}
        ec.message.clearAll()
        const passed = route(OTHER_USER)
        const ended = {number: numberRow(NUM_MINE).messagingBridgeId, bridge: bridgeRow(first), mappings: mappings(first),
            told: String(ec.message.messagesString || "")}
        ec.message.clearAll()
        const next = xmpp(() => as(OTHER_USER, JMPS + "connect#MyJmp", {phoneNumber: NUM_MINE})).chatBridgeId
        const nextBridge = bridgeRow(next)
        // back to the first person, for the features after this
        route(OWNER)
        sys(() => {
            ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatBridgeId", next).deleteAll()
            ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", next).deleteAll()
        })
        return {first, same, kept, passed, ended, next, nextBridge}
    },
    then({first, same, kept, passed, ended, next, nextBridge}) {
        same.errors == "" && kept.number == first && kept.statusId != "CbsDisabled" && kept.mappings == 1
        passed.errors == ""
        !ended.number && ended.bridge.statusId == "CbsDisabled" && ended.mappings == 0
        JSON.parse(ended.bridge.configJson).password == null
        ended.told.includes("its next person connects theirs")
        next && next != first && nextBridge.ownerUserId == OTHER_USER
    }
})

feature("a person's own JMP bridge ends when an administrator has the number text through another; an ended one runs no commands", {
    when() {
        const store = (messagingBridgeId) => admin(VOICE + "store#PhoneNumber", {phoneNumber: NUM_MINE, routeTypeEnumId: "PnrUser", routeId: OWNER,
            messagingBridgeId, roomTextsEnabled: "N"})
        const own = as(OWNER, JMPS + "connect#MyJmpElsewhere", {phoneNumber: NUM_MINE, jid: "person@example.org", password: "pw-1"}).chatBridgeId
        ec.message.clearAll()
        const moved = store(SMS)
        const told = String(ec.message.messagesString || "")
        ec.message.clearAll()
        const out = {own, moved, told, number: numberRow(NUM_MINE).messagingBridgeId, bridge: bridgeRow(own),
            commands: as(OWNER, JMPS + "list#Commands", {chatBridgeId: own})}
        store("")
        return out
    },
    then({own, moved, told, number, bridge, commands}) {
        own && moved.errors == "" && number == SMS
        // the number stays with its person: they are not told of a next one
        told.includes("the number keeps its route") && !told.includes("next person")
        bridge.statusId == "CbsDisabled" && JSON.parse(bridge.configJson).password == null
        commands.reasonCode == "bridgeDisabled"
    }
})

feature("a JMP bridge an administrator set up for no one goes on with the number's next person, in a bot room of their own", {
    when() {
        const route = (routeId) => admin(VOICE + "store#PhoneNumber", {phoneNumber: NUM_JMP, messagingBridgeId: JMP, routeTypeEnumId: "PnrUser", routeId, roomTextsEnabled: "N"})
        const botRoom = () => sys(() => ec.service.sync().name(JMPS + "ensure#BotRoom").parameters({chatBridgeId: JMP}).call())
        const createdBy = (chatRoomId) => sys(() => ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", chatRoomId).one()).createdByUserId
        route(OWNER)
        const before = botRoom()
        const again = botRoom()
        const passed = route(OTHER_USER)
        const after = botRoom()
        const out = {before, again, passed, after, owners: [createdBy(before.chatRoomId), createdBy(after.chatRoomId)],
            number: numberRow(NUM_JMP).messagingBridgeId, statusId: bridgeRow(JMP).statusId}
        route(OWNER)
        return out
    },
    then({before, again, passed, after, owners, number, statusId}) {
        again.chatRoomId == before.chatRoomId
        passed.errors == ""
        number == JMP && statusId != "CbsDisabled"
        owners == [OWNER, OTHER_USER]
    }
})

feature("a person connects their own disconnected JMP number again; one an administrator disabled waits for the administrator", {
    when() {
        const connect = () => xmpp(() => as(OWNER, JMPS + "connect#MyJmp", {phoneNumber: NUM_MINE}))
        const setDisabled = (disabled) => admin("org.moqui.chat.ChatBridgeServices.store#Bridge", {chatBridgeId: numberRow(NUM_MINE).messagingBridgeId, disabled})
        connect()
        as(OWNER, JMPS + "disconnect#MyJmp", {phoneNumber: NUM_MINE})
        const again = connect()
        setDisabled("Y")
        const stopped = connect()
        const statusStopped = bridgeRow(again.chatBridgeId).statusId
        setDisabled("N")
        const enabled = connect()
        const statusEnabled = bridgeRow(again.chatBridgeId).statusId
        return {again, stopped, statusStopped, enabled, statusEnabled}
    },
    then({again, stopped, statusStopped, enabled, statusEnabled}) {
        again.errors == "" && again.chatBridgeId
        stopped.reasonCode == "disabledByAdmin" && statusStopped == "CbsDisabled"
        enabled.errors == "" && enabled.chatBridgeId == again.chatBridgeId && statusEnabled != "CbsDisabled"
    }
})

feature("an item as the bridge owner's own (ownerEcho) is refused unless the adapter sent it", {
    when() {
        // the SMS bridge's inbound token, so the item is what is checked
        const hash = sys(() => ec.service.sync().name("org.moqui.chat.ChatBridgeServices.check#BridgeToken").parameters({chatBridgeId: SMS,
            token: "sms-jmp-spec-token", hashOnly: true}).call()).tokenHash
        sys(() => ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", SMS).updateAll({inboundTokenHash: hash}))
        const ingest = (ownerEcho) => sys(() => ec.service.sync().name("org.moqui.chat.ChatBridgeServices.ingest#Event").parameters({chatBridgeId: SMS,
            transactionId: "sms-jmp-own-" + ownerEcho, token: "sms-jmp-spec-token", itemList: [{itemId: "1", type: "message", externalRoomId: NUM_SMS + "/+15552229101",
            externalEventId: "own-1", externalUserId: NUM_SMS, text: "from my phone", ownerEcho}]}).call()) || {}
        const echo = ingest(true)
        ec.message.clearErrors()
        const plain = ingest(false)
        ec.message.clearErrors()
        return {echo, plain}
    },
    then({echo, plain}) {
        echo.reasonCode == "localIdentity"
        plain.reasonCode != "localIdentity"
    }
})
