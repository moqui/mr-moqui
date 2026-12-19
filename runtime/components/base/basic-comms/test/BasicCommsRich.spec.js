// Rich messages (plans/archive/Comms-Messaging.md §18.3 phase 13; framework/service/org/moqui/chat/ChatRich.js): a text with
// buttons and a card are kept as content.rich with their text form as the message's body (what every other client and
// bridge shows and sends); the limits refuse each by its reason; an encrypted room, a provider's template from a user
// and an edit are refused; a member taps a reply on another's message (its words and content.postback), not on their
// own, not a link and not in a bridged room; and a delivery's read receipt is past delivered, with its provider content
// named for deleting on the final one. The providers' forms are the moqui-channels tests' (tests/rcs.rs).
// Run: ./moq test basic-comms --spec BasicCommsRich
const SENDER = "BASIC_COMMS_RICH"
const READER = "BASIC_COMMS_RICH_READER"
const RICH = "org.moqui.chat.ChatRichServices"
const CHAT = "org.moqui.chat.ChatServices"
let roomId = null
let cardSeq = null

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function makeUser(userId, username) {
    sys(() => {
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() == 0) {
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields({userId, username, userFullName: "Rich " + username, disabled: "N"}, true, null, null)
            account.create()
        }
        // BasicComms is opened by BASIC_COMMS_USERS, not ALL_USERS; IronStone's Comms, when installed, by BOSS_USERS
        for (const group of ["BASIC_COMMS_USERS", "BOSS_USERS"]) {
            if (ec.entity.find("moqui.security.UserGroup").condition("userGroupId", group).count() == 0) continue
            if (ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", group).condition("userId", userId).count() > 0) continue
            const member = ec.entity.makeValue("moqui.security.UserGroupMember")
            member.setFields({userGroupId: group, userId, fromDate: ec.user.nowTimestamp}, true, null, null)
            member.create()
        }
    })
}
// a post to a transition of Chat.xml, as the browser makes it: its JSON and its errors
function post(path, parameters) {
    const str = ec.screen.makeTest().rootScreen("component://basic-comms/screen/BasicComms.xml").render("Chat/" + path, parameters || {}, "post")
    ec.message.clearErrors()
    let json = null
    try {
        json = JSON.parse(String(str.output || ""))
    } catch (err) {
        json = null
    }
    return {out: json || {}, errors: str.errorMessages.join(" | ")}
}
// a service call as the current user: its out-parameters and its errors, cleared
function run(name, parameters) {
    let out = {}
    try {
        out = ec.service.sync().name(name).parameters(parameters).call() || {}
    } catch (err) {
        out = {thrown: String(err && err.message ? err.message : err)}
    }
    const errors = ec.message.errorsString || ""
    ec.message.clearErrors()
    return {out, errors}
}
const send = (rich, room) => post("sendRich", {chatRoomId: room || roomId, richJson: JSON.stringify(rich)})
const reply = (parameters) => post("replySuggestion", Object.assign({chatRoomId: roomId}, parameters))
const eventOf = (seq) => sys(() => ec.entity.find("moqui.chat.ChatEvent").condition("chatRoomId", roomId).condition("eventSeq", seq).one())
const contentOf = (seq) => JSON.parse(String(eventOf(seq).contentJson || "{}"))
const chips = (n) => Array.from({length: n}, (_, i) => ({type: "reply", text: "Option " + (i + 1)}))
const CARD = {kind: "card", cards: [{title: "Your order shipped", description: "Arrives Tuesday", suggestions: [
    {type: "reply", text: "Thanks", postback: "order:7:thanks"}, {type: "url", text: "Track", url: "https://example.test/track/7"},
    {type: "dial", text: "Call us", phone: "+1 (555) 010-9999"}]}]}

spec({
    stepwise: true,
    setupSpec() {
        makeUser(SENDER, "basic.comms.rich")
        makeUser(READER, "basic.comms.rich.reader")
        ec.user.internalLoginUser("basic.comms.rich")
        const made = sys(() => run(CHAT + ".create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Rich room", memberUserIdList: [READER]}))
        roomId = made.out.chatRoomId
    }
})

