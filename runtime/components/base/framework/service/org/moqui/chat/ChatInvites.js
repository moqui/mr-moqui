// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Invite links and join requests (plans/archive/Comms-Messaging.md §18.3 phase 17; docs/tools/Comms.md "Invite links"): the services
// of org.moqui.chat.ChatInviteServices.
//
// - A link (ChatInviteLink) is /join/<token>, the token route "join" of basic-comms. A private room's moderators and owners
//   make them, with approval or not; any member of a public room makes them, never with approval (the room is open).
//   Direct, record and phone rooms take none. A link takes people while it is not revoked, expired or used up, its room is
//   not archived, and its maker may still make one (a moderator of the private room, a member of the public room).
// - Joining by a link (joinByInvite) needs an account: there are no chat guests. With approval, or for a person another
//   member took out of the room, it is a join request (ChatJoinRequest); otherwise the person joins, with the membership
//   event {action: 'join', via: 'link'}. A join or a request is a use of the link.
// - A private room its owner lists in Browse (ChatRoom.directoryListed) takes requests from Browse too (requestJoin).
// - The moderators hear of a request by the ChatJoinRequest notification and a push on the room's topic
//   ({kind: 'joinRequests', pendingCount}); a moderator who blocked the person neither (D1). An approval goes through
//   add#Member as the approving moderator, with all of its checks.
//
// Blocks: a link whose maker blocked the person answers as not found (SEC-COM-01). External users (EXTERNAL_USER) make no
// links and join no public room by a link.
//
// Person invites (invitePerson, acceptInvite): a current member invites a person by name, and the person accepts. A room
// of an invite-only type (its ChatRoomType value's optionValue invite-only, a type an app adds) takes members only so:
// ChatInviteOnly.eecas.xml runs checkMemberEntry before every write of a member row, and refuses one that makes a person
// a current member without an accepted invite of that room and person not yet used (a bridge, an administrator's generic
// write, an import, another chat service), but for the room maker's first row and a seed or install load. Such a room
// takes no invite link (linkKindOf) and has at most location@max-audience members, since it may be a location share's
// live audience (LsaChatRoom); a member who leaves, is taken out or blocks the room ends their own shares with it
// (memberLeft, LocationServices end#RoomShares, in a transaction of its own).

const ROOM = 'moqui.chat.ChatRoom'
const MEMBER = 'moqui.chat.ChatRoomMember'
const LINK = 'moqui.chat.ChatInviteLink'
const REQUEST = 'moqui.chat.ChatJoinRequest'
const INVITE = 'moqui.chat.ChatRoomInvite'
const ACCOUNT = 'moqui.security.UserAccount'
const CHAT_BLOCKS = 'component://framework/service/org/moqui/chat/ChatBlocks.js'

/** The links in force a room has at most. */
const MAX_LINKS = 20
/** Pending requests a room has at most, and a person at most. */
const MAX_ROOM_PENDING = 100
const MAX_USER_PENDING = 10
/** Joins and requests by a link or from Browse a person makes in an hour. */
const JOINS_PER_HOUR = 30
/** A pending request expires after this many days; a denied one keeps its person from asking again this many days. */
const REQUEST_DAYS = 30
const DENIED_DAYS = 7
const DAY = 86400000
/** The choices of a link's uses, and the most hours of its expiry (30 days). */
const USE_CHOICES = [1, 5, 10, 25, 100]
const MAX_HOURS = 720
/** A person's invite to a room waits this many days for its answer. */
const INVITE_DAYS = 30

const {blank, find, one, rows, toMillis: ms, nowMillis: nowMs} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const isTrue = (value) => value === true || value === 'true' || value === 'Y'
const message = (err) => (err && err.message ? err.message : String(err))

function refuse(reasonCode, text) {
  ec.message.addError(ec.l10n.localize(text))
  return { reasonCode }
}

// roomLink the room for the person who asks, roomLinks for a notice to others
const { roomLink, roomLinks } = ec.resource.script('component://framework/service/org/moqui/ui/CommsLinks.js')

function access(chatRoomId) {
  return ec.service.sync().name('org.moqui.chat.ChatServices.get#RoomAccess').parameter('chatRoomId', chatRoomId).call() || {}
}

function isExternal(userId) {
  return ec.service.sync().name('org.moqui.chat.ChatServices.get#ExternalUsers').parameter('userIdList', [userId])
    .disableAuthz().call()?.anyExternal !== false
}

function userNames(userIds) {
  const ids = Array.from(new Set(userIds.filter((id) => id)))
  const out = {}
  if (!ids.length) return out
  for (const row of find(ACCOUNT).condition('userId', 'in', ids).selectField('userId').selectField('userFullName').selectField('username').list()) {
    out[row.userId] = row.userFullName || row.username || row.userId
  }
  return out
}

/** The kind of room a link may be made for: private or public; null for a direct, record or phone room. */
function linkKindOf(room) {
  if (!room || room.recordEntityName || room.visibilityEnumId === 'CrvRecord') return null
  if (room.roomTypeEnumId === 'CrtPrivate') return 'private'
  if (room.roomTypeEnumId === 'CrtPublic') return 'public'
  return null
}

/** Whether userId may make a link in room now: a moderator of a private room, a member of a public room; never an external user. */
function mayMake(room, userId) {
  const kind = linkKindOf(room)
  if (!kind || room.archivedDate || !userId) return false
  // a disabled or terminated account's links take no one
  const account = one(ACCOUNT, { userId })
  if (!account || account.disabled === 'Y' || (account.terminateDate && ms(account.terminateDate) <= nowMs())) return false
  const member = one(MEMBER, { chatRoomId: room.chatRoomId, userId })
  if (!member || member.leftDate) return false
  if (kind === 'private' && !['CmrOwner', 'CmrModerator'].includes(member.roleEnumId)) return false
  return !isExternal(userId)
}

/** Whether userId moderates room (an owner or moderator, now). */
function moderates(room, userId) {
  const member = userId ? one(MEMBER, { chatRoomId: room.chatRoomId, userId }) : null
  return !!member && !member.leftDate && ['CmrOwner', 'CmrModerator'].includes(member.roleEnumId)
}

