// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Call recording (plans/archive/Comms-Framework.md W5, §5.4 "Recording", §6.4, D-V5): org.moqui.call.CallRecordingServices. A
// CallRecording is started by a host of an active call; the call's media node records it (moqui-host src/rtc/recorder.rs),
// told by send#MediaControl ({action: 'recording', op: start | pause | resume | stop | notice}) after the commit, and hands
// back each closed segment file (store#RecordingSegment). Every current leg, and each leg bound later, gets the notice: the
// rtc 'recording' frame the media node sends to every browser leg of the room (and again to a late joiner), or for a leg
// that is not a browser notify#LegRecording, a prompt played to the phone (VoiceServices.notify#PhoneLeg); each notice is
// a CallNoticeConsent row (CnkRecording). Under the acknowledgement policy the recording pauses while a current leg has not
// acknowledged, and after any withdraws; resuming starts a new period of segments. A withdrawal holds for its party: a
// leg of the same participant (a rejoin, a reconnect, a move to another device) or phone number noticed later starts
// withdrawn. A phone acknowledges by pressing 1 (ack#LegRecordingNotice, from its DTMF) and withdraws by hanging up. Who
// may do what is in CallRecordingServices.xml.

const SESSION = 'moqui.call.CallSession'
const PARTICIPANT = 'moqui.call.CallParticipant'
const LEG = 'moqui.call.CallLeg'
const LINK = 'moqui.call.CallLink'
const MEDIA_NODE = 'moqui.call.CallMediaNode'
const RECORDING = 'moqui.call.CallRecording'
const TRACK = 'moqui.call.CallRecordingTrack'
const SEGMENT = 'moqui.call.CallRecordingSegment'
const CONSENT = 'moqui.call.CallNoticeConsent'
const CONSENT_HISTORY = 'moqui.call.CallNoticeConsentHistory'
/** A recording's transcripts (W6's CallTranscript) go with it (plans/archive/Comms-Framework.md §5.4). */
const TRANSCRIPT = 'moqui.call.CallTranscript'
/** A recording's transcript job (CallTranscripts.js): waiting or being made, and its states as the screen has them. */
const TRANSCRIPT_JOB_ACTIVE = ['CrxPending', 'CrxRunning']
const TRANSCRIPT_JOB_CODES = { CrxPending: 'pending', CrxRunning: 'running', CrxDone: 'done', CrxFailed: 'failed' }

/** Where the files go; store#RecordingFile refuses any other place. */
const ROOT = 'dbresource://moqui/call/recording'
const ACTIVE = ['CrsRecording', 'CrsPaused']
const STATE_CODES = { CrsRecording: 'recording', CrsPaused: 'paused', CrsStopped: 'stopped', CrsFailed: 'failed' }
const KIND_CODES = { CrkPerTrack: 'perTrack', CrkMixed: 'mixed' }
const KINDS = { perTrack: 'CrkPerTrack', mixed: 'CrkMixed' }
const TRACK_KINDS = { audio: 'CrtAudio', video: 'CrtVideo', mix: 'CrtMix' }
const TRACK_CODES = { CrtAudio: 'audio', CrtVideo: 'video', CrtMix: 'mix' }
const WEB_LEGS = ['CltWeb', 'CltGuest']
const isWebLeg = (leg) => WEB_LEGS.includes(leg.legTypeEnumId || 'CltWeb')
/** How often one person consents again after withdrawing, in this long; a withdrawal is always taken. */
const MAX_CONSENTS_AGAIN = 5
const CONSENTS_AGAIN_MS = 600000
/** A media node with no heartbeat in this long is lost (as Calls.js). */
const MEDIA_NODE_STALE_MS = 60000
/** Files of a recording that ended this long ago and that no segment names are a partial upload. */
const ORPHAN_AGE_MS = 3600000

const {find, one, rows, toMillis: ms, nowMillis: nowMs} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')

function refuse(reasonCode, text) {
  ec.message.addError(ec.l10n.localize(text))
  return { reasonCode }
}

/** The deployment's policy: the default-properties in MoquiDefaultConf.xml. */
/** An end-to-end encrypted call (W8): any media encryption but dtls-srtp, which the server cannot hear. */
function encrypted(session) {
  return !!session.encryptionMode && session.encryptionMode !== 'dtls-srtp'
}

function policy() {
  const flag = (name) => String((String(name).includes('@') ? ec.factory.getConfValue(name) : System.getProperty(name)) || '').trim().toLowerCase() === 'true'
  const days = Number(ec.factory.getConfValue('calls/recording@retention-days') || 0)
  return {
    enabled: flag('calls/recording@enabled'),
    ackRequired: flag('calls/recording@ack-required'),
    revision: String(ec.factory.getConfValue('calls/recording@policy-revision') || '1'),
    retentionDays: days > 0 ? days : 0,
  }
}

function userNames(userIds) {
  const names = {}
  const ids = Array.from(new Set(userIds.filter((id) => id)))
  if (!ids.length) return names
  for (const account of find('moqui.security.UserAccount').condition('userId', 'in', ids)
    .selectField('userId').selectField('userFullName').selectField('username').list()) {
    names[account.userId] = account.userFullName || account.username || account.userId
  }
  return names
}

function linkOwner(session) {
  if (!session.callLinkId) return null
  return one(LINK, { callLinkId: session.callLinkId })?.ownerUserId || null
}

/** Whether the user may see the call: the rule of the call itself (Calls.js canSee). */
function canSee(session, userId) {
  if (!session || !userId) return false
  return ec.resource.script('component://framework/service/org/moqui/call/Calls.js').execute('canSee', { session, userId }).canSee === true
}

/** The rule of who records: a host of the call (its starter, admitted) or the owner of the call link it was opened by. */
function isHost(session, userId) {
  if (!session || !userId) return false
  const participant = one(PARTICIPANT, { callSessionId: session.callSessionId, userId })
  if (participant?.roleEnumId === 'CprHost' && participant.admissionStatusId === 'CasAdmitted') return true
  return linkOwner(session) === userId
}

/** The rule of who reads: the recording's owner, or a host of its call. */
function canRead(recording, userId) {
  if (!recording || !userId) return false
  if (recording.ownerUserId === userId) return true
  return isHost(one(SESSION, { callSessionId: recording.callSessionId }), userId)
}

/**
 * The presenter's call tab is no one to tell or to wait for: the recording's notice to the people covers its picture
 * (plans/archive/Assist-Presenter.md §2.10).
 */
const isPersonLeg = (leg) => leg.legTypeEnumId !== 'CltBrowser'

function currentLegs(callSessionId) {
  return rows(LEG, { callSessionId, statusId: 'ClsAnswered' }).filter(isPersonLeg)
}

function activeRecording(callSessionId) {
  return Array.from(find(RECORDING).condition('callSessionId', callSessionId).condition('statusId', 'in', ACTIVE)
    .orderBy('-startedDate').limit(1).list())[0] || null
}

function recordingView(recording) {
  if (!recording) return null
  return {
    callRecordingId: recording.callRecordingId,
    callSessionId: recording.callSessionId,
    state: STATE_CODES[recording.statusId] || null,
    pauseReason: recording.statusId === 'CrsPaused' ? recording.pauseReason || null : null,
    kind: KIND_CODES[recording.kindEnumId] || null,
    ackRequired: recording.ackRequired === 'Y',
    period: Number(recording.segmentPeriod || 0),
    startedDate: ms(recording.startedDate),
    endedDate: ms(recording.endedDate),
    lastError: recording.lastError || null,
  }
}

/**
 * A recording as the caller (caller(): their session and userId) sees it: a guest what the notice says, no times or errors,
 * and no id (the media node's frame to every leg, a guest's too, carries the recording's id: noticeFrame); a member all but
 * the recorder's error, which is for a host or the recording's owner.
 */
function viewFor(recording, who) {
  const view = recordingView(recording)
  if (!view) return null
  if (!who.userId) {
    return { state: view.state, pauseReason: view.pauseReason, ackRequired: view.ackRequired, kind: view.kind, period: view.period }
  }
  if (recording.ownerUserId !== who.userId && !isHost(who.session, who.userId)) delete view.lastError
  return view
}

// ---------- the drive quota ----------

/** The bytes the stored files of the recordings userId owns take. */
function recordingBytes(userId) {
  if (!userId) return 0
  const ids = Array.from(find(RECORDING).condition('ownerUserId', userId).selectField('callRecordingId').list()).map((r) => r.callRecordingId)
  let total = 0
  for (let i = 0; i < ids.length; i += 500) {
    for (const segment of find(SEGMENT).condition('callRecordingId', 'in', ids.slice(i, i + 500)).selectField('byteSize').list()) {
      total += Number(segment.byteSize || 0)
    }
  }
  return total
}

/**
 * What is left of the quota of userId's personal drive (My files), which their recordings count toward with its files;
 * null when it has no quota (or no drive yet). A drive that cannot be sized is logged and taken as having no room.
 */
function quotaLeft(userId) {
  const drive = userId ? Array.from(find('moqui.resource.ResourceDrive').condition('ownerUserId', userId)
    .condition('driveKindEnumId', 'RdkPersonal').orderBy('driveId').limit(1).list())[0] : null
  const quotaBytes = drive ? ec.resource.script('component://framework/service/org/moqui/resource/DriveQuota.js').limits(drive).quotaBytes : null
  if (quotaBytes == null) return null
  let files = 0
  try {
    files = Number(ec.resource.getTreeSize(drive.rootLocation) || 0)
  } catch (err) {
    ec.logger.warn(`Recording quota: drive ${drive.driveId} at ${drive.rootLocation} could not be sized: ${err && err.message ? err.message : err}`)
    return 0
  }
  return quotaBytes - files - recordingBytes(userId)
}

/** The rtc frame every leg of the room gets (and a late joiner, from the media node). */
function noticeFrame(recording) {
  const view = recordingView(recording)
  return {
    rtc: 'recording', callRecordingId: view.callRecordingId, state: view.state, pauseReason: view.pauseReason,
    kind: view.kind, ackRequired: view.ackRequired, policyRevision: recording.policyRevision || null,
  }
}