feature("a card and a text with buttons keep their text form as the message's body", {
    when() {
        ec.user.internalLoginUser("basic.comms.rich")
        const card = send(CARD)
        cardSeq = card.out.eventSeq
        const text = send({kind: "text", text: "Table for two?", suggestions: [{type: "reply", text: "Yes"}, {type: "reply", text: "No", postback: "no"}]})
        const timeline = sys(() => run(CHAT + ".get#Timeline", {chatRoomId: roomId})).out
        const listed = Array.from(timeline.eventList || []).find((event) => Number(event.eventSeq) === Number(cardSeq))
        const timelineRich = listed && listed.rich ? JSON.stringify(listed.rich) : ""
        const edit = sys(() => run(CHAT + ".edit#Message", {chatRoomId: roomId, eventSeq: cardSeq, body: "<p>changed</p>"}))
        return {card, text, timelineRich, edit}
    },
    then({card, text, timelineRich, edit}) {
        card.errors == ""
        cardSeq > 0
        card.out.event.rich.kind == "card"
        eventOf(cardSeq).bodyText == "Your order shipped\nArrives Tuesday\nTrack: https://example.test/track/7\nCall us: +15550109999\nReply: Thanks"
        // the call's number is kept in its E.164 form; a member's reply postback is "user:" and its words, never its own
        contentOf(cardSeq).rich.cards[0].suggestions[2].phone == "+15550109999"
        contentOf(cardSeq).rich.cards[0].suggestions[0].postback == "user:Thanks"
        text.errors == ""
        eventOf(text.out.eventSeq).bodyText == "Table for two?\n\nReply: Yes, No"
        contentOf(text.out.eventSeq).rich.suggestions[1].postback == "user:No"
        contentOf(cardSeq).rich.byApp == null
        timelineRich.includes('"title":"Your order shipped"')
        edit.errors.includes("A card is not edited")
    }
})

feature("the limits refuse a rich message, each by its reason", {
    when() {
        ec.user.internalLoginUser("basic.comms.rich")
        const reason = (rich) => send(rich).out.reasonCode
        return {
            kind: reason({kind: "poster"}),
            noWords: reason({kind: "text", text: " ", suggestions: chips(1)}),
            noChips: reason({kind: "text", text: "Hi", suggestions: []}),
            tooManyChips: reason({kind: "text", text: "Hi", suggestions: chips(11)}),
            longButton: reason({kind: "text", text: "Hi", suggestions: [{type: "reply", text: "x".repeat(21)}]}),
            script: reason({kind: "text", text: "Hi", suggestions: [{type: "url", text: "Go", url: "javascript:alert(1)"}]}),
            badPhone: reason({kind: "text", text: "Hi", suggestions: [{type: "dial", text: "Call", phone: "555"}]}),
            cardButtons: reason({kind: "card", cards: [{title: "T", suggestions: chips(5)}]}),
            oneCarousel: reason({kind: "carousel", cards: [{title: "A", suggestions: chips(1)}]}),
            noPicture: reason({kind: "carousel", cards: [{title: "A", suggestions: chips(1)}, {title: "B", suggestions: chips(1)}]}),
            missingFile: reason({kind: "card", cards: [{title: "T", attachmentSeq: 1}]}),
            tooLong: reason({kind: "card", cards: [{title: "T".repeat(200), description: "d".repeat(1500), suggestions: chips(2)}]}),
            template: reason(Object.assign({}, CARD, {providerContent: {twilio: {contentSid: "HX" + "0".repeat(32)}}})),
            // Twilio's card: its title or words, and one thing more
            onlyTitle: reason({kind: "card", cards: [{title: "Just a title"}]}),
            onlyWords: reason({kind: "card", cards: [{description: "Just words"}]}),
            // an app's postback may not pass for a member's
            appUser: sys(() => run(RICH + ".send#Rich", {chatRoomId: roomId, senderUserId: SENDER, rich: {kind: "text", text: "Hi",
                suggestions: [{type: "reply", text: "Yes", postback: "user:Yes"}]}})).out.reasonCode,
        }
    },
    then(reasons) {
        reasons.kind == "badRich"
        reasons.noWords == "badRich"
        reasons.noChips == "badSuggestion"
        reasons.tooManyChips == "badSuggestion"
        reasons.longButton == "badSuggestion"
        reasons.script == "badSuggestion"
        reasons.badPhone == "badSuggestion"
        reasons.cardButtons == "badSuggestion"
        reasons.oneCarousel == "badRich"
        reasons.noPicture == "badImage"
        reasons.missingFile == "badImage"
        reasons.tooLong == "tooLong"
        // a provider's template is an app's, never a user's
        reasons.template == "notAllowed"
        reasons.onlyTitle == "badRich"
        reasons.onlyWords == "badRich"
        reasons.appUser == "badSuggestion"
    }
})

