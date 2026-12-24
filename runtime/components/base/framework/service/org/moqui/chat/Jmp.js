// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// A JMP personal number's texts (org.moqui.chat.JmpServices; plans/archive/JMP-Chat.md J3, docs/interfaces/SMS.md#jmp). The
// adapter is crates/moqui-channels/src/jmp.rs: a JMP number's bridge is a ChatBridge of type CbtSms with adapter
// sms-jmp, one a number, whose configJson holds the number and JMP's gateway (cheogram.com). Its texts are XMPP
// messages between the number's JID on this server (+15551234567@<xmpp-server@domain>, which the person registers at
// JMP by "change jabber id") and the gateway, over the server's federation (xmpp-server@s2s-enabled).
//
// A number whose JID is on another XMPP server (J6) is an sms-jmp-client bridge (crates/moqui-channels/src/jmp_client.rs):
// its configJson adds the account's jid and password (write-only here), and optionally host, port and directTls.
//
// - ensureBotRoom: the room of the conversation with JMP's bot (the gateway itself), the bridge owner's, with the client
//   adapter's catch-up cursor; storeSyncCursor keeps that cursor (plans/JMP-Chat2.md JC1).
// - getMine, connectMine, connectMineElsewhere, disconnectMine: the current user's own JMP numbers (Settings, Chat, JMP),
//   the numbers routed to them (PhoneNumber routeTypeEnumId PnrUser), unless chat@jmp-self-service is false.
// - numberPassed: a number that went from its person to another, texts through another bridge, or is no longer there: the
//   person's bridge ends with it.
// - A JMP number is a person's own (D-J6): never the system's text sender nor a room's text member (Voice.js, Sms.js
//   refuse jmpNoAutomation).

const BRIDGE = 'moqui.chat.ChatBridge'
const ROOM = 'moqui.chat.ChatRoom'
const MEMBER = 'moqui.chat.ChatRoomMember'
const MAPPING = 'moqui.chat.ChatRoomBridge'
const NUMBER = 'moqui.call.PhoneNumber'
const POLICY = 'moqui.call.VoicePolicy'
const ADAPTER = 'sms-jmp'
const CLIENT_ADAPTER = 'sms-jmp-client'
const GATEWAY = 'cheogram.com'
const BOT_ROOM = 'bot'

const find = (entity) => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()
const {blank} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const {disabledByAdmin, recentAuth} = ec.resource.script('component://framework/service/org/moqui/chat/PersonalBridge.js')
const L = (text) => ec.l10n.localize(text)

/** Whether execute's caller had authorization off (a job, a setup service), and answers for the change (PersonalBridge.js). */
let callerAuthzOff = false

function configOf(bridge) {
  try {
    const config = JSON.parse(String((bridge && bridge.configJson) || '{}'))
    return config && typeof config === 'object' ? config : {}
  } catch (err) {
    return {}
  }
}

function refuse(reasonCode, text) {
  ec.message.addError(L(text))
  return { reasonCode }
}

function isJmp(bridge) {
  return !!bridge && bridge.typeEnumId === 'CbtSms' && /^sms-jmp(-client)?$/.test(String(bridge.adapterName || ''))
}

/** Whether users may connect their own JMP number (chat@jmp-self-service, on unless false). */
function selfService() {
  return String(ec.factory.getConfValue('chat@jmp-self-service') || '').trim().toLowerCase() !== 'false'
}

const switchOn = (selector) => ['true', 'y', 'yes', 'on'].includes(String(ec.factory.getConfValue(selector) || '').trim().toLowerCase())

/** This server's XMPP domain, empty while XMPP is off (as the adapter reads it). */
function xmppDomain() {
  return switchOn('xmpp-server@enabled') ? String(ec.factory.getConfValue('xmpp-server@domain') || '').trim().toLowerCase() : ''
}

function federationOn() {
  return switchOn('xmpp-server@enabled') && switchOn('xmpp-server@s2s-enabled')
}

/** The JID a number registers at JMP ("change jabber id"), or null while XMPP is off. */
function jidOf(number) {
  const domain = xmppDomain()
  return domain ? number + '@' + domain : null
}

/** The bridge's owner: its ownerUserId, else the user its number is routed to. */
function ownerOf(bridge) {
  if (!blank(bridge.ownerUserId)) return bridge.ownerUserId
  const config = configOf(bridge)
  const number = blank(config.number) ? null : one(NUMBER, { phoneNumber: config.number })
  return number && number.routeTypeEnumId === 'PnrUser' ? number.routeId : null
}