/** Why a link takes no one now (revoked, expired, usedUp, archived, maker), or null when it works. */
function linkProblem(link, room) {
  if (link.revokedDate) return 'revoked'
  if (link.expireDate && ms(link.expireDate) <= nowMs()) return 'expired'
  if (link.maxUses != null && Number(link.useCount || 0) >= Number(link.maxUses)) return 'usedUp'
  if (!room || room.archivedDate) return 'archived'
  if (!mayMake(room, link.createdByUserId)) return 'maker'
  return null
}

/** The link a token names (any state), found by its hash; locked when forUpdate. */
function linkByToken(token, forUpdate) {
  if (!/^[A-Za-z0-9_-]{16,64}$/.test(String(token || ''))) return null
  return find(LINK).condition('tokenHash', ec.user.singleUseCodeHash(String(token))).forUpdate(!!forUpdate).one()
}

const pathOf = (link) => (link.tokenText ? '/join/' + link.tokenText : null)

function linkView(link, names) {
  return {
    chatInviteLinkId: link.chatInviteLinkId, chatRoomId: link.chatRoomId, path: pathOf(link), label: link.label || null,
    createdByUserId: link.createdByUserId || null, createdByName: names[link.createdByUserId] || null, createdDate: ms(link.createdDate),
    expireDate: ms(link.expireDate), maxUses: link.maxUses != null ? Number(link.maxUses) : null, useCount: Number(link.useCount || 0),
    approvalRequired: link.approvalRequired === 'Y', lastUsedDate: ms(link.lastUsedDate),
  }
}

// ---------- links ----------

function createLink(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to make an invite link')
  const room = one(ROOM, { chatRoomId: p.chatRoomId })
  if (!room || !access(p.chatRoomId).canRead) return refuse('notFound', 'Chat room not found')
  const kind = linkKindOf(room)
  if (!kind) return refuse('roomType', 'This room takes no invite links')
  if (room.archivedDate) return refuse('archived', 'The room is archived')
  if (!mayMake(room, me)) {
    return refuse('notAllowed', kind === 'private' ? 'Only a moderator or owner may make an invite link' : 'Join the room to make an invite link')
  }
  const guarded = ec.resource.script('component://framework/service/org/moqui/agent/AccountPolicy.js').refusalOf('allowLinks')
  if (guarded) return refuse(guarded.reasonCode, guarded.text)
  const inForce = rows(LINK, { chatRoomId: room.chatRoomId, revokedDate: null }).filter((link) => !linkProblem(link, room))
  if (inForce.length >= MAX_LINKS) return refuse('tooManyLinks', `A room has at most ${MAX_LINKS} invite links: revoke one first`)
  const hours = Number(p.expiryHours)
  if (p.expiryHours != null && p.expiryHours !== '' && (!Number.isFinite(hours) || hours < 0 || hours > MAX_HOURS)) {
    return refuse('badExpiry', 'An invite link lasts from an hour to 30 days, or has no end')
  }
  const uses = blank(p.maxUses) ? null : Number(p.maxUses)
  if (uses != null && !USE_CHOICES.includes(uses)) return refuse('badUses', 'Choose how many people the link takes')
  const token = ec.user.randomString(32)
  const link = ec.entity.makeValue(LINK)
  link.setSequencedIdPrimary()
  link.setFields({
    chatRoomId: room.chatRoomId, tokenHash: ec.user.singleUseCodeHash(token), tokenText: token,
    label: blank(p.label) ? null : String(p.label).trim().slice(0, 100), createdByUserId: me, createdDate: ec.user.nowTimestamp,
    // the default is a week; 0 is no end
    expireDate: p.expiryHours == null || p.expiryHours === '' ? new Date(nowMs() + 7 * DAY) : hours === 0 ? null : new Date(nowMs() + hours * 3600000),
    maxUses: uses, useCount: 0, approvalRequired: kind === 'private' && isTrue(p.approvalRequired) ? 'Y' : 'N',
  }, true, null, null)
  link.create()
  return { chatInviteLinkId: link.chatInviteLinkId, token, path: '/join/' + token }
}

/** The links in force of a room: all of them for a moderator, a public room's member their own. */
function findLinks(p) {
  const me = ec.user.userId
  const room = me ? one(ROOM, { chatRoomId: p.chatRoomId }) : null
  const roomAccess = room ? access(p.chatRoomId) : {}
  if (!room || !roomAccess.isMember) return refuse('notFound', 'Chat room not found')
  const kind = linkKindOf(room)
  const all = moderates(room, me)
  const list = rows(LINK, { chatRoomId: room.chatRoomId, revokedDate: null })
    .filter((link) => !linkProblem(link, room) && (all || link.createdByUserId === me))
    .sort((a, b) => ms(b.createdDate) - ms(a.createdDate))
  const names = userNames(list.map((link) => link.createdByUserId))
  return {
    linkList: list.map((link) => linkView(link, names)), canMake: !!kind && mayMake(room, me), roomKind: kind,
    canList: kind === 'private' && roomAccess.isOwner === true && !room.archivedDate && listsRooms(room.chatRoomId), listed: room.directoryListed === 'Y',
  }
}

/** A link a user may manage: its maker, or a moderator of its room. */
function manageable(chatInviteLinkId, forUpdate) {
  const me = ec.user.userId
  const link = me && !blank(chatInviteLinkId) ? find(LINK).condition('chatInviteLinkId', chatInviteLinkId).forUpdate(!!forUpdate).one() : null
  if (!link) return null
  const room = one(ROOM, { chatRoomId: link.chatRoomId })
  if (!room || !access(link.chatRoomId).isMember) return null
  return link.createdByUserId === me || moderates(room, me) ? { link, room } : null
}

/** The QR code of a link's URL (its path after baseUrl, the request's own scheme and host). */
function linkQr(p) {
  const found = manageable(p.chatInviteLinkId, false)
  if (!found || found.link.revokedDate || !pathOf(found.link)) return refuse('notFound', 'Invite link not found')
  const base = String(p.baseUrl || '').replace(/\/+$/, '')
  if (!/^https?:\/\/[A-Za-z0-9.\-]+(:[0-9]{1,5})?$/.test(base)) return refuse('badUrl', 'The server address is not known')
  const url = base + pathOf(found.link)
  try {
    return { url, qrSvg: ec.resource.barcodeSvg('QR', url, {}) }
  } catch (err) {
    // the link stands; the dialog shows it without a code
    ec.logger.error(`The QR code of invite link ${found.link.chatInviteLinkId} was not drawn: ${message(err)}`)
    return { url, qrSvg: null }
  }
}

