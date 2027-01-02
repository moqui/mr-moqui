// Shared live location (plans/archive/Location-Sharing.md §1, §3.2; LocationServices.xml): the owner's shares, the reads of
// their current audience, the reports and the hourly clean. Every function checks the caller itself: the owner for a
// change or a report, the current audience (a user whose entry is not revoked, a member of a group whose entry is not
// revoked whom the owner's adding of the group reached, while that membership row is current) for a read, and answers
// anyone else, an ADMIN included, as not found. No position goes to a log, an error message, an audited field or a
// cache: a refusal names its reason only.

const SHARE = "moqui.maps.LocationShare"
const AUDIENCE = "moqui.maps.LocationShareAudience"
const AUDIENCE_MEMBER = "moqui.maps.LocationShareAudienceMember"
const LATEST = "moqui.maps.LocationLatest"
const TRAIL = "moqui.maps.LocationTrailPoint"
const XMPP_LATEST = "moqui.maps.LocationXmppLatest"
const ACCOUNT = "moqui.security.UserAccount"
const GROUP_MEMBER = "moqui.security.UserGroupMember"
const CHAT_ROOM = "moqui.chat.ChatRoom"
const CHAT_MEMBER = "moqui.chat.ChatRoomMember"
const CHAT_BLOCKS = "component://framework/service/org/moqui/chat/ChatBlocks.js"
const HOUR = 3600000
const DAY = 86400000
const LIST_MAX = 200
const TRAIL_PAGE_MAX = 1000
// a device's clock a little ahead of the server's is not a position in the future
const FUTURE_SKEW_MILLIS = 60000
// about 1.1 km of latitude, and as near that of longitude as the latitude gives
const APPROXIMATE_DEGREES = 0.01
const APPROXIMATE_ACCURACY = 1000
// a fix keeps the last cell reported until it is more than a quarter of a cell inside another one
const APPROXIMATE_KEEP_CELLS = 0.75
const MINUTE = 60000
// the hourly clean takes its shares in batches, each stage at most this long a run
const CLEAN_BATCH = 500
const CLEAN_STAGE_MILLIS = 2 * 60000
const PRECISIONS = ["LspExact", "LspApproximate"]
// a guest link (plans/archive/Location-Sharing.md §3.7): the public page's route (tools MoquiConf.xml token-route location), the
// selector's length, and what a selector or a secret may be (randomString's URL-safe letters)
const LINK_ROUTE = "/location/"
const LINK_SELECTOR_LENGTH = 16
const LINK_PART = /^[A-Za-z0-9_-]{8,64}$/

const {blank, text, yes, find, toMillis: millis, nowMillis} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const round6 = value => Math.round(value * 1e6) / 1e6

/** A whole-number setting of the location conf element; the fallback when it is not set or not a whole number. */
function setting(name, fallback) {
    const value = text(ec.factory.getConfValue("location@" + name))
    const number = Number(value)
    return value !== "" && Number.isInteger(number) && number >= 0 ? number : fallback
}

/** location@allow-ongoing: whether a share may run until its owner stops it, its end moved forward. */
const ongoingAllowed = () => text(ec.factory.getConfValue("location@allow-ongoing")).toLowerCase() === "true"
/** The window an ongoing share's end stays within: location@max-share-hours, in milliseconds. */
const windowMillis = () => setting("max-share-hours", 24) * HOUR

/**
 * Whether a chat room is of an invite-only type: its ChatRoomType value's optionValue is invite-only, as an app marks a
 * type whose members come in only by an accepted invite (ChatInviteOnly.eecas.xml). Only such a room is a share's
 * audience (LsaChatRoom), so a live audience grows only by a person's accepted invite.
 */
function inviteOnlyRoom(room) {
    if (!room || blank(room.roomTypeEnumId)) return false
    const type = find("moqui.basic.Enumeration").condition("enumId", room.roomTypeEnumId).one()
    return !!type && type.enumTypeId === "ChatRoomType" && text(type.optionValue) === "invite-only"
}

function refuse(reasonCode, message, statusCode) {
    ec.message.addError(ec.l10n.localize(message))
    return statusCode ? {reasonCode, statusCode} : {reasonCode}
}
const notFound = statusCode => refuse("SHARE_NOT_FOUND", "Location share not found", statusCode)

/** A share by its id; with ownerUserId only that owner's, so a lock is never taken on another person's row. */
function shareOf(shareId, forUpdate, ownerUserId) {
    if (blank(shareId)) return null
    let share = find(SHARE).condition("locationShareId", text(shareId))
    if (ownerUserId) share = share.condition("ownerUserId", ownerUserId)
    return share.forUpdate(!!forUpdate).one()
}

/** The end of a share: its thruDate, or when it was stopped. */
function endOf(share) {
    const thru = millis(share.thruDate)
    const revoked = millis(share.revokedDate)
    return revoked != null && revoked < thru ? revoked : thru
}
const isActive = (share, now) =>
    share != null && share.revokedDate == null && share.endedDate == null && millis(share.thruDate) > now

/**
 * The device this request comes from: the id of the device key that signed it in (ec.user.loginKeyId, the key's stored
 * hash, never the key), or null for any other login (a browser page). A share records the device it is sent from, and
 * takes reports from that device's requests only (plans/archive/Location-Sharing.md §3.1, §3.4).
 */
function deviceKeyId() {
    return text(ec.user.loginKeyKind) === "device" ? text(ec.user.loginKeyId) || null : null
}

/** The name the owner gave the device a share is sent from (UserLoginKey.deviceName), or null. */
function deviceNameOf(userLoginKeyId) {
    if (!userLoginKeyId) return null
    const row = find("moqui.security.UserLoginKey").condition("loginKey", userLoginKeyId).selectField("deviceName").one()
    return row ? text(row.deviceName) || null : null
}

/**
 * Whether the share is sent from this request's device, or from a page (no device) and so is the request. A renewed
 * device key's predecessor counts while it still signs in (its few minutes' grace): a report on its way as the key was
 * renewed is the same device's.
 */
function sentFromHere(share) {
    const device = deviceKeyId()
    return (share.userLoginKeyId || null) === device || (device != null && share.renewedFromKeyId === device)
}

/** A report from a device (or a page) the share is not sent from. */
const refuseOther = () =>
    refuse("OTHER_DEVICE", "Another device sends this share's location: choose Send from this device to send it from here", 409)

/** The caller's own share, else null: another person's share is the same as none. */
function ownShare(shareId, forUpdate) {
    const me = ec.user.userId
    if (!me) return null
    const share = shareOf(shareId, forUpdate, me)
    return share && share.ownerUserId === me ? share : null
}

/** The groups a user is a member of now. */
function currentGroupIds(userId, groupIds) {
    if (!userId || (groupIds && !groupIds.length)) return []
    let members = find(GROUP_MEMBER).condition("userId", userId).conditionDate("fromDate", "thruDate", null)
    if (groupIds) members = members.condition("userGroupId", "in", groupIds)
    return Array.from(new Set(Array.from(members.selectField("userGroupId").list()).map(row => row.userGroupId)))
}

const activeAudience = shareId => Array.from(find(AUDIENCE).condition("locationShareId", shareId).condition("revokedDate", null).list())

/**
 * The users a group entry reaches: those of its snapshot (LocationShareAudienceMember, the members the owner's adding
 * of the group reached, written only by create#Share and update#Share) while the membership row the snapshot names is
 * current. A membership row written by anyone else (an administrator, an app or household organizer, with whatever
 * dates or stamps) adds nobody, and a member taken out drops out at once. Reopening the same period can let
 * the same person back. Deleting the period drops the snapshot, even if the id is subsequently reused.
 * With userId, that user only; with reachedBy, those reached by that time (epoch millis). A legacy snapshot with no
 * period id needs the owner to add the group again.
 */
function groupEntryUserIds(row, userId, reachedBy) {
    let snapshot = find(AUDIENCE_MEMBER).condition("locationShareId", row.locationShareId).condition("audienceSeqId", row.audienceSeqId)
    if (userId) snapshot = snapshot.condition("userId", userId)
    const held = new Map()
    for (const member of snapshot.selectField("userId,userGroupMemberId,reachedDate").list())
        if (member.userGroupMemberId && (reachedBy == null || (millis(member.reachedDate ?? row.fromDate) ?? 0) <= reachedBy))
            held.set(member.userId, member.userGroupMemberId)
    if (!held.size) return []
    const current = find(GROUP_MEMBER)
        .condition("userGroupId", row.userGroupId)
        .condition("userId", "in", Array.from(held.keys()))
        .conditionDate("fromDate", "thruDate", null)
        .selectField("userId,userGroupMemberId")
        .list()
    return Array.from(current)
        .filter(member => held.get(member.userId) === member.userGroupMemberId)
        .map(member => member.userId)
}

/**
 * The snapshot of a group entry, written at the owner's act: the group's current members but the owner, each with the
 * membership row that makes them one (its id), less every one the chat directory refuses the owner at this act
 * (ChatServices.get#RefusedUsers with blocks: the chat-target hooks, the external-caller rule and the people who
 * blocked the owner; one blocked later is applied at the next re-add, as for a direct user). It replaces an earlier
 * snapshot of the entry. The caller is the owner. A member reaches the share only while that same membership row is
 * current: one removed and put back by a new row is not, until the owner adds the group again. False when the
 * directory's check failed, its error left in ec.message.
 */
function snapshotGroup(share, row) {
    const periods = new Map()
    for (const member of find(GROUP_MEMBER)
        .condition("userGroupId", row.userGroupId)
        .conditionDate("fromDate", "thruDate", null)
        .selectField("userId,userGroupMemberId,fromDate")
        .orderBy("fromDate")
        .forUpdate(true)
        .list())
        if (member.userId && member.userGroupMemberId && member.userId !== share.ownerUserId)
            periods.set(member.userId, member)
    const members = Array.from(periods.keys())
    let refused = new Set()
    if (members.length) {
        const out = ec.service
            .sync()
            .name("org.moqui.chat.ChatServices.get#RefusedUsers")
            .parameters({userIdList: members, blocks: true, answerWithAuthzOff: true})
            .call()
        if (ec.message.hasError()) return false
        refused = new Set(Array.from((out && out.refusedUserIdList) || []).map(String))
    }
    // when each member was first reached by this entry, kept for one already in its snapshot by the same membership row:
    // a person who left and came back by a new row is reached again from now, so a position reported before a person
    // was reached (or while they were out) never reaches them (plans/archive/Location-Sharing.md §3.4)
    const reached = {}
    for (const held of find(AUDIENCE_MEMBER).condition("locationShareId", share.locationShareId).condition("audienceSeqId", row.audienceSeqId)
        .selectField("userId,userGroupMemberId,reachedDate").list())
        if (held.reachedDate != null && held.userGroupMemberId && held.userGroupMemberId === periods.get(held.userId)?.userGroupMemberId)
            reached[held.userId] = held.reachedDate
    const now = new Date(nowMillis())
    find(AUDIENCE_MEMBER).condition("locationShareId", share.locationShareId).condition("audienceSeqId", row.audienceSeqId).deleteAll()
    for (const userId of members.filter(id => !refused.has(id)))
        ec.entity
            .makeValue(AUDIENCE_MEMBER)
            .setAll({locationShareId: share.locationShareId, audienceSeqId: row.audienceSeqId, userId,
                userGroupMemberId: periods.get(userId).userGroupMemberId, memberFromDate: periods.get(userId).fromDate,
                reachedDate: reached[userId] || now})
            .create()
    return true
}
const groupCheckFailed = () => ({reasonCode: "GROUP_CHECK_FAILED"})

/**
 * Of ownerUserIds those whose shares do not reach userId by the person's own name now, as an application has it
 * (get#HiddenOwners, which hides nobody by itself): asked where a share is read and where it is pushed. When it cannot be
 * told, all of them.
 */
function hiddenOwners(userId, ownerUserIds) {
    const ids = Array.from(new Set(ownerUserIds))
    if (!userId || !ids.length) return new Set()
    const out = ec.service
        .sync()
        .name("org.moqui.maps.LocationServices.get#HiddenOwners")
        .parameters({userId, ownerUserIdList: ids})
        .disableAuthz()
        .call()
    return new Set(out ? Array.from(out.hiddenOwnerUserIdList || []).map(String) : ids)
}
const isHiddenFrom = (share, userId) => hiddenOwners(userId, [share.ownerUserId]).has(share.ownerUserId)
/** Of chat rooms those whose only people are two (get#RoomsOfTwo), whose entry names a person as the person's own does. */
function roomsOfTwo(chatRoomIds) {
    if (!chatRoomIds.length) return new Set()
    const out = ec.service.sync().name("org.moqui.chat.ChatServices.get#RoomsOfTwo").parameters({chatRoomIdList: chatRoomIds}).disableAuthz().call()
    return new Set(out ? Array.from(out.roomList || []).map(room => room.chatRoomId) : chatRoomIds)
}

/**
 * The users a chat room entry reaches now (LsaChatRoom): the room's current members (not left, the room not out of their
 * sight by a block or the spam filter), read at each read and push, so a person who joins is reached at the next one
 * with no audience row written, and one who leaves, is taken out or blocks the room is not; never the owner, and nobody
 * the owner blocked or who blocked the owner; in a room whose only people are two not one whom the owner's shares do not reach by name
 * (hiddenOwners). An archived room reaches nobody while it is archived; out of the archive again, its members see a trail
 * kept meanwhile too, as the share was with the room all along (reachedAt goes by the entry's date). With userId, that user only; with reachedBy, those
 * who had joined by that time (epoch millis).
 */
function roomEntryUserIds(share, row, userId, reachedBy) {
    if (blank(row.chatRoomId)) return []
    const room = find(CHAT_ROOM).condition("chatRoomId", row.chatRoomId).one()
    if (!room || room.archivedDate != null) return []
    let members = find(CHAT_MEMBER).condition("chatRoomId", row.chatRoomId).condition("leftDate", null).condition("filterEnumId", null)
    if (userId) members = members.condition("userId", userId)
    const ids = Array.from(
        new Set(
            Array.from(members.selectField("userId,joinedDate").list())
                .filter(member => reachedBy == null || (millis(member.joinedDate) ?? 0) <= reachedBy)
                .map(member => member.userId)
                .filter(id => id && id !== share.ownerUserId)
        )
    )
    if (!ids.length) return []
    const blocks = ec.resource.script(CHAT_BLOCKS)
    const blocked = new Set(Array.from(blocks.execute("blockedBy", {userId: share.ownerUserId}).userIdList || []))
    const blockers = new Set(
        Array.from(blocks.execute("blockersOf", {senderUserId: share.ownerUserId, userIdList: ids}).userIdList || [])
    )
    const open = ids.filter(id => !blocked.has(id) && !blockers.has(id))
    return open.length && roomsOfTwo([row.chatRoomId]).size ? open.filter(id => !isHiddenFrom(share, id)) : open
}

/**
 * The users a share reaches now: its users whose entries are not revoked and who are not kept from its owner's (hiddenOwners), its groups' members and its rooms' members as
 * above, but its owner. With reachedBy (epoch millis), those of them it had reached by then.
 */
function currentUserIds(share, reachedBy) {
    const ids = new Set()
    for (const row of activeAudience(share.locationShareId)) {
        if (reachedBy != null && (millis(row.fromDate) ?? 0) > reachedBy && row.audienceTypeEnumId !== "LsaUserGroup") continue
        if (row.audienceTypeEnumId === "LsaUser" && row.userId && !isHiddenFrom(share, row.userId)) ids.add(row.userId)
        if (row.audienceTypeEnumId === "LsaUserGroup" && row.userGroupId) for (const id of groupEntryUserIds(row, null, reachedBy)) ids.add(id)
        if (row.audienceTypeEnumId === "LsaChatRoom" && row.chatRoomId) for (const id of roomEntryUserIds(share, row, null, reachedBy)) ids.add(id)
    }
    ids.delete(share.ownerUserId)
    return Array.from(ids)
}