/**
 * Internal (the adapter, for a message of JMP's bot): the bot room of a JMP bridge, found or made under the bridge's
 * row lock: a private room its owner owns, mapped by externalRoomId "bot", whose messages go back to the gateway. The
 * room of an owner before is mapped no longer: the next has one of their own.
 * Out: chatRoomId, chatRoomBridgeId, created, syncCursor (the client adapter's last archive id taken).
 */
function ensureBotRoom(p) {
  const bridge = find(BRIDGE).condition('chatBridgeId', p.chatBridgeId).forUpdate(true).one()
  if (!isJmp(bridge)) return refuse('unknownBridge', 'Not a JMP bridge')
  const ownerId = ownerOf(bridge)
  const owner = ownerId ? one('moqui.security.UserAccount', { userId: ownerId }) : null
  if (!owner) return refuse('noOwner', 'The JMP number is routed to no user')
  const now = ec.user.nowTimestamp
  let mapping = Array.from(find(MAPPING).condition('chatBridgeId', bridge.chatBridgeId).condition('externalRoomId', BOT_ROOM)
    .condition('thruDate', null).list())[0]
  let room = mapping ? one(ROOM, { chatRoomId: mapping.chatRoomId }) : null
  if (room && room.createdByUserId === owner.userId)
    return { chatRoomId: room.chatRoomId, chatRoomBridgeId: mapping.chatRoomBridgeId, created: false, syncCursor: mapping.syncCursor || null }
  const number = String(configOf(bridge).number || '')
  const roomName = ec.resource.expand(L('JMP ${number}'), '', { number }).slice(0, 255)
  room = ec.entity.makeValue(ROOM)
  room.setSequencedIdPrimary()
  room.setFields({ roomTypeEnumId: 'CrtPrivate', roomName, topic: L('Your JMP account: commands to JMP\'s bot and its answers'),
    visibilityEnumId: 'CrvMembers', lastEventSeq: 0, lastEventDate: now }, true, null, null)
  // An inbound worker creates the room on behalf of the bridge owner.
  room.set('createdByUserId', owner.userId)
  room.create()
  endBotRoom(bridge.chatBridgeId)
  mapping = ec.entity.makeValue(MAPPING)
  mapping.setSequencedIdPrimary()
  mapping.setFields({ chatRoomId: room.chatRoomId, chatBridgeId: bridge.chatBridgeId, externalRoomId: BOT_ROOM, externalRoomName: roomName,
    directionEnumId: 'CrbBoth', fromDate: now }, true, null, null)
  mapping.create()
  const actorOf = ec.service.sync().name('org.moqui.chat.ChatServices.get#LocalActors').parameter('userIdList', [owner.userId])
    .disableAuthz().call()?.actorMap || {}
  const row = ec.entity.makeValue(MEMBER)
  row.setFields({ chatRoomId: room.chatRoomId, chatActorId: actorOf[owner.userId], userId: owner.userId, roleEnumId: 'CmrOwner', joinedDate: now,
    lastReadEventSeq: 0, notificationLevelEnumId: 'CnlAll', isPinned: 'N', isMuted: 'N' }, true, null, null)
  row.create()
  ec.service.sync().name('org.moqui.chat.ChatServices.record#UserChange').parameter('changeList', [{ userIdList: [owner.userId],
    changeKind: 'membership', chatRoomId: room.chatRoomId, change: { member: true, roleEnumId: 'CmrOwner', action: 'joined' },
    pushMessage: { kind: 'room', action: 'joined', chatRoomId: room.chatRoomId } }]).disableAuthz().call()
  return { chatRoomId: room.chatRoomId, chatRoomBridgeId: mapping.chatRoomBridgeId, created: true, syncCursor: null }
}

/** The bot room of bridge chatBridgeId is its bot's no longer: what is written there goes nowhere, and it keeps its history. */
function endBotRoom(chatBridgeId) {
  const now = ec.user.nowTimestamp
  for (const mapping of Array.from(find(MAPPING).condition('chatBridgeId', chatBridgeId).condition('externalRoomId', BOT_ROOM).condition('thruDate', null).list())) {
    mapping.set('thruDate', now)
    mapping.update()
  }
}

/** The configuration of bridge without the password of its account elsewhere. */
function withoutPassword(bridge) {
  const config = configOf(bridge)
  delete config.password
  return config
}