/** Tells the recording's media node, after the commit: what to do, with the notice for the legs. */
function control(recording, op, extra) {
  const node = recording.mediaNodeId
  if (!node) return
  ec.service.sync().name('org.moqui.call.CallServices.send#MediaControl').parameters({
    mediaNodeId: node,
    message: Object.assign({
      callSessionId: recording.callSessionId, action: 'recording', op, callRecordingId: recording.callRecordingId,
      kind: KIND_CODES[recording.kindEnumId] || 'perTrack', period: Number(recording.segmentPeriod || 0),
      notice: noticeFrame(recording),
    }, extra || {}),
  }).disableAuthz().call()
}

/** The leg's consent row for a recording: its notice and its current answer. */
function currentConsent(callRecordingId, callLegId) {
  return one(CONSENT, { callRecordingId, callLegId })
}

/**
 * The leg acknowledges (method CamClick or CamDtmf). After a withdrawal, the acknowledgement and the withdrawal it replaces
 * are kept first as a CallNoticeConsentHistory row, so no earlier answer is lost.
 */
function acknowledge(consent, method) {
  const now = ec.user.nowTimestamp
  if (consent.withdrawnDate) {
    const earlier = ec.entity.makeValue(CONSENT_HISTORY)
    earlier.setSequencedIdPrimary()
    earlier.setFields({
      callNoticeConsentId: consent.callNoticeConsentId, noticeKindEnumId: 'CnkRecording', callRecordingId: consent.callRecordingId,
      callSessionId: consent.callSessionId, callLegId: consent.callLegId,
      ackDate: consent.ackDate || null, ackMethodEnumId: consent.ackMethodEnumId || null, withdrawnDate: consent.withdrawnDate,
    }, true, null, null)
    earlier.create()
  }
  consent.setFields({ ackDate: now, ackMethodEnumId: method, withdrawnDate: null }, true, null, null)
  consent.update()
  return consent
}

/** The other legs of a leg's party in the call: its participant's, and for a phone its number's. */
function otherPartyLegs(leg) {
  const ids = new Set()
  const add = (fields) => {
    for (const other of find(LEG).condition(Object.assign({ callSessionId: leg.callSessionId }, fields)).selectField('callLegId').list()) {
      if (other.callLegId !== leg.callLegId) ids.add(other.callLegId)
    }
  }
  if (leg.callParticipantId) add({ callParticipantId: leg.callParticipantId })
  if (leg.phoneNumber && !isWebLeg(leg)) add({ phoneNumber: leg.phoneNumber })
  return Array.from(ids)
}

/** Whether the leg's person withdrew and consented again as often as they may for now: each resumes the recording in a new period. */
function consentedTooOften(recording, leg) {
  const again = find(CONSENT_HISTORY).condition('callRecordingId', recording.callRecordingId)
    .condition('callLegId', 'in', otherPartyLegs(leg).concat(leg.callLegId))
    .condition('withdrawnDate', '>=', new Date(nowMs() - CONSENTS_AGAIN_MS)).selectField('withdrawnDate').list()
  // an answer goes for every leg they are in the call with, so it counts once
  return new Set(Array.from(again).map((row) => ms(row.withdrawnDate))).size >= MAX_CONSENTS_AGAIN
}

/**
 * What a leg's party answered this recording on another of its legs, as the fields of a consent: the withdrawal, when that was
 * its latest answer (a rejoin does not take it back); else the acknowledgement of who is in the call with that leg still, in
 * another tab or on the device this one takes the call from. Who left and comes back is asked again, and so is a phone.
 */
function partyAnswer(recording, leg) {
  const ids = otherPartyLegs(leg)
  if (!ids.length) return {}
  const answers = Array.from(find(CONSENT).condition('callRecordingId', recording.callRecordingId).condition('callLegId', 'in', ids).list())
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
  const inIt = new Set(currentLegs(leg.callSessionId).filter((other) => isWebLeg(other) && other.callParticipantId === leg.callParticipantId)
    .map((other) => other.callLegId))
  const given = answers.find((answer) => answer.ackDate && !answer.withdrawnDate && inIt.has(answer.callLegId))
  return given ? { ackDate: given.ackDate, ackMethodEnumId: given.ackMethodEnumId } : {}
}

/**
 * Gives a leg the notice once: its consent row (with the answer its party gave on another leg, partyAnswer), and for a leg that
 * is not a browser the hook.
 */
function notice(recording, leg, acknowledged) {
  const existing = currentConsent(recording.callRecordingId, leg.callLegId)
  if (existing) return existing
  const now = ec.user.nowTimestamp
  const web = isWebLeg(leg)
  const consent = ec.entity.makeValue(CONSENT)
  consent.setSequencedIdPrimary()
  consent.setFields({
    noticeKindEnumId: 'CnkRecording', noticeKey: 'recording:' + recording.callRecordingId + ':' + leg.callLegId,
    callRecordingId: recording.callRecordingId, callSessionId: recording.callSessionId,
    callParticipantId: leg.callParticipantId, callLegId: leg.callLegId,
    recordingScope: KIND_CODES[recording.kindEnumId] || 'perTrack', policyRevision: recording.policyRevision,
    noticeDate: now, noticeMethodEnumId: web ? 'CnmWeb' : 'CnmVoice', ackRequired: recording.ackRequired === 'Y' ? 'Y' : 'N',
    ...(acknowledged ? { ackDate: now, ackMethodEnumId: 'CamClick' } : partyAnswer(recording, leg)),
  }, true, null, null)
  consent.create()
  if (!web) {
    ec.service.sync().name('org.moqui.call.CallRecordingServices.notify#LegRecording').parameters({
      callRecordingId: recording.callRecordingId, callLegId: leg.callLegId,
      state: STATE_CODES[recording.statusId] || null, ackRequired: recording.ackRequired === 'Y',
    }).disableAuthz().call()
  }
  return consent
}

/** The state the policy wants now: the host's pause holds; else a withdrawal, then a missing acknowledgement, pauses. */
function wanted(recording) {
  if (recording.statusId === 'CrsPaused' && recording.pauseReason === 'user') return { statusId: 'CrsPaused', pauseReason: 'user' }
  const legs = currentLegs(recording.callSessionId)
  const consents = new Map(rows(CONSENT, { callRecordingId: recording.callRecordingId }).map((c) => [c.callLegId, c]))
  if (legs.some((leg) => consents.get(leg.callLegId)?.withdrawnDate)) return { statusId: 'CrsPaused', pauseReason: 'withdrawn' }
  if (recording.ackRequired === 'Y' && legs.some((leg) => !consents.get(leg.callLegId)?.ackDate)) {
    return { statusId: 'CrsPaused', pauseReason: 'ack' }
  }
  return { statusId: 'CrsRecording', pauseReason: null }
}

/** Moves the recording to what the policy wants and tells the media node; resuming starts the next period. */
function settle(recording) {
  if (!ACTIVE.includes(recording.statusId)) return
  const want = wanted(recording)
  const was = recording.statusId
  if (want.statusId === was && (want.pauseReason || null) === (recording.pauseReason || null)) return
  recording.setFields({ statusId: want.statusId, pauseReason: want.pauseReason }, true, null, null)
  if (was === 'CrsPaused' && want.statusId === 'CrsRecording') {
    recording.set('segmentPeriod', Number(recording.segmentPeriod || 0) + 1)
  }
  recording.update()
  if (want.statusId !== was) control(recording, want.statusId === 'CrsRecording' ? 'resume' : 'pause')
  else control(recording, 'notice')
}

function lockSession(callSessionId) {
  return callSessionId ? find(SESSION).condition('callSessionId', callSessionId).forUpdate(true).one() : null
}

/**
 * Who is asking, and their leg: a guest by credential, or the signed-in user. A call they cannot see is "not found".
 * {session, userId, leg, legs}, or {refusal}: legs are all those the user is in the call with (a tab each, join#Call), leg the newest.
 */
function caller(p, lock) {
  if (p.credential) {
    const guest = ec.service.sync().name('org.moqui.call.CallServices.get#GuestState').parameter('credential', p.credential)
      .disableAuthz().call() || {}
    if (guest.admission !== 'admitted' || !guest.callSessionId || (p.callSessionId && p.callSessionId !== guest.callSessionId)) {
      return { refusal: refuse('notFound', 'Call not found') }
    }
    const session = lock ? lockSession(guest.callSessionId) : one(SESSION, { callSessionId: guest.callSessionId })
    const leg = guest.callLegId ? one(LEG, { callLegId: guest.callLegId }) : null
    const legs = leg?.statusId === 'ClsAnswered' ? [leg] : []
    return { session, userId: null, leg: legs[0] || null, legs }
  }
  const me = ec.user.userId
  if (!me) return { refusal: refuse('notSignedIn', 'Sign in to use calls') }
  const session = lock ? lockSession(p.callSessionId) : (p.callSessionId ? one(SESSION, { callSessionId: p.callSessionId }) : null)
  if (!session || !canSee(session, me)) return { refusal: refuse('notFound', 'Call not found') }
  const participant = one(PARTICIPANT, { callSessionId: session.callSessionId, userId: me })
  const legs = participant ? rows(LEG, { callParticipantId: participant.callParticipantId, statusId: 'ClsAnswered' }) : []
  legs.sort((a, b) => (ms(b.answeredDate) || 0) - (ms(a.answeredDate) || 0))
  return { session, userId: me, leg: legs[0] || null, legs }
}

// ---------- operations ----------

function state(p) {
  const pol = policy()
  const who = caller(p, false)
  if (who.refusal) return who.refusal
  const recording = activeRecording(who.session.callSessionId)
  // of all their legs: acknowledged only when each is, as the recording waits for each
  const consents = recording ? who.legs.map((leg) => currentConsent(recording.callRecordingId, leg.callLegId)).filter((c) => c) : []
  return {
    enabled: pol.enabled, ackRequired: pol.ackRequired,
    canRecord: pol.enabled && !!who.userId && who.session.statusId === 'CssActive' && isHost(who.session, who.userId) && !encrypted(who.session),
    encrypted: encrypted(who.session),
    recording: viewFor(recording, who),
    myConsent: consents.length ? { noticed: true, ackRequired: consents[0].ackRequired === 'Y', acknowledged: consents.every((c) => c.ackDate),
      withdrawn: consents.some((c) => c.withdrawnDate) } : null,
  }
}

