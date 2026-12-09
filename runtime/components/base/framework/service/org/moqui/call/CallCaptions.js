// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Live captions of a call (plans/archive/Comms-Framework.md §5.4, §6.4, W6): the policy of org.moqui.call.CallCaptionServices.
// Someone in the call turns captions on or off; the call's media node transcribes (moqui-host rtc/captions.rs), told by
// send#MediaControl after the commit, and tells every leg that captions are on and which provider hears the audio (the
// notice). The checks, in order: the deployment allows captions (calls/captions@enabled), the user is in the call (anyone
// else gets "not found"), the call has not ended, its media is not end-to-end encrypted (the server cannot hear it, and
// captions never downgrade it), and a speech provider is set up. CallCaptions keeps the state; nothing of the audio is
// kept, and the text only when calls/captions@store is true. A phone in the call hears the notice as a prompt instead.
//
// Assist in calls (plans/Machine-Learning.md §2.8, D39): a host turns Assist on (startAssist). It listens through the
// captions (turned on with it, and their notice says Assist listens) and speaks on a voice agent leg (CltAgent, the
// worker hearing only for barge-in). The host always directs it, a member when a host switches them on in the people
// list (setAssistDirector), a guest never; what a director asks their own assistant by name is decided and run by
// hear#CallAssist (moqui-llm call_assist.rs). Stopping the captions stops Assist too.

const SESSION = 'moqui.call.CallSession'
const PARTICIPANT = 'moqui.call.CallParticipant'
const LEG = 'moqui.call.CallLeg'
const CAPTIONS = 'moqui.call.CallCaptions'
const NOTICE = 'moqui.call.CallCaptionsNotice'
const PHONE_LEGS = ['CltPstn', 'CltSipDevice']
/** The agent that answers in calls: the system Assist, by its chat user. */
const ASSIST_AGENT = 'assist'

/** The media protection captions work with: hop-by-hop DTLS-SRTP through the SFU. Anything else is end to end. */
const SERVER_READABLE = ['', 'dtls-srtp']

const find = (entity) => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()

function refuse(reasonCode, text) {
  ec.message.addError(ec.l10n.localize(text))
  return { reasonCode }
}

/** Whether this deployment allows captions at all. */
function enabled() {
  return String(ec.factory.getConfValue('calls/captions@enabled') || '').trim() === 'true'
}

/** Whether the call's media can be heard by the server: not end-to-end encrypted. */
function serverReadable(session) {
  return SERVER_READABLE.includes(String(session.encryptionMode || '').trim())
}

/** The user's participation in the call when they are in it now (admitted, with an answered leg). */
function inCall(session, userId) {
  if (!userId) return null
  const participant = one(PARTICIPANT, { callSessionId: session.callSessionId, userId })
  if (!participant || ['CasRevoked', 'CasDenied', 'CasWaiting'].includes(participant.admissionStatusId)) return null
  const answered = find(LEG).condition({ callParticipantId: participant.callParticipantId, statusId: 'ClsAnswered' }).count()
  return answered > 0 ? participant : null
}

function state(session) {
  const row = session ? one(CAPTIONS, { callSessionId: session.callSessionId }) : null
  const on = !!row && row.captionsOn === 'Y' && session.statusId !== 'CssEnded'
  return {
    on,
    providerLabel: on ? row.providerLabel || null : null,
    local: on ? row.providerLocal === 'Y' : false,
    startedByUserId: on ? row.startedByUserId || null : null,
    // Assist listens through the captions (§2.8)
    assist: on && row.assistOn === 'Y',
  }
}

/** Whether the user is an admitted host of the call. */
function isHost(session, userId) {
  const participant = userId ? one(PARTICIPANT, { callSessionId: session.callSessionId, userId }) : null
  return !!participant && participant.roleEnumId === 'CprHost' && participant.admissionStatusId === 'CasAdmitted'
}

/** The voice agent's worker (calls/agent@url): Assist's voice needs one. */
function voiceSet() {
  return String(ec.factory.getConfValue('calls/agent@url') || '').trim() !== ''
}

