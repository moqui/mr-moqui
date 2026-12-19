// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The iMessage bridge's services (org.moqui.chat.IMessageServices; plans/archive/Comms-Messaging2.md §5,
// docs/interfaces/iMessage.md). The adapter is crates/moqui-channels/src/bluebubbles, under the imessage build feature:
// it talks to BlueBubbles Server on the user's Mac and calls these internal operations with authorization off. An
// iMessage bridge (ChatBridge typeEnumId CbtIMessage, adapter bluebubbles) is one person's Apple ID: its configJson
// (encrypted) holds the Mac's serverUrl, its password, the webhook's secret and ownerUserId, the local user whose Apple ID
// it is, which the row keeps plain too (ChatBridge.ownerUserId).
//
// - ensureRoom: the room of one iMessage chat (a private room the owner owns), with its mapping and the chat's guid.
// - receiveTapback: one tapback, deduped by its own guid: another person's reaction (or its removal) through
//   ingest#Event, the owner's own as the owner's reaction unless it is our send's echo.
// - getMine, connectMine, disconnectMine: the current user's own iMessage bridge (Settings, Chat, iMessage), unless
//   chat@imessage-self-service is false or the build has no adapter. A user has at most one; the password is write-only.
// - checkBridge: store#Bridge's checks of an administrator's iMessage bridge.
//
// The adapter keeps a bridge's lastError as "code: text" (passwordRefused, connectFailed, oldServer, noPassword,
// notHttps, disconnected); getMine gives the text of the code in the user's language.

const BRIDGE = 'moqui.chat.ChatBridge'
const ROOM = 'moqui.chat.ChatRoom'
const MEMBER = 'moqui.chat.ChatRoomMember'
const MAPPING = 'moqui.chat.ChatRoomBridge'
const EXTERNAL = 'moqui.chat.ChatEventExternal'
const EVENT = 'moqui.chat.ChatEvent'
const ACTOR = 'moqui.chat.ChatActor'
const EXTERNAL_USER = 'moqui.chat.ChatExternalUser'
const ADAPTER = 'bluebubbles'
const TYPE = 'CbtIMessage'
const DEFAULT_MAX_ROOMS = 200
const GUID = /^[A-Za-z0-9_.-]{1,100}$/

const find = (entity) => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()
const {blank} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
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

/** Whether users may connect their own iMessage (chat@imessage-self-service, on unless false). */
function selfService() {
  return String(ec.factory.getConfValue('chat@imessage-self-service') || '').trim().toLowerCase() !== 'false'
}

/** Whether this build has the adapter (the imessage feature). */
function available() {
  const out = ec.service.sync().name('org.moqui.chat.ChatServices.get#BridgeCapabilities').parameter('adapterNameList', [ADAPTER])
    .disableAuthz().call() || {}
  return !!(out.adapterMap && out.adapterMap[ADAPTER] === true)
}

/** The iMessage bridges whose owner is userId (by the row's plain ownerUserId), oldest first. */
function bridgesOf(userId) {
  if (blank(userId)) return []
  return Array.from(find(BRIDGE).condition('typeEnumId', TYPE).condition('ownerUserId', userId).orderBy('createdDate').list())
}