/**
 * When the share's current audience first reached the user, epoch millis, or null when it does not: the earliest of
 * its entries that reach them (a person's entry when it was added; a group's snapshot when it first held them). A viewer
 * sees the latest position and the trail only from then on, so no position reported before a person was added reaches
 * them (plans/archive/Location-Sharing.md §3.4).
 */
function reachedAt(share, userId) {
    if (!userId || userId === share.ownerUserId) return null
    let earliest = null
    const sooner = at => {
        if (at != null && (earliest == null || at < earliest)) earliest = at
    }
    for (const row of activeAudience(share.locationShareId)) {
        if (row.audienceTypeEnumId === "LsaUser" && row.userId === userId && !isHiddenFrom(share, userId)) sooner(millis(row.fromDate) ?? nowMillis())
        if (row.audienceTypeEnumId === "LsaUserGroup" && row.userGroupId && groupEntryUserIds(row, userId).length) {
            const held = find(AUDIENCE_MEMBER).condition({locationShareId: share.locationShareId, audienceSeqId: row.audienceSeqId, userId}).one()
            sooner(held && held.reachedDate != null ? millis(held.reachedDate) : millis(row.fromDate) ?? nowMillis())
        }
        // a room's member from when they joined, or from the entry's adding when they were in it before
        if (row.audienceTypeEnumId === "LsaChatRoom" && row.chatRoomId && roomEntryUserIds(share, row, userId).length) {
            const member = find(CHAT_MEMBER).condition({chatRoomId: row.chatRoomId, userId}).selectField("joinedDate").one()
            const from = millis(row.fromDate) ?? nowMillis()
            const joined = member && member.joinedDate != null ? millis(member.joinedDate) : null
            sooner(joined != null && joined > from ? joined : from)
        }
    }
    return earliest
}

/**
 * The earliest time a position may have been taken at for a viewer reached at `reached`: that time, or its minute for an
 * approximate share, whose positions have the minute they were taken in.
 */
const takenFrom = (share, reached) => (share.precisionEnumId === "LspApproximate" ? Math.floor(reached / MINUTE) * MINUTE : reached)

/** The latest a viewer may have been reached to be sent a position taken at `observed` (takenFrom, the other way). */
const reachedByOf = (share, observed) => (share.precisionEnumId === "LspApproximate" ? observed + MINUTE - 1 : observed)

/**
 * A latest position as a viewer reached at `reached` may see it: only one the server received from then on (a device's
 * fast clock does not make an earlier one later) and the device took from then on (one it kept while it had no network
 * comes later than it was taken), shown with its observedDate as ever.
 */
function latestSince(share, latest, reached) {
    if (!latest || reached == null || latest.receivedDate == null || latest.receivedDate < reached) return null
    if (latest.observedDate == null || latest.observedDate < takenFrom(share, reached)) return null
    const shown = Object.assign({}, latest)
    delete shown.receivedDate
    return shown
}

/**
 * The users of a share's XMPP contacts, of the entries given (LsaXmpp, each with the contact's userId, written when the
 * owner added the JID from their roster) or else of its entries not revoked, the owner never among them.
 */
function xmppUserIds(share, rows) {
    return Array.from(
        new Set(
            (rows || activeAudience(share.locationShareId))
                .filter(
                    row =>
                        row.audienceTypeEnumId === "LsaXmpp" &&
                        row.revokedDate == null &&
                        row.userId &&
                        row.userId !== share.ownerUserId
                )
                .map(row => row.userId)
        )
    )
}

/**
 * A share's position or end for its XMPP contacts (plans/archive/Location-Sharing.md §3.6): on locationShareXmpp:<shareId> to
 * those contacts' users only, which the XMPP server (moqui-xmpp session/geoloc.rs) sends to each of their sessions that
 * asked for user location as a geoloc event from the owner, and an empty geoloc item for an end. The same values the
 * share's audience is sent (an approximate share's cell), at the time of the report, so a contact added later gets only
 * positions received after it was added. Sent when the transaction commits, never saved or sent to a phone. A browser
 * of the same user whose notification socket follows every topic (WebrootChat.js registers ALL) gets it too: it is that
 * contact's own, and no web screen reads it.
 */
function pushXmpp(share, userIds, message) {
    if (!userIds.length) return
    ec.makeNotificationMessage()
        .topic("locationShareXmpp:" + share.locationShareId)
        .userIds(userIds)
        .directOnly()
        .persistOnSend(false)
        .showAlert(false)
        .message(Object.assign({shareId: share.locationShareId, ownerUserId: share.ownerUserId}, message))
        .send()
}

/** A push on the share's topic to these users only: sent when the transaction commits, never saved or sent to a phone. */
function push(share, userIds, message) {
    const ids = Array.from(new Set(userIds.filter(id => id)))
    if (!ids.length) return
    ec.makeNotificationMessage()
        .topic("locationShare:" + share.locationShareId)
        .userIds(ids)
        .directOnly()
        .persistOnSend(false)
        .showAlert(false)
        .message(Object.assign({shareId: share.locationShareId}, message))
        .send()
}

function namesOf(userIds) {
    const names = {}
    if (!userIds.length) return names
    const {zoneOf} = ec.resource.script("component://framework/service/org/moqui/impl/AccountFields.js")
    const accounts = find(ACCOUNT).condition("userId", "in", userIds).selectField("userId,userFullName,username,timeZone").list()
    for (const row of accounts)
        names[row.userId] = {name: row.userFullName || row.username || row.userId, timeZone: zoneOf(row)}
    return names
}

/** "15:30", or "Fri 09:00" when the end is not today, in the zone given. */
function untilWords(thru, now, timeZone) {
    const day = value => ec.l10n.format(new Date(value), "yyyy-MM-dd", null, timeZone)
    return ec.l10n.format(new Date(thru), day(thru) === day(now) ? "HH:mm" : "EEE HH:mm", null, timeZone)
}

/**
 * How many people a share reaches by a group now, and as of when, since who joined the group later is not among them until the
 * owner adds it again: "4 people, as of Tuesday", the time for today and the date for more than six days ago.
 */
function groupPeopleWords(row, now) {
    const at = millis(row.fromDate) ?? now
    const day = value => ec.l10n.format(new Date(value), "yyyy-MM-dd")
    const pattern = day(at) === day(now) ? "HH:mm" : now - at < 6 * DAY ? "EEEE" : "yyyy-MM-dd"
    const count = groupEntryUserIds(row).length
    const words = count === 1 ? "1 person, as of ${when}" : count ? "${count} people, as of ${when}" : "Nobody, as of ${when}"
    return ec.resource.expand(words, "", {count, when: ec.l10n.format(new Date(at), pattern)})
}

/**
 * Each user added is told who shares with them and until when, in their own time zone: no position. On topic
 * LocationShared, or LocationSharedXmpp for the share's XMPP contacts (whose XMPP app gets the positions).
 */
function notifyShared(share, userIds, now, topic) {
    const ids = userIds.filter(id => id && id !== share.ownerUserId)
    if (!ids.length) return
    const people = namesOf(ids.concat([share.ownerUserId]))
    const ownerName = (people[share.ownerUserId] || {}).name || share.ownerUserId
    const byZone = {}
    for (const id of ids) {
        const zone = (people[id] || {}).timeZone || ""
        ;(byZone[zone] = byZone[zone] || []).push(id)
    }
    for (const zone of Object.keys(byZone)) {
        const untilText =
            share.ongoing === "Y" ? ec.l10n.localize("they stop") : untilWords(millis(share.thruDate), now, zone || null)
        ec.makeNotificationMessage()
            .topic(topic || "LocationShared")
            .userIds(byZone[zone])
            .directOnly()
            .message({shareId: share.locationShareId, ownerName, label: share.label || ownerName, untilText})
            .send()
    }
}

/** The end asked for, within location@max-share-hours of now. */
function checkUntil(value, now) {
    const until = millis(value)
    if (until == null || until <= now) return refuse("BAD_UNTIL", "A share ends after now")
    const hours = setting("max-share-hours", 24)
    if (until > now + hours * HOUR) return refuse("TOO_LONG", `A share ends within ${hours} hours; extend it later`)
    return {until}
}

/** Whether a user may be in a share's audience: an account that may sign in, and one the owner may message. */
function checkUsers(userIds, now) {
    if (!userIds.length) return {}
    const open = new Set()
    for (const row of find(ACCOUNT).condition("userId", "in", userIds).selectField("userId,disabled,terminateDate").list()) {
        const ended = row.terminateDate != null && millis(row.terminateDate) <= now
        if (row.disabled !== "Y" && !ended) open.add(row.userId)
    }
    // the chat directory's rule (SEC-COM-01): the users the owner may not reach, and those who blocked the owner,
    // answer as users that do not exist
    const refused = ec.service
        .sync()
        .name("org.moqui.chat.ChatServices.get#RefusedUsers")
        .parameters({userIdList: userIds, blocks: true, answerWithAuthzOff: true})
        .call()
    if (ec.message.hasError()) return {reasonCode: "USER_NOT_FOUND"}
    for (const id of Array.from((refused && refused.refusedUserIdList) || [])) open.delete(String(id))
    if (userIds.some(id => !open.has(id))) return refuse("USER_NOT_FOUND", "A person to share with was not found")
    return {}
}

/**
 * find#ShareGroups: the groups the caller may share with now, by name: those they are in, but every user's and a group of
 * external users. With userGroupIdList the names of those groups instead, whoever is in them, for a list of who a share is with.
 * An application changes the answer after the service (a service ECA): it names a group of its own as its people know it, and
 * leaves out of the first list one that is no circle of people.
 */
function shareGroups(p) {
    const named = p.userGroupIdList == null ? null : Array.from(p.userGroupIdList, text).filter(Boolean)
    let ids = named || currentGroupIds(ec.user.userId).filter(id => id !== "ALL_USERS")
    if (!named && ids.length) {
        const outside = Array.from(
            find("moqui.security.UserGroupPermission")
                .condition("userGroupId", "in", ids)
                .condition("userPermissionId", "EXTERNAL_USER")
                .conditionDate("fromDate", "thruDate", null)
                .selectField("userGroupId")
                .list()
        ).map(row => row.userGroupId)
        ids = ids.filter(id => !outside.includes(id))
    }
    if (!ids.length) return {groupList: []}
    const rows = find("moqui.security.UserGroup")
        .condition("userGroupId", "in", ids)
        .selectField("userGroupId,description")
        .orderBy("description")
    return {
        groupList: Array.from(rows.list(), row => ({userGroupId: row.userGroupId, groupName: row.description || row.userGroupId}))
    }
}

const askShareGroups = parameters =>
    Array.from(
        ec.service.sync().name("org.moqui.maps.LocationServices.find#ShareGroups").parameters(parameters).disableAuthz().call()
            ?.groupList || []
    )

