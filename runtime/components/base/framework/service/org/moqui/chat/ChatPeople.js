// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// One person across networks (plans/archive/Comms-Messaging.md §11.1, §18.3 phase 22): the services of
// org.moqui.chat.ChatPeopleServices, and mailPeople for find#DirectChatMail.
//
// A person is one user's grouping of the addresses they reach someone by: user:userId (a user of this server), tel:+E.164
// (an outside number: its SMS, RCS and SIM rooms), email:address, ext:chatExternalUserId (a person on a bridge's network,
// GroupMe) and xmpp:bare JID (a person on another XMPP server). The people of a user are made, each time, from:
// 1. the user's rooms: a direct room of two (user:), a pair room of one outside number (tel:), a synced SIM thread of one
//    number (tel:, plans/archive/Comms-Messaging2.md §2; a sender that is no number, x:, and a group, g:, are no one's), a GroupMe
//    direct conversation (ext:), a conversation with a JID through XMPP federation (xmpp:, plans/archive/Chat-Mesh.md §4.13, CM14);
// 2. the user's own rows (ChatPerson, ChatPersonAddress), which win: an address with a row is in that row's person;
// 3. the contacts hook (find#ContactPeople, the app's contacts the user can see), asked only about the addresses of the
//    user's rooms that have no row, which joins those it knows into one person and brings their other addresses. Its
//    answer is kept a few minutes for the user (a cache shared by their tabs, devices and the mail line), so the room
//    list spends one of the hour's asks;
// 4. each address left alone is a person of its own.
//
// Privacy:
// - a person who is a user of this server shows only the numbers and addresses of the viewer's own rooms and rows, never
//   what the hook or the user account gave (§14.4), and chat never links a number to a user from its own or voice's data;
// - a user that get#RefusedUsers refuses (an app's chat-target, or one who blocked the viewer), a disabled user and an
//   external user are as users that do not exist: a hook contact that names one is left out whole (no name, no other
//   address), so the person shows only as the addresses of the viewer's own rooms; a room the viewer already has with
//   them still shows, with no new direct chat and no nudge;
// - an address typed into a merge is matched only against what the viewer is shown, and joins a user of this server only
//   when it is already shown to the viewer, so typing cannot probe what the hook knows;
// - no other user's people rows are read, nor their presence or devices: of another user only their account, whether
//   they are refused to the viewer, and, for a user the viewer shares a direct room with, their active registered radios
//   (ChatAddress) and those radios' follows of that room (MeshFollow); nothing here reaches the person;
// - a JID is an address only through the viewer's own conversation with it, and joins another address only by the
//   viewer's own merge: never by its name, its local part or its server (no automatic merge of different people);
// - a user's radios (ChatAddress, plans/archive/Chat-Mesh.md §4.13, CM14) show only to a viewer they share a direct
//   room with, and only a radio that follows that room (their own choice) or whose user lets the people of their direct
//   rooms write to it radio to radio (allowPeer): a radio that does neither is not told of at all. Its name and
//   fingerprint only with allowPeer, as the client config gives those people the keys. A key is never shown here; a
//   user's own radios are theirs in Settings, Chat, Mesh. A user the viewer blocked, or who blocked the viewer or is
//   refused them, has none.
//
// Failure tolerance: the hook failing or skipped (the hour's asks used) leaves the people of the rooms and rows; a change
// that needs the hook's grouping (merge, rename) is then refused, so no partial rows are written. A room whose mapping
// cannot be read is logged and left out.

const MEMBER = 'moqui.chat.ChatRoomMember'
const PERSON_ROOM = 'moqui.chat.ChatPersonRoom'
const INBOUND = 'moqui.chat.ChatRoomInboundLast'
const MAPPING = 'moqui.chat.ChatRoomBridge'
const BRIDGE = 'moqui.chat.ChatBridge'
const EXT_USER = 'moqui.chat.ChatExternalUser'
const BLOCK = 'moqui.chat.ChatUserBlock'
const PERSON = 'moqui.chat.ChatPerson'
const ADDRESS = 'moqui.chat.ChatPersonAddress'
const ACCOUNT = 'moqui.security.UserAccount'
const NUMBER = 'moqui.call.PhoneNumber'
const OPT_OUT = 'moqui.call.SmsOptOut'
const CALLER_LIST = 'moqui.call.CallerList'
const CALLER_ENTRY = 'moqui.call.CallerListEntry'
const ROOM = 'moqui.chat.ChatRoom'
const CHAT_ADDRESS = 'moqui.chat.ChatAddress'
const FOLLOW = 'moqui.chat.MeshFollow'
// a radio with what its node last read of it (MeshRadioState): connected or not
const RADIO_AND_STATE = 'moqui.chat.MeshRadioAndState'
const VOICE = 'component://framework/service/org/moqui/call/Voice.js'
const SMS = 'component://framework/service/org/moqui/call/Sms.js'

/** The most addresses a person holds, rows a user keeps, rooms read, and hook asks an hour a user. */
const MAX_ADDRESSES = 20
const MAX_ROWS = 2000
const MAX_ROOMS = 200
const HOOK_PER_HOUR = 60
/** The most new texts a person's number offers (one a number of the user's). */
const MAX_TEXT_WAYS = 3
const NETWORKS = { CbtSms: 'sms', CbtRcs: 'rcs', CbtGroupMe: 'groupme', CbtXmpp: 'xmpp', CbtIMessage: 'imessage', CbtSim: 'sim' }
/** The mesh networks of a registered radio (ChatAddress.networkEnumId), by the name an app reads. */
const MESH_NETWORKS = { MnMeshCore: 'meshcore', MnMeshtastic: 'meshtastic' }
/** The kinds of address the contacts hook may answer: anything else in its answer is left out. */
const HOOK_KINDS = new Set(['user', 'tel', 'email'])
/** A bare JID, as federation keeps it (lower case, no resource). */
const JID = /^[^\s@\/,<>"]+@[^\s@\/,<>"]+$/

const find = (entity) => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()
const {blank} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const message = (err) => (err && err.message ? err.message : String(err))
const toMillis = (value) => {
  if (value == null || value === '') return null
  if (typeof value === 'number') return value
  if (value instanceof Date) return value.getTime()
  const number = Number(value)
  return Number.isNaN(number) ? new Date(String(value)).getTime() : number
}
const chunks = (list, size) => { const out = []; for (let i = 0; i < list.length; i += size) out.push(list.slice(i, i + size)); return out }
const kindOf = (key) => String(key).split(':')[0]
const valueOf = (key) => String(key).slice(String(key).indexOf(':') + 1)
const lowest = (keys) => keys.slice().sort()[0]

function refuse(reasonCode, text) {
  ec.message.addError(ec.l10n.localize(text))
  return { reasonCode }
}

/**
 * A call whose errors are its own: the caller's messages are kept aside (pushErrors) and back after (popErrors), so
 * nothing the caller had is cleared. Answers {out, failed}.
 */