function revokeLink(p) {
  const found = manageable(p.chatInviteLinkId, true)
  if (!found) return refuse('notFound', 'Invite link not found')
  if (found.link.revokedDate) return { revoked: true, repeated: true }
  found.link.setFields({ revokedDate: ec.user.nowTimestamp, revokedByUserId: ec.user.userId }, true, null, null)
  found.link.update()
  return { revoked: true }
}

/** Whether rooms are listed in Browse where the current user is now, the room chatRoomId too: an application that has no public rooms there has none of these. */
const listsRooms = (chatRoomId = null) => ec.service.sync().name('org.moqui.chat.ChatServices.check#PublicRooms').parameter('chatRoomId', chatRoomId)
  .disableAuthz().call()?.available === true

function setListed(p) {
  const me = ec.user.userId
  const room = me ? one(ROOM, { chatRoomId: p.chatRoomId }) : null
  const roomAccess = room ? access(p.chatRoomId) : {}
  if (!room || !roomAccess.isMember) return refuse('notFound', 'Chat room not found')
  if (linkKindOf(room) !== 'private') return refuse('roomType', 'Only a private room is listed in Browse')
  if (!roomAccess.isOwner) return refuse('notAllowed', 'Only an owner may list the room in Browse')
  if (room.archivedDate) return refuse('archived', 'The room is archived')
  if (isTrue(p.listed) && !listsRooms(room.chatRoomId)) return refuse('notAvailable', 'A room here is for its members')
  room.set('directoryListed', isTrue(p.listed) ? 'Y' : 'N')
  room.update()
  return { listed: room.directoryListed === 'Y' }
}

// ---------- joining ----------

/** The person's joins and requests this hour; past JOINS_PER_HOUR, refused (counted on the distributed cache). */
function rateLimited(userId) {
  const cache = ec.cache.getCache('moqui.chat.invite.joins')
  const key = userId + ':' + Math.floor(nowMs() / 3600000)
  const count = Number(cache.get(key) || 0)
  if (count >= JOINS_PER_HOUR) return true
  cache.put(key, count + 1)
  return false
}

/** The room's current moderators and owners (userIds). */
function moderatorsOf(chatRoomId) {
  return Array.from(find(MEMBER).condition('chatRoomId', chatRoomId).condition('leftDate', null)
    .condition('roleEnumId', 'in', ['CmrOwner', 'CmrModerator']).selectField('userId').list()).map((row) => row.userId).filter((id) => id)
}

/** A pending request older than REQUEST_DAYS is expired: written so. */
function expireOld(condition) {
  const cutoff = new Date(nowMs() - REQUEST_DAYS * DAY)
  find(REQUEST).condition(condition).condition('statusId', 'CjrPending').condition('requestedDate', '<', cutoff)
    .updateAll({ statusId: 'CjrExpired', decidedDate: ec.user.nowTimestamp })
}

function pendingCount(chatRoomId) {
  return find(REQUEST).condition({ chatRoomId, statusId: 'CjrPending' }).count()
}

/** The moderators who see userId's requests: those who did not block them (D1; a failed lookup blocks no one). */
function seers(chatRoomId, userId) {
  const moderators = moderatorsOf(chatRoomId)
  const blockers = new Set(ec.resource.script(CHAT_BLOCKS).execute('blockersOf', { senderUserId: userId, userIdList: moderators }).userIdList || [])
  return moderators.filter((id) => !blockers.has(id))
}

/** The room's moderators hear the count of pending requests on the room's topic (the room's banner). */
function pushCount(chatRoomId) {
  // each moderator their own count: the requests of people they blocked are not theirs to see (D1)
  for (const userId of moderatorsOf(chatRoomId)) {
    try {
      ec.service.sync().name('org.moqui.chat.ChatServices.push#Signal').parameters({ topic: 'chatRoom:' + chatRoomId, userIdList: [userId],
        message: { kind: 'joinRequests', chatRoomId, pendingCount: visibleCount(chatRoomId, userId) } }).disableAuthz().call()
    } catch (err) {
      ec.logger.error(`The join requests count of room ${chatRoomId} was not pushed to ${userId}: ${message(err)}`)
    }
  }
}

/** The pending requests of a room that moderator userId sees (not those of people they blocked). */
function visibleCount(chatRoomId, userId) {
  const blocked = ec.resource.script(CHAT_BLOCKS).execute('blockedBy', { userId }).userIdList || []
  let finder = find(REQUEST).condition({ chatRoomId, statusId: 'CjrPending' })
    .condition('requestedDate', '>=', new Date(nowMs() - REQUEST_DAYS * DAY))
  if (blocked.length) finder = finder.condition('userId', 'not-in', blocked)
  return finder.count()
}

/**
 * Whether the link's maker could not have added userId to room: they blocked them (D1), or get#RefusedUsers asked as the
 * maker refuses them (an app's chat-target provider, the maker's reach; for a private room, userId's block of the maker),
 * the check add#Member makes. Such a person is answered as for a link that does not exist (SEC-COM-01), on the join page
 * too. And an external user (EXTERNAL_USER) joins no public room by a link.
 */
function refusedBy(link, room, userId) {
  const kind = linkKindOf(room)
  if (kind === 'public' && isExternal(userId)) return true
  if ((ec.resource.script(CHAT_BLOCKS).execute('blockersOf', { senderUserId: userId, userIdList: [link.createdByUserId] }).userIdList || []).length) return true
  const refused = ec.service.sync().name('org.moqui.chat.ChatInviteServices.get#RefusedUsersAs').parameters({ userId: link.createdByUserId,
    userIdList: [userId], blocks: kind === 'private' }).disableAuthz().call()?.refusedUserIdList || [userId]
  return Array.from(refused).includes(userId)
}

