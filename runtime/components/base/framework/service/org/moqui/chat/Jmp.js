// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// A JMP personal number's texts (org.moqui.chat.JmpServices; plans/archive/JMP-Chat.md J3, docs/interfaces/SMS.md#jmp). The
// adapter is crates/moqui-channels/src/jmp.rs: a JMP number's bridge is a ChatBridge of type CbtSms with adapter
// sms-jmp, one a number, whose configJson holds the number and JMP's gateway (cheogram.com). Its texts are XMPP
// messages between the number's JID on this server (+15551234567@<xmpp-server@domain>, which the person registers at
// JMP by "change jabber id") and the gateway, over the server's federation (xmpp-server@s2s-enabled).
//
// - ensureBotRoom: the room of the conversation with JMP's bot (the gateway itself), the bridge owner's.
// - getMine, connectMine, disconnectMine: the current user's own JMP numbers (Settings, Chat, JMP), the numbers routed
//   to them (PhoneNumber routeTypeEnumId PnrUser), unless chat@jmp-self-service is false.
// - A JMP number is a person's own (D-J6): never the system's text sender nor a room's text member (Voice.js, Sms.js
//   refuse jmpNoAutomation).

const BRIDGE = 'moqui.chat.ChatBridge'
const ROOM = 'moqui.chat.ChatRoom'
const MEMBER = 'moqui.chat.ChatRoomMember'
const MAPPING = 'moqui.chat.ChatRoomBridge'
const NUMBER = 'moqui.call.PhoneNumber'
const POLICY = 'moqui.call.VoicePolicy'
const ADAPTER = 'sms-jmp'
const GATEWAY = 'cheogram.com'
const BOT_ROOM = 'bot'

const find = (entity) => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()
const blank = (value) => value == null || String(value).trim() === ''
const L = (text) => ec.l10n.localize(text)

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
 * row lock: a private room its owner owns, mapped by externalRoomId "bot", whose messages go back to the gateway.
 * Out: chatRoomId, chatRoomBridgeId, created.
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
  if (room) return { chatRoomId: room.chatRoomId, chatRoomBridgeId: mapping.chatRoomBridgeId, created: false }
  const number = String(configOf(bridge).number || '')
  const roomName = ec.resource.expand(L('JMP ${number}'), '', { number }).slice(0, 255)
  room = ec.entity.makeValue(ROOM)
  room.setSequencedIdPrimary()
  room.setFields({ roomTypeEnumId: 'CrtPrivate', roomName, topic: L('Your JMP account: commands to JMP\'s bot and its answers'),
    visibilityEnumId: 'CrvMembers', createdByUserId: owner.userId, createdDate: now, lastEventSeq: 0, lastEventDate: now }, true, null, null)
  room.create()
  if (mapping) {
    mapping.setFields({ thruDate: now }, true, null, null)
    mapping.update()
  }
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
  return { chatRoomId: room.chatRoomId, chatRoomBridgeId: mapping.chatRoomBridgeId, created: true }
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
    const jmp = isJmp(bridge)
    // a number another bridge texts through, the system's sender or a rooms' text member is not offered
    const available = !bridge && number.phoneNumber !== systemNumber && number.roomTextsEnabled !== 'Y'
    return { phoneNumber: number.phoneNumber, jmp, available, chatBridgeId: jmp ? bridge.chatBridgeId : null,
      statusId: jmp ? bridge.statusId : null, jid: jidOf(number.phoneNumber) }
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
 * Connect the texts of the current user's number phoneNumber through JMP: makes its sms-jmp bridge (owned by them) and
 * sets the number's messagingBridgeId. Out: chatBridgeId and jid, the address to give JMP by "change jabber id".
 * Refused when chat@jmp-self-service is false (selfServiceOff), the number is not routed to them (notMine), texts
 * through another bridge (numberTaken), or is the system's text sender or a rooms' text member (jmpNoAutomation).
 */