/** The names of groups, by id, as find#ShareGroups has them; their ids where it failed, which is logged. */
function groupNamesOf(userGroupIds) {
    const names = {}
    if (!userGroupIds.length) return names
    ec.message.pushErrors()
    try {
        for (const group of askShareGroups({userGroupIdList: Array.from(new Set(userGroupIds))}))
            names[group.userGroupId] = group.groupName
        if (ec.message.hasError()) throw new Error(ec.message.getErrorsString())
    } catch (err) {
        ec.logger.error(`The names of the groups of location shares were not read: ${err && err.message ? err.message : err}`)
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
    return names
}

/**
 * Whether the owner may share with these groups: those find#ShareGroups offers them, none of whose current membership rows
 * number more than four times location@max-audience, refused before its snapshot so that a huge group costs no inserts the cap
 * would roll back (plans/archive/Location-Sharing.md §3.2; checkReach, after the writes, stays the cap that counts).
 */
function checkGroups(groupIds) {
    if (!groupIds.length) return {}
    const offered = askShareGroups({}).map(group => group.userGroupId)
    if (ec.message.hasError()) return groupCheckFailed()
    if (groupIds.some(id => !offered.includes(id)))
        return refuse("GROUP_NOT_ALLOWED", "Share with a group only when you are in it")
    const max = setting("max-audience", 50)
    for (const userGroupId of groupIds) {
        const members = find(GROUP_MEMBER)
            .condition("userGroupId", userGroupId)
            .conditionDate("fromDate", "thruDate", null)
            .count()
        if (members > max * 4) return refuse("AUDIENCE_TOO_LARGE", `A share is seen by at most ${max} people and links`)
    }
    return {}
}

/**
 * Whether the owner may share with these chat rooms (LsaChatRoom): rooms of an invite-only type (inviteOnlyRoom), not
 * archived and not encrypted (a position is not end-to-end encrypted), that the owner is a current member of.
 */
function checkRooms(roomIds) {
    const me = ec.user.userId
    for (const chatRoomId of roomIds) {
        const room = find(CHAT_ROOM).condition("chatRoomId", chatRoomId).one()
        const member = room && me ? find(CHAT_MEMBER).condition({chatRoomId, userId: me}).one() : null
        if (!room || room.archivedDate != null || room.encrypted === "Y" || !inviteOnlyRoom(room) || !member ||
            member.leftDate != null || !blank(member.filterEnumId))
            return refuse("ROOM_NOT_ALLOWED", "Share with a room only when it is an invite-only room you are in")
    }
    return {}
}

/** A JID's localpart as a username: XEP-0106's escapes undone (jane\40example.com is jane@example.com), in lower case. */
const jidUsername = local =>
    ec.resource.script("component://framework/service/org/moqui/chat/XmppJids.js").execute("usernameOf", {localpart: local}).username

/**
 * Whether these bare JIDs are contacts of the owner's XMPP roster (the other people of the owner's direct rooms): local
 * users of this server's XMPP domain only, since the XMPP server has no federation (C3b) to reach another server's.
 * Out jidUsers, each JID's userId, which its entry keeps so the share's positions reach that user's XMPP sessions.
 */
function checkJids(jids) {
    if (!jids.length) return {jidUsers: {}}
    // this server's XMPP domain while its XMPP server is on (plans/archive/Runtime-Config.md 3.2)
    const xmppOn = text(ec.factory.getConfValue("xmpp-server@enabled")).toLowerCase() === "true"
    const domain = xmppOn ? text(ec.factory.getConfValue("xmpp-server@domain")).toLowerCase() : ""
    if (!domain) return refuse("XMPP_OFF", "This server has no XMPP")
    const roster = ec.service.sync().name("org.moqui.chat.XmppServices.get#Roster").call()
    if (ec.message.hasError()) return {reasonCode: "XMPP_NOT_CONTACT"}
    const contactIds = Array.from((roster && roster.userIdList) || [])
    const contacts = {}
    if (contactIds.length)
        for (const row of find(ACCOUNT).condition("userId", "in", contactIds).selectField("userId,username").list())
            contacts[text(row.username).toLowerCase()] = row.userId
    const jidUsers = {}
    for (const jid of jids) {
        const parts = /^([^@/\s]+)@([^@/\s]+)$/.exec(jid)
        const userId = parts && parts[2] === domain ? contacts[jidUsername(parts[1])] : null
        if (!userId) return refuse("XMPP_NOT_CONTACT", "Share over XMPP only with a contact of yours")
        jidUsers[jid] = userId
    }
    return {jidUsers}
}

/** The audience entries asked for, checked by the rules of who an owner may share with. */
function checkAudience(list, now) {
    const me = ec.user.userId
    const entries = []
    const seen = new Set()
    let links = 0
    for (const raw of Array.from(list || [])) {
        const entry = raw || {}
        const type = text(entry.audienceTypeEnumId)
        let key = null
        if (type === "LsaUser") key = text(entry.userId)
        else if (type === "LsaUserGroup") key = text(entry.userGroupId)
        else if (type === "LsaXmpp") key = text(entry.jid).toLowerCase()
        else if (type === "LsaLink") key = "link" + links++
        else if (type === "LsaChatRoom") key = text(entry.chatRoomId)
        else return refuse("BAD_AUDIENCE", "Share with a person, a group, a room, an XMPP contact or a link")
        if (!key || (type === "LsaUser" && key === me))
            return refuse("BAD_AUDIENCE", "Share with a person, a group, a room, an XMPP contact or a link")
        if (seen.has(type + ":" + key)) continue
        seen.add(type + ":" + key)
        entries.push({type, key})
    }
    if (links > 1) return refuse("ONE_LINK", "A share has one guest link")
    const guarded = links ? ec.resource.script("component://framework/service/org/moqui/agent/AccountPolicy.js").refusalOf("allowLinks") : null
    if (guarded) return refuse("LINK_NOT_ALLOWED", guarded.text)
    const of = type => entries.filter(entry => entry.type === type).map(entry => entry.key)
    for (const check of [
        () => checkUsers(of("LsaUser"), now),
        () => checkGroups(of("LsaUserGroup")),
        () => checkRooms(of("LsaChatRoom"))
    ]) {
        const out = check()
        if (out.reasonCode) return out
    }
    const jids = checkJids(of("LsaXmpp"))
    if (jids.reasonCode) return jids
    for (const entry of entries) if (entry.type === "LsaXmpp") entry.userId = jids.jidUsers[entry.key]
    return {entries}
}

/**
 * The entries written: a link's token made here, returned once, and only its digest and selector kept. The token is the
 * selector, a dot and the secret; the guest page's link is linkPath, /location/<selector>#<secret>, the secret in the
 * fragment only, which the page posts and no request line, log or Referer carries (plans/archive/Location-Sharing.md §3.7).
 */
function addAudience(share, entries, now) {
    let linkToken = null
    let linkPath = null
    for (const entry of entries) {
        const fields = {locationShareId: share.locationShareId, audienceTypeEnumId: entry.type, fromDate: new Date(now)}
        if (entry.type === "LsaUser") {
            fields.userId = entry.key
        } else if (entry.type === "LsaUserGroup") {
            fields.userGroupId = entry.key
        } else if (entry.type === "LsaXmpp") {
            // the contact's user, whose XMPP sessions get the share's positions (plans/archive/Location-Sharing.md §3.6); never
            // a reader of the share on the web, which reads LsaUser and group entries only
            fields.jid = entry.key
            fields.userId = entry.userId
        } else if (entry.type === "LsaChatRoom") {
            // read by the room's current members at each read and push: no snapshot
            fields.chatRoomId = entry.key
        } else if (entry.type === "LsaLink") {
            const selector = ec.user.randomString(LINK_SELECTOR_LENGTH)
            const secret = ec.user.randomString(32)
            linkToken = selector + "." + secret
            linkPath = LINK_ROUTE + selector + "#" + secret
            fields.tokenSelector = selector
            fields.tokenHash = ec.user.singleUseCodeHash(linkToken)
            fields.failedTries = 0
        }
        const row = ec.entity.makeValue(AUDIENCE).setAll(fields).setSequencedIdSecondary().create()
        if (entry.type === "LsaUserGroup" && !snapshotGroup(share, row)) return groupCheckFailed()
    }
    return {linkToken, linkPath}
}

/**
 * Whether the share's audience, as written (its groups by their snapshots), stays within location@max-audience: the
 * people it reaches, its XMPP contacts and its link. Checked after the writes, which a refusal rolls back.
 */
function checkReach(share) {
    const max = setting("max-audience", 50)
    const others = activeAudience(share.locationShareId).filter(row => ["LsaXmpp", "LsaLink"].includes(row.audienceTypeEnumId)).length
    if (currentUserIds(share).length + others > max)
        return refuse("AUDIENCE_TOO_LARGE", `A share is seen by at most ${max} people and links`)
    return {}
}

/**
 * Serialize changes by owner. A lock failure must refuse the share.
 */
function lockOwner(userId) {
    try {
        return ec.service.lockInTransaction("LocationOwner", userId)
    } catch (err) {
        ec.logger.error("Could not lock the location share owner: " + err)
        return false
    }
}

function checkTrail(p) {
    if (!yes(p.keepTrail)) return {keepTrail: "N", trailKeepDays: null}
    const maxDays = setting("trail-max-days", 30)
    const days = blank(p.trailKeepDays) ? maxDays : Number(p.trailKeepDays)
    if (!Number.isInteger(days) || days < 1 || days > maxDays)
        return refuse("BAD_TRAIL_DAYS", maxDays ? `A trail is kept from 1 to ${maxDays} days` : "This server keeps no trail")
    return {keepTrail: "Y", trailKeepDays: days}
}

/** create#Share: the caller's own share, its audience checked, each person told. */
function create(p) {
    const me = ec.user.userId
    const now = nowMillis()
    // an ongoing share runs until its owner stops it, only where the installation allows it; its end is a real one,
    // the window ahead, which the server moves forward (report, clean)
    const ongoing = yes(p.ongoing)
    if (ongoing && !ongoingAllowed()) return refuse("ONGOING_OFF", "This server does not take a share with no end")
    const until = ongoing && blank(p.thruDate) ? {until: now + windowMillis()} : checkUntil(p.thruDate, now)
    if (until.reasonCode) return until
    const precisionEnumId = text(p.precisionEnumId) || "LspExact"
    if (!PRECISIONS.includes(precisionEnumId)) return refuse("BAD_PRECISION", "A share is exact or approximate")
    const trail = checkTrail(p)
    if (trail.reasonCode) return trail
    if (!Array.from(p.audienceList || []).length) return refuse("AUDIENCE_EMPTY", "Choose who sees your location")
    const audience = checkAudience(p.audienceList, now)
    if (audience.reasonCode) return audience
    if (!audience.entries.length) return refuse("AUDIENCE_EMPTY", "Choose who sees your location")
    // the XMPP app's location goes to the share's XMPP contacts only: with none, there is no one to choose it for
    if (yes(p.takeXmppLocation) && !audience.entries.some(entry => entry.type === "LsaXmpp")) return refuseNoContact()
    const maxShares = setting("max-active-shares", 20)
    // counted under the owner's lock row, so two creates at once cannot both pass the cap
    if (!lockOwner(me)) return refuse("SHARE_LOCK_FAILED", "Your location could not be shared now: try again")
    const active = find(SHARE)
        .condition("ownerUserId", me)
        .condition("revokedDate", null)
        .condition("endedDate", null)
        .condition("thruDate", "greater", new Date(now))
        .count()
    if (active >= maxShares)
        return refuse("TOO_MANY_SHARES", `You share your location at most ${maxShares} times at once: stop one first`)
    const ownerName = (namesOf([me])[me] || {}).name || me
    const share = ec.entity
        .makeValue(SHARE)
        .setAll({
            ownerUserId: me,
            // the app's device that started it, or none for a browser page (plans/archive/Location-Sharing.md §3.4)
            userLoginKeyId: deviceKeyId(),
            label: text(p.label) || ownerName,
            purposeText: text(p.purposeText) || null,
            fromDate: new Date(now),
            thruDate: new Date(until.until),
            ongoing: ongoing ? "Y" : "N",
            precisionEnumId,
            keepTrail: trail.keepTrail,
            trailKeepDays: trail.trailKeepDays,
            // the owner's XMPP app's location feeds it too, to its XMPP contacts only, only by the owner's choice here
            // (plans/archive/Location-Sharing.md §3.6)
            takeXmppLocation: yes(p.takeXmppLocation) ? "Y" : "N",
            // the owner's own mesh radio's advert feeds it too, to its whole audience, only by the owner's choice here
            // (plans/archive/Chat-Mesh.md §4.11)
            takeMeshLocation: yes(p.takeMeshLocation) ? "Y" : "N",
            // raised by every change of the audience that can reach someone new (plans/archive/Location-Sharing.md §3.4)
            audienceVersion: 1
        })
        .setSequencedIdPrimary()
        .create()
    const added = addAudience(share, audience.entries, now)
    if (added.reasonCode) return added
    const reach = checkReach(share)
    if (reach.reasonCode) return reach
    notifyShared(share, currentUserIds(share), now)
    notifyShared(share, xmppUserIds(share), now, "LocationSharedXmpp")
    push(share, [me], {event: "started", thruDate: until.until})
    return {shareId: share.locationShareId, thruDate: until.until, linkToken: added.linkToken, linkPath: added.linkPath}
}

/** The owner's XMPP app's location asked for a share with no XMPP contact, which it would go to. */
const refuseNoContact = () =>
    refuse("XMPP_NO_CONTACT", "Your XMPP app's location goes to your XMPP contacts only: add an XMPP contact to the share first")

/** update#Share: an active share of the caller's own, extended, shortened, relabeled or given more audience. */
function update(p) {
    const share = ownShare(p.shareId, true)
    // the time read once the share's lock is held, so a report committed before this change is never stamped after it
    const now = nowMillis()
    if (!share) return notFound()
    if (!isActive(share, now)) return refuse("SHARE_ENDED", "This share has ended: start a new one")
    if (!blank(p.thruDate)) {
        const until = checkUntil(p.thruDate, now)
        if (until.reasonCode) return until
        // a share for a record ends no later than the record's end, as its component stored it (store#ShareRecord;
        // plans/archive/Location-Sharing.md §3.7)
        if (share.recordThruDate != null && until.until > millis(share.recordThruDate))
            return refuse("AFTER_RECORD_END", "A share for a record ends no later than the record's planned end")
        share.thruDate = new Date(until.until)
    }
    if (p.label != null) share.label = text(p.label) || share.label
    if (p.purposeText != null) share.purposeText = text(p.purposeText) || null
    // Send from here (a browser page: no device) or Send from this device (the app): the reports of the device that
    // sent it until now are refused from here on as another device's, which stops it (plans/archive/Location-Sharing.md §3.4)
    const moved = yes(p.sendFromHere) && (share.userLoginKeyId || null) !== deviceKeyId()
    if (moved) {
        share.userLoginKeyId = deviceKeyId()
        share.renewedFromKeyId = null
    }
    // the owner's XMPP app's location fed to it too (to its XMPP contacts only): turned on, it reaches them from a
    // source the device's person did not confirm, so the audience version is raised
    if (p.takeXmppLocation != null && !blank(p.takeXmppLocation)) {
        const take = yes(p.takeXmppLocation) ? "Y" : "N"
        if (take === "Y" && share.takeXmppLocation !== "Y") share.audienceVersion = (Number(share.audienceVersion) || 0) + 1
        // turned off: the XMPP app's last position goes with it
        if (take === "N" && share.takeXmppLocation === "Y") find(XMPP_LATEST).condition("locationShareId", share.locationShareId).deleteAll()
        share.takeXmppLocation = take
    }
    // the owner's mesh radio's advert fed to it too: the same audience, so the version stays; turned off, a latest
    // position from the mesh stays until the next report replaces it
    if (p.takeMeshLocation != null && !blank(p.takeMeshLocation)) share.takeMeshLocation = yes(p.takeMeshLocation) ? "Y" : "N"
    let added = {linkToken: null, linkPath: null}
    const before = currentUserIds(share)
    const contactsBefore = xmppUserIds(share)
    if (Array.from(p.addAudienceList || []).length) {
        const audience = checkAudience(p.addAudienceList, now)
        if (audience.reasonCode) return audience
        const rows = activeAudience(share.locationShareId)
        const has = entry =>
            rows.some(
                row =>
                    row.audienceTypeEnumId === entry.type &&
                    ((entry.type === "LsaUser" && row.userId === entry.key) ||
                        (entry.type === "LsaUserGroup" && row.userGroupId === entry.key) ||
                        (entry.type === "LsaXmpp" && row.jid === entry.key) ||
                        (entry.type === "LsaChatRoom" && row.chatRoomId === entry.key) ||
                        entry.type === "LsaLink")
            )
        const fresh = audience.entries.filter(entry => !has(entry))
        if (audience.entries.some(entry => entry.type === "LsaLink") && rows.some(row => row.audienceTypeEnumId === "LsaLink"))
            return refuse("ONE_LINK", "A share has one guest link")
        // a group added again is stamped now: its members who joined since the owner last added it are let in, and told
        let restamped = 0
        for (const row of rows)
            if (
                row.audienceTypeEnumId === "LsaUserGroup" &&
                audience.entries.some(entry => entry.type === "LsaUserGroup" && entry.key === row.userGroupId)
            ) {
                row.fromDate = new Date(now)
                row.update()
                if (!snapshotGroup(share, row)) return groupCheckFailed()
                restamped++
            }
        added = addAudience(share, fresh, now)
        if (added.reasonCode) return added
        const reach = checkReach(share)
        if (reach.reasonCode) return reach
        // an entry added, or a group added again (its row stamped again, its snapshot written again): the audience the
        // person's device confirmed is not this one, so its reports are refused until it confirms this version; a person
        // or contact already there, given again, changes nothing
        if (fresh.length || restamped) share.audienceVersion = (Number(share.audienceVersion) || 0) + 1
    }
    // the opt-in asked for a share with no XMPP contact, its adds counted: refused, nothing written
    if (yes(p.takeXmppLocation) && !activeAudience(share.locationShareId).some(row => row.audienceTypeEnumId === "LsaXmpp"))
        return refuseNoContact()
    share.update()
    const reached = currentUserIds(share)
    const fresh = reached.filter(id => !before.includes(id))
    // a re-add that leaves someone out (who now blocks the owner, or has left the group) tells them, as revoke#Audience
    // does
    push(
        share,
        before.filter(id => !reached.includes(id)),
        {event: "revoked"}
    )
    notifyShared(share, fresh, now)
    const contacts = xmppUserIds(share)
    notifyShared(
        share,
        contacts.filter(id => !contactsBefore.includes(id)),
        now,
        "LocationSharedXmpp"
    )
    const people = namesOf(fresh)
    const addedUserList = fresh.map(userId => ({userId, userName: (people[userId] || {}).name || userId}))
    const thruDate = millis(share.thruDate)
    push(share, reached, {event: "changed", thruDate})
    // the XMPP contacts' sessions keep the end, to send the empty item when it comes
    pushXmpp(share, contacts, {event: "changed", thruDate})
    // the owner's devices are told whom the change lets in, and when another device sends it now
    push(share, [share.ownerUserId], Object.assign({event: "changed", thruDate, addedUserList}, moved ? {sentFromMoved: true} : {}))
    return {thruDate, linkToken: added.linkToken, linkPath: added.linkPath, addedUserList}
}

/** A share's end acted on: its latest position deleted, the audience and the owner told. */
function endShare(share, now) {
    const userIds = currentUserIds(share)
    const contacts = xmppUserIds(share)
    share.endedDate = new Date(now)
    if (share.keepTrail === "Y") {
        const maxDays = setting("trail-max-days", 30)
        const days = Math.min(Number(share.trailKeepDays) || maxDays, maxDays)
        share.trailPurgeDate = new Date(endOf(share) + days * DAY)
    }
    share.update()
    find(LATEST).condition("locationShareId", share.locationShareId).deleteAll()
    find(XMPP_LATEST).condition("locationShareId", share.locationShareId).deleteAll()
    push(share, userIds.concat([share.ownerUserId]), {event: "ended"})
    // the XEP-0080 "stopped": an empty geoloc item to the share's XMPP contacts
    pushXmpp(share, contacts, {event: "ended"})
}

/** stop#Share: the caller's own share ended now; with onlySentHere, only while this request's device sends it. */
function stop(p) {
    const now = nowMillis()
    const share = ownShare(p.shareId, true)
    if (!share) return notFound()
    if (share.endedDate != null) return {}
    if (yes(p.onlySentHere) && !sentFromHere(share)) return refuseOther()
    if (share.revokedDate == null && millis(share.thruDate) > now) share.revokedDate = new Date(now)
    endShare(share, now)
    return {}
}

/** revoke#Audience: one entry of the caller's own share out of its audience; its users are told. */
function revoke(p) {
    const now = nowMillis()
    const share = ownShare(p.shareId, true)
    if (!share) return notFound()
    const row = find(AUDIENCE).condition("locationShareId", share.locationShareId).condition("audienceSeqId", text(p.audienceSeqId)).one()
    if (!row || row.revokedDate != null) return refuse("AUDIENCE_NOT_FOUND", "That person or link is not in this share")
    revokeRows(share, [row], now)
    return {}
}

/** Audience entries of a share revoked now: the users it no longer reaches, and the owner, told on its topic. */
function revokeRows(share, rows, now) {
    const before = currentUserIds(share)
    const contactsBefore = xmppUserIds(share)
    for (const row of rows) {
        row.revokedDate = new Date(now)
        row.update()
    }
    const after = new Set(currentUserIds(share))
    push(share, before.filter(id => !after.has(id)).concat([share.ownerUserId]), {event: "revoked"})
    // an XMPP contact taken out gets an empty geoloc item (one still in the share by another entry does not)
    const contactsAfter = new Set(xmppUserIds(share))
    pushXmpp(share, contactsBefore.filter(id => !contactsAfter.has(id)), {event: "revoked"})
    // this revoke took out the last XMPP contact: the owner's XMPP app's location goes nowhere now, so the opt-in goes
    // with it (a contact added later does not bring it back unasked), and the XMPP latest with it, its audit row saying
    // why; the version is not raised by an end. A person, group or link taken out leaves it as the owner chose
    if (share.takeXmppLocation === "Y" && contactsBefore.length && !contactsAfter.size) {
        share.takeXmppLocation = "N"
        // the audit row's reason for this write alone: a reason the caller had in the context is put back after
        const REASON = "takeXmppLocation_changeReason"
        const had = ec.context.containsKey(REASON)
        const callers = had ? ec.context.get(REASON) : null
        ec.context.put(REASON, "last XMPP contact revoked")
        try {
            share.update()
        } finally {
            if (had) ec.context.put(REASON, callers)
            else ec.context.remove(REASON)
        }
        find(XMPP_LATEST).condition("locationShareId", share.locationShareId).deleteAll()
    }
}

/**
 * revoke#ChatAudience (internal, plans/archive/Location-Sharing.md §3.5): a person's own entry (LsaUser) taken out of the active
 * shares named, as revoke#Audience takes one out, whoever the caller is: Chat calls it when a member is taken out of a
 * room by another, or blocked by a share's owner, for that room's live shares (moqui.chat.ChatLiveShare). It only narrows
 * who sees a share. Each share in a transaction of its own: one that fails is logged by its id and the rest go on.
 */
function revokeChatAudience(p) {
    const userId = text(p.userId)
    let revokedCount = 0
    if (!userId) return {revokedCount}
    const seen = new Set()
    for (const given of Array.from(p.shareList || [])) {
        const shareId = text(given && given.shareId)
        const ownerUserId = text(given && given.ownerUserId)
        if (!shareId || !ownerUserId || seen.has(shareId)) continue
        seen.add(shareId)
        try {
            const count = ec.transaction.runRequireNew(30, "Could not take a person out of location share " + shareId, () => {
                const now = nowMillis()
                // the share of the owner the chat row names, only: a row that names another owner takes nobody out
                const share = shareOf(shareId, true, ownerUserId)
                if (!isActive(share, now) || share.ownerUserId === userId) return 0
                const rows = activeAudience(share.locationShareId).filter(row => row.audienceTypeEnumId === "LsaUser" && row.userId === userId)
                if (rows.length) revokeRows(share, rows, now)
                return rows.length
            })
            revokedCount += Number(count) || 0
        } catch (err) {
            ec.logger.error(`A person was not taken out of location share ${shareId}: ${err && err.message ? err.message : err}`)
        }
    }
    return {revokedCount}
}

const numberOf = value => (blank(value) ? null : Number(String(value).trim()))

/** A report's values checked: ranges, a time not in the future. A refusal names no value. */
function checkPosition(p, now, share) {
    const latitude = numberOf(p.latitude)
    const longitude = numberOf(p.longitude)
    if (!Number.isFinite(latitude) || !Number.isFinite(longitude) || Math.abs(latitude) > 90 || Math.abs(longitude) > 180)
        return refuse("BAD_POSITION", "A position needs a latitude and a longitude in range", 400)
    const accuracy = numberOf(p.accuracy)
    if (accuracy != null && (!Number.isFinite(accuracy) || accuracy < 0 || accuracy > 1e7))
        return refuse("BAD_ACCURACY", "A position's accuracy is in metres", 400)
    const heading = numberOf(p.heading)
    if (heading != null && (!Number.isFinite(heading) || heading < 0 || heading > 360))
        return refuse("BAD_HEADING", "A heading is in degrees from north", 400)
    const speed = numberOf(p.speed)
    if (speed != null && (!Number.isFinite(speed) || speed < 0 || speed > 1000))
        return refuse("BAD_SPEED", "A speed is in metres a second", 400)
    const battery = numberOf(p.batteryLevel)
    if (battery != null && (!Number.isInteger(battery) || battery < 0 || battery > 100))
        return refuse("BAD_BATTERY", "A battery level is a whole percent from 0 to 100", 400)
    const observed = millis(p.observedDate) ?? now
    // a device whose clock is ahead is told so, with no error, so that it can say why its positions are not taken
    if (observed > now + FUTURE_SKEW_MILLIS) return {statusCode: 409, reasonCode: "CLOCK_AHEAD"}
    if (observed < millis(share.fromDate)) return refuse("BEFORE_SHARE", "A position's time is after its share began", 400)
    return {
        position: {latitude, longitude, accuracy, heading: heading == null ? null : heading % 360, speed, observed},
        batteryLevel: battery
    }
}

const wrapLongitude = longitude => ((((longitude + 180) % 360) + 360) % 360) - 180
// the longitude width of a cell at a latitude: about the same width in km, wider in degrees toward a pole, and one cell
// around the whole circle at a pole
function longitudeStep(latitude) {
    const cos = Math.cos((latitude * Math.PI) / 180)
    return cos > APPROXIMATE_DEGREES ? APPROXIMATE_DEGREES / cos : 360
}

/**
 * The centre of the cell that holds the point on the one fixed grid every share uses: so every share of a person snaps
 * one place to the same cell, and comparing shares narrows nothing.
 */
function cellOf(latitude, longitude) {
    const row = Math.floor(latitude / APPROXIMATE_DEGREES)
    const centreLatitude = Math.max(-90, Math.min(90, (row + 0.5) * APPROXIMATE_DEGREES))
    const step = longitudeStep(centreLatitude)
    const centreLongitude = step >= 360 ? 0 : wrapLongitude((Math.floor(longitude / step) + 0.5) * step)
    return {latitude: centreLatitude, longitude: centreLongitude}
}

/**
 * An approximate share's position (plans/archive/Location-Sharing.md §1, "Approximate when chosen"): the centre of a cell of
 * about 1 km on the fixed grid; the last cell reported is kept until a fix is more than a quarter of a cell inside
 * another one, so jitter at a line does not flip cells (a change of cell still shows that the person crossed a line
 * 0.75 cell from the old centre, within what they move in one approximate-interval-seconds); the stored and answered
 * time to the minute (the push itself goes out when the report comes); no heading or speed; an accuracy of 1000 m, or
 * the device's rounded up to the next 1000.
 */
function approximate(position, latest) {
    let cell = cellOf(position.latitude, position.longitude)
    if (latest && latest.latitude != null && latest.longitude != null) {
        const lastLatitude = Number(latest.latitude)
        const lastLongitude = Number(latest.longitude)
        const rows = Math.abs(position.latitude - lastLatitude) / APPROXIMATE_DEGREES
        const step = longitudeStep(lastLatitude)
        const columns = step >= 360 ? 0 : Math.abs(wrapLongitude(position.longitude - lastLongitude)) / step
        if (rows <= APPROXIMATE_KEEP_CELLS && columns <= APPROXIMATE_KEEP_CELLS)
            cell = {latitude: lastLatitude, longitude: lastLongitude}
    }
    return {
        latitude: round6(cell.latitude),
        longitude: round6(cell.longitude),
        accuracy: Math.max(
            Math.ceil((position.accuracy ?? 0) / APPROXIMATE_ACCURACY) * APPROXIMATE_ACCURACY,
            APPROXIMATE_ACCURACY
        ),
        heading: null,
        speed: null,
        observed: Math.floor(position.observed / MINUTE) * MINUTE
    }
}

/**
 * The cell the owner's approximate shares last reported: the newest latest position of the owner's active approximate
 * shares, this one among them, so that every approximate share of a person keeps one cell (a new share does not snap to
 * the cell beside a line while another is still held).
 */
function lastCellOf(share, now) {
    const shareIds = Array.from(
        find(SHARE)
            .condition("ownerUserId", share.ownerUserId)
            .condition("precisionEnumId", "LspApproximate")
            .condition("revokedDate", null)
            .condition("endedDate", null)
            .condition("thruDate", "greater", new Date(now))
            .selectField("locationShareId")
            .list()
    ).map(row => row.locationShareId)
    if (!shareIds.length) return null
    return Array.from(find(LATEST).condition("locationShareId", "in", shareIds).orderBy("-receivedDate").limit(1).list())[0] || null
}

/** report#Position: from the owner, for an active share, at most one a min-interval-seconds; rounded here when approximate. */
function report(p) {
    const checked = reporting(p)
    if (!checked.share) return checked
    const {share, now} = checked
    const latest = find(LATEST).condition("locationShareId", share.locationShareId).one()
    const taken = takePosition(share, p, now, latest, () => lastCellOf(share, now) || latest)
    if (!taken.position) return taken
    keepPosition(share, taken, now, null)
    moveEnd(share, now)
    return {statusCode: 200, thruDate: millis(share.thruDate)}
}

/** The most positions report#Positions takes in one batch. */
const BATCH_MAX = 500

/**
 * report#Positions: the positions a device kept while it had no network, sent in one batch, under report#Position's
 * rules for the share and the device. The batch counts as one report for the rate (429). Each position is checked
 * alone and taken in the order of its time: one not later than the newest the share took is a duplicate (a batch sent
 * again after a lost answer), one that is not valid is dropped; neither refuses the rest. Those taken go on the share's
 * trail when it keeps one, at the pace of single reports: one nearer to the point before it than half of
 * min-interval-seconds is left out of the trail; the newest becomes its LocationLatest and is pushed, once. Out: statusCode, taken,
 * duplicates, dropped, throughDate (the newest time the batch held, taken or not: the device lets go of all up to it)
 * and thruDate.
 */
function reportBatch(p) {
    const checked = reporting(p)
    if (!checked.share) return checked
    const {share, now} = checked
    let points = null
    try {
        points = JSON.parse(text(p.positions) || "null")
    } catch (err) {
        points = null
    }
    if (!Array.isArray(points) || !points.length || points.length > BATCH_MAX)
        return refuse("BAD_BATCH", "A batch holds 1 to 500 positions", 400)
    const latest = find(LATEST).condition("locationShareId", share.locationShareId).one()
    const limited = rateLimit(share, now, latest)
    if (limited) return limited
    const timeOf = point => {
        const ms = Number(point && point.observedDate)
        return Number.isFinite(ms) && ms > 0 ? ms : null
    }
    const ordered = points
        .map((point, index) => ({point: point && typeof point === "object" ? point : {}, index, at: timeOf(point)}))
        .sort((a, b) => (a.at ?? 0) - (b.at ?? 0) || a.index - b.index)
    const approximated = share.precisionEnumId === "LspApproximate"
    let newest = latest && latest.observedDate != null ? millis(latest.observedDate) : null
    let cell = approximated ? lastCellOf(share, now) || latest : null
    let last = null
    // the time of the last trail point: the latest position is one, or as near to one as the pace allows
    let trailed = newest
    const trailGap = (setting("min-interval-seconds", 5) * 1000) / 2
    let taken = 0
    let duplicates = 0
    let dropped = 0
    let through = null
    for (const {point, at} of ordered) {
        if (at != null) through = through == null ? at : Math.max(through, at)
        if (at == null) {
            dropped++
            continue
        }
        // checked quietly: a refused position is counted, and its message never fails the batch
        ec.message.pushErrors()
        let one
        try {
            one = checkPosition(Object.assign({}, point, {observedDate: new Date(at)}), now, share)
        } finally {
            ec.message.clearErrors()
            ec.message.popErrors()
        }
        if (!one.position) {
            dropped++
            continue
        }
        // Compare at the stored precision. A retry must not replace an already published minute.
        const position = approximated ? approximate(one.position, cell) : one.position
        if (newest != null && position.observed <= newest) {
            duplicates++
            continue
        }
        if (approximated) cell = {latitude: position.latitude, longitude: position.longitude}
        const values = {
            latitude: position.latitude,
            longitude: position.longitude,
            accuracy: position.accuracy,
            heading: position.heading,
            speed: position.speed,
            batteryLevel: one.batteryLevel
        }
        last = {position, values, approximated}
        newest = position.observed
        taken++
        if (share.keepTrail === "Y" && (trailed == null || position.observed - trailed >= trailGap)) {
            keepTrailPoint(share, position, values, now)
            trailed = position.observed
        }
    }
    if (last) {
        keepPosition(share, last, now, null, true)
        moveEnd(share, now)
    }
    return {statusCode: 200, taken, duplicates, dropped, throughDate: through, thruDate: millis(share.thruDate)}
}

/**
 * The checks of a report before its position: the caller's own active share (its lock held), sent from this request's
 * device, with the audience version that device's person confirmed. Out {share, now}, or the refusal.
 */
function reporting(p) {
    const share = ownShare(p.shareId, true)
    // received once the share's lock is held: an audience added before it commits is stamped before this report
    const now = nowMillis()
    if (!share) return notFound(404)
    if (!isActive(share, now)) return {statusCode: 410, reasonCode: "SHARE_ENDED"}
    // a share sent from a device takes that device's reports only, and one sent from a browser page (no device) no
    // device's: the owner on another device, or in a browser, is told another device sends it, and stops; update#Share's
    // sendFromHere moves it (plans/archive/Location-Sharing.md §3.4)
    if (!sentFromHere(share)) return refuseOther()
    // a share sent from a device is sent to the audience its person confirmed there (the app's own dialog): a report
    // with another version, or none, is refused before anything is written or pushed, and the phone pauses the share
    // until the person confirms whom it reaches now; a browser page's share (no device) is not checked
    if (share.userLoginKeyId && text(p.audienceVersion) !== String(Number(share.audienceVersion) || 0))
        return {statusCode: 409, reasonCode: "AUDIENCE_CHANGED"}
    return {share, now}
}

/**
 * An ongoing share's end moved forward, while location@allow-ongoing is true: when less than half of the window
 * (location@max-share-hours) is left, to now + the window, never more; its owner and audience told (changed), as an
 * extension tells them. The caller holds the share's lock. Whether it moved.
 */
function moveEnd(share, now) {
    if (!share || share.ongoing !== "Y" || !ongoingAllowed() || !isActive(share, now)) return false
    const window = windowMillis()
    if (millis(share.thruDate) - now >= window / 2) return false
    share.thruDate = new Date(now + window)
    share.update()
    const thruDate = millis(share.thruDate)
    push(share, currentUserIds(share).concat([share.ownerUserId]), {event: "changed", thruDate})
    pushXmpp(share, xmppUserIds(share), {event: "changed", thruDate})
    return true
}

/**
 * A position a share took (takePosition's), from the device or page that sends it (source null) or from its owner's
 * mesh radio (source "mesh"): its LocationLatest replaced, a trail point when the share keeps a trail, and pushed to the
 * audience's current users and its XMPP contacts.
 */
function keepPosition(share, taken, now, source, trailKept) {
    const {position, values, approximated} = taken
    ec.entity
        .makeValue(LATEST)
        .setAll(
            Object.assign(
                {
                    locationShareId: share.locationShareId,
                    observedDate: new Date(position.observed),
                    receivedDate: new Date(now),
                    positionSource: source
                },
                values
            )
        )
        .createOrUpdate()
    if (share.keepTrail === "Y" && !trailKept) keepTrailPoint(share, position, values, now)
    // whom the share had reached when it was taken: one kept by a device with no network may come long after
    const reached = currentUserIds(share, reachedByOf(share, position.observed))
    push(
        share,
        reached,
        Object.assign({event: "position", observedDate: position.observed, approximate: approximated, source}, values)
    )
    // its XMPP contacts as they are at this report: one added later gets only what is taken and received after
    pushXmppPosition(share, position)
}

/** A trail point of a share that keeps a trail, by the time the device took it. */
function keepTrailPoint(share, position, values, now) {
    ec.entity
        .makeValue(TRAIL)
        .setAll(
            Object.assign({locationShareId: share.locationShareId, observedDate: new Date(position.observed), receivedDate: new Date(now)}, values)
        )
        .createOrUpdate()
}

/**
 * report#MeshPosition (plans/archive/Chat-Mesh.md §4.11): the position the caller's own mesh radio advertised (a
 * registered address of theirs, whose advert a server radio heard; the adapter calls this as the address's user), taken
 * by each of the caller's active shares whose owner turned on takeMeshLocation, under the share's own rules (the rate,
 * the values, staleness, approximate rounding) as a position from the device is, to its whole audience, marked as from
 * the mesh (LocationLatest.positionSource). The advert's time is the radio's (observedMillis): one more than a minute
 * ahead is taken as now, as XMPP's is. None: 403 NO_MESH_SHARE, so a radio never starts a share or feeds one the owner
 * did not choose. Else the best outcome of the shares, as report#XmppPosition's.
 */
function meshReport(p) {
    const me = ec.user.userId
    const now = nowMillis()
    const noShare = {statusCode: 403, reasonCode: "NO_MESH_SHARE"}
    if (!me) return noShare
    const shareIds = Array.from(
        find(SHARE)
            .condition("ownerUserId", me)
            .condition("takeMeshLocation", "Y")
            .condition("revokedDate", null)
            .condition("endedDate", null)
            .condition("thruDate", "greater", new Date(now))
            .selectField("locationShareId")
            .orderBy("locationShareId")
            .list()
    ).map(row => row.locationShareId)
    if (!shareIds.length) return noShare
    // one share's take, its refusal's error kept out of the caller's messages: its outcome alone
    const takeOne = (shareId, parameters) => {
        ec.message.pushErrors()
        try {
            const share = ownShare(shareId, true)
            const at = nowMillis()
            if (!share) return notFound(404)
            if (!isActive(share, at)) return {statusCode: 410, reasonCode: "SHARE_ENDED"}
            if (share.takeMeshLocation !== "Y") return noShare
            const latest = find(LATEST).condition("locationShareId", share.locationShareId).one()
            const taken = takePosition(share, parameters, at, latest, () => lastCellOf(share, at) || latest)
            if (!taken.position) return taken
            keepPosition(share, taken, at, "mesh")
            return {statusCode: 200}
        } finally {
            ec.message.clearErrors()
            ec.message.popErrors()
        }
    }
    const outcomes = []
    for (const shareId of shareIds) {
        const asked = {latitude: p.latitude, longitude: p.longitude}
        const observed = blank(p.observedMillis) ? null : new Date(Number(p.observedMillis))
        let out = takeOne(shareId, Object.assign({observedDate: observed}, asked)) || {}
        if (out.reasonCode === "CLOCK_AHEAD") out = takeOne(shareId, asked) || {}
        outcomes.push(out)
    }
    const first = test => outcomes.find(test)
    const best =
        first(out => out.statusCode === 200) ||
        first(out => out.statusCode === 429) ||
        first(out => out.reasonCode === "STALE") ||
        outcomes[0]
    return {statusCode: best.statusCode, reasonCode: best.reasonCode || null, retryAfterSeconds: best.retryAfterSeconds || null}
}

/**
 * The rate of a share's reports: at most one a min-interval-seconds (approximate-interval-seconds for an approximate
 * share) after the latest the server received. A 429 with its retryAfterSeconds, or null when one may be taken now.
 */
function rateLimit(share, now, latest) {
    const minimum = setting("min-interval-seconds", 5)
    // an approximate share takes a position less often, so its cell changes tell less of a path
    const approximated = share.precisionEnumId === "LspApproximate"
    const intervalMillis = (approximated ? Math.max(minimum, setting("approximate-interval-seconds", 60)) : minimum) * 1000
    const received = latest ? millis(latest.receivedDate) : null
    if (received != null && now - received < intervalMillis)
        return {
            statusCode: 429,
            reasonCode: "RATE_LIMITED",
            retryAfterSeconds: Math.max(1, Math.ceil((intervalMillis - (now - received)) / 1000))
        }
    return null
}

/**
 * A report's position as a share takes it, against the latest one it holds (`latest`, LocationLatest or, for the
 * owner's XMPP app, LocationXmppLatest): at most one a min-interval-seconds (429), its values checked, not older than the
 * latest (STALE), and an approximate share's cell made from `cellBase()`'s last cell. Out {position, values,
 * approximated} or the refusal.
 */
function takePosition(share, p, now, latest, cellBase) {
    const approximated = share.precisionEnumId === "LspApproximate"
    const limited = rateLimit(share, now, latest)
    if (limited) return limited
    const checked = checkPosition(p, now, share)
    if (checked.reasonCode) return checked
    // an approximate share's stored time is its minute, so a later fix of the same minute replaces that minute's
    const latestObserved = latest && latest.observedDate != null ? millis(latest.observedDate) : null
    if (
        latestObserved != null &&
        (approximated ? checked.position.observed < latestObserved : checked.position.observed <= latestObserved)
    )
        return {statusCode: 409, reasonCode: "STALE"}
    const position = approximated ? approximate(checked.position, cellBase()) : checked.position
    const values = {
        latitude: position.latitude,
        longitude: position.longitude,
        accuracy: position.accuracy,
        heading: position.heading,
        speed: position.speed,
        batteryLevel: checked.batteryLevel
    }
    return {position, values, approximated}
}

/**
 * get#XmppLastPositions (plans/archive/Location-Sharing.md §3.6): what the caller's XMPP session is sent when it first
 * asks for user location notifications, so a client that connects after a share's last report still shows it. For each
 * active share of another owner whose audience has the caller as an XMPP contact, its last stored position as its push
 * had it (pushXmppPosition): its latest from the device or the mesh radio (LocationLatest), or an approximate share's cell
 * from the owner's XMPP app (LocationXmppLatest), the newer received. An exact position from the XMPP app is never stored,
 * so none of it is sent. Only one taken and received since the caller's XMPP entry was added, as a contact added later
 * gets only the pushes after it.
 */
function xmppLast() {
    const me = ec.user.userId
    if (!me) return {positionList: []}
    const now = nowMillis()
    const reachedBy = new Map()
    for (const row of find(AUDIENCE)
        .condition({audienceTypeEnumId: "LsaXmpp", userId: me})
        .condition("revokedDate", null)
        .list()) {
        const at = millis(row.fromDate) ?? now
        if (!reachedBy.has(row.locationShareId) || at < reachedBy.get(row.locationShareId)) reachedBy.set(row.locationShareId, at)
    }
    const positions = []
    for (const [shareId, reached] of reachedBy) {
        const share = find(SHARE).condition("locationShareId", shareId).one()
        if (!isActive(share, now) || share.ownerUserId === me || isHiddenFrom(share, me)) continue
        const stored = [find(LATEST).condition("locationShareId", shareId).one()]
        if (share.takeXmppLocation === "Y") stored.push(find(XMPP_LATEST).condition("locationShareId", shareId).one())
        const shown = stored
            .filter(row => row && row.latitude != null && row.longitude != null)
            .filter(row => millis(row.receivedDate) != null && millis(row.receivedDate) >= reached
                && millis(row.observedDate) != null && millis(row.observedDate) >= takenFrom(share, reached))
            .sort((a, b) => millis(b.receivedDate) - millis(a.receivedDate))[0]
        if (!shown) continue
        positions.push({
            shareId,
            ownerUserId: share.ownerUserId,
            event: "position",
            thruDate: millis(share.thruDate),
            observedDate: millis(shown.observedDate),
            latitude: shown.latitude,
            longitude: shown.longitude,
            accuracy: shown.accuracy
        })
    }
    return {positionList: positions}
}

/** A position the share took, to its XMPP contacts added by the time it was taken, with the share's end (for the session's own end). */
function pushXmppPosition(share, position) {
    const reachedBy = reachedByOf(share, position.observed)
    const contacts = xmppUserIds(share, activeAudience(share.locationShareId).filter(row => (millis(row.fromDate) ?? 0) <= reachedBy))
    pushXmpp(share, contacts.filter(id => !isHiddenFrom(share, id)), {
        event: "position",
        thruDate: millis(share.thruDate),
        observedDate: position.observed,
        latitude: position.latitude,
        longitude: position.longitude,
        accuracy: position.accuracy
    })
}

/** Whom a share's XMPP contacts are, in words: their JIDs, "jane@example.org and 2 more". */
function xmppWords(share) {
    const jids = activeAudience(share.locationShareId)
        .filter(row => row.audienceTypeEnumId === "LsaXmpp")
        .map(row => row.jid)
        .filter(Boolean)
    if (!jids.length) return ec.l10n.localize("nobody now")
    const and = " " + ec.l10n.localize("and") + " "
    if (jids.length <= 3) return jids.slice(0, -1).join(", ") + (jids.length > 1 ? and : "") + jids[jids.length - 1]
    return jids.slice(0, 3).join(", ") + and + (jids.length - 3) + " " + ec.l10n.localize("more")
}

/**
 * A position from the owner's XMPP app for one share that takes it (takeXmppLocation Y): the share's own rules (the
 * rate, the values, staleness, an approximate share's cell) against its XMPP latest, kept in LocationXmppLatest and
 * pushed to the share's XMPP contacts only, never to its users, groups or link, never its LocationLatest or trail
 * (plans/archive/Location-Sharing.md §3.6). The first one a share takes tells the owner's XMPP sessions that their XMPP app's
 * location is shared, with whom and until when.
 */
function takeXmpp(shareId, p) {
    const share = ownShare(shareId, true)
    // received once the share's lock is held, as report#Position takes its time
    const now = nowMillis()
    if (!share) return notFound(404)
    if (!isActive(share, now)) return {statusCode: 410, reasonCode: "SHARE_ENDED"}
    if (share.takeXmppLocation !== "Y") return {statusCode: 403, reasonCode: "NO_XMPP_SHARE"}
    const latest = find(XMPP_LATEST).condition("locationShareId", share.locationShareId).one()
    const taken = takePosition(share, p, now, latest, () => latest || lastCellOf(share, now))
    if (!taken.position) return taken
    const {position, approximated} = taken
    // kept for the rate and staleness: no coordinates for an exact share, only the cell an approximate one holds (the
    // base of its next cell)
    ec.entity
        .makeValue(XMPP_LATEST)
        .setAll({
            locationShareId: share.locationShareId,
            latitude: approximated ? position.latitude : null,
            longitude: approximated ? position.longitude : null,
            accuracy: approximated ? position.accuracy : null,
            observedDate: new Date(position.observed),
            receivedDate: new Date(now)
        })
        .createOrUpdate()
    pushXmppPosition(share, position)
    if (!latest) {
        const owner = namesOf([share.ownerUserId])[share.ownerUserId] || {}
        pushXmpp(share, [share.ownerUserId], {
            event: "feeding",
            thruDate: millis(share.thruDate),
            text:
                ec.l10n.localize("Your XMPP app's location is shared with") +
                " " +
                xmppWords(share) +
                " " +
                ec.l10n.localize("until") +
                " " +
                untilWords(millis(share.thruDate), now, owner.timeZone || null)
        })
    }
    return {statusCode: 200}
}

/** One share's take of an XMPP position, its refusal's error kept out of the caller's messages: its outcome alone. */
function takeXmppQuiet(shareId, parameters) {
    ec.message.pushErrors()
    try {
        return takeXmpp(shareId, parameters) || {}
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

/**
 * report#XmppPosition (plans/archive/Location-Sharing.md §3.6, LL5): a user location publish (XEP-0080) from the caller's own
 * XMPP client, taken by each of the caller's active shares whose owner turned on takeXmppLocation and that has an XMPP
 * contact in its audience (takeXmpp: to those contacts only). None: NO_XMPP_SHARE, so a client's setting never starts a
 * share or feeds one the owner did not choose. A client clock more than a minute ahead is taken again with the server's
 * time, as a browser page does. Out the outcome of the best of them: 200 when one took it, else 429 when one was too
 * soon, else STALE, else the first refusal.
 */
function xmppReport(p) {
    const me = ec.user.userId
    const now = nowMillis()
    const noShare = {statusCode: 403, reasonCode: "NO_XMPP_SHARE"}
    if (!me) return noShare
    const shareIds = Array.from(
        find(SHARE)
            .condition("ownerUserId", me)
            .condition("takeXmppLocation", "Y")
            .condition("revokedDate", null)
            .condition("endedDate", null)
            .condition("thruDate", "greater", new Date(now))
            .selectField("locationShareId")
            .orderBy("locationShareId")
            .list()
    ).map(row => row.locationShareId)
    if (!shareIds.length) return noShare
    const withXmpp = new Set(
        Array.from(
            find(AUDIENCE)
                .condition("locationShareId", "in", shareIds)
                .condition("audienceTypeEnumId", "LsaXmpp")
                .condition("revokedDate", null)
                .selectField("locationShareId")
                .list()
        ).map(row => row.locationShareId)
    )
    const outcomes = []
    for (const shareId of shareIds.filter(id => withXmpp.has(id))) {
        const asked = {latitude: p.latitude, longitude: p.longitude, accuracy: p.accuracy}
        const observed = blank(p.observedMillis) ? null : new Date(Number(p.observedMillis))
        let out = takeXmppQuiet(shareId, Object.assign({observedDate: observed}, asked))
        if (out.reasonCode === "CLOCK_AHEAD") out = takeXmppQuiet(shareId, asked)
        outcomes.push(out)
    }
    if (!outcomes.length) return noShare
    const first = test => outcomes.find(test)
    const best =
        first(out => out.statusCode === 200) ||
        first(out => out.statusCode === 429) ||
        first(out => out.reasonCode === "STALE") ||
        outcomes[0]
    return {statusCode: best.statusCode, reasonCode: best.reasonCode || null, retryAfterSeconds: best.retryAfterSeconds || null}
}

function positionOf(row, now) {
    if (!row) return null
    const observed = millis(row.observedDate)
    return {
        latitude: row.latitude,
        longitude: row.longitude,
        accuracy: row.accuracy,
        heading: row.heading,
        speed: row.speed,
        batteryLevel: row.batteryLevel == null ? null : Number(row.batteryLevel),
        observedDate: observed,
        ageSeconds: observed == null ? null : Math.max(0, Math.round((now - observed) / 1000)),
        // "mesh": its owner's mesh radio's advert, as old as its age says (plans/archive/Chat-Mesh.md §4.11)
        source: row.positionSource || null
    }
}

/** A latest row's position with when the server received it, for a viewer's check ([latestSince]), which drops it. */
function receivedPositionOf(row, now) {
    const position = positionOf(row, now)
    if (position) position.receivedDate = millis(row.receivedDate)
    return position
}

function latestByShare(shareIds, now) {
    const out = {}
    if (!shareIds.length) return out
    for (const row of find(LATEST).condition("locationShareId", "in", shareIds).list()) out[row.locationShareId] = positionOf(row, now)
    return out
}

/** A share as its owner reads it: its audience with names, never a link's token or digest. */
function ownerView(share, now) {
    const rows = Array.from(find(AUDIENCE).condition("locationShareId", share.locationShareId).orderBy("audienceSeqId").list())
    const people = namesOf(rows.filter(row => row.userId).map(row => row.userId))
    const groupIds = rows.filter(row => row.userGroupId).map(row => row.userGroupId)
    const groups = groupNamesOf(groupIds)
    const active = isActive(share, now)
    const rooms = roomNamesOf(rows.filter(row => row.chatRoomId).map(row => row.chatRoomId))
    const audienceList = rows.map(row => ({
        audienceSeqId: row.audienceSeqId,
        audienceTypeEnumId: row.audienceTypeEnumId,
        userId: row.userId || null,
        // a person's name; an XMPP contact is named by its JID
        userName: row.audienceTypeEnumId === "LsaUser" && row.userId ? (people[row.userId] || {}).name || row.userId : null,
        userGroupId: row.userGroupId || null,
        groupName: row.userGroupId ? groups[row.userGroupId] || row.userGroupId : null,
        peopleText: row.userGroupId && active && row.revokedDate == null ? groupPeopleWords(row, now) : null,
        jid: row.jid || null,
        chatRoomId: row.chatRoomId || null,
        roomName: row.chatRoomId ? rooms[row.chatRoomId] || row.chatRoomId : null,
        hasLink: row.audienceTypeEnumId === "LsaLink",
        lastViewedDate: millis(row.lastViewedDate),
        revoked: row.revokedDate != null
    }))
    return Object.assign(
        viewerView(share, now),
        {
            purposeText: share.purposeText || null,
            keepTrail: share.keepTrail === "Y",
            trailKeepDays: share.trailKeepDays,
            revokedDate: millis(share.revokedDate),
            endedDate: millis(share.endedDate),
            active,
            // where it is sent from: a device of the owner's (its name, and whether it is this request's) or a browser page;
            // never the device key's id
            sentFromDevice: !!share.userLoginKeyId,
            deviceName: deviceNameOf(share.userLoginKeyId),
            fromThisDevice: !!share.userLoginKeyId && share.userLoginKeyId === deviceKeyId(),
            audienceVersion: Number(share.audienceVersion) || 0,
            audienceList
        },
        lastSourceOf(share, now)
    )
}

/**
 * For the owner: whether the owner's XMPP app feeds the share (takeXmppLocation), the age of its last position from
 * there (never the position), and where the share's last position came from, by the server's receive time: "xmpp"
 * (the owner's XMPP app, to its XMPP contacts only) or "device" (a page or the phone), or null for none yet.
 */
function lastSourceOf(share, now) {
    const take = share.takeXmppLocation === "Y"
    const takeMesh = share.takeMeshLocation === "Y"
    if (!isActive(share, now)) return {takeXmppLocation: take, takeMeshLocation: takeMesh, xmppAgeSeconds: null, lastSource: null}
    const xmpp = find(XMPP_LATEST).condition("locationShareId", share.locationShareId).selectField("observedDate,receivedDate").one()
    const latest = find(LATEST).condition("locationShareId", share.locationShareId).selectField("receivedDate,positionSource").one()
    const xmppReceived = xmpp ? millis(xmpp.receivedDate) : null
    const received = latest ? millis(latest.receivedDate) : null
    const observed = xmpp ? millis(xmpp.observedDate) : null
    let lastSource = null
    if (xmppReceived != null && (received == null || xmppReceived > received)) lastSource = "xmpp"
    else if (received != null) lastSource = latest.positionSource === "mesh" ? "mesh" : "device"
    return {
        takeXmppLocation: take,
        takeMeshLocation: takeMesh,
        xmppAgeSeconds: observed == null ? null : Math.max(0, Math.round((now - observed) / 1000)),
        lastSource
    }
}

/** The names of chat rooms, by id. */
function roomNamesOf(roomIds) {
    const out = {}
    if (!roomIds.length) return out
    for (const row of find(CHAT_ROOM).condition("chatRoomId", "in", Array.from(new Set(roomIds))).selectField("chatRoomId,roomName").list())
        out[row.chatRoomId] = row.roomName || row.chatRoomId
    return out
}

/** A share as its audience reads it. */
function viewerView(share, now) {
    const thru = millis(share.thruDate)
    return {
        shareId: share.locationShareId,
        ownerUserId: share.ownerUserId,
        label: share.label || null,
        purposeText: share.purposeText || null,
        fromDate: millis(share.fromDate),
        thruDate: thru,
        thruText: ec.l10n.format(new Date(thru), "yyyy-MM-dd HH:mm"),
        approximate: share.precisionEnumId === "LspApproximate",
        keepTrail: share.keepTrail === "Y",
        ongoing: share.ongoing === "Y"
    }
}

/** find#MyShares: the caller's own shares, the active ones or all of them. */
function findMine(p) {
    const now = nowMillis()
    let shares = find(SHARE).condition("ownerUserId", ec.user.userId)
    if (!yes(p.includeEnded))
        shares = shares
            .condition("revokedDate", null)
            .condition("endedDate", null)
            .condition("thruDate", "greater", new Date(now))
    const rows = Array.from(shares.orderBy("-fromDate").limit(LIST_MAX).list())
    const latest = latestByShare(
        rows.filter(share => isActive(share, now)).map(share => share.locationShareId),
        now
    )
    const shareList = rows.map(share =>
        Object.assign(ownerView(share, now), {
            latest: latest[share.locationShareId] || null,
            trailCount: share.keepTrail === "Y" ? find(TRAIL).condition("locationShareId", share.locationShareId).count() : 0
        })
    )
    return {shareList}
}

/** find#SharedWithMe: the active shares of others whose current audience holds the caller. */
function findShared() {
    const me = ec.user.userId
    const now = nowMillis()
    const ids = new Set()
    // by the caller's own name or a room of two, until its owner is known (hiddenOwners)
    const named = []
    // when each share's audience first reached the caller: a person's entry by its fromDate, a group's by its snapshot
    const reach = {}
    const sooner = (shareId, at) => {
        if (at != null && (reach[shareId] == null || at < reach[shareId])) reach[shareId] = at
    }
    for (const row of find(AUDIENCE)
        .condition("audienceTypeEnumId", "LsaUser")
        .condition("userId", me)
        .condition("revokedDate", null)
        .selectField("locationShareId,fromDate")
        .list()) {
        named.push({shareId: row.locationShareId, at: millis(row.fromDate) ?? now, isRoom: false})
    }
    // a group entry whose snapshot holds the caller by a membership row of the group that is still current
    const memberships = Array.from(
        find(GROUP_MEMBER)
            .condition("userId", me)
            .conditionDate("fromDate", "thruDate", null)
            .selectField("userGroupId,userGroupMemberId")
            .list()
    )
    const current = new Map(memberships.map(member => [member.userGroupMemberId, member.userGroupId]))
    const snapshots = Array.from(
        find(AUDIENCE_MEMBER).condition("userId", me).selectField("locationShareId,audienceSeqId,userGroupMemberId,reachedDate").list()
    )
    if (memberships.length && snapshots.length) {
        const held = {}
        for (const row of snapshots) held[row.locationShareId + "|" + row.audienceSeqId] = row
        const rows = find(AUDIENCE)
            .condition("locationShareId", "in", Array.from(new Set(snapshots.map(row => row.locationShareId))))
            .condition("audienceTypeEnumId", "LsaUserGroup")
            .condition("revokedDate", null)
            .selectField("locationShareId,audienceSeqId,userGroupId,fromDate")
        for (const row of rows.list()) {
            const snapshot = held[row.locationShareId + "|" + row.audienceSeqId]
            if (snapshot?.userGroupMemberId && current.get(snapshot.userGroupMemberId) === row.userGroupId) {
                ids.add(row.locationShareId)
                sooner(row.locationShareId, snapshot.reachedDate != null ? millis(snapshot.reachedDate) : millis(row.fromDate) ?? now)
            }
        }
    }
    // a chat room entry whose room the caller is a current member of (in sight), from when they joined; the blocks
    // between the caller and the owner are applied below, to the shares reached only by a room
    const viaRoom = new Set()
    const myRooms = {}
    for (const member of find(CHAT_MEMBER)
        .condition("userId", me)
        .condition("leftDate", null)
        .condition("filterEnumId", null)
        .selectField("chatRoomId,joinedDate")
        .list())
        myRooms[member.chatRoomId] = millis(member.joinedDate)
    if (Object.keys(myRooms).length) {
        const ofRooms = Array.from(
            find(AUDIENCE)
                .condition("audienceTypeEnumId", "LsaChatRoom")
                .condition("chatRoomId", "in", Object.keys(myRooms))
                .condition("revokedDate", null)
                .selectField("locationShareId,chatRoomId,fromDate")
                .list()
        )
        // an archived room reaches nobody meanwhile (roomEntryUserIds)
        const inUse = new Set()
        if (ofRooms.length) {
            const roomIds = Array.from(new Set(ofRooms.map(row => row.chatRoomId)))
            for (const room of find(CHAT_ROOM).condition("chatRoomId", "in", roomIds).condition("archivedDate", null).selectField("chatRoomId").list())
                inUse.add(room.chatRoomId)
        }
        const rows = ofRooms.filter(row => inUse.has(row.chatRoomId))
        const ofTwo = roomsOfTwo(Array.from(new Set(rows.map(row => row.chatRoomId))))
        for (const row of rows) {
            const from = millis(row.fromDate) ?? now
            const joined = myRooms[row.chatRoomId]
            const at = joined != null && joined > from ? joined : from
            if (ofTwo.has(row.chatRoomId)) {
                named.push({shareId: row.locationShareId, at, isRoom: true})
                continue
            }
            viaRoom.add(row.locationShareId)
            sooner(row.locationShareId, at)
        }
    }
    if (named.length) {
        const ownerOf = new Map(
            Array.from(
                find(SHARE)
                    .condition("locationShareId", "in", Array.from(new Set(named.map(entry => entry.shareId))))
                    .condition("endedDate", null)
                    .condition("thruDate", "greater", new Date(now))
                    .selectField("locationShareId,ownerUserId")
                    .list()
            ).map(row => [row.locationShareId, row.ownerUserId])
        )
        const hidden = hiddenOwners(me, Array.from(ownerOf.values()).filter(id => id !== me))
        for (const {shareId, at, isRoom} of named) {
            if (!ownerOf.has(shareId) || hidden.has(ownerOf.get(shareId))) continue
            if (isRoom) viaRoom.add(shareId)
            else ids.add(shareId)
            sooner(shareId, at)
        }
    }
    const viaRoomOnly = new Set(Array.from(viaRoom).filter(shareId => !ids.has(shareId)))
    for (const shareId of viaRoom) ids.add(shareId)
    if (!ids.size) return {shareList: []}
    let shares = Array.from(
        find(SHARE)
            .condition("locationShareId", "in", Array.from(ids))
            .condition("ownerUserId", "not-equals", me)
            .condition("revokedDate", null)
            .condition("endedDate", null)
            .condition("thruDate", "greater", new Date(now))
            .orderBy("thruDate")
            .limit(LIST_MAX)
            .list()
    )
    const roomOwners = Array.from(new Set(shares.filter(share => viaRoomOnly.has(share.locationShareId)).map(share => share.ownerUserId)))
    if (roomOwners.length) {
        const blocks = ec.resource.script(CHAT_BLOCKS)
        const apart = new Set(Array.from(blocks.execute("blockedBy", {userId: me}).userIdList || []))
        for (const id of Array.from(blocks.execute("blockersOf", {senderUserId: me, userIdList: roomOwners}).userIdList || [])) apart.add(id)
        shares = shares.filter(share => !viaRoomOnly.has(share.locationShareId) || !apart.has(share.ownerUserId))
    }
    const latest = {}
    for (const row of find(LATEST).condition("locationShareId", "in", shares.map(share => share.locationShareId)).list())
        latest[row.locationShareId] = receivedPositionOf(row, now)
    const owners = namesOf(Array.from(new Set(shares.map(share => share.ownerUserId))))
    const shareList = shares.map(share =>
        Object.assign(viewerView(share, now), {
            ownerName: (owners[share.ownerUserId] || {}).name || share.ownerUserId,
            latest: latestSince(share, latest[share.locationShareId] || null, reach[share.locationShareId])
        })
    )
    return {shareList}
}

/** get#Share: for the owner, or the current audience of an active share; the trail in bounded pages. */
function get(p) {
    const now = nowMillis()
    const share = shareOf(p.shareId)
    const owner = share != null && share.ownerUserId === ec.user.userId
    // a viewer is one the share's current audience reaches (reachedAt is that check too), and sees what the device took
    // and the server received from when it first reached them on; the owner sees everything
    const reached = !share || owner || !isActive(share, now) ? null : reachedAt(share, ec.user.userId)
    if (!share || (!owner && reached == null)) return notFound()
    const view = owner ? ownerView(share, now) : viewerView(share, now)
    if (!owner) view.ownerName = (namesOf([share.ownerUserId])[share.ownerUserId] || {}).name || share.ownerUserId
    const latestRow = isActive(share, now) ? find(LATEST).condition("locationShareId", share.locationShareId).one() : null
    const latest = owner ? positionOf(latestRow, now) : latestSince(share, receivedPositionOf(latestRow, now), reached)
    const pageSize = Math.max(1, Math.min(TRAIL_PAGE_MAX, Number(p.trailPageSize) || 500))
    const pageIndex = Math.max(0, Number(p.trailPageIndex) || 0)
    let trailList = []
    let trailCount = 0
    if (share.keepTrail === "Y") {
        let trail = find(TRAIL).condition("locationShareId", share.locationShareId)
        if (!owner)
            trail = trail
                .condition("observedDate", "greater-equals", new Date(takenFrom(share, reached)))
                .condition("receivedDate", "greater-equals", new Date(reached))
        trailCount = trail.count()
        trailList = Array.from(
            trail
                .orderBy("observedDate")
                .offset(pageIndex * pageSize)
                .limit(pageSize)
                .list()
        ).map(row => positionOf(row, now))
    }
    return {
        share: view,
        latest,
        trailList,
        trailCount,
        trailPageIndex: pageIndex,
        trailPageSize: pageSize,
        trailPageMaxIndex: Math.max(0, Math.ceil(trailCount / pageSize) - 1)
    }
}

/** delete#Trail: the caller's own share's trail, all of it, now. */
function deleteTrail(p) {
    const share = ownShare(p.shareId)
    if (!share) return notFound()
    return {deletedCount: find(TRAIL).condition("locationShareId", share.locationShareId).deleteAll()}
}

/**
 * The rows of a stage of the clean, in batches by (orderField, shareId) from the oldest, each share in its own
 * transaction: a failure is logged by the share's id, the clean goes on, and the shares that failed are tried once more
 * after the rest. A stage ends at a short batch, or after CLEAN_STAGE_MILLIS of the clock.
 */
function eachShare(makeFind, orderField, counts, countName, work) {
    const started = Date.now()
    const failed = []
    // work answers how many it did; that is counted only once its transaction has committed
    const run = (shareId, last) => {
        try {
            counts[countName] += Number(
                ec.transaction.runRequireNew(60, "Could not clean a location share", () => work(shareId)) || 0
            )
            return true
        } catch (err) {
            if (last) {
                counts.failedCount++
                ec.logger.error(`Could not clean location share ${shareId}: ${err && err.message ? err.message : err}`)
            }
            return false
        }
    }
    const conditions = ec.entity.conditionFactory
    let after = null
    while (Date.now() - started < CLEAN_STAGE_MILLIS) {
        let batch = makeFind().selectField("locationShareId," + orderField)
        if (after != null)
            batch = batch.condition(
                conditions.makeCondition(
                    conditions.makeCondition(orderField, "greater", after.value),
                    "or",
                    conditions.makeCondition(
                        conditions.makeCondition(orderField, "equals", after.value),
                        "and",
                        conditions.makeCondition("locationShareId", "greater", after.locationShareId)
                    )
                )
            )
        const rows = Array.from(
            batch
                .orderBy(orderField + ",locationShareId")
                .limit(CLEAN_BATCH)
                .list()
        )
        for (const row of rows) if (!run(row.locationShareId, false)) failed.push(row.locationShareId)
        if (rows.length < CLEAN_BATCH) break
        const last = rows[rows.length - 1]
        after = {value: last[orderField], locationShareId: last.locationShareId}
    }
    for (const shareId of failed) run(shareId, true)
}

/**
 * A removed share's chat links (moqui.chat.ChatLiveShare, plans/archive/Location-Sharing.md §3.5: a live location message's room),
 * in the share's own transaction with the rest of it: an ended share keeps its links until it is removed here (Chat's
 * revoke skips a share that is not on), and a share whose links cannot be deleted is not removed either. It is kept with
 * its links, tried again after the rest and counted as failed, and waits for the next clean, so no link is left naming
 * a share that is gone.
 */
const dropChatLinks = shareId => find("moqui.chat.ChatLiveShare").condition("locationShareId", shareId).deleteAll()

/** clean#LocationShares, hourly: the shares past their end ended, the trails past their days deleted, old shares removed. */
function clean() {
    const now = nowMillis()
    const counts = {movedCount: 0, endedCount: 0, trailDeletedCount: 0, removedCount: 0, failedCount: 0}
    const maxDays = setting("trail-max-days", 30)
    // the ongoing shares whose device did not report: their ends moved forward first, so none ends while the setting is
    // on; turned off, this stage does nothing and the next ends each at its current end
    if (ongoingAllowed())
        eachShare(
            () =>
                find(SHARE)
                    .condition("endedDate", null)
                    .condition("ongoing", "Y")
                    .condition("revokedDate", null)
                    .condition("thruDate", "greater", new Date(now))
                    .condition("thruDate", "less", new Date(now + windowMillis() / 2)),
            "thruDate",
            counts,
            "movedCount",
            shareId => (moveEnd(shareOf(shareId, true), nowMillis()) ? 1 : 0)
        )
    eachShare(
        () => find(SHARE).condition("endedDate", null).condition("thruDate", "less-equals", new Date(now)),
        "thruDate",
        counts,
        "endedCount",
        shareId => {
            const share = shareOf(shareId, true)
            if (!share || share.endedDate != null) return 0
            endShare(share, now)
            return 1
        }
    )
    eachShare(
        () => find(SHARE).condition("trailPurgeDate", "less-equals", new Date(now)),
        "trailPurgeDate",
        counts,
        "trailDeletedCount",
        shareId => {
            const share = shareOf(shareId, true)
            if (!share) return 0
            const deleted = find(TRAIL).condition("locationShareId", shareId).deleteAll()
            share.trailPurgeDate = null
            share.update()
            return deleted
        }
    )
    eachShare(
        () =>
            find(SHARE)
                .condition("trailPurgeDate", null)
                .condition("endedDate", "less", new Date(now - maxDays * DAY)),
        "endedDate",
        counts,
        "removedCount",
        shareId => {
            if (find(TRAIL).condition("locationShareId", shareId).count() > 0) return 0
            // the links with the rest, in the share's transaction: a share whose links could not go is kept with them
            // (tried again after the rest, then counted as failed) and waits for the next clean
            dropChatLinks(shareId)
            find(LATEST).condition("locationShareId", shareId).deleteAll()
            find(XMPP_LATEST).condition("locationShareId", shareId).deleteAll()
            find(AUDIENCE_MEMBER).condition("locationShareId", shareId).deleteAll()
            find(AUDIENCE).condition("locationShareId", shareId).deleteAll()
            find(SHARE).condition("locationShareId", shareId).deleteAll()
            return 1
        }
    )
    if (counts.movedCount || counts.endedCount || counts.trailDeletedCount || counts.removedCount || counts.failedCount)
        ec.logger.info(
            `Location shares: ${counts.movedCount} moved on, ${counts.endedCount} ended, ${counts.trailDeletedCount} trail points deleted, ${counts.removedCount} removed, ${counts.failedCount} failed`
        )
    return counts
}

/**
 * get#ShellIndicator, the shell-indicator provider the framework's conf registers for every signed-in user (plans/archive/Location-Sharing.md §1 "Visible to everyone it
 * concerns", §3.3): while the caller has any active share of their own, the app bar's "Sharing location" chip on every
 * screen, to Maps › My location shares (every signed-in user opens it). A count of the caller's own shares, no audience or position read; asked
 * again by the shell at the soonest end and on the owner's own pushes of a share's start, change or end.
 */
function indicator() {
    const me = ec.user.userId
    // read again on the owner's own pushes of a start, change or end, whether or not a share is on now
    const refreshOn = [{topicPrefix: "locationShare:", events: ["started", "changed", "ended"]}]
    if (!me) return {indicators: [], refreshOn}
    const now = nowMillis()
    const ends = Array.from(
        find(SHARE)
            .condition("ownerUserId", me)
            .condition("revokedDate", null)
            .condition("endedDate", null)
            .condition("thruDate", "greater", new Date(now))
            .selectField("thruDate")
            .list()
    ).map(row => millis(row.thruDate))
    if (!ends.length) return {indicators: [], refreshOn}
    const label = ec.l10n.localize("Sharing location") + (ends.length > 1 ? " (" + ends.length + ")" : "")
    return {
        indicators: [
            {
                key: "locationSharing",
                label,
                icon: "sym_o_share_location",
                tone: "positive",
                title: ec.l10n.localize("Who sees my location"),
                // My location shares, which every signed-in user may open (Maps users get Open in Maps there)
                url: "/qapps/maps/MyShares",
                refreshInSeconds: Math.max(0, Math.ceil((Math.min(...ends) - now) / 1000))
            }
        ],
        refreshOn
    }
}

/**
 * Whom an own share is with, in words the owner can check, for the app's own confirmation and notification: each person
 * by name and unique username ("Sam Smith (sam)"), a group by its name and how many members its snapshot reaches
 * ("Family (4 members)"), an XMPP contact by JID, the link as "anyone with the guest link"; at most three, then how many
 * more. Its revoked entries are left out.
 */
function audienceWords(share) {
    const rows = activeAudience(share.locationShareId)
    const userIds = rows.filter(row => row.audienceTypeEnumId === "LsaUser" && row.userId).map(row => row.userId)
    const accounts = {}
    if (userIds.length)
        for (const row of find(ACCOUNT).condition("userId", "in", userIds).selectField("userId,userFullName,username").list())
            accounts[row.userId] = row
    const groupIds = rows.filter(row => row.userGroupId).map(row => row.userGroupId)
    const groups = groupNamesOf(groupIds)
    const rooms = roomNamesOf(rows.filter(row => row.chatRoomId).map(row => row.chatRoomId))
    const words = rows.map(row => {
        switch (row.audienceTypeEnumId) {
            case "LsaUser": {
                const account = accounts[row.userId] || {}
                const name = account.userFullName || account.username || row.userId
                return account.username && account.username !== name ? `${name} (${account.username})` : name
            }
            case "LsaUserGroup": {
                const members = find(AUDIENCE_MEMBER).condition({locationShareId: share.locationShareId, audienceSeqId: row.audienceSeqId}).count()
                return `${groups[row.userGroupId] || row.userGroupId} (${members} ${ec.l10n.localize(members === 1 ? "member" : "members")})`
            }
            case "LsaChatRoom": {
                const members = roomEntryUserIds(share, row).length
                return `${rooms[row.chatRoomId] || row.chatRoomId} (${members} ${ec.l10n.localize(members === 1 ? "member" : "members")})`
            }
            case "LsaXmpp":
                return row.jid
            case "LsaLink":
                return ec.l10n.localize("anyone with the guest link")
            default:
                return null
        }
    }).filter(Boolean)
    if (!words.length) return ec.l10n.localize("nobody now")
    if (words.length <= 3) return words.slice(0, -1).join(", ") + (words.length > 1 ? " " + ec.l10n.localize("and") + " " : "") + words[words.length - 1]
    return words.slice(0, 3).join(", ") + " " + ec.l10n.localize("and") + " " + (words.length - 3) + " " + ec.l10n.localize("more")
}

/**
 * get#AppShare: an active share of the caller's own as the Android app confirms and shows it before it sends it
 * (plans/archive/Location-Sharing.md §3.4): whom with, until when (untilText, in the caller's zone, with the weekday when not
 * today), exact or approximate, its report interval, its audience's revision, and whether this request's device sends
 * it; from the server, never the page's words.
 */
function appShare(p) {
    const now = nowMillis()
    const share = ownShare(p.shareId, false)
    if (!share) return notFound()
    if (!isActive(share, now)) return refuse("SHARE_ENDED", "This share has ended: start a new one")
    const view = ownerView(share, now)
    const approximate = share.precisionEnumId === "LspApproximate"
    const minimum = setting("min-interval-seconds", 5)
    const thru = millis(share.thruDate)
    return {
        share: Object.assign(
            {
                shareId: share.locationShareId,
                fromDate: millis(share.fromDate),
                thruDate: thru,
                untilText: untilWords(thru, now, ec.user.timeZone),
                ongoing: share.ongoing === "Y",
                approximate,
                keepTrail: share.keepTrail === "Y",
                intervalSeconds: approximate ? Math.max(minimum, setting("approximate-interval-seconds", 60)) : minimum,
                // the owner's XMPP app's location goes to the share's XMPP contacts too (plans/archive/Location-Sharing.md §3.6):
                // the app's dialog and notification say so, from these words, which they put mid-sentence ("to ... until
                // 15:30"), so as a parenthetical; the version raised by turning it on asks for that confirmation
                audienceText:
                    audienceWords(share) +
                    (share.takeXmppLocation === "Y" && xmppUserIds(share).length
                        ? " (" + ec.l10n.localize("your XMPP app's location also goes to your XMPP contacts") + ")"
                        : ""),
                audienceVersion: Number(share.audienceVersion) || 0,
                fromThisDevice: view.fromThisDevice
            }
        )
    }
}

/**
 * stop#DeviceShares: a device key revoked (its owner's sign-out, the device list, an administrator ending it): every
 * active share it sends is stopped, as stop#Share does, so none stays on with nothing sending it, also when the device
 * could not tell the server itself (plans/archive/Location-Sharing.md §3.4). Called by the framework (login.rs, Identity.js)
 * with the key's stored hash, in a transaction of its own (force-new) so it never touches the revoke's. Each share in a
 * transaction of its own too; one not of the key's own user (data that does not hold together) is refused by name and
 * left as it is, and the rest go on.
 */
function deviceShares(p) {
    const id = text(p.userLoginKeyId)
    // the key's user as the revoke knows it: the key's row is the revoke's to write, never read here
    const keyUserId = text(p.ownerUserId)
    if (!id || !keyUserId) return {stoppedCount: 0}
    let stoppedCount = 0
    for (const listed of Array.from(find(SHARE).condition("userLoginKeyId", id).condition("endedDate", null).selectField("locationShareId,ownerUserId").list())) {
        if (listed.ownerUserId !== keyUserId) {
            ec.message.addError(ec.l10n.localize("Location share") + " " + listed.locationShareId + ": " + ec.l10n.localize("not the device key's user's, left as it is"))
            continue
        }
        // each on its own: one that fails is logged by its id and the rest go on
        try {
            let ended = false
            ec.transaction.runRequireNew(30, "Error stopping location share " + listed.locationShareId, () => {
                const now = nowMillis()
                const share = find(SHARE).condition("locationShareId", listed.locationShareId).forUpdate(true).one()
                if (!share || share.endedDate != null) return
                if (share.revokedDate == null && millis(share.thruDate) > now) share.revokedDate = new Date(now)
                endShare(share, now)
                ended = true
            })
            // counted once its transaction committed
            if (ended) stoppedCount++
        } catch (err) {
            ec.logger.error(`Location share ${listed.locationShareId} of a revoked device key was not stopped: ${err && err.message ? err.message : err}`)
        }
    }
    return {stoppedCount}
}

/**
 * get#ShareStatus (internal): whether a share of this owner is active, and nothing else of it; for Chat's live location
 * card (plans/archive/Location-Sharing.md §3.5), which says "Live location ended" rather than "not shared with you" to a member of
 * the room the share's message is in, once get#Share has refused them. A share of another owner answers as none.
 */
function status(p) {
    const ownerUserId = text(p.ownerUserId)
    const share = ownerUserId ? shareOf(p.shareId, false, ownerUserId) : null
    return {found: !!share, active: isActive(share, nowMillis())}
}

/**
 * get#LiveShareCounts, for System › Monitor › Live location (plans/archive/Location-Sharing.md §1, "Monitor shows counts
 * only"): how many shares are on now, how many of them have a guest link (an LsaLink entry not taken out), how many a chat
 * link (a live location message's moqui.chat.ChatLiveShare), and how many end within the hour. Numbers only: the reads
 * take a share's id, its end and whether it is ongoing, and nothing of an owner, a label, an audience, a link or a
 * position; nothing of a share is answered or logged. A share with both kinds of link is in both counts, one with
 * neither in liveCount alone. An ongoing share is not one that ends within the hour while location@allow-ongoing is
 * true, since its end is moved forward. The shares are read in batches by their id.
 */
function liveCounts() {
    const now = nowMillis()
    const soon = now + HOUR
    const endsMove = ongoingAllowed()
    const counts = {liveCount: 0, guestLinkCount: 0, chatLinkCount: 0, endingSoonCount: 0}
    // how many of a batch's shares have a row of the entity: each share once, however many rows it has
    const sharesWith = (entity, shareIds, narrow) =>
        Array.from(
            narrow(find(entity).condition("locationShareId", "in", shareIds))
                .selectField("locationShareId")
                .distinct(true)
                .list()
        ).length
    let after = null
    for (;;) {
        let batch = find(SHARE)
            .condition("revokedDate", null)
            .condition("endedDate", null)
            .condition("thruDate", "greater", new Date(now))
        if (after != null) batch = batch.condition("locationShareId", "greater", after)
        const rows = Array.from(
            batch
                .selectField("locationShareId,thruDate,ongoing")
                .orderBy("locationShareId")
                .limit(CLEAN_BATCH)
                .list()
        )
        if (!rows.length) break
        const shareIds = rows.map(row => row.locationShareId)
        counts.liveCount += rows.length
        counts.endingSoonCount += rows.filter(row => millis(row.thruDate) <= soon && !(endsMove && yes(row.ongoing))).length
        counts.guestLinkCount += sharesWith(AUDIENCE, shareIds, rowFind =>
            rowFind.condition("audienceTypeEnumId", "LsaLink").condition("revokedDate", null)
        )
        counts.chatLinkCount += sharesWith("moqui.chat.ChatLiveShare", shareIds, rowFind => rowFind)
        if (rows.length < CLEAN_BATCH) break
        after = shareIds[shareIds.length - 1]
    }
    return counts
}

// ----- guest links (plans/archive/Location-Sharing.md §3.7): the public page Maps/SharedLocation.xml at /location/<selector>, its
// secret in the link's fragment, posted by the page. The page answers the share's label, its purpose text and its latest
// position with its age, on the outline or a basemap the installation marks public, and nothing else. -----

/** A link's row by its selector, or null; a selector that is not one is none. */
function linkRow(selector, forUpdate) {
    const key = text(selector)
    if (!LINK_PART.test(key)) return null
    const found = Array.from(
        find(AUDIENCE).condition("tokenSelector", key).condition("audienceTypeEnumId", "LsaLink").forUpdate(!!forUpdate).limit(2).list()
    )
    return found.length === 1 ? found[0] : null
}

/** A wrong credential, counted against the client by the web protection as a wrong password is; nothing outside a request. */
function noteAuthFailure() {
    if (ec.web && typeof ec.web.noteAuthFailure === "function") ec.web.noteAuthFailure()
}

/**
 * check#LinkKey, the token check of the /location/<selector> route: valid when the selector names a guest link that is
 * there, active or not, so that the page can say a share has ended; nothing of it is answered (routeContext is empty).
 * A selector that names none is a wrong credential to the route, which counts it.
 */
function linkCheck(p) {
    return {valid: linkRow(p.token, false) != null, routeContext: {}}
}

/** The guest page's answer for a refused read: a status and a reason, no error (the counts written stay). */
const linkRefused = (statusCode, reasonCode, extra) => Object.assign({statusCode, reasonCode}, extra || {})

/**
 * get#LinkShare, the guest page's read: the link by its selector, its secret checked against the token's digest (a wrong
 * one counted on the link, failedTries, and against the client; the link refused from location@link-max-failed-tries
 * on), refused once the share has ended or the link was taken out, and at most location@link-max-views-per-minute
 * reads a minute. A position received before the link was added is not answered (the reach rule), and an approximate
 * share's is its cell, as it was stored. Never an error message: a refusal is its status and reason only, and nothing
 * here logs the selector, the secret or a position.
 */
function linkRead(p) {
    const now = nowMillis()
    const secret = text(p.linkSecret)
    const row = linkRow(p.linkKey, true)
    if (!row || !LINK_PART.test(secret)) {
        noteAuthFailure()
        return linkRefused(404, "LINK_NOT_FOUND")
    }
    const maxFailed = setting("link-max-failed-tries", 10)
    if ((Number(row.failedTries) || 0) >= maxFailed) return linkRefused(403, "LINK_LOCKED")
    if (!System.secretEquals(ec.user.singleUseCodeHash(row.tokenSelector + "." + secret), row.tokenHash)) {
        row.failedTries = (Number(row.failedTries) || 0) + 1
        row.update()
        noteAuthFailure()
        return linkRefused(row.failedTries >= maxFailed ? 403 : 404, row.failedTries >= maxFailed ? "LINK_LOCKED" : "LINK_NOT_FOUND")
    }
    const share = shareOf(row.locationShareId)
    if (row.revokedDate != null || !isActive(share, now)) return linkRefused(410, "SHARE_ENDED")
    // the reads of the current minute, on the link's own row
    const maxViews = setting("link-max-views-per-minute", 30)
    const windowStart = millis(row.viewMinuteDate)
    if (windowStart != null && now - windowStart < MINUTE) {
        if ((Number(row.viewMinuteCount) || 0) >= maxViews)
            return linkRefused(429, "RATE_LIMITED", {retryAfterSeconds: Math.max(1, Math.ceil((windowStart + MINUTE - now) / 1000))})
        row.viewMinuteCount = (Number(row.viewMinuteCount) || 0) + 1
    } else {
        row.viewMinuteDate = new Date(now)
        row.viewMinuteCount = 1
    }
    row.lastViewedDate = new Date(now)
    row.update()
    // the reach rule: what was taken and received from when the link was added on
    const latestRow = find(LATEST).condition("locationShareId", share.locationShareId).one()
    const latest = latestSince(share, receivedPositionOf(latestRow, now), millis(row.fromDate) ?? now)
    return {
        statusCode: 200,
        share: {
            label: share.label || null,
            purposeText: share.purposeText || null,
            approximate: share.precisionEnumId === "LspApproximate"
        },
        latest: latest
            ? {latitude: latest.latitude, longitude: latest.longitude, accuracy: latest.accuracy, ageSeconds: latest.ageSeconds}
            : null,
        // the outline, or the one basemap the installation marks public (MapConfig.js publicBasemap)
        map: ec.resource.script("component://framework/service/org/moqui/maps/MapConfig.js").publicBasemap()
    }
}

/**
 * store#ShareRecord: the record a guest share is for (recordAdapterKey and recordKey, as MapAdapter names records) and
 * the record's end (recordThruDate, which the share's end, now and when extended, does not pass), on a share of the
 * caller's own; called only by a service that has checked the caller may act on the record (Mantle's
 * create#RecordGuestShare), never remotely (plans/archive/Location-Sharing.md §3.1, §3.7).
 */
function shareRecord(p) {
    const share = ownShare(p.shareId, true)
    if (!share) return notFound()
    if (share.ongoing === "Y") return refuse("ONGOING_SHARE", "An ongoing share is for no record")
    if (blank(p.recordAdapterKey) || blank(p.recordKey)) return refuse("BAD_RECORD", "A guest share names its record")
    const recordThru = millis(p.recordThruDate)
    if (recordThru == null) return refuse("BAD_RECORD", "A guest share names its record's end")
    if (millis(share.thruDate) > recordThru)
        return refuse("AFTER_RECORD_END", "A share for a record ends no later than the record's planned end")
    share.recordAdapterKey = text(p.recordAdapterKey)
    share.recordKey = text(p.recordKey)
    // update#Share extends it no later than this
    share.recordThruDate = new Date(recordThru)
    share.update()
    return {}
}

/**
 * stop#RecordShares: every active share for a record (recordAdapterKey and recordKey) stopped as stop#Share does, when
 * the record completes or is cancelled (Mantle's EECA; plans/archive/Location-Sharing.md §3.7). Each share in a transaction of
 * its own: one that fails is logged by its id and the rest go on.
 */
function recordShares(p) {
    if (blank(p.recordAdapterKey) || blank(p.recordKey)) return {stoppedCount: 0}
    let stoppedCount = 0
    const listed = Array.from(
        find(SHARE)
            .condition("recordAdapterKey", text(p.recordAdapterKey))
            .condition("recordKey", text(p.recordKey))
            .condition("endedDate", null)
            .selectField("locationShareId")
            .limit(LIST_MAX)
            .list()
    )
    for (const each of listed) {
        try {
            let ended = false
            ec.transaction.runRequireNew(30, "Error stopping location share " + each.locationShareId, () => {
                const now = nowMillis()
                const share = shareOf(each.locationShareId, true)
                if (!share || share.endedDate != null) return
                if (share.revokedDate == null && millis(share.thruDate) > now) share.revokedDate = new Date(now)
                endShare(share, now)
                ended = true
            })
            if (ended) stoppedCount++
        } catch (err) {
            ec.logger.error(`Location share ${each.locationShareId} of an ended record was not stopped: ${err && err.message ? err.message : err}`)
        }
    }
    return {stoppedCount}
}

/**
 * remind#OngoingShares, daily: each owner with an ongoing share not reminded for location@ongoing-reminder-days (from its
 * start, or its last reminder) gets one notice listing each of their ongoing shares and its audience, and each listed
 * share is stamped, so a second run the same day sends nothing. Each owner in a transaction of its own: one that fails is
 * logged and the rest go on.
 */
function remind() {
    const days = setting("ongoing-reminder-days", 30)
    const counts = {remindedCount: 0, failedCount: 0}
    if (!days) return counts
    const now = nowMillis()
    const due = new Date(now - days * DAY)
    const active = () =>
        find(SHARE)
            .condition("ongoing", "Y")
            .condition("endedDate", null)
            .condition("revokedDate", null)
            .condition("thruDate", "greater", new Date(now))
    const owners = new Set()
    for (const share of active().selectField("ownerUserId,fromDate,remindedDate").limit(10000).list())
        if (millis(share.remindedDate ?? share.fromDate) <= millis(due)) owners.add(share.ownerUserId)
    for (const ownerUserId of owners) {
        try {
            const sent = ec.transaction.runRequireNew(60, "Could not remind of ongoing location shares", () => {
                const shares = Array.from(active().condition("ownerUserId", ownerUserId).orderBy("fromDate").forUpdate(true).list())
                // looked at again under the rows' locks: another run took them meanwhile
                if (!shares.some(share => millis(share.remindedDate ?? share.fromDate) <= millis(due))) return 0
                const shareList = shares.map(share => ({
                    shareId: share.locationShareId,
                    label: share.label || null,
                    audienceText: audienceWords(share)
                }))
                for (const share of shares) {
                    share.remindedDate = new Date(now)
                    share.update()
                }
                ec.makeNotificationMessage()
                    .topic("LocationOngoingReminder")
                    .userIds([ownerUserId])
                    .directOnly()
                    .message({
                        shareList,
                        shareCount: shareList.length,
                        shareText: shareList.map(share => share.audienceText).join("; ")
                    })
                    .send()
                return 1
            })
            counts.remindedCount += Number(sent) || 0
        } catch (err) {
            counts.failedCount++
            ec.logger.error(`The ongoing location shares of user ${ownerUserId} were not reminded: ${err && err.message ? err.message : err}`)
        }
    }
    return counts
}

/**
 * end#RoomShares (internal): userId is no longer a current member of chatRoomId. Their own active shares' entries for
 * the room are revoked, and a share of theirs left with no audience is ended. Each share in a transaction of its own.
 */
function roomLeft(p) {
    return endEntries(["LsaChatRoom"], "chatRoomId", text(p.chatRoomId), [text(p.userId)], "a member who left its room")
}
/** end#GroupShares (internal): what userId shared with a user group they are in no more, as roomLeft for a room. */
function groupLeft(p) {
    return endEntries(["LsaUserGroup"], "userGroupId", text(p.userGroupId), [text(p.userId)], "a member who left its group")
}
/**
 * end#SharesWithUser (internal): what the people named, and the current members of the group named, share with userId in person
 * (LsaUser, and LsaXmpp in their XMPP app). With neither given it is nobody's shares, never everybody's.
 */
function endWithUser(p) {
    const userId = text(p.userId)
    const owners = new Set(Array.from(p.ownerUserIdList || [], text))
    const userGroupId = text(p.userGroupId)
    if (userGroupId)
        for (const row of find(GROUP_MEMBER)
            .condition("userGroupId", userGroupId)
            .conditionDate("fromDate", "thruDate", null)
            .selectField("userId")
            .list())
            owners.add(row.userId)
    owners.delete(userId)
    return endEntries(["LsaUser", "LsaXmpp"], "userId", userId, Array.from(owners), "a person it was shared with")
}
/**
 * The entries of these types for one audience (key, in field), in the active shares of these owners, are revoked, and a share
 * left with none is ended. Each share on its own.
 */
function endEntries(types, field, key, ownerUserIds, of) {
    let endedCount = 0
    const owners = ownerUserIds.filter(Boolean)
    if (!key || !owners.length) return {endedCount}
    const listed = Array.from(
        find(AUDIENCE)
            .condition("audienceTypeEnumId", "in", types)
            .condition(field, key)
            .condition("revokedDate", null)
            .selectField("locationShareId")
            .list(),
        row => row.locationShareId
    )
    if (!listed.length) return {endedCount}
    const shares = find(SHARE)
        .condition("locationShareId", "in", Array.from(new Set(listed)))
        .condition("ownerUserId", "in", owners)
        .condition("endedDate", null)
        .selectField("locationShareId,ownerUserId")
    for (const {locationShareId: shareId, ownerUserId} of Array.from(shares.list())) {
        try {
            const ended = ec.transaction.runRequireNew(30, "Could not end location share " + shareId, () => {
                const now = nowMillis()
                const share = shareOf(shareId, true, ownerUserId)
                if (!share || share.endedDate != null) return 0
                const rows = activeAudience(shareId).filter(row => types.includes(row.audienceTypeEnumId) && row[field] === key)
                if (!rows.length) return 0
                revokeRows(share, rows, now)
                if (activeAudience(shareId).length) return 0
                if (share.revokedDate == null && millis(share.thruDate) > now) share.revokedDate = new Date(now)
                endShare(share, now)
                return 1
            })
            endedCount += Number(ended) || 0
        } catch (err) {
            ec.logger.error(`Location share ${shareId} was not ended for ${of}: ${err && err.message ? err.message : err}`)
        }
    }
    return {endedCount}
}

/**
 * notify#RoomJoined (internal): userId joined chatRoomId. Each owner of an active share with the room (but the person,
 * and an owner whom the room's readers would not hold the person for, a block either way) gets one notice naming the
 * person and the room. No audience row is written and the audience version stays: the share is not paused.
 */
function roomJoined(p) {
    const chatRoomId = text(p.chatRoomId)
    const userId = text(p.userId)
    let notifiedCount = 0
    if (!chatRoomId || !userId) return {notifiedCount}
    const now = nowMillis()
    const room = find(CHAT_ROOM).condition("chatRoomId", chatRoomId).one()
    const roomName = (room && room.roomName) || chatRoomId
    const userName = (namesOf([userId])[userId] || {}).name || userId
    const rows = Array.from(
        find(AUDIENCE).condition("audienceTypeEnumId", "LsaChatRoom").condition("chatRoomId", chatRoomId).condition("revokedDate", null).list()
    )
    const told = new Set()
    for (const row of rows) {
        const share = shareOf(row.locationShareId)
        if (!isActive(share, now) || share.ownerUserId === userId || told.has(share.ownerUserId)) continue
        if (!roomEntryUserIds(share, row, userId).length) continue
        told.add(share.ownerUserId)
        try {
            ec.makeNotificationMessage()
                .topic("LocationAudienceJoined")
                .userIds([share.ownerUserId])
                .directOnly()
                .message({shareId: share.locationShareId, chatRoomId, roomName, userId, userName})
                .send()
            notifiedCount++
        } catch (err) {
            ec.logger.error(`The owner of location share ${share.locationShareId} was not told of a join: ${err && err.message ? err.message : err}`)
        }
    }
    return {notifiedCount}
}

const operations = {
    create,
    update,
    stop,
    revoke,
    report,
    reportBatch,
    xmppReport,
    xmppLast,
    meshReport,
    findMine,
    findShared,
    get,
    deleteTrail,
    clean,
    indicator,
    appShare,
    deviceShares,
    status,
    liveCounts,
    chatAudience: revokeChatAudience,
    linkCheck,
    linkRead,
    shareRecord,
    recordShares,
    remind,
    roomLeft,
    groupLeft,
    roomJoined,
    endWithUser,
    shareGroups
}

function execute(op, parameters) {
    if (!operations[op]) throw new Error("Unknown location share operation " + op)
    return operations[op](parameters || {}) || {}
}

;({execute})
