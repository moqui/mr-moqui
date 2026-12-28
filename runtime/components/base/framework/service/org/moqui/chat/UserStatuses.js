/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/**
 * The presence and status of users as they are, whoever asks. Who may be told is the caller's to decide: get#UserStatuses
 * answers an account from outside its own alone, and publish#UserStatus needs everybody's, since an outside account that
 * hangs up changes the status of the colleague it spoke with. It is a script and not a parameter of the service, so no
 * request can ask for the unfiltered answer.
 */
const {toMillis} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
/** Without a heartbeat for this long a user is offline. */
const OFFLINE_AFTER = 3 * 60000
const CODES = {UpsOnline: "online", UpsAway: "away", UpsDnd: "dnd", UpsInvisible: "invisible"}

/** statusMap of the users `ids`, and myStatus when `me`, who asks, is one of them; both as get#UserStatuses describes them. */
function statusesOf(ids, me = null) {
    const statusMap = {}
    let myStatus = null
    if (!ids.length) return {statusMap, myStatus}
    const now = Number(ec.user.nowTimestamp)
    const rows = {}
    for (const row of ec.entity.find("moqui.security.UserStatus").condition("userId", "in", ids).disableAuthz().list()) rows[row.userId] = row
    const awayMinutes = {}
    for (const pref of ec.entity
        .find("moqui.security.UserPreference")
        .condition("userId", "in", ids)
        .condition("preferenceKey", "CHAT_AUTO_AWAY_MINUTES")
        .disableAuthz()
        .list()) {
        const minutes = Number(pref.preferenceValue)
        if (minutes > 0) awayMinutes[pref.userId] = minutes
    }
    for (const id of ids) {
        const row = rows[id]
        const minutes = awayMinutes[id] || 10
        const expired = row && row.clearAtDate && toMillis(row.clearAtDate) <= now
        const chosen = row && !expired ? row.statusEnumId || "UpsOnline" : "UpsOnline"
        const seen = row ? toMillis(row.lastSeenDate) : null
        const active = row ? toMillis(row.lastActiveDate) : null
        let presence
        if (!seen || now - seen > OFFLINE_AFTER || chosen === "UpsInvisible") presence = "offline"
        else if (chosen === "UpsDnd") presence = "dnd"
        else if (chosen === "UpsAway") presence = "away"
        else if (!active || now - active >= minutes * 60000) presence = "away"
        else presence = "online"
        const item = {
            userId: id,
            presence,
            statusText: row && !expired ? (row.statusText ?? null) : null,
            emoji: row && !expired ? (row.emoji ?? null) : null,
            clearAtDate: row && !expired ? toMillis(row.clearAtDate) : null,
            inCall: !!row && row.inCall === "Y",
            lastActiveDate: active
        }
        // an offline (or invisible) user's activity and call are not told to others
        if (presence === "offline" && id !== me) {
            item.inCall = false
            item.lastActiveDate = null
        }
        statusMap[id] = item
        if (id === me)
            myStatus = {
                ...item,
                statusEnumId: chosen,
                status: CODES[chosen] || "online",
                autoAwayMinutes: minutes,
                connected: !!seen && now - seen <= OFFLINE_AFTER
            }
    }
    return {statusMap, myStatus}
}

;({statusesOf})