/** The checks shared by start and stop; a refusal, or the locked session. */
function check(callSessionId, forStart) {
  if (!enabled()) return { refusal: refuse('captionsOff', 'Captions are turned off on this server') }
  const userId = ec.user.userId
  if (!userId) return { refusal: refuse('notSignedIn', 'Sign in to use captions') }
  const session = callSessionId ? find(SESSION).condition('callSessionId', callSessionId).forUpdate(true).one() : null
  if (!session || !inCall(session, userId)) return { refusal: refuse('notFound', 'Call not found') }
  if (session.statusId === 'CssEnded') return { refusal: refuse('callEnded', 'The call has ended') }
  if (forStart && !serverReadable(session)) {
    return { refusal: refuse('encrypted', 'This call is end-to-end encrypted, so it cannot have captions') }
  }
  if (forStart && !session.mediaNodeId) return { refusal: refuse('mediaUnavailable', 'The call has no media server') }
  return { session, userId }
}

/** The live speech binding (transcribe-live, else transcribe) the media node's captions use. */
function provider() {
  return ec.service.sync().name('org.moqui.call.SpeechServices.get#SpeechProvider')
    .parameters({ feature: 'transcribe-live' }).disableAuthz().call() || {}
}

function control(session, message) {
  ec.service.sync().name('org.moqui.call.CallServices.send#MediaControl').parameters({
    mediaNodeId: session.mediaNodeId, message: Object.assign({ callSessionId: session.callSessionId }, message),
  }).disableAuthz().call()
}

/** Tells everyone in the call, on chatUser:<userId> after the commit: their tabs show the notice or take it down. */
function pushState(session, captions) {
  const userIds = Array.from(find(PARTICIPANT).condition('callSessionId', session.callSessionId).list())
    .map((p) => p.userId).filter((id) => id)
  for (const userId of new Set(userIds)) {
    ec.service.sync().name('org.moqui.chat.ChatServices.push#Signal').parameters({
      topic: 'chatUser:' + userId, userIdList: [userId],
      message: { kind: 'call', action: 'captions', callSessionId: session.callSessionId, captions },
    }).disableAuthz().call()
  }
}

/**
 * A leg gets the captions notice (row: the CallCaptions turned on), logged as a CallCaptionsNotice once per turning on: a
 * phone hears it as a prompt (VoiceServices.notify#PhoneLeg), a browser has the rtc frame from the media node.
 */
function noticeLeg(row, leg) {
  if (one(NOTICE, { callSessionId: row.callSessionId, callLegId: leg.callLegId, captionsStartedDate: row.startedDate })) return
  const phone = PHONE_LEGS.includes(leg.legTypeEnumId)
  const notice = ec.entity.makeValue(NOTICE)
  notice.setSequencedIdPrimary()
  notice.setFields({
    callSessionId: row.callSessionId, callParticipantId: leg.callParticipantId || null, callLegId: leg.callLegId,
    captionsStartedDate: row.startedDate, noticeDate: ec.user.nowTimestamp, noticeMethodEnumId: phone ? 'CnmVoice' : 'CnmWeb',
    providerLabel: row.providerLabel || null, providerLocal: row.providerLocal || null,
  }, true, null, null)
  notice.create()
  if (phone) {
    ec.service.sync().name('org.moqui.call.VoiceServices.notify#PhoneLeg')
      .parameters({ callLegId: leg.callLegId, notice: 'captions' }).disableAuthz().call()
  }
}

/** Every leg in the call gets the notice (captions just turned on); one that joins later gets it from legJoined. */
function noticeLegs(session, row) {
  for (const leg of find(LEG).condition({ callSessionId: session.callSessionId, statusId: 'ClsAnswered' }).list()) noticeLeg(row, leg)
}

/** Internal (Calls.js): a leg joined while captions are on: its notice, logged. */
function legJoined({ callSessionId, callLegId }) {
  const row = callSessionId ? one(CAPTIONS, { callSessionId }) : null
  if (!row || row.captionsOn !== 'Y') return {}
  const leg = callLegId ? one(LEG, { callLegId }) : null
  if (!leg || leg.callSessionId !== callSessionId || leg.statusId !== 'ClsAnswered') return {}
  noticeLeg(row, leg)
  return {}
}

/**
 * Captions on for the call as userId (or, on already, the notice again), with Assist's fields set when `assist` is
 * given ({ legId, userId }, or false to turn it off); the media node is told once, Assist's listening with it. Out: a
 * refusal, or { repeated } (the captions were on already).
 */