/** The ChatJoinRequest notification to each moderator who sees the request, each on its own. */
function notifyModerators(room, request) {
  const name = userNames([request.userId])[request.userId] || request.userId
  for (const userId of seers(room.chatRoomId, request.userId)) {
    try {
      ec.makeNotificationMessage().topic('ChatJoinRequest').userIds([userId]).reason('approval')
        .message({ roomName: room.roomName || room.chatRoomId, chatRoomId: room.chatRoomId, chatJoinRequestId: request.chatJoinRequestId,
          requesterName: name, note: request.comments || null })
        .record('moqui.chat.ChatRoom', room.chatRoomId).actorUserId(request.userId).link(roomLinks(room.chatRoomId)).send()
    } catch (err) {
      ec.logger.error(`Moderator ${userId} was not told of join request ${request.chatJoinRequestId}: ${message(err)}`)
    }
  }
  pushCount(room.chatRoomId)
}

/**
 * A request of userId to join room (from link, or from Browse with none): the one pending answers again (repeated), else
 * a new one, refused deniedRecently, tooManyRequests or queueFull. Out: {outcome: 'requested', chatJoinRequestId, repeated}.
 */
function makeRequest(room, userId, link, note) {
  expireOld({ chatRoomId: room.chatRoomId, userId })
  const open = rows(REQUEST, { chatRoomId: room.chatRoomId, userId, statusId: 'CjrPending' })[0]
  if (open) return { outcome: 'requested', chatJoinRequestId: open.chatJoinRequestId, repeated: true }
  const denied = find(REQUEST).condition({ chatRoomId: room.chatRoomId, userId, statusId: 'CjrDenied' })
    .condition('decidedDate', '>=', new Date(nowMs() - DENIED_DAYS * DAY)).count()
  if (denied) return refuse('deniedRecently', 'You asked to join this room lately; try again later')
  expireOld({ userId })
  if (find(REQUEST).condition({ userId, statusId: 'CjrPending' }).count() >= MAX_USER_PENDING) {
    return refuse('tooManyRequests', `You have ${MAX_USER_PENDING} requests waiting: cancel one first`)
  }
  expireOld({ chatRoomId: room.chatRoomId })
  if (pendingCount(room.chatRoomId) >= MAX_ROOM_PENDING) return refuse('queueFull', 'This room has too many requests waiting; try again later')
  const request = ec.entity.makeValue(REQUEST)
  request.setSequencedIdPrimary()
  request.setFields({ chatRoomId: room.chatRoomId, userId, chatInviteLinkId: link ? link.chatInviteLinkId : null, statusId: 'CjrPending',
    comments: blank(note) ? null : String(note).replace(/[\u0000-\u001f\u007f]/g, ' ').trim().slice(0, 200), requestedDate: ec.user.nowTimestamp }, true, null, null)
  request.create()
  notifyModerators(room, request)
  return { outcome: 'requested', chatJoinRequestId: request.chatJoinRequestId, repeated: false }
}

/**
 * userId joins room by link: a member row as add#Member makes one (back in when they left), and the membership event
 * {action: 'join', via: 'link'}. add#Member is not called: it lets a person join only a room they can read, and an internal
 * parameter on a remote service would be a way round its checks.
 */
function admit(room, userId, link, invite) {
  find(ROOM).condition('chatRoomId', room.chatRoomId).selectField('chatRoomId').forUpdate(true).one()
  const now = ec.user.nowTimestamp
  const fresh = one(ROOM, { chatRoomId: room.chatRoomId })
  const lastSeq = Number(fresh.lastEventSeq || 0)
  let row = find(MEMBER).condition({ chatRoomId: room.chatRoomId, userId }).forUpdate(true).one()
  if (row && !row.leftDate) return
  if (row) {
    row.setFields({ leftDate: null, joinedDate: now, roleEnumId: 'CmrMember', agentRef: null, removedByUserId: null, addedByUserId: null,
      lastReadEventSeq: Math.max(Number(row.lastReadEventSeq || 0), lastSeq) }, true, null, null)
    row.update()
  } else {
    const level = (ec.service.sync().name('org.moqui.chat.ChatServices.get#DefaultNotifyLevels').parameter('userIdList', [userId])
      .disableAuthz().call()?.levelMap || {})[userId] || (room.roomTypeEnumId === 'CrtPublic' ? 'CnlMentions' : 'CnlAll')
    const actor = (ec.service.sync().name('org.moqui.chat.ChatServices.get#LocalActors').parameter('userIdList', [userId])
      .disableAuthz().call()?.actorMap || {})[userId]
    row = ec.entity.makeValue(MEMBER)
    row.setFields({ chatRoomId: room.chatRoomId, chatActorId: actor, userId, roleEnumId: 'CmrMember', joinedDate: now, lastReadEventSeq: lastSeq,
      notificationLevelEnumId: level, isPinned: 'N', isMuted: 'N' }, true, null, null)
    row.create()
  }
  const appended = ec.service.sync().name('org.moqui.chat.ChatServices.append#Event').parameters({ chatRoomId: room.chatRoomId,
    eventTypeEnumId: 'CetMembership', senderUserId: userId, content: invite
      ? { action: 'join', userId, roleEnumId: 'CmrMember', byUserId: invite.invitedByUserId || null, via: 'invite', chatRoomInviteId: invite.chatRoomInviteId }
      : { action: 'join', userId, roleEnumId: 'CmrMember', byUserId: null, via: 'link', chatInviteLinkId: link.chatInviteLinkId },
    noUserChanges: true }).disableAuthz().call()
  if (ec.message.hasError()) return
  find(MEMBER).condition({ chatRoomId: room.chatRoomId, userId }).updateAll({ lastReadEventSeq: appended.eventSeq })
  ec.service.sync().name('org.moqui.chat.ChatServices.record#UserChange').parameter('changeList', [
    { userIdList: appended.memberUserIdList, changeKind: 'room', chatRoomId: room.chatRoomId, eventSeq: appended.eventSeq, change: { reason: 'members' } },
    { userIdList: [userId], changeKind: 'membership', chatRoomId: room.chatRoomId, eventSeq: appended.eventSeq,
      change: { member: true, roleEnumId: 'CmrMember', action: 'joined', byUserId: invite ? invite.invitedByUserId || null : null },
      pushMessage: { kind: 'room', action: 'joined', chatRoomId: room.chatRoomId } },
  ]).disableAuthz().call()
}

