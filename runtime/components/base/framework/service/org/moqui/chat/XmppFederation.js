// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Remote XMPP users in chat (federation, C3b; plans/JMP-Chat.md §4.2, J2c): the services of org.moqui.chat.XmppServices
// that the host's federation router and the users' XMPP sessions call.
//
// One ChatBridge, XMPP_FEDERATION (CbtXmpp, adapter xmpp, the host's), is federation. A conversation of a local user
// and a JID on another server is a room of type CrtExternal named for the JID, mapped to that bridge by a ChatRoomBridge
// whose externalRoomId is "<the user's bare JID>/<the remote bare JID>", as an SMS pair room is "ours/theirs": what the
// remote sends comes in through ingest#Event (as a ChatExternalUser of the bridge, a member from its first message), and
// what the user writes there, from the web or an XMPP app, goes out through the bridge's delivery to the adapter.
//
// Who may write to a user: the user's CHAT_XMPP_REMOTE preference, contacts (the default: a JID in their roster, or one
// they already have a conversation with), anyone, or nobody; never a JID or domain the user blocked (XEP-0191), nor a
// domain an administrator blocked (XmppRemoteDomain). The roster's outside JIDs are XmppRosterItem rows with their
// RFC 6121 subscription; presence comes in only from a contact the user subscribed to, and goes out to those subscribed
// to the user.

const BRIDGE = 'moqui.chat.ChatBridge'
const MAPPING = 'moqui.chat.ChatRoomBridge'
const ROOM = 'moqui.chat.ChatRoom'
const MEMBER = 'moqui.chat.ChatRoomMember'
const ROSTER = 'moqui.xmpp.XmppRosterItem'
const DOMAIN = 'moqui.xmpp.XmppRemoteDomain'
const BLOCKED = 'moqui.xmpp.XmppBlockedJid'
const PREFERENCE = 'moqui.security.UserPreference'
/** The bridge of federation. */
const FEDERATION = 'XMPP_FEDERATION'
/** Who may write to a user from another server: contacts, anyone or nobody. */
const POLICY_KEY = 'CHAT_XMPP_REMOTE'
const POLICIES = ['contacts', 'anyone', 'nobody']
/** The longest text taken from a remote message, in characters. */
const MAX_TEXT = 20000

const find = (entity) => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()
const rows = (entity, fields) => Array.from(find(entity).condition(fields).list())
const blank = (value) => value == null || String(value).trim() === ''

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

