// Remote XMPP users in chat (federation, C3b; XmppFederation.js; plans/archive/JMP-Chat.md §4.2, J2c): a message from another server
// reaches a user only as their CHAT_XMPP_REMOTE choice takes it (contacts by default, anyone, nobody) and never from a
// blocked JID or domain, and lands in one conversation with its sender (a CrtExternal room mapped on XMPP_FEDERATION); a
// receipt marks the delivery it answers; subscriptions follow RFC 6121 (presence in only from a contact the user
// subscribed to, a probe answered only for one subscribed to the user); and get#RemoteRoom refuses this server's JIDs and
// blocked domains. Every refusal has its positive case with the same parameters. receive#RemoteStanza runs as internal
// work, as the federation router calls it; the user's services with authorization on, as the XMPP session calls them.
// Run: ./moq test framework --spec XmppFederation
const A = "FED_SPEC_A"
const LOCAL = "fed.spec.a@moqui.local"
const DOMAIN = "xmpp-server@domain"
const X = "org.moqui.chat.XmppServices."

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
/** A call as userId with authorization on (null: internal work, authorization off). */
function as(userId, name, parameters) {
    if (userId) ec.user.internalLoginUser("fed.spec.a")
    let out = {}
    let thrown = ""
    const call = () => ec.service.sync().name(name.includes(".") ? name : X + name).parameters(parameters || {}).call() || {}
    try {
        out = userId ? call() : sys(call)
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
/** A stanza from `from` on another server to the user, as the federation router hands it over. */
function from(from, fields) {
    return as(null, "receive#RemoteStanza", Object.assign({domain: from.split("@").pop().split("/")[0], from, to: LOCAL,
        username: "fed.spec.a", stanza: "message", type: "chat"}, fields))
}
const presence = (jid, type) => from(jid, {stanza: "presence", type})
/** update#Room as the room's owner, as the Chat screen's transition calls it (logged in, authorization off). */
function owner(parameters) {
    ec.user.internalLoginUser("fed.spec.a")
    return as(null, "org.moqui.chat.ChatServices.update#Room", parameters)
}
const item = (jid) => sys(() => ec.entity.find("moqui.xmpp.XmppRosterItem").condition({userId: A, jid}).one())
function setPolicy(value) {
    sys(() => {
        ec.entity.find("moqui.security.UserPreference").condition({userId: A, preferenceKey: "CHAT_XMPP_REMOTE"}).deleteAll()
        if (value) {
            const row = ec.entity.makeValue("moqui.security.UserPreference")
            row.setFields({userId: A, preferenceKey: "CHAT_XMPP_REMOTE", preferenceValue: value}, true, null, null)
            row.create()
        }
    })
}

spec({
    setupSpec() {
        setConf(DOMAIN, "moqui.local")
        sys(() => {
            if (ec.entity.find("moqui.security.UserAccount").condition("userId", A).count() === 0) {
                const account = ec.entity.makeValue("moqui.security.UserAccount")
                account.setFields({userId: A, username: "fed.spec.a", userFullName: "Fed A", disabled: "N"}, true, null, null)
                account.create()
            }
            for (const entity of ["moqui.xmpp.XmppRosterItem", "moqui.xmpp.XmppBlockedJid"]) ec.entity.find(entity).condition("userId", A).deleteAll()
            ec.entity.find("moqui.xmpp.XmppRemoteDomain").condition("remoteDomain", "in", ["bad.test", "later.test"]).deleteAll()
        })
        setPolicy(null)
    },
    cleanupSpec() {
        setPolicy(null)
        setConf(DOMAIN, null)
    },
})

let room = null

feature("a contact's message lands in one conversation with them; a stranger's is refused", {
    when() {
        const stranger = from("friend@remote.test/phone", {id: "m0", body: "before"})
        const stored = as(A, "store#RosterItem", {jid: "Friend@Remote.test", name: "Friend"})
        const first = from("friend@remote.test/phone", {id: "m1", body: "hello"})
        const second = from("friend@remote.test/laptop", {id: "m2", body: "again"})
        const again = from("friend@remote.test/phone", {id: "m1", body: "hello"})
        room = first.chatRoomId
        // a correction of what they wrote changes it
        const corrected = from("friend@remote.test", {id: "m2b", body: "Corrected", replaceId: "m2"})
        const textsNow = () => sys(() => Array.from(ec.entity.find("moqui.chat.ChatEvent").condition({chatRoomId: room, eventTypeEnumId: "CetMessage"})
            .orderBy("eventSeq").list()).map((row) => row.bodyText))
        const texts = textsNow()
        // one that comes before its message waits for it
        const early = from("friend@remote.test", {id: "m3b", body: "Third, corrected", replaceId: "m3"})
        const third = from("friend@remote.test", {id: "m3", body: "third"})
        const afterEarly = textsNow()
        // a few of a person's wait at once, for some minutes, and the others are refused
        const unknown = ["u1", "u2", "u3", "u4", "u5", "u6"].map((id) => from("friend@remote.test", {id: "c" + id, body: "x", retractId: id}))
        const waiting = () => sys(() => ec.entity.find("moqui.chat.ChatBridgeInbound").condition({chatBridgeId: "XMPP_FEDERATION", statusId: "CbiWaiting"})
            .condition("transactionId", "like", "xmpp-change:%").count())
        const waitingNow = waiting()
        // one whose message is here and waits for its files waits as long
        const minutesLater = () => sys(() => ec.service.sync().name("org.moqui.chat.ChatBridgeServices.process#PendingInbound")
            .parameters({nowMillis: Date.now() + 11 * 60000}).call())
        const photo = {chatBridgeId: "XMPP_FEDERATION", transactionId: "fed-spec-photo"}
        sys(() => ec.entity.makeValue("moqui.chat.ChatBridgeInbound").setAll(Object.assign({statusId: "CbiWaiting", receivedDate: new Date(),
            filesDate: new Date(Date.now() + 3600000), filesSource: "remote.test", itemCount: 1, waitingCount: 1,
            batchJson: JSON.stringify([{itemId: "m", type: "message", externalRoomId: LOCAL + "/friend@remote.test", externalEventId: "u1"}])}, photo)).create())
        minutesLater()
        const waitingForFiles = waiting()
        sys(() => ec.entity.find("moqui.chat.ChatBridgeInbound").condition(photo).deleteAll())
        minutesLater()
        const waitingLater = waiting()
        const changes = {early, third, afterEarly, unknown, waitingNow, waitingForFiles, waitingLater}
        // an old message is not corrected any more, and may be taken back
        sys(() => ec.entity.find("moqui.chat.ChatEvent").condition({chatRoomId: room, bodyText: "hello"})
            .updateAll({sentDate: new Date(Date.now() - 2 * 86400000)}))
        changes.late = from("friend@remote.test", {id: "m1b", body: "Rewritten", replaceId: "m1"})
        changes.afterLate = textsNow()
        // a change brings nobody back to a conversation they left
        const left = () => sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: room, userId: A}).one().leftDate != null)
        const leave = (date) => sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: room, userId: A}).updateAll({leftDate: date}))
        leave(new Date())
        changes.takenBack = from("friend@remote.test", {id: "m1c", body: "gone", retractId: "m1"})
        changes.stillLeft = left()
        leave(null)
        // another person's messages with the same ids are their own
        as(A, "store#RosterItem", {jid: "second@remote.test", name: "Second"})
        const theirs = from("second@remote.test", {id: "m3", body: "Theirs"})
        from("second@remote.test", {id: "m3b", body: "Theirs, corrected", replaceId: "m3"})
        changes.theirs = sys(() => Array.from(ec.entity.find("moqui.chat.ChatEvent").condition({chatRoomId: theirs.chatRoomId,
            eventTypeEnumId: "CetMessage"}).list()).map((row) => row.bodyText))
        changes.afterTheirs = textsNow()
        const info = as(A, "get#RoomInfo", {chatRoomId: room})
        const inbound = sys(() => ec.entity.find("moqui.chat.ChatEventExternal").condition({chatRoomId: room, originEnumId: "CeoInbound"}).count())
        return {stranger, stored, first, second, again, info, inbound, corrected, texts, changes}
    },
    then({stranger, stored, first, second, again, info, inbound, corrected, texts, changes}) {
        stranger.outcome == "refused" && stranger.reasonCode == "notContact"
        stored.errors == ""
        first.outcome == "accepted"
        first.chatRoomId != null
        second.chatRoomId == first.chatRoomId
        again.chatRoomId == first.chatRoomId
        // three messages, two corrections and the retraction
        inbound == 6
        changes.early.outcome == "accepted" && changes.third.outcome == "accepted"
        changes.afterEarly == ["hello", "Corrected", "Third, corrected"]
        changes.unknown.slice(0, 5).every((answer) => answer.outcome == "accepted")
        changes.unknown[5].outcome == "refused" && changes.unknown[5].reasonCode == "targetMissing"
        changes.waitingNow == 5
        changes.waitingForFiles == 1
        changes.waitingLater == 0
        changes.late.outcome == "refused"
        changes.afterLate == ["hello", "Corrected", "Third, corrected"]
        changes.takenBack.outcome == "accepted"
        changes.stillLeft == true
        changes.theirs == ["Theirs, corrected"]
        changes.afterTheirs[2] == "Third, corrected"
        corrected.outcome == "accepted"
        texts == ["hello", "Corrected"]
        info.room.roomTypeEnumId == "CrtExternal"
        info.room.roomName == "friend@remote.test"
        info.remoteJid == "friend@remote.test"
    }
})