/** The token check of /join/<token>: what the join page may show of a link that works; nothing is read for a bad one. */
function checkToken(p) {
  const link = linkByToken(p.token, false)
  const room = link ? one(ROOM, { chatRoomId: link.chatRoomId }) : null
  if (!link || linkProblem(link, room)) return { valid: false, routeContext: null }
  const me = ec.user.userId
  // a person the maker could not add, or blocked, sees the page a bad link gets: nothing tells them why
  if (me && refusedBy(link, room, me)) return { valid: false, routeContext: null }
  const memberCount = find(MEMBER).condition('chatRoomId', room.chatRoomId).condition('leftDate', null).condition('userId', 'not-equals', null).count()
  const context = { roomName: room.roomName || ec.l10n.localize('A room'), memberCount, roomKind: linkKindOf(room),
    approval: link.approvalRequired === 'Y', encrypted: room.encrypted === 'Y', verifiedOnly: room.verifiedDevicesOnly === 'Y', signedIn: !!me }
  if (me) {
    const member = one(MEMBER, { chatRoomId: room.chatRoomId, userId: me })
    context.member = !!member && !member.leftDate
    context.pending = !context.member && find(REQUEST).condition({ chatRoomId: room.chatRoomId, userId: me, statusId: 'CjrPending' })
      .condition('requestedDate', '>=', new Date(nowMs() - REQUEST_DAYS * DAY)).count() > 0
    context.makerName = userNames([link.createdByUserId])[link.createdByUserId] || null
    if (context.member) context.roomUrl = roomLink(room.chatRoomId)
  }
  return { valid: true, routeContext: context }
}

/**
 * The signed-in person joins by a link's token, or asks to (approval, or one another member took out). Out: outcome
 * (joined, requested, member), chatRoomId, roomUrl when in. Refused: notSignedIn, notFound, rateLimited, and makeRequest's.
 */
function joinByInvite(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to join')
  // the link's row lock: its last use is taken once
  const link = linkByToken(p.token, true)
  const room = link ? one(ROOM, { chatRoomId: link.chatRoomId }) : null
  const notFound = () => refuse('notFound', 'This link has expired or was not found.')
  if (!link || linkProblem(link, room)) return notFound()
  const kind = linkKindOf(room)
  // a person the maker could not add (their block, the apps' chat-target providers), and an external user on a public
  // room's link: answered as not found (SEC-COM-01)
  if (refusedBy(link, room, me)) return notFound()
  const member = one(MEMBER, { chatRoomId: room.chatRoomId, userId: me })
  if (member && !member.leftDate) return { outcome: 'member', chatRoomId: room.chatRoomId, roomUrl: roomLink(room.chatRoomId) }
  if (rateLimited(me)) return refuse('rateLimited', 'Too many joins in an hour; try again later')
  const removed = kind === 'private' && !!member && !blank(member.removedByUserId) && member.removedByUserId !== me
  const now = ec.user.nowTimestamp
  if ((kind === 'private' && link.approvalRequired === 'Y') || removed) {
    const out = makeRequest(room, me, link, p.note)
    if (ec.message.hasError()) return out
    if (!out.repeated) {
      link.setFields({ useCount: Number(link.useCount || 0) + 1, lastUsedDate: now }, true, null, null)
      link.update()
    }
    return { outcome: 'requested', chatRoomId: null, chatJoinRequestId: out.chatJoinRequestId }
  }
  admit(room, me, link)
  if (ec.message.hasError()) return {}
  link.setFields({ useCount: Number(link.useCount || 0) + 1, lastUsedDate: now }, true, null, null)
  link.update()
  return { outcome: 'joined', chatRoomId: room.chatRoomId, roomUrl: roomLink(room.chatRoomId) }
}

/** Ask to join a private room its owner listed in Browse. */
function requestJoin(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to ask to join')
  const room = one(ROOM, { chatRoomId: p.chatRoomId })
  if (!room || room.directoryListed !== 'Y' || linkKindOf(room) !== 'private' || room.archivedDate || isExternal(me) || !listsRooms(room.chatRoomId)) return refuse('notFound', 'Chat room not found')
  const member = one(MEMBER, { chatRoomId: room.chatRoomId, userId: me })
  if (member && !member.leftDate) return { outcome: 'member', chatRoomId: room.chatRoomId }
  if (rateLimited(me)) return refuse('rateLimited', 'Too many joins in an hour; try again later')
  // the room's row lock: two requests at once make one
  find(ROOM).condition('chatRoomId', room.chatRoomId).selectField('chatRoomId').forUpdate(true).one()
  return makeRequest(room, me, null, p.note)
}

function cancelRequest(p) {
  const me = ec.user.userId
  const request = me && !blank(p.chatJoinRequestId) ? find(REQUEST).condition('chatJoinRequestId', p.chatJoinRequestId).forUpdate(true).one() : null
  if (!request || request.userId !== me) return refuse('notFound', 'Join request not found')
  if (request.statusId !== 'CjrPending') return { cancelled: false }
  request.setFields({ statusId: 'CjrCancelled', decidedDate: ec.user.nowTimestamp }, true, null, null)
  request.update()
  pushCount(request.chatRoomId)
  return { cancelled: true }
}

