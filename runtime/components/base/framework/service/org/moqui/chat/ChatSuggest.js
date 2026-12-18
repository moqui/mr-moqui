// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Composer suggestions (docs/tools/Comms.md "Composer suggestions"): the services of
// org.moqui.chat.ChatSuggestServices. A member of a room may have up to MAX short drafts (ChatComposerSuggestion) that an
// app set; the room view shows them above the composer. A tap puts the text in the composer and sends nothing; × hides
// them. A use or a dismiss clears the list; the app learns of it by a SECA on use#ComposerSuggestion or
// dismiss#ComposerSuggestions (their out-parameters carry its refs). A change goes to the member's clients as a room push
// {kind: room, action: suggestions}, and the client reads the list again.

const MEMBER = 'moqui.chat.ChatRoomMember'
const SUGGESTION = 'moqui.chat.ChatComposerSuggestion'
const CHAT = 'org.moqui.chat.ChatServices'

/** At most this many suggestions, each at most MAX_TEXT characters. */
const MAX = 3
const MAX_TEXT = 200

const find = (entity) => ec.entity.find(entity).disableAuthz()
const {blank} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const parse = (text) => { if (!text) return []; try { const value = JSON.parse(text); return Array.isArray(value) ? value : [] } catch (err) { return [] } }

function refuse(reasonCode, text) {
  ec.message.addError(ec.l10n.localize(text))
  return { reasonCode }
}

function isMember(chatRoomId, userId) {
  return !blank(userId) && find(MEMBER).condition({ chatRoomId, userId }).condition('leftDate', null).count() > 0
}

/** The row of a member, locked for a change; null when there is none. */
function rowOf(chatRoomId, userId, lock) {
  return find(SUGGESTION).condition({ chatRoomId, userId }).forUpdate(!!lock).one()
}

/** Tells the member's clients to read the list again (a room push; no feed entry: the list is not room history). */
function pushTo(chatRoomId, userId) {
  ec.service.sync().name(CHAT + '.record#UserChange').parameters({ userIdList: [userId], changeKind: 'room', chatRoomId,
    change: { reason: 'suggestions' }, pushMessage: { kind: 'room', action: 'suggestions', chatRoomId } }).disableAuthz().call()
}

/** set#ComposerSuggestions: the app's list for a member, checked; an empty list clears it. */
function setSuggestions(p) {
  if (!isMember(p.chatRoomId, p.userId)) return refuse('notMember', 'The user is not a member of this room')
  const given = Array.from(p.suggestionList || [])
  const list = []
  for (const one of given) {
    const text = String((one && typeof one === 'object' ? one.text : one) || '').trim()
    if (!text || text.length > MAX_TEXT) return refuse('badText', `A suggestion is 1 to ${MAX_TEXT} characters`)
    if (list.some((have) => have.text === text)) continue
    const ref = one && typeof one === 'object' && !blank(one.ref) ? String(one.ref) : null
    list.push(ref ? { text, ref } : { text })
  }
  // the count after the same texts are taken out
  if (list.length > MAX) return refuse('tooMany', `At most ${MAX} suggestions`)
  const row = rowOf(p.chatRoomId, p.userId, true)
  const fields = { suggestionsJson: list.length ? JSON.stringify(list) : null, sourceRef: list.length && !blank(p.sourceRef) ? String(p.sourceRef) : null,
    setByUserId: ec.user.userId || null, setDate: ec.user.nowTimestamp }
  if (row) {
    if ((row.suggestionsJson || null) === fields.suggestionsJson && (row.sourceRef || null) === fields.sourceRef) return { suggestionList: list }
    row.setFields(fields, true, null, null)
    row.update()
  } else if (list.length) {
    ec.entity.makeValue(SUGGESTION).setFields(Object.assign({ chatRoomId: p.chatRoomId, userId: p.userId }, fields), true, null, null).create()
  } else {
    return { suggestionList: list }
  }
  pushTo(p.chatRoomId, p.userId)
  return { suggestionList: list }
}

/** get#ComposerSuggestions: the current user's list, texts only. */
function getSuggestions(p) {
  const userId = ec.user.userId
  if (!isMember(p.chatRoomId, userId)) return { suggestionList: [] }
  const row = rowOf(p.chatRoomId, userId, false)
  const list = row ? parse(row.suggestionsJson) : []
  return { suggestionList: list.map((one) => ({ text: String(one.text || '') })).filter((one) => one.text), setDate: list.length ? row.setDate : null }
}

/** Clears a member's list (the current user's by default); the row as it was, or null when there was none. */
function clearMine(chatRoomId, userId = ec.user.userId) {
  if (!isMember(chatRoomId, userId)) return null
  const row = rowOf(chatRoomId, userId, true)
  if (!row || !row.suggestionsJson) return null
  const was = { list: parse(row.suggestionsJson), sourceRef: row.sourceRef || null }
  row.setFields({ suggestionsJson: null, sourceRef: null }, true, null, null)
  row.update()
  pushTo(chatRoomId, userId)
  return was
}

/** use#ComposerSuggestion: the text at index for the composer (nothing is sent); the list is cleared. */
function useSuggestion(p) {
  const userId = ec.user.userId
  const row = isMember(p.chatRoomId, userId) ? rowOf(p.chatRoomId, userId, true) : null
  const list = row ? parse(row.suggestionsJson) : []
  const index = Number(p.index)
  const one = Number.isInteger(index) && index >= 0 ? list[index] : null
  if (!one || (!blank(p.text) && String(p.text) !== one.text)) return refuse('none', 'That suggestion is gone')
  const was = clearMine(p.chatRoomId)
  return { text: one.text, ref: one.ref || null, sourceRef: was ? was.sourceRef : null, userId }
}

/** dismiss#ComposerSuggestions: × hides the list; the refs that were shown go out for the app's SECA. */
function dismissSuggestions(p) {
  const was = clearMine(p.chatRoomId)
  if (!was) return { refList: [], dismissed: false, userId: ec.user.userId }
  return { refList: was.list.map((one) => one.ref || null).filter((ref) => ref), sourceRef: was.sourceRef, userId: ec.user.userId, dismissed: true }
}

/** clear#ComposerSuggestions: the member sent a message, so the list goes (neither a use nor a dismiss). */
function clearSuggestions(p) {
  if (blank(p.userId)) return { cleared: false }
  const row = rowOf(p.chatRoomId, p.userId, false)
  if (!row || !row.suggestionsJson) return { cleared: false }
  return { cleared: !!clearMine(p.chatRoomId, p.userId) }
}

const operations = { setSuggestions, getSuggestions, useSuggestion, dismissSuggestions, clearSuggestions }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown chat suggestion operation ' + op)
  return operations[op](parameters || {}) || {}
}

;({ execute })