feature("a contact's name is the user's own: their conversation shows it, and the person's own row keeps none", {
    when() {
        const shared = () => sys(() => ec.entity.find("moqui.chat.ChatExternalUser").condition("externalUserId", "friend@remote.test").one())
        // as the Chat screen calls them: logged in, authorization off
        const chat = (name, parameters) => {
            ec.user.internalLoginUser("fed.spec.a")
            return as(null, "org.moqui.chat.ChatServices." + name, parameters)
        }
        const seen = () => {
            const timeline = chat("get#Timeline", {chatRoomId: room})
            const list = chat("find#Rooms", {})
            const info = chat("get#Room", {chatRoomId: room})
            return {sender: Array.from(timeline.eventList).find((event) => event.type == "message").senderName,
                last: Array.from(list.roomList).find((row) => row.chatRoomId == room).lastMessage.senderName,
                member: Array.from(info.memberList).find((row) => row.external).name}
        }
        const actorId = sys(() => ec.entity.find("moqui.chat.ChatActor").condition("chatExternalUserId", shared().chatExternalUserId).one()).chatActorId
        const elsewhere = as(null, "org.moqui.chat.ChatServices.get#ActorNames", {chatActorIdList: [actorId]}).actorMap[actorId].name
        const named = seen()
        as(A, "store#RosterItem", {jid: "friend@remote.test", name: "Best friend"})
        const renamed = seen()
        as(A, "store#RosterItem", {jid: "friend@remote.test", name: ""})
        const unnamed = seen()
        as(A, "store#RosterItem", {jid: "friend@remote.test", name: "Friend"})
        return {row: shared(), elsewhere, named, renamed, unnamed}
    },
    then({row, elsewhere, named, renamed, unnamed}) {
        row.displayName == null
        elsewhere == "friend@remote.test"
        named.sender == "Friend" && named.last == "Friend" && named.member == "Friend"
        renamed.sender == "Best friend" && renamed.last == "Best friend" && renamed.member == "Best friend"
        unnamed.sender == "friend@remote.test" && unnamed.last == "friend@remote.test"
    }
})

