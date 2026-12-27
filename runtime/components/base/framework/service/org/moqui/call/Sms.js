// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// SMS and MMS (plans/archive/Comms-Framework.md §5.6, §5.4 "One conversation per outside number", C4-SMS): the services of
// org.moqui.call.SmsServices and org.moqui.SmsServices.send#SmsMessage. A number's texts go through its messagingBridgeId
// (a ChatBridge whose adapter is its SMS provider's, crates/moqui-channels) and land in the number pair's external room:
// one ChatRoom (CrtExternal) for our number and their number, mapped to the bridge by a ChatRoomBridge whose externalRoomId
// is "ours/theirs". Its members are the users our number reaches: the user it routes to, a ring group's members, and the
// users granted it as a caller ID (Voice.js grantsOf). Calls and voicemail of the pair link to the same room (Calls.js
// startPhone with chatRoomId, Voicemail.js store).
//
// Sending. A text a user writes in the room goes out through the chat delivery layer; the adapter asks check#SmsSend before
// the provider: the sender must be granted our number, international and premium destinations must be enabled for the
// deployment and the user (VoicePolicy, VoiceUserSetting, as for calls), the person must not have opted out (STOP), and the
// day's limits (VoicePolicy smsMaxPerUserPerDay and smsMaxPerDay, counted in BucketCounter) must allow it. The system's own
// texts (a sign-in code, send#SmsMessage) go from VoicePolicy.smsSystemNumber straight to the provider (send#BridgeDirect)
// with the same checks, and are kept in no room; they have a daily budget of their own (smsSystemMaxPerDay, counted apart
// from the users' texts), so users cannot use up what sign-in codes need. A promotional text needs a yes from an
// sms-consent provider (an app's, or one a component registers in its conf, as Mantle does for its consent records,
// asked for the system too); with none it is refused. It counts against its number's day of promotional texts
// (smsMaxPromotionalPerNumber, promo:<number>), and a campaign's, sent with no user, not against the system's budget. A
// notice sent with no user from another number than the system's counts for that number too, apart (notice:<number>).

const VOICE = 'component://framework/service/org/moqui/call/Voice.js'
const CHAT_BLOCKS = 'component://framework/service/org/moqui/chat/ChatBlocks.js'
const SMS_ROOM = 'component://framework/service/org/moqui/call/SmsRoom.js'
const NUMBER = 'moqui.call.PhoneNumber'
const GRANT = 'moqui.call.PhoneNumberUser'
const OPT_OUT = 'moqui.call.SmsOptOut'
const countersApi = ec.resource.script('component://framework/service/org/moqui/BucketCounter.js')
const POLICY = 'moqui.call.VoicePolicy'
const SETTING = 'moqui.call.VoiceUserSetting'
const ROOM = 'moqui.chat.ChatRoom'
const MEMBER = 'moqui.chat.ChatRoomMember'
const MAPPING = 'moqui.chat.ChatRoomBridge'
const BRIDGE = 'moqui.chat.ChatBridge'

/** The keywords a carrier's rules give a person: STOP and its synonyms opt out of the pair, START opts back in. */
const STOP_WORDS = ['STOP', 'STOPALL', 'UNSUBSCRIBE', 'CANCEL', 'END', 'QUIT', 'OPTOUT', 'REVOKE']
const START_WORDS = ['START', 'UNSTOP', 'YES', 'OPTIN']
const HELP_WORDS = ['HELP', 'INFO']
const DEFAULT_LIMITS = { smsMaxPerUserPerDay: 200, smsMaxPerDay: 2000, smsSystemMaxPerDay: 500, smsMaxPromotionalPerNumber: 1000,
  smsRoomMaxPerDay: 500, smsRoomMaxMembers: 10, smsRoomAddsPerDay: 20 }

const ms = (value) => {
  if (value == null || value === '') return null
  const number = Number(value)
  return Number.isNaN(number) ? new Date(String(value)).getTime() : number
}
const nowMs = () => ms(ec.user.nowTimestamp)
const find = (entity) => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()
const rows = (entity, fields) => Array.from(find(entity).condition(fields || {}).orderByKey().list())
const {blank} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const isTrue = (value) => value === true || value === 'true' || value === 'Y'

function voice(op, parameters) {
  return ec.resource.script(VOICE).execute(op, parameters || {}) || {}
}

function refuse(reasonCode, text) {
  ec.message.addError(ec.l10n.localize(text))
  return { reasonCode }
}

/** The external room id of a pair. */
function pairKey(ours, theirs) {
  return ours + '/' + theirs
}

/** The most numbers a group text is read with (typed, or a list); the bridge's provider's maximum is the bound (groupMaxOf). */
const NUMBERS_READ = 32
/** New phone rooms one user may open by typing numbers in an hour (SEC-COM-99): each puts every user of the number in it. */
const NEW_ROOMS_PER_USER_HOUR = 30

/** New group rooms a day that one outside number may start with one of our numbers, and that one of our numbers takes. */
const GROUP_ROOMS_PER_SENDER = 5
const GROUP_ROOMS_PER_NUMBER = 50

/**
 * The most outside numbers of a group text through bridge chatBridgeId: its adapter's (get#BridgeCapabilities groupMax; Telnyx's
 * group MMS 8), 0 when its provider carries no group texts or this build has no adapter for it.
 */
function groupMaxOf(chatBridgeId) {
  if (blank(chatBridgeId)) return 0
  const caps = ec.service.sync().name('org.moqui.chat.ChatServices.get#BridgeCapabilities').parameter('chatBridgeIdList', [chatBridgeId])
    .disableAuthz().call()?.capabilityMap || {}
  return Number((caps[chatBridgeId] || {}).groupMax || 0)
}

/** Why a group text of count outside numbers cannot go through bridge chatBridgeId ({reasonCode, text}), or null when it can. */
function groupRefusal(chatBridgeId, count) {
  const max = groupMaxOf(chatBridgeId)
  if (!max) return { reasonCode: 'groupTextsNotSupported', text: 'This number\'s texting provider does not carry group texts' }
  if (count > max) return { reasonCode: 'tooManyNumbers', text: `A group text has at most ${max} other numbers` }
  return null
}

/** A number in E.164 (a short code or an alphanumeric sender is not). */
const isE164 = (number) => /^\+[0-9]{5,15}$/.test(String(number || ''))

/** Whether a number is one of ours (any of the deployment's): never another party of a group text. */
const isOurs = (number) => !!one(NUMBER, { phoneNumber: number })

/** A set of outside numbers: in E.164, each once, in order (so a group has one key whoever writes first). */
function numberSet(list) {
  const out = []
  for (const value of Array.from(list || [])) {
    const number = voice('toE164', { phoneNumber: String(value || '').trim() }).number
    if (number && !out.includes(number)) out.push(number)
  }
  return out.sort()
}

/** The external room id of a group text: our number and the outside numbers, comma-separated (`ours/a,b,c`). */
function groupKey(ours, theirsList) {
  return ours + '/' + theirsList.join(',')
}

/** The deployment's SMS limits and system number, the defaults filling what VoicePolicy leaves empty. */
function smsPolicy() {
  const row = one(POLICY, { voicePolicyId: 'DEFAULT' }) || {}
  const out = {}
  for (const [key, value] of Object.entries(DEFAULT_LIMITS)) out[key] = blank(row[key]) ? value : Number(row[key])
  out.smsSystemNumber = row.smsSystemNumber || null
  return out
}

/** The users a number of ours reaches: its user or ring group, and the users granted it now. */
function usersOf(number) {
  const users = new Set()
  if (number.routeTypeEnumId === 'PnrUser' && number.routeId) users.add(number.routeId)
  if (number.routeTypeEnumId === 'PnrRingGroup' && number.routeId) {
    for (const member of rows('moqui.call.RingGroupMember', { ringGroupId: number.routeId })) if (member.userId) users.add(member.userId)
  }
  const now = nowMs()
  for (const grant of rows(GRANT, { phoneNumber: number.phoneNumber })) {
    if (ms(grant.fromDate) <= now && (!grant.thruDate || ms(grant.thruDate) > now)) users.add(grant.userId)
  }
  const enabled = users.size ? new Set(Array.from(find('moqui.security.UserAccount').condition('userId', 'in', Array.from(users))
    .condition(ec.entity.conditionFactory.makeCondition('disabled', 'not-equals', 'Y', true)).selectField('userId').list())
    .map((row) => row.userId)) : new Set()
  return Array.from(users).filter((userId) => enabled.has(userId))
}

/** The numbers the user may text from: their caller-ID grants (with a ring group's numbers) that have a messaging bridge. */
function textNumbersOf(userId) {
  const granted = Array.from(voice('grants', { userId }).numberList || [])
  if (!granted.length) return []
  return Array.from(find(NUMBER).condition('phoneNumber', 'in', granted).orderBy('phoneNumber').list())
    .filter((n) => !blank(n.messagingBridgeId))
}

// ---------- the pair room ----------

/**
 * Internal: the room of the pair (ourNumber, theirNumber), with its mapping to our number's messaging bridge, found or made,
 * and every user our number reaches a member of it (one who left stays out). Run in a transaction of its own before a text
 * is taken in (ingest#Event refuses an unmapped room) and before a call or a send links to it.
 */