function turnOn(session, userId, assist) {
  const callSessionId = session.callSessionId
  const speech = provider()
  if (!speech.available) {
    return { refusal: refuse('noProvider', 'Captions need a speech to text provider: ' + (speech.errorText || 'none is set up')) }
  }
  let row = one(CAPTIONS, { callSessionId })
  const repeated = !!row && row.captionsOn === 'Y'
  const isNew = !row
  if (!row) {
    row = ec.entity.makeValue(CAPTIONS)
    row.set('callSessionId', callSessionId)
  }
  if (!repeated) {
    row.setFields({ captionsOn: 'Y', startedByUserId: userId, startedDate: ec.user.nowTimestamp,
      stoppedByUserId: null, stoppedDate: null }, true, null, null)
  }
  row.setFields({ providerLabel: speech.providerLabel || null, providerLocal: speech.local ? 'Y' : 'N' }, true, null, null)
  if (assist) row.setFields({ assistOn: 'Y', assistLegId: assist.legId, assistStartedByUserId: assist.userId }, true, null, null)
  else if (assist === false) row.setFields({ assistOn: 'N', assistLegId: null, assistStartedByUserId: null }, true, null, null)
  if (!isNew) row.update()
  else row.create()
  // the media node starts (or, repeated, sends the notice again); its quota is the user's who turned them on
  control(session, { action: 'startCaptions', userId: row.startedByUserId || userId, provider: speech.providerLabel || '',
    local: !!speech.local, assist: row.assistOn === 'Y' })
  if (!repeated) noticeLegs(session, row)
  return { repeated }
}

function start({ callSessionId }) {
  const checked = check(callSessionId, true)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  const on = turnOn(session, userId)
  if (on.refusal) return on.refusal
  const captions = state(session)
  if (!on.repeated) pushState(session, captions)
  return { captions, repeated: on.repeated }
}

/** Assist's leg leaves the call (its row says which); failure tolerant: a leg already gone is fine. */
function leaveAssist(row) {
  if (!row.assistLegId) return
  ec.service.sync().name('org.moqui.call.CallAgentServices.leave#AgentLeg')
    .parameters({ callLegId: row.assistLegId, reason: 'assistOff' }).disableAuthz().call()
  ec.message.clearErrors()
}

function stop({ callSessionId }) {
  const checked = check(callSessionId, false)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  const row = one(CAPTIONS, { callSessionId })
  if (!row || row.captionsOn !== 'Y') return { captions: state(session), repeated: true }
  // Assist hears through the captions: it stops with them
  if (row.assistOn === 'Y') leaveAssist(row)
  row.setFields({ captionsOn: 'N', stoppedByUserId: userId, stoppedDate: ec.user.nowTimestamp,
    assistOn: 'N', assistLegId: null, assistStartedByUserId: null }, true, null, null)
  row.update()
  if (session.mediaNodeId) control(session, { action: 'stopCaptions' })
  const captions = state(session)
  pushState(session, captions)
  return { captions, repeated: false }
}

/** The Assist agent's chat user as an agent member of the room, added as the host (the room's rules decide). */
function ensureAssistMember(roomId, chatUserId) {
  const member = one('moqui.chat.ChatRoomMember', { chatRoomId: roomId, userId: chatUserId })
  if (member && member.roleEnumId === 'CmrAgent' && !member.leftDate) return null
  ec.service.sync().name('org.moqui.chat.ChatServices.add#Member').parameters({ chatRoomId: roomId, userId: chatUserId,
    roleEnumId: 'CmrAgent', agentRef: 'org.moqui.agent.AgentServices.handle#ChatMessage' }).call()
  if (!ec.message.hasError()) return null
  const errors = ec.message.errorsString
  ec.message.clearErrors()
  return refuse('noRoom', 'Assist could not join the call\'s chat: ' + errors)
}

