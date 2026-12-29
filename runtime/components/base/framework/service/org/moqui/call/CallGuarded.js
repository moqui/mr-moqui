// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Guarded accounts in calls (docs/ai/Guarded-Accounts.md): the people of a call around whom there are no captions, no
// transcript, summary or voice agent, whoever asks (ChatServices.get#GuardedUsers says who they are: not those whose policy
// allows them around the account). Somebody in a call with no account signed in, a guest or a phone, cannot be told to be one.

const PARTICIPANT = "moqui.call.CallParticipant"
const LEG = "moqui.call.CallLeg"

const {find} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")

/** Those of userIds who are guarded accounts; all of them when it cannot be told. */
function guarded(userIds) {
    const ids = Array.from(new Set(userIds.filter(id => id)))
    if (!ids.length) return []
    const out = ec.service
        .sync()
        .name("org.moqui.chat.ChatServices.get#GuardedUsers")
        .parameter("userIdList", ids)
        .disableAuthz()
        .call()
    return out ? Array.from(out.guardedUserIdList || []) : ids
}

/** The users of a call's participants with a leg that takes conditions. */
function usersWithLeg(callSessionId, condition) {
    const legs = Array.from(
        condition(find(LEG).condition("callSessionId", callSessionId)).selectField("callParticipantId").list()
    )
    const ids = Array.from(new Set(legs.map(leg => leg.callParticipantId).filter(id => id)))
    if (!ids.length) return []
    return Array.from(find(PARTICIPANT).condition("callParticipantId", "in", ids).selectField("userId").list()).map(p => p.userId)
}

/** The guarded accounts in the call now. */
function inCall(callSessionId) {
    return guarded(usersWithLeg(callSessionId, legs => legs.condition("statusId", "ClsAnswered")))
}

/**
 * inCall by the rows themselves, past the entity cache. recheck#GuardedCalls runs as a change of them commits, which may be before the cache that
 * get#GuardedUsers answers from is cleared. The rule is that of crates/moqui-core/src/user/models.rs no_models_around.
 */
function inCallByRows(callSessionId) {
    const ids = Array.from(
        new Set(usersWithLeg(callSessionId, legs => legs.condition("statusId", "ClsAnswered")).filter(id => id))
    )
    if (!ids.length) return []
    const now = new Date()
    const open = (entity, conditions) =>
        find(entity).condition(conditions).conditionDate("fromDate", "thruDate", now).useCache(false)
    const grants = open("moqui.security.UserGroupPermission", {userPermissionId: "GUARDED_ACCOUNT"}).list()
    const groupIds = Array.from(grants, row => row.userGroupId)
    if (!groupIds.length) return []
    const members = open("moqui.security.UserGroupMember", {})
        .condition("userId", "in", ids)
        .condition("userGroupId", "in", groupIds)
        .list()
    const policies = find("moqui.agent.AgentUserPolicy").condition("userId", "in", ids).useCache(false).list()
    const allowed = Array.from(policies).filter(row => row.allowAgentsAround === "Y" && row.disabled !== "Y")
    const allowedIds = new Set(allowed.map(row => row.userId))
    return Array.from(new Set(Array.from(members, row => row.userId))).filter(id => !allowedIds.has(id))
}

/** The guarded accounts who are in the call, or members of its room (session: its CallSession). */
function around(session) {
    const here = inCall(session.callSessionId)
    if (here.length || !session.chatRoomId) return here
    return guarded(
        Array.from(
            find("moqui.chat.ChatRoomMember")
                .condition({chatRoomId: session.chatRoomId, leftDate: null})
                .selectField("userId")
                .list()
        ).map(member => member.userId)
    )
}

/**
 * The guarded accounts who were in the call at some time: whose voices its recording and its voicemail may have. By its legs, and
 * by its people's logs, which stay with the call when a merge takes the legs into another one (Calls.js mergeInto).
 */
function heardIn(callSessionId) {
    if (!callSessionId) return []
    const logged = Array.from(
        find("moqui.call.CallUserLog")
            .condition("callSessionId", callSessionId)
            .condition("outcomeEnumId", "in", ["CuoPlaced", "CuoAnswered"])
            .selectField("userId")
            .list()
    ).map(log => log.userId)
    return guarded(logged.concat(usersWithLeg(callSessionId, legs => legs.condition("answeredDate", "!=", null))))
}

;({inCall, inCallByRows, around, heardIn})