function start(p) {
  const me = ec.user.userId
  if (!me) return refuse('notSignedIn', 'Sign in to use calls')
  const session = lockSession(p.callSessionId)
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  // an end-to-end encrypted call (W8): the server cannot hear it, and recording never lowers its encryption; said first,
  // whatever the policy, so its people know why
  if (encrypted(session)) return refuse('encrypted', 'An end-to-end encrypted call cannot be recorded')
  const pol = policy()
  if (!pol.enabled) return refuse('recordingOff', 'Recording calls is off on this server')
  if (!isHost(session, me)) return refuse('notAllowed', 'Only the host records the call')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  if (session.statusId !== 'CssActive') return refuse('notInCall', 'The call has not started')
  if (!session.mediaNodeId) return refuse('mediaUnavailable', 'The call has no media server')
  const existing = activeRecording(session.callSessionId)
  if (existing) return { callRecordingId: existing.callRecordingId, recording: recordingView(existing), repeated: true }
  // the recording's files count toward the host's drive quota: a full drive records nothing, and the recorder stops where
  // the room left runs out (maxBytes)
  const left = quotaLeft(me)
  if (left != null && left <= 0) return refuse('quotaFull', 'Your drive is full; free space in My files to record the call')

  const now = ec.user.nowTimestamp
  const recording = ec.entity.makeValue(RECORDING)
  recording.setSequencedIdPrimary()
  recording.setFields({
    callSessionId: session.callSessionId, ownerUserId: me, kindEnumId: KINDS[p.kind] || 'CrkPerTrack',
    statusId: 'CrsRecording', segmentPeriod: 1, policyRevision: pol.revision, ackRequired: pol.ackRequired ? 'Y' : 'N',
    mediaNodeId: session.mediaNodeId, startedDate: now,
    retentionUntilDate: pol.retentionDays ? new Date(nowMs() + pol.retentionDays * 86400000) : null,
  }, true, null, null)
  recording.create()
  const mine = caller({ callSessionId: session.callSessionId }, false).leg
  for (const leg of currentLegs(session.callSessionId)) notice(recording, leg, !!mine && mine.callParticipantId === leg.callParticipantId)
  // a recording held at its start (an acknowledgement missing) has recorded nothing: its first resume is period 1
  const want = wanted(recording)
  if (want.statusId === 'CrsPaused') {
    recording.setFields({ statusId: 'CrsPaused', pauseReason: want.pauseReason, segmentPeriod: 0 }, true, null, null)
    recording.update()
  }
  control(recording, 'start', { paused: recording.statusId === 'CrsPaused', maxBytes: left != null ? Math.floor(left) : null })
  return { callRecordingId: recording.callRecordingId, recording: recordingView(recording) }
}

/** The recording a host acts on: by id, or the one going in the call; with the session locked. */
function hostRecording(p) {
  const me = ec.user.userId
  if (!me) return { refusal: refuse('notSignedIn', 'Sign in to use calls') }
  const byId = p.callRecordingId ? one(RECORDING, { callRecordingId: p.callRecordingId }) : null
  const callSessionId = byId ? byId.callSessionId : p.callSessionId
  const session = lockSession(callSessionId)
  if (!session || !canSee(session, me)) return { refusal: refuse('notFound', 'Recording not found') }
  if (!isHost(session, me) && byId?.ownerUserId !== me) return { refusal: refuse('notAllowed', 'Only the host records the call') }
  const recording = byId ? find(RECORDING).condition('callRecordingId', byId.callRecordingId).forUpdate(true).one()
    : activeRecording(session.callSessionId)
  if (!recording || !ACTIVE.includes(recording.statusId)) return { refusal: refuse('notRecording', 'The call is not being recorded') }
  return { session, recording }
}

function stop(p) {
  const got = hostRecording(p)
  if (got.refusal) return got.refusal
  stopRecording(got.recording, null)
  return { recording: recordingView(got.recording) }
}

function stopRecording(recording, errorText, failed) {
  recording.setFields({ statusId: failed ? 'CrsFailed' : 'CrsStopped', pauseReason: null, endedDate: ec.user.nowTimestamp,
    lastError: errorText || recording.lastError || null }, true, null, null)
  recording.update()
  const now = ec.user.nowTimestamp
  for (const track of find(TRACK).condition('callRecordingId', recording.callRecordingId).condition('endedDate', null).list()) {
    track.set('endedDate', now)
    track.update()
  }
  control(recording, failed ? 'notice' : 'stop')
}

function pause(p) {
  const got = hostRecording(p)
  if (got.refusal) return got.refusal
  const recording = got.recording
  if (recording.statusId === 'CrsPaused' && recording.pauseReason === 'user') return { recording: recordingView(recording) }
  const was = recording.statusId
  recording.setFields({ statusId: 'CrsPaused', pauseReason: 'user' }, true, null, null)
  recording.update()
  control(recording, was === 'CrsRecording' ? 'pause' : 'notice')
  return { recording: recordingView(recording) }
}

function resume(p) {
  const got = hostRecording(p)
  if (got.refusal) return got.refusal
  const recording = got.recording
  if (recording.pauseReason === 'user') {
    // no longer the host's pause; the policy may still hold it
    recording.set('pauseReason', 'resumed')
    settle(recording)
  }
  return { recording: recordingView(recording) }
}

/** The caller's leg, the consent rows of all their legs and the recording going, for ack and withdraw: an answer is the person's, whichever tab they give it in. */
function myNotice(p) {
  const who = caller(p, true)
  if (who.refusal) return who
  const recording = activeRecording(who.session.callSessionId)
  if (!recording) return { refusal: refuse('notRecording', 'The call is not being recorded') }
  if (!who.leg) return { refusal: refuse('notInCall', 'You are not in this call') }
  return { who, recording, leg: who.leg, consents: who.legs.map((leg) => notice(recording, leg, false)) }
}

function ack(p) {
  const got = myNotice(p)
  if (got.refusal) return got.refusal
  const open = got.consents.filter((consent) => !consent.ackDate || consent.withdrawnDate)
  if (!open.length) return { recording: viewFor(got.recording, got.who) }
  if (open.some((consent) => consent.withdrawnDate) && consentedTooOften(got.recording, got.leg)) {
    return refuse('tooManyChanges', 'You changed your consent many times: wait a few minutes to consent again')
  }
  for (const consent of open) acknowledge(consent, 'CamClick')
  settle(got.recording)
  return { recording: viewFor(got.recording, got.who) }
}

function withdraw(p) {
  const got = myNotice(p)
  if (got.refusal) return got.refusal
  // the row keeps its notice and acknowledgement; a withdrawal already made stays as it was
  for (const consent of got.consents.filter((one) => !one.withdrawnDate)) {
    consent.set('withdrawnDate', ec.user.nowTimestamp)
    consent.update()
  }
  settle(got.recording)
  return { recording: viewFor(got.recording, got.who) }
}

/**
 * The hook for legs that are not browsers: a phone leg hears the notice as a prompt, with the acknowledgement tone (press
 * 1) under that policy. Browser and guest legs have the rtc frame instead.
 */
function notifyLeg(p) {
  const leg = one(LEG, { callLegId: p.callLegId })
  if (!leg || !isPersonLeg(leg) || isWebLeg(leg)) return { notified: false }
  const out = ec.service.sync().name('org.moqui.call.VoiceServices.notify#PhoneLeg').parameters({
    callLegId: leg.callLegId, notice: p.ackRequired === true || p.ackRequired === 'true' ? 'recordingAck' : 'recording',
  }).disableAuthz().call() || {}
  return { notified: !!out.notified }
}

/**
 * A phone leg pressed 1 (Voice.js, from its DTMF): it acknowledges the notice of the recording going in its call, logged
 * with the method dtmf, when that recording asks for acknowledgements and this leg has not given one. Any other time the
 * key is the call's own (a menu, a PIN), so nothing is recorded and nothing is refused.
 */
function legAck(p) {
  const session = lockSession(p.callSessionId)
  const leg = session && p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  if (!leg || leg.callSessionId !== session.callSessionId || leg.statusId !== 'ClsAnswered'
    || isWebLeg(leg)) return { acknowledged: false }
  const recording = activeRecording(session.callSessionId)
  if (!recording || recording.ackRequired !== 'Y') return { acknowledged: false }
  const consent = notice(recording, leg, false)
  if (consent.ackDate && !consent.withdrawnDate) return { acknowledged: false, recording: recordingView(recording) }
  acknowledge(consent, 'CamDtmf')
  settle(recording)
  return { acknowledged: true, recording: recordingView(recording) }
}

/** A change of the call (Calls.js): tolerant, so the call's own change goes on whatever happens here. */
function callChange(p) {
  ec.message.pushErrors()
  try {
    const recording = activeRecording(p.callSessionId)
    if (!recording) return {}
    if (p.change === 'ended') {
      stopRecording(recording, null)
      return {}
    }
    const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
    if (p.change === 'legBound' && leg?.statusId === 'ClsAnswered' && isPersonLeg(leg)) {
      notice(recording, leg, false)
    } else if (p.change === 'legLeft' && leg) {
      const now = ec.user.nowTimestamp
      for (const track of find(TRACK).condition({ callRecordingId: recording.callRecordingId, callLegId: leg.callLegId })
        .condition('endedDate', null).list()) {
        track.set('endedDate', now)
        track.update()
      }
    }
    settle(recording)
  } catch (err) {
    ec.logger.error(`Call recording of ${p.callSessionId} did not take the change ${p.change}: ${err && err.message ? err.message : err}`)
  } finally {
    if (ec.message.hasError()) ec.logger.error(`Call recording of ${p.callSessionId}, change ${p.change}: ${ec.message.errorsString}`)
    ec.message.clearErrors()
    ec.message.popErrors()
  }
  return {}
}