function ensurePairRoom(p) {
  const ours = p.ourNumber
  // a group text (theirNumberList of two or more outside numbers): one room for that set of numbers; our own numbers
  // are never in it (a group MMS never goes to one of ours)
  const listed = Array.from(p.theirNumberList || [])
  if (listed.length > NUMBERS_READ) return refuse('tooManyNumbers', `A group text has at most ${NUMBERS_READ} numbers`)
  const group = numberSet(listed).filter((number) => number !== ours && !isOurs(number))
  if (group.length === 1 && blank(p.theirNumber)) p.theirNumber = group[0]
  const isGroup = group.length > 1
  const theirs = isGroup ? group.join(', ') : p.theirNumber
  if (blank(ours) || blank(theirs)) return refuse('badNumber', 'A conversation is between two numbers')
  // the number's row lock: two first texts of a pair at once make one room
  const number = find(NUMBER).condition('phoneNumber', ours).forUpdate(true).one()
  if (!number || blank(number.messagingBridgeId)) return { reasonCode: 'noMessaging' }
  if (!one(BRIDGE, { chatBridgeId: number.messagingBridgeId })) return { reasonCode: 'noMessaging' }
  const chatBridgeId = number.messagingBridgeId
  // as many others as the bridge's provider takes in a group text; none for one that carries no group texts
  if (isGroup) {
    const refusal = groupRefusal(chatBridgeId, group.length)
    if (refusal) return refuse(refusal.reasonCode, refusal.text)
  }
  const externalRoomId = isGroup ? groupKey(ours, group) : pairKey(ours, theirs)
  const now = ec.user.nowTimestamp
  let mapping = Array.from(find(MAPPING).condition('chatBridgeId', chatBridgeId).condition('externalRoomId', externalRoomId)
    .condition('thruDate', null).list())[0]
  let room = mapping ? one(ROOM, { chatRoomId: mapping.chatRoomId }) : null
  let created = false
  if (!room) {
    room = ec.entity.makeValue(ROOM)
    room.setSequencedIdPrimary()
    const rcs = one(BRIDGE, { chatBridgeId }).typeEnumId === 'CbtRcs'
    const topic = isGroup ? ec.resource.expand('Group texts with ${theirs} on ${ours}', '', { theirs, ours })
      : rcs ? ec.resource.expand('RCS and texts with ${theirs} on ${ours}', '', { theirs, ours })
        : ec.resource.expand('Texts and calls with ${theirs} on ${ours}', '', { theirs, ours })
    room.setFields({ roomTypeEnumId: 'CrtExternal', roomName: theirs, topic, visibilityEnumId: 'CrvMembers', createdDate: now, lastEventSeq: 0,
      lastEventDate: now }, true, null, null)
    room.create()
    // a mapping whose room is gone ends, and the pair gets a new one
    if (mapping) {
      mapping.setFields({ thruDate: now }, true, null, null)
      mapping.update()
    }
    mapping = ec.entity.makeValue(MAPPING)
    mapping.setSequencedIdPrimary()
    mapping.setFields({ chatRoomId: room.chatRoomId, chatBridgeId, externalRoomId, externalRoomName: theirs,
      directionEnumId: 'CrbBoth', fromDate: now }, true, null, null)
    mapping.create()
    created = true
  }
  const users = usersOf(number)
  const present = new Set(rows(MEMBER, { chatRoomId: room.chatRoomId }).map((m) => m.userId).filter((u) => u))
  const missing = users.filter((userId) => !present.has(userId))
  // the filters of a text that comes in (SmsSpam.js judge: CmfBlocked, CmfSpam): a new member is out of sight from the
  // start, with no joined push (plans/archive/Comms-Messaging.md §18.3 phase 11)
  const filters = p.memberFilterMap && typeof p.memberFilterMap === 'object' ? p.memberFilterMap : {}
  if (missing.length) {
    const actorOf = ec.service.sync().name('org.moqui.chat.ChatServices.get#LocalActors').parameter('userIdList', missing)
      .disableAuthz().call()?.actorMap || {}
    for (const userId of missing) {
      const member = ec.entity.makeValue(MEMBER)
      member.setFields({ chatRoomId: room.chatRoomId, chatActorId: actorOf[userId], userId, roleEnumId: 'CmrMember', joinedDate: now,
        lastReadEventSeq: Number(room.lastEventSeq || 0), notificationLevelEnumId: 'CnlAll', isPinned: 'N', isMuted: 'N',
        filterEnumId: filters[userId] || null, filterDate: filters[userId] ? now : null }, true, null, null)
      member.create()
    }
    // the users' changes feeds in one call: the new members are in, the others' room has new members
    const changes = missing.map((userId) => ({ userIdList: [userId], changeKind: 'membership', chatRoomId: room.chatRoomId,
      change: { member: true, roleEnumId: 'CmrMember', action: 'joined' },
      pushMessage: filters[userId] ? null : { kind: 'room', action: 'joined', chatRoomId: room.chatRoomId } }))
    if (present.size) changes.push({ userIdList: Array.from(present), changeKind: 'room', chatRoomId: room.chatRoomId, change: { reason: 'members' } })
    ec.service.sync().name('org.moqui.chat.ChatServices.record#UserChange').parameter('changeList', changes).disableAuthz().call()
  }
  // a current member a new filter applies to goes out of sight now (never one already filtered)
  for (const userId of present) {
    if (filters[userId]) ec.resource.script(CHAT_BLOCKS).execute('setFilters', { userId, chatRoomIdList: [room.chatRoomId], filterEnumId: filters[userId] })
  }
  return { chatRoomId: room.chatRoomId, chatBridgeId, chatRoomBridgeId: mapping.chatRoomBridgeId, externalRoomId, created, isGroup }
}

/**
 * Internal (Voice.js and CallHandling.js, in the caller's transaction, when a grant ends or a number's route, bridge or ring
 * group changes): the users no longer reached by phoneNumber are taken out of its pair rooms, so the pair's texts are not
 * seen by them from then on. Their rows go (not a leftDate), so one reached again is put back by ensure#PairRoom. Users
 * newly reached join at the pair's next text or call. Out: removedCount.
 */
function syncNumberRooms(p) {
  const phoneNumber = p.phoneNumber
  if (blank(phoneNumber)) return { removedCount: 0 }
  const number = one(NUMBER, { phoneNumber })
  const users = new Set(number && !blank(number.messagingBridgeId) && !p.deleted ? usersOf(number) : [])
  const mappings = Array.from(find(MAPPING).condition('externalRoomId', 'like', phoneNumber + '/%').list())
  const roomIds = Array.from(new Set(mappings.filter((m) => m.externalRoomId.startsWith(phoneNumber + '/')).map((m) => m.chatRoomId)))
  let removedCount = 0
  const removedUsers = new Set()
  // the users' changes feeds, in one call for every room: those taken out are out, the others' room lost members
  const changes = []
  for (const chatRoomId of roomIds) {
    const room = one(ROOM, { chatRoomId })
    if (!room || room.roomTypeEnumId !== 'CrtExternal') continue
    const staying = []
    for (const member of rows(MEMBER, { chatRoomId })) {
      if (!member.userId) continue
      if (users.has(member.userId)) { staying.push(member.userId); continue }
      member.delete()
      removedCount++
      removedUsers.add(member.userId)
      changes.push({ userIdList: [member.userId], changeKind: 'membership', chatRoomId, change: { member: false, roleEnumId: null, action: 'left' },
        pushMessage: { kind: 'room', action: 'left', chatRoomId } })
    }
    if (staying.length && changes.some((change) => change.chatRoomId === chatRoomId))
      changes.push({ userIdList: staying, changeKind: 'room', chatRoomId, change: { reason: 'members' } })
  }
  if (changes.length) ec.service.sync().name('org.moqui.chat.ChatServices.record#UserChange').parameter('changeList', changes).disableAuthz().call()
  if (removedUsers.size) {
    ec.service.sync().name('org.moqui.chat.ChatServices.publish#ChatCounts').parameter('userIdList', Array.from(removedUsers)).disableAuthz().call()
  }
  return { removedCount }
}

