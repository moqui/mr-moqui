// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Videos made by a model (org.moqui.agent.VideoServices; docs/ai/Built-In-Models.md, "Making videos"): each is a job, a
// moqui.llm.LlmVideo row. request#Video checks everything about it and wakes the videos' drain (moqui-host
// src/media/drain.rs) after the commit; the drain claims the waiting ones oldest first, one at a time on a server, and runs
// each as its user: the model writes the frames into a file of its own (make#VideoFile, moqui-llm src/video), the media
// helper makes that a WebM (transcode#Media), and the WebM goes into the "Videos" folder of the user's personal drive as an
// upload of theirs does (upload#Resource: its quota, versions and index). Both files here are gone when the job ends.

const VIDEO = 'moqui.llm.LlmVideo'
const SERVICES = 'org.moqui.agent.VideoServices.'
const FILES = 'org.moqui.resource.FileServices.'
const MEDIA = 'org.moqui.media.MediaServices.'
const ACTIVE = ['LvdWaiting', 'LvdMaking', 'LvdSaving']
const RUNNING = ['LvdMaking', 'LvdSaving']
const STATE_CODES = { LvdWaiting: 'waiting', LvdMaking: 'making', LvdSaving: 'making', LvdDone: 'done', LvdFailed: 'failed', LvdCanceled: 'canceled' }
/** The folder of the user's drive the videos go in, and where a job's own files are meanwhile. */
const FOLDER = 'Videos'
const WORK = 'runtime://tmp/videos'
/** The page of a user's videos. */
const PAGE = '/qapps/system/Llm/Models/Videos'
/** The videos of one user waiting or being made at once. */
const MOST_ACTIVE = 3
/** A job waiting this long will not end, nor one being made whose row has not moved for so long: its server stopped. */
const WAITING_LIMIT_MS = 24 * 3600000
const SILENT_LIMIT_MS = 15 * 60000
/** The times a server begins a video that is cut off: a second one, as it may be what stops the model or the server. */
const MOST_ATTEMPTS = 2
/** How long the row of an ended job is kept; its file stays in the user's Files. */
const KEPT_MS = 30 * 24 * 3600000
/** How long the WebM waits for a free media helper, in seconds: the model's work is done by then. */
const HELPER_WAIT = 300
/** What every made file says of itself (IPTC's digital source type). */
const SOURCE_TYPE = 'http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia'

const { nowMillis: nowMs } = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const find = () => ec.entity.find(VIDEO).disableAuthz()
const videoOf = (llmVideoId) => llmVideoId ? find().condition({ llmVideoId }).one() : null
/** A video of the current user's own. */
const mine = (llmVideoId) => {
  const row = ec.user.userId ? videoOf(llmVideoId) : null
  return row && row.userId === ec.user.userId ? row : null
}
const words = (err) => String(err && err.message ? err.message : err)

function refuse(reasonCode, errorText) {
  return { reasonCode, errorText: ec.l10n.localize(errorText) }
}

