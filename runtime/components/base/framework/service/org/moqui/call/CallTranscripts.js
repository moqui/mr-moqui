// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Transcripts of calls in Knowledge or Files (plans/archive/Machine-Learning.md §2.9, D8, D20, D36): the policy of
// org.moqui.call.CallTranscriptServices.
//
// - Three sources. A transcript kept live: the captions the call's hosts kept (CallCaptions.js startTranscript), rows
//   with the call and leg and the transcriptStartedDate store#CallTranscript tagged them with while their leg allowed
//   it; captions kept by calls/captions@store alone are never a transcript's. One made from a recording: a job of the
//   transcripts' drain (transcribeRecording asks, claimTranscript and runTranscript make it as the requester, with its
//   state and progress on the recording) runs speech to text on each leg's own Ogg Opus track
//   (SpeechServices.transcribe#Audio with turns, the batch binding), stretch by stretch with the time of each, and merges
//   the legs' turns by time; the speaker is the track's leg, no diarization (D36); the rows carry callRecordingId, so
//   they go with the recording (CallRecordings.js deleteRecording). One made from a file in Files: a job of the files'
//   transcripts' drain too (transcribeFile asks, one at a time for a user; claimFile and runFile make it as the
//   requester, its progress told by speech to text through noteFileProgress), WAV and Ogg Opus read in process and any
//   other audio or video through the media helper (SpeechServices.prepare#SpeechAudio, refused notAvailable without
//   one), within calls/transcript@max-file-mb; its document is kept on the job (CallFileTranscript) until the requester
//   saves it (save takes it and deletes the job) or discards it, or calls/transcript@file-job-days pass (expireFiles).
// - The document (documentOf): a title, the call, room, date and duration, and the people; turns as
//   `hh:mm:ss Name: text`; optionally a summary, decisions and action items by Assist (the summarize binding), the host's
//   choice in the save dialog, off by default, and refused until the host has been told when that model is not local.
// - Saved where the host picks (save): a page in a Knowledge space (update#WikiPage; the host's private notes space by
//   default, ensure#UserNotesSpace) or a Markdown file in Files (save#Text; Calls/<date> <room>.md of their personal drive
//   by default). Private to the host (D8): sharing is the space's or the file's own. Indexed as any page or file is.
//   The document is the host's thereafter: deleting the recording, or the live rows expiring
//   (calls/captions@retention-days), does not touch it (D20). A live transcript is saved during the call or after it,
//   from the call's page (the call history's Transcript), while its rows are kept.
// - Who: a live transcript is the call's hosts' (its admitted hosts and the owner of its call link, D8); a
//   recording's, whoever may play it (its owner and the call's hosts); a file's, whoever may view it. Anyone else gets
//   "not found".

const SESSION = 'moqui.call.CallSession'
const PARTICIPANT = 'moqui.call.CallParticipant'
const LINK = 'moqui.call.CallLink'
const CAPTIONS = 'moqui.call.CallCaptions'
const RECORDING = 'moqui.call.CallRecording'
const TRACK = 'moqui.call.CallRecordingTrack'
const SEGMENT = 'moqui.call.CallRecordingSegment'
const TRANSCRIPT = 'moqui.call.CallTranscript'
const FILE_JOB = 'moqui.call.CallFileTranscript'
const ACTIVE = ['CrsRecording', 'CrsPaused']
/**
 * A recording's or a file's transcript job (CallRecording.transcriptStatusId, CallFileTranscript.statusId): waiting for
 * the drain, or being made.
 */
const JOB_ACTIVE = ['CrxPending', 'CrxRunning']
const JOB_CODES = { CrxPending: 'pending', CrxRunning: 'running', CrxDone: 'done', CrxFailed: 'failed' }
/** The longest file transcribed (transcribe#File): four hours. */
const FILE_MAX_SECONDS = 4 * 3600
/** The folder of a personal drive a transcript is saved in. */
const FILE_FOLDER = 'Calls'
/** The most text a summary is asked of, in characters (the start of a longer transcript). */
const SUMMARY_CHARS = 120000

/** Why a call's recording gets no text: a guarded account's voice may be in it (docs/ai/Guarded-Accounts.md). */
const GUARDED_HEARD = 'Someone in this call has an account without AI, so its recording is not transcribed'

const {find, one, rows, toMillis: ms, nowMillis: nowMs} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const guardedCalls = ec.resource.script('component://framework/service/org/moqui/call/CallGuarded.js')

const KEEPS_NOTHING = 'Your account cannot keep a transcript on this server. Ask the people who run it.'

function refuse(reasonCode, text) {
  ec.message.addError(ec.l10n.localize(text))
  return { reasonCode }
}

// ---------- who ----------

function linkOwner(session) {
  if (!session?.callLinkId) return null
  return one(LINK, { callLinkId: session.callLinkId })?.ownerUserId || null
}

/** A host of the call: its admitted host participant, or the owner of the call link it was opened by. */
function isHost(session, userId) {
  if (!session || !userId) return false
  const participant = one(PARTICIPANT, { callSessionId: session.callSessionId, userId })
  if (participant?.roleEnumId === 'CprHost' && participant.admissionStatusId === 'CasAdmitted') return true
  return linkOwner(session) === userId
}

/** Whether the call has a live transcript: one was kept in it, or rows kept for one are there still. */
function transcriptKept(callSessionId) {
  if (one(CAPTIONS, { callSessionId })?.transcriptStartedDate) return true
  return find(TRANSCRIPT).condition('callSessionId', callSessionId).condition('transcriptStartedDate', '!=', null).count() > 0
}

/**
 * A call's live transcript, its hosts' (D8): the session, or a refusal; notKept for a call that never kept one (captions
 * kept by calls/captions@store alone are no transcript).
 */
function liveSource(callSessionId, requireCompleted = false) {
  const me = ec.user.userId
  if (!me) return { refusal: refuse('notSignedIn', 'Sign in to use calls') }
  const session = callSessionId ? one(SESSION, { callSessionId }) : null
  if (!session || !isHost(session, me)) return { refusal: refuse('notFound', 'Call not found') }
  if (!transcriptKept(callSessionId)) {
    return { refusal: requireCompleted ? { reasonCode: 'notKept' } : refuse('notKept', 'No transcript was kept of this call') }
  }
  return { session }
}

/** A recording whose transcript the user may make and read: its owner's and its call's hosts'. */
function recordingSource(callRecordingId) {
  const me = ec.user.userId
  if (!me) return { refusal: refuse('notSignedIn', 'Sign in to use calls') }
  const recording = callRecordingId ? one(RECORDING, { callRecordingId }) : null
  const session = recording ? one(SESSION, { callSessionId: recording.callSessionId }) : null
  if (!recording || !(recording.ownerUserId === me || isHost(session, me))) return { refusal: refuse('notFound', 'Recording not found') }
  return { recording, session }
}

/**
 * A file of a drive the user may view, or a video of Media that they may give to a model (Mantle's get#VideoForAssist: never
 * through a share): its location and name, or a refusal.
 */