/** The pending requests of a room, for its moderators (not the requests of people the moderator blocked). */
function findRequests(p) {
  const me = ec.user.userId
  const room = me ? one(ROOM, { chatRoomId: p.chatRoomId }) : null
  if (!room || !access(p.chatRoomId).isMember || !moderates(room, me)) return refuse('notFound', 'Chat room not found')
  expireOld({ chatRoomId: room.chatRoomId })
  const blocked = new Set(ec.resource.script(CHAT_BLOCKS).execute('blockedBy', { userId: me }).userIdList || [])
  const list = Array.from(find(REQUEST).condition({ chatRoomId: room.chatRoomId, statusId: 'CjrPending' }).orderBy('requestedDate').limit(MAX_ROOM_PENDING).list())
    .filter((request) => !blocked.has(request.userId))
  const names = userNames(list.map((request) => request.userId))
  const linkIds = Array.from(new Set(list.map((request) => request.chatInviteLinkId).filter((id) => id)))
  const labels = {}
  if (linkIds.length) for (const link of find(LINK).condition('chatInviteLinkId', 'in', linkIds).list()) labels[link.chatInviteLinkId] = { label: link.label || null, revoked: !!link.revokedDate }
  const userIds = list.map((request) => request.userId)
  const removed = new Set(userIds.length ? Array.from(find(MEMBER).condition('chatRoomId', room.chatRoomId).condition('userId', 'in', userIds)
    .condition('removedByUserId', 'not-equals', null).selectField('userId').list()).map((row) => row.userId) : [])
  return {
    requestList: list.map((request) => ({
      chatJoinRequestId: request.chatJoinRequestId, userId: request.userId, name: names[request.userId] || request.userId, note: request.comments || null,
      requestedDate: ms(request.requestedDate), fromBrowse: !request.chatInviteLinkId,
      linkLabel: request.chatInviteLinkId ? (labels[request.chatInviteLinkId] || {}).label || null : null,
      linkRevoked: request.chatInviteLinkId ? !!(labels[request.chatInviteLinkId] || {}).revoked : false, wasRemoved: removed.has(request.userId),
    })),
  }
}

/** Approve (add#Member as this moderator) or deny one request; the person is told. */
function decideOne(chatJoinRequestId, decision) {
  const me = ec.user.userId
  const request = me && !blank(chatJoinRequestId) ? find(REQUEST).condition('chatJoinRequestId', chatJoinRequestId).forUpdate(true).one() : null
  const room = request ? one(ROOM, { chatRoomId: request.chatRoomId }) : null
  if (!request || !room || !access(request.chatRoomId).isMember || !moderates(room, me)) return refuse('notFound', 'Join request not found')
  if (request.statusId !== 'CjrPending') return { decided: false, statusId: request.statusId }
  if (!['approve', 'deny'].includes(decision)) return refuse('badDecision', 'Approve or deny the request')
  if (decision === 'approve') {
    ec.service.sync().name('org.moqui.chat.ChatServices.add#Member').parameters({ chatRoomId: request.chatRoomId, userId: request.userId }).call()
    if (ec.message.hasError()) return {}
  }
  request.setFields({ statusId: decision === 'approve' ? 'CjrApproved' : 'CjrDenied', decidedDate: ec.user.nowTimestamp, decidedByUserId: me }, true, null, null)
  request.update()
  try {
    const roomName = room.roomName || room.chatRoomId
    const nm = ec.makeNotificationMessage().topic('ChatJoinDecision').userIds([request.userId]).reason('system')
      .message({ roomName, chatRoomId: room.chatRoomId, approved: decision === 'approve' }).record('moqui.chat.ChatRoom', room.chatRoomId)
      // a title is a template, filled from the message when it is sent
      .title(ec.l10n.localize(decision === 'approve' ? 'You are in ${roomName}' : 'Your request to join ${roomName} was declined'))
    if (decision === 'approve') nm.link(roomLinks(room.chatRoomId))
    nm.send()
  } catch (err) {
    ec.logger.error(`The person of join request ${request.chatJoinRequestId} was not told: ${message(err)}`)
  }
  pushCount(request.chatRoomId)
  return { decided: true, statusId: request.statusId }
}

/** One request, or each of a list on its own (in a transaction of its own): failedList names the ones that failed. */
function decide(p) {
  const list = Array.from(p.chatJoinRequestIdList || []).map((id) => String(id || '').trim()).filter((id) => id)
  if (!list.length) return decideOne(p.chatJoinRequestId, String(p.decision || ''))
  const failedList = []
  let decidedCount = 0
  for (const id of list.slice(0, MAX_ROOM_PENDING)) {
    ec.message.pushErrors()
    try {
      const out = ec.service.sync().name('org.moqui.chat.ChatInviteServices.decide#JoinRequest').parameters({ chatJoinRequestId: id, decision: p.decision })
        .requireNewTransaction(true).call() || {}
      if (ec.message.hasError()) failedList.push({ chatJoinRequestId: id, message: ec.message.errorsString })
      else if (out.decided) decidedCount++
    } catch (err) {
      ec.logger.error(`Join request ${id} was not decided: ${message(err)}`)
      failedList.push({ chatJoinRequestId: id, message: message(err) })
    } finally {
      ec.message.clearErrors()
      ec.message.popErrors()
    }
  }
  return { decided: decidedCount > 0, decidedCount, failedList }
}

/** The listed private rooms the user is not in, for Browse (none for an external user). */
function findListed(p) {
  const me = ec.user.userId
  if (!me || isExternal(me) || !listsRooms()) return { roomList: [] }
  let finder = find(ROOM).condition('directoryListed', 'Y').condition('roomTypeEnumId', 'CrtPrivate').condition('archivedDate', null)
  const term = String(p.searchText || '').trim()
  if (term) {
    const cf = ec.entity.conditionFactory
    finder = finder.condition(cf.makeCondition(cf.makeCondition('roomName', 'contains', term).ignoreCase(), 'or',
      cf.makeCondition('topic', 'contains', term).ignoreCase()))
  }
  const rooms = Array.from(finder.orderBy('roomName').limit(200).list())
  if (!rooms.length) return { roomList: [] }
  const roomIds = rooms.map((room) => room.chatRoomId)
  const mine = new Set(Array.from(find(MEMBER).condition('userId', me).condition('leftDate', null).condition('chatRoomId', 'in', roomIds)
    .selectField('chatRoomId').list()).map((row) => row.chatRoomId))
  const shown = rooms.filter((room) => !mine.has(room.chatRoomId)).slice(0, 50)
  const shownIds = shown.map((room) => room.chatRoomId)
  const pending = new Set(shown.length ? Array.from(find(REQUEST).condition('userId', me).condition('statusId', 'CjrPending')
    .condition('chatRoomId', 'in', shownIds).selectField('chatRoomId').list()).map((row) => row.chatRoomId) : [])
  // the members of every room shown, in one query, counted by room
  const counts = {}
  if (shownIds.length) {
    for (const row of find(MEMBER).condition('chatRoomId', 'in', shownIds).condition('leftDate', null).condition('userId', 'not-equals', null)
      .selectField('chatRoomId').list()) counts[row.chatRoomId] = (counts[row.chatRoomId] || 0) + 1
  }
  return {
    roomList: shown.map((room) => ({
      chatRoomId: room.chatRoomId, roomName: room.roomName || null, topic: room.topic || null, pending: pending.has(room.chatRoomId),
      memberCount: counts[room.chatRoomId] || 0,
    })),
  }
}