/** start#CallAssist: a host turns Assist on in the call (captions with it). */
function startAssist({ callSessionId }) {
  const checked = check(callSessionId, true)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  if (!isHost(session, userId)) return refuse('notAllowed', 'Only a host turns Assist on in a call')
  if (!session.chatRoomId) return refuse('noRoom', 'Assist answers in the call\'s chat, and this call has none')
  if (!voiceSet()) return refuse('noVoice', 'Assist needs a voice in calls, and calls/agent@url is not set')
  const agent = one('moqui.agent.AgentDefinition', { agentId: ASSIST_AGENT })
  if (!agent || agent.disabled === 'Y' || !agent.chatUserId) return refuse('noAssist', 'Assist is not set up on this server')
  const row = one(CAPTIONS, { callSessionId })
  if (row && row.captionsOn === 'Y' && row.assistOn === 'Y') return { captions: state(session), repeated: true }
  const notMember = ensureAssistMember(session.chatRoomId, agent.chatUserId)
  if (notMember) return notMember
  // its voice: an agent leg whose worker hears only for barge-in (captions hear the call); its speech is the host's
  const joined = ec.service.sync().name('org.moqui.call.CallAgentServices.join#AgentLeg').parameters({
    callSessionId, agentUserId: agent.chatUserId, principalUserId: userId, sessionOptions: { hear: 'barge' },
    eventList: [] }).disableAuthz().call() || {}
  if (joined.reasonCode || !joined.callLegId) {
    const errors = ec.message.hasError() ? ec.message.errorsString : 'its leg was not made'
    ec.message.clearErrors()
    return refuse(joined.reasonCode || 'mediaUnavailable', 'Assist could not join the call: ' + errors)
  }
  const on = turnOn(session, userId, { legId: joined.callLegId, userId })
  if (on.refusal) return on.refusal
  const captions = state(session)
  pushState(session, captions)
  return { captions, repeated: false }
}

/** stop#CallAssist: a host turns Assist off; the captions stay on. */
function stopAssist({ callSessionId }) {
  const checked = check(callSessionId, false)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  if (!isHost(session, userId)) return refuse('notAllowed', 'Only a host turns Assist off in a call')
  const row = one(CAPTIONS, { callSessionId })
  if (!row || row.captionsOn !== 'Y' || row.assistOn !== 'Y') return { captions: state(session), repeated: true }
  leaveAssist(row)
  const on = turnOn(session, row.startedByUserId || userId, false)
  if (on.refusal) {
    // no provider now: Assist is off all the same
    ec.message.clearErrors()
    row.setFields({ assistOn: 'N', assistLegId: null, assistStartedByUserId: null }, true, null, null)
    row.update()
  }
  const captions = state(session)
  pushState(session, captions)
  return { captions, repeated: false }
}

/** set#CallAssistDirector: a host switches a signed-in member on or off as a director of Assist (D39). */
function setAssistDirector({ callSessionId, callParticipantId, director }) {
  const checked = check(callSessionId, false)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  if (!isHost(session, userId)) return refuse('notAllowed', 'Only a host chooses who directs Assist')
  const participant = callParticipantId ? one(PARTICIPANT, { callParticipantId }) : null
  if (!participant || participant.callSessionId !== callSessionId) return refuse('notFound', 'That person is not in the call')
  if (participant.roleEnumId !== 'CprMember' || !participant.userId || participant.identityKindEnumId === 'CikGuest' ||
      participant.admissionStatusId !== 'CasAdmitted') {
    return refuse('notAllowed', participant.roleEnumId === 'CprHost' ? 'A host always directs Assist'
      : 'Only a member signed in to the call can direct Assist')
  }
  const on = director === true || director === 'true' || director === 'Y'
  participant.set('assistDirector', on ? 'Y' : 'N')
  participant.update()
  return { assistDirector: on }
}

/** What the user's call view shows: whether the CC button is there (allowed), and whether captions are on. */
function getState({ callSessionId }) {
  const userId = ec.user.userId
  const session = callSessionId ? one(SESSION, { callSessionId }) : null
  if (!session || !inCall(session, userId)) return { captions: { allowed: false, on: false }, reasonCode: 'notFound' }
  const current = state(session)
  const reasonCode = !enabled() ? 'captionsOff' : !serverReadable(session) ? 'encrypted'
    : session.statusId === 'CssEnded' ? 'callEnded' : null
  // the Assist button: a host, where captions may be on, with a chat room and a voice
  const assistAllowed = !reasonCode && !!session.chatRoomId && voiceSet() && isHost(session, userId)
  return { captions: Object.assign({ allowed: !reasonCode, assistAllowed }, current), reasonCode }
}

const operations = { start, stop, getState, legJoined, startAssist, stopAssist, setAssistDirector }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown caption operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