feature("a blocked JID or domain is refused whoever may write; anyone takes a stranger, nobody not even a contact", {
    when() {
        as(A, "block#Jids", {jidList: ["spam@remote.test"]})
        setPolicy("anyone")
        const blocked = from("spam@remote.test", {id: "s1", body: "buy"})
        const stranger = from("stranger@remote.test", {id: "t1", body: "hi"})
        sys(() => {
            const row = ec.entity.makeValue("moqui.xmpp.XmppRemoteDomain")
            row.setFields({remoteDomain: "bad.test", blockedDate: ec.user.nowTimestamp}, true, null, null)
            row.create()
        })
        const badDomain = from("someone@bad.test", {id: "b1", body: "hi"})
        setPolicy("nobody")
        const nobody = from("friend@remote.test", {id: "m3", body: "hello"})
        setPolicy(null)
        const contact = from("friend@remote.test", {id: "m3", body: "hello"})
        return {blocked, stranger, badDomain, nobody, contact}
    },
    then({blocked, stranger, badDomain, nobody, contact}) {
        blocked.reasonCode == "blocked"
        stranger.outcome == "accepted"
        badDomain.reasonCode == "domainBlocked"
        nobody.reasonCode == "notContact"
        contact.outcome == "accepted"
    }
})

feature("a domain an administrator blocks has its people, its subdomains' too, out of the rooms at once; unblocked, they may join again", {
    when() {
        const made = sys(() => {
            ec.user.internalLoginUser("fed.spec.a")
            return ec.service.sync().name("org.moqui.chat.ChatServices.create#Room").parameters({roomTypeEnumId: "CrtPrivate", roomName: "Fed blocks"}).call()
        })
        const id = made.chatRoomId
        const roomJid = id + "@rooms.moqui.local"
        const join = (jid) => as(null, "receive#RemoteStanza", {domain: jid.split("@").pop().split("/")[0], from: jid, to: roomJid + "/" + jid[0],
            stanza: "presence", type: "", chatRoomId: id, roomJid, nick: jid.split("@")[0]})
        const occupants = () => as(null, "get#RemoteOccupants", {chatRoomId: id}).occupantList.map((occupant) => occupant.jid)
        const members = () => sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: id, userId: null, leftDate: null}).count())
        const block = (blockedDate) => sys(() => {
            const row = ec.entity.makeValue("moqui.xmpp.XmppRemoteDomain")
            row.setFields({remoteDomain: "later.test", blockedDate}, true, null, null)
            row.createOrUpdate()
        })
        owner({chatRoomId: id, federationEnabled: true})
        const joined = ["una@later.test/pc", "dos@chat.later.test/pc", "tres@other.test/pc"].map((jid) => join(jid).outcome)
        const before = members()
        block(ec.user.nowTimestamp)
        const left = occupants()
        const membersLeft = members()
        const refused = join("dos@chat.later.test/pc")
        const invited = as(A, "invite#RemoteMember", {chatRoomId: id, remoteJid: "una@later.test"})
        block(null)
        const again = join("una@later.test/pc")
        return {joined, before, left, membersLeft, refused, invited, again, membersAgain: members()}
    },
    then({joined, before, left, membersLeft, refused, invited, again, membersAgain}) {
        joined.every((outcome) => outcome == "joined")
        before == 3
        left.join() == "tres@other.test/pc"
        membersLeft == 1
        refused.reasonCode == "domainBlocked"
        invited.reasonCode == "domainBlocked"
        again.outcome == "joined"
        membersAgain == 2
    }
})