feature("an encrypted room has no cards", {
    when() {
        ec.user.internalLoginUser("basic.comms.rich")
        const sealed = sys(() => run(CHAT + ".create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Sealed rich room", memberUserIdList: [READER]})).out.chatRoomId
        sys(() => {
            const room = ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", sealed).one()
            room.set("encrypted", "Y")
            room.update()
        })
        return {sent: send(CARD, sealed)}
    },
    then({sent}) {
        sent.out.reasonCode == "encryptedRoom"
        sent.out.eventSeq == null
    }
})

feature("a member taps a reply on another's message, not on their own, not a link and not in a bridged room", {
    when() {
        ec.user.internalLoginUser("basic.comms.rich.reader")
        const tapped = reply({eventSeq: cardSeq, index: 0, cardIndex: 0})
        // The same payload is refused when a room member tries to send it as the app's sender.
        const delegated = {chatRoomId: roomId, senderUserId: SENDER, rich: CARD}
        let spoofed
        ec.artifactExecution.push("component://basic-comms/screen/BasicComms.xml", "AT_XML_SCREEN", "AUTHZA_VIEW", true)
        try {
            spoofed = run(RICH + ".send#Rich", delegated)
        } finally {
            ec.artifactExecution.pop()
        }
        // an app's card (its own call): its postback is its own, and the answer says the card was an app's
        const appCard = sys(() => run(RICH + ".send#Rich", delegated)).out.eventSeq
        const appTapped = reply({eventSeq: appCard, index: 0, cardIndex: 0})
        const link = reply({eventSeq: cardSeq, index: 1, cardIndex: 0})
        ec.user.internalLoginUser("basic.comms.rich")
        const own = reply({eventSeq: cardSeq, index: 0, cardIndex: 0})
        // an inbound RCS reply's postback, noted by receive#Sms: no message it answers is named
        const noted = sys(() => run(RICH + ".note#SuggestionReply", {chatRoomId: roomId, eventSeq: tapped.out.eventSeq, postback: "  order:7:thanks  "}))
        sys(() => {
            if (ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", "RICH_SPEC_BRIDGE").count() == 0) {
                const bridge = ec.entity.makeValue("moqui.chat.ChatBridge")
                bridge.setFields({chatBridgeId: "RICH_SPEC_BRIDGE", typeEnumId: "CbtSms", name: "Rich spec", statusId: "CbsDisabled"}, true, null, null)
                bridge.create()
            }
            // the room's own mapping, made again on each run (its room is new)
            ec.entity.find("moqui.chat.ChatBridgeDelivery").condition("chatRoomBridgeId", "RICH_SPEC_MAP").deleteAll()
            ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatRoomBridgeId", "RICH_SPEC_MAP").deleteAll()
            const mapping = ec.entity.makeValue("moqui.chat.ChatRoomBridge")
            mapping.setFields({chatRoomBridgeId: "RICH_SPEC_MAP", chatRoomId: roomId, chatBridgeId: "RICH_SPEC_BRIDGE", externalRoomId: "+15550001111/+15550002222",
                directionEnumId: "CrbBoth", fromDate: ec.user.nowTimestamp}, true, null, null)
            mapping.create()
        })
        ec.user.internalLoginUser("basic.comms.rich.reader")
        const bridged = reply({eventSeq: cardSeq, index: 0, cardIndex: 0})
        // the mapping ends: the room has no outbound bridge again
        sys(() => {
            const mapping = ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatRoomBridgeId", "RICH_SPEC_MAP").one()
            mapping.set("thruDate", ec.user.nowTimestamp)
            mapping.update()
        })
        return {tapped, spoofed, appTapped, link, own, noted, bridged}
    },
    then({tapped, spoofed, appTapped, link, own, noted, bridged}) {
        tapped.errors == ""
        spoofed.errors.includes("A message is sent as yourself")
        spoofed.out.eventSeq == null
        eventOf(tapped.out.eventSeq).bodyText == "Thanks"
        eventOf(tapped.out.eventSeq).senderUserId == READER
        // a member's card: its postback is "user:", and the answer names its author, not an app
        tapped.out.event.postback.data == "user:Thanks"
        tapped.out.event.postback.toEventSeq == cardSeq
        tapped.out.event.postback.authorUserId == SENDER
        tapped.out.event.postback.fromApp == false
        tapped.out.event.postback.outside == false
        appTapped.errors == ""
        appTapped.out.event.postback.data == "order:7:thanks"
        appTapped.out.event.postback.fromApp == true
        link.out.reasonCode == "notReply"
        own.out.reasonCode == "ownMessage"
        // an RCS reply's postback is the person's device's: no message named, outside
        noted.out.postback.data == "order:7:thanks"
        noted.out.postback.toEventSeq == null
        noted.out.outside == true
        noted.out.fromApp == false
        bridged.out.reasonCode == "bridgedRoom"
    }
})