function fileSource({ driveId, path, mediaItemId }, claimedJob = null) {
  if (!ec.user.userId) return { refusal: refuse('notSignedIn', 'Sign in first') }
  if (mediaItemId) return mediaSource(String(mediaItemId), claimedJob)
  const clean = String(path || '').split('/').filter((part) => part && part !== '.').join('/')
  if (!driveId || !clean || String(path).split('/').includes('..')) return { refusal: refuse('notFound', 'File not found') }
  const accessCall = ec.service.sync().name('org.moqui.resource.FileServices.get#DriveAccess').parameters({ driveId, path: clean })
  // The drain has no screen grant. Recheck its stored path as the signed-in requester, with no internal drive override.
  if (claimedJob && claimedJob.userId === ec.user.userId && claimedJob.driveId === driveId &&
      claimedJob.path === path && claimedJob.statusId === 'CrxRunning' && ec.artifactExecution.authzDisabled()) {
    accessCall.disableAuthz()
  }
  const access = accessCall.call() || {}
  if (ec.message.hasError() || !access.drive || !(access.level >= 1)) {
    ec.message.clearErrors()
    return { refusal: refuse('notFound', 'File not found') }
  }
  const location = `${String(access.drive.rootLocation).replace(/\/+$/, '')}/${clean}`
  const ref = ec.resource.getLocationReference(location)
  if (!ref.getExists() || ref.isDirectory()) return { refusal: refuse('notFound', 'File not found') }
  return { location, path: clean, name: clean.split('/').pop() }
}

/** A video of Media, asked of Mantle as the signed-in user, by a claimed job too, as fileSource does of a drive. */
function mediaSource(mediaItemId, claimedJob) {
  const parameters = { mediaItemId }
  const isClaimed = claimedJob && claimedJob.userId === ec.user.userId && claimedJob.mediaItemId === mediaItemId &&
    claimedJob.statusId === 'CrxRunning' && ec.artifactExecution.authzDisabled()
  const service = ec.service.sync().name('mantle.media.MediaVideoServices.get#VideoForAssist').parameters(parameters)
  if (isClaimed) service.disableAuthz()
  let got = {}
  try {
    got = service.call() || {}
  } catch (err) {
    // a server without Mantle has no Media
    ec.logger.warn(`The video ${mediaItemId} was not opened for its transcript: ${err && err.message ? err.message : err}`)
  }
  const isRefused = ec.message.hasError() || !got.location
  ec.message.clearErrors()
  if (isRefused || !ec.resource.getLocationReference(got.location).getExists()) return { refusal: refuse('notFound', 'File not found') }
  return { location: got.location, name: got.title || got.fileName, fileName: got.fileName, mediaItemId }
}

// ---------- names, dates and the document ----------

/** The names the call shows for its people: each participant's displayName, else their user's name. */
function peopleOf(callSessionId) {
  const participants = Array.from(find(PARTICIPANT).condition('callSessionId', callSessionId).orderBy('callParticipantId').list())
    .filter((p) => !['CasDenied', 'CasWaiting'].includes(p.admissionStatusId))
  const ids = Array.from(new Set(participants.map((p) => p.userId).filter((id) => id)))
  const accounts = new Map()
  if (ids.length) {
    for (const account of find('moqui.security.UserAccount').condition('userId', 'in', ids).selectField('userId')
      .selectField('userFullName').selectField('username').list()) accounts.set(account.userId, account)
  }
  const byParticipant = {}
  for (const p of participants) {
    const account = p.userId ? accounts.get(p.userId) : null
    byParticipant[p.callParticipantId] = p.displayName || account?.userFullName || account?.username || ec.l10n.localize('Someone')
  }
  return byParticipant
}

/** The room's name, else the people's, else Call: what a transcript is named by. */
function callName(session, people) {
  const room = session?.chatRoomId ? one('moqui.chat.ChatRoom', { chatRoomId: session.chatRoomId }) : null
  if (room?.roomName) return room.roomName
  const names = Array.from(new Set(people))
  if (names.length) return names.slice(0, 3).join(', ') + (names.length > 3 ? ' +' + (names.length - 3) : '')
  return ec.l10n.localize('Call')
}

