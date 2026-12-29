// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Remote XMPP users in chat (federation, C3b; plans/archive/JMP-Chat.md §4.2, J2c): the services of org.moqui.chat.XmppServices
// that the host's federation router and the users' XMPP sessions call.
//
// One ChatBridge, XMPP_FEDERATION (CbtXmpp, adapter xmpp, the host's), is federation. A conversation of a local user
// and a JID on another server is a room of type CrtExternal named for the JID, mapped to that bridge by a ChatRoomBridge
// whose externalRoomId is "<the user's bare JID>/<the remote bare JID>", as an SMS pair room is "ours/theirs": what the
// remote sends comes in through ingest#Event (as a ChatExternalUser of the bridge, a member from its first message), and
// what the user writes there, from the web or an XMPP app, goes out through the bridge's delivery to the adapter.
//
// Who may write to a user: the user's CHAT_XMPP_REMOTE preference, contacts (the default: a JID the user added or
// accepted, or one they already have a conversation with; a request the user has not answered is no contact), anyone, or nobody; never a JID or domain the user blocked (XEP-0191), nor a
// domain an administrator blocked (XmppRemoteDomain, its subdomains with it). A guarded account (docs/ai/Guarded-Accounts.md) has the
// conversations it has: whatever it chose, it starts none with a person of another server, they start none with it, and neither
// asks the other for a contact. The roster's outside JIDs are XmppRosterItem rows with their
// RFC 6121 subscription; presence comes in only from a contact the user subscribed to, and goes out to those subscribed
// to the user.
//
// A room an owner opened to other servers (ChatRoom.federationEnabled; never an encrypted room or one with a timer) is
// joined from another server by presence to its JID with a nickname (XEP-0045): the occupant is an XmppRemoteOccupant
// row and an outside member of the room from then on, whether or not they write, the room is mapped to the federation
// bridge by its own JID, an occupant's message is stored as theirs and reflected to every occupant, and what the room's
// people write goes to each occupant through the bridge's adapter. One a moderator takes out is an occupant no more on any
// of their apps, is told so, and joins again only once a moderator invites them.

const BRIDGE = 'moqui.chat.ChatBridge'
const MAPPING = 'moqui.chat.ChatRoomBridge'
const ROOM = 'moqui.chat.ChatRoom'
const MEMBER = 'moqui.chat.ChatRoomMember'
const ROSTER = 'moqui.xmpp.XmppRosterItem'
const DOMAIN = 'moqui.xmpp.XmppRemoteDomain'
const OCCUPANT = 'moqui.xmpp.XmppRemoteOccupant'
/** The longest nickname in a federated room. */
const MAX_NICK = 64
const BLOCKED = 'moqui.xmpp.XmppBlockedJid'
const PREFERENCE = 'moqui.security.UserPreference'
const EXTERNAL_USER = 'moqui.chat.ChatExternalUser'
const JIDS = 'component://framework/service/org/moqui/chat/XmppJids.js'
/** The bridge of federation. */
const FEDERATION = 'XMPP_FEDERATION'
/** Who may write to a user from another server: contacts, anyone or nobody. */
const POLICY_KEY = 'CHAT_XMPP_REMOTE'
const POLICIES = ['contacts', 'anyone', 'nobody']
/** The longest text taken from a remote message, in characters. */
const MAX_TEXT = 20000
/** The most contacts of other servers a user keeps. */
const MAX_CONTACTS = 1000
/** The most requests of other servers' people kept for a user until they answer. */
const MAX_REQUESTS = 200
/** The most of those from one server, so no server's people keep the others' from asking. */
const MAX_DOMAIN_REQUESTS = 50
/** The most people of other servers in a room, and of one server: a big public room's, half of it for one server. */
const MAX_ROOM_PEOPLE = 1000
const MAX_DOMAIN_PEOPLE = 500
/** The most of one person's apps in a room: past it the one that joined longest ago goes, which a lost connection may have left. */
const MAX_APPS = 10
/** The most apps in a room, of everyone and of one server's people: each gets a copy of every message. */
const MAX_OCCUPANTS = 2000
const MAX_DOMAIN_OCCUPANTS = 1000
/** How long a correction or retraction waits for the message it names; longer while that message waits for its files. */
const CHANGE_WAIT_MINUTES = 10
/** The most of them that wait: of one person, of one server's people (its subdomains' with them) and of everyone. */
const MAX_CHANGES = 5
const MAX_DOMAIN_CHANGES = 20
const MAX_ALL_CHANGES = 100
/** The people of other networks as actors and members (ChatExternal.js). */
const people = (op, p) => ec.resource.script('component://framework/service/org/moqui/chat/ChatExternal.js').execute(op, p)

const {blank, find, one, rows} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')

function refuse(reasonCode, text) {
  ec.message.addError(ec.l10n.localize(text))
  return { reasonCode }
}

/** The bare JID of `jid`, in lower case. */
function bare(jid) {
  return String(jid || '').split('/')[0].trim().toLowerCase()
}

function domainOf(jid) {
  const value = bare(jid)
  return value.includes('@') ? value.slice(value.indexOf('@') + 1) : value
}

/** This server's domains: the users', the rooms' and the uploads'. */
function localDomains() {
  const domain = String(ec.factory.getConfValue('xmpp-server@domain') || '').trim().toLowerCase()
  if (!domain) return []
  const named = (selector, fallback) => String(ec.factory.getConfValue(selector) || '').trim().toLowerCase() || fallback
  return [domain, named('xmpp-server@rooms-domain', 'rooms.' + domain), named('xmpp-server@upload-domain', 'upload.' + domain)]
}

/** Whether an administrator blocked `domain`, or one it is a subdomain of. */
function domainBlocked(domain) {
  const labels = String(domain || '').split('.')
  const domains = labels.map((label, index) => labels.slice(index).join('.')).filter((name) => name)
  return domains.length > 0 && find(DOMAIN).condition('remoteDomain', 'in', domains).condition('blockedDate', 'not-equals', null).count() > 0
}

/** domainBlocked that asks each domain once. */
function blockedOnce() {
  const known = {}
  return (domain) => (known[domain] ??= domainBlocked(domain))
}

/** Whether `userId` blocked `jid` or its domain (XEP-0191). */
function jidBlocked(userId, jid) {
  return !!(one(BLOCKED, { userId, jid: bare(jid) }) || one(BLOCKED, { userId, jid: domainOf(jid) }))
}

function policyOf(userId) {
  const row = one(PREFERENCE, { userId, preferenceKey: POLICY_KEY })
  const value = row ? String(row.preferenceValue || '').trim().toLowerCase() : ''
  return POLICIES.includes(value) ? value : 'contacts'
}

/** Whether `userId` is a guarded account, whose people of other servers are those it has a conversation with already. */
const isGuarded = (userId) => ec.resource.script('component://framework/service/org/moqui/agent/AccountPolicy.js').guardedAmong([userId]).size > 0

/** The refusal of a guarded account that would add somebody of another server, or null for whoever may: an item it has already is no addition. */
function refusedContact(userId, jid) {
  return !isContact(rosterItem(userId, jid)) && isGuarded(userId)
    ? refuse('notAllowed', 'This account adds no contact on another server') : null
}