function domainBlocked(domain) {
  const row = one(DOMAIN, { remoteDomain: domain })
  return !!(row && row.blockedDate)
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

/** The federation bridge, made the first time. */
function federationBridge() {
  let bridge = one(BRIDGE, { chatBridgeId: FEDERATION })
  if (bridge) return bridge
  try {
    bridge = ec.entity.makeValue(BRIDGE)
    bridge.setFields({ chatBridgeId: FEDERATION, typeEnumId: 'CbtXmpp', adapterName: 'xmpp', name: 'XMPP federation',
      statusId: 'CbsNotConnected', createdDate: ec.user.nowTimestamp }, true, null, null)
    bridge.create()
  } catch (err) {
    // another first conversation made it at once
    bridge = one(BRIDGE, { chatBridgeId: FEDERATION })
    if (!bridge) throw err
  }
  return bridge
}

/** The conversation's key on the bridge: the local user's bare JID and the remote's. */
function pairKey(localJid, remoteJid) {
  return bare(localJid) + '/' + bare(remoteJid)
}

function mappingOf(externalRoomId) {
  return Array.from(find(MAPPING).condition('chatBridgeId', FEDERATION).condition('externalRoomId', externalRoomId)
    .condition('thruDate', null).list())[0] || null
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

/** Whether `userId` (`localJid`) takes a message from `remoteJid` by their CHAT_XMPP_REMOTE choice. */
function messageAllowed(userId, localJid, remoteJid) {
  const policy = policyOf(userId)
  if (policy === 'anyone') return true
  if (policy === 'nobody') return false
  if (one(ROSTER, { userId, jid: bare(remoteJid) })) return true
  const mapping = mappingOf(pairKey(localJid, remoteJid))
  if (!mapping) return false
  const member = one(MEMBER, { chatRoomId: mapping.chatRoomId, userId })
  return !!(member && !member.leftDate)
}

function rosterItem(userId, jid) {
  return one(ROSTER, { userId, jid: bare(jid) })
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
      putRosterItem(userId, fromJid, { askIn: 'Y' })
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
      putRosterItem(userId, fromJid, { subscription: subscriptionWith(subscription, 'from', false), askIn: 'N' })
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
  if (domainBlocked(domainOf(fromJid))) return { outcome: 'refused', reasonCode: 'domainBlocked' }
  const account = ec.service.sync().name('org.moqui.chat.XmppServices.get#Account').parameter('username', String(p.username || ''))
    .disableAuthz().call() || {}
  if (!account.userId || !account.canLogin) return { outcome: 'refused', reasonCode: 'noUser' }
  const userId = account.userId
  if (jidBlocked(userId, fromJid)) return { outcome: 'refused', reasonCode: 'blocked' }
  if (p.stanza === 'presence') return presenceIn(userId, String(p.type || ''), fromJid)
  if (p.stanza !== 'message' || p.type === 'error' || p.type === 'groupchat') return { outcome: 'refused', reasonCode: 'notTaken' }
  if (!blank(p.receivedId)) {
    // a receipt (XEP-0184) of a message the user sent: delivered to the remote's client
    ec.service.sync().name('org.moqui.chat.ChatBridgeServices.note#DeliveryReceipt').parameters({ chatBridgeId: FEDERATION,
      remoteEventId: String(p.receivedId), status: 'delivered' }).disableAuthz().call()
    if (blank(p.body)) return { outcome: 'accepted', userId }
  }
  if (!messageAllowed(userId, toJid, fromJid)) return { outcome: 'refused', reasonCode: 'notContact' }
  // a chat state or another message with no body goes to the user's sessions as it is
  if (blank(p.body)) return { outcome: 'route', userId }
  // the room in a transaction of its own, as an SMS pair's: this service runs outside one, as ingest#Event does
  const room = ec.service.sync().name('org.moqui.chat.XmppServices.ensure#RemoteRoom').parameters({ userId, localJid: toJid,
    remoteJid: fromJid }).requireNewTransaction(true).disableAuthz().call() || {}
  if (ec.message.hasError() || !room.chatRoomId) {
    ec.message.clearErrors()
    return { outcome: 'refused', reasonCode: room.reasonCode || 'noRoom' }
  }
  const id = blank(p.id) ? null : String(p.id).slice(0, 200)
  const name = rosterItem(userId, fromJid)?.name
  const item = { itemId: 'm', type: 'message', externalRoomId: room.externalRoomId,
    externalEventId: id || (Date.now() + '-' + Math.floor(Math.random() * 1e9)), externalUserId: fromJid,
    displayName: blank(name) ? fromJid : String(name).slice(0, 200), text: String(p.body).slice(0, MAX_TEXT), originDate: Date.now() }
  const transactionId = ('xmpp:' + fromJid + ':' + item.externalEventId).replace(/[^A-Za-z0-9_.:-]/g, '_').slice(0, 128)
  // as an adapter's webhook does: the stanza came over a stream that authenticated its domain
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
  return { outcome: outcome.outcome === 'rejected' ? 'refused' : 'accepted', reasonCode: outcome.reasonCode || ingested.reasonCode || null,
    userId, chatRoomId: room.chatRoomId }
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
  const existing = rosterItem(ec.user.userId, jid)
  if (!existing && find(ROSTER).condition('userId', ec.user.userId).count() >= 1000) return refuse('rosterFull', 'The roster is full')
  putRosterItem(ec.user.userId, jid, { name: blank(p.name) ? null : String(p.name).trim().slice(0, 200) })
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
  switch (p.type) {
    case 'subscribe':
      if (!item && find(ROSTER).condition('userId', ec.user.userId).count() >= 1000) return refuse('rosterFull', 'The roster is full')
      putRosterItem(ec.user.userId, jid, { askOut: 'Y' })
      break
    case 'subscribed':
      putRosterItem(ec.user.userId, jid, { subscription: subscriptionWith(subscription, 'from', true), askIn: 'N' })
      break
    case 'unsubscribe':
      if (item) putRosterItem(ec.user.userId, jid, { subscription: subscriptionWith(subscription, 'to', false), askOut: 'N' })
      break
    case 'unsubscribed':
      if (item) putRosterItem(ec.user.userId, jid, { subscription: subscriptionWith(subscription, 'from', false), askIn: 'N' })
      break
    default:
      return refuse('badType', 'Not a subscription')
  }
  return {}
}

const operations = {
  // made when federation starts, so first conversations do not race to make it
  ensureFederationBridge: () => ({ chatBridgeId: federationBridge().chatBridgeId }),
  ensureRemoteRoom, receiveRemote, remoteRoster, storeRosterItem, removeRosterItem, noteSubscription,
  remoteJidOf: (p) => ({ remoteJid: remoteJidOf(p.chatRoomId) }),
}

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown XMPP federation operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
