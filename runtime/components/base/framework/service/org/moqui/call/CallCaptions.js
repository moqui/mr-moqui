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
// Assist in calls (plans/archive/Machine-Learning.md §2.8, D39): a host turns Assist on (startAssist). It listens
// through the captions (turned on with it, and their notice says Assist listens) and speaks on a voice agent leg
// (CltAgent, the worker hearing only for barge-in). The host always directs it, a member when a host switches them on
// in the people list (setAssistDirector), a guest never; what a director asks their own assistant by name is decided
// and run by hear#CallAssist (moqui-llm call_assist.rs). Stopping the captions stops Assist too, and so does its leg
// leaving the call however it does (assistLeft: its worker gone, a host's removal, the call's end). Turning it off
// takes back the room membership turning it on added. Every leg is told each time it comes on: the media node's notice
// to the browsers, a phone Assist's own prompt (calls/assist@prompt-audio or prompt-text), each logged as a
// CallCaptionsNotice with assist Y.
//
// A kept transcript (plans/archive/Machine-Learning.md §2.9, D7): a host turns on "Keep a transcript"
// (startTranscript), or the room's keepCallTranscript does when a host's leg binds (transcriptChange), which runs the
// captions with store: the media node keeps each caption as a CallTranscript row (startCaptions with keep). Every leg
// gets the notice of who keeps it, as the recording's: a CallNoticeConsent row (CnkTranscript) per leg (a phone hears the
// transcript tone, twice under calls/transcript@ack-required, and presses 1 to acknowledge), and the captions' notice
// frame carries it (transcript). Under ack-required nothing is kept while a current leg has not acknowledged; any leg
// withdraws (and acknowledges again), which stops the keeping while it is in the call. A withdrawal holds for its
// party: a leg of the same participant (a rejoin, a reconnect, a move to another device) or phone number that joins
// later starts withdrawn. Off with stopTranscript (a host) or with the captions. The media node keeps the captions, and
// storeCaption holds each to the policy again: only a caption of a leg that allows it now is the transcript's
// (transcriptStartedDate); one kept by calls/captions@store alone is not. The rows expire by
// calls/captions@retention-days (CallRecordings.js expireItem); a document saved from them belongs to the one who saved
// it (CallTranscripts.js).
//
// A guarded account (docs/ai/Guarded-Accounts.md) in the call with no models allowed around it: nobody turns any of this on
// (guardedInCall), and when one joins, all of it goes off before their media comes (guardedJoined).
// Nothing starts again by itself when they leave.

const SESSION = 'moqui.call.CallSession'
const PARTICIPANT = 'moqui.call.CallParticipant'
const LEG = 'moqui.call.CallLeg'
const CAPTIONS = 'moqui.call.CallCaptions'
const NOTICE = 'moqui.call.CallCaptionsNotice'
const TRANSCRIPT_CONSENT = 'moqui.call.CallNoticeConsent'
const TRANSCRIPT = 'moqui.call.CallTranscript'
const TRANSCRIPT_CONSENT_HISTORY = 'moqui.call.CallNoticeConsentHistory'
const WEB_LEGS = ['CltWeb', 'CltGuest']
const isWebLeg = (leg) => WEB_LEGS.includes(leg.legTypeEnumId || 'CltWeb')
/** How often one person consents again after withdrawing, in this long; a withdrawal is always taken (as CallRecordings.js). */
const MAX_CONSENTS_AGAIN = 5
const CONSENTS_AGAIN_MS = 600000
/** The transcript off: the fields of CallCaptions that say it is kept (its startedDate stays: a room's default is used once). */
const TRANSCRIPT_OFF = { transcriptOn: 'N', transcriptPauseReason: null }
const PHONE_LEGS = ['CltPstn', 'CltSipDevice']
/** The agent that answers in calls: the system Assist, by its chat user. */
const ASSIST_AGENT = 'assist'
/** Assist off: the fields of CallCaptions that say it is on (assistStartedDate stays, so a start after it is later). */
const ASSIST_OFF = { assistOn: 'N', assistLegId: null, assistStartedByUserId: null, assistAddedMember: null, assistNodeId: null,
  assistLookOn: 'N', assistWatchOn: 'N', assistLive: 'N' }

/** The media protection captions work with: hop-by-hop DTLS-SRTP through the SFU. Anything else is end to end. */
const SERVER_READABLE = ['', 'dtls-srtp']

const {find, one, toMillis: ms} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const guardedCalls = ec.resource.script('component://framework/service/org/moqui/call/CallGuarded.js')
const accountPolicy = ec.resource.script('component://framework/service/org/moqui/agent/AccountPolicy.js')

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

/** Whether Assist watches in the call: only one that talks has a use for pictures. */
function watches(row) {
  return row.assistOn === 'Y' && row.assistLive === 'Y' && row.assistWatchOn === 'Y'
}

/**
 * The legs Assist may be shown pictures of: of people signed in, on a web page, who did not refuse. A guest's, a phone's and
 * the phone app's are never watched, nor an agent's.
 */