feature("subscriptions follow RFC 6121: presence in only once subscribed, a probe answered only for a contact subscribed to the user", {
    when() {
        const jid = "pal@remote.test"
        const early = presence(jid + "/phone", "")
        const unasked = presence(jid, "subscribed")
        as(A, "note#RosterSubscription", {jid, type: "subscribe"})
        const asked = item(jid)
        const subscribed = presence(jid, "subscribed")
        const seen = presence(jid + "/phone", "")
        const probeBefore = presence(jid, "probe")
        const theyAsk = presence(jid, "subscribe")
        const askIn = item(jid)
        as(A, "note#RosterSubscription", {jid, type: "subscribed"})
        const probe = presence(jid, "probe")
        const again = presence(jid, "subscribe")
        const roster = as(A, "get#Roster", {})
        return {early, unasked, asked, subscribed, seen, probeBefore, theyAsk, askIn, after: item(jid), probe, again, roster}
    },
    then({early, unasked, asked, subscribed, seen, probeBefore, theyAsk, askIn, after, probe, again, roster}) {
        early.reasonCode == "notSubscribed"
        unasked.reasonCode == "notAsked"
        asked.askOut == "Y"
        subscribed.outcome == "route"
        seen.outcome == "route"
        probeBefore.reasonCode == "notSubscribed"
        theyAsk.outcome == "route"
        askIn.askIn == "Y"
        after.subscription == "both"
        probe.outcome == "reply" && (probe.reply == "available" || probe.reply == "unavailable")
        again.outcome == "reply" && again.reply == "subscribed"
        roster.remoteList.some((entry) => entry.jid == "pal@remote.test" && entry.subscription == "both")
    }
})

feature("a request is no contact until the user accepts it: declined it leaves nothing, accepted its sender may write", {
    when() {
        const jid = "asker@remote.test"
        const asked = presence(jid, "subscribe")
        const pending = item(jid)
        const before = from(jid, {id: "q1", body: "hello"})
        as(A, "note#RosterSubscription", {jid, type: "unsubscribed"})
        const declined = item(jid)
        presence(jid, "subscribe")
        as(A, "note#RosterSubscription", {jid, type: "subscribed"})
        const accepted = from(jid, {id: "q2", body: "hello"})
        presence("added@remote.test", "subscribe")
        as(A, "store#RosterItem", {jid: "added@remote.test", name: "Added"})
        const added = from("added@remote.test", {id: "q3", body: "hello"})
        return {asked, pending, before, declined, accepted, added}
    },
    then({asked, pending, before, declined, accepted, added}) {
        asked.outcome == "route"
        pending.requestOnly == "Y"
        before.reasonCode == "notContact"
        declined == null
        accepted.outcome == "accepted"
        added.outcome == "accepted"
    }
})