function extensionOf(contentType) {
  return contentType === 'video/webm' ? 'webm' : 'ogg'
}

function dropTemp(path) {
  try {
    ec.resource.getLocationReference('file:' + path).delete()
  } catch (err) {
    ec.logger.warn(`Call recording spool file ${path} not removed: ${err && err.message ? err.message : err}`)
  }
}

function storeSegment(p) {
  if (!p.tempPath && !p.fromLocation) return refuse('badRequest', 'A segment needs its spooled file or its received copy')
  const recording = one(RECORDING, { callRecordingId: p.callRecordingId })
  if (!recording || recording.statusId === 'CrsFailed') {
    if (p.tempPath) dropTemp(p.tempPath)
    return { stored: false }
  }
  const trackKindEnumId = TRACK_KINDS[p.trackKind] || 'CrtAudio'
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  const fields = { callRecordingId: recording.callRecordingId, callLegId: leg ? leg.callLegId : null, trackKindEnumId,
    source: p.source || null }
  let track = Array.from(find(TRACK).condition(fields).limit(1).list())[0]
  if (!track) {
    track = ec.entity.makeValue(TRACK)
    track.setSequencedIdPrimary()
    track.setFields(Object.assign({}, fields, { callParticipantId: leg ? leg.callParticipantId : null, codec: p.codec || null,
      contentType: p.contentType || null, startedDate: p.fromDate || ec.user.nowTimestamp }), true, null, null)
    track.create()
  }
  const segment = ec.entity.makeValue(SEGMENT)
  segment.setSequencedIdPrimary()
  const contentLocation = `${ROOT}/${recording.callRecordingId}/${segment.callRecordingSegmentId}.${extensionOf(p.contentType)}`
  const moved = ec.service.sync().name('org.moqui.call.CallRecordingServices.store#RecordingFile')
    .parameters({ tempPath: p.tempPath || null, fromLocation: p.fromLocation || null, contentLocation }).disableAuthz().call()
  if (ec.message.hasError()) return { stored: false }
  segment.setFields({
    callRecordingId: recording.callRecordingId, callRecordingTrackId: track.callRecordingTrackId,
    callParticipantId: track.callParticipantId, callLegId: track.callLegId, segmentPeriod: p.segmentPeriod || 0,
    segmentSeq: p.segmentSeq || 0, fromDate: p.fromDate || null, thruDate: p.thruDate || null,
    startOffsetMs: p.startOffsetMs || 0, durationMs: p.durationMs || 0, contentLocation, contentType: p.contentType || null,
    byteSize: Number(moved?.byteSize || 0), processingStatusId: 'CrgStored',
  }, true, null, null)
  segment.create()
  if (p.trackEnded && !track.endedDate) {
    track.set('endedDate', p.thruDate || ec.user.nowTimestamp)
    track.update()
  }
  // the owner's drive quota, with this file: a recording that filled it stops (its recorder's maxBytes is the first stop;
  // this one holds when the drive's other files grew meanwhile). Else the recorder is told the room left now, so files
  // added to the drive since the start stop it within a segment
  if (ACTIVE.includes(recording.statusId)) {
    const left = quotaLeft(recording.ownerUserId)
    if (left != null && left <= 0) {
      const locked = find(RECORDING).condition('callRecordingId', recording.callRecordingId).forUpdate(true).one()
      if (locked && ACTIVE.includes(locked.statusId)) {
        stopRecording(locked, ec.l10n.localize('The recording stopped: the drive quota of its owner is full'), false)
        ec.logger.warn(`Call recording ${recording.callRecordingId} stopped: the drive quota of ${recording.ownerUserId} is full`)
      }
    } else if (left != null) {
      // the recorder counts this recording's bytes from its start: what it stored already, and the room left after it
      let stored = 0
      for (const row of find(SEGMENT).condition('callRecordingId', recording.callRecordingId).selectField('byteSize').list()) {
        stored += Number(row.byteSize || 0)
      }
      try {
        control(recording, 'limit', { maxBytes: stored + left })
      } catch (err) {
        ec.logger.warn(`Call recording ${recording.callRecordingId}: its recorder was not told the quota left: ${err && err.message ? err.message : err}`)
      }
    }
  }
  return { callRecordingSegmentId: segment.callRecordingSegmentId, contentLocation, stored: true }
}

function recorderEnd(p) {
  const recording = find(RECORDING).condition('callRecordingId', p.callRecordingId).forUpdate(true).one()
  if (!recording || !ACTIVE.includes(recording.statusId)) {
    // stopped already (the call ended): keep what it says, add the error
    if (recording && p.outcome === 'failed' && !recording.lastError) {
      recording.setFields({ lastError: String(p.errorText || 'The recorder failed').slice(0, 4000) }, true, null, null)
      recording.update()
    }
    return {}
  }
  const full = p.outcome === 'limit' && (quotaLeft(recording.ownerUserId) ?? 1) <= 0
  const text = full ? ec.l10n.localize('The recording stopped: the drive quota of its owner is full')
    : p.outcome === 'limit' ? ec.l10n.localize('The recording reached its size limit')
    : String(p.errorText || ec.l10n.localize('The recorder failed')).slice(0, 4000)
  stopRecording(recording, text, p.outcome !== 'limit')
  ec.logger.warn(`Call recording ${p.callRecordingId} ended by its recorder (${p.outcome}): ${text}`)
  return {}
}

/**
 * The edge link's callRecording items (plans/archive/Edge-Node.md §5.4): a segment or the end of a recording whose media node is
 * this node's edge node, stored here as this node's own recorder's are. Only for the queue, which runs it as _edge_.
 */
function receiveEdge(p) {
  if (ec.user.username !== '_edge_') return refuse('notAllowed', 'Only the edge link queue stores an edge recording')
  // the items go from an edge node to its local node: a node that takes links (an edge or all-in-one node) stores none
  // a paired node sends it (SEC-CLU-86)
  if (['front', 'front_edge', 'edge', 'all-in-one'].includes(String(ec.factory.getConfValue('instance@node-role') || '').trim().toLowerCase())) {
    return refuse('notAllowed', 'A node that takes links stores no recording a paired node sends')
  }
  let item
  try {
    item = JSON.parse(p.payload || '{}')
  } catch (err) {
    return refuse('badRequest', 'The edge recording item is not JSON')
  }
  // only a recording of a call whose media is on this node's edge node (plans/archive/Edge-Node.md §5.4)
  const recordingId = item.op === 'segment' ? item.parameters?.callRecordingId : item.callRecordingId
  const recording = recordingId ? one(RECORDING, { callRecordingId: recordingId }) : null
  const session = recording ? one(SESSION, { callSessionId: recording.callSessionId }) : null
  const node = session?.mediaNodeId ? one('moqui.call.CallMediaNode', { instanceId: session.mediaNodeId }) : null
  if (recording && (!node || node.edgeLinked !== 'Y')) {
    return refuse('notAllowed', 'The edge node stores only recordings of calls whose media is on it')
  }
  if (item.op === 'segment') {
    if (!p.contentLocation) return refuse('badRequest', 'The edge recording segment came without its file')
    const parameters = Object.assign({}, item.parameters || {}, { tempPath: null, fromLocation: p.contentLocation })
    ec.service.sync().name('org.moqui.call.CallRecordingServices.store#RecordingSegment').parameters(parameters).disableAuthz().call()
    return {}
  }
  if (item.op === 'end') {
    ec.service.sync().name('org.moqui.call.CallRecordingServices.note#RecorderEnd').parameters({
      callRecordingId: item.callRecordingId, outcome: item.outcome, errorText: item.errorText || null,
    }).disableAuthz().call()
    return {}
  }
  return refuse('badRequest', 'Unknown edge recording item ' + item.op)
}

function segmentName(segment, track, names) {
  if (!track || track.trackKindEnumId === 'CrtMix') return ec.l10n.localize('Everyone (mixed)')
  const who = names[track.callParticipantId] || ec.l10n.localize('Someone')
  return track.source && track.source !== 'microphone' && track.source !== 'camera' ? `${who} · ${track.source}` : who
}