/**
 * JMP bridge bridge texts for its number no longer: it is disabled, a client bridge's password is forgotten, its bot room
 * ends, and number (the row, when there is one) texts and calls through it no more.
 */
function endBridge(bridge, number, reason) {
  bridge.setFields({ statusId: 'CbsDisabled', lastStatusDate: ec.user.nowTimestamp, nextAttemptDate: null,
    configJson: JSON.stringify(withoutPassword(bridge)), lastError: 'disconnected: ' + reason }, true, null, null)
  bridge.update()
  endBotRoom(bridge.chatBridgeId)
  if (number && number.messagingBridgeId === bridge.chatBridgeId) {
    number.set('messagingBridgeId', null)
    if (number.callsByEnumId === 'PcbBridge') number.set('callsByEnumId', null)
    number.update()
  }
  ec.service.sync().name('org.moqui.chat.ChatServices.wake#BridgeDelivery').disableAuthz().call()
}

/**
 * Internal (Voice.js, in the caller's transaction, when a number is saved or deleted): number phoneNumber was routed to
 * user fromUserId (empty for none) and texted through bridge chatBridgeId. When it is that user's no longer, or texts
 * through that bridge no longer, a person's own JMP bridge ends with it (the account at JMP is theirs, so the number's
 * next person connects their own), and a bridge an administrator set up for no one goes on, its bot room ended so that the
 * next person has one of their own. Out: ended.
 */
function numberPassed(p) {
  if (blank(p.chatBridgeId)) return { ended: false }
  const number = p.deleted ? null : one(NUMBER, { phoneNumber: p.phoneNumber })
  const textsThrough = !!number && number.messagingBridgeId === p.chatBridgeId
  const theirs = !!number && number.routeTypeEnumId === 'PnrUser' && number.routeId === p.fromUserId
  if (textsThrough && (theirs || blank(p.fromUserId))) return { ended: false }
  const bridge = find(BRIDGE).condition('chatBridgeId', p.chatBridgeId).forUpdate(true).one()
  if (!isJmp(bridge)) return { ended: false }
  if (!blank(bridge.ownerUserId) && (!textsThrough || bridge.ownerUserId === p.fromUserId)) {
    endBridge(bridge, number, theirs ? 'The number texts through another bridge' : 'The number is no longer its owner\'s')
    return { ended: true }
  }
  if (blank(bridge.ownerUserId)) endBotRoom(bridge.chatBridgeId)
  return { ended: false }
}

/** Internal (the client adapter): keep syncCursor, the last archive id taken, on the bridge's bot room's mapping. */
function storeSyncCursor(p) {
  const room = ensureBotRoom(p)
  if (!room.chatRoomBridgeId) return room
  const mapping = find(MAPPING).condition('chatRoomBridgeId', room.chatRoomBridgeId).forUpdate(true).one()
  const cursor = blank(p.syncCursor) ? null : String(p.syncCursor).trim().slice(0, 255)
  if (mapping && mapping.syncCursor !== cursor) {
    mapping.set('syncCursor', cursor)
    mapping.update()
  }
  return { chatRoomBridgeId: room.chatRoomBridgeId }
}

/** The numbers routed to userId, oldest first. */
function numbersOf(userId) {
  return Array.from(find(NUMBER).condition('routeTypeEnumId', 'PnrUser').condition('routeId', userId).orderBy('phoneNumber').list())
}

/** The current user's numbers and which of them text through JMP (Settings, Chat). */
function getMine() {
  const me = ec.user.userId
  const enabled = selfService()
  const base = { enabled, federation: federationOn(), xmppDomain: xmppDomain() || null, gateway: GATEWAY, numberList: [] }
  if (!me) return base
  const policy = one(POLICY, { voicePolicyId: 'DEFAULT' })
  const systemNumber = policy ? policy.smsSystemNumber : null
  base.numberList = numbersOf(me).map((number) => {
    const bridge = blank(number.messagingBridgeId) ? null : one(BRIDGE, { chatBridgeId: number.messagingBridgeId })
    // one an administrator set up for somebody else is not theirs to see or change
    const jmp = isJmp(bridge) && (blank(bridge.ownerUserId) || bridge.ownerUserId === me)
    // a number another bridge texts through, the system's sender or a rooms' text member is not offered
    const available = !bridge && number.phoneNumber !== systemNumber && number.roomTextsEnabled !== 'Y'
    // a JID elsewhere (J6): the account it signs in to, and why it last failed; never its password
    const elsewhere = jmp && bridge.adapterName === CLIENT_ADAPTER
    return { phoneNumber: number.phoneNumber, jmp, available, chatBridgeId: jmp ? bridge.chatBridgeId : null,
      statusId: jmp ? bridge.statusId : null, jid: jidOf(number.phoneNumber), elsewhere,
      accountJid: elsewhere ? String(configOf(bridge).jid || '') || null : null,
      lastError: elsewhere && bridge.statusId !== 'CbsConnected' ? bridge.lastError || null : null }
  })
  return base
}