/** The pair room of a call or a voicemail (Voice.js, CallHandling.js), in a transaction of its own; null when our number has no messaging. */
function pairRoomFor(p) {
  if (blank(p.ourNumber) || blank(p.theirNumber)) return {}
  const number = one(NUMBER, { phoneNumber: p.ourNumber })
  if (!number || blank(number.messagingBridgeId)) return {}
  ec.message.pushErrors()
  try {
    const out = ec.service.sync().name('org.moqui.call.SmsServices.ensure#PairRoom').parameters({ ourNumber: p.ourNumber,
      theirNumber: p.theirNumber }).requireNewTransaction(true).disableAuthz().call() || {}
    if (ec.message.hasError()) throw new Error(ec.message.errorsString)
    return { chatRoomId: out.chatRoomId || null }
  } catch (err) {
    // the call goes on without its room
    ec.logger.warn(`The room of ${p.ourNumber} and ${p.theirNumber} was not made: ${err && err.message ? err.message : err}`)
    return {}
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

/**
 * Text a number (the user's): the pair room of fromNumber (one of the user's numbers with messaging; their only one when
 * empty) and toNumber, which the user is then in. Refused as a send would be: badNumber, emergency, numberNotGranted,
 * noMessaging, internationalNotEnabled, premiumNotEnabled.
 */
function openPairRoom(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to send a text')
  // several numbers (comma-separated): a group text, each number checked as a send to it would be
  const typed = String(p.toNumber || '').split(',').map((value) => value.trim()).filter((value) => value)
  if (typed.length > NUMBERS_READ) return refuse('tooManyNumbers', `A group text has at most ${NUMBERS_READ} numbers`)
  const dests = typed.map((value) => voice('classify', { phoneNumber: value }))
  if (!dests.length || dests.some((dest) => !dest.number)) return refuse('badNumber', 'That is not a phone number')
  if (dests.some((dest) => dest.destinationClass === 'emergency')) return refuse('emergency', 'Texts to emergency numbers are not sent from here; call them')
  if (dests.length > 1) return openGroupRoom(p, me, dests)
  const dest = dests[0]
  const numbers = textNumbersOf(me).map((n) => n.phoneNumber)
  const fromNumber = blank(p.fromNumber) ? (numbers.length === 1 ? numbers[0] : null) : voice('toE164', { phoneNumber: p.fromNumber }).number
  if (!fromNumber || !numbers.includes(fromNumber)) {
    return refuse(numbers.length ? 'numberNotGranted' : 'noMessaging', numbers.length ? 'Choose one of your numbers to text from'
      : 'You have no number to text from; an administrator can give you one')
  }
  const classRefusal = destinationRefusal(dest, me)
  if (classRefusal) return refuse(classRefusal.reasonCode, classRefusal.text)
  if (!newRoomAllowed(me, fromNumber, pairKey(fromNumber, dest.number))) {
    return refuse('tooManyRooms', 'You have opened too many new conversations in the last hour; try again later')
  }
  const out = ec.service.sync().name('org.moqui.call.SmsServices.ensure#PairRoom').parameters({ ourNumber: fromNumber,
    theirNumber: dest.number }).requireNewTransaction(true).disableAuthz().call() || {}
  if (ec.message.hasError()) return {}
  if (!out.chatRoomId) return refuse(out.reasonCode || 'noMessaging', 'That number has no messaging')
  // back in it when they left
  const mine = one(MEMBER, { chatRoomId: out.chatRoomId, userId: me })
  if (mine && mine.leftDate) {
    mine.set('leftDate', null)
    mine.update()
    ec.service.sync().name('org.moqui.chat.ChatServices.record#UserChange').parameters({ userIdList: [me], changeKind: 'membership',
      chatRoomId: out.chatRoomId, change: { member: true, roleEnumId: mine.roleEnumId ?? null, action: 'joined' } }).disableAuthz().call()
  }
  return { chatRoomId: out.chatRoomId, ourNumber: fromNumber, theirNumber: dest.number }
}

/**
 * Whether user `me` may open the room of external key `externalRoomId` on number `ours` (SEC-COM-99): one that is there is
 * always opened; a new one counts against NEW_ROOMS_PER_USER_HOUR, since it puts every user of the number in it.
 */
function newRoomAllowed(me, ours, externalRoomId) {
  const number = one(NUMBER, { phoneNumber: ours })
  if (!number || blank(number.messagingBridgeId)) return true
  const there = Array.from(find(MAPPING).condition('chatBridgeId', number.messagingBridgeId).condition('externalRoomId', externalRoomId)
    .condition('thruDate', null).list()).some((mapping) => one(ROOM, { chatRoomId: mapping.chatRoomId }))
  if (there) return true
  return ec.service.sync().throwOnError(true).name('org.moqui.public.AccountServices.record#Attempt')
    .parameters({ input: { key: 'phone-room:user:' + me, limit: NEW_ROOMS_PER_USER_HOUR, windowMillis: 3600000 } })
    .requireNewTransaction(true).disableAuthz().call().result.allowed
}

/** The number the user texts from (fromNumber, else their only one), or a refusal. */
function fromNumberOf(p, me) {
  const numbers = textNumbersOf(me).map((n) => n.phoneNumber)
  const fromNumber = blank(p.fromNumber) ? (numbers.length === 1 ? numbers[0] : null) : voice('toE164', { phoneNumber: p.fromNumber }).number
  if (!fromNumber || !numbers.includes(fromNumber)) {
    return { refusal: refuse(numbers.length ? 'numberNotGranted' : 'noMessaging', numbers.length ? 'Choose one of your numbers to text from'
      : 'You have no number to text from; an administrator can give you one') }
  }
  return { fromNumber }
}

/** A group text (open#PairRoom with several numbers): the room of fromNumber and that set of outside numbers. */
function openGroupRoom(p, me, dests) {
  const from = fromNumberOf(p, me)
  if (from.refusal) return from.refusal
  for (const dest of dests) {
    const classRefusal = destinationRefusal(dest, me)
    if (classRefusal) return refuse(classRefusal.reasonCode, classRefusal.text)
  }
  const theirNumberList = numberSet(dests.map((dest) => dest.number)).filter((number) => number !== from.fromNumber)
  if (theirNumberList.length < 2) return openPairRoom(Object.assign({}, p, { toNumber: theirNumberList[0] || '' }))
  // refused here, with its reason (ensure#PairRoom's own refusal would come back as an error alone)
  const refusal = groupRefusal((one(NUMBER, { phoneNumber: from.fromNumber }) || {}).messagingBridgeId, theirNumberList.length)
  if (refusal) return refuse(refusal.reasonCode, refusal.text)
  if (!newRoomAllowed(me, from.fromNumber, groupKey(from.fromNumber, numberSet(theirNumberList)))) {
    return refuse('tooManyRooms', 'You have opened too many new conversations in the last hour; try again later')
  }
  const out = ec.service.sync().name('org.moqui.call.SmsServices.ensure#PairRoom').parameters({ ourNumber: from.fromNumber,
    theirNumberList }).requireNewTransaction(true).disableAuthz().call() || {}
  if (ec.message.hasError()) return {}
  if (!out.chatRoomId) return refuse(out.reasonCode || 'noMessaging', 'That number has no messaging')
  const mine = one(MEMBER, { chatRoomId: out.chatRoomId, userId: me })
  if (mine && mine.leftDate) {
    mine.set('leftDate', null)
    mine.update()
    ec.service.sync().name('org.moqui.chat.ChatServices.record#UserChange').parameters({ userIdList: [me], changeKind: 'membership',
      chatRoomId: out.chatRoomId, change: { member: true, roleEnumId: mine.roleEnumId ?? null, action: 'joined' } }).disableAuthz().call()
  }
  return { chatRoomId: out.chatRoomId, ourNumber: from.fromNumber, theirNumber: theirNumberList.join(','), theirNumberList }
}

// ---------- the checks before the provider ----------

/** The refusal of a destination class: international and premium need the deployment's and the user's (not the system's) yes. */
function destinationRefusal(dest, userId) {
  const pol = voice('policy')
  const setting = userId ? one(SETTING, { userId }) || {} : null
  const allowed = (key) => pol[key] === 'Y' && (!setting || setting[key] === 'Y')
  if (dest.destinationClass === 'international' && !allowed('internationalEnabled')) {
    return { reasonCode: 'internationalNotEnabled', text: 'Texts to international numbers are not enabled' }
  }
  if (dest.destinationClass === 'premium' && !allowed('premiumEnabled')) {
    return { reasonCode: 'premiumNotEnabled', text: 'Texts to premium numbers are not enabled' }
  }
  return null
}

function today() {
  return new Date(nowMs()).toISOString().slice(0, 10)
}

function sentToday(counterKey, day) {
  return Number(countersApi.sms(counterKey, day || today()).countValue)
}

/** Whether a number's texts go through a JMP bridge (sms-jmp, sms-jmp-client: plans/archive/JMP-Chat.md D-J7), a person's number. */
function isJmpNumber(number) {
  if (!number || blank(number.messagingBridgeId)) return false
  const bridge = one(BRIDGE, { chatBridgeId: number.messagingBridgeId })
  return !!bridge && bridge.typeEnumId === 'CbtSms' && /^sms-jmp(-client)?$/.test(String(bridge.adapterName || ''))
}

/** Whether a promotional text may go: an sms-consent provider says yes, none says no and none failed. */
function consented(fromNumber, toNumber) {
  ec.message.pushErrors()
  try {
    const out = ec.service.sync().name('org.moqui.ui.ShellServices.call#Providers').parameters({ hook: 'sms-consent',
      parameters: { fromNumber, toNumber } }).disableAuthz().call() || {}
    const answers = Array.from(out.results || [])
    // a provider that failed may have said no: the text is refused, as for a no
    return out.unavailable !== true && Array.from(out.failedParts || []).length === 0
      && answers.some((answer) => answer && answer.consent === true) && !answers.some((answer) => answer && answer.consent === false)
  } catch (err) {
    ec.logger.warn(`The sms-consent providers failed for ${toNumber}: ${err && err.message ? err.message : err}`)
    return false
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

/**
 * Internal (the adapter, before the provider; send#SmsMessage): whether a text from fromNumber to toNumber may go now, sent
 * by userId (none: the system). allowed, or reasonCode and message: badNumber, emergency, numberNotGranted, noMessaging,
 * internationalNotEnabled, premiumNotEnabled, optedOut, consentRequired, dailyLimit. Room mode (chatRoomId: a room's text
 * to its text member, plans/archive/Comms-Messaging.md §18.3 phase 18): the room sends, so no user's grant; the number must carry
 * room texts (roomTextsOff), and it counts in the room's day (room:chatRoomId, smsRoomMaxPerDay) and all users'. inRoom (a
 * user's text in a pair room): refused inRoomByText while the number is a text member of a room on ours.
 */
function checkSend(p) {
  const no = (reasonCode, text) => ({ allowed: false, reasonCode, message: ec.l10n.localize(text) })
  const from = voice('toE164', { phoneNumber: p.fromNumber }).number
  const number = from ? one(NUMBER, { phoneNumber: from }) : null
  if (!number || blank(number.messagingBridgeId)) return no('noMessaging', 'That number has no messaging')
  const dest = voice('classify', { phoneNumber: p.toNumber })
  if (!dest.number) return no('badNumber', 'That is not a phone number')
  if (dest.destinationClass === 'emergency') return no('emergency', 'Texts to emergency numbers are not sent from here; call them')
  const chatRoomId = blank(p.chatRoomId) ? null : String(p.chatRoomId)
  if (chatRoomId && number.roomTextsEnabled !== 'Y') return no('roomTextsOff', 'This number no longer carries rooms\' texts')
  // a JMP number takes no automated texts (plans/archive/JMP-Chat.md D-J6): no room's text member, whatever its row says
  if (chatRoomId && isJmpNumber(number)) return no('jmpNoAutomation', 'A JMP number carries no rooms\' text members')
  // room mode: the room's texts to its member go on the moderator who added them, with their grant, their permissions and
  // their day; when the adder can no longer text, the member's texts stop and the room's moderators hear of it
  let userId = blank(p.userId) ? null : p.userId
  if (chatRoomId) {
    const mapping = Array.from(find(MAPPING).condition('externalRoomId', from + '/' + dest.number + '#' + chatRoomId).condition('thruDate', null).list())[0]
    if (!mapping) return no('notMember', 'This number is not a text member of the room')
    userId = mapping.addedByUserId || null
    const adderNo = (reasonCode, text) => {
      const refused = no(reasonCode, text)
      try {
        ec.resource.script(SMS_ROOM).execute('noteAdderProblem', { chatRoomBridgeId: mapping.chatRoomBridgeId, message: refused.message })
      } catch (err) {
        ec.logger.error(`The moderators of room ${chatRoomId} were not told that a text member's texts stopped: ${err && err.message ? err.message : err}`)
      }
      return refused
    }
    const account = userId ? one('moqui.security.UserAccount', { userId }) : null
    if (!account || !ec.user.accountOpen(account.username)) {
      return adderNo('adderNotAllowed', 'The person who added this text member can no longer send texts: a moderator adds them again')
    }
    if (!Array.from(voice('grants', { userId }).numberList || []).includes(from)) {
      return adderNo('adderNotAllowed', 'The person who added this text member may no longer text from this number: a moderator adds them again')
    }
    const adderClass = destinationRefusal(dest, userId)
    if (adderClass) return adderNo(adderClass.reasonCode, adderClass.text)
  } else if (userId && !Array.from(voice('grants', { userId }).numberList || []).includes(from)) {
    return no('numberNotGranted', 'You may not text from that number')
  }
  if (!chatRoomId && isTrue(p.inRoom)) {
    const roomName = ec.resource.script(SMS_ROOM).execute('memberRoomName', { chatBridgeId: number.messagingBridgeId, ourNumber: from, theirNumber: dest.number }).roomName
    if (roomName != null) return { allowed: false, reasonCode: 'inRoomByText',
      message: ec.resource.expand('This number is in ${roomName} by text: write there, or take them out of it', '', { roomName }) }
  }
  const classRefusal = destinationRefusal(dest, userId)
  if (classRefusal) return no(classRefusal.reasonCode, classRefusal.text)
  // a STOP to any number of an RCS bridge holds for all of them (optOutNumbers)
  const optedOut = find(OPT_OUT).condition('phoneNumber', 'in', optOutNumbers(from)).condition('otherNumber', dest.number)
    .condition('optedOut', 'Y').count() > 0
  if (optedOut) return no('optedOut', 'This person replied STOP; texts to them are not sent until they reply START')
  const promotional = isTrue(p.isPromotional)
  if (promotional) {
    if (!consented(from, dest.number)) return no('consentRequired', 'A promotional text needs the person\'s consent, and none is recorded')
  }
  const limits = smsPolicy()
  const reserve = p.reserve === true || p.reserve === 'true' || p.reserve === 'Y'
  const counters = countersOf(userId, from, promotional, chatRoomId)
  const counterUserId = userId
  const day = today()
  // reserve: the check and the count are one step, under the lock of the day's count of all users' texts, of the
  // system's, or of the number's promotional texts or notices (made at 0 when there is none yet), so sends at once cannot pass a
  // limit together; the caller lets the count go (release#SmsSend) when the text does not reach the provider
  if (reserve) {
    for (const lockKey of counters.locks) countersApi.sms(lockKey, day, 0)
  }
  const limitOf = { all: limits.smsMaxPerDay, system: limits.smsSystemMaxPerDay }
  const over = counters.keys.some((counterKey) => sentToday(counterKey, day) >= (counterKey.startsWith('user:')
    ? limits.smsMaxPerUserPerDay : counterKey.startsWith('promo:') || counterKey.startsWith('notice:') ? limits.smsMaxPromotionalPerNumber
      : counterKey.startsWith('room:') ? limits.smsRoomMaxPerDay : limitOf[counterKey]))
  if (over) return no('dailyLimit', 'The limit of texts for a day is reached')
  if (reserve) countSent(counters.keys, day, 1)
  return { allowed: true, ourNumber: from, theirNumber: dest.number, chatBridgeId: number.messagingBridgeId, destinationClass: dest.destinationClass,
    counterDay: reserve ? day : null, counterUserId }
}

/**
 * The day's counts a text counts toward (keys) and the ones whose row lock a reserve takes (locks): a user's text, the
 * user's and all users'; the system's, its own budget (sign-in codes); a promotional text also its number's
 * (promo:<number>), and a promotional text with no user (a campaign's) that alone, so it never spends the system's budget;
 * nor does a notice with no user from another number than the system's (notice:<number>), up to the same limit.
 */
function countersOf(userId, fromNumber, promotional, chatRoomId) {
  // a room's text to its text member: its adder's day, the room's day and all users'
  if (chatRoomId) return { keys: (userId ? ['user:' + userId] : []).concat(['room:' + chatRoomId, 'all']), locks: ['all'] }
  const promo = promotional && fromNumber ? 'promo:' + fromNumber : null
  if (userId) return { keys: promo ? ['user:' + userId, 'all', promo] : ['user:' + userId, 'all'], locks: promo ? ['all', promo] : ['all'] }
  if (promo) return { keys: [promo], locks: [promo] }
  const own = fromNumber && fromNumber !== countedNumber(smsPolicy().smsSystemNumber) ? 'notice:' + fromNumber : 'system'
  return { keys: [own], locks: [own] }
}

/** Add delta to the day's counts of each of counterKeys, never below 0. */
function countSent(counterKeys, day, delta) {
  for (const counterKey of counterKeys) countersApi.sms(counterKey, day, delta)
}

/** Change the day's counts of counters (countersOf) by delta, their locks taken first, as checkSend does. */
function countLocked(counters, day, delta) {
  countSent(counters.locks, day, 0)
  countSent(counters.keys, day, delta)
}

/** A counted text's fromNumber in E.164, as checkSend has it, so its keys are the same; null when there is none. */
function countedNumber(fromNumber) {
  return blank(fromNumber) ? null : voice('toE164', { phoneNumber: fromNumber }).number || null
}

/** Internal: a text went to the provider (taken, or not known): it counts for the sender's day (a user's, and all users'; or the system's, or its number's: countersOf). */
function noteSent(p) {
  countLocked(countersOf(blank(p.userId) ? null : p.userId, countedNumber(p.fromNumber), isTrue(p.isPromotional)), today(), 1)
  return {}
}

/** Internal: a text check#SmsSend reserved (counted) on counterDay did not reach the provider: it no longer counts. */
function releaseSend(p) {
  countLocked(countersOf(blank(p.userId) ? null : p.userId, countedNumber(p.fromNumber), isTrue(p.isPromotional), blank(p.chatRoomId) ? null : p.chatRoomId),
    blank(p.counterDay) ? today() : String(p.counterDay), -1)
  return {}
}

// ---------- texts that come in ----------

/** The keyword of a text: STOP, START or HELP (and their synonyms), as the whole text. */
function keywordOf(text) {
  const word = String(text || '').trim().toUpperCase().replace(/[.!]+$/, '')
  if (STOP_WORDS.includes(word)) return 'STOP'
  if (START_WORDS.includes(word)) return 'START'
  if (HELP_WORDS.includes(word)) return 'HELP'
  return null
}

/**
 * The numbers of ours a person's keyword to ours covers: ours, and on an RCS bridge every number of the bridge
 * (Comms-Messaging2 §1): the person writes to one agent for all of them, and a fallback text may come from any, so a
 * STOP to one stops them all and a START starts them all again. Sorted, so rows are locked in one order.
 */
function optOutNumbers(ours) {
  const number = blank(ours) ? null : one(NUMBER, { phoneNumber: ours })
  const bridge = number && !blank(number.messagingBridgeId) ? one(BRIDGE, { chatBridgeId: number.messagingBridgeId }) : null
  if (!bridge || bridge.typeEnumId !== 'CbtRcs') return [ours]
  const all = new Set(rows(NUMBER, { messagingBridgeId: bridge.chatBridgeId }).map((row) => row.phoneNumber))
  all.add(ours)
  return Array.from(all).sort()
}

/**
 * Internal: keep a pair's opt-out after a keyword (in a transaction of its own), for each of optOutNumbers(ourNumber).
 * With messageMillis (the provider's time of the message, which its signature covers) a STOP or START older than the
 * message of the last STOP or START applied by its time (keywordDate) is stale and changes nothing, so an old signed
 * request posted again cannot undo a later keyword (SEC-COM-90). Only a STOP or START with its message time sets
 * keywordDate: a HELP, or a STOP the provider refused a send for, which have no time of the person's, never make a later
 * keyword stale. changedDate is when this server changed the row. outcome noted, or stale when no row changed.
 */
function noteKeyword(p) {
  const keyword = p.keyword
  if (!['STOP', 'START', 'HELP'].includes(keyword)) return {}
  const at = p.messageMillis != null && !Number.isNaN(Number(p.messageMillis)) ? Number(p.messageMillis) : null
  let noted = false
  for (const ours of optOutNumbers(p.ourNumber)) {
    const row = find(OPT_OUT).condition({ phoneNumber: ours, otherNumber: p.theirNumber }).forUpdate(true).one()
    const fields = { lastKeyword: keyword, changedDate: ec.user.nowTimestamp }
    if (keyword !== 'HELP') {
      if (row && at != null && row.keywordDate != null && at < Number(row.keywordDate)) continue
      fields.optedOut = keyword === 'STOP' ? 'Y' : 'N'
      if (at != null) fields.keywordDate = new Date(at)
    }
    if (row) {
      row.setFields(fields, true, null, null)
      row.update()
    } else {
      const created = ec.entity.makeValue(OPT_OUT)
      created.setFields(Object.assign({ phoneNumber: ours, otherNumber: p.theirNumber, optedOut: 'N' }, fields), true, null, null)
      created.create()
    }
    noted = true
  }
  return { outcome: noted ? 'noted' : 'stale' }
}

/**
 * Internal (the adapter's webhook, after it checked the provider's signature): an opt-out (STOP) or opt-in (START) the
 * provider tells of as its event eventId, applied once: the event is kept as a done ChatBridgeInbound (transactionId
 * signal:<eventId>, kept as long as the opt-out, not removed with the batches), so a copy changes nothing; with
 * originMillis one older than the pair's last change changes nothing either (SEC-COM-90). Only for a number of ours on
 * this bridge. outcome noted, stale, duplicate or ignored.
 */
function noteOptSignal(p) {
  const keyword = String(p.keyword || '').toUpperCase()
  if (!['STOP', 'START'].includes(keyword)) return { outcome: 'ignored', reasonCode: 'badKeyword' }
  const ours = voice('toE164', { phoneNumber: p.ourNumber }).number
  const theirs = voice('toE164', { phoneNumber: p.theirNumber }).number
  const number = ours ? one(NUMBER, { phoneNumber: ours }) : null
  if (!number || number.messagingBridgeId !== p.chatBridgeId) return { outcome: 'ignored', reasonCode: 'unknownNumber' }
  if (!theirs) return { outcome: 'ignored', reasonCode: 'badNumber' }
  const transactionId = 'signal:' + String(p.eventId)
  // the bridge's row lock: two copies at once apply it once
  find(BRIDGE).condition('chatBridgeId', p.chatBridgeId).forUpdate(true).one()
  if (one('moqui.chat.ChatBridgeInbound', { chatBridgeId: p.chatBridgeId, transactionId })) return { outcome: 'duplicate' }
  const seen = ec.entity.makeValue('moqui.chat.ChatBridgeInbound')
  seen.setFields({ chatBridgeId: p.chatBridgeId, transactionId, receivedDate: ec.user.nowTimestamp, processedDate: ec.user.nowTimestamp,
    statusId: 'CbiDone', itemCount: 0, waitingCount: 0 }, true, null, null)
  seen.create()
  return { outcome: noteKeyword({ ourNumber: ours, theirNumber: theirs, keyword, messageMillis: p.originMillis }).outcome || 'noted' }
}

/**
 * A step after a text was taken in (its place, its code: phases 20 and 21), in the receive's transaction: its failure is
 * logged and the text stays; the receive's own messages are set aside while it runs and given back after, so nothing of
 * the receive's is cleared.
 */
function sideStep(what, name, parameters) {
  ec.message.pushErrors()
  try {
    ec.service.sync().name(name).parameters(parameters).disableAuthz().call()
    if (ec.message.hasError()) ec.logger.error(`${what} was not kept: ${ec.message.errorsString}`)
  } catch (err) {
    ec.logger.error(`${what} was not kept: ${err && err.message ? err.message : err}`)
  }
  ec.message.clearErrors()
  ec.message.popErrors()
}

/**
 * A shared place as words: its label or address, and a map link built from its coordinates (never a link it came with),
 * the same words a location sent from here has (ChatLocation.js, plans/archive/Comms-Messaging.md §18.3 phase 20).
 */
function placeText(place) {
  // the receive's own errors set aside while the words are made, and given back after
  ec.message.pushErrors()
  let out = {}
  try {
    out = ec.service.sync().name('org.moqui.chat.ChatLocationServices.words#Location').parameters({ location: place }).disableAuthz().call() || {}
  } catch (err) {
    ec.logger.error(`An inbound place's words were not made: ${err && err.message ? err.message : err}`)
  }
  const failed = ec.message.hasError()
  if (failed) ec.logger.error(`An inbound place's words were not made: ${ec.message.errorsString}`)
  ec.message.clearErrors()
  ec.message.popErrors()
  return (!failed && out.text) || ec.l10n.localize('Location: a place')
}

/**
 * The number of ours an RCS message from theirs to the agent of bridge chatBridgeId comes to (it names none): of the
 * bridge's numbers, the one of the person's latest conversation on the bridge (its room's last event, theirs or ours),
 * so a bridge of several numbers answers each person from the number they know; null when they have none (the bridge's
 * home number, the adapter's ourNumber, then takes it).
 */
function agentNumberOf(chatBridgeId, theirs) {
  const bridge = one(BRIDGE, { chatBridgeId })
  if (!bridge || bridge.typeEnumId !== 'CbtRcs' || !isE164(theirs)) return null
  const numbers = rows(NUMBER, { messagingBridgeId: chatBridgeId }).map((row) => row.phoneNumber).sort()
  if (!numbers.length) return null
  const mappings = Array.from(find(MAPPING).condition('chatBridgeId', chatBridgeId).condition('externalRoomId', 'in', numbers.map((ours) => pairKey(ours, theirs)))
    .condition('thruDate', null).list())
  let best = null
  let bestAt = -1
  for (const mapping of mappings) {
    const room = one(ROOM, { chatRoomId: mapping.chatRoomId })
    const at = room ? ms(room.lastEventDate) || 0 : 0
    const ours = String(mapping.externalRoomId).split('/')[0]
    if (at > bestAt || (at === bestAt && best != null && ours < best)) { best = ours; bestAt = at }
  }
  return best
}

/**
 * Internal (the adapter's webhook, after it checked the provider's signature): a text from theirNumber to ourNumber.
 * ourNumber must have messaging through chatBridgeId (else outcome ignored, reasonCode unknownNumber). A STOP, START or HELP
 * keeps the pair's opt-out (STOP and START once for the message). The pair room is found or made, then the text goes through ingest#Event as the provider's
 * transaction eventId (a repeated webhook does nothing again): outcome, chatRoomId, eventSeq.
 */
function receive(p) {
  let ours = voice('toE164', { phoneNumber: p.ourNumber }).number
  const theirs = voice('toE164', { phoneNumber: p.theirNumber }).number || String(p.theirNumber || '').replace(/[^0-9+]/g, '').slice(0, 20)
  let number = ours ? one(NUMBER, { phoneNumber: ours }) : null
  // an RCS message to the agent (toAgent: ourNumber is the bridge's home number): the person's own number of the bridge
  if (isTrue(p.toAgent)) {
    const own = agentNumberOf(p.chatBridgeId, theirs)
    if (own && own !== ours) { ours = own; number = one(NUMBER, { phoneNumber: own }) }
  }
  // a group text (recipientList: every number it went to): our number is the one of them on this bridge
  const recipients = numberSet(p.recipientList)
  if ((!number || number.messagingBridgeId !== p.chatBridgeId) && recipients.length) {
    for (const candidate of recipients) {
      const row = one(NUMBER, { phoneNumber: candidate })
      if (row && row.messagingBridgeId === p.chatBridgeId) { ours = candidate; number = row; break }
    }
  }
  // a provider's conversation (externalThreadId: a Twilio Conversation of a group text): the room of the mapping that
  // keeps it, of our number and its numbers, whoever writes
  const thread = blank(p.externalThreadId) ? null : Array.from(find(MAPPING).condition('chatBridgeId', p.chatBridgeId)
    .condition('externalThreadId', String(p.externalThreadId)).condition('thruDate', null).list())[0]
  const threadNumbers = thread ? String(thread.externalRoomId || '').split('/') : null
  if (threadNumbers && threadNumbers.length === 2) {
    const row = one(NUMBER, { phoneNumber: threadNumbers[0] })
    if (row && row.messagingBridgeId === p.chatBridgeId) { ours = threadNumbers[0]; number = row }
  }
  if (!number || number.messagingBridgeId !== p.chatBridgeId) return { outcome: 'ignored', reasonCode: 'unknownNumber' }
  if (!theirs) return { outcome: 'ignored', reasonCode: 'badNumber' }
  if (p.ownerEcho === true) return receiveOwn(p, ours, theirs)
  const threadList = threadNumbers && threadNumbers.length === 2 && threadNumbers[0] === ours ? threadNumbers[1].split(',').filter((n) => n) : null
  // the others it went to: a group's room, the sender and them. Our numbers are left out (two of ours in one group are
  // both ours), the sender is kept whatever is cut (then at most the bridge's group maximum less one others), and a
  // sender that is not a number in E.164 (a short code) keeps a room of its own: never another person's pair room; on a
  // bridge whose provider carries no group texts it is the sender's pair room, as a reply could not go to the group
  const groupMax = recipients.length > 1 ? groupMaxOf(p.chatBridgeId) : 0
  const others = isE164(theirs) && groupMax ? recipients.filter((value) => value !== theirs && value !== ours && !isOurs(value)) : []
  let groupNumbers = threadList ? (threadList.length > 1 ? threadList : null)
    : others.length ? numberSet([theirs].concat(others.slice(0, groupMax - 1))) : null
  // a conversation's pair: its one number
  const pairTheirs = threadList && threadList.length === 1 ? threadList[0] : theirs
  let note = null
  if (groupNumbers && !threadList) {
    // a new group room: at most GROUP_ROOMS_PER_SENDER a day from one outside number, GROUP_ROOMS_PER_NUMBER for one of
    // ours; past that the text goes to the sender's pair room, said so, and no new room reaches the number's users
    const key = groupKey(ours, groupNumbers)
    const known = find(MAPPING).condition('chatBridgeId', p.chatBridgeId).condition('externalRoomId', key).condition('thruDate', null).count() > 0
    if (!known) {
      const day = today()
      const senderKey = 'group:' + ours + ':' + theirs
      const numberKey = 'groups:' + ours
      if (sentToday(senderKey, day) >= GROUP_ROOMS_PER_SENDER || sentToday(numberKey, day) >= GROUP_ROOMS_PER_NUMBER) {
        ec.logger.warn(`SMS ${p.messageId}: a new group text from ${theirs} to ${ours} past the day's new groups; kept in their pair room`)
        note = ec.resource.expand('[A group text with ${count} numbers, kept here: more new groups came from this number today than are opened]',
          '', { count: groupNumbers.length + 1 })
        groupNumbers = null
      } else {
        ec.transaction.runRequireNew(null, 'The new group text was not counted', () => countSent([senderKey, numberKey], day, 1))
      }
    }
  }
  const keyword = keywordOf(p.text)
  const sub = (name, parameters) => {
    const out = ec.service.sync().name(name).parameters(parameters).requireNewTransaction(true).disableAuthz().call() || {}
    if (ec.message.hasError()) throw new Error(ec.message.errorsString)
    return out
  }
  // a STOP or START is applied once for its message (note#SmsOptSignal, signal:text:<messageId>), so a copy of the
  // webhook the replay cache no longer holds (a provider whose signature has no time: Twilio) does not change the
  // opt-out again after a later keyword; HELP changes no opt-out
  if (keyword === 'HELP') sub('org.moqui.call.SmsServices.note#SmsKeyword', { ourNumber: ours, theirNumber: theirs, keyword })
  else if (keyword) sub('org.moqui.call.SmsServices.note#SmsOptSignal', { chatBridgeId: p.chatBridgeId,
    eventId: 'text:' + String(p.messageId), ourNumber: ours, theirNumber: theirs, keyword, originMillis: p.originMillis })
  // a room's text member (plans/archive/Comms-Messaging.md §18.3 phase 18): a pair text from a number that is one on ours goes to
  // its room as the member, unjudged (a moderator added it with its consent); STOP takes it out, HELP is answered. A route
  // that fails, or a room that refuses the text, leaves it to the pair room below
  if (!groupNumbers && !threadList) {
    const routed = memberText(p, ours, theirs, keyword, sub)
    if (routed) return routed
  }
  // a new pair room: at most channels@new-pair-rooms-per-day a day for one of our numbers are opened to its users, so
  // outside senders rotating numbers cannot fill everyone's room list (SEC-COM-91). Past it the text is kept, never
  // lost, in a room held out of every user's sight with no push (as spam is: Not spam brings it back), and the voice
  // admins hear of it once a day. A keyword above is kept whatever the cap.
  let held = false
  if (!groupNumbers && !threadList) {
    const pairRooms = Number(ec.factory.getConfValue('channels@new-pair-rooms-per-day') || 0)
    const known = find(MAPPING).condition('chatBridgeId', p.chatBridgeId).condition('externalRoomId', pairKey(ours, pairTheirs))
      .condition('thruDate', null).count() > 0
    if (!known && pairRooms > 0) {
      const day = today()
      const pairsKey = 'pairs:' + ours
      if (sentToday(pairsKey, day) >= pairRooms) {
        held = true
        ec.logger.warn(`SMS ${p.messageId}: a text from a new number ${theirs} to ${ours} past the day's ${pairRooms} new conversations; held`)
        const overKey = 'pairs-held:' + ours
        const first = sentToday(overKey, day) === 0
        // the first held one of the day tells the admins, in the count's own transaction: the count and the notice are
        // kept or lost together (a notice goes out when its transaction commits), so a failed notice is tried again by
        // the next held text; either failure is logged and the text is still kept
        try {
          ec.transaction.runRequireNew(null, 'The held conversation was not counted', () => {
            countSent([overKey], day, 1)
            // the title's names are the message's: a number is never part of the template
            if (first) ec.makeNotificationMessage().topic('VoiceAlert').userGroupId((one(POLICY, { voicePolicyId: 'DEFAULT' }) || {}).alertUserGroupId)
              .message({ kind: 'newConversationsHeld', ourNumber: ours, cap: pairRooms })
              .title('New text conversations on ${ourNumber} are held: more than ${cap} came today').send()
          })
        } catch (err) {
          ec.logger.error(`SMS ${p.messageId}: the held conversation was not counted, or the admins not told of it: ${err && err.message ? err.message : err}`)
        }
      } else {
        ec.transaction.runRequireNew(null, 'The new conversation was not counted', () => countSent([pairsKey], day, 1))
      }
    }
  }
  // the blocks and the spam filter (SmsSpam.js judge, in a transaction of its own): what each user's room is (in sight,
  // blocked, spam); one that fails lets the text in unfiltered
  let verdict = { memberFilterMap: {}, spam: false, judged: false }
  try {
    verdict = sub('org.moqui.call.SmsSpamServices.judge#SmsText', { chatBridgeId: p.chatBridgeId, ourNumber: ours, theirNumber: theirs,
      pairNumber: pairTheirs, groupNumbers, text: p.text })
  } catch (err) {
    ec.logger.error(`SMS ${p.messageId}: not judged for spam or blocks, taken in: ${err && err.message ? err.message : err}`)
    ec.message.clearErrors()
  }
  if (held) {
    verdict.memberFilterMap = Object.assign({}, verdict.memberFilterMap)
    for (const userId of usersOf(number)) verdict.memberFilterMap[userId] = verdict.memberFilterMap[userId] || 'CmfSpam'
    note = note || ec.l10n.localize('[Held: more new conversations came to this number today than are opened]')
  }
  const pair = sub('org.moqui.call.SmsServices.ensure#PairRoom', groupNumbers ? { ourNumber: ours, theirNumberList: groupNumbers,
    memberFilterMap: verdict.memberFilterMap } : { ourNumber: ours, theirNumber: pairTheirs, memberFilterMap: verdict.memberFilterMap })
  if (!pair.chatRoomId) return { outcome: 'ignored', reasonCode: pair.reasonCode || 'noMessaging' }
  const item = { itemId: String(p.messageId), type: 'message', externalRoomId: pair.externalRoomId, externalEventId: String(p.messageId),
    externalUserId: theirs, displayName: theirs, text: note ? note + (p.text ? '\n' + p.text : '') : p.text || null, originDate: p.originMillis != null ? Number(p.originMillis) : null, archived: p.archived === true,
    media: Array.from(p.mediaList || []).map((file) => ({ url: file.url, contentType: file.contentType || null, fileName: file.fileName || null,
      maxBytes: file.maxBytes != null ? Number(file.maxBytes) : null })) }
  // RCS (the adapter's metadata): a place and a tapped suggestion kept on the message; a place with no words says where
  const extra = p.metadata && typeof p.metadata === 'object' ? p.metadata : null
  if (extra || keyword) item.metadata = Object.assign({}, extra, keyword ? { keyword } : {})
  if (extra && extra.location && !item.text) item.text = placeText(extra.location)
  const out = ec.service.sync().name('org.moqui.chat.ChatBridgeServices.ingest#Event').parameters({ chatBridgeId: p.chatBridgeId,
    transactionId: String(p.eventId), transportVerified: true, itemList: [item] }).disableAuthz().call() || {}
  if (ec.message.hasError()) return { outcome: 'failed', reasonCode: out.reasonCode || 'failed' }
  const first = Array.from(out.outcomeList || [])[0] || {}
  if (first.outcome === 'rejected') ec.logger.warn(`SMS ${p.messageId} on ${p.chatBridgeId} was rejected: ${first.reasonCode} ${first.message || ''}`)
  // the rules a spam text matched count it, and its number keeps the verdict; a failure is logged
  if (verdict.spam && first.outcome === 'accepted' && out.duplicate !== true) {
    try {
      sub('org.moqui.call.SmsSpamServices.note#SmsJudged', { theirNumber: theirs, score: verdict.score, reasons: verdict.reasons })
    } catch (err) {
      ec.logger.error(`SMS ${p.messageId}: its spam verdict was not kept: ${err && err.message ? err.message : err}`)
      ec.message.clearErrors()
    }
  }
  // the conversation of a new outside party filed on a record by the apps (external-conversation), until one did it; not
  // while it is spam (Not spam and the next text file it)
  if (first.outcome === 'accepted' && first.eventSeq != null && out.duplicate !== true && pair.chatRoomBridgeId && !verdict.spam && !held) {
    const mapping = one(MAPPING, { chatRoomBridgeId: pair.chatRoomBridgeId })
    if (mapping && !mapping.filedDate) {
      try {
        ec.service.sync().name('org.moqui.chat.ChatBridgeServices.file#ExternalConversation').parameters({ chatRoomBridgeId: pair.chatRoomBridgeId,
          eventSeq: first.eventSeq }).disableAuthz().call()
      } catch (err) {
        ec.logger.error(`SMS ${p.messageId}: its conversation was not filed: ${err && err.message ? err.message : err}`)
      }
      ec.message.clearErrors()
    }
  }
  // a shared place (Comms-Messaging §18.3 phase 20): the message is a location, its card as a sent one's; the text stays
  // when it fails
  if (first.outcome === 'accepted' && first.eventSeq != null && out.duplicate !== true && extra && extra.location) {
    sideStep(`SMS ${p.messageId}: its place`, 'org.moqui.chat.ChatLocationServices.mark#Location', { chatRoomId: pair.chatRoomId,
      eventSeq: first.eventSeq, location: extra.location })
  }
  // a one-time code (Comms-Messaging §18.3 phase 21): kept on the message for its Copy, and its delete after a day when
  // everyone in the room asks; the text stays when it fails
  if (first.outcome === 'accepted' && first.eventSeq != null && out.duplicate !== true && item.text) {
    sideStep(`SMS ${p.messageId}: its code`, 'org.moqui.chat.ChatPrivacyServices.mark#OneTimeCode', { chatRoomId: pair.chatRoomId,
      eventSeq: first.eventSeq, text: item.text })
  }
  // an RCS reply to a suggestion (Comms-Messaging §18.3 phase 13): its postback on the message, for the app that sent
  // the buttons (a SECA on note#SuggestionReply); the text stays when it fails
  if (first.outcome === 'accepted' && first.eventSeq != null && out.duplicate !== true && extra && extra.postback) {
    try {
      ec.service.sync().name('org.moqui.chat.ChatRichServices.note#SuggestionReply').parameters({ chatRoomId: pair.chatRoomId,
        eventSeq: first.eventSeq, postback: String(extra.postback), chatBridgeId: p.chatBridgeId }).disableAuthz().call()
    } catch (err) {
      ec.logger.error(`SMS ${p.messageId}: its suggestion reply was not noted: ${err && err.message ? err.message : err}`)
    }
    if (ec.message.hasError()) {
      ec.logger.error(`SMS ${p.messageId}: its suggestion reply was not noted: ${ec.message.errorsString}`)
      ec.message.clearErrors()
    }
  }
  // a webhook sent again answers as the first did, as a duplicate
  return { outcome: out.duplicate === true ? 'duplicate' : first.outcome || 'waiting', reasonCode: first.reasonCode || null, message: first.message || null,
    duplicate: out.duplicate === true, chatRoomId: pair.chatRoomId, eventSeq: first.eventSeq ?? null }
}

/**
 * A text the number's owner sent from another app of theirs (receive with ownerEcho: a JMP account's sent carbon,
 * plans/JMP-Chat2.md JC1): their message in the pair room, never judged, keyword-checked, counted or sent again.
 * ingest#Event takes it as the bridge owner's (ownerEcho), only on a bridge with an owner.
 */
function receiveOwn(p, ours, theirs) {
  const pair = ec.service.sync().name('org.moqui.call.SmsServices.ensure#PairRoom').parameters({ ourNumber: ours, theirNumber: theirs })
    .requireNewTransaction(true).disableAuthz().call() || {}
  if (ec.message.hasError()) return { outcome: 'failed', reasonCode: pair.reasonCode || 'failed' }
  if (!pair.chatRoomId) return { outcome: 'ignored', reasonCode: pair.reasonCode || 'noMessaging' }
  const item = { itemId: String(p.messageId), type: 'message', externalRoomId: pair.externalRoomId, externalEventId: String(p.messageId),
    externalUserId: ours, displayName: ours, text: p.text || null, originDate: p.originMillis != null ? Number(p.originMillis) : null, archived: p.archived === true,
    ownerEcho: true, media: Array.from(p.mediaList || []).map((file) => ({ url: file.url, contentType: file.contentType || null,
      fileName: file.fileName || null, maxBytes: file.maxBytes != null ? Number(file.maxBytes) : null })) }
  const out = ec.service.sync().name('org.moqui.chat.ChatBridgeServices.ingest#Event').parameters({ chatBridgeId: p.chatBridgeId,
    transactionId: String(p.eventId), transportVerified: true, itemList: [item] }).disableAuthz().call() || {}
  if (ec.message.hasError()) return { outcome: 'failed', reasonCode: out.reasonCode || 'failed' }
  const first = Array.from(out.outcomeList || [])[0] || {}
  if (first.outcome === 'rejected') ec.logger.warn(`SMS ${p.messageId} (the owner's) on ${p.chatBridgeId} was rejected: ${first.reasonCode} ${first.message || ''}`)
  return { outcome: out.duplicate === true ? 'duplicate' : first.outcome || 'waiting', reasonCode: first.reasonCode || null, message: first.message || null,
    duplicate: out.duplicate === true, chatRoomId: pair.chatRoomId, eventSeq: first.eventSeq ?? null }
}

/** A text member's text (receive): into its room, or null for the pair room (no member, a failure, a refusal). */
function memberText(p, ours, theirs, keyword, sub) {
  let mapping = null
  try {
    mapping = ec.resource.script(SMS_ROOM).execute('routeOf', { chatBridgeId: p.chatBridgeId, ourNumber: ours, theirNumber: theirs }).mapping || null
  } catch (err) {
    ec.logger.error(`SMS ${p.messageId}: the text member's room was not found, kept in the pair room: ${err && err.message ? err.message : err}`)
    ec.message.clearErrors()
    return null
  }
  if (!mapping) return null
  if (keyword === 'STOP' || keyword === 'HELP') {
    try {
      sub('org.moqui.call.SmsRoomServices.note#MemberKeyword', { chatRoomBridgeId: mapping.chatRoomBridgeId, keyword })
    } catch (err) {
      // the pair is opted out all the same: nothing more is sent
      ec.logger.error(`SMS ${p.messageId}: the text member's ${keyword} was not applied to its room: ${err && err.message ? err.message : err}`)
      ec.message.clearErrors()
    }
    return { outcome: 'noted', reasonCode: null, message: null, duplicate: false, chatRoomId: mapping.chatRoomId, eventSeq: null }
  }
  const item = { itemId: String(p.messageId), type: 'message', externalRoomId: mapping.externalRoomId, externalEventId: String(p.messageId),
    externalUserId: theirs, displayName: theirs, text: p.text || null, originDate: p.originMillis != null ? Number(p.originMillis) : null, archived: p.archived === true,
    media: Array.from(p.mediaList || []).map((file) => ({ url: file.url, contentType: file.contentType || null, fileName: file.fileName || null,
      maxBytes: file.maxBytes != null ? Number(file.maxBytes) : null })) }
  // a transaction of its own name, so a refused text can still go to the pair room as the provider's transaction
  const out = ec.service.sync().name('org.moqui.chat.ChatBridgeServices.ingest#Event').parameters({ chatBridgeId: p.chatBridgeId,
    transactionId: 'member:' + String(p.eventId), transportVerified: true, itemList: [item] }).disableAuthz().call() || {}
  if (ec.message.hasError()) return { outcome: 'failed', reasonCode: out.reasonCode || 'failed' }
  const first = Array.from(out.outcomeList || [])[0] || {}
  if (first.outcome === 'rejected') {
    ec.logger.warn(`SMS ${p.messageId}: the text member's room refused it (${first.reasonCode}); kept in the pair room`)
    return null
  }
  return { outcome: out.duplicate === true ? 'duplicate' : first.outcome || 'waiting', reasonCode: first.reasonCode || null, message: first.message || null,
    duplicate: out.duplicate === true, chatRoomId: mapping.chatRoomId, eventSeq: first.eventSeq ?? null }
}

// ---------- the system's own texts ----------

/** A number from send#SmsMessage's parts: contactNumber as it is when it starts with +, else the country and area codes before it. */
function contactOf(p) {
  const contact = String(p.contactNumber || '').trim()
  if (contact.startsWith('+')) return contact
  const digits = (value) => String(value || '').replace(/\D/g, '')
  return '+' + digits(p.countryCode || '1') + digits(p.areaCode) + digits(contact)
}

/**
 * org.moqui.SmsServices.send#SmsMessage: a text from fromNumber (the system's number, VoicePolicy.smsSystemNumber, when
 * empty) to the contact number, sent by userId when given (their grants and limits; else the system's), straight to the
 * provider and kept in no room. rich: a text with buttons or a card (no pictures), checked by normalize#Rich as an app's,
 * sent as cards on business RCS and as its text form elsewhere, in place of message; rcsOnly as send#BridgeDirect's.
 * successful, messageId (the provider's), errorMessage and reasonCode; a refusal is also an
 * error. deliveryOutcome, as send#EmailTemplate's, for a caller that keeps its own ledger: retryable (the day's limit, or
 * the provider asked to try later), permanent (refused before the provider, or by it), uncertain (the provider's answer
 * was lost: it may have been sent, so it is never sent again on its own).
 */
function sendMessage(p) {
  const fail = (reasonCode, message, deliveryOutcome) => {
    ec.message.addError(message)
    return { successful: false, messageId: null, errorMessage: message, reasonCode, deliveryOutcome: deliveryOutcome || 'permanent' }
  }
  // a rich message (plans/archive/Comms-Messaging2.md §1): checked first, as an app's and with no files, so a bad one counts for
  // nothing; its text form is the text, which every network but business RCS sends
  let rich = null
  if (p.rich != null && typeof p.rich === 'object' && Object.keys(p.rich).length) {
    const checked = ec.service.sync().name('org.moqui.chat.ChatRichServices.normalize#Rich').parameters({ rich: p.rich, attachmentTypeList: [],
      allowProviderContent: true }).disableAuthz().call() || {}
    if (ec.message.hasError()) {
      const message = ec.message.errorsString
      ec.message.clearErrors()
      return fail(checked.reasonCode || 'badRich', message)
    }
    rich = checked.rich
  } else if (blank(p.message)) return fail('empty', ec.l10n.localize('A text needs its words'))
  const fromNumber = blank(p.fromNumber) ? smsPolicy().smsSystemNumber : p.fromNumber
  if (blank(fromNumber)) return fail('noMessaging', ec.l10n.localize('No number to send texts from: set the system number in Voice, Fraud'))
  // the system's own texts never go from a JMP number, a person's (plans/archive/JMP-Chat.md D-J6)
  const sender = one(NUMBER, { phoneNumber: voice('toE164', { phoneNumber: fromNumber }).number || fromNumber })
  if (sender && isJmpNumber(sender)) return fail('jmpNoAutomation', ec.l10n.localize('The system does not text from a JMP number, a person\'s number'))
  // checked and counted in a transaction of its own (its lock is not held while the provider answers)
  const check = ec.service.sync().name('org.moqui.call.SmsServices.check#SmsSend').parameters({ fromNumber, toNumber: contactOf(p),
    userId: p.userId || null, isPromotional: p.isPromotional, reserve: true }).requireNewTransaction(true).disableAuthz().call() || {}
  if (ec.message.hasError()) return fail('failed', ec.message.errorsString, 'retryable')
  if (!check.allowed) return fail(check.reasonCode, check.message, check.reasonCode === 'dailyLimit' ? 'retryable' : 'permanent')
  const out = ec.service.sync().name('org.moqui.chat.ChatBridgeServices.send#BridgeDirect').parameters({ chatBridgeId: check.chatBridgeId,
    externalRoomId: pairKey(check.ourNumber, check.theirNumber), text: String(p.message || ''), rich, senderUserId: p.userId || null,
    rcsOnly: p.rcsOnly === true || p.rcsOnly === false ? p.rcsOnly : null }).disableAuthz().call() || {}
  if (out.outcome !== 'accepted' && out.outcome !== 'uncertain') {
    ec.service.sync().name('org.moqui.call.SmsServices.release#SmsSend').parameters({ userId: p.userId || null, counterDay: check.counterDay,
      fromNumber: check.ourNumber, isPromotional: p.isPromotional }).requireNewTransaction(true).disableAuthz().call()
  }
  if (out.outcome === 'accepted') return { successful: true, messageId: out.remoteEventId || null, errorMessage: null, reasonCode: null, deliveryOutcome: null }
  ec.logger.warn(`A text to ${check.theirNumber} was not sent: ${out.reasonCode || out.outcome} ${out.error || ''}`)
  return fail(out.reasonCode || out.outcome || 'failed', out.outcome === 'uncertain'
    ? ec.l10n.localize('The text may not have been sent; the provider did not answer') : String(out.error || ec.l10n.localize('The text was not sent')),
  out.outcome === 'uncertain' ? 'uncertain' : out.outcome === 'retry' ? 'retryable' : 'permanent')
}

/**
 * org.moqui.SmsServices.check#SystemSender: whether the system has a number to text from, as sendMessage picks it with no
 * fromNumber: VoicePolicy.smsSystemNumber, on a messaging bridge that is on and not a person's JMP number.
 */
function systemSender() {
  const fromNumber = smsPolicy().smsSystemNumber
  const number = fromNumber ? one(NUMBER, { phoneNumber: voice('toE164', { phoneNumber: fromNumber }).number || fromNumber }) : null
  if (!number || blank(number.messagingBridgeId) || isJmpNumber(number)) return { available: false }
  const bridge = one(BRIDGE, { chatBridgeId: number.messagingBridgeId })
  return { available: !!bridge && bridge.statusId !== 'CbsDisabled' }
}

// ---------- the user's numbers ----------

/** The numbers the current user may text from, with their descriptions. */
function myTextNumbers() {
  const me = ec.user.userId
  if (!me) return { numberList: [] }
  return { numberList: textNumbersOf(me).map((n) => ({ phoneNumber: n.phoneNumber, description: n.description || null })) }
}

/** At most this many numbers are named in one find#PhoneNames, and this many an hour for one user. */
const NAMES_MAX = 50
const NAMES_PER_HOUR = 600

/** Whether the number is one of a phone room the user is in (a pair's or a group's mapping), so it may be named. */
function inMyPhoneRoom(me, number) {
  // a text member's mapping (ours/theirs#room) names its number as a pair's does
  const mappings = Array.from(find(MAPPING).condition('externalRoomId', 'like', '%' + number + '%').condition('thruDate', null).list())
    .filter((m) => String(m.externalRoomId).split('#')[0].split('/')[1]?.split(',').includes(number))
  return mappings.some((m) => find(MEMBER).condition({ chatRoomId: m.chatRoomId, userId: me }).condition('leftDate', null).count() > 0)
}

/**
 * The names of outside numbers for the current user (plans/archive/Comms-Messaging.md §9, Phone book): what the call-context
 * providers of the apps the user may open say of each (ShellServices.call#Providers, as this user, the first contact's
 * name), for the phone rooms' names. Only a number of a phone room the user is in is asked; a number no app knows is
 * left out; past NAMES_PER_HOUR numbers an hour, none (reasonCode rateLimited). Out: nameMap (number to name).
 */
function phoneNames(p) {
  const me = ec.user.userId
  if (!me) return { nameMap: {} }
  // only the numbers of the user's own phone rooms, so the apps' contacts cannot be read by number
  const numbers = numberSet(String(p.numbers || '').split(',').concat(Array.from(p.numberList || []))).slice(0, NAMES_MAX)
    .filter((number) => inMyPhoneRoom(me, number))
  const nameMap = {}
  if (!numbers.length) return { nameMap }
  // at most NAMES_PER_HOUR numbers an hour a user (counted on the distributed cache by user and hour)
  const asked = ec.cache.getCache('moqui.sms.names.asked')
  const hourKey = me + ':' + Math.floor(nowMs() / 3600000)
  const count = Number(asked.get(hourKey) || 0)
  if (count + numbers.length > NAMES_PER_HOUR) return { nameMap, reasonCode: 'rateLimited' }
  asked.put(hourKey, count + numbers.length)
  for (const number of numbers) {
    const answers = ec.service.sync().name('org.moqui.ui.ShellServices.call#Providers')
      .parameters({ hook: 'call-context', parameters: { number } }).call() || {}
    ec.message.clearErrors()
    for (const answer of Array.from(answers.results || [])) {
      const contact = Array.from(answer.contactList || []).find((c) => c && !blank(c.name))
      if (contact) { nameMap[number] = String(contact.name).slice(0, 200); break }
    }
  }
  return { nameMap }
}

const operations = {
  // the users a number of ours reaches (SmsSpam.js)
  usersOf: (p) => {
    const number = blank(p.phoneNumber) ? null : one(NUMBER, { phoneNumber: p.phoneNumber })
    return { userIdList: number ? usersOf(number) : [] }
  },
  // a destination's class refused for userId (international, premium), as check#SmsSend refuses it (SmsRoom.js)
  destinationRefusal: (p) => {
    const dest = voice('classify', { phoneNumber: p.phoneNumber })
    return (dest.number ? destinationRefusal(dest, blank(p.userId) ? null : p.userId) : null) || {}
  },
  ensurePairRoom, pairRoomFor, openPairRoom, checkSend, noteSent, releaseSend, noteKeyword, noteOptSignal, receive, sendMessage, systemSender, myTextNumbers,
  syncNumberRooms, phoneNames,
  keyword: (p) => ({ keyword: keywordOf(p.text) }),
}

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown SMS operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