/** The count of pending requests a moderator sees in a room (the banner), 0 for anyone else. */
function requestCount(p) {
  const me = ec.user.userId
  const room = me ? one(ROOM, { chatRoomId: p.chatRoomId }) : null
  if (!room || !moderates(room, me)) return { pendingCount: 0 }
  return { pendingCount: visibleCount(room.chatRoomId, me) }
}

// ---------- person invites and invite-only rooms ----------

/** Whether a room is of an invite-only type: its ChatRoomType value's optionValue is invite-only. */
function inviteOnlyRoom(room) {
  if (!room || blank(room.roomTypeEnumId)) return false
  const type = one('moqui.basic.Enumeration', { enumId: room.roomTypeEnumId })
  return !!type && type.enumTypeId === 'ChatRoomType' && String(type.optionValue || '').trim() === 'invite-only'
}

/** The most members an invite-only room has: location@max-audience (50), as a location share's live audience may be it. */
function maxMembers() {
  const value = String(ec.factory.getConfValue('location@max-audience') || '').trim()
  const number = Number(value)
  return value !== '' && Number.isInteger(number) && number >= 0 ? number : 50
}

const memberCount = (chatRoomId) => find(MEMBER).condition('chatRoomId', chatRoomId).condition('leftDate', null).condition('userId', 'not-equals', null).count()
const full = (room) => inviteOnlyRoom(room) && memberCount(room.chatRoomId) >= maxMembers()
const inviteExpired = (invite) => invite.invitedDate != null && ms(invite.invitedDate) <= nowMs() - INVITE_DAYS * DAY

/** A current member invites a person; the person is told. */
function invitePerson(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to invite a person')
  const room = one(ROOM, { chatRoomId: p.chatRoomId })
  const mine = room ? one(MEMBER, { chatRoomId: room.chatRoomId, userId: me }) : null
  if (!room || !mine || mine.leftDate || room.roomTypeEnumId === 'CrtDirect') return refuse('notFound', 'Chat room not found')
  if (room.archivedDate) return refuse('archived', 'The room is archived')
  const userId = String(p.userId || '').trim()
  const account = userId && userId !== me ? one(ACCOUNT, { userId }) : null
  // a person the caller may not reach (the chat directory's rule, with blocks) answers as one that does not exist
  const refused = account ? ec.service.sync().name('org.moqui.chat.ChatServices.get#RefusedUsers')
    .parameters({ userIdList: [userId], blocks: true, answerWithAuthzOff: true }).call()?.refusedUserIdList || [userId] : [userId]
  if (ec.message.hasError() || !account || account.disabled === 'Y' || Array.from(refused).map(String).includes(userId)) {
    ec.message.clearErrors()
    return refuse('notFound', 'Person not found')
  }
  const member = one(MEMBER, { chatRoomId: room.chatRoomId, userId })
  if (member && !member.leftDate) return refuse('member', 'That person is in the room')
  if (full(room)) return refuse('roomFull', `A room like this has at most ${maxMembers()} members`)
  // the room's row lock: two invites at once make one
  find(ROOM).condition('chatRoomId', room.chatRoomId).selectField('chatRoomId').forUpdate(true).one()
  const open = rows(INVITE, { chatRoomId: room.chatRoomId, userId, statusId: 'CriPending' })
  for (const invite of open) {
    if (!inviteExpired(invite)) return { chatRoomInviteId: invite.chatRoomInviteId, repeated: true }
    invite.setFields({ statusId: 'CriExpired', decidedDate: ec.user.nowTimestamp }, true, null, null)
    invite.update()
  }
  const invite = ec.entity.makeValue(INVITE)
  invite.setSequencedIdPrimary()
  invite.setFields({ chatRoomId: room.chatRoomId, userId, invitedByUserId: me, invitedDate: ec.user.nowTimestamp, statusId: 'CriPending' },
    true, null, null)
  invite.create()
  try {
    const names = userNames([me])
    ec.makeNotificationMessage().topic('ChatRoomInvite').userIds([userId]).reason('approval')
      .message({ roomName: room.roomName || room.chatRoomId, chatRoomId: room.chatRoomId, chatRoomInviteId: invite.chatRoomInviteId,
        inviterName: names[me] || me })
      .record('moqui.chat.ChatRoom', room.chatRoomId).actorUserId(me).send()
  } catch (err) {
    ec.logger.error(`The person of room invite ${invite.chatRoomInviteId} was not told: ${message(err)}`)
  }
  return { chatRoomInviteId: invite.chatRoomInviteId, repeated: false }
}

/** The caller's pending invite, locked; null when it is not theirs or not pending. */
function myInvite(chatRoomInviteId) {
  const me = ec.user.userId
  const invite = me && !blank(chatRoomInviteId) ? find(INVITE).condition('chatRoomInviteId', chatRoomInviteId).forUpdate(true).one() : null
  return invite && invite.userId === me && invite.statusId === 'CriPending' ? invite : null
}