feature("a receipt marks the delivery it answers as delivered", {
    when() {
        const sent = sys(() => {
            ec.user.internalLoginUser("fed.spec.a")
            return ec.service.sync().name("org.moqui.chat.ChatServices.send#Message").parameters({chatRoomId: room, body: "<p>back</p>"}).call()
        })
        const delivery = sys(() => ec.entity.find("moqui.chat.ChatBridgeDelivery").condition({chatRoomId: room, eventSeq: sent.eventSeq}).one())
        sys(() => {
            delivery.setFields({statusId: "CdsAccepted", remoteEventId: "moqui-spec-1", acceptedDate: ec.user.nowTimestamp}, true, null, null)
            delivery.update()
        })
        const wrong = from("friend@remote.test", {id: "r0", receivedId: "moqui-spec-0"})
        const receipt = from("friend@remote.test", {id: "r1", receivedId: "moqui-spec-1"})
        const after = sys(() => ec.entity.find("moqui.chat.ChatBridgeDelivery").condition("chatBridgeDeliveryId", delivery.chatBridgeDeliveryId).one())
        return {delivery, wrong, receipt, after}
    },
    then({delivery, wrong, receipt, after}) {
        delivery != null
        delivery.chatBridgeId == "XMPP_FEDERATION"
        wrong.outcome == "accepted"
        receipt.outcome == "accepted"
        after.receiptStatus == "delivered"
    }
})

feature("get#RemoteRoom refuses this server's JIDs and a blocked domain, and gives the pair's one room", {
    when() {
        return {
            local: as(A, "get#RemoteRoom", {localJid: LOCAL, remoteJid: "b@moqui.local"}),
            rooms: as(A, "get#RemoteRoom", {localJid: LOCAL, remoteJid: "lobby@rooms.moqui.local"}),
            blocked: as(A, "get#RemoteRoom", {localJid: LOCAL, remoteJid: "x@bad.test"}),
            pair: as(A, "get#RemoteRoom", {localJid: LOCAL, remoteJid: "friend@remote.test/other"}),
        }
    },
    then({local, rooms, blocked, pair}) {
        local.reasonCode == "notRemote"
        rooms.reasonCode == "notRemote"
        blocked.reasonCode == "domainBlocked"
        pair.errors == ""
        pair.chatRoomId == room
    }
})