function find_(p) {
  const me = ec.user.userId
  if (!me) return { recordingList: [], recordingListCount: 0 }
  // the calls the user hosts, by the rule of isHost: an admitted host, or the owner of the call's link
  const hosted = Array.from(find(PARTICIPANT).condition({ userId: me, roleEnumId: 'CprHost', admissionStatusId: 'CasAdmitted' }).selectField('callSessionId')
    .orderBy('-lastUpdatedStamp,-callParticipantId').limit(500).list()).map((x) => x.callSessionId)
  const linked = Array.from(find(LINK).condition('ownerUserId', me).selectField('callLinkId').limit(200).list()).map((l) => l.callLinkId)
  if (linked.length) {
    for (const s of find(SESSION).condition('callLinkId', 'in', linked).selectField('callSessionId').limit(500).list()) hosted.push(s.callSessionId)
  }
  const byId = new Map()
  const add = (list) => { for (const r of list) byId.set(r.callRecordingId, r) }
  const scoped = (q) => (p.callSessionId ? q.condition('callSessionId', p.callSessionId) : q)
  add(scoped(find(RECORDING).condition('ownerUserId', me)).orderBy('-startedDate').limit(500).list())
  if (hosted.length) add(scoped(find(RECORDING).condition('callSessionId', 'in', Array.from(new Set(hosted)))).orderBy('-startedDate').limit(500).list())
  const all = Array.from(byId.values()).sort((a, b) => (ms(b.startedDate) || 0) - (ms(a.startedDate) || 0))
  const size = Math.min(Math.max(Number(p.pageSize) || 20, 1), 100)
  const page = all.slice(Math.max(Number(p.pageIndex) || 0, 0) * size).slice(0, size)
  const ids = page.map((r) => r.callRecordingId)
  // Each track is stored before its segments. Read segments first so a track arriving between
  // the two queries cannot leave a new segment without its kind, source or participant.
  const segments = ids.length ? Array.from(find(SEGMENT).condition('callRecordingId', 'in', ids).condition('processingStatusId', 'CrgStored')
    .orderBy('segmentPeriod').orderBy('segmentSeq').list()) : []
  const tracks = segments.length ? Array.from(find(TRACK).condition('callRecordingId', 'in', ids).list()) : []
  const sessionIds = Array.from(new Set(page.map((r) => r.callSessionId)))
  const participants = sessionIds.length ? Array.from(find(PARTICIPANT).condition('callSessionId', 'in', sessionIds).list()) : []
  const userNamesById = userNames(participants.map((x) => x.userId).concat(page.map((r) => r.ownerUserId)))
  const names = {}
  for (const x of participants) names[x.callParticipantId] = x.displayName || userNamesById[x.userId] || x.userId
  const trackById = new Map(tracks.map((tr) => [tr.callRecordingTrackId, tr]))
  const recordingList = page.map((r) => {
    const periods = new Map()
    let durationMs = 0
    for (const s of segments.filter((x) => x.callRecordingId === r.callRecordingId)) {
      const track = trackById.get(s.callRecordingTrackId)
      const period = Number(s.segmentPeriod || 0)
      if (!periods.has(period)) periods.set(period, [])
      periods.get(period).push({
        callRecordingSegmentId: s.callRecordingSegmentId, trackKind: TRACK_CODES[track?.trackKindEnumId] || 'audio',
        source: track?.source || null, callLegId: s.callLegId || null, name: segmentName(s, track, names),
        contentType: s.contentType, startOffsetMs: Number(s.startOffsetMs || 0), durationMs: Number(s.durationMs || 0),
        segmentSeq: Number(s.segmentSeq || 0), byteSize: Number(s.byteSize || 0),
      })
      if (track?.trackKindEnumId === 'CrtMix') durationMs += Number(s.durationMs || 0)
    }
    const people = participants.filter((x) => x.callSessionId === r.callSessionId).map((x) => names[x.callParticipantId])
    return Object.assign(recordingView(r), {
      ownerUserId: r.ownerUserId, ownerName: userNamesById[r.ownerUserId] || r.ownerUserId, people, durationMs,
      canDelete: r.ownerUserId === me && !ACTIVE.includes(r.statusId),
      // its transcript job (CallTranscripts.js transcribe#Recording): state and progress, for Transcribe
      transcript: r.transcriptStatusId ? { state: TRANSCRIPT_JOB_CODES[r.transcriptStatusId] || 'failed', progress: Number(r.transcriptProgress || 0),
        turnCount: r.transcriptTurnCount == null ? null : Number(r.transcriptTurnCount), failedCount: Number(r.transcriptFailedCount || 0),
        errorText: r.transcriptErrorText || null } : { state: null },
      periods: Array.from(periods.entries()).sort((a, b) => a[0] - b[0]).map(([period, list]) => ({ period, segments: list })),
    })
  })
  return { recordingList, recordingListCount: all.length }
}

function file(p) {
  const me = ec.user.userId
  const segment = p.callRecordingSegmentId ? one(SEGMENT, { callRecordingSegmentId: p.callRecordingSegmentId }) : null
  const recording = segment ? one(RECORDING, { callRecordingId: segment.callRecordingId }) : null
  if (!segment || segment.processingStatusId !== 'CrgStored' || !segment.contentLocation || !canRead(recording, me)) {
    return refuse('notFound', 'Recording not found')
  }
  const track = one(TRACK, { callRecordingTrackId: segment.callRecordingTrackId })
  const kind = TRACK_CODES[track?.trackKindEnumId] || 'audio'
  return {
    location: segment.contentLocation, contentType: segment.contentType || 'application/octet-stream',
    fileName: `call-recording-${recording.callRecordingId}-${kind}${track?.source ? '-' + track.source : ''}-` +
      `${segment.segmentPeriod || 0}-${segment.segmentSeq || 0}.${extensionOf(segment.contentType)}`,
    byteSize: Number(segment.byteSize || 0),
  }
}

/**
 * Deletes a recording's files and rows, its transcripts too, its playback variants, and its exports (one still being
 * made sees its row gone and is cancelled; a file already saved to someone's Files stays theirs); a file that does not
 * go is logged, and the rows go anyway.
 */
function deleteRecording(recording) {
  for (const segment of rows(SEGMENT, { callRecordingId: recording.callRecordingId })) {
    if (segment.contentLocation) {
      removeVariants(segment)
      try {
        ec.resource.getLocationReference(segment.contentLocation).delete()
      } catch (err) {
        ec.logger.error(`Call recording file ${segment.contentLocation} not deleted: ${err && err.message ? err.message : err}`)
      }
    }
  }
  try {
    ec.resource.getLocationReference(`${ROOT}/${recording.callRecordingId}`).delete()
  } catch (err) {
    ec.logger.debug(`Call recording folder ${recording.callRecordingId} not removed: ${err && err.message ? err.message : err}`)
  }
  for (const entity of [SEGMENT, TRACK, CONSENT_HISTORY, CONSENT, TRANSCRIPT, EXPORT]) find(entity).condition('callRecordingId', recording.callRecordingId).deleteAll()
  recording.delete()
}

function remove(p) {
  const me = ec.user.userId
  const recording = p.callRecordingId ? one(RECORDING, { callRecordingId: p.callRecordingId }) : null
  if (!recording || !canRead(recording, me)) return refuse('notFound', 'Recording not found')
  if (recording.ownerUserId !== me) return refuse('notAllowed', 'Only the one who recorded it deletes a recording')
  if (ACTIVE.includes(recording.statusId)) return refuse('notAllowed', 'Stop the recording before deleting it')
  deleteRecording(recording)
  return { deleted: true }
}

function eachSafely(label, items) {
  let done = 0
  for (const item of items) {
    ec.message.pushErrors()
    try {
      const out = ec.service.sync().name('org.moqui.call.CallRecordingServices.expire#RecordingItem')
        .parameters(Object.assign({ itemKind: label }, item)).requireNewTransaction(true).disableAuthz().call()
      if (ec.message.hasError()) ec.logger.error(`Call recording cleanup ${label} ${JSON.stringify(item)} failed: ${ec.message.errorsString}`)
      else if (out?.done) done++
    } catch (err) {
      ec.logger.error(`Call recording cleanup ${label} ${JSON.stringify(item)} failed: ${err && err.message ? err.message : err}`)
    } finally {
      ec.message.clearErrors()
      ec.message.popErrors()
    }
  }
  return done
}