function connectMine(p) {
  if (!selfService()) return refuse('selfServiceOff', 'Connecting a JMP number is turned off on this server: ask an administrator')
  const { number, me, refusal } = myNumber(p.phoneNumber)
  if (refusal) return refusal
  const jid = jidOf(number.phoneNumber)
  if (!jid) return refuse('xmppOff', 'XMPP is off on this server: a JMP number needs it')
  let bridge = blank(number.messagingBridgeId) ? null : one(BRIDGE, { chatBridgeId: number.messagingBridgeId })
  if (bridge && !isJmp(bridge)) return refuse('numberTaken', 'That number texts through another connector: ask an administrator')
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
    bridge.setFields({ ownerUserId: me, statusId: 'CbsNotConnected', lastStatusDate: now, lastErrorText: null, retryDate: null }, true, null, null)
    bridge.update()
  }
  ec.service.sync().name('org.moqui.chat.ChatServices.wake#BridgeDelivery').disableAuthz().call()
  return { chatBridgeId: bridge.chatBridgeId, jid }
}

/** Disconnect the JMP texts of the current user's number phoneNumber: its bridge is disabled and the number texts through none. */
function disconnectMine(p) {
  const { number, refusal } = myNumber(p.phoneNumber)
  if (refusal) return refusal
  const bridge = blank(number.messagingBridgeId) ? null : one(BRIDGE, { chatBridgeId: number.messagingBridgeId })
  if (!isJmp(bridge)) return { chatBridgeId: null }
  bridge.setFields({ statusId: 'CbsDisabled', lastStatusDate: ec.user.nowTimestamp, retryDate: null,
    lastErrorText: 'disconnected: Disconnected by its owner' }, true, null, null)
  bridge.update()
  number.set('messagingBridgeId', null)
  number.update()
  ec.service.sync().name('org.moqui.chat.ChatServices.wake#BridgeDelivery').disableAuthz().call()
  return { chatBridgeId: bridge.chatBridgeId }
}

/**
 * Internal (run#Command, J7): the SIP account a JMP command's result names (`reset sip account`) as the number's JMP
 * trunk: made or changed through Voice.js (profile JMP: UDP, plain RTP, registering, never emergency-capable), and the
 * number's trunk set to it. The server is host:port (JMP gives a Bandwidth host and its port).
 */
function applySipAccount(p) {
  const bridge = one(BRIDGE, { chatBridgeId: p.chatBridgeId })
  if (!isJmp(bridge)) return refuse('notJmp', 'Not a JMP bridge')
  const number = String(configOf(bridge).number || '')
  if (!one(NUMBER, { phoneNumber: number })) return refuse('noNumber', 'The JMP bridge\'s number is not one of this server\'s')
  const server = String(p.server || '').trim().replace(/^sips?:/i, '')
  const match = /^\[?([A-Za-z0-9.:-]+?)\]?(?::(\d{1,5}))?$/.exec(server)
  if (!match) return refuse('badServer', 'The SIP account\'s server is not a host and port')
  const out = ec.resource.script('component://framework/service/org/moqui/call/Voice.js').execute('storeJmpTrunk', {
    phoneNumber: number, host: match[1], port: match[2] ? Number(match[2]) : 5060, username: String(p.username || '').trim(),
    password: String(p.password || '') }) || {}
  return { voiceTrunkId: out.voiceTrunkId || null, reasonCode: out.reasonCode || null }
}

const operations = { ensureBotRoom, getMine, connectMine, disconnectMine, applySipAccount }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown JMP operation ' + op)
  // each operation checks who may do it itself (the current user's own number, or an internal caller)
  const authzWasDisabled = ec.artifactExecution.disableAuthz()
  try {
    return operations[op](parameters) || {}
  } finally {
    if (!authzWasDisabled) ec.artifactExecution.enableAuthz()
  }
}

;({ execute })