feature("a room its owner opens to other servers takes joins with a free nickname, an occupant's message, and a leave", {
    when() {
        const made = sys(() => {
            ec.user.internalLoginUser("fed.spec.a")
            return ec.service.sync().name("org.moqui.chat.ChatServices.create#Room").parameters({roomTypeEnumId: "CrtPrivate", roomName: "Fed room"}).call()
        })
        const id = made.chatRoomId
        const roomJid = id + "@rooms.moqui.local"
        const join = (fromJid, nick, type) => as(null, "receive#RemoteStanza", {domain: fromJid.split("@").pop().split("/")[0], from: fromJid,
            to: roomJid + "/" + nick, stanza: "presence", type: type || "", chatRoomId: id, roomJid, nick})
        const say = (fromJid, body, msgId, change) => as(null, "receive#RemoteStanza", Object.assign({domain: fromJid.split("@").pop().split("/")[0],
            from: fromJid, to: roomJid, stanza: "message", type: "groupchat", id: msgId, body, chatRoomId: id, roomJid}, change))
        const closed = join("guest@remote.test/phone", "Guest")
        const opened = owner({chatRoomId: id, federationEnabled: true})
        const joined = join("guest@remote.test/phone", "Guest")
        const taken = join("other@else.test/pc", "guest")
        const local = join("other@else.test/pc", "fed.spec.a")
        // a member's name as the room shows it, in another case and spacing, is theirs too
        const shown = join("other@else.test/pc", "FED a")
        const other = join("other@else.test/pc", "Other")
        const stranger = say("nobody@remote.test/x", "hi", "g0")
        const said = say("guest@remote.test/phone", "Hello room", "g1")
        const stored = sys(() => ec.entity.find("moqui.chat.ChatEventExternal").condition({chatRoomId: id, originEnumId: "CeoInbound"}).count())
        // corrected and taken back by its sender, and by nobody else; the text for apps that know neither is no message
        const messages = () => sys(() => Array.from(ec.entity.find("moqui.chat.ChatEvent").condition({chatRoomId: id, eventTypeEnumId: "CetMessage"})
            .orderBy("eventSeq").list()).map((row) => row.redactedDate ? "taken back" : row.bodyText))
        const corrected = say("guest@remote.test/phone", "Hello all", "g2", {replaceId: "g1"})
        // sent again with the same id: taken, and passed on to nobody again, nor kept
        const repeated = say("guest@remote.test/phone", "Hello others", "g2", {replaceId: "g1"})
        const afterEdit = messages()
        const meddled = [say("other@else.test/pc", "Mine", "o1", {replaceId: "g1"}), say("other@else.test/pc", "gone", "o2", {retractId: "g1"})]
        const afterMeddling = messages()
        // one that waits for its message is passed on to nobody yet, and after that message once it came
        const unknown = say("guest@remote.test/phone", "Hm", "g2b", {replaceId: "g9"})
        const awaited = say("guest@remote.test/phone", "Hmm", "g9")
        const afterAwaited = messages()
        // those of a server's subdomains wait among that server's
        join("third@chat.remote.test/pc", "Third")
        for (const jid of ["guest@remote.test/phone", "third@chat.remote.test/pc"]) say(jid, "Hm", "g8b", {replaceId: "g8"})
        const servers = sys(() => Array.from(ec.entity.find("moqui.chat.ChatBridgeInbound").condition({chatBridgeId: "XMPP_FEDERATION", statusId: "CbiWaiting"})
            .condition("transactionId", "like", "xmpp-change:%").list())).map((row) => row.transactionId.split(":")[1])
        join("third@chat.remote.test/pc", "Third", "unavailable")
        const takenBack = say("guest@remote.test/phone", "This person took a message back", "g3", {retractId: "g1"})
        const changes = {corrected, repeated, afterEdit, meddled, afterMeddling, unknown, awaited, afterAwaited, servers, takenBack, afterRetract: messages()}
        const guestName = sys(() => ec.entity.find("moqui.chat.ChatExternalUser").condition("externalUserId", "guest@remote.test").one()?.displayName)
        // a person's apps in the room: the ten that joined last
        for (let app = 0; app < 11; app++) join("apps@else.test/app" + app, "App" + app)
        const apps = as(null, "get#RemoteOccupants", {chatRoomId: id}).occupantList.filter((occupant) => occupant.jid.startsWith("apps@")).length
        sys(() => ec.entity.find("moqui.xmpp.XmppRemoteOccupant").condition({chatRoomId: id}).condition("occupantJid", "like", "apps@%").deleteAll())
        const left = join("guest@remote.test/phone", "Guest", "unavailable")
        const occupantsLeft = sys(() => ec.entity.find("moqui.xmpp.XmppRemoteOccupant").condition("chatRoomId", id).count())
        const closedAgain = owner({chatRoomId: id, federationEnabled: false})
        const occupantsClosed = sys(() => ec.entity.find("moqui.xmpp.XmppRemoteOccupant").condition("chatRoomId", id).count())
        // a room with disappearing messages is not opened
        sys(() => {
            const row = ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", id).one()
            row.set("messageTimerSeconds", 3600)
            row.update()
        })
        const timed = owner({chatRoomId: id, federationEnabled: true})
        return {closed, opened, joined, taken, local, shown, guestName, apps, other, stranger, said, stored, left, occupantsLeft, closedAgain, occupantsClosed, timed, changes}
    },
    then({closed, opened, joined, taken, local, shown, guestName, apps, other, stranger, said, stored, left, occupantsLeft, closedAgain, occupantsClosed, timed, changes}) {
        closed.reasonCode == "notFederated"
        opened.errors == ""
        joined.outcome == "joined"
        joined.occupantList.some((occupant) => occupant.jid == "guest@remote.test/phone" && occupant.nick == "Guest")
        taken.reasonCode == "nickTaken"
        local.reasonCode == "nickTaken"
        shown.reasonCode == "nickTaken"
        guestName == "Guest (remote.test)"
        apps == 10
        other.outcome == "joined"
        stranger.reasonCode == "notOccupant"
        said.outcome == "reflect" && said.nick == "Guest"
        // what goes to the room's occupants of other servers is the text as the room keeps it, and its files' links
        said.body == "Hello room" && Array.from(said.oobList || []).length == 0
        said.occupantList.length == 2
        stored == 1
        changes.corrected.outcome == "reflect" && changes.corrected.body == "Hello all"
        changes.repeated.outcome == "accepted" && changes.repeated.occupantList == null
        changes.afterEdit == ["Hello all"]
        changes.meddled.every((answer) => answer.outcome == "refused" && answer.reasonCode == "notOwn")
        changes.afterMeddling == ["Hello all"]
        changes.unknown.outcome == "accepted"
        changes.awaited.outcome == "reflect" && changes.awaited.body == "Hmm"
        changes.awaited.changeList.length == 1
        changes.awaited.changeList[0].nick == "Guest" && changes.awaited.changeList[0].id == "g2b"
        changes.awaited.changeList[0].body == "Hm" && changes.awaited.changeList[0].replaceId == "g9"
        changes.afterAwaited == ["Hello all", "Hm"]
        changes.servers.length == 2 && new Set(changes.servers).size == 1
        changes.takenBack.outcome == "reflect"
        changes.afterRetract == ["taken back", "Hm"]
        left.outcome == "left"
        occupantsLeft == 1
        closedAgain.errors == ""
        occupantsClosed == 0
        timed.errors.includes("disappearing")
    }
})