/** The federation bridge, made the first time. */
function federationBridge() {
  const bridge = one(BRIDGE, { chatBridgeId: FEDERATION })
  if (bridge) return bridge
  // made in a transaction of its own (create#FederationBridge): the node's start and the first conversations of several
  // users may make it at once, and a second insert fails only at its own commit, never the caller's (whose stanza would
  // be lost); asked again, it finds the row the first one made. The caller's transaction is not asked: it may not see a
  // row committed after it read there was none (a transaction cache keeps what it first read), and what it writes refers
  // to the bridge by its id, which the committed row answers
  let failure = null
  for (let attempt = 0; attempt < 2; attempt++) {
    failure = makeFederationBridge()
    if (failure == null) return { chatBridgeId: FEDERATION }
  }
  throw new Error('The federation bridge was not made: ' + failure)
}

/** create#FederationBridge in a transaction of its own, as a probe: what failed, or null when the bridge is there. */
function makeFederationBridge() {
  ec.message.pushErrors()
  try {
    ec.service.sync().name('org.moqui.chat.XmppServices.create#FederationBridge').requireNewTransaction(true).disableAuthz().call()
    return ec.message.hasError() ? ec.message.errorsString : null
  } catch (err) {
    return String(err)
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

/** create#FederationBridge: the federation bridge's row when there is none, in the caller's new transaction. */
function createFederationBridge() {
  if (one(BRIDGE, { chatBridgeId: FEDERATION })) return {}
  const bridge = ec.entity.makeValue(BRIDGE)
  bridge.setFields({ chatBridgeId: FEDERATION, typeEnumId: 'CbtXmpp', adapterName: 'xmpp', name: 'XMPP federation',
    statusId: 'CbsNotConnected', createdDate: ec.user.nowTimestamp }, true, null, null)
  bridge.create()
  return {}
}

/** The conversation's key on the bridge: the local user's bare JID and the remote's. */
function pairKey(localJid, remoteJid) {
  return bare(localJid) + '/' + bare(remoteJid)
}

function mappingOf(externalRoomId) {
  // One active mapping per pair. A limited find bypasses the transaction's list cache, so the
  // second lookup after waiting for the account lock sees a competing creator's committed row.
  return find(MAPPING).condition('chatBridgeId', FEDERATION).condition('externalRoomId', externalRoomId)
    .condition('thruDate', null).limit(1).one()
}

/**
 * The conversation of `userId` (default the current user), whose bare JID is `localJid`, with `remoteJid` on another
 * server: made, with its mapping, when there is none, the user a member again when they had left it.
 */
function ensureRemoteRoom(p) {
  const userId = p.userId || ec.user.userId
  const remote = bare(p.remoteJid)
  const local = bare(p.localJid)
  if (!userId || !local.includes('@')) return refuse('badJid', 'A conversation is between two JIDs')
  if (!remote || remote.length > 250 || /\s/.test(remote)) return refuse('badJid', 'Not a JID')
  const locals = localDomains()
  if (!locals.length) return refuse('noDomain', 'XMPP has no domain')
  if (locals.includes(domainOf(remote))) return refuse('notRemote', 'A JID of this server is not a remote one')
  if (locals[0] !== domainOf(local)) return refuse('badJid', 'Not a JID of this server')
  if (domainBlocked(domainOf(remote))) return refuse('domainBlocked', 'That server is blocked here')
  const externalRoomId = pairKey(local, remote)
  // the usual case, each message after the first: the conversation and the user in it, read with no lock
  let mapping = mappingOf(externalRoomId)
  let room = mapping ? one(ROOM, { chatRoomId: mapping.chatRoomId }) : null
  if (room) {
    const current = one(MEMBER, { chatRoomId: room.chatRoomId, userId })
    if (current && !current.leftDate) {
      return { chatRoomId: room.chatRoomId, chatBridgeId: FEDERATION, chatRoomBridgeId: mapping.chatRoomBridgeId, externalRoomId, created: false }
    }
  }
  if (!room && isGuarded(userId)) return refuse('notAllowed', 'This account starts no conversation with a person of another server')
  federationBridge()
  // the user's row lock: two first messages of a pair at once make one room. Never the bridge's row, which ingest#Event
  // locks for a new sender before the room's: the locks here go the user's, then the room's (as add#Member), then the
  // user's chat state (record#UserChange), the order ingest#Event takes the last two in
  find('moqui.security.UserAccount').condition('userId', userId).selectField('userId').forUpdate(true).one()
  const now = ec.user.nowTimestamp
  mapping = mappingOf(externalRoomId)
  room = mapping ? one(ROOM, { chatRoomId: mapping.chatRoomId }) : null
  let created = false
  if (!room) {
    room = ec.entity.makeValue(ROOM)
    room.setSequencedIdPrimary()
    room.setFields({ roomTypeEnumId: 'CrtExternal', roomName: remote, topic: ec.resource.expand('XMPP with ${remote}', '', { remote }),
      visibilityEnumId: 'CrvMembers', createdDate: now, lastEventSeq: 0, lastEventDate: now }, true, null, null)
    room.create()
    if (mapping) {
      mapping.setFields({ thruDate: now }, true, null, null)
      mapping.update()
    }
    mapping = ec.entity.makeValue(MAPPING)
    mapping.setSequencedIdPrimary()
    mapping.setFields({ chatRoomId: room.chatRoomId, chatBridgeId: FEDERATION, externalRoomId, externalRoomName: remote,
      directionEnumId: 'CrbBoth', fromDate: now }, true, null, null)
    mapping.create()
    created = true
  }
  find(ROOM).condition('chatRoomId', room.chatRoomId).selectField('chatRoomId').forUpdate(true).one()
  const member = one(MEMBER, { chatRoomId: room.chatRoomId, userId })
  if (!member) {
    const actorOf = ec.service.sync().name('org.moqui.chat.ChatServices.get#LocalActors').parameter('userIdList', [userId])
      .disableAuthz().call()?.actorMap || {}
    const row = ec.entity.makeValue(MEMBER)
    row.setFields({ chatRoomId: room.chatRoomId, chatActorId: actorOf[userId], userId, roleEnumId: 'CmrMember', joinedDate: now,
      lastReadEventSeq: Number(room.lastEventSeq || 0), notificationLevelEnumId: 'CnlAll', isPinned: 'N', isMuted: 'N' }, true, null, null)
    row.create()
    ec.service.sync().name('org.moqui.chat.ChatServices.record#UserChange').parameter('changeList', [{ userIdList: [userId],
      changeKind: 'membership', chatRoomId: room.chatRoomId, change: { member: true, roleEnumId: 'CmrMember', action: 'joined' },
      pushMessage: { kind: 'room', action: 'joined', chatRoomId: room.chatRoomId } }]).disableAuthz().call()
  } else if (member.leftDate) {
    member.setFields({ leftDate: null, joinedDate: now }, true, null, null)
    member.update()
  }
  return { chatRoomId: room.chatRoomId, chatBridgeId: FEDERATION, chatRoomBridgeId: mapping.chatRoomBridgeId, externalRoomId, created }
}

/** The remote bare JID of a room that is a conversation with one, else null. */
function remoteJidOf(chatRoomId) {
  const mapping = Array.from(find(MAPPING).condition('chatRoomId', chatRoomId).condition('chatBridgeId', FEDERATION)
    .condition('thruDate', null).list())[0]
  if (!mapping) return null
  const key = String(mapping.externalRoomId || '')
  return key.includes('/') ? key.slice(key.indexOf('/') + 1) : null
}

/**
 * Internal: how the people of other servers are named in conversations (chatRoomIdList; other rooms are left out):
 * nameMap chatRoomId to { remoteJid, name }, the name its user gave the contact in their roster, else the address. It is
 * for that conversation only: elsewhere a person has the name on their own row (get#ActorNames).
 */
function conversationNames(p) {
  const ids = Array.from(p.chatRoomIdList || [])
  const nameMap = {}
  if (!ids.length) return { nameMap }
  for (const row of find(MAPPING).condition('chatRoomId', 'in', ids).condition('chatBridgeId', FEDERATION).condition('thruDate', null).list()) {
    const key = String(row.externalRoomId || '')
    if (key.includes('/')) nameMap[row.chatRoomId] = { remoteJid: key.slice(key.indexOf('/') + 1) }
  }
  const roomIds = Object.keys(nameMap)
  if (!roomIds.length) return { nameMap }
  const userOf = {}
  for (const row of find(MEMBER).condition('chatRoomId', 'in', roomIds).condition('userId', 'not-equals', null)
    .selectField('chatRoomId').selectField('userId').list()) userOf[row.chatRoomId] = row.userId
  const userIds = Array.from(new Set(Object.values(userOf)))
  const names = {}
  if (userIds.length) {
    for (const item of find(ROSTER).condition('userId', 'in', userIds)
      .condition('jid', 'in', Array.from(new Set(Object.values(nameMap).map((entry) => entry.remoteJid)))).list()) names[item.userId + ' ' + item.jid] = item.name
  }
  for (const [chatRoomId, entry] of Object.entries(nameMap)) entry.name = names[userOf[chatRoomId] + ' ' + entry.remoteJid] || entry.remoteJid
  return { nameMap }
}

/** A file's name from its link's last path segment, as XMPP apps name a file they send; null when it has none. */
function fileNameOf(url) {
  const path = String(url).replace(/[?#].*$/, '')
  let name = path.slice(path.lastIndexOf('/') + 1)
  try {
    name = decodeURIComponent(name)
  } catch (err) {
    // a name with a broken escape is used as it is
  }
  name = name.replace(/[\u0000-\u001f\\/:*?"<>|]/g, '_').trim().slice(-120)
  return name && name !== '.' && name !== '..' ? name : null
}

/** Whether `userId` (`localJid`) takes a message from `remoteJid` by their CHAT_XMPP_REMOTE choice. */
function messageAllowed(userId, localJid, remoteJid) {
  const policy = policyOf(userId)
  if (policy === 'nobody') return false
  if (!isGuarded(userId) && (policy === 'anyone' || isContact(rosterItem(userId, remoteJid)))) return true
  const mapping = mappingOf(pairKey(localJid, remoteJid))
  if (!mapping) return false
  const member = one(MEMBER, { chatRoomId: mapping.chatRoomId, userId })
  return !!(member && !member.leftDate)
}

function rosterItem(userId, jid) {
  return one(ROSTER, { userId, jid: bare(jid) })
}

/** Whether a roster item is a contact: one the user added or accepted, not a request they have not answered. */
function isContact(item) {
  return !!item && item.requestOnly !== 'Y'
}

/** Whether the user's roster has no room for another contact. */
function rosterFull(userId) {
  return find(ROSTER).condition('userId', userId).count() - requestCount(userId) >= MAX_CONTACTS
}

function requestCount(userId) {
  return find(ROSTER).condition('userId', userId).condition('requestOnly', 'Y').count()
}

/** Whether no other request is kept for the user from `jid`'s server. */
function requestsFull(userId, jid) {
  if (requestCount(userId) >= MAX_REQUESTS) return true
  // a domain never holds a LIKE wildcard other than _, which any character meets: at worst a few more are counted
  return find(ROSTER).condition('userId', userId).condition('requestOnly', 'Y')
    .condition('jid', 'like', '%@' + domainOf(jid)).count() >= MAX_DOMAIN_REQUESTS
}

/** Store `fields` on the roster item of `userId` and `jid`, made when there is none. */
function putRosterItem(userId, jid, fields) {
  let item = rosterItem(userId, jid)
  if (!item) {
    item = ec.entity.makeValue(ROSTER)
    item.setFields(Object.assign({ userId, jid: bare(jid), subscription: 'none', askOut: 'N', askIn: 'N', createdDate: ec.user.nowTimestamp },
      fields), true, null, null)
    item.create()
  } else {
    item.setFields(fields, true, null, null)
    item.update()
  }
  return item
}

/** The subscription with one side added or taken: 'to' (the user sees the contact) or 'from' (the contact sees the user). */
function subscriptionWith(subscription, side, on) {
  const has = { to: subscription === 'to' || subscription === 'both', from: subscription === 'from' || subscription === 'both' }
  has[side] = on
  return has.to && has.from ? 'both' : has.to ? 'to' : has.from ? 'from' : 'none'
}

/** A presence from `fromJid` to `userId`: its subscription kind applied, and whether it goes to the user's sessions. */
function presenceIn(userId, type, fromJid) {
  const item = rosterItem(userId, fromJid)
  const subscription = item ? item.subscription || 'none' : 'none'
  switch (type) {
    case 'subscribe': {
      if (policyOf(userId) === 'nobody') return { outcome: 'refused', reasonCode: 'notTaken' }
      // already allowed to see the user: answered at once
      if (subscription === 'from' || subscription === 'both') return { outcome: 'reply', reply: 'subscribed', userId }
      if (!isContact(item) && isGuarded(userId)) return { outcome: 'refused', reasonCode: 'notTaken' }
      if (item) putRosterItem(userId, fromJid, { askIn: 'Y' })
      else if (requestsFull(userId, fromJid)) return { outcome: 'refused', reasonCode: 'tooManyRequests' }
      else putRosterItem(userId, fromJid, { askIn: 'Y', requestOnly: 'Y' })
      return { outcome: 'route', userId }
    }
    case 'subscribed':
      if (!item || item.askOut !== 'Y') return { outcome: 'refused', reasonCode: 'notAsked' }
      putRosterItem(userId, fromJid, { subscription: subscriptionWith(subscription, 'to', true), askOut: 'N' })
      return { outcome: 'route', userId }
    case 'unsubscribed':
      if (!item) return { outcome: 'refused', reasonCode: 'notContact' }
      putRosterItem(userId, fromJid, { subscription: subscriptionWith(subscription, 'to', false), askOut: 'N' })
      return { outcome: 'route', userId }
    case 'unsubscribe':
      if (!item) return { outcome: 'refused', reasonCode: 'notContact' }
      // a request taken back leaves nothing
      if (!isContact(item)) item.delete()
      else putRosterItem(userId, fromJid, { subscription: subscriptionWith(subscription, 'from', false), askIn: 'N' })
      return { outcome: 'route', userId }
    case 'probe': {
      if (subscription !== 'from' && subscription !== 'both') return { outcome: 'refused', reasonCode: 'notSubscribed' }
      const statuses = ec.service.sync().name('org.moqui.chat.ChatServices.get#UserStatuses').parameter('userIdList', [userId])
        .disableAuthz().call()?.statusMap || {}
      const presence = statuses[userId]?.presence || 'offline'
      return { outcome: 'reply', reply: presence === 'offline' ? 'unavailable' : 'available', show: presence === 'online' ? '' : presence, userId }
    }
    case 'error':
      return { outcome: 'refused', reasonCode: 'error' }
    default:
      // an available or unavailable presence: only from a contact the user subscribed to
      if (subscription !== 'to' && subscription !== 'both') return { outcome: 'refused', reasonCode: 'notSubscribed' }
      return { outcome: 'route', userId }
  }
}

/**
 * A stanza from another server to one of this server's users, from the federation router (its domain authenticated):
 * a message is stored in the conversation (its receipt noted), a presence applied, each only as the user takes it.
 * outcome: accepted (stored), route (to the user's XMPP sessions as it is), reply (a presence to send back: reply,
 * show), or refused with reasonCode.
 */
function receiveRemote(p) {
  const fromJid = bare(p.from)
  const toJid = bare(p.to)
  if (!fromJid || domainOf(fromJid) !== String(p.domain || '').toLowerCase()) return { outcome: 'refused', reasonCode: 'badFrom' }
  // no stream of another server speaks for one of this server's domains
  if (localDomains().includes(domainOf(fromJid))) return { outcome: 'refused', reasonCode: 'badFrom' }
  if (domainBlocked(domainOf(fromJid))) return { outcome: 'refused', reasonCode: 'domainBlocked' }
  if (!blank(p.chatRoomId)) {
    // to a room: a join or leave in a transaction of its own (this service runs outside one), a message stored as ingest#Event stores it
    if (p.stanza === 'presence') {
      const done = ec.service.sync().name('org.moqui.chat.XmppServices.apply#RoomPresence').parameters({ chatRoomId: p.chatRoomId,
        roomJid: p.roomJid, nick: p.nick, from: p.from, type: p.type }).requireNewTransaction(true).disableAuthz().call() || {}
      ec.message.clearErrors()
      return done
    }
    if (p.stanza === 'message' && p.type === 'groupchat') return roomMessage(p)
    return { outcome: 'refused', reasonCode: 'notTaken' }
  }
  const account = ec.service.sync().name('org.moqui.chat.XmppServices.get#Account').parameter('username', String(p.username || ''))
    .disableAuthz().call() || {}
  if (!account.userId || !account.canLogin) return { outcome: 'refused', reasonCode: 'noUser' }
  const userId = account.userId
  if (jidBlocked(userId, fromJid)) return { outcome: 'refused', reasonCode: 'blocked' }
  if (p.stanza === 'presence') return presenceIn(userId, String(p.type || ''), fromJid)
  if (p.stanza !== 'message' || p.type === 'error' || p.type === 'groupchat') return { outcome: 'refused', reasonCode: 'notTaken' }
  if (!blank(p.receivedId)) {
    // a receipt (XEP-0184) of a message the user sent in their conversation with this JID: delivered to its client
    ec.service.sync().name('org.moqui.chat.ChatBridgeServices.note#DeliveryReceipt').parameters({ chatBridgeId: FEDERATION,
      remoteEventId: String(p.receivedId), externalRoomId: pairKey(toJid, fromJid), status: 'delivered' }).disableAuthz().call()
    if (blank(p.body)) return { outcome: 'accepted', userId }
  }
  if (!messageAllowed(userId, toJid, fromJid)) return { outcome: 'refused', reasonCode: 'notContact' }
  // its files (XEP-0066 links), fetched by the federation bridge's adapter once the message is taken in (filesLater: the sender
  // names their server); a body that is
  // only the link (as Conversations sends a file) is no text
  const media = Array.from(p.oobList || []).map((url) => String(url || '').trim()).filter((url) => /^https?:\/\//.test(url) && url.length <= 2048)
    .slice(0, 10)
  const text = media.includes(String(p.body || '').trim()) ? '' : String(p.body || '')
  const change = changeOf(p)
  // a chat state or another message with no body or file goes to the user's sessions as it is
  if (!change && blank(text) && !media.length) return { outcome: 'route', userId }
  // what they change is in the conversation they have already, which it brings nobody back to; else the room in a
  // transaction of its own, as an SMS pair's: this service runs outside one, as ingest#Event does
  const mapping = change ? mappingOf(pairKey(toJid, fromJid)) : null
  if (change && !mapping) return { outcome: 'refused', reasonCode: 'notTaken' }
  const room = mapping ? { chatRoomId: mapping.chatRoomId, externalRoomId: mapping.externalRoomId } : ec.service.sync().name('org.moqui.chat.XmppServices.ensure#RemoteRoom').parameters({ userId, localJid: toJid,
    remoteJid: fromJid }).requireNewTransaction(true).disableAuthz().call() || {}
  if (ec.message.hasError() || !room.chatRoomId) {
    ec.message.clearErrors()
    return { outcome: 'refused', reasonCode: room.reasonCode || 'noRoom' }
  }
  const id = blank(p.id) ? null : String(p.id).slice(0, 200)
  // no displayName: the person's row is every user's, and the name this user gave them is this user's (conversationNames)
  const item = Object.assign({ itemId: 'm', externalRoomId: room.externalRoomId,
    externalEventId: id || (Date.now() + '-' + Math.floor(Math.random() * 1e9)), externalUserId: fromJid, originDate: Date.now() },
  change || messageOf(text, media))
  // as an adapter's webhook does: the stanza came over a stream that authenticated its domain
  const outcome = change ? ingestChange(item) : ingestMarked(transactionIdOf(fromJid, item.externalEventId), item)
  return { outcome: outcome.outcome === 'rejected' ? 'refused' : 'accepted', reasonCode: outcome.reasonCode || null,
    userId, chatRoomId: room.chatRoomId }
}

/** A message's part of an item for ingest#Event: its text and its files. */
const messageOf = (text, media) => ({ type: 'message', text: text.slice(0, MAX_TEXT),
  media: media.map((url) => ({ url, fileName: fileNameOf(url) })), filesLater: true })

/**
 * The same of a message that takes back (XEP-0424, retractId) or corrects (XEP-0308, replaceId) one its sender sent before,
 * whose text for apps that know neither is not a message of its own; null for any other. ingest#Event takes it for the
 * sender's own message alone.
 */
function changeOf(p) {
  if (!blank(p.retractId)) return { type: 'redaction', relatesToExternalEventId: String(p.retractId).slice(0, 200) }
  if (!blank(p.replaceId)) return { type: 'edit', relatesToExternalEventId: String(p.replaceId).slice(0, 200), text: String(p.body || '').slice(0, MAX_TEXT) }
  return null
}

// ---------- federated rooms ----------

/** The room, when it is open to other servers now. */
function federatedRoom(chatRoomId) {
  const room = one(ROOM, { chatRoomId })
  if (!room || room.federationEnabled !== 'Y' || room.archivedDate || Number(room.messageTimerSeconds) > 0) return null
  let encrypted = false
  try {
    encrypted = room.encrypted === 'Y'
  } catch (err) {
    encrypted = false
  }
  return encrypted ? null : room
}

/** The room's occupants on other servers, those of a blocked domain left out. */
function occupantsOf(chatRoomId) {
  const isBlocked = blockedOnce()
  return rows(OCCUPANT, { chatRoomId }).filter((row) => !isBlocked(domainOf(row.occupantJid))).map(occupantOf)
}

const occupantOf = (row) => ({ jid: row.occupantJid, nick: row.nick })

/** The bare JID of an outside member of a room who is on another server, else null. */
function memberJidOf(chatActorId) {
  const actor = one('moqui.chat.ChatActor', { chatActorId })
  const external = actor?.chatExternalUserId ? one(EXTERNAL_USER, { chatExternalUserId: actor.chatExternalUserId }) : null
  return external && external.chatBridgeId === FEDERATION ? external.externalUserId : null
}

/** The room's member row of a bare JID on another server, or null. */
function memberOfJid(chatRoomId, jid) {
  const external = find(EXTERNAL_USER).condition('chatBridgeId', FEDERATION).condition('externalUserId', jid).limit(1).one()
  const actor = external ? find('moqui.chat.ChatActor').condition('chatExternalUserId', external.chatExternalUserId).limit(1).one() : null
  return actor ? one(MEMBER, { chatRoomId, chatActorId: actor.chatActorId }) : null
}

/**
 * Internal (get#Room, for a moderator or owner): the people of other servers a member took out of the room, whom an
 * invitation lets join again ({ chatActorId, remoteJid, name }, by name): none in a room not open to other servers, nor
 * of a blocked domain.
 */
function removedMembers(p) {
  if (!federatedRoom(p.chatRoomId)) return { removedList: [] }
  const removed = rows(MEMBER, { chatRoomId: p.chatRoomId }).filter((row) => !row.userId && row.leftDate && row.removedByUserId)
  const actorIds = removed.map((row) => row.chatActorId)
  const actors = actorIds.length ? Array.from(find('moqui.chat.ChatActor').condition('chatActorId', 'in', actorIds).list()) : []
  const externalIds = actors.map((actor) => actor.chatExternalUserId).filter((id) => id)
  const externals = externalIds.length ? Array.from(find(EXTERNAL_USER).condition('chatExternalUserId', 'in', externalIds)
    .condition('chatBridgeId', FEDERATION).list()) : []
  const isBlocked = blockedOnce()
  return { removedList: externals.filter((row) => !isBlocked(domainOf(row.externalUserId))).map((row) => ({
    chatActorId: actors.find((actor) => actor.chatExternalUserId === row.chatExternalUserId).chatActorId,
    remoteJid: row.externalUserId, name: row.displayName || row.externalUserId })).sort((a, b) => a.name.localeCompare(b.name)) }
}

/**
 * A room's stanzas to people on other servers once this commits: kind removed, closed, invite (from fromJid) or change
 * (send#RoomNotice).
 */
function noticeAfterCommit(kind, chatRoomId, toList, fields) {
  // the node of an XMPP server sends them (or its edge queue); with none here they learn it when they next write
  if (!toList.length || !ec.factory.hasFeature('xmpp')) return
  ec.service.special().name('org.moqui.chat.XmppServices.send#RoomNotice').parameters(Object.assign({ kind, chatRoomId,
    roomsDomain: localDomains()[1], toList }, fields))
    .registerOnCommit()
}

/** Internal (the SECA after remove#Member of an external actor): the occupants of a person of another server taken out go, and are told. */
function removeOccupant(p) {
  const jid = blank(p.chatActorId) ? null : memberJidOf(p.chatActorId)
  const member = jid ? one(MEMBER, { chatRoomId: p.chatRoomId, chatActorId: p.chatActorId }) : null
  if (!member || !member.leftDate) return {}
  const gone = rows(OCCUPANT, { chatRoomId: p.chatRoomId }).filter((row) => bare(row.occupantJid) === jid)
  const toList = gone.map(occupantOf)
  for (const row of gone) row.delete()
  noticeAfterCommit('removed', p.chatRoomId, toList)
  return {}
}

/** Internal (update#Room): the room is closed to other servers: its people there are out, members no more, and are told. They may join if it opens again. */
function closeRoom(p) {
  const gone = rows(OCCUPANT, { chatRoomId: p.chatRoomId })
  const toList = gone.map(occupantOf)
  for (const row of gone) row.delete()
  for (const member of rows(MEMBER, { chatRoomId: p.chatRoomId })) {
    if (member.userId || member.leftDate || !memberJidOf(member.chatActorId)) continue
    member.setFields({ leftDate: ec.user.nowTimestamp, removedByUserId: null }, true, null, null)
    member.update()
  }
  noticeAfterCommit('closed', p.chatRoomId, toList)
  return {}
}

/**
 * Internal (the rule XmppRemoteDomainBlocked, once a domain is blocked): its people, and its subdomains', are out of every
 * room open to other servers. Nothing goes to the domain any more, so they are not told; they may join by the room's
 * rules once the domain is unblocked. A user's own conversation with one of them stays, and takes and sends nothing.
 */
function domainBlockedNow(p) {
  const domain = String(p.remoteDomain || '').trim().toLowerCase()
  if (!domain) return {}
  const isTheirs = (jid) => domainOf(jid) === domain || domainOf(jid).endsWith('.' + domain)
  const matching = (entity, field, tail) => ['%@', '%.'].flatMap((head) => Array.from(find(entity)
    .condition(field, 'like', head + domain + tail).list())).filter((row) => isTheirs(row[field]))
  const wasDisabled = ec.artifactExecution.disableAuthz()
  try {
    for (const row of matching(OCCUPANT, 'occupantJid', '/%')) row.delete()
    const externalIds = matching(EXTERNAL_USER, 'externalUserId', '').filter((row) => row.chatBridgeId === FEDERATION).map((row) => row.chatExternalUserId)
    for (const chatExternalUserId of externalIds) {
      const actor = find('moqui.chat.ChatActor').condition('chatExternalUserId', chatExternalUserId).limit(1).one()
      for (const member of actor ? rows(MEMBER, { chatActorId: actor.chatActorId, leftDate: null }) : []) {
        if (one(ROOM, { chatRoomId: member.chatRoomId })?.federationEnabled !== 'Y') continue
        member.setFields({ leftDate: ec.user.nowTimestamp, removedByUserId: null }, true, null, null)
        member.update()
      }
    }
  } finally {
    if (!wasDisabled) ec.artifactExecution.enableAuthz()
  }
  return {}
}

/**
 * A member's invitation of a JID on another server to a room open to them (XEP-0045 mediated): sent once this commits. A
 * moderator's lets one who was taken out join again; the join itself is theirs, by the room's rules.
 */
function inviteRemoteMember(p) {
  const jid = bare(p.remoteJid)
  if (!jid.includes('@') || jid.length > 250 || localDomains().includes(domainOf(jid))) return refuse('badJid', 'Not a JID of another server')
  const access = ec.service.sync().name('org.moqui.chat.ChatServices.get#RoomAccess').parameter('chatRoomId', p.chatRoomId).call() || {}
  if (ec.message.hasError()) return {}
  if (!access.isMember) return refuse('notFound', 'Chat room not found')
  if (!federatedRoom(p.chatRoomId)) return refuse('notFederated', 'The room is not open to other servers')
  if (domainBlocked(domainOf(jid))) return refuse('domainBlocked', 'That server is blocked here')
  const refusal = refusedContact(ec.user.userId, jid)
  if (refusal) return refusal
  const member = memberOfJid(p.chatRoomId, jid)
  if (member?.leftDate && member.removedByUserId) {
    if (!access.canModerate) return refuse('notAllowed', 'Only a moderator or owner may let someone who was taken out come back')
    member.setFields({ removedByUserId: null }, true, null, null)
    member.update()
  }
  const username = one('moqui.security.UserAccount', { userId: ec.user.userId })?.username
  noticeAfterCommit('invite', p.chatRoomId, [{ jid }], { fromJid: ec.resource.script(JIDS).execute('localJid', { username }).jid })
  return {}
}

/** Whether the room takes no other person of `domain`: the people of other servers who are members now are counted. */
function roomFull(chatRoomId, domain) {
  const actorIds = Array.from(find(MEMBER).condition({ chatRoomId, userId: null, leftDate: null }).selectField('chatActorId').list())
    .map((row) => row.chatActorId)
  if (actorIds.length >= MAX_ROOM_PEOPLE) return true
  if (actorIds.length < MAX_DOMAIN_PEOPLE) return false
  const externalIds = Array.from(find('moqui.chat.ChatActor').condition('chatActorId', 'in', actorIds).selectField('chatExternalUserId').list())
    .map((row) => row.chatExternalUserId).filter((id) => id)
  if (!externalIds.length) return false
  return Array.from(find(EXTERNAL_USER).condition('chatExternalUserId', 'in', externalIds).condition('chatBridgeId', FEDERATION)
    .selectField('externalUserId').list()).filter((row) => domainOf(row.externalUserId) === domain).length >= MAX_DOMAIN_PEOPLE
}

/** Marks that say nothing of their own: control, direction and line marks. */
const NOT_IN_A_NAME = /[\p{Cc}\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/u

/**
 * A name as people tell names apart: one form of its letters' width and case (as usernames, ec.user.canonicalUsername), no
 * spaces, and none of the characters that show nothing. Look-alike letters of two alphabets stay two names, which is why
 * what a member is shown of someone else's server always names the server (outsideName).
 */
function nameForm(name) {
  return ec.user.canonicalUsername(String(name || '').replace(/[\p{Cf}\u115f\u1160\u3164\uffa0]/gu, '')).replace(/\s+/gu, '')
}

/** What this server's people see of an occupant: the nickname and the server it is from. */
function outsideName(nick, jid) {
  const domain = domainOf(jid)
  return nick + ' (' + (domain.length > 150 ? '…' + domain.slice(-149) : domain) + ')'
}

/** Whether `nick` is another occupant's, or looks like a member's username or shown name. */
function nickTaken(chatRoomId, occupantJid, nick) {
  const form = nameForm(nick)
  if (rows(OCCUPANT, { chatRoomId }).some((row) => row.occupantJid !== occupantJid && nameForm(row.nick) === form)) return true
  const memberIds = rows(MEMBER, { chatRoomId }).filter((row) => row.userId && !row.leftDate).map((row) => row.userId)
  for (let i = 0; i < memberIds.length; i += 500) {
    if (Array.from(find('moqui.security.UserAccount').condition('userId', 'in', memberIds.slice(i, i + 500)).selectField('userId,username,userFullName').list())
      .some((account) => nameForm(account.username) === form || nameForm(account.userFullName) === form)) return true
  }
  return false
}

/** The room's mapping on the federation bridge by its own JID, made the first time someone of another server joins. */
function ensureRoomMapping(chatRoomId, roomJid) {
  const externalRoomId = bare(roomJid)
  if (mappingOf(externalRoomId)) return
  const mapping = ec.entity.makeValue(MAPPING)
  mapping.setSequencedIdPrimary()
  mapping.setFields({ chatRoomId, chatBridgeId: FEDERATION, externalRoomId, externalRoomName: externalRoomId, directionEnumId: 'CrbBoth',
    fromDate: ec.user.nowTimestamp }, true, null, null)
  mapping.create()
}

/**
 * The occupant rows that go for one more app of `jid`: past MAX_APPS, or in a room with no place for another app, those of
 * theirs that joined longest ago. Null when the room has no place and none of the apps in it is theirs.
 */
function appsToLetGo(chatRoomId, jid) {
  const all = rows(OCCUPANT, { chatRoomId })
  const theirs = all.filter((row) => bare(row.occupantJid) === jid).sort((a, b) => Number(a.joinedDate) - Number(b.joinedDate))
  const domain = domainOf(jid)
  const full = all.length >= MAX_OCCUPANTS || all.filter((row) => domainOf(row.occupantJid) === domain).length >= MAX_DOMAIN_OCCUPANTS
  if (full && !theirs.length) return null
  return theirs.slice(0, Math.max(theirs.length - MAX_APPS + 1, full ? 1 : 0))
}

/**
 * A presence of a user of another server to a room (XEP-0045), in a transaction: available joins it (or changes the
 * nickname) when the room is open to other servers and has room, nobody took them out and the nickname is free and not
 * like a member's name, unavailable leaves it (they stay an outside member, whom a moderator may take out). outcome:
 * joined (occupants, subject), left, or refused (notFederated, removed, badNick, nickTaken, roomFull).
 */
function roomPresence(p) {
  const occupantJid = String(p.from || '').trim().toLowerCase()
  if (p.type === 'unavailable') {
    find(OCCUPANT).condition('chatRoomId', p.chatRoomId).condition('occupantJid', occupantJid).deleteAll()
    return { outcome: 'left' }
  }
  if (!blank(p.type)) return { outcome: 'refused', reasonCode: 'notTaken' }
  const room = federatedRoom(p.chatRoomId)
  if (!room) return { outcome: 'refused', reasonCode: 'notFederated' }
  const nick = String(p.nick || '').trim()
  if (!nick || Array.from(nick).length > MAX_NICK || NOT_IN_A_NAME.test(nick) || !nameForm(nick)) return { outcome: 'refused', reasonCode: 'badNick' }
  const jid = bare(occupantJid)
  const known = memberOfJid(p.chatRoomId, jid)
  if ((!known || known.leftDate) && roomFull(p.chatRoomId, domainOf(jid))) return { outcome: 'refused', reasonCode: 'roomFull' }
  // the person's actor before the room's lock, as ingest#Event takes the two
  federationBridge()
  const { chatActorId } = people('externalActor', { chatBridgeId: FEDERATION, externalUserId: jid, newName: outsideName(nick, jid) })
  // the room's row lock: two joins with one nickname at once take it once
  find(ROOM).condition('chatRoomId', p.chatRoomId).selectField('chatRoomId').forUpdate(true).one()
  if (nickTaken(p.chatRoomId, occupantJid, nick)) return { outcome: 'refused', reasonCode: 'nickTaken' }
  const existing = one(OCCUPANT, { chatRoomId: p.chatRoomId, occupantJid })
  const goneApps = existing ? [] : appsToLetGo(p.chatRoomId, jid)
  if (!goneApps) return { outcome: 'refused', reasonCode: 'roomFull' }
  ensureRoomMapping(p.chatRoomId, p.roomJid)
  // an outside member from now on, before a first message: the members see them, and the room counts as one with people from outside
  if (people('ensureMember', { chatRoomId: p.chatRoomId, chatActorId, chatBridgeId: FEDERATION, comeBack: true }).removed)
    return { outcome: 'refused', reasonCode: 'removed' }
  people('externalActor', { chatBridgeId: FEDERATION, externalUserId: jid, displayName: outsideName(nick, jid) })
  if (existing) {
    existing.setFields({ nick }, true, null, null)
    existing.update()
  } else {
    for (const row of goneApps) row.delete()
    const row = ec.entity.makeValue(OCCUPANT)
    row.setFields({ chatRoomId: p.chatRoomId, occupantJid, nick, joinedDate: ec.user.nowTimestamp }, true, null, null)
    row.create()
  }
  return { outcome: 'joined', occupantList: occupantsOf(p.chatRoomId), subject: room.topic || '' }
}

/**
 * A message of an occupant to a room: stored as theirs, then reflected to every occupant (outcome reflect), its body and
 * links as they were taken. A correction or retraction is reflected once it changed the message it names here (else
 * outcome accepted: it waits for that message, and is passed on when it is applied (passOnChange), or changed nothing).
 * changeList: those that waited for this message, passed on after it.
 */
function roomMessage(p) {
  const occupantJid = String(p.from || '').trim().toLowerCase()
  const occupant = one(OCCUPANT, { chatRoomId: p.chatRoomId, occupantJid })
  if (!occupant) return { outcome: 'refused', reasonCode: 'notOccupant' }
  if (!federatedRoom(p.chatRoomId)) return { outcome: 'refused', reasonCode: 'notFederated' }
  const media = Array.from(p.oobList || []).map((url) => String(url || '').trim()).filter((url) => /^https?:\/\//.test(url) && url.length <= 2048)
    .slice(0, 10)
  const text = media.includes(String(p.body || '').trim()) ? '' : String(p.body || '')
  const change = changeOf(p)
  if (!change && blank(text) && !media.length) return { outcome: 'refused', reasonCode: 'notTaken' }
  const item = Object.assign({ itemId: 'm', externalRoomId: bare(p.roomJid),
    externalEventId: blank(p.id) ? Date.now() + '-' + Math.floor(Math.random() * 1e9) : String(p.id).slice(0, 200),
    externalUserId: bare(occupantJid), displayName: outsideName(occupant.nick, occupantJid), originDate: Date.now() },
  change || messageOf(text, media))
  if (change) item.passOn = { nick: occupant.nick, id: blank(p.id) ? null : item.externalEventId, body: String(p.body || '').slice(0, MAX_TEXT) }
  const shared = ec.context.sharedMap
  shared[APPLIED] = { chatRoomId: p.chatRoomId, externalEventId: item.externalEventId, externalUserId: item.externalUserId, isChange: !!change,
    changeList: [] }
  let outcome, applied
  try {
    outcome = change ? ingestChange(item) : ingestMarked(transactionIdOf(occupantJid, item.externalEventId), item)
  } finally {
    applied = Array.from((shared[APPLIED] || {}).changeList || [])
    shared[APPLIED] = null
  }
  if (outcome.outcome === 'rejected') return { outcome: 'refused', reasonCode: outcome.reasonCode || 'rejected' }
  // a change sent again was passed on the first time, or is when it is applied; the text of the repeat is nobody's
  if (change && (outcome.duplicate || outcome.outcome !== 'accepted')) return { outcome: 'accepted', chatRoomId: p.chatRoomId }
  return { outcome: 'reflect', nick: occupant.nick, occupantList: occupantsOf(p.chatRoomId), chatRoomId: p.chatRoomId,
    body: String(p.body || '').slice(0, MAX_TEXT), oobList: media, changeList: applied }
}

/**
 * What roomMessage works, {chatRoomId, externalEventId, externalUserId, isChange, changeList}: changeList the changes of
 * that very message that are applied meanwhile, which go out after it.
 */
const APPLIED = '_xmppRoomChanges'

/**
 * Internal (process#InboundItem, in its transaction): a correction or retraction of an occupant's was applied. It goes to
 * its own room's occupants on other servers once this commits. Only what roomMessage works itself is that call's to send:
 * the change it was given, and one that waited for the message it was given. The others applied meanwhile (what waits on
 * the federation bridge is of every room) are not.
 */
function passOnChange(p) {
  const { item } = p
  const change = Object.assign({}, item.passOn, item.type === 'edit' ? { replaceId: item.relatesToExternalEventId }
    : { retractId: item.relatesToExternalEventId })
  const shared = ec.context.sharedMap
  const working = shared[APPLIED]
  if (working && working.chatRoomId === p.chatRoomId) {
    const { chatRoomId, externalEventId, externalUserId, isChange, changeList } = working
    if (isChange && item.externalEventId === externalEventId && item.externalUserId === externalUserId) return {}
    if (!isChange && item.relatesToExternalEventId === externalEventId) {
      // what is read of the shared map is a copy
      shared[APPLIED] = { chatRoomId, externalEventId, externalUserId, isChange, changeList: Array.from(changeList || []).concat([change]) }
      return {}
    }
  }
  noticeAfterCommit('change', p.chatRoomId, occupantsOf(p.chatRoomId), { change })
  return {}
}

/** The id a sender's message is taken in once by, whatever the length of their address and of the id they gave it. */
function transactionIdOf(jid, eventId) {
  return 'xmpp:' + String(ec.resource.digestText(jid + '\n' + eventId, 'sha256')).slice(0, 40)
}

/** The labels country registries register names under. */
const REGISTRY_LABELS = ['ac', 'co', 'com', 'edu', 'go', 'gov', 'ne', 'net', 'or', 'org']

/** The domain one party likely holds `domain` under, as the streams of other servers are counted (moqui-xmpp s2s/limits.rs). */
function parentOf(domain) {
  const labels = domain.split('.')
  const isRegistry = labels.length > 1 && labels[labels.length - 1].length === 2 && REGISTRY_LABELS.includes(labels[labels.length - 2])
  return labels.slice(isRegistry ? -3 : -2).join('.')
}

/**
 * ingest#Event of a correction or retraction. One whose message is not here yet waits for it a few minutes, some of each
 * person's and of each server's people's (their digests are in the transaction id, which counts them); past those it is
 * refused (targetMissing).
 */
function ingestChange(item) {
  const digest = (text, length) => String(ec.resource.digestText(text, 'sha256')).slice(0, length)
  const server = 'xmpp-change:' + digest(parentOf(domainOf(item.externalUserId)), 16) + ':'
  const person = server + digest(item.externalUserId, 16) + ':'
  const waiting = (head) => find('moqui.chat.ChatBridgeInbound').condition({ chatBridgeId: FEDERATION, statusId: 'CbiWaiting' })
    .condition('transactionId', 'like', head + '%').count()
  const isHere = find('moqui.chat.ChatEventExternal').condition({ chatBridgeId: FEDERATION, externalRoomId: item.externalRoomId,
    externalEventId: item.relatesToExternalEventId }).count() > 0
  if (!isHere && (waiting(person) >= MAX_CHANGES || waiting(server) >= MAX_DOMAIN_CHANGES || waiting('xmpp-change:') >= MAX_ALL_CHANGES))
    return { outcome: 'rejected', reasonCode: 'targetMissing' }
  return ingestMarked(person + digest(item.externalUserId + '\n' + item.externalEventId, 40), Object.assign(item, { waitMinutes: CHANGE_WAIT_MINUTES }))
}

/** ingest#Event of one item on the federation bridge, as its adapter's webhook would: the item's outcome, and duplicate for one sent before. */
function ingestMarked(transactionId, item) {
  const shared = ec.context.sharedMap
  const marked = shared._chatBridgeWebhook
  shared._chatBridgeWebhook = FEDERATION
  let ingested
  try {
    ingested = ec.service.sync().name('org.moqui.chat.ChatBridgeServices.ingest#Event').parameters({ chatBridgeId: FEDERATION,
      transactionId, transportVerified: true, itemList: [item] }).disableAuthz().call() || {}
  } finally {
    shared._chatBridgeWebhook = marked === undefined ? null : marked
  }
  const outcome = Array.from(ingested.outcomeList || [])[0] || {}
  return { outcome: outcome.outcome || (ingested.reasonCode ? 'rejected' : null), reasonCode: outcome.reasonCode || ingested.reasonCode || null,
    duplicate: ingested.duplicate === true }
}

/**
 * The URLs an XMPP client or another server fetches the files of a message at: made for each chat file, its token
 * derived from the file and xmpp-server/upload@secret (the same for every reader, so a message has one URL). No
 * access check: get#AttachmentUrls checks the reader's, the federation bridge's adapter sends what was written to a
 * conversation's remote JID.
 */
function attachmentUrls(p) {
  const urlList = []
  const base = String(System.getProperty('xmpp_resolved_upload_url') || '').replace(/\/+$/, '')
  // the secret never reaches the script: System.secretCodeHash keys the digest with it (SEC-SCR-03)
  if (!base || !ec.factory.isConfValueSet('xmpp-server/upload@secret')) return { urlList }
  // a view-once photo has no URL: it opens only in MR Moqui (plans/archive/Comms-Messaging.md §18.3 phase 16)
  if (ec.resource.script('component://framework/service/org/moqui/chat/ChatExpiry.js').execute('fileKind',
    { chatRoomId: p.chatRoomId, eventSeq: p.eventSeq }).viewOnce) return { urlList }
  const files = Array.from(find('moqui.chat.ChatAttachment').condition('chatRoomId', p.chatRoomId).condition('eventSeq', p.eventSeq)
    .orderBy('chatAttachmentId').list())
  for (const file of files) {
    // an address that was ended (admin/GivenLinks.js) keeps its row, so the next one is another
    const ended = find('moqui.xmpp.XmppUpload').condition('chatAttachmentId', file.chatAttachmentId).condition('tokenHash', 'like', 'ended-%').count()
    const token = String(System.secretCodeHash('xmpp-server/upload@secret', ':' + file.chatAttachmentId + (ended ? ':' + ended : '')))
      .replace(/[^A-Za-z0-9]/g, '').slice(0, 40)
    const tokenHash = ec.user.singleUseCodeHash(token)
    if (!find('moqui.xmpp.XmppUpload').condition('tokenHash', tokenHash).count()) {
      const row = ec.entity.makeValue('moqui.xmpp.XmppUpload')
      row.setSequencedIdPrimary()
      row.setFields({ tokenHash, fileName: file.fileName, contentType: file.contentType, fileSize: file.fileSize, location: file.location,
        chatAttachmentId: file.chatAttachmentId, createdDate: ec.user.nowTimestamp, completedDate: ec.user.nowTimestamp }, true, null, null)
      row.create()
    }
    const urlName = String(file.fileName || 'file').replace(/[^A-Za-z0-9._-]/g, '_').slice(-100)
    urlList.push(`${base}/xmpp-upload/${token}/${urlName}`)
  }
  return { urlList }
}

// ---------- the current user's own: their roster and subscriptions ----------

/** The current user's outside JIDs, with their subscriptions. */
function remoteRoster() {
  return { remoteList: rows(ROSTER, { userId: ec.user.userId }).map((item) => ({ jid: item.jid, name: item.name || null,
    subscription: item.subscription || 'none', askOut: item.askOut === 'Y', askIn: item.askIn === 'Y' })) }
}

function storeRosterItem(p) {
  const jid = bare(p.jid)
  if (!jid || jid.length > 250 || localDomains().includes(domainOf(jid))) return refuse('badJid', 'Not a JID of another server')
  const refusal = refusedContact(ec.user.userId, jid)
  if (refusal) return refusal
  const existing = rosterItem(ec.user.userId, jid)
  if (!isContact(existing) && rosterFull(ec.user.userId)) return refuse('rosterFull', 'The roster is full')
  putRosterItem(ec.user.userId, jid, { name: blank(p.name) ? null : String(p.name).trim().slice(0, 200), requestOnly: 'N' })
  return {}
}

function removeRosterItem(p) {
  const item = rosterItem(ec.user.userId, p.jid)
  if (item) item.delete()
  return {}
}

/** A subscription presence the current user sends to `jid` (RFC 6121 §3): its roster item follows. */
function noteSubscription(p) {
  const jid = bare(p.jid)
  if (!jid || localDomains().includes(domainOf(jid))) return refuse('badJid', 'Not a JID of another server')
  const item = rosterItem(ec.user.userId, jid)
  const subscription = item ? item.subscription || 'none' : 'none'
  const refusal = ['subscribe', 'subscribed'].includes(p.type) ? refusedContact(ec.user.userId, jid) : null
  if (refusal) return refusal
  switch (p.type) {
    case 'subscribe':
      if (!isContact(item) && rosterFull(ec.user.userId)) return refuse('rosterFull', 'The roster is full')
      putRosterItem(ec.user.userId, jid, { askOut: 'Y', requestOnly: 'N' })
      break
    case 'subscribed':
      putRosterItem(ec.user.userId, jid, { subscription: subscriptionWith(subscription, 'from', true), askIn: 'N', requestOnly: 'N' })
      break
    case 'unsubscribe':
      if (item) putRosterItem(ec.user.userId, jid, { subscription: subscriptionWith(subscription, 'to', false), askOut: 'N' })
      break
    case 'unsubscribed':
      // a request declined leaves nothing
      if (item && !isContact(item)) item.delete()
      else if (item) putRosterItem(ec.user.userId, jid, { subscription: subscriptionWith(subscription, 'from', false), askIn: 'N' })
      break
    default:
      return refuse('badType', 'Not a subscription')
  }
  return {}
}

const operations = {
  // made when federation starts, so first conversations do not race to make it
  ensureFederationBridge: () => ({ chatBridgeId: federationBridge().chatBridgeId }),
  createFederationBridge,
  ensureRemoteRoom, receiveRemote, attachmentUrls, roomPresence, removeOccupant, closeRoom, passOnChange, domainBlockedNow, inviteRemoteMember, removedMembers,
  remoteOccupants: (p) => ({ occupantList: occupantsOf(p.chatRoomId) }), remoteRoster, storeRosterItem, removeRosterItem, noteSubscription,
  remoteJidOf: (p) => ({ remoteJid: remoteJidOf(p.chatRoomId) }), conversationNames,
}

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown XMPP federation operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