function watchedLegs(callSessionId) {
  const people = new Set(Array.from(find(PARTICIPANT).condition({ callSessionId, admissionStatusId: 'CasAdmitted' }).list())
    .filter((p) => p.userId && p.identityKindEnumId === 'CikLocal' && p.roleEnumId !== 'CprGuest' && p.assistWatchOff !== 'Y')
    .map((p) => p.callParticipantId))
  return Array.from(find(LEG).condition({ callSessionId, statusId: 'ClsAnswered', legTypeEnumId: 'CltWeb' }).list())
    .filter((leg) => people.has(leg.callParticipantId)).map((leg) => leg.callLegId)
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
    // and may look at a shared screen when asked (CallAssistLook.js)
    assistLook: on && row.assistOn === 'Y' && row.assistLookOn === 'Y',
    // and watches while it talks: the shared screen, else the camera of who speaks
    assistWatch: on && watches(row),
    // and talks: who calls it by name needs no name after that until they are quiet
    assistLive: on && row.assistOn === 'Y' && row.assistLive === 'Y',
    // a host keeps a transcript (§2.9)
    transcript: on && row.transcriptOn === 'Y' ? transcriptNotice(row) : null,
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

/**
 * Whether Assist can talk in calls: a model on this server bound to live, places for its conversations, and the built-in
 * speech worker, which holds them. An edge node that has the call's media answers for its own models when Assist joins.
 */
function liveSet() {
  if (!String(ec.factory.getConfValue('calls/agent@url') || '').trim().startsWith('local:')) return {}
  if (!(Number(ec.factory.getConfValue('llm-facade/assist@live-limit')) > 0)) return {}
  const model = ec.service.sync().name('org.moqui.call.SpeechServices.get#SpeechProvider').parameters({ feature: 'live' })
    .disableAuthz().call() || {}
  const available = !!model.available && !!model.local
  return { available, sees: available && model.sees === true }
}

/** Whether the user is a person from outside (EXTERNAL_USER, as Calls.js tells one): they read captions, and start none. */
function isExternal(userId) {
  const out = ec.service.sync().name('org.moqui.chat.ChatServices.get#ExternalUsers')
    .parameter('userIdList', [userId]).disableAuthz().call()
  return out?.anyExternal !== false
}

/** Whether no model works for the current user: from outside, or a guarded account, whatever its policy allows around it. */
function modelsRefused() {
  return isExternal(ec.user.userId) || ec.user.hasPermission('GUARDED_ACCOUNT')
}

/** The refusal while somebody in the call is a guarded account, or null. */
function guardedRefusal(session) {
  return guardedCalls.inCall(session.callSessionId).length === 0 ? null
    : { refusal: refuse('guardedInCall', 'Someone in this call has an account without AI, so it has no captions or transcript') }
}

/** The checks shared by start and stop; a refusal, or the locked session. */
function check(callSessionId, forStart) {
  if (!enabled()) return { refusal: refuse('captionsOff', 'Captions are turned off on this server') }
  const userId = ec.user.userId
  if (!userId) return { refusal: refuse('notSignedIn', 'Sign in to use captions') }
  const session = callSessionId ? find(SESSION).condition('callSessionId', callSessionId).forUpdate(true).one() : null
  if (!session || !inCall(session, userId)) return { refusal: refuse('notFound', 'Call not found') }
  if (session.statusId === 'CssEnded') return { refusal: refuse('callEnded', 'The call has ended') }
  // the models are the server's: whoever starts captions is whom the transcription counts for
  if (forStart && modelsRefused()) {
    return { refusal: refuse('notAllowed', 'Captions are not available to your account: ask somebody else in the call to turn them on') }
  }
  const guarded = forStart ? guardedRefusal(session) : null
  if (guarded) return guarded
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
function pushState(session, captions, stoppedReason = null, quiet = []) {
  const userIds = Array.from(find(PARTICIPANT).condition('callSessionId', session.callSessionId).list())
    .map((p) => p.userId).filter((id) => id)
  for (const userId of new Set(userIds)) {
    ec.service.sync().name('org.moqui.chat.ChatServices.push#Signal').parameters({
      topic: 'chatUser:' + userId, userIdList: [userId],
      message: { kind: 'call', action: 'captions', callSessionId: session.callSessionId,
        captions: stoppedReason && !quiet.includes(userId) ? Object.assign({ stoppedReason }, captions) : captions },
    }).disableAuthz().call()
  }
}

/**
 * A leg gets the captions notice (row: the CallCaptions turned on), logged as a CallCaptionsNotice once per turning on,
 * and once more each time Assist comes on while they are (assist Y, of that assistStartedDate: off and on again in one
 * captions run tells the legs again). A phone hears prompts (VoiceServices.notify#PhoneLeg): the captions' when it was
 * not told of these captions yet, then Assist's own while Assist listens (§2.8); a browser has the rtc frame from the
 * media node. Out: the prompts a phone was played, in order (logged on the notice too).
 */
function noticeLeg(row, leg) {
  const assist = row.assistOn === 'Y'
  const notices = Array.from(find(NOTICE).condition({ callSessionId: row.callSessionId, callLegId: leg.callLegId,
    captionsStartedDate: row.startedDate }).list())
  const assistStarted = ms(row.assistStartedDate)
  const told = assist ? notices.some((notice) => notice.assist === 'Y' && ms(notice.assistStartedDate) === assistStarted)
    : notices.length > 0
  if (told) return []
  const phone = PHONE_LEGS.includes(leg.legTypeEnumId)
  // a phone told of these captions before hears only that Assist now listens
  const prompts = !phone ? [] : notices.length ? ['assist'] : assist ? ['captions', 'assist'] : ['captions']
  const notice = ec.entity.makeValue(NOTICE)
  notice.setSequencedIdPrimary()
  notice.setFields({
    callSessionId: row.callSessionId, callParticipantId: leg.callParticipantId || null, callLegId: leg.callLegId,
    captionsStartedDate: row.startedDate, noticeDate: ec.user.nowTimestamp, noticeMethodEnumId: phone ? 'CnmVoice' : 'CnmWeb',
    providerLabel: row.providerLabel || null, providerLocal: row.providerLocal || null, assist: assist ? 'Y' : null,
    assistStartedDate: assist ? row.assistStartedDate || null : null, phonePrompts: prompts.length ? prompts.join(',') : null,
  }, true, null, null)
  notice.create()
  for (const prompt of prompts) {
    ec.service.sync().name('org.moqui.call.VoiceServices.notify#PhoneLeg')
      .parameters({ callLegId: leg.callLegId, notice: prompt }).disableAuthz().call()
  }
  return prompts
}

/** Every leg in the call gets the notice (captions just turned on, or Assist); one that joins later gets it from legJoined. */
function noticeLegs(session, row) {
  for (const leg of find(LEG).condition({ callSessionId: session.callSessionId, statusId: 'ClsAnswered' }).list()) noticeLeg(row, leg)
}

/** Internal (Calls.js): a leg joined while captions are on: its notice, logged; out, the prompts a phone was played. */
function legJoined({ callSessionId, callLegId }) {
  const row = callSessionId ? one(CAPTIONS, { callSessionId }) : null
  if (!row || row.captionsOn !== 'Y') return { phonePrompts: [] }
  const leg = callLegId ? one(LEG, { callLegId }) : null
  if (!leg || leg.callSessionId !== callSessionId || leg.statusId !== 'ClsAnswered') return { phonePrompts: [] }
  // one more that Assist may be shown pictures of
  if (watches(row)) tellNodeLater(callSessionId)
  return { phonePrompts: noticeLeg(row, leg) }
}

/**
 * Captions on for the call as userId (or, on already, the notice again), with Assist's fields set when `assist` is
 * given ({ legId, userId, live }, or false to turn it off); the media node is told once, Assist's listening with it. Out: a
 * refusal, or { repeated } (the captions were on already).
 */
function turnOn(session, userId, assist) {
  const callSessionId = session.callSessionId
  // asked here too, as a room's default transcript comes without check
  const guarded = guardedRefusal(session)
  if (guarded) return guarded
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
  const assistBefore = row.assistOn === 'Y'
  if (assist) {
    row.setFields({ assistOn: 'Y', assistLegId: assist.legId, assistStartedByUserId: assist.userId,
      assistAddedMember: assist.addedMember ? 'Y' : null, assistLive: assist.live ? 'Y' : 'N' }, true, null, null)
    // each start is its own notice: later than the last start, even within the same millisecond
    if (!assistBefore) row.set('assistStartedDate', Math.max(Number(ec.user.nowTimestamp), (ms(row.assistStartedDate) || 0) + 1))
  } else if (assist === false) row.setFields(ASSIST_OFF, true, null, null)
  if (!isNew) row.update()
  else row.create()
  // the media node starts (or, repeated, sends the notice again); its quota is the user's who turned them on
  control(session, startMessage(row, userId))
  // every leg is told: captions on, or Assist on while they were (a phone hears Assist's own prompt)
  if (!repeated || (row.assistOn === 'Y' && !assistBefore)) noticeLegs(session, row)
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

/** Assist off: the "Yes?" windows of the call's legs (CallAssistNamed, hear#CallAssist's) go with it. */
function clearNamed(callSessionId) {
  find('moqui.call.CallAssistNamed').condition('callSessionId', callSessionId).deleteAll()
}

/**
 * The Assist agent's chat user leaves the call's room, when start#CallAssist added it (failure tolerant: logged): as
 * remove#Member does for a member who leaves, a membership event from Assist itself.
 */
function removeAssistMember(roomId) {
  const agent = one('moqui.agent.AgentDefinition', { agentId: ASSIST_AGENT })
  const member = agent?.chatUserId && roomId ? one('moqui.chat.ChatRoomMember', { chatRoomId: roomId, userId: agent.chatUserId }) : null
  if (!member || member.leftDate) return
  member.setFields({ leftDate: ec.user.nowTimestamp, removedByUserId: null }, true, null, null)
  member.update()
  ec.service.sync().name('org.moqui.chat.ChatServices.append#Event').parameters({ chatRoomId: roomId,
    eventTypeEnumId: 'CetMembership', senderUserId: agent.chatUserId, content: { action: 'leave', userId: agent.chatUserId,
      chatActorId: member.chatActorId ?? null, byUserId: agent.chatUserId } }).disableAuthz().call()
  if (ec.message.hasError()) {
    ec.logger.warn(`Assist left chat room ${roomId}, but its membership event was not added: ${ec.message.errorsString}`)
    ec.message.clearErrors()
  }
}

/** Assist goes off while it may look at a shared screen: the share on the stage says so once this commits. */
function tellLook(callSessionId, row) {
  if (row.assistLookOn === 'Y') {
    ec.service.special().name('org.moqui.call.CallCaptionServices.tell#AssistLook').parameters({ callSessionId }).registerOnCommit()
  }
}

/**
 * Assist off in the call (row: its CallCaptions, Assist on): its fields cleared first, so its leg's leaving below finds
 * it off (assistLeft), then its leg leaves (failure tolerant: a leg already gone is fine) and the room membership
 * start#CallAssist added is taken back.
 */
function assistOff(session, row) {
  const legId = row.assistLegId
  tellLook(session.callSessionId, row)
  const added = row.assistAddedMember === 'Y'
  row.setFields(ASSIST_OFF, true, null, null)
  row.update()
  clearNamed(session.callSessionId)
  if (legId) {
    ec.service.sync().name('org.moqui.call.CallAgentServices.leave#AgentLeg')
      .parameters({ callLegId: legId, reason: 'assistOff' }).disableAuthz().call()
    ec.message.clearErrors()
  }
  if (added) removeAssistMember(session.chatRoomId)
}

function stop({ callSessionId }) {
  const checked = check(callSessionId, false)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  const row = one(CAPTIONS, { callSessionId })
  if (!row || row.captionsOn !== 'Y') return { captions: state(session), repeated: true }
  // Assist hears through the captions: it stops with them; and so does a kept transcript
  if (row.assistOn === 'Y') assistOff(session, row)
  row.setFields(Object.assign({ captionsOn: 'N', stoppedByUserId: userId, stoppedDate: ec.user.nowTimestamp }, TRANSCRIPT_OFF),
    true, null, null)
  row.update()
  if (session.mediaNodeId) control(session, { action: 'stopCaptions' })
  const captions = state(session)
  pushState(session, captions)
  return { captions, repeated: false }
}

/**
 * The Assist agent's chat user as an agent member of the room, added as the host (the room's rules decide): { added }
 * (true when it was not a member and is now, so turning Assist off takes it out again), or { refusal }.
 */
function ensureAssistMember(roomId, chatUserId) {
  const member = one('moqui.chat.ChatRoomMember', { chatRoomId: roomId, userId: chatUserId })
  if (member && member.roleEnumId === 'CmrAgent' && !member.leftDate) return { added: false }
  ec.service.sync().name('org.moqui.chat.ChatServices.add#Member').parameters({ chatRoomId: roomId, userId: chatUserId,
    roleEnumId: 'CmrAgent', agentRef: 'org.moqui.agent.AgentServices.handle#ChatMessage' }).call()
  if (!ec.message.hasError()) return { added: true }
  const errors = ec.message.errorsString
  ec.message.clearErrors()
  return { refusal: refuse('noRoom', 'Assist could not join the call\'s chat: ' + errors) }
}

/** start#CallAssist: a host turns Assist on in the call (captions with it); with live it talks with who calls it by name. */
function startAssist({ callSessionId, live }) {
  const talks = live === true || live === 'true'
  const checked = check(callSessionId, true)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  if (!isHost(session, userId)) return refuse('notAllowed', 'Only a host turns Assist on in a call')
  if (!session.chatRoomId) return refuse('noRoom', 'Assist answers in the call\'s chat, and this call has none')
  if (!voiceSet()) return refuse('noVoice', 'Assist needs a voice in calls, and calls/agent@url is not set')
  if (talks && !liveSet().available) return refuse('noLive', 'No model on this server can talk in calls')
  const agent = one('moqui.agent.AgentDefinition', { agentId: ASSIST_AGENT })
  if (!agent || agent.disabled === 'Y' || !agent.chatUserId) return refuse('noAssist', 'Assist is not set up on this server')
  const row = one(CAPTIONS, { callSessionId })
  if (row && row.captionsOn === 'Y' && row.assistOn === 'Y') {
    // on, with its leg in the call: repeated; a leg that is gone (and the row not told) is joined again
    const leg = row.assistLegId ? one(LEG, { callLegId: row.assistLegId }) : null
    if (leg && leg.statusId === 'ClsAnswered') return { captions: state(session), repeated: true }
    ec.logger.warn(`Assist in call ${callSessionId}: its leg ${row.assistLegId} is not in the call, so it joins again`)
  }
  const member = ensureAssistMember(session.chatRoomId, agent.chatUserId)
  if (member.refusal) return member.refusal
  // a member added before, by an earlier start whose stop did not come, is still Assist's to take back
  const addedMember = member.added || row?.assistAddedMember === 'Y'
  // its voice: an agent leg whose worker hears only for barge-in (captions hear the call), or live, who called it by name;
  // its speech is the host's
  const joined = ec.service.sync().name('org.moqui.call.CallAgentServices.join#AgentLeg').parameters({
    callSessionId, agentUserId: agent.chatUserId, principalUserId: userId, sessionOptions: { hear: talks ? 'live' : 'barge' },
    eventList: [] }).disableAuthz().call() || {}
  if (joined.reasonCode || !joined.callLegId) {
    const errors = ec.message.hasError() ? ec.message.errorsString : 'its leg was not made'
    ec.message.clearErrors()
    return refuse(joined.reasonCode || 'mediaUnavailable', 'Assist could not join the call: ' + errors)
  }
  const on = turnOn(session, userId, { legId: joined.callLegId, userId, addedMember, live: talks })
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
  assistOff(session, row)
  // the media node's notice says Assist no longer listens; with no provider now Assist is off all the same
  const on = turnOn(session, row.startedByUserId || userId, false)
  if (on.refusal) ec.message.clearErrors()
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
  // an agent's participant (Assist's own) is never a director
  const agentParticipant = find(LEG).condition({ callParticipantId, legTypeEnumId: 'CltAgent' }).count() > 0 ||
    (!!participant.userId && find('moqui.agent.AgentDefinition').condition('chatUserId', participant.userId).count() > 0)
  if (agentParticipant) return refuse('notAllowed', 'An agent does not direct Assist')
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

/** set#CallAssistLook: a host lets Assist look at a shared screen when asked, or not, while it listens in the call. */
function setAssistLook({ callSessionId, look }) {
  const on = look === true || look === 'true' || look === 'Y'
  // turned off by whoever may stop captions, on by whoever may start them
  const checked = check(callSessionId, on)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  if (!isHost(session, userId)) return refuse('notAllowed', 'Only a host lets Assist look at shared screens')
  const row = one(CAPTIONS, { callSessionId })
  if (!row || row.captionsOn !== 'Y' || row.assistOn !== 'Y') return refuse('notListening', 'Turn Assist on in the call first')
  if ((row.assistLookOn === 'Y') !== on) {
    row.set('assistLookOn', on ? 'Y' : 'N')
    row.update()
    pushState(session, state(session))
    ec.service.special().name('org.moqui.call.CallCaptionServices.tell#AssistLook').parameters({ callSessionId }).registerOnCommit()
  }
  return { captions: state(session) }
}

/** set#CallAssistWatch: a host lets Assist watch while it talks in the call, or no more. */
function setAssistWatch({ callSessionId, watch }) {
  const on = watch === true || watch === 'true' || watch === 'Y'
  const checked = check(callSessionId, on)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  if (!isHost(session, userId)) return refuse('notAllowed', 'Only a host lets Assist watch')
  const row = one(CAPTIONS, { callSessionId })
  if (!row || row.captionsOn !== 'Y' || row.assistOn !== 'Y') return refuse('notListening', 'Turn Assist on in the call first')
  if (on && (row.assistLive !== 'Y' || !liveSet().sees)) {
    return refuse('noSight', 'Assist watches only while it talks, with a model that sees')
  }
  if ((row.assistWatchOn === 'Y') !== on) {
    row.set('assistWatchOn', on ? 'Y' : 'N')
    row.update()
    pushState(session, state(session))
    tellNodeLater(callSessionId)
  }
  return { captions: state(session) }
}

/** allow#CallAssistWatch: the user lets Assist watch their own camera and shares in the call, or not. Nobody sets another's. */
function allowAssistWatch({ callSessionId, allow }) {
  const session = callSessionId ? one(SESSION, { callSessionId }) : null
  const participant = session && session.statusId !== 'CssEnded' ? inCall(session, ec.user.userId) : null
  if (!participant) return refuse('notFound', 'You are not in this call')
  const off = !(allow === true || allow === 'true' || allow === 'Y')
  if ((participant.assistWatchOff === 'Y') !== off) {
    participant.set('assistWatchOff', off ? 'Y' : null)
    participant.update()
    tellNodeLater(callSessionId)
  }
  return { allowed: !off }
}

/** The media node is told again once this commits: the notice, and whom Assist may watch. */
function tellNodeLater(callSessionId) {
  ec.service.special().name('org.moqui.call.CallCaptionServices.tell#CaptionsNode').parameters({ callSessionId }).registerOnCommit()
}

/** What the user's call view shows: whether the user may turn captions on (allowed), and whether they are on. */
function getState({ callSessionId }) {
  const userId = ec.user.userId
  const session = callSessionId ? one(SESSION, { callSessionId }) : null
  if (!session || !inCall(session, userId)) return { captions: { allowed: false, on: false }, reasonCode: 'notFound' }
  const current = state(session)
  const reasonCode = !enabled() ? 'captionsOff' : !serverReadable(session) ? 'encrypted'
    : session.statusId === 'CssEnded' ? 'callEnded' : guardedCalls.inCall(callSessionId).length ? 'guardedInCall' : null
  const mayStart = !reasonCode && !modelsRefused()
  // the Assist button: a host, where captions may be on, with a chat room and a voice
  const host = isHost(session, userId)
  const assistAllowed = mayStart && !!session.chatRoomId && voiceSet() && host
  const live = assistAllowed ? liveSet() : {}
  const assistLiveAllowed = !!live.available
  const assistWatchAllowed = !!live.sees
  // the Keep a transcript switch: a host, where captions may be on (§2.9)
  const transcriptAllowed = mayStart && host
  const row = one(CAPTIONS, { callSessionId })
  const consents = current.transcript && row ? myLegs(session, userId).map((leg) => currentConsent(row, leg.callLegId)).filter((c) => c) : []
  return {
    captions: Object.assign({ allowed: mayStart, assistAllowed, assistLiveAllowed, assistWatchAllowed, transcriptAllowed }, current),
    myAssistWatch: inCall(session, userId).assistWatchOff !== 'Y',
    assistLooks: ec.resource.script('component://framework/service/org/moqui/call/CallAssistLook.js').taken(callSessionId),
    myTranscriptConsent: consentView(consents),
    reasonCode: reasonCode || (mayStart ? null : 'notAllowed'),
  }
}

/**
 * Internal (Calls.js, in its transaction): a call's agent leg closed (its worker gone, a host's removal, a leave, the
 * call's end). When it was Assist's, Assist is off: its fields cleared, the membership it added taken back, everyone's
 * view told, and after the commit the media node's notice (tell#CaptionsNode) says it no longer listens.
 */
function assistLeft({ callSessionId, callLegId }) {
  const row = callSessionId ? one(CAPTIONS, { callSessionId }) : null
  if (!row || row.assistOn !== 'Y' || !callLegId || row.assistLegId !== callLegId) return {}
  const session = one(SESSION, { callSessionId })
  ec.logger.info(`Assist in call ${callSessionId}: its leg ${callLegId} left the call, so Assist is off`)
  const added = row.assistAddedMember === 'Y'
  tellLook(callSessionId, row)
  row.setFields(ASSIST_OFF, true, null, null)
  row.update()
  clearNamed(callSessionId)
  if (added) removeAssistMember(session.chatRoomId)
  pushState(session, state(session))
  ec.service.special().name('org.moqui.call.CallCaptionServices.tell#CaptionsNode')
    .parameters({ callSessionId }).registerOnCommit()
  return {}
}

/**
 * stop#GuardedCaptions (Calls.js, in its transaction, before the agent legs leave): a guarded account's leg joined a call whose
 * captions are on: they go off with Assist and the transcript, as nobody's act, and the others' pages are told why. The rows of a
 * transcript kept until then stay: they have none of the words of the one who joined.
 */
function guardedJoined({ callSessionId }) {
  const session = callSessionId ? one(SESSION, { callSessionId }) : null
  const row = session ? one(CAPTIONS, { callSessionId }) : null
  if (!row || row.captionsOn !== 'Y') return {}
  ec.logger.info(`Call ${callSessionId}: a guarded account is in it now, so its captions are off`)
  // told first, so that a fault below leaves no media node listening
  if (session.mediaNodeId && session.statusId !== 'CssEnded') control(session, { action: 'stopCaptions' })
  const added = row.assistOn === 'Y' && row.assistAddedMember === 'Y'
  if (row.assistOn === 'Y') tellLook(callSessionId, row)
  row.setFields(Object.assign({ captionsOn: 'N', stoppedByUserId: null, stoppedDate: ec.user.nowTimestamp }, TRANSCRIPT_OFF,
    ASSIST_OFF), true, null, null)
  row.update()
  clearNamed(callSessionId)
  if (added) removeAssistMember(session.chatRoomId)
  // the others lost them and are told why; not the one who joined
  pushState(session, state(session), 'guardedInCall', guardedCalls.inCall(callSessionId))
  return { stopped: true }
}

/**
 * Internal (after a commit): the call's media node is told the captions' state again (startCaptions, a notice that
 * says whether Assist listens), when the call goes on with captions on; nothing otherwise.
 */
function tellNode({ callSessionId }) {
  const session = callSessionId ? one(SESSION, { callSessionId }) : null
  const row = session ? one(CAPTIONS, { callSessionId }) : null
  if (!row || row.captionsOn !== 'Y' || session.statusId === 'CssEnded' || !session.mediaNodeId) return {}
  control(session, startMessage(row, null))
  return {}
}

// ---------- a kept transcript (plans/archive/Machine-Learning.md §2.9) ----------

/** Whether each leg must acknowledge a transcript's notice (calls/transcript@ack-required). */
function transcriptAckRequired() {
  return String(ec.factory.getConfValue('calls/transcript@ack-required') || '').trim().toLowerCase() === 'true'
}

/** The name a notice gives a user: their full name, else their username. */
function userName(userId) {
  const account = userId ? one('moqui.security.UserAccount', { userId }) : null
  return account ? account.userFullName || account.username || userId : null
}

/** What every leg is told of the transcript (the captions' notice frame carries it): who keeps it and whether it waits. */
function transcriptNotice(row) {
  return {
    keptBy: userName(row.transcriptUserId) || ec.l10n.localize('The host'), keptByUserId: row.transcriptUserId || null,
    ackRequired: row.transcriptAckRequired === 'Y', state: row.transcriptPauseReason ? 'paused' : 'kept',
    pauseReason: row.transcriptPauseReason || null,
  }
}

/** The startCaptions control: the notice's provider, Assist, and whether a transcript is kept now with its notice. */
function startMessage(row, userId) {
  const transcript = row.transcriptOn === 'Y'
  return {
    action: 'startCaptions', userId: row.startedByUserId || userId || null, provider: row.providerLabel || '',
    local: row.providerLocal === 'Y', assist: row.assistOn === 'Y',
    assistLive: row.assistOn === 'Y' && row.assistLive === 'Y',
    assistWatch: watches(row), watchLegs: watches(row) ? watchedLegs(row.callSessionId) : [],
    keep: transcript && !row.transcriptPauseReason, transcript: transcript ? transcriptNotice(row) : null,
  }
}

/** The legs a transcript's notice goes to and waits for: people's (not the presenter's tab, not a voice agent's). */
function personLegs(callSessionId) {
  return Array.from(find(LEG).condition({ callSessionId, statusId: 'ClsAnswered' }).list())
    .filter((leg) => !['CltBrowser', 'CltAgent'].includes(leg.legTypeEnumId))
}

/** The user's answered legs of the call, the most recent first: a tab each (join#Call). */
function myLegs(session, userId) {
  const participant = userId ? one(PARTICIPANT, { callSessionId: session.callSessionId, userId }) : null
  if (!participant) return []
  return Array.from(find(LEG).condition({ callParticipantId: participant.callParticipantId, statusId: 'ClsAnswered' })
    .orderBy('-answeredDate').list())
}

/** The leg's notice of the transcript turned on now (the row's transcriptStartedDate). */
function currentConsent(row, callLegId) {
  if (!row.transcriptStartedDate || !callLegId) return null
  return Array.from(find(TRANSCRIPT_CONSENT).condition({ noticeKindEnumId: 'CnkTranscript', callSessionId: row.callSessionId, callLegId,
    transcriptStartedDate: row.transcriptStartedDate }).limit(1).list())[0] || null
}

/** What a person answered, of the consents of all their legs: acknowledged only when each is, as the transcript waits for each. */
function consentView(consents) {
  return consents.length ? { noticed: true, ackRequired: consents[0].ackRequired === 'Y', acknowledged: consents.every((c) => c.ackDate),
    withdrawn: consents.some((c) => c.withdrawnDate) } : null
}

/**
 * The legs of a leg's party in the call: its participant's (a rejoin, a reconnect, a move to another device), and for a
 * phone the legs of its number (a phone that calls back is a participant of its own).
 */
function partyLegIds(leg) {
  const ids = new Set([leg.callLegId])
  const add = (fields) => {
    for (const other of find(LEG).condition(Object.assign({ callSessionId: leg.callSessionId }, fields)).selectField('callLegId').list()) {
      ids.add(other.callLegId)
    }
  }
  if (leg.callParticipantId) add({ callParticipantId: leg.callParticipantId })
  if (leg.phoneNumber && PHONE_LEGS.includes(leg.legTypeEnumId)) add({ phoneNumber: leg.phoneNumber })
  return Array.from(ids)
}

/** Whether the leg's person withdrew and consented again as often as they may for now (as CallRecordings.js). */
function consentedTooOften(leg) {
  const again = find(TRANSCRIPT_CONSENT_HISTORY).condition({ noticeKindEnumId: 'CnkTranscript', callSessionId: leg.callSessionId })
    .condition('callLegId', 'in', partyLegIds(leg)).condition('withdrawnDate', '>=', new Date(ms(ec.user.nowTimestamp) - CONSENTS_AGAIN_MS))
    .selectField('withdrawnDate').list()
  return new Set(Array.from(again).map((row) => ms(row.withdrawnDate))).size >= MAX_CONSENTS_AGAIN
}

/**
 * What a leg's party answered the transcript turned on now on another of its legs, as the fields of a consent (as
 * CallRecordings.js partyAnswer): the withdrawal, when that was its latest answer, so who withdrew is not kept again by
 * rejoining; else the acknowledgement of who is in the call with that leg still, in another tab or on the device this one takes
 * the call from.
 */
function partyAnswer(row, leg) {
  const others = partyLegIds(leg).filter((id) => id !== leg.callLegId)
  if (!others.length) return {}
  const answers = Array.from(find(TRANSCRIPT_CONSENT).condition({ noticeKindEnumId: 'CnkTranscript', callSessionId: row.callSessionId,
    transcriptStartedDate: row.transcriptStartedDate }).condition('callLegId', 'in', others).list())
  let latest = null
  let latestMs = -1
  for (const answer of answers) {
    const at = Math.max(ms(answer.ackDate) || 0, ms(answer.withdrawnDate) || 0)
    if (at > latestMs) {
      latestMs = at
      latest = answer
    }
  }
  if (latest?.withdrawnDate) return { withdrawnDate: latest.withdrawnDate }
  if (!isWebLeg(leg)) return {}
  const inIt = new Set(personLegs(leg.callSessionId).filter((other) => isWebLeg(other) && other.callParticipantId === leg.callParticipantId)
    .map((other) => other.callLegId))
  const given = answers.find((answer) => answer.ackDate && !answer.withdrawnDate && inIt.has(answer.callLegId))
  return given ? { ackDate: given.ackDate, ackMethodEnumId: given.ackMethodEnumId } : {}
}

/**
 * A leg gets the transcript's notice once per turning on: its CallNoticeConsent row (acknowledged already for the
 * host who turned it on; with the answer its party gave on another leg, partyAnswer), and a phone hears the transcript tone
 * (twice under the ack policy, asking for 1).
 */
function transcriptConsent(row, leg, acknowledged) {
  const existing = currentConsent(row, leg.callLegId)
  if (existing) return existing
  const now = ec.user.nowTimestamp
  const phone = PHONE_LEGS.includes(leg.legTypeEnumId)
  const consent = ec.entity.makeValue(TRANSCRIPT_CONSENT)
  consent.setSequencedIdPrimary()
  consent.setFields({
    noticeKindEnumId: 'CnkTranscript',
    noticeKey: 'transcript:' + row.callSessionId + ':' + leg.callLegId + ':' + ms(row.transcriptStartedDate),
    callSessionId: row.callSessionId, callParticipantId: leg.callParticipantId || null,
    callLegId: leg.callLegId, transcriptStartedDate: row.transcriptStartedDate, keptByUserId: row.transcriptUserId, noticeDate: now,
    noticeMethodEnumId: isWebLeg(leg) ? 'CnmWeb' : 'CnmVoice',
    ackRequired: row.transcriptAckRequired === 'Y' ? 'Y' : 'N',
    ...(acknowledged ? { ackDate: now, ackMethodEnumId: 'CamClick' } : partyAnswer(row, leg)),
  }, true, null, null)
  consent.create()
  if (phone) {
    ec.service.sync().name('org.moqui.call.VoiceServices.notify#PhoneLeg').parameters({ callLegId: leg.callLegId,
      notice: row.transcriptAckRequired === 'Y' ? 'transcriptAck' : 'transcript' }).disableAuthz().call()
  }
  return consent
}

/**
 * The keeping the policy wants now: a withdrawal by a current leg stops it; else, under the ack policy, a current leg
 * that has not acknowledged. Updates the row; true when it changed.
 */
function settleTranscript(row) {
  if (row.transcriptOn !== 'Y') return false
  const legs = personLegs(row.callSessionId)
  const consents = new Map(Array.from(find(TRANSCRIPT_CONSENT).condition({ noticeKindEnumId: 'CnkTranscript',
    callSessionId: row.callSessionId, transcriptStartedDate: row.transcriptStartedDate }).list()).map((c) => [c.callLegId, c]))
  let reason = null
  if (legs.some((leg) => consents.get(leg.callLegId)?.withdrawnDate)) reason = 'withdrawn'
  else if (row.transcriptAckRequired === 'Y' && legs.some((leg) => !consents.get(leg.callLegId)?.ackDate)) reason = 'ack'
  if ((row.transcriptPauseReason || null) === reason) return false
  row.set('transcriptPauseReason', reason)
  row.update()
  return true
}

/** The call's media node and everyone's view hear the transcript's state again (after a change). */
function tellTranscript(session, row) {
  if (session.mediaNodeId && session.statusId !== 'CssEnded') control(session, startMessage(row, null))
  pushState(session, state(session))
}

/**
 * The transcript kept by userId (a host): captions on with them when they were off, the transcript's fields set, every
 * current leg's notice logged (the host's own acknowledged), the policy settled, and the media node told to keep.
 * Out: a refusal, or { repeated }.
 */
function startTranscriptAs(session, userId) {
  const on = turnOn(session, userId)
  if (on.refusal) return on
  const row = one(CAPTIONS, { callSessionId: session.callSessionId })
  if (row.transcriptOn === 'Y') return { repeated: true }
  row.setFields({ transcriptOn: 'Y', transcriptUserId: userId, transcriptStartedDate: ec.user.nowTimestamp,
    transcriptAckRequired: transcriptAckRequired() ? 'Y' : 'N', transcriptPauseReason: null }, true, null, null)
  row.update()
  const mine = new Set(myLegs(session, userId).map((leg) => leg.callLegId))
  for (const leg of personLegs(session.callSessionId)) transcriptConsent(row, leg, mine.has(leg.callLegId))
  settleTranscript(row)
  tellTranscript(session, row)
  return { repeated: false }
}

/** start#CallTranscript: a host keeps a transcript of the call (captions with it). */
function startTranscript({ callSessionId }) {
  const checked = check(callSessionId, true)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  if (!isHost(session, userId)) return refuse('notAllowed', 'Only a host keeps a transcript of the call')
  const on = startTranscriptAs(session, userId)
  if (on.refusal) return on.refusal
  return { captions: state(session), repeated: on.repeated }
}

/** stop#CallTranscript: a host stops keeping it; the captions stay on, and the rows kept stay for the save. */
function stopTranscript({ callSessionId }) {
  const checked = check(callSessionId, false)
  if (checked.refusal) return checked.refusal
  const { session, userId } = checked
  if (!isHost(session, userId)) return refuse('notAllowed', 'Only a host stops the transcript')
  const row = one(CAPTIONS, { callSessionId })
  if (!row || row.transcriptOn !== 'Y') return { captions: state(session), repeated: true }
  row.setFields(TRANSCRIPT_OFF, true, null, null)
  row.update()
  tellTranscript(session, row)
  return { captions: state(session), repeated: false }
}

/**
 * Who answers a transcript's notice, and their legs: a guest by its page's credential, or the signed-in user in the
 * call, whose answer in one tab is theirs in every other. { session, legs, row } or { refusal }.
 */
function answering(p) {
  let session = null
  let legs = []
  if (p.credential) {
    const guest = ec.service.sync().name('org.moqui.call.CallServices.get#GuestState').parameter('credential', p.credential)
      .disableAuthz().call() || {}
    ec.message.clearErrors()
    if (guest.admission !== 'admitted' || !guest.callSessionId) return { refusal: refuse('notFound', 'Call not found') }
    session = find(SESSION).condition('callSessionId', guest.callSessionId).forUpdate(true).one()
    legs = [guest.callLegId ? one(LEG, { callLegId: guest.callLegId }) : null]
  } else {
    const userId = ec.user.userId
    if (!userId) return { refusal: refuse('notSignedIn', 'Sign in to use calls') }
    session = p.callSessionId ? find(SESSION).condition('callSessionId', p.callSessionId).forUpdate(true).one() : null
    if (!session || !inCall(session, userId)) return { refusal: refuse('notFound', 'Call not found') }
    legs = myLegs(session, userId)
  }
  legs = legs.filter((leg) => leg?.statusId === 'ClsAnswered')
  if (!session || !legs.length) return { refusal: refuse('notInCall', 'You are not in this call') }
  const row = one(CAPTIONS, { callSessionId: session.callSessionId })
  if (!row || row.captionsOn !== 'Y' || row.transcriptOn !== 'Y') return { refusal: refuse('notKept', 'No transcript is kept of this call') }
  return { session, legs, row }
}

/** The leg acknowledges (CamClick or CamDtmf); an earlier answer it replaces after a withdrawal is kept as history. */
function acknowledgeTranscript(consent, method) {
  const now = ec.user.nowTimestamp
  if (consent.withdrawnDate) {
    const earlier = ec.entity.makeValue(TRANSCRIPT_CONSENT_HISTORY)
    earlier.setSequencedIdPrimary()
    earlier.setFields({ callNoticeConsentId: consent.callNoticeConsentId, noticeKindEnumId: 'CnkTranscript',
      callSessionId: consent.callSessionId,
      callLegId: consent.callLegId, ackDate: consent.ackDate || null, ackMethodEnumId: consent.ackMethodEnumId || null,
      withdrawnDate: consent.withdrawnDate }, true, null, null)
    earlier.create()
  }
  consent.setFields({ ackDate: now, ackMethodEnumId: method, withdrawnDate: null }, true, null, null)
  consent.update()
}

/** ack#TranscriptNotice: a leg acknowledges the notice (or consents again after withdrawing). */
function ackTranscript(p) {
  const got = answering(p)
  if (got.refusal) return got.refusal
  const consents = got.legs.map((leg) => transcriptConsent(got.row, leg, false))
  if (consents.some((consent) => consent.withdrawnDate) && consentedTooOften(got.legs[0])) {
    return refuse('tooManyChanges', 'You changed your consent many times: wait a few minutes to consent again')
  }
  for (const consent of consents) if (!consent.ackDate || consent.withdrawnDate) acknowledgeTranscript(consent, 'CamClick')
  if (settleTranscript(got.row)) tellTranscript(got.session, got.row)
  return { transcript: transcriptNotice(got.row), myConsent: consentView(consents) }
}

/** withdraw#TranscriptConsent: a leg withdraws its consent; nothing is kept while it is in the call. */
function withdrawTranscript(p) {
  const got = answering(p)
  if (got.refusal) return got.refusal
  const consents = got.legs.map((leg) => transcriptConsent(got.row, leg, false))
  for (const consent of consents.filter((one) => !one.withdrawnDate)) {
    consent.set('withdrawnDate', ec.user.nowTimestamp)
    consent.update()
  }
  if (settleTranscript(got.row)) tellTranscript(got.session, got.row)
  return { transcript: transcriptNotice(got.row), myConsent: consentView(consents) }
}

/**
 * ack#LegTranscriptNotice (Voice.js, a phone pressed 1): the phone leg acknowledges a kept transcript's notice when it
 * asks for that and the leg has not; any other time the key is the call's own.
 */
function legAckTranscript({ callSessionId, callLegId }) {
  const session = callSessionId ? find(SESSION).condition('callSessionId', callSessionId).forUpdate(true).one() : null
  const leg = session && callLegId ? one(LEG, { callLegId }) : null
  if (!leg || leg.callSessionId !== callSessionId || leg.statusId !== 'ClsAnswered' || !PHONE_LEGS.includes(leg.legTypeEnumId)) {
    return { acknowledged: false }
  }
  const row = one(CAPTIONS, { callSessionId })
  if (!row || row.transcriptOn !== 'Y' || row.transcriptAckRequired !== 'Y') return { acknowledged: false }
  const consent = transcriptConsent(row, leg, false)
  if (consent.ackDate && !consent.withdrawnDate) return { acknowledged: false }
  acknowledgeTranscript(consent, 'CamDtmf')
  if (settleTranscript(row)) tellTranscript(session, row)
  return { acknowledged: true }
}

/**
 * note#TranscriptChange (Calls.js, in its transaction; tolerant): a leg bound or left. A leg bound while a transcript is
 * kept gets its notice, and may hold it (ack); one that left no longer does. A host's leg bound in a call of a room
 * that keeps transcripts (keepCallTranscript), where none was turned on yet, starts it as that host; not in a call that
 * started quietly (start#Call quiet), which keeps one only when a host asks.
 */
function transcriptChange({ callSessionId, change, callLegId }) {
  ec.message.pushErrors()
  try {
    const session = callSessionId ? one(SESSION, { callSessionId }) : null
    if (!session || session.statusId === 'CssEnded') return {}
    const row = one(CAPTIONS, { callSessionId })
    const leg = callLegId ? one(LEG, { callLegId }) : null
    if (row && row.captionsOn === 'Y' && row.transcriptOn === 'Y') {
      if (change === 'legBound' && leg?.statusId === 'ClsAnswered' && !['CltBrowser', 'CltAgent'].includes(leg.legTypeEnumId)) {
        transcriptConsent(row, leg, false)
      }
      if (settleTranscript(row)) tellTranscript(session, row)
      return {}
    }
    // the room's default: once in the call, when a host's leg binds; not in a call that started quietly, where a host asks
    if (change !== 'legBound' || row?.transcriptStartedDate || !session.chatRoomId || session.quiet === 'Y' || !leg) return {}
    const room = one('moqui.chat.ChatRoom', { chatRoomId: session.chatRoomId })
    if (room?.keepCallTranscript !== 'Y' || !enabled() || !serverReadable(session) || !session.mediaNodeId) return {}
    const participant = leg.callParticipantId ? one(PARTICIPANT, { callParticipantId: leg.callParticipantId }) : null
    if (!participant?.userId || participant.roleEnumId !== 'CprHost' || participant.admissionStatusId !== 'CasAdmitted') return {}
    // nor as a host no model works for: a guarded account starts none, whatever is allowed around it
    if (isExternal(participant.userId) || accountPolicy.guardedAmong([participant.userId]).size) return {}
    const on = startTranscriptAs(session, participant.userId)
    if (on.refusal) ec.logger.warn(`Call ${callSessionId}: its room keeps transcripts, but none was started: ${ec.message.errorsString}`)
  } catch (err) {
    ec.logger.error(`Call ${callSessionId}: the transcript did not take the change ${change}: ${err && err.message ? err.message : err}`)
  } finally {
    if (ec.message.hasError()) ec.logger.warn(`Call ${callSessionId}, transcript change ${change}: ${ec.message.errorsString}`)
    ec.message.clearErrors()
    ec.message.popErrors()
  }
  return {}
}

/** Whether a caption of leg is the transcript's now: kept, not paused, and this leg noticed, not withdrawn, acknowledged under ack-required. */
function transcriptAllows(row, leg) {
  if (row.captionsOn !== 'Y' || row.transcriptOn !== 'Y' || row.transcriptPauseReason || !row.transcriptStartedDate) return false
  const consent = currentConsent(row, leg.callLegId)
  if (!consent || consent.withdrawnDate) return false
  return consent.ackRequired !== 'Y' || !!consent.ackDate
}

/**
 * store#CallTranscript (the media node's captions): a caption kept as a CallTranscript of the call and leg. It is the
 * call's transcript's (transcriptStartedDate) only while the policy allows that leg's words now (transcriptAllows),
 * which also holds a media node that missed a keep:false. Otherwise it is kept, as no transcript's, only when the node
 * keeps every caption (captionsStore, calls/captions@store there), and else not at all.
 */
function storeCaption(p) {
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  if (!leg || leg.callSessionId !== p.callSessionId) return refuse('notFound', `Leg ${p.callLegId} is not a leg of call ${p.callSessionId}`)
  // the edge link's delegate user only for a call whose media is on this node's edge node
  if (ec.user.username === '_edge_') {
    const session = one(SESSION, { callSessionId: p.callSessionId })
    const node = one('moqui.call.CallMediaNode', { instanceId: leg.mediaNodeId || session?.mediaNodeId || '' })
    if (node?.edgeLinked !== 'Y') return refuse('notAllowed', 'The edge node keeps captions only of calls whose media is on it')
  }
  const row = one(CAPTIONS, { callSessionId: p.callSessionId })
  const forTranscript = !!row && transcriptAllows(row, leg)
  if (!forTranscript && !(p.captionsStore === true || p.captionsStore === 'true')) return { kept: false }
  // a caption of a media node that has not heard yet that they are off
  if (guardedCalls.inCall(p.callSessionId).length) return { kept: false }
  const caption = ec.entity.makeValue(TRANSCRIPT)
  caption.setSequencedIdPrimary()
  caption.setFields({ callSessionId: p.callSessionId, callLegId: leg.callLegId, segment: p.segment ?? null,
    speaker: p.speaker || null, statusId: 'CtsDone', text: p.text, createdDate: ec.user.nowTimestamp,
    transcriptStartedDate: forTranscript ? row.transcriptStartedDate : null }, true, null, null)
  caption.create()
  return { callTranscriptId: caption.callTranscriptId, kept: true, forTranscript }
}

/** set#RoomCallTranscript: a room's owner or moderator has its calls keep a transcript from their start, or not. */
function setRoomTranscript({ chatRoomId, keep }) {
  const userId = ec.user.userId
  if (!userId || !chatRoomId) return refuse('notFound', 'Chat room not found')
  const access = ec.service.sync().name('org.moqui.chat.ChatServices.get#RoomAccess').parameters({ chatRoomId, userId })
    .disableAuthz().call() || {}
  ec.message.clearErrors()
  if (!access.isMember) return refuse('notFound', 'Chat room not found')
  if (access.room?.roomTypeEnumId === 'CrtDirect') return refuse('notAllowed', 'A direct room has no settings')
  if (!access.canModerate && !access.isOwner) return refuse('notAllowed', 'Only a moderator or owner may change the room')
  const room = find('moqui.chat.ChatRoom').condition('chatRoomId', chatRoomId).forUpdate(true).one()
  const flag = keep === true || keep === 'true' || keep === 'Y' ? 'Y' : 'N'
  // the server cannot hear an end-to-end encrypted call, so it keeps no transcript of one
  if (flag === 'Y' && (room.encrypted === 'Y' || room.callE2eeRequired === 'Y')) {
    return refuse('encrypted', 'Calls in this room are end-to-end encrypted, so no transcript can be kept')
  }
  if ((room.keepCallTranscript || 'N') !== flag) {
    room.set('keepCallTranscript', flag)
    room.update()
  }
  return { keep: flag === 'Y' }
}

const operations = { start, stop, getState, legJoined, startAssist, stopAssist, setAssistDirector, setAssistLook, setAssistWatch, allowAssistWatch, assistLeft, guardedJoined,
  tellNode,
  startTranscript, stopTranscript, ackTranscript, withdrawTranscript, legAckTranscript, transcriptChange, setRoomTranscript,
  storeCaption }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown caption operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
