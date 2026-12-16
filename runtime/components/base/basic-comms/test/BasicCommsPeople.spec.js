// One person across networks (plans/archive/Comms-Messaging.md §11.1, §18.3 phase 22): org.moqui.chat.ChatPeopleServices, as
// Chat's transitions call them. A user's people come from their rooms (a direct room of two, a phone room of one number),
// their own merges, splits and names, and the contacts hook (test/service/.../PeopleTestServices.xml, named by
// chat@contact-service in test/MoquiConf.xml), asked only about their rooms' addresses; a person who is a user shows no
// number or address the hook gave; a contact naming an unknown user or one who blocked the viewer is left out whole;
// a typed address cannot probe what the hook knows; one user's changes are theirs alone; an automatic person's key stays
// when a message comes; the ways come best first (Moqui chat, then the network they wrote on, then SMS, then mail) and a
// blocked number is never best; the mail line of an outside person comes from the contact's address (find#DirectChatMail)
// with the hook asked once for both; with the hook's hour used, rename and merge wait. Across networks (plans/archive/Chat-Mesh.md
// §4.13, CM14): the mesh is a user's last way and never their best, whatever their presence; a radio's name and
// fingerprint show only with allowPeer and a shared direct room, a key never; a radio is told of only where it follows the
// room or allows radio to radio, and its way is usable only where it follows; a JID is a person of its own until the
// viewer merges it. A GroupMe direct conversation is its GroupMe user's person (ext:), the room its best way. A synced SIM
// thread of one number is that number's person (tel:) beside its SMS room, two ways; a sender that is no number is none.
// Nothing is sent, and no follow is made for anyone.
// Run: ./moq test basic-comms --spec BasicCommsPeople
const A = "CHAT_PEOPLE_SPEC_A"
const B = "CHAT_PEOPLE_SPEC_B"
const C = "CHAT_PEOPLE_SPEC_C"
// R blocked A; R's contact (the hook's) carries a number and an address of its own
const R = "CHAT_PEOPLE_SPEC_R"
const BLOCKER = "+15553334006"
const HIDDEN = "+15553334008"
const SMS = "CHAT_PEOPLE_SPEC_SMS"
const RCS = "CHAT_PEOPLE_SPEC_RCS"
const OURS = "+15553330001"
const OURS_RCS = "+15553330002"
const JANE = "+15553334001"
const PAT = "+15553334002"
const SAM = "+15553334003"
const GONE = "+15553334005"
const TYPED = "+15553334777"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
// a service as a user, with authorization off (the fixtures)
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
// a Chat transition as the user, as the page calls it: its JSON
function chat(userId, transition, parameters) {
    ec.user.internalLoginUser(username(userId))
    const str = ec.screen.makeTest().rootScreen("component://basic-comms/screen/BasicComms.xml")
        .render("Chat/" + transition, parameters || {}, transition === "people" || transition === "mailLines" ? null : "post")
    const output = String(str.output || "")
    ec.message.clearErrors()
    try { return JSON.parse(output) } catch (err) { return {unparsed: output.slice(0, 300)} }
}
function store(entityName, fields) {
    sys(() => {
        const value = ec.entity.makeValue(entityName)
        value.setFields(fields, true, null, null)
        value.createOrUpdate()
    })
}
function makeUser(userId, name) {
    store("moqui.security.UserAccount", {userId, username: username(userId), userFullName: name, emailAddress: userId.slice(-1).toLowerCase() + "@people-spec.example", disabled: "N"})
    sys(() => {
        if (ec.entity.find("moqui.security.UserGroup").condition("userGroupId", "BASIC_COMMS_USERS").count() == 0) return
        if (ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", "BASIC_COMMS_USERS").condition("userId", userId).count() > 0) return
        const member = ec.entity.makeValue("moqui.security.UserGroupMember")
        member.setFields({userGroupId: "BASIC_COMMS_USERS", userId, fromDate: ec.user.nowTimestamp}, true, null, null)
        member.create()
    })
}
function number(phoneNumber, bridgeId) {
    store("moqui.call.PhoneNumber", {phoneNumber, messagingBridgeId: bridgeId, routeTypeEnumId: "PnrUser", routeId: A})
    sys(() => {
        if (ec.entity.find("moqui.call.PhoneNumberUser").condition({phoneNumber, userId: A}).count() > 0) return
        const grant = ec.entity.makeValue("moqui.call.PhoneNumberUser")
        grant.setFields({phoneNumber, userId: A, fromDate: new Date(Date.now() - 60000)}, true, null, null)
        grant.create()
    })
}
const pairRoom = (ours, theirs) => sys(() => ec.service.sync().name("org.moqui.call.SmsServices.ensure#PairRoom")
    .parameters({ourNumber: ours, theirNumber: theirs}).call().chatRoomId)
const people = (userId) => chat(userId, "people")
const personOf = (out, chatRoomId) => (out.personList || []).find((person) => person.personKey === (out.roomPersonMap || {})[chatRoomId]) || null
const keys = (person) => (person ? person.addresses.map((one) => one.addressKey) : []).sort().join(" ")
const asked = () => String(ec.cache.getCache("moqui.test.people.asked").get(A) || "")
// the hook's answer kept for a user, forgotten so the next people ask the hook again
const forgetContacts = () => { for (const userId of [A, B, C, R]) ec.cache.getCache("moqui.chat.people.contacts").put(userId, "") }
// the hook's asks this hour for A (ChatPeople.js hookSlot)
const hourKey = () => A + ":" + Math.floor(Date.now() / 3600000)
const slots = () => Number(ec.cache.getCache("moqui.chat.people.hook.asked").get(hourKey()) || 0)
const rowsOf = (userId) => sys(() => Array.from(ec.entity.find("moqui.chat.ChatPersonAddress").condition("ownerUserId", userId).list()).map((row) => row.addressKey))
const rooms = {}

spec({
    stepwise: true,
    setupSpec() {
        makeUser(A, "People A")
        makeUser(B, "People B")
        makeUser(C, "People C")
        makeUser(R, "People R")
        // a run before this one left its rows and the hook's kept answer: each user's people start automatic
        sys(() => {
            for (const userId of [A, B, C, R]) {
                ec.entity.find("moqui.chat.ChatPersonAddress").condition("ownerUserId", userId).deleteAll()
                ec.entity.find("moqui.chat.ChatPerson").condition("ownerUserId", userId).deleteAll()
            }
        })
        forgetContacts()
        // R blocked A: R is to A as a user that does not exist, save the room R made with A
        store("moqui.chat.ChatUserBlock", {userId: R, blockedUserId: A, blockedDate: new Date()})
        store("moqui.chat.ChatBridge", {chatBridgeId: SMS, typeEnumId: "CbtSms", adapterName: "sms", name: "People spec texts", statusId: "CbsConnected",
            configJson: JSON.stringify({apiKey: "spec", apiBaseUrl: "http://127.0.0.1:9"})})
        store("moqui.chat.ChatBridge", {chatBridgeId: RCS, typeEnumId: "CbtRcs", adapterName: "rcs-twilio", name: "People spec RCS", statusId: "CbsConnected",
            configJson: JSON.stringify({accountSid: "spec", apiBaseUrl: "http://127.0.0.1:9"})})
        number(OURS, SMS)
        number(OURS_RCS, RCS)
        rooms.withB = as(A, "org.moqui.chat.ChatServices.create#Room", {roomTypeEnumId: "direct", memberUserIdList: [B]}).chatRoomId
        rooms.withC = as(A, "org.moqui.chat.ChatServices.create#Room", {roomTypeEnumId: "direct", memberUserIdList: [C]}).chatRoomId
        rooms.jane = pairRoom(OURS, JANE)
        rooms.pat = pairRoom(OURS, PAT)
        rooms.sam = pairRoom(OURS, SAM)
        rooms.samRcs = pairRoom(OURS_RCS, SAM)
        rooms.gone = pairRoom(OURS, GONE)
        rooms.blocker = pairRoom(OURS, BLOCKER)
        rooms.withR = as(R, "org.moqui.chat.ChatServices.create#Room", {roomTypeEnumId: "direct", memberUserIdList: [A]}).chatRoomId
        // Sam last wrote on RCS: a message from the other side (no local sender)
        sys(() => {
            const room = ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", rooms.samRcs).one()
            const seq = Number(room.lastEventSeq || 0) + 1
            store("moqui.chat.ChatEvent", {chatRoomId: rooms.samRcs, eventSeq: seq, eventTypeEnumId: "CetMessage", senderUserId: null,
                sentDate: new Date(Date.now() - 60000), bodyText: "From Sam on RCS"})
            room.setFields({lastEventSeq: seq, lastEventDate: new Date(Date.now() - 60000), lastMessageSeq: seq}, true, null, null)
            room.update()
        })
    },
    cleanupSpec() {
        ec.user.internalLoginUser(username(A))
        try { sys(() => ec.resource.script("component://framework/service/org/moqui/call/CallHandling.js").execute("unblockNumber", {phoneNumber: "+15553334009"})) } catch (err) { ec.logger.warn("unblock: " + err) }
        ec.message.clearErrors()
        clearMesh()
        clearGroupMe()
        clearSim()
    }
})

feature("each kind of room is a person; the contacts hook names an outside number and brings its address; a hook's link to a user groups them", {
    when() { return {out: people(A), hooked: asked()} },
    then({out, hooked}) {
        Array.isArray(out.personList)
        // the direct room and Pat's phone room are B (the hook's contact holds Pat's number and user B)
        personOf(out, rooms.withB).personKey == personOf(out, rooms.pat).personKey
        personOf(out, rooms.withB).userId == B
        personOf(out, rooms.withB).name == "People B"
        personOf(out, rooms.withB).nameFrom == "user"
        // a user's person shows only my own rooms' addresses: not the contact's other number or mail address
        keys(personOf(out, rooms.withB)) == ["tel:" + PAT, "user:" + B].sort().join(" ")
        personOf(out, rooms.withB).best.kind == "room"
        personOf(out, rooms.withB).best.chatRoomId == rooms.withB
        // Jane: an outside contact, with its other number and its address
        personOf(out, rooms.jane).name == "Jane Contact"
        personOf(out, rooms.jane).nameFrom == "contact"
        personOf(out, rooms.jane).contactUrl == "/qapps/spec/Contact?partyId=SPEC_JANE"
        keys(personOf(out, rooms.jane)) == ["email:jane.contact@people-spec.example", "tel:" + JANE, "tel:+15553334009"].sort().join(" ")
        personOf(out, rooms.jane).best.chatRoomId == rooms.jane
        personOf(out, rooms.jane).ways.some((way) => way.kind == "mail" && way.address == "jane.contact@people-spec.example" && way.url.includes("/Inbox/Compose?to="))
        // a new text to the contact's other number, from my numbers
        personOf(out, rooms.jane).ways.some((way) => way.kind == "text" && way.number == "+15553334009" && way.fromNumber == OURS)
        // Sam: SMS and RCS rooms, one person; the best is RCS, where Sam wrote last
        personOf(out, rooms.sam).personKey == personOf(out, rooms.samRcs).personKey
        personOf(out, rooms.sam).best.chatRoomId == rooms.samRcs
        personOf(out, rooms.sam).best.network == "rcs"
        // a contact naming an unknown user is left out whole: Gone's number is a person alone, no user, name or other address
        personOf(out, rooms.gone).userId == null
        keys(personOf(out, rooms.gone)) == "tel:" + GONE
        personOf(out, rooms.gone).name == null
        // the same for a contact naming R, who blocked A: no name from the hook, none of its addresses, no new chat with R
        keys(personOf(out, rooms.blocker)) == "tel:" + BLOCKER
        personOf(out, rooms.blocker).name == null
        !personOf(out, rooms.blocker).ways.some((way) => way.kind == "direct")
        // the room R made with A stays, as R's, with no new chat offered and no nudge (reachable false)
        personOf(out, rooms.withR).personKey != personOf(out, rooms.blocker).personKey
        personOf(out, rooms.withR).reachable == false
        // the hook was asked about the rooms' numbers
        hooked.includes("tel:" + JANE) && hooked.includes("tel:" + SAM)
    }
})

feature("merge: a typed number joins a person and never reaches the hook; the person is edited; another user sees none of it", {
    when() {
        const before = people(A)
        const sam = personOf(before, rooms.sam)
        const merged = chat(A, "mergePeople", {personKeys: sam.personKey, addressKeys: "tel:" + TYPED})
        const after = people(A)
        return {merged, after, hooked: asked(), other: people(C)}
    },
    then({merged, after, hooked, other}) {
        merged.reasonCode == null
        merged.personKey.startsWith("p:")
        personOf(after, rooms.sam).personKey == merged.personKey
        personOf(after, rooms.sam).edited
        keys(personOf(after, rooms.sam)).includes("tel:" + TYPED)
        !hooked.includes(TYPED)
        // A's rows are not C's: C's one person is A, automatic, with nothing A typed
        Array.isArray(other.personList)
        other.personList.length == 1
        other.personList[0].userId == A
        !other.personList[0].edited
        !other.personList.some((person) => keys(person).includes(TYPED))
    }
})

feature("merge refuses an address not mine to name, a bad number, two users, the 21st address, a user who blocked me, and a number not shown to me for a user", {
    when() {
        const out = people(A)
        const sam = personOf(out, rooms.sam).personKey
        const bob = personOf(out, rooms.withB).personKey
        return {
            ext: chat(A, "mergePeople", {personKeys: sam, addressKeys: "ext:XA_NOT_MINE"}),
            bad: chat(A, "mergePeople", {personKeys: sam, addressKeys: "tel:12"}),
            twoUsers: chat(A, "mergePeople", {addressKeys: "user:" + B + ",user:" + C}),
            many: chat(A, "mergePeople", {personKeys: sam, addressKeys: Array.from({length: 20}, (_, i) => "tel:+1555333" + String(5000 + i)).join(",")}),
            blocker: chat(A, "mergePeople", {personKeys: sam, addressKeys: "user:" + R}),
            // B's contact has HIDDEN, which A is not shown: typing it neither finds B nor joins B to it
            hidden: chat(A, "mergePeople", {personKeys: bob, addressKeys: "tel:" + HIDDEN}),
            rows: rowsOf(A),
        }
    },
    then({ext, bad, twoUsers, many, blocker, hidden, rows}) {
        ext.reasonCode == "notYourRoom"
        bad.reasonCode == "badAddress"
        twoUsers.reasonCode == "twoUsers"
        many.reasonCode == "tooManyAddresses"
        blocker.reasonCode == "userNotFound"
        hidden.reasonCode == "notShown"
        !rows.includes("tel:" + HIDDEN)
    }
})

feature("a typed number only B's contact knows joins an outside person alone, never B", {
    when() {
        const before = people(A)
        const merged = chat(A, "mergePeople", {personKeys: personOf(before, rooms.gone).personKey, addressKeys: "tel:" + HIDDEN})
        return {merged, after: people(A)}
    },
    then({merged, after}) {
        merged.personKey.startsWith("p:")
        keys(personOf(after, rooms.gone)) == ["tel:" + GONE, "tel:" + HIDDEN].sort().join(" ")
        personOf(after, rooms.gone).userId == null
        personOf(after, rooms.withB).personKey != personOf(after, rooms.gone).personKey
    }
})

feature("an automatic person's key stays when a new message comes in another of their rooms, so Rename still finds it", {
    when() {
        const before = personOf(people(A), rooms.jane).personKey
        // a newer message in Jane's room
        sys(() => {
            const room = ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", rooms.jane).one()
            room.setFields({lastEventDate: new Date(), lastMessageDate: new Date()}, true, null, null)
            room.update()
        })
        const after = personOf(people(A), rooms.jane).personKey
        return {before, after, renamed: chat(A, "renamePerson", {personKey: before, displayName: "Jane at home"}), named: people(A)}
    },
    then({before, after, renamed, named}) {
        before.startsWith("a:")
        after == before
        renamed.personKey.startsWith("p:")
        personOf(named, rooms.jane).name == "Jane at home"
        // the rows are what A was shown: the contact's address and other number too
        keys(personOf(named, rooms.jane)).includes("email:jane.contact@people-spec.example")
    }
})

feature("separate, rename and reset: Pat's number out of B, named, then automatic again", {
    when() {
        const separated = chat(A, "separatePerson", {addressKey: "tel:" + PAT})
        const apart = people(A)
        const renamed = chat(A, "renamePerson", {personKey: personOf(apart, rooms.pat).personKey, displayName: "Pat at the desk"})
        const named = people(A)
        const reset = chat(A, "resetPerson", {personKey: personOf(named, rooms.pat).personKey})
        return {separated, apart, renamed, named, reset, again: people(A)}
    },
    then({separated, apart, named, reset, again}) {
        separated.personKey.startsWith("p:")
        personOf(apart, rooms.pat).personKey != personOf(apart, rooms.withB).personKey
        personOf(apart, rooms.pat).userId == null
        // separated by the user: the contact does not join it back, nor name it
        personOf(apart, rooms.pat).nameFrom == null
        personOf(named, rooms.pat).name == "Pat at the desk"
        personOf(named, rooms.pat).nameFrom == "mine"
        reset.reasonCode == null
        personOf(again, rooms.pat).personKey == personOf(again, rooms.withB).personKey
    }
})

feature("a number on my Blocked list is a way marked blocked, never the best", {
    when() {
        ec.user.internalLoginUser(username(A))
        sys(() => ec.resource.script("component://framework/service/org/moqui/call/CallHandling.js").execute("blockNumber", {phoneNumber: "+15553334009"}))
        ec.message.clearErrors()
        return {out: people(A)}
    },
    then({out}) {
        const jane = personOf(out, rooms.jane)
        jane.ways.find((way) => way.kind == "text" && way.number == "+15553334009").blocked
        !jane.best.blocked
        jane.best.chatRoomId == rooms.jane
    }
})

feature("the mail line of an outside person: the contact's address gives their phone room a line; a user's contact address does not", {
    when() {
        store("moqui.basic.email.EmailAccount", {emailAccountId: "PEOPLE_SPEC_MINE", ownerUserId: A, accountKindEnumId: "EakHosted",
            emailAddress: "people_spec_mine@people-spec.example", accountName: "People spec", statusId: "EasActive"})
        store("moqui.basic.email.EmailFolder", {emailFolderId: "PEOPLE_SPEC_MINE_IN", emailAccountId: "PEOPLE_SPEC_MINE", folderName: "Inbox", folderPath: "INBOX",
            folderKindEnumId: "EfkInbox", subscribed: "Y"})
        const at = new Date(Date.now() - 3600000)
        for (const [id, from] of [["PEOPLE_SPEC_M_JANE", "Jane.Contact@people-spec.example"], ["PEOPLE_SPEC_M_PAT", "pat.private@people-spec.example"]]) {
            store("moqui.basic.email.EmailMessage", {emailMessageId: id, rootEmailMessageId: id, emailAccountId: "PEOPLE_SPEC_MINE", emailFolderId: "PEOPLE_SPEC_MINE_IN",
                statusId: "ES_RECEIVED", messageDate: at, receivedDate: at, isRead: "N", subject: id, fromAddress: from})
        }
        return {lines: chat(A, "mailLines").mailList || []}
    },
    then({lines}) {
        lines.some((line) => line.chatRoomId == rooms.jane && line.subject == "PEOPLE_SPEC_M_JANE" && line.userId == null)
        // B's contact address (the hook's) is not B's to be credited with: only their account's and the ones I link
        !lines.some((line) => line.subject == "PEOPLE_SPEC_M_PAT")
    }
})

feature("the room list asks the hook once for the people and the mail lines; with the hour's asks used, the people say so and rename and merge wait", {
    when() {
        forgetContacts()
        const before = slots()
        people(A)
        chat(A, "mailLines")
        const spent = slots() - before
        // the hour's asks used, and no kept answer
        forgetContacts()
        ec.cache.getCache("moqui.chat.people.hook.asked").put(hourKey(), 60)
        const away = people(A)
        const rename = chat(A, "renamePerson", {personKey: personOf(away, rooms.sam).personKey, displayName: "Sam again"})
        const merge = chat(A, "mergePeople", {personKeys: personOf(away, rooms.sam).personKey, addressKeys: "tel:+15553334888"})
        ec.cache.getCache("moqui.chat.people.hook.asked").put(hourKey(), 0)
        return {spent, away, rename, merge}
    },
    then({spent, away, rename, merge}) {
        spent == 1
        away.contactsSkipped == true
        // Sam was changed by the merge above (a person with rows): its rename needs no contacts; a merge does
        rename.personKey == personOf(away, rooms.sam).personKey
        merge.reasonCode == "contactsUnavailable"
    }
})

feature("with the hook's asks used, an automatic person's rename waits too", {
    when() {
        forgetContacts()
        ec.cache.getCache("moqui.chat.people.hook.asked").put(hourKey(), 60)
        const away = people(A)
        const rename = chat(A, "renamePerson", {personKey: personOf(away, rooms.blocker).personKey, displayName: "Somebody"})
        ec.cache.getCache("moqui.chat.people.hook.asked").put(hourKey(), 0)
        return {rename}
    },
    then({rename}) {
        rename.reasonCode == "contactsUnavailable"
    }
})

// ---- People across networks (plans/archive/Chat-Mesh.md §4.13, CM14): radios and JIDs ----
// M's radio follows M's direct room with A (M's own choice) and allows nothing else; P's allows radio to radio (allowPeer)
// and follows nothing; Q's allows it too, but A shares no direct room with Q; R (who blocked A) allows it; A's own radio
// allows nothing and follows nothing. The server's radio is a MeshRadio row written connected (no radio is opened:
// `moqui test` runs no bridge worker). Keys are made for the spec, never a real radio's.
const M = "CHAT_PEOPLE_SPEC_M"
const P = "CHAT_PEOPLE_SPEC_P"
const Q = "CHAT_PEOPLE_SPEC_Q"
const MESH = "CHAT_PEOPLE_SPEC_MESH"
const keyOf = prefix => prefix + "0".repeat(64 - prefix.length)
const RADIO_KEYS = {
    [M]: keyOf("d1e2f3a4b5c6"),
    [P]: keyOf("d2e3f4a5b6c7"),
    [Q]: keyOf("d3e4f5a6b7c8"),
    [A]: keyOf("d4e5f6a7b8c9"),
    [R]: keyOf("d5e6f7a8b9c0")
}
const ALLOW_PEER = [P, Q, R]
const fingerprintOf = key => key.slice(0, 16).match(/.{4}/g).join(" ")
const M_NUMBER = "+15553334101"
const Q_NUMBER = "+15553334102"
const LOCAL_JID = username(A) + "@people-spec.local"
// a JID whose local part is M's username, and the same name on another server: neither is M
const JID_ONE = username(M) + "@remote.example"
const JID_TWO = username(M) + "@other.example"
// M's last heartbeat, minutes ago (0: present): it never changes the order
const presence = (userId, minutesAgo) => {
    const at = new Date(Date.now() - minutesAgo * 60000)
    store("moqui.security.UserStatus", {userId, statusEnumId: "UpsOnline", lastSeenDate: at, lastActiveDate: at})
}
const radioStatus = statusId => {
    store("moqui.chat.MeshRadio", {
        meshRadioId: MESH,
        chatBridgeId: MESH,
        networkEnumId: "MnMeshCore",
        connectionKind: "serial",
        serialPath: "/dev/people-spec"
    })
    // what its node wrote of it: its running state (MeshRadioState)
    store("moqui.chat.MeshRadioState", {meshRadioId: MESH, statusId})
}
const quietM = until =>
    sys(() =>
        ec.entity
            .find("moqui.chat.MeshFollow")
            .condition({chatBridgeId: MESH, externalKey: RADIO_KEYS[M]})
            .updateAll({quietUntil: until})
    )
const meshWay = person => (person ? person.ways.find(way => way.kind == "mesh") : null) || null
function clearMesh() {
    sys(() => {
        ec.entity.find("moqui.chat.MeshFollow").condition("chatBridgeId", MESH).deleteAll()
        ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatBridgeId", MESH).deleteAll()
        ec.entity.find("moqui.chat.ChatAddress").condition("externalKey", "in", Object.values(RADIO_KEYS)).deleteAll()
        ec.entity.find("moqui.chat.MeshRadioState").condition("meshRadioId", MESH).deleteAll()
        ec.entity.find("moqui.chat.MeshRadio").condition("meshRadioId", MESH).deleteAll()
        ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", MESH).deleteAll()
    })
}

feature("a user's mesh way is listed last and never the best: presence never decides the order", {
    when() {
        clearMesh()
        store("moqui.chat.ChatBridge", {
            chatBridgeId: MESH,
            typeEnumId: "CbtMeshCore",
            adapterName: "meshcore",
            name: "People spec radio",
            statusId: "CbsConnected"
        })
        radioStatus("MrsConnected")
        for (const userId of [M, P, Q]) makeUser(userId, "People " + userId.slice(-1))
        for (const [userId, key] of Object.entries(RADIO_KEYS)) {
            store("moqui.chat.ChatAddress", {
                chatAddressId: "CHAT_PEOPLE_SPEC_RADIO_" + userId.slice(-1),
                userId,
                networkEnumId: "MnMeshCore",
                externalKey: key,
                addressName: "Radio " + userId.slice(-1),
                fingerprint: fingerprintOf(key),
                chatBridgeId: MESH,
                linkedDate: new Date(),
                allowPeer: ALLOW_PEER.includes(userId) ? "Y" : "N"
            })
        }
        rooms.withM = as(A, "org.moqui.chat.ChatServices.create#Room", {
            roomTypeEnumId: "direct",
            memberUserIdList: [M]
        }).chatRoomId
        rooms.withP = as(A, "org.moqui.chat.ChatServices.create#Room", {
            roomTypeEnumId: "direct",
            memberUserIdList: [P]
        }).chatRoomId
        rooms.mNumber = pairRoom(OURS, M_NUMBER)
        rooms.qNumber = pairRoom(OURS, Q_NUMBER)
        // M's radio follows our room, as M's `to` from the radio would
        const follow =
            sys(() =>
                ec.service
                    .sync()
                    .name("org.moqui.chat.MeshServices.store#Follow")
                    .parameters({chatBridgeId: MESH, externalKey: RADIO_KEYS[M], chatRoomId: rooms.withM})
                    .call()
            ) || {}
        presence(M, 0)
        const present = personOf(people(A), rooms.withM)
        // no heartbeat for two hours: the order is the same (presence would tell who is invisible or away)
        presence(M, 120)
        const absent = personOf(people(A), rooms.withM)
        // M's radio in its quiet time: listed, not usable, not the best
        quietM(new Date(Date.now() + 3600000))
        const quiet = personOf(people(A), rooms.withM)
        const quietOpen = chat(A, "meshWay", {chatRoomId: rooms.withM})
        quietM(null)
        // M's number (an SMS room on a connected bridge) is M by A's own merge: it reaches M now
        const merged = chat(A, "mergePeople", {personKeys: present.personKey, addressKeys: "tel:" + M_NUMBER})
        const texting = personOf(people(A), rooms.withM)
        // the number apart again, and the server's radio down: not usable, not the best, and refused when chosen
        chat(A, "separatePerson", {addressKey: "tel:" + M_NUMBER})
        radioStatus("MrsNotConnected")
        const down = personOf(people(A), rooms.withM)
        const downOpen = chat(A, "meshWay", {chatRoomId: rooms.withM})
        radioStatus("MrsConnected")
        presence(M, 0)
        return {follow, present, absent, quiet, quietOpen, merged, texting, down, downOpen}
    },
    then({follow, present, absent, quiet, quietOpen, merged, texting, down, downOpen}) {
        follow.reasonCode == null
        // present in chat: Moqui chat first, the mesh last, followed and usable
        present.best.network == "moqui"
        present.ways[present.ways.length - 1].kind == "mesh"
        meshWay(present).followed && meshWay(present).chatRoomId == rooms.withM && meshWay(present).reasonCode == null
        present.meshReachable
        // two hours without a heartbeat: Moqui chat still the best, the mesh still last and usable
        absent.best.network == "moqui"
        absent.ways[absent.ways.length - 1].kind == "mesh" && !absent.ways[absent.ways.length - 1].best
        absent.meshReachable
        // quiet: listed, not usable, never the best; refused when chosen
        meshWay(quiet).reasonCode == "quiet" && quiet.best.kind != "mesh" && !quiet.meshReachable
        quietOpen.reasonCode == "quiet"
        // with a connected SMS room of M's too: the mesh still last
        merged.reasonCode == null
        texting.best.kind != "mesh"
        texting.ways[texting.ways.length - 1].kind == "mesh"
        texting.ways.some(way => way.kind == "room" && way.chatRoomId == rooms.mNumber)
        // the radio not connected: listed, not usable, not the best, refused at the click
        meshWay(down).reasonCode == "notConnected"
        down.best.kind != "mesh"
        downOpen.reasonCode == "notConnected"
    }
})

feature(
    "a radio is told of only where it follows our room or allows radio to radio; its name only with allowPeer; never a key; a way not followed makes no follow",
    {
        when() {
            const before = people(A)
            // Q is a person of A's only by A's merge with Q's number: no direct room
            const mergedQ = chat(A, "mergePeople", {
                personKeys: personOf(before, rooms.qNumber).personKey,
                addressKeys: "user:" + Q
            })
            const out = people(A)
            // as the screen calls it, and the service, for its message
            const opened = chat(A, "meshWay", {chatRoomId: rooms.withP})
            const told = as(A, "org.moqui.chat.ChatPeopleServices.open#MeshWay", {chatRoomId: rooms.withP})
            const after = personOf(people(A), rooms.withP)
            const again = chat(A, "meshWay", {chatRoomId: rooms.withM})
            // M sees A: A's radio allows nothing and follows nothing
            const mView = people(M)
            const refused = chat(M, "meshWay", {chatRoomId: rooms.withM})
            const pFollows = sys(() =>
                ec.entity
                    .find("moqui.chat.MeshFollow")
                    .condition({chatAddressId: "CHAT_PEOPLE_SPEC_RADIO_P", chatRoomId: rooms.withP})
                    .condition("thruDate", null)
                    .count()
            )
            return {mergedQ, out, opened, told, after, again, mView, refused, pFollows}
        },
        then({mergedQ, out, opened, told, after, again, mView, refused, pFollows}) {
            // no key is ever in People
            !Object.values(RADIO_KEYS).some(key => (JSON.stringify(out) + JSON.stringify(mView)).includes(key))
            // M's radio follows our room but allows nothing else: listed, with no name or fingerprint
            personOf(out, rooms.withM).radios.length == 0
            meshWay(personOf(out, rooms.withM)).radioName == null && meshWay(personOf(out, rooms.withM)).fingerprint == null
            !JSON.stringify(out).includes(fingerprintOf(RADIO_KEYS[M]))
            // P allows radio to radio and shares our room: its name and fingerprint; P's radio does not follow it: notFollowed
            personOf(out, rooms.withP).radios.length == 1
            personOf(out, rooms.withP).radios[0].name == "Radio P" && personOf(out, rooms.withP).radios[0].network == "meshcore"
            personOf(out, rooms.withP).radios[0].fingerprint == fingerprintOf(RADIO_KEYS[P])
            meshWay(personOf(out, rooms.withP)).followed == false && meshWay(personOf(out, rooms.withP)).reasonCode == "notFollowed"
            personOf(out, rooms.withP).best.kind != "mesh" && !personOf(out, rooms.withP).meshReachable
            // Q allows it too, but we share no direct room: no radio, no mesh way
            mergedQ.reasonCode == null
            personOf(out, rooms.qNumber).userId == Q
            personOf(out, rooms.qNumber).radios.length == 0 &&
                meshWay(personOf(out, rooms.qNumber)) == null &&
                !personOf(out, rooms.qNumber).meshReachable
            // R blocked A: R's radio, though it allows radio to radio, is not told of
            meshWay(personOf(out, rooms.withR)) == null
            personOf(out, rooms.withR).radios.length == 0 && !personOf(out, rooms.withR).meshReachable
            !JSON.stringify(out).includes(fingerprintOf(RADIO_KEYS[R]))
            // choosing P's mesh way makes no follow (allowPeer is radio to radio only): it says P must follow it
            opened.reasonCode == "notFollowed" && opened.chatRoomId == null
            told.reasonCode == "notFollowed" && told.errors.includes("They can follow it from their radio")
            pFollows == 0
            meshWay(after).followed == false && meshWay(after).reasonCode == "notFollowed"
            // M's radio follows our room by M's own choice: the way opens it
            again.chatRoomId == rooms.withM && again.followed
            // A's radio neither follows our room nor allows radio to radio: M is not told A has one, even by refusal
            personOf(mView, rooms.withM).userId == A && personOf(mView, rooms.withM).radios.length == 0
            meshWay(personOf(mView, rooms.withM)) == null && !personOf(mView, rooms.withM).meshReachable
            !JSON.stringify(mView).includes(fingerprintOf(RADIO_KEYS[A]))
            refused.reasonCode == "notOnMesh"
        }
    }
)

feature("a JID is a person of its own, from my own conversation with it: never joined to a user or another JID by its name", {
    when() {
        setConf("xmpp-server@domain", "people-spec.local")
        const remote = jid =>
            sys(() =>
                ec.service
                    .sync()
                    .name("org.moqui.chat.XmppServices.ensure#RemoteRoom")
                    .parameters({userId: A, localJid: LOCAL_JID, remoteJid: jid})
                    .call()
            ).chatRoomId
        rooms.jidOne = remote(JID_ONE)
        rooms.jidTwo = remote(JID_TWO)
        const out = people(A)
        const typed = chat(A, "mergePeople", {
            personKeys: personOf(out, rooms.jidOne).personKey,
            addressKeys: "xmpp:somebody@remote.example"
        })
        const merged = chat(A, "mergePeople", {
            personKeys: [personOf(out, rooms.jidOne).personKey, personOf(out, rooms.withM).personKey].join(",")
        })
        const after = people(A)
        setConf("xmpp-server@domain", null)
        clearMesh()
        return {out, typed, merged, after}
    },
    then({out, typed, merged, after}) {
        keys(personOf(out, rooms.jidOne)) == "xmpp:" + JID_ONE
        personOf(out, rooms.jidOne).userId == null
        personOf(out, rooms.jidOne).ways[0].network == "xmpp" && personOf(out, rooms.jidOne).ways[0].chatRoomId == rooms.jidOne
        personOf(out, rooms.jidOne).personKey != personOf(out, rooms.jidTwo).personKey
        personOf(out, rooms.jidOne).personKey != personOf(out, rooms.withM).personKey
        // a JID not of my conversations is not mine to name
        typed.reasonCode == "notYourRoom"
        // my own merge joins it to M
        merged.reasonCode == null
        personOf(after, rooms.jidOne).personKey == personOf(after, rooms.withM).personKey
        keys(personOf(after, rooms.jidOne)).includes("xmpp:" + JID_ONE)
    }
})

// ---- A GroupMe direct conversation (phase 22, ChatPeople.js roomsOf): the room its adapter makes, mapped dm:<their GroupMe
// id>, is the person of that bridge's ChatExternalUser, keyed ext:<chatExternalUserId>, named by GroupMe's name ----
const GROUPME = "CHAT_PEOPLE_SPEC_GROUPME"
const GROUPME_USER = "CHAT_PEOPLE_SPEC_GM_LEE"
function clearGroupMe() {
    sys(() => {
        const mapped = Array.from(ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatBridgeId", GROUPME).list()).map(
            row => row.chatRoomId
        )
        if (mapped.length)
            ec.entity.find("moqui.chat.ChatRoomMember").condition("chatRoomId", "in", mapped).updateAll({leftDate: new Date()})
        ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatBridgeId", GROUPME).deleteAll()
        ec.entity.find("moqui.chat.ChatExternalUser").condition("chatBridgeId", GROUPME).deleteAll()
        ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", GROUPME).deleteAll()
    })
}

feature(
    "a GroupMe direct conversation is the person of its bridge's GroupMe user: one person, an ext: address with GroupMe's name, the room its best way",
    {
        when() {
            clearGroupMe()
            store("moqui.chat.ChatBridge", {
                chatBridgeId: GROUPME,
                typeEnumId: "CbtGroupMe",
                adapterName: "groupme",
                name: "People spec GroupMe",
                statusId: "CbsConnected",
                ownerUserId: A,
                configJson: JSON.stringify({ownerUserId: A})
            })
            const made =
                sys(() =>
                    ec.service
                        .sync()
                        .name("org.moqui.chat.GroupMeServices.ensure#Room")
                        .parameters({chatBridgeId: GROUPME, externalRoomId: "dm:7700123", kind: "direct", name: "Lee"})
                        .call()
                ) || {}
            store("moqui.chat.ChatExternalUser", {
                chatExternalUserId: GROUPME_USER,
                chatBridgeId: GROUPME,
                externalUserId: "7700123",
                displayName: "Lee on GroupMe"
            })
            const creator = sys(() => ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", made.chatRoomId).one().createdByUserId)
            return {made, creator, out: people(A)}
        },
        then({made, creator, out}) {
            made.created
            creator == A
            const lee = personOf(out, made.chatRoomId)
            lee != null
            keys(lee) == "ext:" + GROUPME_USER
            lee.addresses[0].label == "Lee on GroupMe" && lee.addresses[0].network == "groupme"
            lee.userId == null
            lee.best.chatRoomId == made.chatRoomId && lee.best.network == "groupme"
            // one person for it: no other person holds the room or the key
            out.personList.filter(person => keys(person).includes("ext:" + GROUPME_USER)).length == 1
        }
    }
)

// ---- A synced SIM thread (plans/archive/Comms-Messaging2.md §2, ChatPeople.js roomsOf): the room Sim.js makes, mapped by the other
// number alone in E.164, is that number's person (tel:), with the provider's SMS room of the same number a second way; a
// sender that is no number (x:) is no person ----
const SIM = "CHAT_PEOPLE_SPEC_SIM"
function clearSim() {
    sys(() => {
        const mapped = Array.from(ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatBridgeId", SIM).list()).map(row => row.chatRoomId)
        if (mapped.length)
            ec.entity.find("moqui.chat.ChatRoomMember").condition("chatRoomId", "in", mapped).updateAll({leftDate: new Date()})
        ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatBridgeId", SIM).deleteAll()
        ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", SIM).deleteAll()
    })
}
const simRoom = externalRoomId =>
    sys(() => ec.service.sync().name("org.moqui.chat.SimServices.ensure#Room").parameters({chatBridgeId: SIM, externalRoomId}).call()) || {}

feature("a synced SIM thread of one number is that number's person beside its SMS room, two ways; a sender that is no number is no person", {
    when() {
        clearSim()
        store("moqui.chat.ChatBridge", {chatBridgeId: SIM, typeEnumId: "CbtSim", adapterName: "sim", name: "People spec phone", statusId: "CbsConnected",
            ownerUserId: A, deviceInstallId: "0123456789abcdef0123456789abcdef"})
        const thread = simRoom(JANE)
        const sender = simRoom("x:amazon")
        return {thread, sender, out: people(A)}
    },
    then({thread, sender, out}) {
        thread.created && sender.created
        const jane = personOf(out, thread.chatRoomId)
        jane != null
        jane.personKey == personOf(out, rooms.jane).personKey
        keys(jane).includes("tel:" + JANE)
        // two ways: the SIM thread, with no number of ours, and the provider's SMS room from OURS
        jane.ways.some((way) => way.kind == "room" && way.network == "sim" && way.chatRoomId == thread.chatRoomId && way.number == JANE && way.fromNumber == null)
        jane.ways.some((way) => way.kind == "room" && way.network == "sms" && way.chatRoomId == rooms.jane && way.fromNumber == OURS)
        personOf(out, sender.chatRoomId) == null
    }
})