feature("a read receipt is past delivered, and a final one names the provider's content to delete", {
    when() {
        const BRIDGE = "RICH_SPEC_BRIDGE"
        const content = "HX" + "1".repeat(32)
        sys(() => {
            const row = ec.entity.makeValue("moqui.chat.ChatBridgeDelivery")
            row.setFields({chatBridgeDeliveryId: "RICH_SPEC_DELIVERY", chatRoomId: roomId, eventSeq: cardSeq, chatRoomBridgeId: "RICH_SPEC_MAP",
                chatBridgeId: BRIDGE, statusId: "CdsAccepted", remoteEventId: "SM-rich-1", providerContentId: content,
                createdDate: ec.user.nowTimestamp}, true, null, null)
            row.create()
        })
        const receipt = (status) => sys(() => run("org.moqui.chat.ChatBridgeServices.note#DeliveryReceipt", {chatBridgeId: BRIDGE, remoteEventId: "SM-rich-1", status}))
        const sent = receipt("sent")
        const delivered = receipt("delivered")
        const read = receipt("read")
        const back = receipt("delivered")
        const cleared = sys(() => run("org.moqui.chat.ChatBridgeServices.note#DeliveryContent", {chatBridgeId: BRIDGE, remoteEventId: "SM-rich-1", deletedContentId: content}))
        const row = sys(() => ec.entity.find("moqui.chat.ChatBridgeDelivery").condition("chatBridgeDeliveryId", "RICH_SPEC_DELIVERY").one())
        // a failed delivery stays failed: a later read changes nothing
        sys(() => {
            const failed = ec.entity.makeValue("moqui.chat.ChatBridgeDelivery")
            failed.setFields({chatBridgeDeliveryId: "RICH_SPEC_FAILED", chatRoomId: roomId, eventSeq: cardSeq + 1, chatRoomBridgeId: "RICH_SPEC_MAP",
                chatBridgeId: BRIDGE, statusId: "CdsFailed", remoteEventId: "SM-rich-2", receiptStatus: "failed", createdDate: ec.user.nowTimestamp}, true, null, null)
            failed.create()
        })
        const lateRead = sys(() => run("org.moqui.chat.ChatBridgeServices.note#DeliveryReceipt", {chatBridgeId: BRIDGE, remoteEventId: "SM-rich-2", status: "read"}))
        const failedRow = sys(() => ec.entity.find("moqui.chat.ChatBridgeDelivery").condition("chatBridgeDeliveryId", "RICH_SPEC_FAILED").one())
        return {content, sent, delivered, read, back, cleared, row, lateRead, failedRow}
    },
    then({content, sent, delivered, read, back, cleared, row, lateRead, failedRow}) {
        sent.out.providerContentId == null
        delivered.out.providerContentId == content
        read.out.changed == true
        back.out.changed == false
        cleared.out.found == true
        row.receiptStatus == "read"
        row.providerContentId == null
        lateRead.out.changed == false
        failedRow.receiptStatus == "failed"
        failedRow.statusId == "CdsFailed"
    }
})