feature("a change that is applied while a stanza of another room is worked is not that room's", {
    when() {
        const make = (roomName) => {
            const id = sys(() => {
                ec.user.internalLoginUser("fed.spec.a")
                return ec.service.sync().name("org.moqui.chat.ChatServices.create#Room").parameters({roomTypeEnumId: "CrtPrivate", roomName}).call()
            }).chatRoomId
            sys(() => {
                ec.user.internalLoginUser("fed.spec.a")
                ec.service.sync().name("org.moqui.chat.ChatServices.update#Room").parameters({chatRoomId: id, federationEnabled: true}).call()
            })
            const roomJid = id + "@rooms.moqui.local"
            const from = "guest@remote.test/phone"
            const remote = (fields) => as(null, "receive#RemoteStanza", Object.assign({domain: "remote.test", from, chatRoomId: id, roomJid}, fields))
            remote({to: roomJid + "/Guest", stanza: "presence", type: "", nick: "Guest"})
            return {
                say: (msgId, body, change) => remote(Object.assign({to: roomJid, stanza: "message", type: "groupchat", id: msgId, body}, change)),
                // a message whose files are here now, worked with what waits
                store: (msgId) => sys(() => ec.entity.makeValue("moqui.chat.ChatBridgeInbound").setAll({chatBridgeId: "XMPP_FEDERATION",
                    transactionId: "fed-spec-" + id + msgId, statusId: "CbiWaiting", receivedDate: new Date(1000), itemCount: 1, waitingCount: 1, outcomesJson: "{}",
                    batchJson: JSON.stringify([{itemId: "m", type: "message", externalRoomId: roomJid, externalEventId: msgId,
                        externalUserId: "guest@remote.test", displayName: "Guest", text: "Stored " + msgId}])}).create()),
                texts: () => sys(() => Array.from(ec.entity.find("moqui.chat.ChatEvent").condition({chatRoomId: id, eventTypeEnumId: "CetMessage"})
                    .orderBy("eventSeq").list()).map((row) => row.bodyText))
            }
        }
        const one = make("Fed one"), two = make("Fed two")
        // both rooms have a change that waits for a message of the same id, and the message of one is worked with that of the other
        const waiting = [one.say("c1", "One changed", {replaceId: "m1"}), two.say("d1", "Two changed", {replaceId: "m1"})]
        two.store("m1")
        const first = one.say("m1", "One")
        const afterFirst = [one.texts(), two.texts()]
        one.say("c2", "One again", {replaceId: "m2"})
        one.store("m2")
        const second = two.say("m3", "Two more")
        one.say("c4", "One last", {replaceId: "m4"})
        one.store("m4")
        const change = two.say("c3", "Two more changed", {replaceId: "m3"})
        return {waiting, first, afterFirst, second, change, after: [one.texts(), two.texts()]}
    },
    then({waiting, first, afterFirst, second, change, after}) {
        waiting.every((answer) => answer.outcome == "accepted")
        first.outcome == "reflect" && first.changeList.length == 1
        first.changeList[0].id == "c1" && first.changeList[0].body == "One changed"
        afterFirst == [["One changed"], ["Two changed"]]
        second.outcome == "reflect" && second.changeList.length == 0
        change.outcome == "reflect" && change.body == "Two more changed" && change.changeList.length == 0
        after == [["One changed", "One again", "One last"], ["Two changed", "Two more changed"]]
    }
})

