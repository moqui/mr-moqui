// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Room menu links (docs/tools/Comms.md "Room menu links"): the services of org.moqui.chat.ChatMenuLinkServices. An app
// may add up to MAX links ({label, path}) to one member's room menu (ChatRoomMenuLink). A path is on the same server.
// A change goes to the member's clients as a room push {kind: room, action: menuLinks}, and the client reads the list again.

const MEMBER = 'moqui.chat.ChatRoomMember'
const LINK = 'moqui.chat.ChatRoomMenuLink'
const CHAT = 'org.moqui.chat.ChatServices'

/** At most this many links; a label is at most MAX_LABEL characters, a path at most MAX_PATH. */
const MAX = 3
const MAX_LABEL = 40
const MAX_PATH = 500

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

/** A same-server path: one leading /, no scheme or host, no backslash, no control character or space. */
function goodPath(path) {
  return path.length <= MAX_PATH && /^\/(?![\/\\])/.test(path) && !/[\\\s\u0000-\u001f\u007f]/.test(path)
}

function pushTo(chatRoomId, userId) {
  ec.service.sync().name(CHAT + '.record#UserChange').parameters({ userIdList: [userId], changeKind: 'room', chatRoomId,
    change: { reason: 'menuLinks' }, pushMessage: { kind: 'room', action: 'menuLinks', chatRoomId } }).disableAuthz().call()
}

/** set#RoomMenuLinks: the app's links for a member, checked; an empty list clears them. */
function setLinks(p) {
  if (!isMember(p.chatRoomId, p.userId)) return refuse('notMember', 'The user is not a member of this room')
  const list = []
  for (const one of Array.from(p.linkList || [])) {
    const label = String((one && one.label) || '').trim()
    const path = String((one && one.path) || '').trim()
    if (!label || label.length > MAX_LABEL) return refuse('badLabel', `A link label is 1 to ${MAX_LABEL} characters`)
    if (!goodPath(path)) return refuse('badPath', 'A link path is on this server: it starts with one /')
    if (list.some((have) => have.path === path)) continue
    list.push({ label, path })
  }
  if (list.length > MAX) return refuse('tooMany', `At most ${MAX} links`)
  const json = list.length ? JSON.stringify(list) : null
  const row = find(LINK).condition({ chatRoomId: p.chatRoomId, userId: p.userId }).forUpdate(true).one()
  if (row) {
    if ((row.linksJson || null) === json) return { linkList: list }
    row.setFields({ linksJson: json, setByUserId: ec.user.userId || null, setDate: ec.user.nowTimestamp }, true, null, null)
    row.update()
  } else if (json) {
    ec.entity.makeValue(LINK).setFields({ chatRoomId: p.chatRoomId, userId: p.userId, linksJson: json, setByUserId: ec.user.userId || null,
      setDate: ec.user.nowTimestamp }, true, null, null).create()
  } else {
    return { linkList: list }
  }
  pushTo(p.chatRoomId, p.userId)
  return { linkList: list }
}

/** get#RoomMenuLinks: the current user's links in a room (checked again on the way out). */
function getLinks(p) {
  const userId = ec.user.userId
  if (!isMember(p.chatRoomId, userId)) return { linkList: [] }
  const row = find(LINK).condition({ chatRoomId: p.chatRoomId, userId }).one()
  const list = (row ? parse(row.linksJson) : []).map((one) => ({ label: String((one && one.label) || ''), path: String((one && one.path) || '') }))
    .filter((one) => one.label && goodPath(one.path)).slice(0, MAX)
  return { linkList: list }
}

const operations = { setLinks, getLinks }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown room menu link operation ' + op)
  return operations[op](parameters || {}) || {}
}

;({ execute })