// RCS only (plans/archive/Comms-Messaging2.md §1): a room's setting, set by a user of a number's room (any member there) or a
// group's moderator, refused to another and in a room with no RCS bridge; a message's own choice kept on it; and a direct
// send's rich message checked as a room's is, before anything is sent
feature("RCS only is a room's setting and a message's choice, and a direct send's rich message is checked", {
    when() {
        ec.user.internalLoginUser("basic.comms.rich")
        const RCS = "RICH_SPEC_RCS"
        const room = (name, members) => sys(() => run(CHAT + ".create#Room", {roomTypeEnumId: "CrtPrivate", roomName: name, memberUserIdList: members})).out.chatRoomId
        const numberRoom = room("RCS number room", [])
        const groupRoom = room("RCS group", [READER])
        sys(() => {
            ec.entity.makeValue("moqui.chat.ChatBridge").setFields({chatBridgeId: RCS, typeEnumId: "CbtRcs", adapterName: "rcs-twilio", name: "Rich spec RCS",
                statusId: "CbsDisabled"}, true, null, null).createOrUpdate()
            for (const [id, chatRoomId] of [["A", numberRoom], ["B", groupRoom]]) {
                const mapping = ec.entity.makeValue("moqui.chat.ChatRoomBridge")
                mapping.setFields({chatRoomId, chatBridgeId: RCS, externalRoomId: "+15550001111/+1555000300" + id + chatRoomId, directionEnumId: "CrbBoth",
                    fromDate: ec.user.nowTimestamp}, true, null, null)
                mapping.setSequencedIdPrimary()
                mapping.create()
            }
            // a number's room: its users are plain members
            const row = ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", numberRoom).one()
            row.set("roomTypeEnumId", "CrtExternal")
            row.update()
            ec.entity.find("moqui.chat.ChatRoomMember").condition("chatRoomId", numberRoom).updateAll({roleEnumId: "CmrMember"})
        })
        // as the browser sets it (Chat's setRoomRcsOnly): its answer has the refusal's reasonCode and errors
        const set = (chatRoomId, rcsOnly) => post("setRoomRcsOnly", {chatRoomId, rcsOnly}).out
        const member = set(numberRoom, "Y")
        const shown = sys(() => run(CHAT + ".get#Room", {chatRoomId: numberRoom})).out.room.rcsOnly
        const said = sys(() => Array.from(ec.entity.find("moqui.chat.ChatEvent").condition("chatRoomId", numberRoom).condition("eventTypeEnumId", "CetSystem").list())
            .map((event) => JSON.parse(String(event.contentJson || "{}"))).find((content) => content.action === "rcsOnly"))
        const noRcs = set(roomId, "Y")
        const badValue = set(numberRoom, "maybe")
        // by the group's owner
        const owner = set(groupRoom, "N")
        // a message's own choice, kept on it; none without it
        const own = post("send", {chatRoomId: numberRoom, body: "<p>SMS this one</p>", rcsOnly: "false"})
        const plain = post("send", {chatRoomId: numberRoom, body: "<p>As the room</p>"})
        const contentAt = (seq) => sys(() => JSON.parse(String(ec.entity.find("moqui.chat.ChatEvent").condition("chatRoomId", numberRoom)
            .condition("eventSeq", seq).one().contentJson)))
        const ownContent = contentAt(own.out.eventSeq)
        const plainContent = contentAt(plain.out.eventSeq)
        ec.user.internalLoginUser("basic.comms.rich.reader")
        const notMember = set(numberRoom, "N")
        const notModerator = set(groupRoom, "Y")
        ec.user.internalLoginUser("basic.comms.rich")
        // a direct send: the rich message is checked first (as an app's, with no files)
        const direct = (rich) => sys(() => run("org.moqui.chat.ChatBridgeServices.send#BridgeDirect", {chatBridgeId: RCS,
            externalRoomId: "+15550001111/+15550003000", rich})).out
        const badChip = direct({kind: "text", text: "Hi", suggestions: [{type: "reply", text: "x".repeat(21)}]})
        const picture = direct({kind: "card", cards: [{title: "Look", description: "here", attachmentSeq: 1}]})
        const good = direct({kind: "text", text: "Hi", suggestions: [{type: "reply", text: "Yes", postback: "app:yes"}]})
        const sms = sys(() => run("org.moqui.SmsServices.send#SmsMessage", {contactNumber: "+15550003000", rich: {kind: "text", text: "Hi", suggestions: []}}))
        const groupValue = sys(() => ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", groupRoom).one().rcsOnly)
        return {member, shown, said, noRcs, badValue, owner, own, ownContent, plainContent, notMember, notModerator, badChip, picture, good, sms, groupValue}
    },
    then(r) {
        r.member.errors == null
        r.member.rcsOnly == "Y"
        r.shown == true
        r.said.rcsOnly == true
        r.noRcs.reasonCode == "notRcs"
        r.badValue.reasonCode == "badValue"
        r.owner.errors == null
        r.owner.rcsOnly == "N"
        r.groupValue == "N"
        r.own.errors == ""
        r.ownContent.rcsOnly == false
        r.plainContent.rcsOnly == null
        r.notMember.errors.includes("not found")
        r.notModerator.reasonCode == "notAllowed"
        // refused before the bridge is asked (it is disabled: a good one is refused for that)
        r.badChip.outcome == "failed"
        r.badChip.reasonCode == "badSuggestion"
        r.picture.reasonCode == "badImage"
        r.good.reasonCode == "bridgeDisabled"
        r.sms.out.successful == false
        r.sms.out.reasonCode == "badSuggestion"
    }
})
