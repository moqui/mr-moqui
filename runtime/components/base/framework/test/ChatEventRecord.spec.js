// The records a message names (its record cards) are rows (ChatEventRecord, plans/archive/data-model-review/Framework-Comms.md
// 6.3), so the messages that name a record are a query, and they go with the message's content (redact#Message); and a
// direct room of two people is one: its key's hash is unique (CHAT_ROOM_DIRECT), and opening it again answers it.
// Run: ./moq test framework --spec ChatEventRecord
const A = "CHAT_EVREC_A"
const B = "CHAT_EVREC_B"
const CHAT = "org.moqui.chat.ChatServices."
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
const named = (recordId) => Array.from(ec.entity.find("moqui.chat.ChatEventRecord").condition("recordEntityName", "moqui.security.UserAccount")
    .condition("recordId", recordId).list())
spec({
    setup() {
        ec.artifactExecution.disableAuthz()
        for (const userId of [A, B]) {
            if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() > 0) continue
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields({userId, username: username(userId), userFullName: "Records " + userId, disabled: "N"}, true, null, null)
            account.create()
        }
    },
    cleanup() { ec.artifactExecution.enableAuthz() },
})
feature("a message's records are rows found by the record, gone with its content; the direct room of two is one", {
    when() {
        ec.user.internalLoginUser(username(A))
        const room = call(CHAT + "create#Room", {roomTypeEnumId: "CrtDirect", memberUserIdList: [B]})
        const again = call(CHAT + "create#Room", {roomTypeEnumId: "CrtDirect", memberUserIdList: [B]})
        const sent = call(CHAT + "send#Message", {chatRoomId: room.chatRoomId, body: "<p>about these two</p>",
            recordList: [{entity: "moqui.security.UserAccount", id: B}, {entity: "moqui.security.UserAccount", id: A}]})
        const found = named(B).filter((row) => row.chatRoomId === room.chatRoomId)
        // a second room of the same pair, by a writer that did not ask create#Room: the unique key refuses it
        const twin = ec.entity.makeValue("moqui.chat.ChatRoom")
        twin.setSequencedIdPrimary()
        const first = ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", room.chatRoomId).one()
        twin.setFields({roomTypeEnumId: "CrtDirect", visibilityEnumId: "CrvMembers", directKeyHash: first.directKeyHash, createdByUserId: A,
            createdDate: ec.user.nowTimestamp, lastEventSeq: 0, lastEventDate: ec.user.nowTimestamp}, true, null, null)
        let refused = false
        try { ec.transaction.runRequireNew(10, "spec twin direct room", () => twin.create()) } catch (e) { refused = true }
        ec.message.clearErrors()
        call(CHAT + "redact#Message", {chatRoomId: room.chatRoomId, eventSeq: sent.eventSeq})
        return {room, again, sent, found, first, refused, after: named(B).filter((row) => row.chatRoomId === room.chatRoomId).length}
    },
    then({room, again, sent, found, first, refused, after}) {
        again.chatRoomId == room.chatRoomId
        first.directKeyHash == ec.resource.digestText([A, B].sort().join(","))
        found.length == 1
        found[0].eventSeq == sent.eventSeq
        found[0].recordSeq == 1
        refused == true
        after == 0
    },
})