/** The invited person accepts: they join the room; an invite-only room's sharers are told. */
function acceptInvite(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to join')
  const invite = myInvite(p.chatRoomInviteId)
  if (!invite) return refuse('notFound', 'Invite not found')
  if (inviteExpired(invite)) {
    invite.setFields({ statusId: 'CriExpired', decidedDate: ec.user.nowTimestamp }, true, null, null)
    invite.update()
    return refuse('expired', 'This invite has expired: ask for a new one')
  }
  const room = one(ROOM, { chatRoomId: invite.chatRoomId })
  if (!room) return refuse('notFound', 'Invite not found')
  if (room.archivedDate) return refuse('archived', 'The room is archived')
  // the room's row lock, so two accepts at once do not pass the limit
  find(ROOM).condition('chatRoomId', room.chatRoomId).selectField('chatRoomId').forUpdate(true).one()
  const member = one(MEMBER, { chatRoomId: room.chatRoomId, userId: me })
  if (!(member && !member.leftDate) && full(room)) return refuse('roomFull', `A room like this has at most ${maxMembers()} members`)
  invite.setFields({ statusId: 'CriAccepted', decidedDate: ec.user.nowTimestamp }, true, null, null)
  invite.update()
  admit(room, me, null, invite)
  if (ec.message.hasError()) return {}
  // each sharer of the room's live location audience is told, a failure logged and never failing the join
  if (inviteOnlyRoom(room)) {
    ec.message.pushErrors()
    try {
      ec.service.sync().name('org.moqui.maps.LocationServices.notify#RoomJoined').parameters({ chatRoomId: room.chatRoomId, userId: me })
        .disableAuthz().call()
      if (ec.message.hasError()) ec.logger.error(`The sharers of room ${room.chatRoomId} were not told of a join: ${ec.message.errorsString}`)
    } catch (err) {
      ec.logger.error(`The sharers of room ${room.chatRoomId} were not told of a join: ${message(err)}`)
    } finally {
      ec.message.clearErrors()
      ec.message.popErrors()
    }
  }
  return { chatRoomId: room.chatRoomId, roomUrl: roomLink(room.chatRoomId) }
}

function declineInvite(p) {
  if (!ec.user.userId) return refuse('notSignedIn', 'Sign in first')
  const invite = myInvite(p.chatRoomInviteId)
  if (!invite) return refuse('notFound', 'Invite not found')
  invite.setFields({ statusId: 'CriDeclined', decidedDate: ec.user.nowTimestamp }, true, null, null)
  invite.update()
  return { declined: true }
}

function findMyInvites() {
  const me = ec.user.userId
  if (!me) return { inviteList: [] }
  const list = Array.from(find(INVITE).condition({ userId: me, statusId: 'CriPending' })
    .condition('invitedDate', '>', new Date(nowMs() - INVITE_DAYS * DAY)).orderBy('-invitedDate').limit(100).list())
  const roomNames = {}
  const roomIds = Array.from(new Set(list.map((invite) => invite.chatRoomId)))
  if (roomIds.length) for (const room of find(ROOM).condition('chatRoomId', 'in', roomIds).selectField('chatRoomId').selectField('roomName').list()) roomNames[room.chatRoomId] = room.roomName || room.chatRoomId
  const names = userNames(list.map((invite) => invite.invitedByUserId))
  return {
    inviteList: list.map((invite) => ({
      chatRoomInviteId: invite.chatRoomInviteId, chatRoomId: invite.chatRoomId, roomName: roomNames[invite.chatRoomId] || invite.chatRoomId,
      invitedByUserId: invite.invitedByUserId || null, invitedByName: names[invite.invitedByUserId] || null, invitedDate: ms(invite.invitedDate),
    })),
  }
}

/** A refusal the write's caller gets as such. */
const refusal = (text) => Object.assign(new Error(ec.l10n.localize(text)), { moquiRefusal: true })

/**
 * ChatInviteOnly.eecas.xml, before a member row is written: in a room of an invite-only type, a write that makes a person
 * a current member (a new row, a row whose leftDate is cleared, a row given to another user) takes an accepted invite of
 * that room and person not yet used, and stamps it used; else it is refused, whoever writes it. A write that keeps a
 * current member current, or leaves a row not current (a leave, a removal), passes; so do the room maker's first row of a
 * room with no member yet, and a seed or install load (the data a deploy or a backup brings).
 */
function checkMemberEntry(p) {
  if (p.leftDate != null) return {}
  const original = p.originalValue
  if (p.operation === 'update' && original && original.leftDate == null && String(original.userId || '') === String(p.userId || '')) return {}
  const room = blank(p.chatRoomId) ? null : one(ROOM, { chatRoomId: p.chatRoomId })
  if (!inviteOnlyRoom(room)) return {}
  if (typeof UserSecurityChecks !== 'undefined' && UserSecurityChecks.seedLoadRunning()) return {}
  if (p.operation === 'create' && !blank(p.userId) && p.userId === room.createdByUserId &&
      find(MEMBER).condition('chatRoomId', room.chatRoomId).count() === 0) return {}
  const invite = blank(p.userId) ? null : find(INVITE).condition({ chatRoomId: room.chatRoomId, userId: p.userId, statusId: 'CriAccepted', joinedDate: null })
    .forUpdate(true).one()
  if (!invite) throw refusal('A person joins this room only by accepting an invite of a member')
  invite.setFields({ joinedDate: ec.user.nowTimestamp }, true, null, null)
  invite.update()
  return {}
}

/**
 * ChatInviteOnly.eecas.xml, after a member row is written or deleted: a person who was a current member of an
 * invite-only room and is not now (left, taken out, the room blocked) has their own shares with the room ended
 * (LocationServices end#RoomShares). They stop reading the room's shares at once either way.
 */
function memberLeft(p) {
  const original = p.originalValue
  if (!original || original.leftDate != null || !blank(original.filterEnumId) || blank(original.userId)) return {}
  if (p.operation === 'update' && p.leftDate == null && blank(p.filterEnumId) && String(p.userId || '') === String(original.userId)) return {}
  const room = one(ROOM, { chatRoomId: original.chatRoomId })
  if (!inviteOnlyRoom(room)) return {}
  // in a transaction of its own (the service's), a failure logged and never failing the member's write
  ec.message.pushErrors()
  try {
    ec.service.sync().name('org.moqui.maps.LocationServices.end#RoomShares')
      .parameters({ chatRoomId: original.chatRoomId, userId: original.userId }).disableAuthz().call()
    if (ec.message.hasError()) ec.logger.error(`The shares of ${original.userId} with room ${original.chatRoomId} were not ended: ${ec.message.errorsString}`)
  } catch (err) {
    ec.logger.error(`The shares of ${original.userId} with room ${original.chatRoomId} were not ended: ${message(err)}`)
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
  return {}
}

const operations = {
  createLink, findLinks, linkQr, revokeLink, setListed, checkToken, joinByInvite, requestJoin, cancelRequest, findRequests, decide,
  findListed, requestCount, invitePerson, acceptInvite, declineInvite, findMyInvites, checkMemberEntry, memberLeft,
}

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown invite operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
