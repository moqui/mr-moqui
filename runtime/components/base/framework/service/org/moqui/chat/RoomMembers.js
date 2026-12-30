/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/**
 * A room whose people an application keeps by a record of its own: the room of a household, whose members are in it for as
 * long as they are in the household (org.moqui.chat.ChatServices keep#RoomMember, which the application calls with
 * authorization disabled as its record changes; no request reaches it, and make#KeptRoom makes such a room). Nobody adds or takes out anybody here, so no member
 * is asked for the right to, and the room's event names nobody who did.
 */
const {find, uncheckedCall} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const ROOM = "moqui.chat.ChatRoom"
const MEMBER = "moqui.chat.ChatRoomMember"
const INVITE = "moqui.chat.ChatRoomInvite"
const CHAT = "org.moqui.chat.ChatServices."
const ROLES = ["CmrOwner", "CmrModerator", "CmrMember"]

const event = (chatRoomId, userId, content, more = {}) =>
    uncheckedCall(CHAT + "append#Event", {
        chatRoomId,
        eventTypeEnumId: "CetMembership",
        senderUserId: userId,
        content: {userId, byUserId: null, ...content},
        ...more
    })
const push = (userId, message) =>
    uncheckedCall(CHAT + "push#Signal", {topic: "chatUser:" + userId, userIdList: [userId], message: {kind: "room", ...message}})

const internal = () => {
    if (!ec.artifactExecution.authzDisabled()) throw new Error("Only the application that keeps the room does this")
}

/** A private room with nobody in it yet, made for createdByUserId: whom the application keeps in it comes in by keep. */
function make({roomName, createdByUserId}) {
    internal()
    const now = ec.user.nowTimestamp
    const room = ec.entity.makeValue(ROOM)
    room.setSequencedIdPrimary()
    room.setAll({
        roomTypeEnumId: "CrtPrivate",
        roomName,
        visibilityEnumId: "CrvMembers",
        createdByUserId,
        createdDate: now,
        lastEventSeq: 0,
        lastEventDate: now
    }).create()
    return {chatRoomId: room.chatRoomId}
}

/** Whether somebody is out because the application took them out: their own row says so, where the chat has who did. */
const keptOut = row => !!row.leftDate && row.removedByUserId === row.userId

/**
 * Has userId be in the room with roleEnumId (CmrOwner, CmrModerator, CmrMember), or out of it with none. Somebody who left by
 * themselves, or whom a member took out, stays out until a member adds them, or the application had them out in between. An
 * agent stays what it is. Who is to be out loses the invites to the room that they have not answered, whether they were ever in it
 * or not. Out: changed (in, out, role), or null where nothing was to do.
 */
function keep({chatRoomId, userId, roleEnumId}) {
    internal()
    if (roleEnumId && !ROLES.includes(roleEnumId)) throw new Error(`Unknown member role ${roleEnumId}`)
    // before the room is held, as accept#RoomInvite holds the invite and then the room
    if (!roleEnumId) endInvites({chatRoomId, userId})
    // the room is held, so two that come at once are numbered one after the other
    const room = find(ROOM).condition({chatRoomId}).forUpdate(true).one()
    // nobody comes into an archived room, and who is to be out of it reads it no more
    if (!room || (room.archivedDate && roleEnumId)) return {changed: null}
    const row = find(MEMBER).condition({chatRoomId, userId}).forUpdate(true).one()
    if (row?.roleEnumId === "CmrAgent") return {changed: null}
    if (!roleEnumId) return {changed: leave(room, row)}
    if (!row || keptOut(row)) return {changed: join(room, row, userId, roleEnumId)}
    return {changed: row.leftDate || row.roleEnumId === roleEnumId ? null : setRole(row, roleEnumId)}
}