function expire() {
  const now = nowMs()
  const retention = Array.from(find(RECORDING).condition('retentionUntilDate', '<', new Date(now))
    .condition('statusId', 'not-in', ACTIVE).selectField('callRecordingId').limit(500).list())
    .map((r) => ({ callRecordingId: r.callRecordingId }))
  // a node that started after the recording did has no recorder for it (a restart clears the spool too)
  const live = new Map(Array.from(find(MEDIA_NODE).condition('heartbeatDate', '>=', new Date(now - MEDIA_NODE_STALE_MS)).list())
    .map((n) => [n.instanceId, ms(n.startedDate) || 0]))
  const stale = []
  for (const r of find(RECORDING).condition('statusId', 'in', ACTIVE).limit(1000).list()) {
    const session = one(SESSION, { callSessionId: r.callSessionId })
    const restarted = (live.get(r.mediaNodeId) || 0) > (ms(r.startedDate) || 0)
    if (!session || session.statusId === 'CssEnded' || !live.has(r.mediaNodeId) || restarted) stale.push({ callRecordingId: r.callRecordingId })
  }
  const failed = Array.from(find(SEGMENT).condition('processingStatusId', 'CrgFailed').selectField('callRecordingSegmentId')
    .limit(500).list()).map((s) => ({ callRecordingSegmentId: s.callRecordingSegmentId }))
  const orphans = []
  const root = ec.resource.getLocationReference(ROOT)
  if (root.getExists() && root.isDirectory()) {
    for (const dir of root.getDirectoryEntries().slice(0, 500)) orphans.push({ location: dir.getLocation() })
  }
  const recovered = eachSafely('stale', stale) + eachSafely('failedSegment', failed) + eachSafely('orphanFiles', orphans) +
    eachSafely('staleExport', staleExports()) + eachSafely('staleTranscript', staleTranscripts())
  // transcripts waiting since a restart: their drain is woken, and takes them
  if (find(RECORDING).condition('transcriptStatusId', 'CrxPending').count() > 0) {
    try {
      ec.service.sync().name('org.moqui.call.CallTranscriptServices.drain#RecordingTranscripts').disableAuthz().call()
    } catch (err) {
      ec.logger.warn(`Call recording transcripts' drain not woken: ${err && err.message ? err.message : err}`)
    }
  }
  // files' transcript jobs: stale ones failed, unsaved ones past calls/transcript@file-job-days deleted, waiting ones taken
  let fileTranscripts = {}
  ec.message.pushErrors()
  try {
    fileTranscripts = ec.service.sync().name('org.moqui.call.CallTranscriptServices.expire#FileTranscripts').disableAuthz().call() || {}
    if (ec.message.hasError()) ec.logger.error(`File transcripts not expired: ${ec.message.errorsString}`)
  } catch (err) {
    ec.logger.error(`File transcripts not expired: ${err && err.message ? err.message : err}`)
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
  // exports waiting since a restart: the drain is woken, and takes them
  if (find(EXPORT).condition('statusId', 'CrePending').count() > 0) {
    try {
      ec.service.sync().name('org.moqui.media.MediaServices.drain#RecordingExports').disableAuthz().call()
    } catch (err) {
      ec.logger.warn(`Call recording exports' drain not woken: ${err && err.message ? err.message : err}`)
    }
  }
  return {
    deletedCount: eachSafely('retention', retention) + eachSafely('captions', [{}]) + eachSafely('assistNamed', [{}]) +
      Number(fileTranscripts.deletedCount || 0),
    recoveredCount: recovered + Number(fileTranscripts.staleCount || 0),
  }
}

function expireItem(p) {
  // the live captions calls/captions@store kept (no recording's, no voicemail's) go after calls/captions@retention-days,
  // which no one in the call can see or remove otherwise (SEC-COM-85)
  if (p.itemKind === 'captions') {
    const days = Number(ec.factory.getConfValue('calls/captions@retention-days') || 0)
    if (!(days > 0)) return { done: false }
    // a chat voice note's transcript goes with its file (ChatServices remove#AttachmentFile), never by this age
    const deleted = find(TRANSCRIPT).condition('callRecordingId', null).condition('voicemailId', null).condition('chatAttachmentId', null)
      .condition('createdDate', '<', new Date(nowMs() - days * 86400000)).deleteAll()
    return { done: deleted > 0 }
  }
  // Assist in calls' "Yes?" windows (CallAssistNamed) an hour past their end: one whose leg's leaving or Assist's going
  // off did not take it (an hour, not at once, so a node whose clock is behind the database's never sees it go early)
  if (p.itemKind === 'assistNamed') {
    const deleted = find('moqui.call.CallAssistNamed').condition('untilDate', '<', new Date(nowMs() - 3600000)).deleteAll()
    return { done: deleted > 0 }
  }
  if (p.itemKind === 'retention') {
    const recording = one(RECORDING, { callRecordingId: p.callRecordingId })
    if (!recording || ACTIVE.includes(recording.statusId) || ms(recording.retentionUntilDate) >= nowMs()) return { done: false }
    deleteRecording(recording)
    return { done: true }
  }
  if (p.itemKind === 'stale') {
    const recording = find(RECORDING).condition('callRecordingId', p.callRecordingId).forUpdate(true).one()
    if (!recording || !ACTIVE.includes(recording.statusId)) return { done: false }
    stopRecording(recording, ec.l10n.localize('The recorder stopped: the call ended or its media server stopped or restarted'), true)
    return { done: true }
  }
  if (p.itemKind === 'staleExport') {
    const row = find(EXPORT).condition('callRecordingExportId', p.callRecordingExportId).forUpdate(true).one()
    if (!row || !EXPORT_ACTIVE.includes(row.statusId)) return { done: false }
    if (row.driveId && row.path) {
      const drive = one('moqui.resource.ResourceDrive', { driveId: row.driveId })
      if (drive) dropFile(`${String(drive.rootLocation).replace(/\/+$/, '')}/${row.path}`)
    }
    row.setFields({ statusId: 'CreFailed', reasonCode: 'stale', endedDate: ec.user.nowTimestamp,
      errorText: ec.l10n.localize('The export did not end: it waited too long, or its server stopped while it was made') }, true, null, null)
    row.update()
    return { done: true }
  }
  if (p.itemKind === 'staleTranscript') {
    const row = find(RECORDING).condition('callRecordingId', p.callRecordingId).forUpdate(true).one()
    if (!row || !TRANSCRIPT_JOB_ACTIVE.includes(row.transcriptStatusId)) return { done: false }
    row.setFields({ transcriptStatusId: 'CrxFailed', transcriptReasonCode: 'stale', transcriptEndedDate: ec.user.nowTimestamp,
      transcriptErrorText: ec.l10n.localize('The transcript did not end: it waited too long, or its server stopped while it was made') },
      true, null, null)
    row.update()
    return { done: true }
  }
  if (p.itemKind === 'failedSegment') {
    const segment = one(SEGMENT, { callRecordingSegmentId: p.callRecordingSegmentId })
    if (!segment || segment.processingStatusId !== 'CrgFailed') return { done: false }
    if (segment.contentLocation) ec.resource.getLocationReference(segment.contentLocation).delete()
    segment.delete()
    return { done: true }
  }
  if (p.itemKind === 'orphanFiles') {
    // a folder per recording: one with no recording, or files no segment names in one that ended a while ago
    const location = String(p.location || '')
    if (!location.startsWith(ROOT + '/')) return { done: false }
    const id = location.slice(ROOT.length + 1).split('/')[0]
    const recording = one(RECORDING, { callRecordingId: id })
    if (recording && (ACTIVE.includes(recording.statusId) || (ms(recording.endedDate) || nowMs()) > nowMs() - ORPHAN_AGE_MS)) return { done: false }
    const named = new Set(recording ? rows(SEGMENT, { callRecordingId: id }).map((s) => s.contentLocation) : [])
    let removed = 0
    for (const entry of ec.resource.getLocationReference(location).getDirectoryEntries()) {
      if (!named.has(entry.getLocation())) {
        entry.delete()
        removed++
      }
    }
    if (!recording) ec.resource.getLocationReference(location).delete()
    return { done: removed > 0 || !recording }
  }
  throw new Error('Unknown call recording cleanup item ' + p.itemKind)
}

// ---------- exports and playback variants (plans/archive/Media.md §2.4) ----------

const EXPORT = 'moqui.call.CallRecordingExport'
const EXPORT_ACTIVE = ['CrePending', 'CreRunning']
const EXPORT_CODES = { CrePending: 'pending', CreRunning: 'running', CreDone: 'done', CreFailed: 'failed' }
/** The folder of the requester's personal drive an export is saved in. */
const EXPORT_FOLDER = 'Call recordings'
/** What an export takes a second, for the room-left check before it starts: 720p VP9 at its constant quality, MP3. */
const EXPORT_BYTES_PER_SECOND = { video: 1500000 / 8, audio: 160000 / 8 }
/** The preset of a segment's playback variant, by its track's kind. */
const VARIANT_PRESETS = ['web-audio', 'web-video']
/** The most tiles of a composed period (moqui-media MAX_TILES): more people with a camera are refused tooManyPeople. */
const MAX_TILES = 16
const DAY_MS = 86400000
/** The longest recording exported: its compose's time limit, 3 times it and 5 minutes, within a day (media::compose). */
const MAX_EXPORT_MS = Math.floor((DAY_MS - 5 * 60000) / 3)
/** The most of an avatar sent to a card, as base64: 256 KB of image. */
const AVATAR_MAX_BASE64 = Math.ceil(256 * 1024 / 3) * 4

function exportView(row) {
  if (!row) return null
  const path = row.path || null
  return {
    callRecordingExportId: row.callRecordingExportId, callRecordingId: row.callRecordingId,
    exportKind: row.exportKind, layout: row.layout || null, format: row.format || null,
    period: row.segmentPeriod == null ? null : Number(row.segmentPeriod),
    state: EXPORT_CODES[row.statusId] || 'failed', progress: Number(row.progress || 0),
    driveId: row.driveId || null, path, fileName: path ? path.split('/').pop() : null,
    byteSize: row.byteSize == null ? null : Number(row.byteSize), reasonCode: row.reasonCode || null,
    errorText: row.errorText || null, createdDate: ms(row.createdDate), endedDate: ms(row.endedDate),
  }
}

/** A recording's stored segments (of one period, when it is named), in order, with their tracks. */
function storedSegments(callRecordingId, period) {
  let query = find(SEGMENT).condition('callRecordingId', callRecordingId).condition('processingStatusId', 'CrgStored')
  if (period != null && period !== '') query = query.condition('segmentPeriod', Number(period))
  const segments = Array.from(query.orderBy('segmentPeriod').orderBy('segmentSeq').list())
  const trackIds = Array.from(new Set(segments.map((s) => s.callRecordingTrackId)))
  const tracks = new Map(trackIds.length ? Array.from(find(TRACK).condition('callRecordingTrackId', 'in', trackIds).list())
    .map((tr) => [tr.callRecordingTrackId, tr]) : [])
  return segments.map((segment) => ({ segment, track: tracks.get(segment.callRecordingTrackId) || null }))
}

/** How a segment is laid in a composed video: camera, screen, audio or mix. */
function composeKind(track) {
  if (!track || track.trackKindEnumId === 'CrtMix') return 'mix'
  if (track.trackKindEnumId === 'CrtVideo') return String(track.source || '').includes('screen') ? 'screen' : 'camera'
  return 'audio'
}

function mediaStatus() {
  ec.message.pushErrors()
  try {
    return ec.service.sync().name('org.moqui.media.MediaServices.get#MediaStatus').disableAuthz().call()?.status || {}
  } catch (err) {
    ec.logger.warn(`Recording export: the media status was not read: ${err && err.message ? err.message : err}`)
    return {}
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

/** The avatar of a user, when they published one (XMPP's avatar node, XEP-0084): base64 of at most 256 KB, else null. */
function avatarOf(userId) {
  if (!userId) return null
  try {
    const item = Array.from(find('moqui.xmpp.XmppPepItem').condition({ userId, node: 'urn:xmpp:avatar:data' })
      .orderBy('-publishedDate').limit(1).list())[0]
    const match = item && /<data[^>]*>([^<]*)<\/data>/.exec(String(item.payloadXml || ''))
    const data = match ? match[1].replace(/\s+/g, '') : ''
    return data && data.length <= AVATAR_MAX_BASE64 ? data : null
  } catch (err) {
    ec.logger.debug(`Recording export: the avatar of ${userId} was not read: ${err && err.message ? err.message : err}`)
    return null
  }
}

/** A display name with its control characters made spaces, trimmed. */
const plainName = (name) => String(name == null ? '' : name).replace(/[\u0000-\u001f\u007f-\u009f]+/g, ' ').replace(/\s+/g, ' ').trim()

/**
 * What an export of these stored segments takes: each period's length (the end of its last segment), their sum, and
 * the most tiles a period has (a person with a camera, a screen share: microphones are heard in the mix).
 */
function exportShape(stored) {
  const ends = new Map()
  const tiles = new Map()
  for (const { segment, track } of stored) {
    const at = Number(segment.segmentPeriod || 0)
    ends.set(at, Math.max(ends.get(at) || 0, Number(segment.startOffsetMs || 0) + Number(segment.durationMs || 0)))
    const kind = composeKind(track)
    if (kind === 'camera' || kind === 'screen') {
      if (!tiles.has(at)) tiles.set(at, new Set())
      tiles.get(at).add(`${track.callParticipantId || track.callRecordingTrackId}:${kind}`)
    }
  }
  return {
    durationMs: Array.from(ends.values()).reduce((a, b) => a + b, 0),
    mostTiles: Math.max(0, ...Array.from(tiles.values()).map((set) => set.size)),
  }
}

/** The time limit of an export of durationMs (moqui-host media::compose): 3 times it and 5 minutes, within the job limit and a day. */
function exportLimitMs(durationMs) {
  const jobMs = Math.max(Number(ec.factory.getConfValue('media@job-timeout-seconds') || 1800), 1) * 1000
  return Math.min(DAY_MS, Math.max(jobMs, 3 * Number(durationMs || 0) + 5 * 60000))
}

/** export#Recording: ask for a recording's export; the exports' drain runs it later, as the requester. */
function exportRecording(p) {
  const me = ec.user.userId
  const recording = p.callRecordingId ? one(RECORDING, { callRecordingId: p.callRecordingId }) : null
  if (!recording || !canRead(recording, me)) return refuse('notFound', 'Recording not found')
  if (ACTIVE.includes(recording.statusId)) return refuse('notAllowed', 'Stop the recording before exporting it')
  if (ec.user.isOutsideAccount(me)) return refuse('notAllowed', 'Your account cannot keep files on this server. Ask the people who run it.')
  const kind = p.exportKind === 'audio' ? 'audio' : 'video'
  const layout = p.layout === 'grid' ? 'grid' : 'screenLarge'
  const format = p.format === 'mp4' ? 'mp4' : 'webm'
  const period = p.period == null || p.period === '' ? null : Number(p.period)
  const stored = storedSegments(recording.callRecordingId, period)
  const mix = stored.filter((x) => composeKind(x.track) === 'mix')
  if (!mix.length && kind === 'audio') return refuse('noSound', 'The recording has no mixed sound to export')
  if (kind === 'video' && !stored.some((x) => ['camera', 'screen'].includes(composeKind(x.track)))) {
    return refuse('noVideo', 'The recording has no video; export its sound')
  }
  const shape = exportShape(stored)
  if (kind === 'video' && shape.mostTiles > MAX_TILES) {
    return refuse('tooManyPeople', `More than ${MAX_TILES} people had a camera or a screen share at once; export the sound instead`)
  }
  if (shape.durationMs > MAX_EXPORT_MS) {
    return refuse('tooLong', 'The recording is too long to export in one file')
  }
  // one export at a time for a user, of any recording
  const running = find(EXPORT).condition('userId', me).condition('statusId', 'in', EXPORT_ACTIVE).count()
  if (running > 0) return refuse('exportRunning', 'One of your exports is being made; ask again when it is done')
  // room for the file it is expected to make, as a recording's start checks its owner's drive
  const expected = Math.ceil(shape.durationMs / 1000 * EXPORT_BYTES_PER_SECOND[kind])
  const left = quotaLeft(me)
  if (left != null && left < expected) {
    return refuse('quotaFull', 'There is not enough room left in your files for the export')
  }
  const status = mediaStatus()
  if (!status.found && status.state !== 'starting') return refuse('notAvailable', 'Media processing is not available on this server')
  const encoders = Array.from(status.encoders || []).map(String)
  if (format === 'mp4' && !((encoders.includes('libx264') || encoders.some((e) => e.startsWith('h264_'))) && encoders.includes('aac'))) {
    return refuse('formatNotAvailable', 'This server makes WebM and MP3 only: its media helper has no H.264 and AAC')
  }
  const row = ec.entity.makeValue(EXPORT)
  row.setSequencedIdPrimary()
  row.setFields({
    callRecordingId: recording.callRecordingId, userId: me, exportKind: kind, layout: kind === 'video' ? layout : null,
    format, segmentPeriod: period, statusId: 'CrePending', progress: 0, durationMs: shape.durationMs, createdDate: ec.user.nowTimestamp,
  }, true, null, null)
  row.create()
  ec.service.special().name('org.moqui.call.CallRecordingServices.wake#RecordingExport')
    .parameter('callRecordingExportId', row.callRecordingExportId).registerOnCommit()
  return { callRecordingExportId: row.callRecordingExportId, export: exportView(row) }
}

/** claim#RecordingExport: the oldest waiting export whose requester has none running, marked running for the drain. */
function claimExport() {
  return ec.transaction.runUseOrBegin(null, 'A recording export was not claimed', () => {
    for (const waiting of Array.from(find(EXPORT).condition('statusId', 'CrePending').orderBy('createdDate').limit(100).list())) {
      if (find(EXPORT).condition({ userId: waiting.userId, statusId: 'CreRunning' }).count() > 0) continue
      const row = find(EXPORT).condition('callRecordingExportId', waiting.callRecordingExportId).forUpdate(true).one()
      if (!row || row.statusId !== 'CrePending') continue
      row.setFields({ statusId: 'CreRunning', startedDate: ec.user.nowTimestamp, progress: 0 }, true, null, null)
      row.update()
      const account = one('moqui.security.UserAccount', { userId: row.userId })
      return { callRecordingExportId: row.callRecordingExportId, username: account ? account.username : null }
    }
    return {}
  })
}

/** An export's row changed in a transaction of its own: run#RecordingExport holds none while the helper works. */
function exportUpdate(id, fields) {
  return ec.transaction.runUseOrBegin(null, 'The recording export was not updated', () => {
    const row = one(EXPORT, { callRecordingExportId: id })
    if (!row) return null
    row.setFields(fields, true, null, null)
    row.update()
    return row
  })
}

function exportDone(id, fields) {
  return exportUpdate(id, Object.assign({ endedDate: ec.user.nowTimestamp }, fields))
}

function exportFailed(id, reasonCode, text) {
  exportDone(id, { statusId: 'CreFailed', reasonCode, errorText: String(text || '').slice(0, 4000) })
  ec.logger.warn(`Call recording export ${id} failed (${reasonCode}): ${text}`)
  return { reasonCode }
}

/** A name for an export's file: the people and the day, with no character a file name may not have. */
function exportName(recording, people, kind, format) {
  const when = new Date(ms(recording.startedDate) || nowMs()).toISOString().slice(0, 16).replace('T', ' ').replace(':', '.')
  const who = people.slice(0, 3).join(', ') + (people.length > 3 ? ' +' + (people.length - 3) : '')
  const extension = kind === 'audio' ? (format === 'mp4' ? 'm4a' : 'mp3') : format
  const base = `${ec.l10n.localize('Call')} ${who ? who + ' ' : ''}${when}`.replace(/[\\/:*?"<>|#\u0000-\u001f]+/g, ' ').replace(/\s+/g, ' ').trim()
  return `${base.slice(0, 120)}.${extension}`
}

/** A file removed if it is there; a failure is logged. */
function dropFile(location) {
  if (!location) return
  try {
    const ref = ec.resource.getLocationReference(location)
    if (ref.getExists()) ref.delete()
  } catch (err) {
    ec.logger.warn(`Call recording export file ${location} not removed: ${err && err.message ? err.message : err}`)
  }
}

/** The folder of a drive an export goes in, made when missing, and a name in it no file has. */
function exportPlace(rootLocation, fileName) {
  const root = String(rootLocation).replace(/\/+$/, '')
  const folder = ec.resource.getLocationReference(`${root}/${EXPORT_FOLDER}`)
  if (!folder.getExists()) {
    const made = ec.resource.makeChangeSet(root).mkdir(EXPORT_FOLDER).commit(null)
    if (made.failures.length) throw new Error(`the folder ${EXPORT_FOLDER} was not made: ${made.failures[0].error}`)
  }
  const dot = fileName.lastIndexOf('.')
  const base = fileName.slice(0, dot)
  const extension = fileName.slice(dot)
  let name = fileName
  for (let n = 2; ec.resource.getLocationReference(`${root}/${EXPORT_FOLDER}/${name}`).getExists() && n < 10000; n++) {
    name = `${base} (${n})${extension}`
  }
  return { path: `${EXPORT_FOLDER}/${name}`, location: `${root}/${EXPORT_FOLDER}/${name}` }
}

/**
 * run#RecordingExport: an export the drain claimed, made by the media helper straight into the requester's personal
 * drive (streamed there by the media module), held to the room left in it. Any failure marks the export failed and
 * removes what was written; one the helpers were too busy for goes back to waiting (requeue).
 */
function runExport(p) {
  const id = p.callRecordingExportId
  const row = id ? one(EXPORT, { callRecordingExportId: id }) : null
  if (!row || row.statusId !== 'CreRunning') return {}
  // the drain runs it as its requester, unless their account is closed: nobody would be there to open the file
  if (row.userId !== ec.user.userId) return exportFailed(id, 'notAllowed', 'The requester is unavailable')
  let planned = null
  try {
    return makeExport(id, row, (location) => { planned = location })
  } catch (err) {
    if (one(EXPORT, { callRecordingExportId: id })?.statusId !== 'CreDone') dropFile(planned)
    return exportFailed(id, 'failed', 'The export failed: ' + (err && err.message ? err.message : err))
  }
}

function makeExport(id, row, plan) {
  const recording = one(RECORDING, { callRecordingId: row.callRecordingId })
  if (!recording) return exportFailed(id, 'notFound', 'The recording is gone')
  const stored = storedSegments(recording.callRecordingId, row.segmentPeriod)
  const participants = rows(PARTICIPANT, { callSessionId: recording.callSessionId })
  const userNamesById = userNames(participants.map((x) => x.userId))
  const names = {}
  for (const x of participants) names[x.callParticipantId] = plainName(x.displayName || userNamesById[x.userId] || x.userId)
  const video = row.exportKind === 'video'
  const periods = new Map()
  const withTiles = new Set()
  for (const { segment, track } of stored) {
    const kind = composeKind(track)
    // the sound alone: the mix; a video: the cameras, the screen shares and the mix (microphones are in the mix)
    if (kind === 'audio' || (!video && kind !== 'mix')) continue
    const at = Number(segment.segmentPeriod || 0)
    if (!periods.has(at)) periods.set(at, [])
    const participant = kind === 'mix' ? null : (track.callParticipantId || null)
    if (participant) withTiles.add(participant)
    periods.get(at).push({
      location: segment.contentLocation, kind, name: plainName(segmentName(segment, track, names)), participant,
      startOffsetMs: Number(segment.startOffsetMs || 0), durationMs: Number(segment.durationMs || 0),
    })
  }
  // only the people with a tile, their avatars small
  const people = {}
  for (const x of participants) {
    if (withTiles.has(x.callParticipantId)) people[x.callParticipantId] = { name: names[x.callParticipantId] || '', avatar: avatarOf(x.userId) }
  }
  // the tiles in a stable order: by person (the mix last), a camera before a screen share, then by time
  const KIND_ORDER = { camera: 0, screen: 1, mix: 2 }
  const order = (a, b) => String(a.participant || '￿').localeCompare(String(b.participant || '￿')) ||
    KIND_ORDER[a.kind] - KIND_ORDER[b.kind] || a.startOffsetMs - b.startOffsetMs
  const manifest = { periods: Array.from(periods.keys()).sort((a, b) => a - b).map((at) => ({ segments: periods.get(at).sort(order) })), people }
  // from outside since they asked
  if (ec.user.isOutsideAccount(row.userId)) return exportFailed(id, 'notAllowed', 'The requester has no personal drive')
  const drive = ec.service.sync().name('org.moqui.resource.FileServices.ensure#PersonalDrive').parameter('userId', row.userId)
    .disableAuthz().call() || {}
  const driveRow = drive.driveId ? one('moqui.resource.ResourceDrive', { driveId: drive.driveId }) : null
  if (!driveRow) return exportFailed(id, 'failed', 'The requester has no personal drive')
  const fileName = exportName(recording, participants.map((x) => names[x.callParticipantId]).filter((n) => n), row.exportKind, row.format)
  const place = exportPlace(driveRow.rootLocation, fileName)
  plan(place.location)
  exportUpdate(id, { driveId: drive.driveId, path: place.path })
  const left = quotaLeft(row.userId)
  ec.message.pushErrors()
  let out
  try {
    out = ec.service.sync().name('org.moqui.media.MediaServices.compose#Recording').parameters({
      manifest: JSON.stringify(manifest), kind: row.exportKind, layout: row.layout || 'screenLarge', format: row.format || 'webm',
      width: 1280, height: 720, outputLocation: place.location, maxBytes: left == null ? null : Math.max(left, 0),
      progressService: 'org.moqui.call.CallRecordingServices.note#ExportProgress',
      progressParameters: { callRecordingExportId: id },
    }).disableAuthz().call() || {}
    if (ec.message.hasError()) out = { reasonCode: out.reasonCode || 'failed', message: ec.message.errorsString }
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
  if (!one(EXPORT, { callRecordingExportId: id })) {
    // the recording was deleted while it was made
    dropFile(place.location)
    return {}
  }
  if (out.reasonCode === 'busy') {
    // every helper busy: back to waiting, the drain tries again later
    exportUpdate(id, { statusId: 'CrePending', startedDate: null, progress: 0, driveId: null, path: null })
    return { requeue: true }
  }
  if (out.reasonCode) {
    dropFile(place.location)
    if (out.reasonCode === 'refused' && left != null) return exportFailed(id, 'quotaFull', 'Your files have no room left for the export')
    return exportFailed(id, out.reasonCode, out.message || 'The media job failed')
  }
  exportDone(id, { statusId: 'CreDone', progress: 1, byteSize: Number(out.bytes || 0) })
  ec.message.pushErrors()
  try {
    if (ec.user.userId) {
      const recent = ec.entity.makeValue('moqui.resource.ResourceRecent')
      recent.setFields({ userId: ec.user.userId, driveId: drive.driveId, path: place.path,
        pathHash: ec.resource.digestText(place.path), lastModifiedDate: ec.user.nowTimestamp }, true, null, null)
      ec.transaction.runUseOrBegin(null, 'The export was not listed as recent', () => recent.createOrUpdate())
    }
    ec.service.sync().name('org.moqui.resource.FileServices.index#DriveFiles').parameters({ driveId: drive.driveId, pathList: [place.path] })
      .disableAuthz().call()
  } catch (err) {
    ec.logger.warn(`Call recording export ${id} saved but not indexed: ${err && err.message ? err.message : err}`)
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
  return {}
}

/**
 * Transcript jobs that will not end: waiting longer than a day, or running past three times the recording's length and
 * half an hour (a server stopped under them), within a day.
 */
function staleTranscripts() {
  const now = nowMs()
  const stale = []
  for (const row of find(RECORDING).condition('transcriptStatusId', 'in', TRANSCRIPT_JOB_ACTIVE).limit(500).list()) {
    const running = row.transcriptStatusId === 'CrxRunning'
    const since = ms(running ? row.transcriptRunDate : row.transcriptRequestedDate) || 0
    const lengthMs = Math.max((ms(row.endedDate) || 0) - (ms(row.startedDate) || 0), 0)
    const limit = running ? Math.min(DAY_MS, 3 * lengthMs + 30 * 60000) : DAY_MS
    if (since + limit < now) stale.push({ callRecordingId: row.callRecordingId })
  }
  return stale
}

/**
 * Exports that will not end: waiting longer than a day, or running past their time limit (a server stopped under
 * them). Marked failed, what they wrote removed.
 */
function staleExports() {
  const now = nowMs()
  const stale = []
  for (const row of find(EXPORT).condition('statusId', 'in', EXPORT_ACTIVE).limit(500).list()) {
    const since = ms(row.statusId === 'CreRunning' ? row.startedDate : row.createdDate) || 0
    const limit = row.statusId === 'CreRunning' ? exportLimitMs(row.durationMs) + 10 * 60000 : DAY_MS
    if (since + limit < now) stale.push({ callRecordingExportId: row.callRecordingExportId })
  }
  return stale
}

/** note#ExportProgress: the media job's progress; cancel when the export is gone (its recording deleted). */
function noteExportProgress(p) {
  const row = p.callRecordingExportId ? one(EXPORT, { callRecordingExportId: p.callRecordingExportId }) : null
  if (!row || row.statusId !== 'CreRunning') return { cancel: true }
  row.setFields({ progress: Math.min(Math.max(parseFloat(String(p.fraction ?? 0)) || 0, 0), 1) }, true, null, null)
  row.update()
  return { cancel: false }
}

/** get#RecordingExports: the current user's exports (of one recording, or all), newest first. */
function exports_(p) {
  const me = ec.user.userId
  if (!me) return { exportList: [] }
  let query = find(EXPORT).condition('userId', me)
  if (p.callRecordingId) query = query.condition('callRecordingId', p.callRecordingId)
  return { exportList: Array.from(query.orderBy('-createdDate').limit(50).list()).map(exportView) }
}

/** get#ExportFile: a done export's file in its requester's drive, for its requester only. */
function exportFile(p) {
  const me = ec.user.userId
  const row = p.callRecordingExportId ? one(EXPORT, { callRecordingExportId: p.callRecordingExportId }) : null
  if (!row || !me || row.userId !== me || row.statusId !== 'CreDone' || !row.driveId || !row.path) return refuse('notFound', 'File not found')
  const drive = one('moqui.resource.ResourceDrive', { driveId: row.driveId })
  if (!drive || drive.ownerUserId !== me) return refuse('notFound', 'File not found')
  const location = `${String(drive.rootLocation).replace(/\/+$/, '')}/${row.path}`
  if (!ec.resource.getLocationReference(location).getExists()) return refuse('notFound', 'File not found')
  return { location, fileName: row.path.split('/').pop() }
}

/** get#RecordingVariant: a segment the user may read as a browser plays everywhere (web-audio MP3, web-video). */
function recordingVariant(p) {
  const me = ec.user.userId
  const segment = p.callRecordingSegmentId ? one(SEGMENT, { callRecordingSegmentId: p.callRecordingSegmentId }) : null
  const recording = segment ? one(RECORDING, { callRecordingId: segment.callRecordingId }) : null
  if (!segment || segment.processingStatusId !== 'CrgStored' || !segment.contentLocation || !canRead(recording, me)) {
    return refuse('notFound', 'Recording not found')
  }
  const preset = p.preset === 'web-video' ? 'web-video' : 'web-audio'
  const out = ec.service.sync().name('org.moqui.media.MediaServices.get#MediaVariant')
    .parameters({ location: segment.contentLocation, preset, queueWaitSeconds: 30 }).disableAuthz().call() || {}
  if (ec.message.hasError() || out.reasonCode || !out.variantLocation) {
    return { reasonCode: out.reasonCode || 'failed', message: out.message || null }
  }
  return { location: out.variantLocation, contentType: out.contentType }
}

/** A recording's playback variants removed before its files go; a failure is logged, and the delete goes on. */
function removeVariants(segment) {
  ec.message.pushErrors()
  try {
    ec.service.sync().name('org.moqui.media.MediaServices.remove#MediaVariants')
      .parameters({ location: segment.contentLocation, presetList: VARIANT_PRESETS }).disableAuthz().call()
    if (ec.message.hasError()) ec.logger.warn(`Call recording ${segment.callRecordingId} variants not removed: ${ec.message.errorsString}`)
  } catch (err) {
    ec.logger.warn(`Call recording ${segment.callRecordingId} variants not removed: ${err && err.message ? err.message : err}`)
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

const operations = {
  state, start, stop, pause, resume, ack, withdraw, notifyLeg, legAck, callChange, storeSegment, recorderEnd, receiveEdge, find: find_, file, remove,
  expire, expireItem, recordingBytes: (p) => ({ recordingBytes: recordingBytes(p.userId) }),
  exportRecording, claimExport, runExport, noteExportProgress, exports: exports_, exportFile, recordingVariant,
}

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown call recording operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