/** The current user's number phoneNumber, routed to them, or a refusal. */
function myNumber(phoneNumber) {
  const me = ec.user.userId
  if (!me) return { refusal: refuse('notSignedIn', 'Sign in first') }
  const number = blank(phoneNumber) ? null : find(NUMBER).condition('phoneNumber', String(phoneNumber).trim()).forUpdate(true).one()
  if (!number || number.routeTypeEnumId !== 'PnrUser' || number.routeId !== me)
    return { refusal: refuse('notMine', 'That number is not routed to you') }
  return { number, me }
}

/**
 * The JMP bridge the current user's number texts through, theirs to change: none when it texts through none, or a
 * refusal for another connector or one set up for somebody else (numberTaken), and one an administrator disabled
 * (disabledByAdmin).
 */
function myBridge(number, me) {
  const bridge = blank(number.messagingBridgeId) ? null : find(BRIDGE).condition('chatBridgeId', number.messagingBridgeId).forUpdate(true).one()
  if (bridge && (!isJmp(bridge) || (!blank(bridge.ownerUserId) && bridge.ownerUserId !== me)))
    return { refusal: refuse('numberTaken', 'That number texts through another connector: ask an administrator') }
  if (disabledByAdmin(bridge)) return { refusal: refuse('disabledByAdmin', 'An administrator turned your number\'s JMP connection off: ask them') }
  return { bridge }
}

/**
 * Connect the texts of the current user's number phoneNumber through JMP: makes its sms-jmp bridge (owned by them) and
 * sets the number's messagingBridgeId. Out: chatBridgeId and jid, the address to give JMP by "change jabber id".
 * Refused when chat@jmp-self-service is false (selfServiceOff), the number is not routed to them (notMine), texts
 * through another bridge (numberTaken) or one an administrator disabled (disabledByAdmin), or is the system's text sender
 * or a rooms' text member (jmpNoAutomation).
 */
function connectMine(p) {
  if (!selfService()) return refuse('selfServiceOff', 'Connecting a JMP number is turned off on this server: ask an administrator')
  const { number, me, refusal } = myNumber(p.phoneNumber)
  if (refusal) return refusal
  const jid = jidOf(number.phoneNumber)
  if (!jid) return refuse('xmppOff', 'XMPP is off on this server: a JMP number needs it')
  const mine = myBridge(number, me)
  if (mine.refusal) return mine.refusal
  let bridge = mine.bridge
  const policy = one(POLICY, { voicePolicyId: 'DEFAULT' })
  if ((policy && policy.smsSystemNumber === number.phoneNumber) || number.roomTextsEnabled === 'Y')
    return refuse('jmpNoAutomation', 'A JMP number is a person\'s own: not the system\'s text sender nor a room\'s text member')
  const now = ec.user.nowTimestamp
  if (!bridge) {
    bridge = ec.entity.makeValue(BRIDGE)
    bridge.setSequencedIdPrimary()
    bridge.setFields({ typeEnumId: 'CbtSms', adapterName: ADAPTER, ownerUserId: me,
      name: ec.resource.expand(L('JMP ${number}'), '', { number: number.phoneNumber }),
      configJson: JSON.stringify({ number: number.phoneNumber, gateway: GATEWAY }), statusId: 'CbsNotConnected', lastStatusDate: now,
      createdDate: now }, true, null, null)
    bridge.create()
    number.set('messagingBridgeId', bridge.chatBridgeId)
    number.update()
  } else {
    // a JID elsewhere before: federation now, its account forgotten
    bridge.setFields({ adapterName: ADAPTER, ownerUserId: me, configJson: JSON.stringify({ number: number.phoneNumber,
      gateway: String(configOf(bridge).gateway || GATEWAY) }), statusId: 'CbsNotConnected', lastStatusDate: now, lastError: null,
      nextAttemptDate: null }, true, null, null)
    bridge.update()
  }
  ec.service.sync().name('org.moqui.chat.ChatServices.wake#BridgeDelivery').disableAuthz().call()
  return { chatBridgeId: bridge.chatBridgeId, jid }
}