/** A service called with its errors kept from the caller's; they answer as reasonCode failed. */
function quiet(name, parameters) {
  ec.message.pushErrors()
  try {
    const out = ec.service.sync().name(name).parameters(parameters || {}).disableAuthz().call() || {}
    return ec.message.hasError() ? { reasonCode: out.reasonCode || 'failed', message: ec.message.errorsString } : out
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

/** The row changed while its status is one of from, in a transaction of its own; null when it no longer is. */
function change(llmVideoId, from, fields) {
  return ec.transaction.runUseOrBegin(null, 'The video was not updated', () => {
    const row = find().condition({ llmVideoId }).forUpdate(true).one()
    if (!row || !from.includes(row.statusId)) return null
    row.setFields(fields, true, null, null)
    row.update()
    return row
  })
}

function view(row) {
  return { llmVideoId: row.llmVideoId, prompt: row.prompt, width: row.width, height: row.height, seconds: row.seconds,
    seed: row.seed, modelName: row.modelName, state: STATE_CODES[row.statusId], progress: Number(row.progress || 0),
    path: row.path, driveId: row.driveId, reasonCode: row.reasonCode, errorText: row.errorText,
    requestedDate: row.requestedDate, startedDate: row.startedDate, endedDate: row.endedDate }
}

/** Why the media helper cannot make the WebM, or null. */
function noHelper() {
  const status = quiet(MEDIA + 'get#MediaStatus').status || {}
  if (status.state === 'starting') return null
  if (!status.found) return 'Media processing, which makes the video file, is not available on this server'
  return status.tags ? null : 'The media helper is older than this server and cannot say in the file that a model made it: build or install it again'
}

function provider() {
  const found = quiet(SERVICES + 'get#VideoModel')
  const missing = found.available ? noHelper() : null
  return missing ? Object.assign(found, { available: false }, refuse('notAvailable', missing)) : found
}

function request(p) {
  const parameters = { prompt: String(p.prompt || '').trim(), width: p.width, height: p.height, seconds: p.seconds, seed: p.seed }
  const checked = quiet(SERVICES + 'check#Video', parameters)
  if (checked.reasonCode) return { reasonCode: checked.reasonCode, errorText: checked.errorText || checked.message }
  const missing = noHelper()
  if (missing) return refuse('notAvailable', missing)
  // one request of a user at a time, so two at once are not both the third
  ec.entity.find('moqui.security.UserAccount').disableAuthz().condition('userId', ec.user.userId).selectField('userId').forUpdate(true).one()
  if (find().condition('userId', ec.user.userId).condition('statusId', 'in', ACTIVE).count() >= MOST_ACTIVE) {
    return refuse('tooMany', 'Your earlier videos are still being made; ask again when one is done')
  }
  const row = ec.entity.makeValue(VIDEO)
  row.setSequencedIdPrimary()
  row.setFields({ userId: ec.user.userId, prompt: parameters.prompt, width: checked.width, height: checked.height,
    seconds: checked.seconds, seed: p.seed === '' ? null : p.seed, modelName: checked.modelName, statusId: 'LvdWaiting', progress: 0,
    requestedDate: ec.user.nowTimestamp }, true, null, null)
  row.create()
  ec.service.special().name(SERVICES + 'wake#Video').parameter('llmVideoId', row.llmVideoId).registerOnCommit()
  return { llmVideoId: row.llmVideoId, video: view(row) }
}

function wake(p) {
  if (mine(p.llmVideoId)?.statusId === 'LvdWaiting') quiet(MEDIA + 'drain#Videos')
  return {}
}

const attempts = (row) => Number(row.attemptCount || 0)

/** When a video of a user was last taken up, in milliseconds: now for one who has one being made, 0 for none. */
function servedMs(userId) {
  if (find().condition('userId', userId).condition('statusId', 'in', RUNNING).count() > 0) return nowMs()
  const last = Array.from(find().condition('userId', userId).condition('startedDate', 'is-not-null', null).orderBy('-startedDate').limit(1).list())[0]
  return last ? Number(last.startedDate) : 0
}

/** The oldest waiting video of the user who has waited longest for one: the users take turns. */
function claim() {
  const oldest = new Map()
  for (const row of Array.from(find().condition('statusId', 'LvdWaiting').orderBy('requestedDate').limit(200).list())) {
    if (!oldest.has(row.userId)) oldest.set(row.userId, row)
  }
  const inTurn = Array.from(oldest.values(), (row) => ({ row, served: servedMs(row.userId) })).sort((a, b) => a.served - b.served)
  for (const { row: waiting } of inTurn) {
    const row = change(waiting.llmVideoId, ['LvdWaiting'], { statusId: 'LvdMaking', startedDate: ec.user.nowTimestamp, progress: 0,
      attemptCount: attempts(waiting) + 1 })
    if (!row) continue
    const account = ec.entity.find('moqui.security.UserAccount').disableAuthz().condition('userId', row.userId).one()
    return { llmVideoId: row.llmVideoId, username: account ? account.username : null }
  }
  return {}
}

/** A file of a job removed if it is there; a failure is logged. */
function drop(location) {
  try {
    const ref = ec.resource.getLocationReference(location)
    if (ref.getExists()) ref.delete()
  } catch (err) {
    ec.logger.warn(`Video file ${location} not removed: ${words(err)}`)
  }
}

function fail(row, reasonCode, errorText) {
  const ended = change(row.llmVideoId, ACTIVE, { statusId: 'LvdFailed', endedDate: ec.user.nowTimestamp, reasonCode,
    errorText: String(errorText || '').slice(0, 4000) })
  if (!ended) return {}
  ec.logger.warn(`Video ${row.llmVideoId} failed (${reasonCode}): ${errorText}`)
  tell(ended)
  return { reasonCode }
}

/** The user told that their video is there, or is not. */
function tell(row) {
  try {
    const done = row.statusId === 'LvdDone'
    // the reason is a value of the message: a title is a template
    const title = done ? ec.l10n.localize('Your video is ready') : ec.l10n.localize('Your video was not made') + ': ${errorText}'
    const message = ec.makeNotificationMessage().topic('VideoMade').userIds([row.userId]).reason('system').title(title)
      .message({ llmVideoId: row.llmVideoId, prompt: String(row.prompt).slice(0, 200), path: row.path, errorText: row.errorText })
      .type(done ? 'success' : 'warning')
    // the page is an administrator's (System, LLM and Agents): others find the video in their Files
    if (ec.user.userId === row.userId && ec.user.hasPermission('AgentAdmin')) message.link(PAGE)
    message.send()
  } catch (err) {
    ec.logger.error(`User ${row.userId} was not told of video ${row.llmVideoId}: ${words(err)}`)
  }
}

/** A claimed video put back, for another server or this one again later; it waits, at most as long as any does. */
function putBack(row, attemptCount) {
  return change(row.llmVideoId, ['LvdMaking'], { statusId: 'LvdWaiting', startedDate: null, progress: 0, attemptCount }) ? { requeue: true } : {}
}

function run(p) {
  const row = videoOf(p.llmVideoId)
  if (!row || row.statusId !== 'LvdMaking') return {}
  // the drain runs it as its user, unless their account is closed: it has no place to go then
  if (row.userId !== ec.user.userId) return fail(row, 'notAllowed', 'The requester is unavailable')
  // not begun: this server has no model or media helper now
  if (!provider().available) return putBack(row, attempts(row) - 1)
  const base = `${WORK}/${row.llmVideoId}`
  try {
    return make(row, base)
  } catch (err) {
    return fail(row, 'failed', words(err))
  } finally {
    for (const extension of ['avi', 'web']) drop(`${base}.${extension}`)
  }
}

function make(row, base) {
  const made = quiet(SERVICES + 'make#VideoFile', { prompt: row.prompt, width: row.width, height: row.height, seconds: row.seconds,
    seed: row.seed, outputLocation: `${base}.avi`, purpose: 'request#Video', progressService: SERVICES + 'note#VideoProgress',
    progressParameters: { llmVideoId: row.llmVideoId } })
  if (made.reasonCode === 'canceled') {
    return videoOf(row.llmVideoId)?.statusId === 'LvdMaking' ? fail(row, 'failed', ec.l10n.localize('The model stopped before the video was done')) : {}
  }
  // the engine stopped, or the model went, meanwhile: the server's trouble, not the video's
  if (made.reasonCode && attempts(row) < MOST_ATTEMPTS && (made.reasonCode === 'notBuiltIn' || !provider().available)) return putBack(row, attempts(row))
  if (made.reasonCode) return fail(row, made.reasonCode, made.errorText || made.message)
  // the seed the model took makes it again
  if (!change(row.llmVideoId, ['LvdMaking'], { seed: made.seed, modelName: made.modelName })) return {}
  const by = `${ec.l10n.localize('Made by an AI model')}: ${made.modelName}, ${ec.l10n.localize('seed')} ${made.seed}`
  const web = quiet(MEDIA + 'transcode#Media', { location: `${base}.avi`, preset: 'web-video', outputLocation: `${base}.web`,
    queueWaitSeconds: HELPER_WAIT, tags: { comment: `${by}. ${SOURCE_TYPE}` } })
  if (web.reasonCode) return fail(row, web.reasonCode, web.message)
  // canceled while the file was made, or from here on too late to
  if (!change(row.llmVideoId, ['LvdMaking'], { statusId: 'LvdSaving' })) return {}
  return save(row, `${base}.web`, web.contentType === 'video/mp4' ? 'mp4' : 'webm', by)
}

/** The prompt's first words, whole ones, as the name of its file. */
function fileName(prompt) {
  const said = String(prompt).replace(/[^\p{L}\p{N} ]+/gu, ' ').replace(/\s+/g, ' ').trim()
  return (said.length <= 60 ? said : said.slice(0, 61).replace(/ [^ ]*$/, '').slice(0, 60)) || 'Video'
}

/** The file into the user's personal drive, named by the prompt's first words. */
function save(row, location, extension, versionNote) {
  const drive = quiet(FILES + 'ensure#PersonalDrive', { userId: row.userId })
  if (!drive.driveId) return fail(row, 'failed', drive.message || 'You have no personal drive')
  const name = fileName(row.prompt)
  const bytes = ec.resource.getLocationReference(location).openStream().readAllBytes()
  const out = quiet(FILES + 'upload#Resource', { driveId: drive.driveId, path: FOLDER, fileList: [bytes],
    relativePathList: [`${name}.${extension}`], conflictPolicy: 'keepBoth', versionNote })
  const saved = Array.from(out.uploadedList || [])[0]
  if (out.reasonCode || !saved || saved.outcome === 'failed') return fail(row, 'notSaved', out.message || saved?.error || 'The video was not saved')
  const done = change(row.llmVideoId, ['LvdSaving'], { statusId: 'LvdDone', progress: 1, endedDate: ec.user.nowTimestamp,
    driveId: drive.driveId, path: saved.path })
  if (done) tell(done)
  return {}
}

/** make#VideoFile's word on how far it is; cancel when the video is no longer wanted. */
function noteProgress(p) {
  const progress = Math.min(Math.max(parseFloat(String(p.fraction ?? 0)) || 0, 0), 1)
  return { cancel: !change(p.llmVideoId, ['LvdMaking'], { progress }) }
}

/** get#Videos: the current user's videos, newest first, or one of them. */
function list(p) {
  if (!ec.user.userId) return { videoList: [] }
  const query = find().condition('userId', ec.user.userId)
  if (p.llmVideoId) query.condition('llmVideoId', p.llmVideoId)
  return { videoList: Array.from(query.orderBy('-requestedDate').limit(50).list()).map(view) }
}

/** get#VideoFile: where a video's file is, for its user, while it is where it was saved. */
function file(p) {
  const row = mine(p.llmVideoId)
  const drive = row?.statusId === 'LvdDone' && row.driveId
    ? ec.entity.find('moqui.resource.ResourceDrive').disableAuthz().condition('driveId', row.driveId).one() : null
  if (!drive || drive.ownerUserId !== ec.user.userId) return refuse('notFound', 'There is no such video')
  const location = `${String(drive.rootLocation).replace(/\/+$/, '')}/${row.path}`
  if (!ec.resource.getLocationReference(location).getExists()) return refuse('notFound', 'The video was moved or deleted in Files')
  return { location, fileName: row.path.split('/').pop() }
}

/** cancel#Video: one that waits is not made, and one being made ends at the model's next step. */
function cancel(p) {
  if (!mine(p.llmVideoId)) return refuse('notFound', 'There is no such video')
  const row = change(p.llmVideoId, ['LvdWaiting', 'LvdMaking'], { statusId: 'LvdCanceled', endedDate: ec.user.nowTimestamp })
  return row ? { video: view(row) } : refuse('ended', 'It is too late to cancel the video')
}

/** delete#Video: an ended video off the user's list; its file stays in their Files. */
function remove(p) {
  const row = mine(p.llmVideoId)
  if (!row) return refuse('notFound', 'There is no such video')
  if (ACTIVE.includes(row.statusId)) return refuse('active', 'Cancel the video first')
  row.delete()
  return {}
}

/** expire#Videos: jobs that will not end are marked failed, the rows of old ones go, and the drain is woken. */
function expire() {
  let failedCount = 0
  let deletedCount = 0
  const each = (query, work) => {
    for (const row of Array.from(query.limit(500).list())) {
      try {
        work(row)
      } catch (err) {
        ec.logger.error(`Video ${row.llmVideoId} was not expired: ${words(err)}`)
      }
    }
  }
  const before = (age) => new Date(nowMs() - age)
  const stale = (row) => {
    if (!fail(row, 'stale', ec.l10n.localize('It waited too long, or its server stopped while it was made')).reasonCode) return
    failedCount++
    for (const extension of ['avi', 'web']) drop(`${WORK}/${row.llmVideoId}.${extension}`)
  }
  each(find().condition('statusId', 'LvdWaiting').condition('requestedDate', 'less-than', before(WAITING_LIMIT_MS)), stale)
  each(find().condition('statusId', 'in', RUNNING).condition('lastUpdatedStamp', 'less-than', before(SILENT_LIMIT_MS)), (row) => {
    if (row.statusId !== 'LvdMaking' || attempts(row) >= MOST_ATTEMPTS) stale(row)
    else putBack(row, attempts(row))
  })
  each(find().condition('endedDate', 'less-than', before(KEPT_MS)), (row) => {
    row.delete()
    deletedCount++
  })
  // those whose server stopped before it came to them, where this one can make them
  if (find().condition('statusId', 'LvdWaiting').count() > 0 && provider().available) quiet(MEDIA + 'drain#Videos')
  return { failedCount, deletedCount }
}

const operations = { provider, request, wake, claim, run, noteProgress, list, file, cancel, remove, expire }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown video operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