function quietly(run) {
  ec.message.pushErrors()
  try {
    const out = run()
    return { out, failed: ec.message.hasError() }
  } catch (err) {
    ec.logger.warn(`Chat people: ${message(err)}`)
    return { out: null, failed: true }
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

/** A key as chat writes it, or null: tel: in E.164 (through the deployment's numbering), email: lower case, user:, ext:. */
function normalKey(text) {
  const raw = String(text == null ? '' : text).trim()
  const at = raw.indexOf(':')
  if (at < 1) return null
  const kind = raw.slice(0, at).toLowerCase()
  const rest = raw.slice(at + 1).trim()
  if (!rest) return null
  if (kind === 'tel') {
    const number = ec.resource.script(VOICE).execute('toE164', { phoneNumber: rest })?.number
    return number && /^\+[0-9]{5,15}$/.test(number) ? 'tel:' + number : null
  }
  if (kind === 'email') {
    const address = rest.toLowerCase()
    return /^[^\s@,;<>"]+@[^\s@,;<>"]+\.[^\s@,;<>"]+$/.test(address) && address.length <= 254 ? 'email:' + address : null
  }
  if (kind === 'user') return /^[A-Za-z0-9_.@-]{1,64}$/.test(rest) ? 'user:' + rest : null
  if (kind === 'ext') return /^[A-Za-z0-9_.:-]{1,64}$/.test(rest) ? 'ext:' + rest : null
  if (kind === 'xmpp') { const jid = rest.toLowerCase(); return JID.test(jid) && jid.length <= 250 ? 'xmpp:' + jid : null }
  return null
}

// ---------- the user's rooms ----------

/**
 * The rooms of me that are one person's, the MAX_ROOMS newest in sight (one query): each {chatRoomId, addressKey, network
 * (moqui, sms, rcs, groupme, xmpp, imessage, sim), encrypted, fromNumber, lastMessageDate, lastInboundDate, notConnected, chatBridgeId}. A
 * fixed number of queries whatever the count of rooms: the rooms, the direct rooms' members, the mappings, their
 * bridges, the GroupMe people, the latest message from the other side.
 */
function roomsOf(me) {
  const newest = Array.from(find(PERSON_ROOM).condition('userId', me).condition('leftDate', null).condition('filterEnumId', null)
    .condition('roomTypeEnumId', 'in', ['CrtDirect', 'CrtExternal', 'CrtPrivate'])
    .selectField('chatRoomId,roomTypeEnumId,encrypted,lastEventDate,lastMessageDate').orderBy('-lastEventDate').limit(MAX_ROOMS).list())
  const out = []
  // direct rooms of two: the other member
  const direct = newest.filter((room) => room.roomTypeEnumId === 'CrtDirect').map((room) => room.chatRoomId)
  const membersOf = {}
  if (direct.length) {
    for (const row of find(MEMBER).condition('chatRoomId', 'in', direct).selectField('chatRoomId,userId').list()) {
      if (row.userId) (membersOf[row.chatRoomId] = membersOf[row.chatRoomId] || new Set()).add(row.userId)
    }
  }
  // bridged rooms: their mapping, bridge and GroupMe person
  const bridged = newest.filter((room) => room.roomTypeEnumId !== 'CrtDirect').map((room) => room.chatRoomId)
  const mappingOf = {}
  if (bridged.length) {
    for (const row of find(MAPPING).condition('chatRoomId', 'in', bridged).condition('thruDate', null)
      .selectField('chatRoomId,chatBridgeId,externalRoomId').list()) if (!mappingOf[row.chatRoomId]) mappingOf[row.chatRoomId] = row
  }
  const bridgeIds = Array.from(new Set(Object.values(mappingOf).map((row) => row.chatBridgeId)))
  const bridgeOf = {}
  if (bridgeIds.length) for (const row of find(BRIDGE).condition('chatBridgeId', 'in', bridgeIds).selectField('chatBridgeId,typeEnumId,statusId').list()) bridgeOf[row.chatBridgeId] = row
  const groupmeIds = Object.values(mappingOf).filter((row) => bridgeOf[row.chatBridgeId]?.typeEnumId === 'CbtGroupMe' && String(row.externalRoomId || '').startsWith('dm:'))
    .map((row) => String(row.externalRoomId).slice(3))
  const externalOf = {}
  if (groupmeIds.length) {
    for (const row of find(EXT_USER).condition('externalUserId', 'in', Array.from(new Set(groupmeIds))).selectField('chatExternalUserId,chatBridgeId,externalUserId').list()) {
      externalOf[row.chatBridgeId + '/' + row.externalUserId] = row.chatExternalUserId
    }
  }
  const inboundOf = {}
  if (bridged.length) {
    for (const row of find(INBOUND).condition('chatRoomId', 'in', bridged).condition('senderUserId', null)
      .selectField('chatRoomId,lastInboundDate').list()) inboundOf[row.chatRoomId] = toMillis(row.lastInboundDate)
  }
  for (const room of newest) {
    const base = { chatRoomId: room.chatRoomId, encrypted: room.encrypted === 'Y', lastMessageDate: toMillis(room.lastMessageDate) ?? toMillis(room.lastEventDate),
      fromNumber: null, lastInboundDate: null, notConnected: false, chatBridgeId: null }
    if (room.roomTypeEnumId === 'CrtDirect') {
      const others = Array.from(membersOf[room.chatRoomId] || []).filter((id) => id !== me)
      if (others.length === 1) out.push(Object.assign(base, { addressKey: 'user:' + others[0], network: 'moqui' }))
      continue
    }
    const mapping = mappingOf[room.chatRoomId]
    if (!mapping) continue
    try {
      const bridge = bridgeOf[mapping.chatBridgeId]
      const network = bridge ? NETWORKS[bridge.typeEnumId] : null
      if (!network) continue
      const external = String(mapping.externalRoomId || '')
      let addressKey = null
      let fromNumber = null
      if (network === 'groupme') {
        const id = external.startsWith('dm:') ? externalOf[mapping.chatBridgeId + '/' + external.slice(3)] : null
        if (id) addressKey = 'ext:' + id
      } else if (network === 'xmpp') {
        // a conversation with a JID on another server: "<my bare JID>/<theirs>" (XmppFederation.js); a federated room's
        // mapping is its own JID, with no '/', and is no one's
        const [ours, theirs] = external.toLowerCase().split('/')
        if (room.roomTypeEnumId === 'CrtExternal' && ours && ours.includes('@') && theirs && JID.test(theirs)) addressKey = 'xmpp:' + theirs
      } else if (network === 'sim') {
        // a SIM thread on the user's phone (Sim.js): the other number alone, in E.164, with no number of ours (the SIM's is
        // the phone's); a sender that is no number (x:) and a group (g:) are no person, as a group text is not
        if (room.roomTypeEnumId === 'CrtExternal' && /^\+[0-9]{5,15}$/.test(external)) addressKey = 'tel:' + external
      } else if (room.roomTypeEnumId === 'CrtExternal') {
        const [ours, theirs] = external.split('/')
        if (ours && theirs && !theirs.includes(',') && /^\+[0-9]{5,15}$/.test(theirs)) { addressKey = 'tel:' + theirs; fromNumber = ours }
      }
      if (!addressKey) continue
      out.push(Object.assign(base, { addressKey, network, fromNumber, chatBridgeId: mapping.chatBridgeId,
        notConnected: !!bridge.statusId && bridge.statusId !== 'CbsConnected', lastInboundDate: inboundOf[room.chatRoomId] ?? null }))
    } catch (err) {
      ec.logger.error(`The person of chat room ${room.chatRoomId} was not read, it is left out: ${message(err)}`)
    }
  }
  return out
}

// ---------- the contacts hook ----------

/** Whether me may ask the hook now: at most HOOK_PER_HOUR times an hour, a slot each claimed with putIfAbsent. */
function hookSlot(me) {
  const asked = ec.cache.getCache('moqui.chat.people.hook.asked')
  const hourKey = me + ':' + Math.floor(toMillis(ec.user.nowTimestamp) / 3600000)
  let slot = Math.max(0, Number(asked.get(hourKey) || 0))
  while (slot < HOOK_PER_HOUR) {
    if (asked.putIfAbsent(hourKey + ':' + slot, 1)) { asked.put(hourKey, slot + 1); return true }
    slot++
  }
  return false
}

/**
 * The hook's contacts for these addresses: {contactList (null: no hook), failed, skipped}. The last answer for the user is
 * kept a few minutes (moqui.chat.people.contacts) and answers again while it was asked about every one of these.
 */
function contactsFor(me, addressKeys) {
  if (!addressKeys.length) return { contactList: [] }
  const cache = ec.cache.getCache('moqui.chat.people.contacts')
  let kept = null
  try { kept = cache.get(me) ? JSON.parse(String(cache.get(me))) : null } catch (err) { kept = null }
  if (kept && Array.isArray(kept.asked)) {
    const known = new Set(kept.asked)
    if (addressKeys.every((key) => known.has(key))) return { contactList: kept.contactList == null ? null : kept.contactList }
  }
  if (!hookSlot(me)) return { contactList: [], skipped: true }
  const asked = addressKeys.slice(0, 300)
  const call = quietly(() => ec.service.sync().name('org.moqui.chat.ChatPeopleServices.find#ContactPeople')
    .parameters({ userId: me, addressList: asked }).disableAuthz().call() || {})
  const out = call.out || {}
  if (call.failed || out.hookFailed) return { contactList: [], failed: true }
  const contactList = out.contactList == null ? null : Array.from(out.contactList)
  try { cache.put(me, JSON.stringify({ asked, contactList })) } catch (err) { ec.logger.warn(`The contacts of ${me} were not kept: ${message(err)}`) }
  return { contactList }
}

/** Of these users, those me may reach: an enabled account, not an external user, not refused (with the blocks). */
function reachableOf(me, userIds, accountOf) {
  const asked = userIds.filter((id) => id !== me && accountOf[id] && accountOf[id].disabled !== 'Y')
  if (!asked.length) return new Set()
  const external = quietly(() => ec.service.sync().name('org.moqui.chat.ChatServices.get#ExternalUsers').parameter('userIdList', asked)
    .disableAuthz().call())
  // a failed check leaves everyone out
  const outside = new Set(external.failed ? asked : Array.from(external.out?.externalUserIdList || []))
  const inside = asked.filter((id) => !outside.has(id))
  if (!inside.length) return new Set()
  const refused = quietly(() => ec.service.sync().name('org.moqui.chat.ChatServices.get#RefusedUsers')
    .parameters({ userIdList: inside, blocks: true }).call())
  if (refused.failed) return new Set()
  const out = new Set(Array.from(refused.out?.refusedUserIdList || []))
  return new Set(inside.filter((id) => !out.has(id)))
}

// ---------- the people ----------

/**
 * The people of me, grouped as the header says. Each person (internal form): {personKey, chatPersonId, displayName,
 * userId, reachable, account, contact {name, url}, keys, roomAddresses (Set), rowAddresses (Set), rooms}. Out: {people,
 * roomRows, hookFailed, contactsSkipped, accountOf}.
 */
function groupPeople(me) {
  const rooms = roomsOf(me)
  const rows = Array.from(find(ADDRESS).condition('ownerUserId', me).selectField('addressKey,chatPersonId').limit(MAX_ROWS).list())
  const persons = {}
  for (const row of find(PERSON).condition('ownerUserId', me).selectField('chatPersonId,displayName').list()) persons[row.chatPersonId] = row
  const ownerOf = new Map(rows.filter((row) => persons[row.chatPersonId]).map((row) => [row.addressKey, row.chatPersonId]))
  const roomAddresses = Array.from(new Set(rooms.map((room) => room.addressKey)))
  // the hook knows numbers, mail addresses and users: a bridge person and a JID are not asked
  const unowned = roomAddresses.filter((key) => !ownerOf.has(key) && kindOf(key) !== 'ext' && kindOf(key) !== 'xmpp')
  const hook = contactsFor(me, unowned)
  const contacts = Array.from(hook.contactList || []).map((contact) => ({ name: contact.name || null, url: contact.url || null,
    keys: Array.from(contact.addressList || []).map(String).filter((key) => HOOK_KINDS.has(kindOf(key))) }))
  // the users named anywhere, read and checked once
  const roomUsers = new Set(roomAddresses.filter((key) => kindOf(key) === 'user').map(valueOf))
  const allUsers = Array.from(new Set(roomAddresses.concat(Array.from(ownerOf.keys()), contacts.flatMap((contact) => contact.keys))
    .filter((key) => kindOf(key) === 'user').map(valueOf)))
  const accountOf = {}
  for (const chunk of chunks(allUsers, 500)) {
    for (const row of find(ACCOUNT).condition('userId', 'in', chunk).selectField('userId,username,userFullName,disabled,emailAddress').list()) accountOf[row.userId] = row
  }
  const reachable = reachableOf(me, allUsers, accountOf)
  // a room's user stays (the room is the viewer's); another only when reachable
  const userOk = (id) => roomUsers.has(id) || reachable.has(id)
  // union-find over the addresses
  const parent = new Map()
  const root = (key) => { if (!parent.has(key)) parent.set(key, key); let at = key; while (parent.get(at) !== at) at = parent.get(at); parent.set(key, at); return at }
  const join = (a, b) => { const ra = root(a), rb = root(b); if (ra !== rb) parent.set(rb, ra) }
  for (const key of roomAddresses) root(key)
  const byPerson = {}
  for (const [key, personId] of ownerOf) {
    if (kindOf(key) === 'user' && !userOk(valueOf(key))) continue
    root(key)
    ;(byPerson[personId] = byPerson[personId] || []).push(key)
  }
  for (const keys of Object.values(byPerson)) for (const key of keys.slice(1)) join(keys[0], key)
  // the hook: a contact that names a user the viewer may not reach is left out whole; the rest join only addresses with
  // no row, among themselves, and name the person
  const contactOf = new Map()
  for (const contact of contacts) {
    if (contact.keys.some((key) => kindOf(key) === 'user' && !reachable.has(valueOf(key)))) continue
    const keys = contact.keys.filter((key) => !ownerOf.has(key))
    if (!keys.some((key) => unowned.includes(key))) continue
    for (const key of keys) root(key)
    for (const key of keys.slice(1)) join(keys[0], key)
    for (const key of keys) if (!contactOf.has(key)) contactOf.set(key, { name: contact.name, url: contact.url })
  }
  const groups = new Map()
  for (const key of parent.keys()) {
    const top = root(key)
    if (!groups.has(top)) groups.set(top, [])
    groups.get(top).push(key)
  }
  const people = []
  const roomRows = {}
  for (const keys of groups.values()) {
    const owned = keys.map((key) => ownerOf.get(key)).find((id) => id)
    const theRooms = rooms.filter((room) => keys.includes(room.addressKey))
    if (!theRooms.length && !owned) continue
    const userId = keys.filter((key) => kindOf(key) === 'user').map(valueOf)[0] || null
    const contact = owned ? null : keys.map((key) => contactOf.get(key)).find((found) => found && (found.name || found.url)) || null
    const person = {
      // stable: a person the user changed by its row, else its lowest address, whatever room was last
      personKey: owned ? 'p:' + owned : 'a:' + lowest(keys),
      chatPersonId: owned || null, displayName: owned ? persons[owned].displayName || null : null, userId,
      reachable: !userId || reachable.has(userId), account: userId ? accountOf[userId] || null : null,
      contact, keys, roomAddresses: new Set(theRooms.map((room) => room.addressKey)), rowAddresses: new Set(keys.filter((key) => ownerOf.has(key))), rooms: theRooms,
    }
    people.push(person)
    for (const room of theRooms) roomRows[room.chatRoomId] = person.personKey
  }
  people.sort((a, b) => Math.max(0, ...b.rooms.map((room) => room.lastMessageDate || 0)) - Math.max(0, ...a.rooms.map((room) => room.lastMessageDate || 0)))
  return { people, roomRows, hookFailed: !!hook.failed, contactsSkipped: !!hook.skipped, accountOf }
}

/** The addresses a person shows: all of an outside person's; of a user's, only the viewer's own rooms and rows (§14.4). */
function shownKeys(person) {
  if (!person.userId) return person.keys.slice()
  return person.keys.filter((key) => kindOf(key) === 'user' || person.roomAddresses.has(key) || person.rowAddresses.has(key))
}

/** The name of a person and where it came from: mine, user, contact, or none. */
function nameOf(person) {
  if (!blank(person.displayName)) return { name: person.displayName, nameFrom: 'mine' }
  if (person.account) return { name: person.account.userFullName || person.account.username || null, nameFrom: 'user' }
  if (person.contact && person.contact.name) return { name: person.contact.name, nameFrom: 'contact' }
  return { name: null, nameFrom: null }
}

/** A shown address: {addressKey, kind, label}. */
function addressOf(person, key, externalOf) {
  const kind = kindOf(key)
  const value = valueOf(key)
  if (kind === 'user') return { addressKey: key, kind, label: person.account && person.account.username ? '@' + person.account.username : null }
  if (kind === 'ext') { const ext = externalOf[value]; return { addressKey: key, kind, label: ext ? ext.displayName || null : null, network: ext ? ext.network : null } }
  return { addressKey: key, kind, label: value }
}

/**
 * The person's ways, in order, the best first and marked (plans/archive/Comms-Messaging.md §18.3 phase 22; the mesh,
 * plans/archive/Chat-Mesh.md §4.13, CM14).
 */
function waysOf(person, context) {
  if (person.userId && context.blockedUsers.has(person.userId)) return { ways: [], best: null, blocked: true }
  const usable = (way) => !way.blocked && !way.reasonCode
  const ways = []
  const roomWay = (room) => {
    const way = { kind: 'room', network: room.network, chatRoomId: room.chatRoomId, encrypted: room.encrypted, fromNumber: room.fromNumber,
      number: kindOf(room.addressKey) === 'tel' ? valueOf(room.addressKey) : null, lastMessageDate: room.lastMessageDate, lastInboundDate: room.lastInboundDate }
    if (way.number && context.blockedNumber(way.number)) way.blocked = true
    else if (way.number && room.fromNumber && context.optedOut(room.fromNumber, way.number)) way.reasonCode = 'optedOut'
    else if (room.notConnected) way.reasonCode = 'notConnected'
    return way
  }
  const moqui = person.rooms.filter((room) => room.network === 'moqui').sort((a, b) => (b.encrypted ? 1 : 0) - (a.encrypted ? 1 : 0))
  for (const room of moqui) ways.push(roomWay(room))
  // a new direct chat only with a user the viewer may reach
  if (person.userId && person.reachable && !moqui.length) ways.push({ kind: 'direct', network: 'moqui', userId: person.userId })
  const bridged = person.rooms.filter((room) => room.network !== 'moqui').map(roomWay)
    .sort((a, b) => (b.lastMessageDate || 0) - (a.lastMessageDate || 0))
  ways.push(...bridged)
  // new texts: a number of the person's, from each of my numbers that has no room with it yet
  const shown = shownKeys(person)
  for (const key of shown.filter((found) => kindOf(found) === 'tel')) {
    const number = valueOf(key)
    let offered = 0
    for (const mine of context.textNumbers) {
      if (offered >= MAX_TEXT_WAYS) break
      if (person.rooms.some((room) => room.addressKey === key && room.fromNumber === mine.phoneNumber)) continue
      const way = { kind: 'text', network: mine.network, number, fromNumber: mine.phoneNumber }
      if (context.blockedNumber(number)) way.blocked = true
      else if (context.optedOut(mine.phoneNumber, number)) way.reasonCode = 'optedOut'
      else if (mine.notConnected) way.reasonCode = 'notConnected'
      ways.push(way)
      offered++
    }
  }
  // mail: an outside person's addresses, in the Inbox's Compose (a user's address is never shown)
  if (!person.userId) {
    const compose = (ec.factory.getConfValue('comms@app-root') || '/qapps/BasicComms') + '/Inbox/Compose?to='
    for (const key of shown.filter((found) => kindOf(found) === 'email')) ways.push({ kind: 'mail', network: 'mail', address: valueOf(key), url: compose + encodeURIComponent(valueOf(key)) })
  }
  // the mesh: a user's radio, through our direct room, always listed last
  const mesh = meshWayOf(person, context.mesh)
  if (mesh) ways.push(mesh)
  // the best: Moqui chat; else the network they last wrote on; else the SMS or synced SIM room with the latest message from
  // either side (a SIM thread beside the provider's SMS rooms: the newest wins), else a new text; else an RCS room, a GroupMe
  // direct conversation or an XMPP conversation; else mail
  let best = ways.find((way) => way.network === 'moqui' && usable(way)) || null
  if (!best) {
    const wrote = ways.filter((way) => way.kind === 'room' && way.network !== 'moqui' && usable(way) && way.lastInboundDate)
      .sort((a, b) => b.lastInboundDate - a.lastInboundDate)[0]
    best = wrote || ways.find((way) => way.kind === 'room' && (way.network === 'sms' || way.network === 'sim') && usable(way))
      || ways.find((way) => way.kind === 'text' && way.network === 'sms' && usable(way))
      || ways.find((way) => way.kind === 'room' && ['rcs', 'groupme', 'xmpp'].includes(way.network) && usable(way))
      || ways.find((way) => way.kind === 'mail') || null
  }
  // the mesh is the last choice while another way is up, and the best only when none is by what the viewer can see of the
  // infrastructure (never presence or devices); a user of this server always has Moqui chat, so for them it is never the best
  if (mesh && usable(mesh) && !ways.some(liveWay)) best = mesh
  if (best) { best.best = true; ways.splice(ways.indexOf(best), 1); ways.unshift(best) }
  return { ways, best: best ? ways[0] : null, blocked: false }
}

/**
 * Whether a way is up, by what the viewer can already see (CM14): usable, which says a bridged room's or a new text's
 * bridge or XMPP federation is connected; Moqui chat always, as this server is. Presence and push devices never decide it:
 * a ranking that followed them would tell the viewer who is invisible, has no device or has been away an hour. Mail has
 * no status of its own and is not counted, nor the mesh.
 */
function liveWay(way) {
  return !way.blocked && !way.reasonCode && way.kind !== 'mesh' && way.kind !== 'mail'
}

/** A mesh follow's state now: null (usable), notFollowed, notConnected (its server radio), quiet (its holder's quiet time). */
function followState(follow, radios, now) {
  if (!follow) return 'notFollowed'
  if (!radios.some((row) => row.chatBridgeId === follow.chatBridgeId)) return 'notConnected'
  const quietUntil = toMillis(follow.quietUntil)
  return quietUntil != null && quietUntil > now ? 'quiet' : null
}
const FOLLOW_RANK = { notFollowed: 3, notConnected: 2, quiet: 1 }

/** A registered radio that may be told of to the people of its user's direct rooms: it follows the room, or allowPeer. */
const listedRadio = (address, follow) => !!follow || address.allowPeer === 'Y'

/**
 * The person's mesh way, or null (plans/archive/Chat-Mesh.md §4.13, CM14): a user of this server with a registered
 * radio and a plain direct room of ours, reached through that room's follow on the mesh (MeshFollow: what is written
 * there goes to their radio as "tag sender: text"). Listed only for a radio that follows the room or allows radio to
 * radio (allowPeer); else there is no way, and nothing says they have a radio. Usable only where it follows the room,
 * by their own choice (`to <name>` or `follow` from it): else notFollowed, and nothing here makes the follow, which
 * would spend their airtime without their consent; a follow whose server radio is not connected is notConnected, one in
 * its holder's quiet time quiet. The radio's name and fingerprint only with allowPeer; never its key.
 */
function meshWayOf(person, mesh) {
  const info = person.userId ? mesh.byUser[person.userId] : null
  if (!info || !info.room) return null
  const ranked = info.addresses.filter((address) => listedRadio(address, info.follows[address.chatAddressId])).map((address) => {
    const follow = info.follows[address.chatAddressId] || null
    const way = { kind: 'mesh', network: 'mesh', meshNetwork: MESH_NETWORKS[address.networkEnumId] || null, chatRoomId: info.room.chatRoomId,
      encrypted: false, followed: !!follow }
    if (address.allowPeer === 'Y') Object.assign(way, { radioName: address.addressName || null, fingerprint: address.fingerprint || null })
    const state = followState(follow, mesh.radios, mesh.now)
    if (state) way.reasonCode = state
    return { way, rank: FOLLOW_RANK[state] || 0, heard: toMillis(address.lastHeardDate) || 0 }
  })
  ranked.sort((a, b) => a.rank - b.rank || b.heard - a.heard)
  return ranked.length ? ranked[0].way : null
}

/**
 * The server's radios that are connected now: a MeshRadio its node wrote connected, of a bridge that is not disabled
 * (a disabled bridge's worker stops and may leave the last status). Each {chatBridgeId, networkEnumId}.
 */
function connectedRadios() {
  const radios = Array.from(find(RADIO_AND_STATE).condition('statusId', 'MrsConnected').selectField('chatBridgeId,networkEnumId').list())
  if (!radios.length) return []
  const disabled = new Set(Array.from(find(BRIDGE).condition('chatBridgeId', 'in', radios.map((row) => row.chatBridgeId)).condition('statusId', 'CbsDisabled')
    .selectField('chatBridgeId').list()).map((row) => row.chatBridgeId))
  return radios.filter((row) => !disabled.has(row.chatBridgeId)).map((row) => ({ chatBridgeId: row.chatBridgeId, networkEnumId: row.networkEnumId || 'MnMeshCore' }))
}

/**
 * The mesh of me's people (CM14), read once for all of them: for each reachable user person, their active registered
 * radios (ChatAddress), whether we share a direct room of two (both in it, not archived) and the latest plain one, which
 * carries the way; the follows of that room by their radios; and which of the server's radios are connected (MeshRadio).
 * {byUser: userId to {addresses, room, follows}, radios, now}. A failure is logged and leaves no mesh.
 */
function meshContext(me, people) {
  const none = { byUser: {}, radios: [], now: 0 }
  const users = Array.from(new Set(people.filter((person) => person.userId && person.reachable && person.rooms.some((room) => room.network === 'moqui'))
    .map((person) => person.userId)))
  if (!users.length) return none
  try {
    const addressesOf = {}
    for (const chunk of chunks(users, 500)) {
      for (const row of find(CHAT_ADDRESS).condition('userId', 'in', chunk).condition('networkEnumId', 'in', Object.keys(MESH_NETWORKS)).condition('thruDate', null)
        .selectField('chatAddressId,userId,networkEnumId,addressName,fingerprint,chatBridgeId,allowPeer,lastHeardDate').list()) {
        (addressesOf[row.userId] = addressesOf[row.userId] || []).push(row)
      }
    }
    const withRadio = people.filter((person) => users.includes(person.userId) && addressesOf[person.userId])
    if (!withRadio.length) return none
    // the direct rooms with them, as they are now: both still in it, not archived
    const roomIds = Array.from(new Set(withRadio.flatMap((person) => person.rooms.filter((room) => room.network === 'moqui').map((room) => room.chatRoomId))))
    const open = new Set(Array.from(find(ROOM).condition('chatRoomId', 'in', roomIds).condition('archivedDate', null).selectField('chatRoomId').list())
      .map((row) => row.chatRoomId))
    const membersOf = {}
    for (const row of find(MEMBER).condition('chatRoomId', 'in', roomIds).condition('leftDate', null).selectField('chatRoomId,userId').list()) {
      if (row.userId) (membersOf[row.chatRoomId] = membersOf[row.chatRoomId] || new Set()).add(row.userId)
    }
    const ours = (room, userId) => {
      const members = membersOf[room.chatRoomId]
      return open.has(room.chatRoomId) && !!members && members.size === 2 && members.has(me) && members.has(userId)
    }
    const byUser = {}
    for (const person of withRadio) {
      const shared = person.rooms.filter((room) => room.network === 'moqui' && ours(room, person.userId))
      if (!shared.length) continue
      const plain = shared.filter((room) => !room.encrypted).sort((a, b) => (b.lastMessageDate || 0) - (a.lastMessageDate || 0))[0] || null
      byUser[person.userId] = { addresses: addressesOf[person.userId], room: plain, follows: {} }
    }
    const reached = Object.keys(byUser).filter((userId) => byUser[userId].room)
    if (!reached.length) return Object.assign(none, { byUser })
    const infoOf = {}
    for (const userId of reached) for (const row of byUser[userId].addresses) infoOf[row.chatAddressId] = byUser[userId]
    for (const row of find(FOLLOW).condition('chatAddressId', 'in', Object.keys(infoOf)).condition('thruDate', null)
      .condition('chatRoomId', 'in', reached.map((userId) => byUser[userId].room.chatRoomId)).selectField('chatAddressId,chatRoomId,chatBridgeId,quietUntil').list()) {
      const info = infoOf[row.chatAddressId]
      if (info && info.room.chatRoomId === row.chatRoomId) info.follows[row.chatAddressId] = row
    }
    return { byUser, radios: connectedRadios(), now: toMillis(ec.user.nowTimestamp) }
  } catch (err) {
    ec.logger.error(`The mesh of the people of ${me} was not read, it is left out: ${message(err)}`)
    return none
  }
}

/** The radios a person shows (CM14): with allowPeer and a direct room we share, each {network, name, fingerprint}. */
function radiosOf(person, mesh) {
  const info = person.userId ? mesh.byUser[person.userId] : null
  if (!info) return []
  return info.addresses.filter((row) => row.allowPeer === 'Y')
    .map((row) => ({ network: MESH_NETWORKS[row.networkEnumId] || null, name: row.addressName || null, fingerprint: row.fingerprint || null }))
}

/**
 * What waysOf needs, read once for all of me's people (IN lists, not a query a room): the people I blocked, my Blocked
 * list (its numbers and prefixes, matched as CallHandling.js entryHolds does), the opt-outs of the pairs, the numbers I
 * text from with their bridges' state.
 */
function wayContext(me, people) {
  const blockedUsers = new Set(Array.from(find(BLOCK).condition('userId', me).selectField('blockedUserId').list()).map((row) => row.blockedUserId))
  const tels = new Set()
  for (const person of people) for (const key of shownKeys(person)) if (kindOf(key) === 'tel') tels.add(valueOf(key))
  let entries = []
  let textNumbers = []
  const optOuts = new Set()
  if (tels.size) {
    try {
      const lists = Array.from(find(CALLER_LIST).condition('userId', me).condition('listTypeEnumId', 'CltBlocked').selectField('callerListId').list()).map((row) => row.callerListId)
      if (lists.length) entries = Array.from(find(CALLER_ENTRY).condition('callerListId', 'in', lists).selectField('phoneNumber').list()).map((row) => String(row.phoneNumber || ''))
    } catch (err) {
      ec.logger.error(`The Blocked list of ${me} was not read: ${message(err)}`)
    }
    try {
      const mine = Array.from(ec.resource.script(SMS).execute('myTextNumbers', {}).numberList || []).map((row) => row.phoneNumber)
      const numberOf = {}
      if (mine.length) for (const row of find(NUMBER).condition('phoneNumber', 'in', mine).selectField('phoneNumber,messagingBridgeId').list()) numberOf[row.phoneNumber] = row
      const bridgeIds = Array.from(new Set(Object.values(numberOf).map((row) => row.messagingBridgeId).filter((id) => id)))
      const bridgeOf = {}
      if (bridgeIds.length) for (const row of find(BRIDGE).condition('chatBridgeId', 'in', bridgeIds).selectField('chatBridgeId,typeEnumId,statusId').list()) bridgeOf[row.chatBridgeId] = row
      textNumbers = mine.map((phoneNumber) => {
        const bridge = bridgeOf[numberOf[phoneNumber]?.messagingBridgeId]
        return { phoneNumber, network: bridge && bridge.typeEnumId === 'CbtRcs' ? 'rcs' : 'sms', notConnected: !bridge || (!!bridge.statusId && bridge.statusId !== 'CbsConnected') }
      })
    } catch (err) {
      ec.logger.error(`The text numbers of ${me} were not read: ${message(err)}`)
    }
    const ours = Array.from(new Set(people.flatMap((person) => person.rooms.map((room) => room.fromNumber)).concat(textNumbers.map((row) => row.phoneNumber)).filter((n) => n)))
    if (ours.length) {
      for (const row of find(OPT_OUT).condition('phoneNumber', 'in', ours).condition('otherNumber', 'in', Array.from(tels)).condition('optedOut', 'Y')
        .selectField('phoneNumber,otherNumber').list()) optOuts.add(row.phoneNumber + '/' + row.otherNumber)
    }
  }
  const blockedNumber = (number) => entries.some((entry) => (entry.endsWith('*') ? number.startsWith(entry.slice(0, -1)) : entry === number))
  const optedOut = (ours, theirs) => optOuts.has(ours + '/' + theirs)
  const mesh = meshContext(me, people.filter((person) => !(person.userId && blockedUsers.has(person.userId))))
  return { blockedUsers, blockedNumber, optedOut, textNumbers, mesh }
}

/** The bridge people (ext: keys) of these people: chatExternalUserId to {displayName, network}. */
function externalsOf(people) {
  const ids = Array.from(new Set(people.flatMap((person) => person.keys.filter((key) => kindOf(key) === 'ext').map(valueOf))))
  const out = {}
  if (!ids.length) return out
  const rows = Array.from(find(EXT_USER).condition('chatExternalUserId', 'in', ids).selectField('chatExternalUserId,chatBridgeId,displayName').list())
  const bridges = {}
  const bridgeIds = Array.from(new Set(rows.map((row) => row.chatBridgeId)))
  if (bridgeIds.length) for (const bridge of find(BRIDGE).condition('chatBridgeId', 'in', bridgeIds).selectField('chatBridgeId,typeEnumId').list()) bridges[bridge.chatBridgeId] = bridge
  for (const row of rows) out[row.chatExternalUserId] = { displayName: row.displayName || null, network: NETWORKS[bridges[row.chatBridgeId]?.typeEnumId] || null }
  return out
}

/** find#ChatPeople: the current user's people, each with its shown addresses, rooms, ways and best way. */
function findPeople() {
  const me = ec.user.userId
  if (!me) return { personList: [], roomPersonMap: {} }
  const grouped = groupPeople(me)
  const context = wayContext(me, grouped.people)
  const externalOf = externalsOf(grouped.people)
  const personList = grouped.people.map((person) => {
    const named = nameOf(person)
    const routes = waysOf(person, context)
    return {
      personKey: person.personKey, name: named.name, nameFrom: named.nameFrom, edited: !!person.chatPersonId, userId: person.userId,
      reachable: person.reachable, contactUrl: person.contact ? person.contact.url : null,
      addresses: shownKeys(person).map((key) => addressOf(person, key, externalOf)),
      rooms: person.rooms.map((room) => ({ chatRoomId: room.chatRoomId, network: room.network, encrypted: room.encrypted, fromNumber: room.fromNumber,
        lastMessageDate: room.lastMessageDate, lastInboundDate: room.lastInboundDate, notConnected: room.notConnected })),
      ways: routes.ways, best: routes.best, blocked: routes.blocked,
      meshReachable: routes.ways.some((way) => way.kind === 'mesh' && !way.reasonCode), radios: routes.blocked ? [] : radiosOf(person, context.mesh),
    }
  })
  return { personList, roomPersonMap: grouped.roomRows, hookFailed: grouped.hookFailed, contactsSkipped: grouped.contactsSkipped }
}

/**
 * Internal, for find#DirectChatMail: each person of the current user with rooms, as {personKey, userId, chatRoomIdList,
 * mailAddressList}: a user's account address and the addresses the viewer linked; an outside person's every address
 * (the hook's and the viewer's rows). The accounts are those the grouping read; the hook's answer is the one kept.
 */
function mailPeople() {
  const me = ec.user.userId
  if (!me) return { personList: [] }
  const grouped = groupPeople(me)
  const personList = []
  for (const person of grouped.people) {
    if (!person.rooms.length) continue
    const keys = person.userId ? person.keys.filter((key) => person.rowAddresses.has(key)) : person.keys
    const addresses = keys.filter((key) => kindOf(key) === 'email').map(valueOf)
    if (person.userId) {
      const own = String(grouped.accountOf[person.userId]?.emailAddress || '').trim().toLowerCase()
      if (own.includes('@') && !addresses.includes(own)) addresses.unshift(own)
    }
    if (addresses.length) personList.push({ personKey: person.personKey, userId: person.userId, chatRoomIdList: person.rooms.map((room) => room.chatRoomId), mailAddressList: addresses })
  }
  return { personList }
}

// ---------- merge, separate, rename, reset ----------

/** The current user's row lock: one change to their people at a time. */
function lockMe(me) {
  find(ACCOUNT).condition('userId', me).forUpdate(true).one()
}

/** The person of key: a changed one by its row, an automatic one by its address (which stays when a message comes). */
function personByKey(grouped, key) {
  const text = String(key || '')
  if (text.startsWith('a:')) {
    const address = text.slice(2)
    return grouped.people.find((person) => person.personKey === text) || grouped.people.find((person) => shownKeys(person).includes(address)) || null
  }
  return grouped.people.find((person) => person.personKey === text) || null
}

/** A change needs the hook's grouping as the user sees it: refused while the hook failed or was skipped. */
function contactsRefusal(grouped) {
  return grouped.hookFailed || grouped.contactsSkipped ? refuse('contactsUnavailable', 'Contacts are not available right now; try again shortly') : null
}

/** Write keys into the person chatPersonId (made when null): rows moved or made; persons left empty deleted. */
function writePerson(me, chatPersonId, keys, displayName) {
  let id = chatPersonId
  if (!id) {
    const person = ec.entity.makeValue(PERSON)
    person.setSequencedIdPrimary()
    person.setFields({ ownerUserId: me, displayName: blank(displayName) ? null : String(displayName).trim().slice(0, 100), createdDate: ec.user.nowTimestamp }, true, null, null)
    person.create()
    id = person.chatPersonId
  }
  const left = new Set()
  for (const key of keys) {
    const row = one(ADDRESS, { ownerUserId: me, addressKey: key })
    if (row) {
      if (row.chatPersonId !== id) { left.add(row.chatPersonId); row.set('chatPersonId', id); row.update() }
      continue
    }
    const made = ec.entity.makeValue(ADDRESS)
    made.setFields({ ownerUserId: me, addressKey: key, chatPersonId: id, createdDate: ec.user.nowTimestamp }, true, null, null)
    made.create()
  }
  for (const other of left) {
    if (find(ADDRESS).condition({ ownerUserId: me, chatPersonId: other }).count() === 0) {
      const person = one(PERSON, { chatPersonId: other })
      if (person && person.ownerUserId === me) person.delete()
    }
  }
  return id
}

/** Whether me may name this key in a person: a reachable user, a number, an address, or a bridge person of my own room. */
function keyRefusal(me, key, grouped) {
  const kind = kindOf(key)
  if (kind === 'user') {
    const userId = valueOf(key)
    if (userId === me) return refuse('notAPerson', 'You cannot add yourself to a person')
    // a user of one of my rooms, unless they are one I may not reach (refused, or they blocked me)
    const ofRoom = grouped.people.find((person) => person.roomAddresses.has(key))
    if (ofRoom) return ofRoom.reachable ? null : refuse('userNotFound', 'No such user')
    const account = one(ACCOUNT, { userId })
    const accountOf = account ? { [userId]: account } : {}
    if (!reachableOf(me, [userId], accountOf).has(userId)) return refuse('userNotFound', 'No such user')
    return null
  }
  if ((kind === 'ext' || kind === 'xmpp') && !grouped.people.some((person) => person.roomAddresses.has(key))) return refuse('notYourRoom', 'That person is not in one of your conversations')
  return null
}

/**
 * merge#ChatPeople: one person of the current user's with every address the persons named (personKeyList) show and the
 * addresses given (addressKeyList). A typed address is matched only against what the user is shown, and joins a user of
 * this server only when it is already shown to the user (one of their rooms or rows). Refused: badAddress, userNotFound,
 * notYourRoom, personNotFound, nothingToMerge, twoUsers, notShown, tooManyAddresses, tooManyPeople, contactsUnavailable.
 * Out: personKey.
 */
function mergePeople(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to change your people')
  lockMe(me)
  const grouped = groupPeople(me)
  const unavailable = contactsRefusal(grouped)
  if (unavailable) return unavailable
  const shownAll = new Set(grouped.people.flatMap((person) => shownKeys(person)))
  const keys = []
  const typed = []
  const add = (key) => { if (!keys.includes(key)) keys.push(key) }
  let chatPersonId = null
  let displayName = null
  for (const personKey of Array.from(p.personKeyList || []).map(String).filter((key) => key)) {
    const person = personByKey(grouped, personKey)
    if (!person) return refuse('personNotFound', 'That person is no longer in your list')
    if (person.chatPersonId && !chatPersonId) chatPersonId = person.chatPersonId
    const name = nameOf(person)
    if (!displayName && name.nameFrom === 'contact') displayName = name.name
    shownKeys(person).forEach(add)
  }
  for (const value of Array.from(p.addressKeyList || []).map(String).filter((key) => key)) {
    const key = normalKey(value)
    if (!key) return refuse('badAddress', 'That is not a number, a mail address or a person you can add')
    // an address the user is shown brings its person; one only the contacts know brings nothing
    const person = grouped.people.find((found) => shownKeys(found).includes(key))
    if (person) {
      if (person.chatPersonId && !chatPersonId) chatPersonId = person.chatPersonId
      shownKeys(person).forEach(add)
    }
    if (!shownAll.has(key)) typed.push(key)
    add(key)
  }
  for (const key of keys) { const refusal = keyRefusal(me, key, grouped); if (refusal) return refusal }
  if (keys.length < 2) return refuse('nothingToMerge', 'Choose two or more to put together')
  if (keys.filter((key) => kindOf(key) === 'user').length > 1) return refuse('twoUsers', 'Two users of this server are two people')
  if (keys.some((key) => kindOf(key) === 'user') && typed.some((key) => kindOf(key) !== 'user')) {
    return refuse('notShown', 'A user of this server takes only a number or address of one of your conversations')
  }
  if (keys.length > MAX_ADDRESSES) return refuse('tooManyAddresses', `A person has at most ${MAX_ADDRESSES} addresses`)
  const already = find(ADDRESS).condition('ownerUserId', me).count()
  const fresh = keys.filter((key) => !one(ADDRESS, { ownerUserId: me, addressKey: key })).length
  if (already + fresh > MAX_ROWS) return refuse('tooManyPeople', 'Your list of people is full')
  if (keys.some((key) => kindOf(key) === 'user')) displayName = null
  const id = writePerson(me, chatPersonId, keys, displayName)
  return { personKey: 'p:' + id }
}

/** separate#ChatPersonAddress: the address alone in a person of its own, which the contacts do not join back. */
function separateAddress(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to change your people')
  const key = normalKey(p.addressKey)
  if (!key) return refuse('badAddress', 'That is not a number, a mail address or a person you can add')
  lockMe(me)
  const grouped = groupPeople(me)
  const person = grouped.people.find((found) => shownKeys(found).includes(key))
  if (!person) return refuse('personNotFound', 'That person is no longer in your list')
  if (find(ADDRESS).condition('ownerUserId', me).count() >= MAX_ROWS && !one(ADDRESS, { ownerUserId: me, addressKey: key })) {
    return refuse('tooManyPeople', 'Your list of people is full')
  }
  const id = writePerson(me, null, [key], null)
  // an automatic person left with others keeps them as they were: they stay automatic
  return { personKey: 'p:' + id }
}

/** rename#ChatPerson: the user's own name for the person (empty clears it); a person with no rows gets them. */
function renamePerson(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to change your people')
  const name = blank(p.displayName) ? null : String(p.displayName).trim().slice(0, 100)
  lockMe(me)
  const grouped = groupPeople(me)
  const person = personByKey(grouped, String(p.personKey || ''))
  if (!person) return refuse('personNotFound', 'That person is no longer in your list')
  if (person.chatPersonId) {
    const row = one(PERSON, { chatPersonId: person.chatPersonId })
    row.set('displayName', name)
    row.update()
    return { personKey: person.personKey }
  }
  // an automatic person's rows are its grouping as the user sees it now: not while the contacts are away
  const unavailable = contactsRefusal(grouped)
  if (unavailable) return unavailable
  const keys = shownKeys(person).slice(0, MAX_ADDRESSES)
  if (find(ADDRESS).condition('ownerUserId', me).count() + keys.length > MAX_ROWS) return refuse('tooManyPeople', 'Your list of people is full')
  return { personKey: 'p:' + writePerson(me, null, keys, name) }
}

/** reset#ChatPerson: the user's rows of the person deleted, so it is grouped automatically again. */
function resetPerson(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to change your people')
  const key = String(p.personKey || '')
  if (!key.startsWith('p:')) return {}
  lockMe(me)
  const person = one(PERSON, { chatPersonId: key.slice(2) })
  if (!person || person.ownerUserId !== me) return refuse('personNotFound', 'That person is no longer in your list')
  for (const row of find(ADDRESS).condition({ ownerUserId: me, chatPersonId: person.chatPersonId }).list()) row.delete()
  person.delete()
  return {}
}

// ---------- the mesh way ----------

/** What open#MeshWay says of a mesh way that cannot be used now. */
const MESH_REFUSALS = {
  notFollowed: 'Their radio does not follow this chat. They can follow it from their radio: "to" and your name, or "follow" and the chat',
  notConnected: 'The server radio that reaches theirs is not connected',
  quiet: 'Their radio is quiet now; this chat goes to it when the quiet time ends',
}

/**
 * open#MeshWay (plans/archive/Chat-Mesh.md §4.13, CM14), at the moment a mesh way is chosen, by the rule find#ChatPeople lists it
 * by: the signed-in user's plain direct room with one other user, reached on that user's radio only where a radio of
 * theirs follows it (their own `to <name>` or `follow`), its server radio is connected and it is not in its quiet time.
 * No follow is made for them: that would send this room to their radio and spend its airtime without their consent.
 * Refused: notFound (not a plain direct room of two of mine), notOnMesh (no radio of theirs that follows it or allows
 * radio to radio, or a user I may not reach: as for one with no radio), notFollowed (the message says how they can
 * follow it), notConnected, quiet. Out chatRoomId, followed.
 */
function openMeshWay(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to change your people')
  const room = blank(p.chatRoomId) ? null : one(ROOM, { chatRoomId: String(p.chatRoomId) })
  const members = room ? Array.from(find(MEMBER).condition('chatRoomId', room.chatRoomId).condition('leftDate', null).selectField('userId').list())
    .map((row) => row.userId).filter((id) => id) : []
  if (!room || room.roomTypeEnumId !== 'CrtDirect' || room.archivedDate || room.encrypted === 'Y' || members.length !== 2 || !members.includes(me)) {
    return refuse('notFound', 'That chat does not go on the mesh')
  }
  const other = members.find((id) => id !== me)
  const notOnMesh = () => refuse('notOnMesh', 'They cannot be reached on the mesh from this chat')
  // one I blocked, one an app keeps from me or who blocked me: no way here either
  if (one(BLOCK, { userId: me, blockedUserId: other })) return notOnMesh()
  const account = one(ACCOUNT, { userId: other })
  if (!reachableOf(me, [other], account ? { [other]: account } : {}).has(other)) return notOnMesh()
  const addresses = Array.from(find(CHAT_ADDRESS).condition('userId', other).condition('networkEnumId', 'in', Object.keys(MESH_NETWORKS))
    .condition('thruDate', null).selectField('chatAddressId,allowPeer').list())
  const followOf = {}
  if (addresses.length) {
    for (const row of find(FOLLOW).condition('chatAddressId', 'in', addresses.map((address) => address.chatAddressId)).condition('chatRoomId', room.chatRoomId)
      .condition('thruDate', null).selectField('chatAddressId,chatBridgeId,quietUntil').list()) followOf[row.chatAddressId] = row
  }
  const listed = addresses.filter((address) => listedRadio(address, followOf[address.chatAddressId]))
  if (!listed.length) return notOnMesh()
  const radios = connectedRadios()
  const now = toMillis(ec.user.nowTimestamp)
  const states = listed.map((address) => followState(followOf[address.chatAddressId] || null, radios, now))
  if (states.includes(null)) return { chatRoomId: room.chatRoomId, followed: true }
  const state = states.sort((a, b) => FOLLOW_RANK[a] - FOLLOW_RANK[b])[0]
  return refuse(state, MESH_REFUSALS[state])
}

const operations = { findPeople, mailPeople, mergePeople, separateAddress, renamePerson, resetPerson, openMeshWay }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown chat people operation ' + op)
  return operations[op](parameters || {}) || {}
}

;({ execute })