function join({chatRoomId, lastEventSeq}, row, userId, roleEnumId) {
    const lastSeq = Number(lastEventSeq || 0)
    const fields = {leftDate: null, joinedDate: ec.user.nowTimestamp, roleEnumId, removedByUserId: null, addedByUserId: null}
    if (row) {
        row.setAll({...fields, lastReadEventSeq: Math.max(Number(row.lastReadEventSeq || 0), lastSeq)})
        row.update()
    } else {
        const level = uncheckedCall(CHAT + "get#DefaultNotifyLevels", {userIdList: [userId]}).levelMap?.[userId]
        const chatActorId = uncheckedCall(CHAT + "get#LocalActors", {userIdList: [userId]}).actorMap?.[userId]
        ec.entity
            .makeValue(MEMBER)
            .setAll({
                chatRoomId,
                chatActorId,
                userId,
                ...fields,
                lastReadEventSeq: lastSeq,
                notificationLevelEnumId: level || "CnlAll",
                isPinned: "N",
                isMuted: "N"
            })
            .create()
    }
    const {eventSeq, memberUserIdList} = event(chatRoomId, userId, {action: "join", roleEnumId}, {noUserChanges: true})
    find(MEMBER).condition({chatRoomId, userId}).updateAll({lastReadEventSeq: eventSeq})
    uncheckedCall(CHAT + "record#UserChange", {
        changeList: [
            {userIdList: memberUserIdList, changeKind: "room", chatRoomId, eventSeq, change: {reason: "members"}},
            {
                userIdList: [userId],
                changeKind: "membership",
                chatRoomId,
                eventSeq,
                change: {member: true, roleEnumId, action: "joined", byUserId: null},
                pushMessage: {kind: "room", action: "joined", chatRoomId}
            }
        ]
    })
    return "in"
}

function setRole(row, roleEnumId) {
    const {chatRoomId, userId} = row
    row.set("roleEnumId", roleEnumId)
    row.update()
    const {changeSeqMap} = event(chatRoomId, userId, {action: "role", roleEnumId, automatic: true})
    push(userId, {action: "role", chatRoomId, changeSeq: changeSeqMap?.[userId] ?? null})
    return "role"
}

/** Ends the personal invites to the room that somebody has not answered, as they are taken out of it (remove#Member, keep): it takes
 * a new invite, or a member who adds them, to be back. */
const endInvites = ({chatRoomId, userId}) =>
    find(INVITE)
        .condition({chatRoomId, userId, statusId: "CriPending"})
        .updateAll({statusId: "CriExpired", decidedDate: ec.user.nowTimestamp})

/** As remove#Member has a member taken out: of the room, of its call that goes on, of its boards and of the live locations others
 * share in it. One who is out already is out by the application from now on, and comes in again as it says. */
function leave({chatRoomId}, row) {
    if (!row || keptOut(row)) return null
    const {userId} = row
    const wasIn = !row.leftDate
    if (wasIn) row.set("leftDate", ec.user.nowTimestamp)
    row.set("removedByUserId", userId)
    row.update()
    if (!wasIn) return null
    const after = (name, more = {}) =>
        ec.service
            .special()
            .name(name)
            .parameters({chatRoomId, userId, ...more})
            .registerOnCommit()
    after("org.moqui.chat.ChatLocationServices.revoke#LiveAudience")
    after("org.moqui.call.CallServices.leave#RoomCalls", {removed: true})
    if (ec.factory.hasFeature("collab"))
        ec.service
            .sync()
            .name("org.moqui.resource.CollabServices.recheck#MeetingBoards")
            .parameter("chatRoomId", chatRoomId)
            .disableAuthz()
            .call()
    const {changeSeqMap} = event(chatRoomId, userId, {action: "leave"})
    push(userId, {action: "left", chatRoomId, changeSeq: changeSeqMap?.[userId] ?? null})
    uncheckedCall(CHAT + "publish#ChatCounts", {userIdList: [userId]})
    return "out"
}

;({make, keep, endInvites})