/** The host of an http or https address, in lower case and without brackets; null for another. */
function hostOf(url) {
  const found = /^https?:\/\/(?:[^@\/?#]*@)?(\[[^\]]+\]|[^\/:?#]+)/i.exec(String(url || '').trim())
  return found ? found[1].replace(/^\[|\]$/g, '').toLowerCase() : null
}

/**
 * The origin of an http or https address, as a password kept for it may be sent to again: its scheme, host (lower case)
 * and port (the scheme's default when none is written); null for another.
 */
function originOf(url) {
  const found = /^(https?):\/\/(?:[^@\/?#]*@)?(\[[^\]]+\]|[^\/:?#]+)(?::(\d+))?/i.exec(String(url || '').trim())
  if (!found) return null
  const scheme = found[1].toLowerCase()
  return scheme + '://' + found[2].toLowerCase() + ':' + (found[3] ? String(Number(found[3])) : (scheme === 'https' ? '443' : '80'))
}

/** A secret kept for a bridge, reused only for the same Mac (the same origin); never sent to another address. */
function keptFor(kept, serverUrl, key) {
  const same = !blank(kept.serverUrl) && originOf(kept.serverUrl) !== null && originOf(kept.serverUrl) === originOf(serverUrl)
  return same && !blank(kept[key]) ? String(kept[key]) : null
}

/**
 * Whether the caller signed in or confirmed who they are in the last five minutes (require#RecentAuth, with authorization
 * on: refused, it adds its error and the X-Moqui-Reauth header, so the page asks the user to confirm and sends again). A
 * caller that disabled authorization itself (a job, an internal call) answers for the action and passes.
 */
let callerAuthzOff = false
function recentAuth() {
  if (callerAuthzOff) return true
  ec.artifactExecution.enableAuthz()
  try {
    return (ec.service.sync().name('org.moqui.sso.RecentAuthServices.require#RecentAuth').call() || {}).recent === true
  } finally {
    ec.artifactExecution.disableAuthz()
  }
}

/** Whether host is a private or loopback address written out (never link-local or a cloud's metadata). */
function privateLiteral(host) {
  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host || '')
  if (v4) {
    const a = Number(v4[1]), b = Number(v4[2])
    return a === 10 || a === 127 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 100 && b >= 64 && b <= 127)
  }
  return host === '::1' || /^f[cd][0-9a-f]{2}:/.test(host || '')
}

/** Whether host names this machine or the local network (a private address written out, localhost, a .local name). */
function localHost(host) {
  return privateLiteral(host) || host === 'localhost' || /\.(local|localhost|lan|home\.arpa|internal)$/.test(host || '')
    || /^169\.254\./.test(host || '') || /^fe80:/.test(host || '')
}

/** A key without its variation selectors and skin tones: two forms of one emoji compare equal. */
function bareKey(key) {
  return String(key || '').replace(/[︎️]/g, '').replace(/\uD83C[\uDFFB-\uDFFF]/g, '')
}

/**
 * Internal (the adapter): the room of an iMessage chat of a bridge, found or made under the bridge's row lock, with its
 * mapping (externalRoomId dm:<address> or g:<chat identifier>). The bridge's owner owns a new room and is its one local
 * member. chatGuid, the chat's full guid on the Mac, is the mapping's externalThreadId. A new name from the Mac renames
 * the room while it still has the Mac's last one. Past the bridge's maxRooms (200) nothing is made: reasonCode roomLimit,
 * with no error. Out: chatRoomId, chatRoomBridgeId, created.
 */
function ensureRoom(p) {
  const chatBridgeId = p.chatBridgeId
  const externalRoomId = String(p.externalRoomId || '')
  if (!/^(dm|g):[A-Za-z0-9_+.@-]{1,200}$/.test(externalRoomId)) return refuse('badRoom', 'An iMessage room is a person or a group')
  const bridge = find(BRIDGE).condition('chatBridgeId', chatBridgeId).forUpdate(true).one()
  if (!bridge || bridge.typeEnumId !== TYPE) return refuse('unknownBridge', 'Not an iMessage bridge')
  const config = configOf(bridge)
  const ownerId = bridge.ownerUserId || config.ownerUserId
  const owner = ownerId ? one('moqui.security.UserAccount', { userId: ownerId }) : null
  if (!owner) return refuse('noOwner', 'The iMessage bridge has no owner')
  const kind = p.kind === 'group' ? 'group' : 'direct'
  const roomName = (String(p.name || '').trim() || (kind === 'direct' ? externalRoomId.slice(3) : L('iMessage group'))).slice(0, 255)
  const chatGuid = blank(p.chatGuid) ? null : String(p.chatGuid).slice(0, 255)
  const now = ec.user.nowTimestamp
  let mapping = Array.from(find(MAPPING).condition('chatBridgeId', chatBridgeId).condition('externalRoomId', externalRoomId)
    .condition('thruDate', null).list())[0]
  let room = mapping ? one(ROOM, { chatRoomId: mapping.chatRoomId }) : null
  let created = false
  if (room) {
    // the Mac's new name, unless the owner named the room
    if (roomName !== mapping.externalRoomName && room.roomName === mapping.externalRoomName) {
      room.set('roomName', roomName)
      room.update()
    }
    const fields = {}
    if (roomName !== mapping.externalRoomName) fields.externalRoomName = roomName
    if (chatGuid && chatGuid !== mapping.externalThreadId) fields.externalThreadId = chatGuid
    if (Object.keys(fields).length) {
      mapping.setFields(fields, true, null, null)
      mapping.update()
    }
  } else {
    const maxRooms = Number(config.maxRooms) > 0 ? Math.floor(Number(config.maxRooms)) : DEFAULT_MAX_ROOMS
    const count = find(MAPPING).condition('chatBridgeId', chatBridgeId).condition('thruDate', null).count()
    if (count >= maxRooms) return { reasonCode: 'roomLimit' }
    room = ec.entity.makeValue(ROOM)
    room.setSequencedIdPrimary()
    room.setFields({ roomTypeEnumId: 'CrtPrivate', roomName, topic: kind === 'direct' ? L('iMessage') : L('iMessage group'),
      visibilityEnumId: 'CrvMembers', lastEventSeq: 0, lastEventDate: now }, true, null, null)
    // An inbound worker creates the room on behalf of the bridge owner.
    room.set('createdByUserId', owner.userId)
    room.create()
    // a mapping whose room is gone ends, and the chat gets a new room
    if (mapping) {
      mapping.setFields({ thruDate: now }, true, null, null)
      mapping.update()
    }
    mapping = ec.entity.makeValue(MAPPING)
    mapping.setSequencedIdPrimary()
    mapping.setFields({ chatRoomId: room.chatRoomId, chatBridgeId, externalRoomId, externalRoomName: roomName, externalThreadId: chatGuid,
      directionEnumId: 'CrbBoth', fromDate: now }, true, null, null)
    mapping.create()
    created = true
  }
  const member = one(MEMBER, { chatRoomId: room.chatRoomId, userId: owner.userId })
  if (!member && created) {
    const actorOf = ec.service.sync().name('org.moqui.chat.ChatServices.get#LocalActors').parameter('userIdList', [owner.userId])
      .disableAuthz().call()?.actorMap || {}
    const row = ec.entity.makeValue(MEMBER)
    row.setFields({ chatRoomId: room.chatRoomId, chatActorId: actorOf[owner.userId], userId: owner.userId, roleEnumId: 'CmrOwner', joinedDate: now,
      lastReadEventSeq: 0, notificationLevelEnumId: 'CnlAll', isPinned: 'N', isMuted: 'N' }, true, null, null)
    row.create()
    ec.service.sync().name('org.moqui.chat.ChatServices.record#UserChange').parameter('changeList', [{ userIdList: [owner.userId],
      changeKind: 'membership', chatRoomId: room.chatRoomId, change: { member: true, roleEnumId: 'CmrOwner', action: 'joined' },
      pushMessage: { kind: 'room', action: 'joined', chatRoomId: room.chatRoomId } }]).disableAuthz().call()
  }
  return { chatRoomId: room.chatRoomId, chatRoomBridgeId: mapping.chatRoomBridgeId, created }
}

/**
 * Internal (the adapter, inside its transport mark): one tapback, deduped by its own guid (a ChatEventExternal row of the
 * bridge, kept whatever became of it, so the hourly recheck changes nothing). Another person's (externalUserId): an add is
 * their reaction through ingest#Event, a removal the redaction of their latest reaction of that key on the message. The
 * owner's (fromMe, from their iPhone or our own send echoed): an add is left when the owner already has that key on the
 * message here, a removal when they have none; else the owner's own reaction, or its removal, from the bridge (not sent
 * back). Out: outcome (sent, left, duplicate, unknownMessage).
 */
function receiveTapback(p) {
  const chatBridgeId = p.chatBridgeId
  const externalRoomId = String(p.externalRoomId || '')
  const tapbackGuid = String(p.tapbackGuid || '')
  const targetGuid = String(p.targetGuid || '')
  const key = String(p.key || '').trim()
  if (!GUID.test(tapbackGuid) || !GUID.test(targetGuid) || blank(key) || Array.from(key).length > 32) return { outcome: 'unknownMessage' }
  if (one(EXTERNAL, { chatBridgeId, externalRoomId, externalEventId: tapbackGuid })) return { outcome: 'duplicate' }
  const target = one(EXTERNAL, { chatBridgeId, externalRoomId, externalEventId: targetGuid })
  if (!target || target.eventSeq == null) return { outcome: 'unknownMessage' }
  const add = p.add !== false
  const originDate = p.originDate != null && !Number.isNaN(Number(p.originDate)) ? new Date(Number(p.originDate)) : ec.user.nowTimestamp
  // the tapback kept, so it is not worked twice
  const keep = (eventSeq) => {
    const row = ec.entity.makeValue(EXTERNAL)
    row.setSequencedIdPrimary()
    row.setFields({ chatRoomId: target.chatRoomId, eventSeq: eventSeq == null ? null : Number(eventSeq), chatBridgeId,
      chatRoomBridgeId: target.chatRoomBridgeId, externalRoomId, externalEventId: tapbackGuid, originEnumId: 'CeoInbound', originDate,
      createdDate: ec.user.nowTimestamp }, true, null, null)
    row.create()
  }
  const keyOf = (row) => { try { return JSON.parse(row.contentJson || '{}').key } catch (err) { return null } }
  const bare = bareKey(key)
  const reactions = Array.from(find(EVENT).condition('chatRoomId', target.chatRoomId).condition('eventTypeEnumId', 'CetReaction')
    .condition('relatesToEventSeq', Number(target.eventSeq)).condition('redactedDate', null).orderBy('eventSeq').list())
    .filter((row) => bareKey(keyOf(row)) === bare)
  if (p.fromMe === true) {
    const bridge = one(BRIDGE, { chatBridgeId })
    const owner = (bridge && bridge.ownerUserId) || configOf(bridge).ownerUserId
    const mine = reactions.filter((row) => owner && row.senderUserId === owner)
    // our own send's echo (the owner has it here already), or a removal of one the owner does not have
    if (!owner || (add && mine.length) || (!add && !mine.length)) {
      keep(null)
      return { outcome: 'left' }
    }
    // as the owner, from the bridge (ownerEcho): not sent back to it
    const account = one('moqui.security.UserAccount', { userId: owner })
    if (!account) {
      keep(null)
      return { outcome: 'left' }
    }
    const wasUser = ec.user.username
    let out = {}
    try {
      ec.user.internalLoginUser(account.username)
      out = ec.service.sync().name('org.moqui.chat.ChatServices.react#Message').parameters({ chatRoomId: target.chatRoomId,
        eventSeq: Number(target.eventSeq), key: add ? key : keyOf(mine[mine.length - 1]), mode: add ? 'add' : 'remove', ownerEcho: true,
        sourceChatBridgeId: chatBridgeId }).disableAuthz().call() || {}
    } finally {
      if (ec.user.username !== wasUser) {
        // the owner's own sessions go on (logoutLocal)
        ec.user.logoutLocal()
        if (wasUser) ec.user.internalLoginUser(wasUser)
      }
    }
    if (ec.message.hasError()) return { outcome: 'left' }
    keep(out.reactionEventSeq)
    return { outcome: 'sent' }
  }
  const externalUserId = String(p.externalUserId || '').trim()
  if (blank(externalUserId)) return { outcome: 'unknownMessage' }
  let item
  if (add) {
    item = { itemId: 'tapback', type: 'reaction', externalRoomId, externalEventId: tapbackGuid, externalUserId, displayName: externalUserId,
      relatesToExternalEventId: targetGuid, key, originDate: p.originDate != null ? Number(p.originDate) : null }
  } else {
    // their latest reaction of that key on the message
    const person = Array.from(find(EXTERNAL_USER).condition('chatBridgeId', chatBridgeId).condition('externalUserId', externalUserId).list())[0]
    const actor = person ? Array.from(find(ACTOR).condition('chatExternalUserId', person.chatExternalUserId).list())[0] : null
    const theirs = actor ? reactions.filter((row) => row.senderActorId === actor.chatActorId).pop() : null
    const mapped = theirs ? Array.from(find(EXTERNAL).condition('chatBridgeId', chatBridgeId).condition('chatRoomId', theirs.chatRoomId)
      .condition('eventSeq', Number(theirs.eventSeq)).list())[0] : null
    if (!mapped) {
      keep(null)
      return { outcome: 'left' }
    }
    item = { itemId: 'untapback', type: 'redaction', externalRoomId, externalEventId: tapbackGuid, externalUserId,
      relatesToExternalEventId: mapped.externalEventId }
  }
  ec.service.sync().name('org.moqui.chat.ChatBridgeServices.ingest#Event').parameters({ chatBridgeId, transactionId: ('bb:' + tapbackGuid).slice(0, 128),
    transportVerified: true, itemList: [item] }).disableAuthz().call()
  return { outcome: 'sent' }
}

/** The words of a bridge's status code (its lastError "code: text"), in the user's language; null for none. */
function errorTextOf(lastError) {
  if (blank(lastError)) return null
  const code = String(lastError).split(':')[0].trim()
  const texts = {
    passwordRefused: 'Your Mac\'s BlueBubbles Server refused the password: enter it again.',
    connectFailed: 'Your Mac could not be reached. The bridge tries again on its own; check that the Mac is on and BlueBubbles Server runs.',
    oldServer: 'Your Mac\'s BlueBubbles Server is too old: update it to 1.9.10 or later.',
    noPassword: 'Enter your BlueBubbles Server\'s password to connect.',
    notHttps: 'The Mac\'s address is not https.',
    roomLimit: 'The room limit is reached: new chats are not brought in.',
    disconnected: 'Disconnected by you. Your iMessage rooms keep their history and no longer sync.',
  }
  return texts[code] ? L(texts[code]) : String(lastError)
}

/** One line of the Mac's health, as the adapter last read it: its server, macOS, the Private API, the Apple ID and the webhook. */
function healthTextOf(health, syncMinutes) {
  if (!health || typeof health !== 'object' || !health.serverVersion) return ''
  const parts = [ec.resource.expand(L('BlueBubbles ${version} on macOS ${os}'), '', { version: health.serverVersion, os: health.osVersion || '?' }),
    health.privateApi && health.helperConnected ? L('Private API on') : L('Private API off: tapbacks, edits, unsend and typing need it')]
  if (health.imessageAddress) parts.push(ec.resource.expand(L('iMessage as ${address}'), '', { address: health.imessageAddress }))
  if (health.webhook && health.webhook.on === false) parts.push(ec.resource.expand(L('No webhook: new messages come every ${minutes} minutes'), '',
    { minutes: syncMinutes || 5 }))
  if (health.checkedDate) parts.push(ec.resource.expand(L('checked ${when}'), '', { when: ec.l10n.format(new Date(Number(health.checkedDate)), 'MMM d, h:mm a') }))
  return parts.join(' · ')
}

/** What the current user's own iMessage bridge shows (Settings, Chat): the bridge's status and the Mac's health, never the password. */
function getMine() {
  const me = ec.user.userId
  const enabled = selfService()
  const built = available()
  if (!me) return { available: built, enabled, connected: false, hasBridge: false }
  const bridge = bridgesOf(me)[0]
  if (!bridge) return { available: built, enabled, connected: false, hasBridge: false }
  const config = configOf(bridge)
  const roomCount = find(MAPPING).condition('chatBridgeId', bridge.chatBridgeId).condition('thruDate', null).count()
  const connected = bridge.statusId === 'CbsConnected'
  const statusText = connected ? ec.resource.expand(L('Connected, ${count} rooms.'), '', { count: roomCount })
    : bridge.statusId === 'CbsDisabled' ? L('Disconnected') : L('Not connected')
  const code = blank(bridge.lastError) ? null : String(bridge.lastError).split(':')[0].trim()
  let health = null
  try { health = bridge.healthJson ? JSON.parse(String(bridge.healthJson)) : null } catch (err) { health = null }
  return { available: built, enabled, hasBridge: true, chatBridgeId: bridge.chatBridgeId, statusId: bridge.statusId, statusText, connected,
    serverUrl: config.serverUrl || null, hasPassword: !blank(config.password), roomCount, errorCode: code,
    errorText: connected ? null : errorTextOf(bridge.lastError), health, healthText: bridge.statusId === 'CbsDisabled' ? '' : healthTextOf(health, config.syncMinutes) }
}

/** The Mac's answer to check#Server (Rust, the imessage feature): {ok, reason}; a build without it is not ok. */
function checkServer(serverUrl, password, lanHttp) {
  ec.message.pushErrors()
  try {
    const out = ec.service.sync().name('org.moqui.chat.IMessageServices.check#Server').parameters({ serverUrl, password, lanHttp: !!lanHttp })
      .disableAuthz().call() || {}
    if (ec.message.hasError()) return { ok: false, reason: 'notAvailable: ' + ec.message.errorsString }
    return out
  } catch (err) {
    return { ok: false, reason: 'notAvailable: ' + (err && err.message ? err.message : err) }
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

/**
 * Connect the current user's own iMessage (Settings, Chat, iMessage): their Mac's BlueBubbles Server at serverUrl (https,
 * public) with its password, checked first. Makes their iMessage bridge, or replaces its address and password; an empty
 * password keeps the one kept only for the same Mac (scheme, host and port), so a kept password never goes to a new
 * address. Needs a sign-in in the last five minutes (reauthRequired). Refused without the adapter (notAvailable), when
 * chat@imessage-self-service is false (selfServiceOff), for a private or plain-http address (an administrator adds a Mac
 * on this server's network), and with the Mac's answer when it refuses.
 */
function connectMine(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in first')
  if (!available()) return refuse('notAvailable', 'This server\'s build has no iMessage adapter')
  if (!selfService()) return refuse('selfServiceOff', 'Connecting iMessage is turned off on this server: ask an administrator')
  const serverUrl = String(p.serverUrl || '').trim().replace(/\/+$/, '')
  const host = hostOf(serverUrl)
  if (!host) return refuse('badUrl', 'Enter your BlueBubbles Server\'s address, as it shows it (https://...)')
  if (localHost(host)) return refuse('privateAddress', 'Ask an administrator to add a Mac on this server\'s network')
  if (!/^https:\/\//i.test(serverUrl)) return refuse('notHttps', 'The address must be https: the password goes with every request')
  // one iMessage bridge per user: two first connects at once make one (the user's row lock)
  find('moqui.security.UserAccount').condition('userId', me).selectField('userId').forUpdate(true).one()
  let bridge = bridgesOf(me)[0]
  const kept = bridge ? configOf(bridge) : {}
  // the kept password goes only to the Mac it was given for: a new address needs it typed again
  const password = String(p.password || '').trim() || keptFor(kept, serverUrl, 'password') || ''
  if (!password) return refuse('passwordRequired', 'Enter your BlueBubbles Server\'s password')
  // a password that reads every message of the Apple ID: set only by one who signed in just now
  if (!recentAuth()) return { reasonCode: 'reauthRequired' }
  const check = checkServer(serverUrl, password, false)
  if (check.ok !== true) {
    const reason = String(check.reason || '')
    if (reason.startsWith('privateAddress')) return refuse('privateAddress', 'Ask an administrator to add a Mac on this server\'s network')
    ec.message.addError(L('Your Mac did not answer as BlueBubbles Server') + (reason ? ': ' + reason.replace(/^[A-Za-z]+:\s*/, '') : ''))
    return { reasonCode: 'serverRefused' }
  }
  const now = ec.user.nowTimestamp
  // a new Mac gets a new webhook secret: the old one is not given to another address
  const config = Object.assign({}, kept, { serverUrl, password, ownerUserId: me,
    webhookSecret: keptFor(kept, serverUrl, 'webhookSecret') || ec.user.randomString(43) })
  // a user's own Mac is never on the server's network
  delete config.lanHttp
  delete config.allowInternalAddresses
  if (!bridge) {
    const account = one('moqui.security.UserAccount', { userId: me })
    bridge = ec.entity.makeValue(BRIDGE)
    bridge.setSequencedIdPrimary()
    bridge.setFields({ typeEnumId: TYPE, adapterName: ADAPTER, ownerUserId: me,
      name: ec.resource.expand(L('iMessage of ${name}'), '', { name: (account && (account.userFullName || account.username)) || me }),
      configJson: JSON.stringify(config), statusId: 'CbsNotConnected', lastStatusDate: now, createdDate: now }, true, null, null)
    bridge.create()
  } else {
    bridge.setFields({ configJson: JSON.stringify(config), adapterName: ADAPTER, ownerUserId: me, statusId: 'CbsNotConnected', lastStatusDate: now,
      lastError: null, nextAttemptDate: null }, true, null, null)
    bridge.update()
  }
  ec.service.sync().name('org.moqui.chat.ChatServices.wake#BridgeDelivery').disableAuthz().call()
  return { chatBridgeId: bridge.chatBridgeId }
}

/**
 * Disconnect the current user's own iMessage: the bridge is disabled (its catch-up and webhook stop), its password is
 * forgotten, and its rooms keep their history and stop syncing. Connecting again needs the password.
 */
function disconnectMine() {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in first')
  const bridge = bridgesOf(me)[0]
  if (!bridge) return { chatBridgeId: null }
  const config = configOf(bridge)
  delete config.password
  bridge.setFields({ configJson: JSON.stringify(config), statusId: 'CbsDisabled', lastStatusDate: ec.user.nowTimestamp, nextAttemptDate: null,
    lastError: 'disconnected: Disconnected by its owner: the rooms keep their history and no longer sync with iMessage' }, true, null, null)
  bridge.update()
  ec.service.sync().name('org.moqui.chat.ChatServices.wake#BridgeDelivery').disableAuthz().call()
  return { chatBridgeId: bridge.chatBridgeId }
}

/**
 * Internal (store#Bridge, an administrator's change of an iMessage bridge): refusal text for a configuration that is not
 * an iMessage bridge's, else no reasonCode: the adapter bluebubbles, a serverUrl that is https (or, with lanHttp, http
 * to a private address written out), a password and an owner who is a user, the owner unchanged while the bridge has
 * rooms (ownerFixed), no other iMessage bridge of that owner (oneBridge), and with checkServer the Mac's answer. Out also
 * ownerUserId (kept plain on the row), adapterName, and configJson with its webhookSecret.
 */
function checkBridge(p) {
  if (!blank(p.adapterName) && p.adapterName !== ADAPTER) return { reasonCode: 'badAdapter', message: L('An iMessage bridge\'s adapter is bluebubbles') }
  let config = {}
  try { config = JSON.parse(String(p.configJson || '{}')) || {} } catch (err) { config = {} }
  const before = blank(p.chatBridgeId) ? null : one(BRIDGE, { chatBridgeId: p.chatBridgeId })
  const kept = before ? configOf(before) : {}
  const serverUrl = String(config.serverUrl || '').trim()
  const host = hostOf(serverUrl)
  if (!host) return { reasonCode: 'badUrl', message: L('An iMessage bridge needs serverUrl, its Mac\'s BlueBubbles Server (https://...)') }
  const lanHttp = config.lanHttp === true || config.lanHttp === 'true'
  if (!/^https:\/\//i.test(serverUrl) && !(lanHttp && privateLiteral(host))) {
    return { reasonCode: 'notHttps', message: L(lanHttp ? 'With lanHttp, http goes only to the Mac\'s private address written out (192.168.1.20): use https for any other'
      : 'An iMessage bridge\'s serverUrl is https: the password goes with every request (http only to a private address, with lanHttp)') }
  }
  if (blank(config.password)) return { reasonCode: 'passwordRequired', message: L('An iMessage bridge needs the password of its BlueBubbles Server') }
  if (blank(config.ownerUserId) || !one('moqui.security.UserAccount', { userId: config.ownerUserId }))
    return { reasonCode: 'noOwner', message: L('An iMessage bridge needs ownerUserId, the user whose Apple ID it is') }
  if (before) {
    const beforeOwner = before.ownerUserId || kept.ownerUserId
    const rooms = find(MAPPING).condition('chatBridgeId', p.chatBridgeId).count()
    if (rooms && beforeOwner && beforeOwner !== config.ownerUserId)
      return { reasonCode: 'ownerFixed', message: L('An iMessage bridge with rooms keeps its owner') }
  }
  if (bridgesOf(config.ownerUserId).some((bridge) => bridge.chatBridgeId !== p.chatBridgeId))
    return { reasonCode: 'oneBridge', message: L('That user has an iMessage bridge already') }
  if (p.checkServer !== false) {
    const check = checkServer(serverUrl, String(config.password), lanHttp)
    if (check.ok !== true) {
      const reason = String(check.reason || '')
      if (reason.startsWith('notAvailable')) return { reasonCode: 'notAvailable', message: L('This server\'s build has no iMessage adapter') }
      return { reasonCode: 'serverRefused', message: L('The Mac did not answer as BlueBubbles Server') + (reason ? ': ' + reason : '') }
    }
  }
  // the kept secret only for the same Mac: a new address gets a new one
  config.webhookSecret = blank(config.webhookSecret) ? (keptFor(kept, serverUrl, 'webhookSecret') || ec.user.randomString(43)) : String(config.webhookSecret)
  return { reasonCode: null, message: null, ownerUserId: config.ownerUserId, adapterName: ADAPTER, configJson: JSON.stringify(config) }
}

const operations = { ensureRoom, receiveTapback, getMine, connectMine, disconnectMine, checkBridge }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown iMessage operation ' + op)
  // each operation checks who may do it itself (the current user's own bridge, or an internal caller); its rows are
  // written with authorization off, and it is back on after, however the operation ends
  const authzWasDisabled = ec.artifactExecution.disableAuthz()
  callerAuthzOff = authzWasDisabled
  try {
    return operations[op](parameters) || {}
  } finally {
    if (!authzWasDisabled) ec.artifactExecution.enableAuthz()
  }
}

;({ execute })