const JID = /^[^@\s/"&'<>:]{1,64}@[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?)+$/
const HOST = /^[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?)*$/

/**
 * Connect the texts of the current user's number phoneNumber through JMP at a JID the user keeps on another XMPP server
 * (J6): makes or changes its sms-jmp-client bridge, owned by them, which signs in to jid with password (an app password
 * where the server has them) and optionally host, port and directTls (else the domain's SRV records). The password is
 * kept only in the bridge's encrypted configJson and never shown again; empty keeps the one kept. Needs a sign-in in the
 * last five minutes (reauthRequired). Refused as connectMine (selfServiceOff, notMine, numberTaken, disabledByAdmin,
 * jmpNoAutomation), and badJid, badHost, passwordRequired.
 */
function connectMineElsewhere(p) {
  if (!selfService()) return refuse('selfServiceOff', 'Connecting a JMP number is turned off on this server: ask an administrator')
  const { number, me, refusal } = myNumber(p.phoneNumber)
  if (refusal) return refusal
  const jid = String(p.jid || '').trim().toLowerCase()
  if (jid.length > 320 || !JID.test(jid)) return refuse('badJid', 'A JID is name@server, as your XMPP app shows it')
  const host = String(p.host || '').trim().toLowerCase().replace(/\.$/, '')
  if (host && (host.length > 253 || !HOST.test(host))) return refuse('badHost', 'The server is a host name, or empty for the JID\'s own')
  const port = blank(p.port) ? null : Number(p.port)
  if (port != null && !(Number.isInteger(port) && port > 0 && port < 65536)) return refuse('badHost', 'The port is a number from 1 to 65535')
  const mine = myBridge(number, me)
  if (mine.refusal) return mine.refusal
  let bridge = mine.bridge
  const policy = one(POLICY, { voicePolicyId: 'DEFAULT' })
  if ((policy && policy.smsSystemNumber === number.phoneNumber) || number.roomTextsEnabled === 'Y')
    return refuse('jmpNoAutomation', 'A JMP number is a person\'s own: not the system\'s text sender nor a room\'s text member')
  const kept = bridge && bridge.adapterName === CLIENT_ADAPTER ? configOf(bridge) : {}
  const password = String(p.password || '')
  // a password is the account's: a new JID needs its own
  if (!password && (blank(kept.password) || String(kept.jid || '') !== jid)) return refuse('passwordRequired', 'Type the account\'s password (an app password where the server has them)')
  // where the number's texts go, which outlives a session left signed in: set only by one who signed in just now
  if (!recentAuth(callerAuthzOff)) return { reasonCode: 'reauthRequired' }
  const config = { number: number.phoneNumber, gateway: String(kept.gateway || GATEWAY), jid, password: password || kept.password }
  if (host) config.host = host
  if (host && port) config.port = port
  if (host && p.directTls === true) config.directTls = true
  const now = ec.user.nowTimestamp
  const name = ec.resource.expand(L('JMP ${number}'), '', { number: number.phoneNumber })
  if (!bridge) {
    bridge = ec.entity.makeValue(BRIDGE)
    bridge.setSequencedIdPrimary()
    bridge.setFields({ typeEnumId: 'CbtSms', adapterName: CLIENT_ADAPTER, ownerUserId: me, name, configJson: JSON.stringify(config),
      statusId: 'CbsNotConnected', lastStatusDate: now, createdDate: now }, true, null, null)
    bridge.create()
    number.set('messagingBridgeId', bridge.chatBridgeId)
    number.update()
  } else {
    bridge.setFields({ adapterName: CLIENT_ADAPTER, ownerUserId: me, configJson: JSON.stringify(config), statusId: 'CbsNotConnected',
      lastStatusDate: now, lastError: null, nextAttemptDate: null }, true, null, null)
    bridge.update()
  }
  ec.service.sync().name('org.moqui.chat.ChatServices.wake#BridgeDelivery').disableAuthz().call()
  return { chatBridgeId: bridge.chatBridgeId }
}

/**
 * Disconnect the JMP texts of the current user's number phoneNumber: its bridge is disabled (a client bridge's password
 * forgotten) and the number texts through none. One an administrator disabled stays the number's, without its password.
 */
function disconnectMine(p) {
  const { number, me, refusal } = myNumber(p.phoneNumber)
  if (refusal) return refusal
  const bridge = blank(number.messagingBridgeId) ? null : find(BRIDGE).condition('chatBridgeId', number.messagingBridgeId).forUpdate(true).one()
  if (!isJmp(bridge)) return { chatBridgeId: null }
  if (!blank(bridge.ownerUserId) && bridge.ownerUserId !== me) return refuse('numberTaken', 'That number texts through another connector: ask an administrator')
  if (disabledByAdmin(bridge)) {
    // the administrator's stop stays, and with it the number's bridge; the person's password goes
    bridge.set('configJson', JSON.stringify(withoutPassword(bridge)))
    bridge.update()
  } else {
    endBridge(bridge, number, 'Disconnected by its owner')
  }
  return { chatBridgeId: bridge.chatBridgeId }
}

/** Whether host is one of chat@jmp-sip-hosts, or a name under it. */
function sipHostAllowed(host) {
  const name = String(host || '').toLowerCase().replace(/\.$/, '')
  return String(ec.factory.getConfValue('chat@jmp-sip-hosts') || '').split(',').map((entry) => entry.trim().toLowerCase().replace(/^\./, ''))
    .some((entry) => entry && (name === entry || name.endsWith('.' + entry)))
}

/**
 * Internal (run#Command, J7): the SIP account a JMP command's result names (`reset sip account`) as the number's JMP
 * trunk: made or changed through Voice.js (profile JMP: UDP, plain RTP, registering, never emergency-capable), and the
 * number's trunk set to it. The server is host:port (JMP gives a Bandwidth host and its port). Only while the number is
 * still the bridge's and its owner's (notMine). Over a JID on another server the answer is as that server gives it, so the
 * host must be one of chat@jmp-sip-hosts or a name under it (badServer); over this server's federation the gateway is
 * authenticated, and any public host it names is taken.
 */
function applySipAccount(p) {
  const bridge = one(BRIDGE, { chatBridgeId: p.chatBridgeId })
  if (!isJmp(bridge)) return refuse('notJmp', 'Not a JMP bridge')
  const number = String(configOf(bridge).number || '')
  // held from here, as storeNumber holds it before the trunk: the route checked is the one the trunk is made for
  const row = find(NUMBER).condition('phoneNumber', number).forUpdate(true).one()
  if (!row) return refuse('noNumber', 'The JMP bridge\'s number is not one of this server\'s')
  if (row.messagingBridgeId !== bridge.chatBridgeId ||
      (!blank(bridge.ownerUserId) && !(row.routeTypeEnumId === 'PnrUser' && row.routeId === bridge.ownerUserId))) {
    return refuse('notMine', 'That number is not routed to you')
  }
  const server = String(p.server || '').trim().replace(/^sips?:/i, '')
  const match = /^\[?([A-Za-z0-9.:-]+?)\]?(?::(\d{1,5}))?$/.exec(server)
  if (!match) return refuse('badServer', 'The SIP account\'s server is not a host and port')
  if (bridge.adapterName === CLIENT_ADAPTER && !sipHostAllowed(match[1])) {
    return refuse('badServer', 'The SIP account is at a server this one does not know as JMP\'s: ask an administrator to add its trunk')
  }
  const out = ec.resource.script('component://framework/service/org/moqui/call/Voice.js').execute('storeJmpTrunk', {
    phoneNumber: number, host: match[1], port: match[2] ? Number(match[2]) : 5060, username: String(p.username || '').trim(),
    password: String(p.password || '') }) || {}
  return { voiceTrunkId: out.voiceTrunkId || null, reasonCode: out.reasonCode || null }
}

const operations = { ensureBotRoom, storeSyncCursor, getMine, connectMine, connectMineElsewhere, disconnectMine, numberPassed, applySipAccount }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown JMP operation ' + op)
  // each operation checks who may do it itself (the current user's own number, or an internal caller)
  const authzWasDisabled = ec.artifactExecution.disableAuthz()
  callerAuthzOff = authzWasDisabled
  try {
    return operations[op](parameters) || {}
  } finally {
    if (!authzWasDisabled) ec.artifactExecution.enableAuthz()
  }
}

;({ execute })