feature("of a bridge's waiting batches those never worked come first, and it has what the other bridges leave of theirs", {
    when() {
        const rows = (chatBridgeId) => sys(() => Array.from(ec.entity.find("moqui.chat.ChatBridgeInbound").condition({chatBridgeId}).list()))
        const bridges = ["FED_SPEC_MANY", "FED_SPEC_FEW"]
        const clean = () => sys(() => {
            ec.entity.find("moqui.chat.ChatBridgeInbound").condition("chatBridgeId", "in", bridges).deleteAll()
            ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", "in", bridges).deleteAll()
        })
        clean()
        const batch = (chatBridgeId, transactionId, statusId, minutesAgo) => ec.entity.makeValue("moqui.chat.ChatBridgeInbound").setAll({chatBridgeId,
            transactionId, statusId, receivedDate: new Date(Date.now() - minutesAgo * 60000), itemCount: 1, waitingCount: 1, batchJson: '[]'}).create()
        sys(() => {
            for (const chatBridgeId of bridges) ec.entity.makeValue("moqui.chat.ChatBridge").setAll({chatBridgeId, name: chatBridgeId, typeEnumId: "CbtSms",
                adapterName: "sms-spec-missing", statusId: "CbsNotConnected"}).create()
            for (let i = 0; i < 205; i++) batch(bridges[0], "w" + i, "CbiWaiting", 60)
            batch(bridges[0], "new", "CbiReceived", 2)
            batch(bridges[1], "w", "CbiWaiting", 60)
            ec.service.sync().name("org.moqui.chat.ChatBridgeServices.process#PendingInbound").call()
        })
        const done = bridges.map((chatBridgeId) => rows(chatBridgeId).filter((row) => row.statusId == "CbiDone").map((row) => row.transactionId))
        clean()
        return {done}
    },
    then({done}) {
        done[0].includes("new")
        done[0].length > 150 && done[0].length < 200
        done[1] == ["w"]
    }
})

feature("someone on another server is an outside member of a room from joining; taken out they get nothing more and come back once a moderator invites them", {
    when() {
        const made = sys(() => {
            ec.user.internalLoginUser("fed.spec.a")
            return ec.service.sync().name("org.moqui.chat.ChatServices.create#Room").parameters({roomTypeEnumId: "CrtPrivate", roomName: "Fed members"}).call()
        })
        const id = made.chatRoomId
        const roomJid = id + "@rooms.moqui.local"
        const jid = "member@remote.test"
        const join = (resource, type) => as(null, "receive#RemoteStanza", {domain: "remote.test", from: jid + "/" + resource,
            to: roomJid + "/Member", stanza: "presence", type: type || "", chatRoomId: id, roomJid, nick: resource})
        const outside = () => sys(() => Array.from(ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: id, userId: null}).list()))
        const occupants = () => as(null, "get#RemoteOccupants", {chatRoomId: id}).occupantList
        const hidden = () => as(null, "org.moqui.chat.ChatServices.find#AgentHiddenRooms", {chatRoomIdList: [id], forAgent: true, forRead: false}).reasonByRoom[id]
        const invite = () => as(A, "invite#RemoteMember", {chatRoomId: id, remoteJid: jid})
        const removedList = () => {
            ec.user.internalLoginUser("fed.spec.a")
            return as(null, "org.moqui.chat.ChatServices.get#Room", {chatRoomId: id}).removedList
        }
        const hiddenBefore = hidden()
        const inviteClosed = invite()
        owner({chatRoomId: id, federationEnabled: true})
        join("phone")
        join("laptop")
        const members = outside()
        const joinedOccupants = occupants()
        const hiddenJoined = hidden()
        ec.user.internalLoginUser("fed.spec.a")
        const removed = as(null, "org.moqui.chat.ChatServices.remove#Member", {chatRoomId: id, chatActorId: members[0].chatActorId})
        const removedOccupants = occupants()
        const hiddenRemoved = hidden()
        const back = join("phone")
        const listed = removedList()
        const invited = invite()
        const listedInvited = removedList()
        const again = join("phone")
        const membersAgain = outside()
        owner({chatRoomId: id, federationEnabled: false})
        const closedMembers = outside()
        owner({chatRoomId: id, federationEnabled: true})
        const reopened = join("phone")
        return {listed, listedInvited, hiddenBefore, inviteClosed, members, joinedOccupants, hiddenJoined, removed, removedOccupants, hiddenRemoved, back, invited, again,
            membersAgain, closedMembers, reopened}
    },
    then({listed, listedInvited, hiddenBefore, inviteClosed, members, joinedOccupants, hiddenJoined, removed, removedOccupants, hiddenRemoved, back, invited, again,
        membersAgain, closedMembers, reopened}) {
        hiddenBefore == null
        inviteClosed.reasonCode == "notFederated"
        members.length == 1 && members[0].leftDate == null
        joinedOccupants.length == 2
        hiddenJoined == "externalMembers"
        removed.errors == ""
        removedOccupants.length == 0
        hiddenRemoved == null
        back.outcome == "refused" && back.reasonCode == "removed"
        // the web chat's Invite back: who was taken out, until invited
        listed.length == 1 && listed[0].remoteJid == "member@remote.test" && listed[0].chatActorId == members[0].chatActorId && !!listed[0].name
        listedInvited.length == 0
        invited.errors == ""
        again.outcome == "joined"
        membersAgain.length == 1 && membersAgain[0].leftDate == null
        closedMembers[0].leftDate != null
        reopened.outcome == "joined"
    }
})
