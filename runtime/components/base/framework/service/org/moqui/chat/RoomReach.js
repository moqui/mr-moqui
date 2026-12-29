// Whom somebody reaches by the chat rooms they share, and the rule of a guarded account that stands on it
// (docs/ai/Guarded-Accounts.md): ChatServices get#RefusedUsers and Calls.js refusedTargets ask here. CC0 plus patent grant.
const {find, unique} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const accountPolicy = ec.resource.script("component://framework/service/org/moqui/agent/AccountPolicy.js")
const ROOM = "moqui.chat.ChatRoom"
const MEMBER = "moqui.chat.ChatRoomMember"

// Those of userIds who are in a room that userId is in; a direct room counts also once one of its people left it. counting, if given, answers
// which of the rooms (a list of ids) count.
function sharing(userId, userIds, counting = null) {
    const mine = Array.from(find(MEMBER, {userId}).selectField("chatRoomId").selectField("leftDate").list())
    const roomIds = unique(mine.map(row => row.chatRoomId))
    if (!roomIds.length || !userIds.length) return new Set()
    const directRooms = find(ROOM, {roomTypeEnumId: "CrtDirect"}).condition("chatRoomId", "in", roomIds).selectField("chatRoomId").list()
    const direct = new Set(Array.from(directRooms).map(row => row.chatRoomId))
    const isIn = row => !row.leftDate || direct.has(row.chatRoomId)
    const isInNow = unique(mine.filter(isIn).map(row => row.chatRoomId))
    const current = counting ? counting(isInNow) : isInNow
    if (!current.length) return new Set()
    const theirs = find(MEMBER)
        .condition("chatRoomId", "in", current)
        .condition("userId", "in", userIds)
        .selectField("chatRoomId")
        .selectField("userId")
        .selectField("leftDate")
        .list()
    return new Set(
        Array.from(theirs)
            .filter(isIn)
            .map(row => row.userId)
    )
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

;({sharing, guardedRefused})
