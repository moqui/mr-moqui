// Whom somebody reaches by the chat rooms they share, and the rule of a guarded account that stands on it
// (docs/ai/Guarded-Accounts.md): ChatServices get#RefusedUsers and Calls.js refusedTargets ask here. CC0 plus patent grant.
const {find, rowsIn, unique} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const accountPolicy = ec.resource.script("component://framework/service/org/moqui/agent/AccountPolicy.js")
const ROOM = "moqui.chat.ChatRoom"
const MEMBER = "moqui.chat.ChatRoomMember"

// Those of userIds who are in a room that userId is in; a direct room counts also once one of its people left it. counting, if given, answers
// which of the rooms (a list of ids) count; it is asked of those alone that one of userIds is in.
function sharing(userId, userIds, counting = null) {
    const mine = Array.from(find(MEMBER, {userId}).selectField("chatRoomId").selectField("leftDate").list())
    const roomIds = unique(mine.map(row => row.chatRoomId))
    if (!roomIds.length || !userIds.length) return new Set()
    const directRooms = find(ROOM, {roomTypeEnumId: "CrtDirect"}).condition("chatRoomId", "in", roomIds).selectField("chatRoomId").list()
    const direct = new Set(Array.from(directRooms).map(row => row.chatRoomId))
    const isIn = row => !row.leftDate || direct.has(row.chatRoomId)
    const current = unique(mine.filter(isIn).map(row => row.chatRoomId))
    if (!current.length) return new Set()
    const theirs = find(MEMBER)
        .condition("chatRoomId", "in", current)
        .condition("userId", "in", userIds)
        .selectField("chatRoomId")
        .selectField("userId")
        .selectField("leftDate")
        .list()
    const both = Array.from(theirs).filter(isIn)
    const counts = counting ? new Set(counting(unique(both.map(row => row.chatRoomId)))) : null
    return new Set(both.filter(row => !counts || counts.has(row.chatRoomId)).map(row => row.userId))
}
/**
 * Those of userIds whom userId does not reach since one of the two is a guarded account: they share no room, and no app's provider
 * says that they may be reached (allowed, the allowedUserIdList of call#Providers).
 */
function guardedRefused(userId, userIds, allowed) {
    const vouched = new Set(Array.from(allowed || []).map(String))
    const asked = userIds.filter(id => id !== userId && !vouched.has(id))
    if (!asked.length) return []
    const guarded = accountPolicy.guardedAmong([userId].concat(asked))
    const strangers = guarded.has(userId) ? asked : asked.filter(id => guarded.has(id))
    if (!strangers.length) return []
    const shared = sharing(userId, strangers)
    return strangers.filter(id => !shared.has(id))
}
// Of chat rooms those whose only people are two, or one, as a Map from the room to these people's accounts: rooms that take in only whom a member adds, a direct
// one, a private one or one of a type that an application adds, and none that is public or of a record. In them are the current members, and in a direct room whoever was
// in it, as a message brings them back. An agent, a device and a closed account are nobody, and the accounts of one person are one; somebody of another network is a person.
const MOST = 2
function roomsOfTwo(chatRoomIds) {
    const isByMembers = row =>
        !["CrtPublic", "CrtRecord"].includes(row.roomTypeEnumId) &&
        (!row.visibilityEnumId || row.visibilityEnumId === "CrvMembers") &&
        !row.recordEntityName
    const rooms = new Map(
        rowsIn(ROOM, "chatRoomId", unique(chatRoomIds))
            .filter(isByMembers)
            .map(row => [row.chatRoomId, row])
    )
    if (!rooms.size) return new Map()
    const isIn = row => row.roleEnumId !== "CmrAgent" && (!row.leftDate || rooms.get(row.chatRoomId).roomTypeEnumId === "CrtDirect")
    const members = rowsIn(MEMBER, "chatRoomId", Array.from(rooms.keys())).filter(isIn)
    const userIds = unique(members.map(row => row.userId).filter(Boolean))
    const accounts = new Map(rowsIn("moqui.security.UserAccount", "userId", userIds).map(row => [row.userId, row]))
    const agents = new Set(rowsIn("moqui.agent.AgentDefinition", "chatUserId", userIds).map(row => row.chatUserId))
    const personOf = ({userId, chatActorId}) => {
        if (!userId) return "actor " + chatActorId
        const account = accounts.get(userId)
        if (!account || account.disabled === "Y" || account.displayAccount === "Y" || agents.has(userId)) return null
        return account.partyId ? "party " + account.partyId : "user " + userId
    }
    const found = new Map()
    for (const chatRoomId of rooms.keys()) {
        const people = members.filter(row => row.chatRoomId === chatRoomId && personOf(row))
        if (unique(people.map(personOf)).length <= MOST) found.set(chatRoomId, people.map(row => row.userId).filter(Boolean))
    }
    return found
}

;({sharing, guardedRefused, roomsOfTwo})