/** A name a page or a file may have: letters, digits, spaces and . , ' - _ ( ) ! ? only, at most 100 characters. */
function cleanName(text) {
  return String(text || '').normalize('NFC').replace(/[^\p{L}\p{N}\p{M} .,'\-_()!?]+/gu, ' ').replace(/\s+/g, ' ').trim()
    .replace(/^\.+/, '').slice(0, 100).trim() || ec.l10n.localize('Call')
}

/** A duration as h:mm:ss, or m:ss under an hour. */
function lengthText(millis) {
  const total = Math.max(0, Math.round(Number(millis || 0) / 1000))
  const h = Math.floor(total / 3600)
  const m = Math.floor((total % 3600) / 60)
  const sec = String(total % 60).padStart(2, '0')
  return h ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`
}

/** A turn's time from the start, hh:mm:ss. */
function clock(millis) {
  const total = Math.max(0, Math.floor(Number(millis || 0) / 1000))
  const pad = (n) => String(n).padStart(2, '0')
  return `${pad(Math.floor(total / 3600))}:${pad(Math.floor((total % 3600) / 60))}:${pad(total % 60)}`
}

/** One line of text, as a turn or a list item has it. */
const oneLine = (text) => String(text || '').replace(/\s+/g, ' ').trim()

/** A name as one line of the document's Markdown: shown as it is written, with none of its characters a mark. */
const nameText = (text) => oneLine(text).replace(/[\\`*_[\]<>#|~!&]/g, '\\$&')

/** The summary's sections: the summary, the decisions and the action items. */
function summaryLines(summary) {
  const lines = [`## ${ec.l10n.localize('Summary')}`, '', oneLine(summary.summary) || '-', '', `## ${ec.l10n.localize('Decisions')}`, '']
  for (const item of summary.decisions.length ? summary.decisions : ['-']) lines.push(`- ${oneLine(item)}`)
  lines.push('', `## ${ec.l10n.localize('Action items')}`, '')
  for (const item of summary.actionItems.length ? summary.actionItems : ['-']) lines.push(`- ${oneLine(item)}`)
  lines.push('')
  return lines
}

/**
 * The document: a title, then the call, room, date and duration and the people, the summary when one was made, and the
 * turns as `hh:mm:ss Name: text`, each its own paragraph. source: {title, callName, room, startedMs, durationMs, people,
 * fileName}; turns: [{offsetMs, speaker, text}] in order.
 */
function documentOf(source, turns, summary) {
  const lines = [`# ${nameText(source.title)}`, '']
  if (source.fileName) lines.push(`- ${ec.l10n.localize('File')}: ${nameText(source.fileName)}`)
  else lines.push(`- ${ec.l10n.localize('Call')}: ${nameText(source.callName)}`)
  if (source.room) lines.push(`- ${ec.l10n.localize('Room')}: ${nameText(source.room)}`)
  if (source.startedMs) lines.push(`- ${ec.l10n.localize('Date')}: ${ec.l10n.format(new Date(source.startedMs), 'yyyy-MM-dd HH:mm')}`)
  lines.push(`- ${ec.l10n.localize('Duration')}: ${lengthText(source.durationMs)}`)
  if (source.people?.length) lines.push(`- ${ec.l10n.localize('People')}: ${source.people.map(nameText).join(', ')}`)
  lines.push('')
  if (summary) lines.push(...summaryLines(summary))
  lines.push(`## ${ec.l10n.localize('Transcript')}`, '')
  if (!turns.length) lines.push(ec.l10n.localize('Nothing was said, or nothing was transcribed.'), '')
  for (const turn of turns) lines.push(`${clock(turn.offsetMs)} ${nameText(turn.speaker)}: ${oneLine(turn.text)}`, '')
  return lines.join('\n')
}

/** The title and the default names of a call's transcript. */
function titled(session, room, startedMs, people) {
  const name = callName(session, people)
  const when = startedMs ? ec.l10n.format(new Date(startedMs), 'yyyy-MM-dd HH.mm') : ''
  const base = cleanName(`${when} ${name}`)
  return { title: `${ec.l10n.localize('Transcript')}: ${name}${when ? ' ' + when : ''}`, callName: name, room, baseName: base }
}

/** A call's live transcript: its kept rows in order, the call's people and times. */
function liveDocument(session) {
  const people = peopleOf(session.callSessionId)
  // only the captions kept for the transcript, while their leg allowed it (store#CallTranscript)
  const kept = Array.from(find(TRANSCRIPT).condition('callSessionId', session.callSessionId).condition('callRecordingId', null)
    .condition('voicemailId', null).condition('chatAttachmentId', null).condition('transcriptStartedDate', '!=', null)
    .condition('statusId', 'CtsDone').orderBy('createdDate').orderBy('callTranscriptId').list())
  const startedMs = ms(session.answeredDate) || ms(session.startedDate) || (kept.length ? ms(kept[0].createdDate) : nowMs())
  const endedMs = ms(session.endedDate) || nowMs()
  const room = session.chatRoomId ? one('moqui.chat.ChatRoom', { chatRoomId: session.chatRoomId })?.roomName || null : null
  const names = Object.values(people)
  const head = titled(session, room, startedMs, names)
  const turns = kept.map((t) => ({ offsetMs: ms(t.createdDate) - startedMs, speaker: t.speaker || ec.l10n.localize('Someone'), text: t.text }))
  return Object.assign(head, { startedMs, durationMs: Math.max(endedMs - startedMs, 0), people: names, turns })
}

/** A recording's transcript: the rows its transcript job made, merged by time; made once that job is done (perhaps with no turns). */
function recordingDocument(recording, session) {
  const people = peopleOf(recording.callSessionId)
  const kept = Array.from(find(TRANSCRIPT).condition('callRecordingId', recording.callRecordingId).condition('statusId', 'CtsDone')
    .orderBy('offsetMs').orderBy('segment').list())
  const startedMs = ms(recording.startedDate)
  const room = session?.chatRoomId ? one('moqui.chat.ChatRoom', { chatRoomId: session.chatRoomId })?.roomName || null : null
  const names = Object.values(people)
  const head = titled(session, room, startedMs, names)
  const turns = kept.map((t) => ({ offsetMs: Number(t.offsetMs || 0), speaker: t.speaker || ec.l10n.localize('Someone'), text: t.text }))
  const durationMs = (ms(recording.endedDate) || nowMs()) - (startedMs || nowMs())
  return Object.assign(head, { startedMs, durationMs: Math.max(durationMs, 0), people: names, turns,
    made: recording.transcriptStatusId === 'CrxDone' })
}

// ---------- speech to text ----------

/**
 * The turns of one audio file at `location` (WAV or Ogg Opus), each stretch of speech with its time: the batch
 * binding's text (SpeechServices.transcribe#Audio, turns). Out: { turns, failedCount, durationMs } or { reasonCode,
 * errorText }.
 */
function turnsOf(location, mediaType, purpose, maxSeconds, speakerUserIdList) {
  const out = ec.service.sync().name('org.moqui.call.SpeechServices.transcribe#Audio').parameters({
    audioLocation: location, mediaType, turns: true, userId: ec.user.userId, purpose, maxSeconds,
    speakerUserIdList, timeoutSeconds: 120,
  }).disableAuthz().call() || {}
  if (out.reasonCode) return { reasonCode: out.reasonCode, errorText: out.errorText || out.reasonCode }
  return { turns: Array.from(out.turnList || []), failedCount: Number(out.failedCount || 0), durationMs: Number(out.durationMs || 0) }
}

/** Refusals of speech to text that hold for every file: no model, none here, no quota, a guarded account's voice. */
const FATAL = ['notConfigured', 'notBuiltIn', 'quota', 'refused']

/** What the Recordings screen shows of a recording's transcript job: its state, progress and what it made, or why not. */
function jobView(recording) {
  if (!recording?.transcriptStatusId) return { state: null }
  return {
    state: JOB_CODES[recording.transcriptStatusId] || 'failed', progress: Number(recording.transcriptProgress || 0),
    turnCount: recording.transcriptTurnCount == null ? null : Number(recording.transcriptTurnCount),
    failedCount: Number(recording.transcriptFailedCount || 0), reasonCode: recording.transcriptReasonCode || null,
    errorText: recording.transcriptErrorText || null, requestedDate: ms(recording.transcriptRequestedDate),
    endedDate: ms(recording.transcriptEndedDate),
  }
}

/**
 * transcribe#Recording: asks for a recording's transcript, by whoever may play it once it stopped; the transcripts'
 * drain makes it later as the requester (runTranscript). One job at a time for a recording (transcribeRunning).
 */
function transcribeRecording({ callRecordingId }) {
  const got = recordingSource(callRecordingId)
  if (got.refusal) return got.refusal
  if (ACTIVE.includes(got.recording.statusId)) return refuse('notAllowed', 'Stop the recording before transcribing it')
  if (guardedCalls.heardIn(got.recording.callSessionId).length) return refuse('guardedInCall', GUARDED_HEARD)
  const provider = ec.service.sync().name('org.moqui.call.SpeechServices.get#SpeechProvider').parameter('feature', 'transcribe')
    .disableAuthz().call() || {}
  if (!provider.available) return refuse(provider.reasonCode || 'notConfigured', 'Transcribing needs a speech to text model: ' + (provider.errorText || 'none is set up'))
  const recording = find(RECORDING).condition('callRecordingId', callRecordingId).forUpdate(true).one()
  if (JOB_ACTIVE.includes(recording.transcriptStatusId)) return refuse('transcribeRunning', 'The recording is being transcribed already')
  recording.setFields({ transcriptStatusId: 'CrxPending', transcriptUserId: ec.user.userId, transcriptRequestedDate: ec.user.nowTimestamp,
    transcriptRunDate: null, transcriptEndedDate: null, transcriptProgress: 0, transcriptTurnCount: null, transcriptFailedCount: null,
    transcriptReasonCode: null, transcriptErrorText: null }, true, null, null)
  recording.update()
  ec.service.special().name('org.moqui.call.CallTranscriptServices.wake#RecordingTranscript')
    .parameter('callRecordingId', callRecordingId).registerOnCommit()
  return { transcript: jobView(recording) }
}

/** get#RecordingTranscript: a recording's transcript job as whoever may play it sees it. */
function recordingJob({ callRecordingId }) {
  const got = recordingSource(callRecordingId)
  if (got.refusal) return got.refusal
  return { transcript: jobView(got.recording) }
}

/** claim#RecordingTranscript: the oldest waiting transcript job, marked running for the drain, with its requester. */
function claimTranscript() {
  return ec.transaction.runUseOrBegin(null, 'A recording transcript was not claimed', () => {
    for (const waiting of Array.from(find(RECORDING).condition('transcriptStatusId', 'CrxPending').orderBy('transcriptRequestedDate')
      .selectField('callRecordingId').limit(100).list())) {
      const row = find(RECORDING).condition('callRecordingId', waiting.callRecordingId).forUpdate(true).one()
      if (!row || row.transcriptStatusId !== 'CrxPending') continue
      row.setFields({ transcriptStatusId: 'CrxRunning', transcriptRunDate: ec.user.nowTimestamp, transcriptProgress: 0 }, true, null, null)
      row.update()
      const account = row.transcriptUserId ? one('moqui.security.UserAccount', { userId: row.transcriptUserId }) : null
      return { callRecordingId: row.callRecordingId, username: account ? account.username : null }
    }
    return {}
  })
}

/**
 * A running job's fields set, in a transaction of its own (runTranscript holds none while the model works): null when
 * the recording is gone or its job is no longer running (deleted, or failed as stale), so the run stops.
 */
function jobUpdate(callRecordingId, fields) {
  return ec.transaction.runUseOrBegin(null, 'The recording transcript was not updated', () => {
    const row = find(RECORDING).condition('callRecordingId', callRecordingId).forUpdate(true).one()
    if (!row || row.transcriptStatusId !== 'CrxRunning') return null
    row.setFields(fields, true, null, null)
    row.update()
    return row
  })
}

function jobFailed(callRecordingId, reasonCode, text) {
  ec.logger.warn(`Call recording ${callRecordingId}: its transcript failed (${reasonCode}): ${text}`)
  jobUpdate(callRecordingId, { transcriptStatusId: 'CrxFailed', transcriptEndedDate: ec.user.nowTimestamp,
    transcriptReasonCode: reasonCode, transcriptErrorText: String(text || '').slice(0, 4000) })
  return {}
}

/**
 * run#RecordingTranscript (the drain, as the requester): each leg's own audio track of a recording (a mixed-only
 * recording: its mix, as one voice) to text, stretch by stretch, the turns merged by the time they were said; the rows
 * made before are replaced. A segment that fails is logged and the others go on (failedCount); its progress is noted
 * after each segment; a refusal that holds for all, or a requester who may no longer play it, fails it.
 */
function runTranscript({ callRecordingId }) {
  const row = callRecordingId ? one(RECORDING, { callRecordingId }) : null
  if (!row || row.transcriptStatusId !== 'CrxRunning') return {}
  try {
    const got = recordingSource(callRecordingId)
    ec.message.clearErrors()
    if (got.refusal) return jobFailed(callRecordingId, 'notFound', 'The one who asked may no longer play the recording')
    return makeTranscript(got.recording)
  } catch (err) {
    return jobFailed(callRecordingId, 'failed', 'The transcript failed: ' + (err && err.message ? err.message : err))
  }
}

function makeTranscript(recording) {
  const callRecordingId = recording.callRecordingId
  // asked again here: the job may have waited since a grant changed, and each piece is asked for by the model's service
  const guardedIds = guardedCalls.heardIn(recording.callSessionId)
  const people = peopleOf(recording.callSessionId)
  // The last segments can still be arriving from the edge after stop. Resolve their tracks afterwards.
  const segments = rows(SEGMENT, { callRecordingId }).filter((s) => s.processingStatusId === 'CrgStored' && s.contentLocation)
  const trackIds = new Set(segments.map((s) => s.callRecordingTrackId))
  const recorded = rows(TRACK, { callRecordingId }).filter((t) => trackIds.has(t.callRecordingTrackId))
  const tracks = recorded.filter((t) => t.trackKindEnumId === 'CrtAudio')
  const mixed = !tracks.length ? recorded.filter((t) => t.trackKindEnumId === 'CrtMix') : []
  // where each period starts, from the recording's start: its segments' start less their offset in it
  const periodStart = new Map()
  const recordingStart = ms(recording.startedDate) || 0
  for (const s of segments) {
    const at = (ms(s.fromDate) || recordingStart) - Number(s.startOffsetMs || 0) - recordingStart
    const was = periodStart.get(s.segmentPeriod)
    periodStart.set(s.segmentPeriod, was == null ? at : Math.min(was, at))
  }
  const maxSeconds = Number(ec.factory.getConfValue('calls/recording@segment-minutes') || 30) * 60 + 60
  const work = []
  for (const track of tracks.length ? tracks : mixed) {
    const speaker = track.trackKindEnumId === 'CrtMix' ? ec.l10n.localize('Everyone') : people[track.callParticipantId] || ec.l10n.localize('Someone')
    for (const segment of segments.filter((s) => s.callRecordingTrackId === track.callRecordingTrackId)
      .sort((a, b) => Number(a.segmentPeriod) - Number(b.segmentPeriod) || Number(a.segmentSeq) - Number(b.segmentSeq))) {
      work.push({ track, speaker, segment })
    }
  }
  const turns = []
  let failedCount = 0
  let lastRefusal = null
  let done = 0
  for (const { track, speaker, segment } of work) {
    const made = turnsOf(segment.contentLocation, segment.contentType || 'audio/ogg', `transcript:${callRecordingId}`, maxSeconds, guardedIds)
    done++
    if (made.reasonCode) {
      if (FATAL.includes(made.reasonCode)) return jobFailed(callRecordingId, made.reasonCode, made.errorText)
      ec.logger.warn(`Recording ${callRecordingId}: segment ${segment.callRecordingSegmentId} was not transcribed: ${made.errorText}`)
      failedCount++
      lastRefusal = made
    } else {
      failedCount += made.failedCount
      const base = Math.max(periodStart.get(segment.segmentPeriod) || 0, 0) + Number(segment.startOffsetMs || 0)
      for (const turn of made.turns) {
        turns.push({ offsetMs: base + Number(turn.startMs || 0), callLegId: track.callLegId || null, speaker, text: String(turn.text || '') })
      }
    }
    // the progress, and a stop when the recording was deleted meanwhile
    if (!jobUpdate(callRecordingId, { transcriptProgress: done / work.length })) return {}
  }
  if (!turns.length && lastRefusal) return jobFailed(callRecordingId, lastRefusal.reasonCode, lastRefusal.errorText)
  // merged by when each was said; a tie keeps the tracks' order
  turns.sort((a, b) => a.offsetMs - b.offsetMs)
  ec.message.pushErrors()
  try {
    ec.service.sync().name('org.moqui.call.CallTranscriptServices.store#RecordingTranscript').parameters({
      callRecordingId, callSessionId: recording.callSessionId, turnList: turns }).disableAuthz().call()
    if (ec.message.hasError()) return jobFailed(callRecordingId, 'failed', 'Its text was not stored: ' + ec.message.errorsString)
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
  // done, though nothing was said: the document then says so, and saves
  jobUpdate(callRecordingId, { transcriptStatusId: 'CrxDone', transcriptEndedDate: ec.user.nowTimestamp, transcriptProgress: 1,
    transcriptTurnCount: turns.length, transcriptFailedCount: failedCount })
  return {}
}

/** store#RecordingTranscript (internal, in a transaction of its own): a recording's rows replaced by its turns. */
function storeRecording({ callRecordingId, callSessionId, turnList }) {
  // deleted while it was transcribed: nothing to keep
  if (!find(RECORDING).condition('callRecordingId', callRecordingId).forUpdate(true).one()) return {}
  find(TRANSCRIPT).condition('callRecordingId', callRecordingId).deleteAll()
  const now = ec.user.nowTimestamp
  Array.from(turnList || []).forEach((turn, at) => {
    const row = ec.entity.makeValue(TRANSCRIPT)
    row.setSequencedIdPrimary()
    row.setFields({ callSessionId, callLegId: turn.callLegId || null, callRecordingId, segment: at + 1, offsetMs: Math.round(turn.offsetMs),
      speaker: turn.speaker, text: turn.text, statusId: 'CtsDone', createdDate: now }, true, null, null)
    row.create()
  })
  return {}
}

// ---------- a file's transcript: a job ----------

/** What a file's transcript job shows its requester: its state, progress and what it made, or why not. */
function fileJobView(row) {
  if (!row) return { state: null }
  return {
    canAskAssist: !!row.sourceTag, fileTranscriptId: row.fileTranscriptId, state: JOB_CODES[row.statusId] || 'failed', progress: Number(row.progress || 0),
    driveId: row.driveId, path: row.path, mediaItemId: row.mediaItemId || null, fileName: row.fileName, title: row.title || null, baseName: row.baseName || null,
    turnCount: row.turnCount == null ? null : Number(row.turnCount), failedCount: Number(row.failedCount || 0),
    durationMs: row.durationMs == null ? null : Number(row.durationMs), reasonCode: row.reasonCode || null,
    errorText: row.errorText || null, requestedDate: ms(row.requestedDate), endedDate: ms(row.endedDate),
    expireDate: ms(row.expireDate),
  }
}

/** The user's own file transcript job by its id, or a refusal: another user's is not found. */
function ownFileJob(fileTranscriptId, forUpdate) {
  const me = ec.user.userId
  if (!me) return { refusal: refuse('notSignedIn', 'Sign in first') }
  const row = fileTranscriptId ? find(FILE_JOB).condition('fileTranscriptId', fileTranscriptId).forUpdate(!!forUpdate).one() : null
  if (!row || row.userId !== me) return { refusal: refuse('notFound', 'Transcript not found') }
  return { row }
}

/** The days a file's transcript, made and not saved, is kept (calls/transcript@file-job-days). */
function fileJobDays() {
  const days = Number(ec.factory.getConfValue('calls/transcript@file-job-days'))
  return Number.isFinite(days) && days > 0 ? days : 7
}

/**
 * transcribe#File: asks for the transcript of an audio or video file, by whoever may view it, or of a video of Media
 * (mediaItemId), by whoever may give it to a model: a job the files' transcripts' drain makes later as the requester (runFile). One waiting or running at a time for a user (transcribeRunning), held
 * on the user's account row so two requests at once cannot both start one.
 */
function transcribeFile({ driveId, path, mediaItemId }) {
  const got = fileSource({ driveId, path, mediaItemId })
  if (got.refusal) return got.refusal
  const provider = ec.service.sync().name('org.moqui.call.SpeechServices.get#SpeechProvider').parameter('feature', 'transcribe')
    .disableAuthz().call() || {}
  ec.message.clearErrors()
  if (!provider.available) return refuse(provider.reasonCode || 'notConfigured', 'Transcribing needs a speech to text model: ' + (provider.errorText || 'none is set up'))
  const me = ec.user.userId
  // one at a time for a user: the account row is locked while the jobs are counted and the new one made
  find('moqui.security.UserAccount').condition('userId', me).forUpdate(true).one()
  if (find(FILE_JOB).condition('userId', me).condition('statusId', 'in', JOB_ACTIVE).count() > 0) {
    return refuse('transcribeRunning', 'A file is being transcribed for you already: wait until it is done')
  }
  const row = ec.entity.makeValue(FILE_JOB)
  row.setSequencedIdPrimary()
  const from = got.mediaItemId ? { mediaItemId: got.mediaItemId } : { driveId, path: got.path }
  row.setFields({ userId: me, ...from, fileName: got.name, statusId: 'CrxPending', requestedDate: ec.user.nowTimestamp,
    progress: 0 }, true, null, null)
  row.create()
  ec.service.special().name('org.moqui.call.CallTranscriptServices.wake#FileTranscript')
    .parameter('fileTranscriptId', row.fileTranscriptId).registerOnCommit()
  return { fileTranscript: fileJobView(row) }
}

/** get#FileTranscript: a job by its id, or the user's latest not yet saved or discarded, of one video with mediaItemId. */
function fileJob({ fileTranscriptId, mediaItemId }) {
  if (fileTranscriptId) {
    const got = ownFileJob(fileTranscriptId)
    if (got.refusal) return got.refusal
    return { fileTranscript: fileJobView(got.row) }
  }
  if (!ec.user.userId) return refuse('notSignedIn', 'Sign in first')
  const mine = find(FILE_JOB).condition('userId', ec.user.userId)
  if (mediaItemId) mine.condition('mediaItemId', mediaItemId)
  const latest = mine.orderBy('-requestedDate').orderBy('-fileTranscriptId').limit(1).list()
  return { fileTranscript: fileJobView(latest.length ? latest[0] : null) }
}

/** discard#FileTranscript: the user's own job deleted; one running stops at its next progress. */
function discardFile({ fileTranscriptId }) {
  const got = ownFileJob(fileTranscriptId, true)
  if (got.refusal) return got.refusal
  got.row.delete()
  return { discarded: true }
}

/** claim#FileTranscript: the oldest waiting file transcript job, marked running for the drain, with its requester. */
function claimFile() {
  return ec.transaction.runUseOrBegin(null, 'A file transcript was not claimed', () => {
    for (const waiting of Array.from(find(FILE_JOB).condition('statusId', 'CrxPending').orderBy('requestedDate')
      .selectField('fileTranscriptId').limit(100).list())) {
      const row = find(FILE_JOB).condition('fileTranscriptId', waiting.fileTranscriptId).forUpdate(true).one()
      if (!row || row.statusId !== 'CrxPending') continue
      row.setFields({ statusId: 'CrxRunning', runDate: ec.user.nowTimestamp, progress: 0 }, true, null, null)
      row.update()
      const account = row.userId ? one('moqui.security.UserAccount', { userId: row.userId }) : null
      return { fileTranscriptId: row.fileTranscriptId, username: account ? account.username : null }
    }
    return {}
  })
}

/**
 * A running file job's fields set, in a transaction of its own (runFile holds none while the model works): null when
 * the job is gone or no longer running (discarded, or failed as stale), so the run stops.
 */
function fileJobUpdate(fileTranscriptId, fields) {
  return ec.transaction.runUseOrBegin(null, 'The file transcript was not updated', () => {
    const row = find(FILE_JOB).condition('fileTranscriptId', fileTranscriptId).forUpdate(true).one()
    if (!row || row.statusId !== 'CrxRunning') return null
    row.setFields(fields, true, null, null)
    row.update()
    return row
  })
}

/** An ended job's expiry: calls/transcript@file-job-days from now. */
const fileExpiry = () => new Date(nowMs() + fileJobDays() * 86400000)

function fileJobFailed(fileTranscriptId, reasonCode, text) {
  ec.logger.warn(`File transcript ${fileTranscriptId} failed (${reasonCode}): ${text}`)
  fileJobUpdate(fileTranscriptId, { statusId: 'CrxFailed', endedDate: ec.user.nowTimestamp, expireDate: fileExpiry(),
    reasonCode, errorText: String(text || '').slice(0, 4000) })
  return {}
}

/** note#FileTranscriptProgress: a running job's progress; cancel when it is gone or no longer running. */
function noteFileProgress({ progressId, fraction }) {
  try {
    const row = progressId ? find(FILE_JOB).condition('fileTranscriptId', progressId).forUpdate(true).one() : null
    if (!row || row.statusId !== 'CrxRunning') return { cancel: true }
    const value = Math.min(Math.max(parseFloat(String(fraction ?? 0)) || 0, 0), 1)
    // the last stretch's text is still to come: done is said by the run, not by its progress
    row.setFields({ progress: Math.min(value, 0.99) }, true, null, null)
    row.update()
  } catch (err) {
    ec.logger.warn(`File transcript ${progressId}: its progress was not noted: ${err && err.message ? err.message : err}`)
  }
  return { cancel: false }
}

/**
 * run#FileTranscript (the drain, as the requester): the file's sound to text, as one voice (no diarization, D36), and
 * its document kept on the job for the save. WAV and Ogg Opus are read in place; any other file goes through the media
 * helper (prepare#SpeechAudio) to a temporary WAV, removed after; without one it fails notAvailable.
 */
function runFile({ fileTranscriptId }) {
  if (!ec.artifactExecution.authzDisabled()) return refuse('notAllowed', 'Only the transcript worker may run a file job')
  const row = fileTranscriptId ? one(FILE_JOB, { fileTranscriptId }) : null
  if (!row || row.statusId !== 'CrxRunning') return {}
  try {
    if (row.userId !== ec.user.userId) return fileJobFailed(fileTranscriptId, 'notFound', 'The requester is unavailable')
    const got = fileSource(row, row)
    ec.message.clearErrors()
    if (got.refusal) return fileJobFailed(fileTranscriptId, 'notFound', 'The one who asked may no longer view the file')
    return makeFileTranscript(fileTranscriptId, got)
  } catch (err) {
    return fileJobFailed(fileTranscriptId, 'failed', 'The transcript failed: ' + (err && err.message ? err.message : err))
  }
}

function makeFileTranscript(fileTranscriptId, got) {
  const sourceTag = ec.resource.getContentAddress(got.location)?.tag || null
  // only the first bytes are read to tell its type; one over calls/transcript@max-file-mb is cut to fit by the helper
  const prepared = ec.service.sync().name('org.moqui.call.SpeechServices.prepare#SpeechAudio')
    .parameters({ location: got.location, fileName: got.fileName || got.name, maxSeconds: FILE_MAX_SECONDS }).disableAuthz().call() || {}
  ec.message.clearErrors()
  if (prepared.reasonCode === 'busy') {
    // every helper is busy: back to waiting, and the drain tries again a little later
    const back = fileJobUpdate(fileTranscriptId, { statusId: 'CrxPending', runDate: null, progress: 0 })
    return back ? { requeue: true } : {}
  }
  if (prepared.reasonCode) return fileJobFailed(fileTranscriptId, prepared.reasonCode, prepared.errorText || 'The file could not be read')
  let made
  try {
    const out = ec.service.sync().name('org.moqui.call.SpeechServices.transcribe#Audio').parameters({
      audioLocation: prepared.audioLocation, mediaType: prepared.mediaType, turns: true, userId: ec.user.userId,
      purpose: `transcript:file:${fileTranscriptId}`, maxSeconds: FILE_MAX_SECONDS, timeoutSeconds: 120,
      progressService: 'org.moqui.call.CallTranscriptServices.note#FileTranscriptProgress', progressId: fileTranscriptId,
    }).disableAuthz().call() || {}
    made = out.reasonCode ? { reasonCode: out.reasonCode, errorText: out.errorText || out.reasonCode }
      : { turns: Array.from(out.turnList || []), failedCount: Number(out.failedCount || 0), durationMs: Number(out.durationMs || 0) }
  } finally {
    ec.message.clearErrors()
    if (prepared.temporary) {
      try {
        ec.resource.getLocationReference(prepared.audioLocation).delete()
      } catch (err) {
        ec.logger.warn(`A transcript's sound of ${got.name} was not removed: ${err && err.message ? err.message : err}`)
      }
    }
  }
  // discarded while it was made: nothing to keep
  if (made.reasonCode === 'canceled') return {}
  if (made.reasonCode) return fileJobFailed(fileTranscriptId, made.reasonCode, made.errorText)
  const speaker = ec.l10n.localize('Speaker')
  const source = { title: `${ec.l10n.localize('Transcript')}: ${got.name}`, fileName: got.name, durationMs: made.durationMs, people: [] }
  const turns = made.turns.map((turn) => ({ offsetMs: Number(turn.startMs || 0), speaker, text: String(turn.text || '') }))
  // done, though nothing was said: the document then says so, and saves
  fileJobUpdate(fileTranscriptId, { statusId: 'CrxDone', endedDate: ec.user.nowTimestamp, expireDate: fileExpiry(), progress: 1,
    sourceTag: sourceTag && ec.resource.getContentAddress(got.location)?.tag === sourceTag ? sourceTag : null,
    document: documentOf(source, turns, null), title: source.title, baseName: cleanName(got.mediaItemId ? got.name : got.name.replace(/\.[^.]+$/, '')),
    turnCount: turns.length, failedCount: made.failedCount, durationMs: made.durationMs })
  return {}
}

/**
 * expire#FileTranscripts (hourly, from expire#Recordings): jobs that waited or ran past a day failed (stale), ended
 * ones past their expiry deleted, and the drain woken for those still waiting. Each job on its own.
 */
function expireFiles() {
  const now = nowMs()
  let staleCount = 0
  let deletedCount = 0
  const each = (label, rowsOf, act) => {
    for (const id of rowsOf) {
      try {
        if (!ec.transaction.runUseOrBegin(null, `The file transcript ${id} was not ${label}`, () => act(id))) continue
        if (label === 'deleted') deletedCount++
        else staleCount++
      } catch (err) {
        ec.logger.error(`File transcript ${id} was not ${label}: ${err && err.message ? err.message : err}`)
      } finally {
        ec.message.clearErrors()
      }
    }
  }
  const active = Array.from(find(FILE_JOB).condition('statusId', 'in', JOB_ACTIVE).limit(500).list())
    .filter((r) => (ms(r.statusId === 'CrxRunning' ? r.runDate : r.requestedDate) || 0) + 86400000 < now).map((r) => r.fileTranscriptId)
  each('failed as stale', active, (id) => {
    const row = find(FILE_JOB).condition('fileTranscriptId', id).forUpdate(true).one()
    if (!row || !JOB_ACTIVE.includes(row.statusId)) return false
    row.setFields({ statusId: 'CrxFailed', reasonCode: 'stale', endedDate: ec.user.nowTimestamp, expireDate: fileExpiry(),
      errorText: ec.l10n.localize('The transcript did not end: it waited too long, or its server stopped while it was made') }, true, null, null)
    row.update()
    return true
  })
  const ended = Array.from(find(FILE_JOB).condition('statusId', 'in', ['CrxDone', 'CrxFailed']).condition('expireDate', '<', new Date(now))
    .selectField('fileTranscriptId').limit(1000).list()).map((r) => r.fileTranscriptId)
  each('deleted', ended, (id) => {
    const row = find(FILE_JOB).condition('fileTranscriptId', id).forUpdate(true).one()
    if (!row || JOB_ACTIVE.includes(row.statusId)) return false
    row.delete()
    return true
  })
  // jobs waiting since a restart: their drain is woken, and takes them
  if (find(FILE_JOB).condition('statusId', 'CrxPending').count() > 0) {
    try {
      ec.service.sync().name('org.moqui.call.CallTranscriptServices.drain#FileTranscripts').disableAuthz().call()
    } catch (err) {
      ec.logger.warn(`File transcripts' drain not woken: ${err && err.message ? err.message : err}`)
    }
  }
  return { deletedCount, staleCount }
}

// ---------- the summary ----------

/** Who would summarize: the summarize binding's provider and whether it is on this deployment's own network. */
function summaryProvider() {
  if (!ec.factory.hasFeature('llm')) return { available: false, local: false, providerLabel: null }
  const out = ec.service.sync().name('org.moqui.call.SpeechServices.get#SpeechProvider').parameter('feature', 'summarize')
    .disableAuthz().call() || {}
  ec.message.clearErrors()
  return { available: !!out.available, local: !!out.local, providerLabel: out.providerLabel || null }
}

/** The refusal of a summary of a call a guarded account was in, or null. */
function guardedSummary(callSessionId) {
  return guardedCalls.heardIn(callSessionId).length
    ? refuse('guardedInCall', 'Someone in this call has an account without AI, so no summary is made of it') : null
}

/** A summary, decisions and action items of a transcript's turns (as text) by the summarize binding, or { error }. */
function summarize(transcript) {
  const text = String(transcript || '').trim().slice(0, SUMMARY_CHARS)
  if (!text) return { error: ec.l10n.localize('There is nothing to summarize') }
  try {
    const out = ec.llm.complete({
      feature: 'summarize', allowInTransaction: true,
      system: 'You summarize the transcript of a call. Write a short summary of what was discussed, the decisions made, ' +
        'and the action items with who takes each when the transcript says. Use only what the transcript says.',
      prompt: text, schemaName: 'call_summary',
      schema: { type: 'object', additionalProperties: false, required: ['summary', 'decisions', 'actionItems'],
        properties: { summary: { type: 'string' }, decisions: { type: 'array', items: { type: 'string' } },
          actionItems: { type: 'array', items: { type: 'string' } } } },
    })
    const json = out?.json || {}
    return { summary: String(json.summary || ''), decisions: Array.from(json.decisions || []).map(String),
      actionItems: Array.from(json.actionItems || []).map(String) }
  } catch (err) {
    ec.logger.warn(`A transcript's summary was not made: ${err && err.message ? err.message : err}`)
    return { error: String(err && err.message ? err.message : err) }
  }
}

// ---------- the operations ----------

/** The document of a call's live transcript or a recording's: { source, refusal }. */
function sourceDocument(p) {
  if (p.callRecordingId) {
    const got = recordingSource(p.callRecordingId)
    if (got.refusal) return got
    // The reader asks only for an existing transcript. Check playback rights first, then skip old
    // turns from an earlier job while the current one is pending or failed.
    if (p.requireCompleted && got.recording.transcriptStatusId !== 'CrxDone') return { refusal: { reasonCode: 'notTranscribed' } }
    return { doc: Object.assign(recordingDocument(got.recording, got.session), { kind: 'recording',
      callSessionId: got.recording.callSessionId }) }
  }
  const got = liveSource(p.callSessionId, p.requireCompleted)
  if (got.refusal) return got
  return { doc: Object.assign(liveDocument(got.session), { kind: 'live', made: true, callSessionId: got.session.callSessionId }) }
}

/**
 * get#TranscriptOptions: what the save dialog shows: the defaults, the summary's provider, whether it outlives its
 * source. A read: the user's notes space is named as it will be, made only by a save. notAllowed for an account from outside,
 * which has neither notes nor files of its own to save it to.
 */
function options(p) {
  if (ec.user.isOutsideAccount()) return refuse('notAllowed', KEEPS_NOTHING)
  let base = null
  let kind = 'file'
  let turnCount = null
  if (p.fileTranscriptId) {
    const got = ownFileJob(p.fileTranscriptId)
    if (got.refusal) return got.refusal
    base = got.row.baseName || cleanName(String(got.row.fileName || '').replace(/\.[^.]+$/, ''))
    turnCount = got.row.turnCount == null ? null : Number(got.row.turnCount)
  } else if (p.driveId) {
    const got = fileSource(p)
    if (got.refusal) return got.refusal
    base = cleanName(got.name.replace(/\.[^.]+$/, ''))
  } else {
    const got = sourceDocument(p)
    if (got.refusal) return got.refusal
    base = got.doc.baseName
    kind = got.doc.kind
    turnCount = got.doc.turns.length
  }
  // the id and name ensure#UserNotesSpace gives the space when it makes it (WikiServices)
  const notesSpaceId = `NOTES_${ec.user.userId}`
  const notesSpace = one('moqui.resource.wiki.WikiSpace', { wikiSpaceId: notesSpaceId })
  const account = one('moqui.security.UserAccount', { userId: ec.user.userId })
  return { options: {
    kind, turnCount, pageName: base, filePath: `${FILE_FOLDER}/${base}.md`,
    notesSpaceId, notesSpaceName: notesSpace?.description || 'Notes of ' + (account?.userFullName || account?.username || ec.user.userId),
    // a saved document is the host's: deleting the recording, or the kept rows expiring, leaves it (D20)
    outlivesSource: kind !== 'file',
    summary: summaryProvider(),
  } }
}

/**
 * get#TranscriptDocument: the document of a call's live transcript or a recording's, as it would be saved (no summary). With
 * summary, also the summary, decisions and action items alone (summaryText) by the summarize binding, as save#Transcript
 * makes them, refused alike: noSummary with no model set up, summaryNotLocal until summaryNoticeSeen when that model is not
 * local; a summary that fails is summaryError (Big-Reviews1 6.11, B-7: a call logged on a record with its summary).
 */
function getDocument(p) {
  const got = sourceDocument(p)
  if (got.refusal) return got.refusal
  const out = { title: got.doc.title, document: documentOf(got.doc, got.doc.turns, null), turnCount: got.doc.turns.length }
  if (!(p.summary === true || p.summary === 'true')) return out
  if (got.doc.kind === 'recording' && !got.doc.made) return refuse('notTranscribed', 'Transcribe the recording first')
  const guarded = guardedSummary(got.doc.callSessionId)
  if (guarded) return guarded
  const provider = summaryProvider()
  if (!provider.available) return refuse('noSummary', 'No model is set up to summarize')
  if (!provider.local && !(p.summaryNoticeSeen === true || p.summaryNoticeSeen === 'true')) {
    return refuse('summaryNotLocal', `The summary is made by ${provider.providerLabel || 'a model'} outside this server: confirm to send the transcript there`)
  }
  const made = summarize(got.doc.turns.map((turn) => `${clock(turn.offsetMs)} ${oneLine(turn.speaker)}: ${oneLine(turn.text)}`).join('\n'))
  if (made.error) return Object.assign(out, { summaryError: made.error })
  return Object.assign(out, { summaryText: summaryLines(made).join('\n') })
}

/** A page name or file path no page or file there has: the name, then "name (2)" and on. */
function freePageName(wikiSpaceId, name) {
  let candidate = name
  for (let n = 2; n < 1000 && find('moqui.resource.wiki.WikiPage').condition({ wikiSpaceId, pagePath: candidate }).count() > 0; n++) {
    candidate = `${name} (${n})`
  }
  return candidate
}

function freeFilePath(rootLocation, path) {
  const root = String(rootLocation).replace(/\/+$/, '')
  const dot = path.lastIndexOf('.')
  const stem = dot > path.lastIndexOf('/') ? path.slice(0, dot) : path
  const extension = dot > path.lastIndexOf('/') ? path.slice(dot) : ''
  let candidate = path
  for (let n = 2; n < 1000 && ec.resource.getLocationReference(`${root}/${candidate}`).getExists(); n++) candidate = `${stem} (${n})${extension}`
  return candidate
}

/**
 * save#Transcript: the document saved where the host picks, private to them by default. Its source: a call's live
 * transcript (callSessionId), a recording's (callRecordingId, transcribed first), or a file's (fileTranscriptId: the
 * user's own job once done, deleted once its document is saved). With summary the summarize binding adds a summary, decisions and action
 * items; refused (summaryNotLocal) until the host was told (summaryNoticeSeen) when that model is not local.
 */
function save(p) {
  const target = p.target === 'files' ? 'files' : 'knowledge'
  const wantSummary = p.summary === true || p.summary === 'true'
  let doc
  let fileJobId = null
  if (p.callSessionId || p.callRecordingId) {
    const got = sourceDocument(p)
    if (got.refusal) return got.refusal
    if (got.doc.kind === 'recording' && !got.doc.made) return refuse('notTranscribed', 'Transcribe the recording first')
    doc = got.doc
  } else if (p.fileTranscriptId) {
    const got = ownFileJob(p.fileTranscriptId)
    if (got.refusal) return got.refusal
    if (got.row.statusId !== 'CrxDone' || !got.row.document) return refuse('notTranscribed', 'The file is not transcribed yet')
    fileJobId = got.row.fileTranscriptId
    doc = { title: oneLine(got.row.title) || ec.l10n.localize('Transcript'), baseName: got.row.baseName || cleanName(got.row.title),
      text: String(got.row.document) }
  } else {
    if (!ec.user.userId) return refuse('notSignedIn', 'Sign in first')
    return refuse('noSource', 'Nothing to save: no call, recording or file transcript')
  }
  let summary = null
  let summaryError = null
  if (wantSummary) {
    const guarded = guardedSummary(doc.callSessionId)
    if (guarded) return guarded
    const provider = summaryProvider()
    if (!provider.available) return refuse('noSummary', 'No model is set up to summarize')
    if (!provider.local && !(p.summaryNoticeSeen === true || p.summaryNoticeSeen === 'true')) {
      return refuse('summaryNotLocal', `The summary is made by ${provider.providerLabel || 'a model'} outside this server: confirm to send the transcript there`)
    }
    // a file's document: its turns are the lines that start with a time
    const transcript = doc.turns ? doc.turns.map((turn) => `${clock(turn.offsetMs)} ${oneLine(turn.speaker)}: ${oneLine(turn.text)}`).join('\n')
      : doc.text.split('\n').filter((line) => /^\d\d:\d\d:\d\d /.test(line)).join('\n')
    const made = summarize(transcript)
    if (made.error) summaryError = made.error
    else summary = made
  }
  let text = doc.text || documentOf(doc, doc.turns, summary)
  if (doc.text && summary) {
    // a file's document: the summary goes in before its transcript
    const heading = `## ${ec.l10n.localize('Transcript')}`
    const at = text.indexOf(heading)
    const block = summaryLines(summary).join('\n') + '\n'
    text = at >= 0 ? text.slice(0, at) + block + text.slice(at) : text + '\n' + block
  }
  const versionNote = ec.l10n.localize('Call transcript')
  // no space or drive of their own is made for them; one shared with them that they may write takes it
  if (!(target === 'knowledge' ? p.wikiSpaceId : p.saveDriveId) && ec.user.isOutsideAccount()) return refuse('notAllowed', KEEPS_NOTHING)
  if (target === 'knowledge') {
    let wikiSpaceId = p.wikiSpaceId || null
    if (!wikiSpaceId) {
      wikiSpaceId = (ec.service.sync().name('org.moqui.resource.WikiServices.ensure#UserNotesSpace').call() || {}).wikiSpaceId
      if (ec.message.hasError() || !wikiSpaceId) return {}
    }
    const pageName = freePageName(wikiSpaceId, cleanName(p.pageName || doc.baseName))
    // what was said is anybody's text: no raw HTML, also in a space that allows any
    const out = ec.service.sync().name('org.moqui.resource.WikiServices.update#WikiPage').parameters({ wikiSpaceId, pageName,
      pageText: StringUtilities.cleanMarkdown(text), wikiType: 'md', versionNote }).call() || {}
    if (ec.message.hasError()) return {}
    savedFileJob(fileJobId)
    return { saved: { target, wikiSpaceId, wikiPageId: out.wikiPageId || null, pagePath: out.pagePath || pageName,
      summaryMade: !!summary, summaryError } }
  }
  // the host's personal drive, else a drive they name, once they may write there (save#Text checks again); before that,
  // no path of it is looked at
  let driveId = p.saveDriveId || null
  if (!driveId) {
    driveId = (ec.service.sync().name('org.moqui.resource.FileServices.ensure#PersonalDrive').call() || {}).driveId
    if (ec.message.hasError() || !driveId) return {}
  } else {
    const access = ec.service.sync().name('org.moqui.resource.FileServices.get#DriveAccess').parameter('driveId', driveId).call() || {}
    const writable = !ec.message.hasError() && !!access.drive && !!access.canWrite
    ec.message.clearErrors()
    if (!writable) return refuse('notFound', 'Drive not found, or you may not save files there')
  }
  const drive = one('moqui.resource.ResourceDrive', { driveId })
  if (!drive) return refuse('notFound', 'Drive not found, or you may not save files there')
  const asked = String(p.filePath || '').split('/').filter((part) => part && part !== '.' && part !== '..').join('/')
  const path = freeFilePath(drive.rootLocation, asked || `${FILE_FOLDER}/${doc.baseName}.md`)
  ec.service.sync().name('org.moqui.resource.FileServices.save#Text').parameters({ driveId, path, text, versionNote }).call()
  if (ec.message.hasError()) return {}
  savedFileJob(fileJobId)
  return { saved: { target, driveId, path, summaryMade: !!summary, summaryError } }
}

/** A file's transcript job, its document saved: deleted (a failure is logged; it expires all the same). */
function savedFileJob(fileTranscriptId) {
  if (!fileTranscriptId) return
  try {
    ec.transaction.runUseOrBegin(null, 'The saved file transcript was not removed', () => {
      find(FILE_JOB).condition('fileTranscriptId', fileTranscriptId).deleteAll()
    })
  } catch (err) {
    ec.logger.warn(`File transcript ${fileTranscriptId} saved but not removed: ${err && err.message ? err.message : err}`)
  }
}

const operations = { options, getDocument, transcribeRecording, recordingJob, claimTranscript, runTranscript, storeRecording,
  transcribeFile, fileJob, discardFile, claimFile, runFile, noteFileProgress, expireFiles, save }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown call transcript operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
