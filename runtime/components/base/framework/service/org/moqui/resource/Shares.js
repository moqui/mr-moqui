// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The shares of a drive's files and folders with people (moqui.resource.ResourceShare; a public link is check#PublicShareToken's):
// whose a share is, what each answered, and whether it gives anything now; and what becomes of the shares of a path, a link too,
// while its item is in the trash (ResourceShare.trashId). For the file services alone, which check the access.
const {clean} = ec.resource.script('component://framework/service/org/moqui/resource/DrivePaths.js')
const {find, one, toMillis} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const SHARE = 'moqui.resource.ResourceShare'
const ANSWER = 'moqui.resource.ResourceShareDecline'
// the key of the execution context's shared map that has what holding() keeps
const HELD = 'moqui.drive.heldShares'
const LEVELS = {RdpView: 1, RdpEdit: 2, RdpManage: 3}

const covers = (share, path) => {
  const top = clean(share.path)
  return top === '' || path === top || path.startsWith(top + '/')
}
const isEnded = (share) => share.revokedDate != null
  || (share.expireDate != null && toMillis(share.expireDate) <= toMillis(ec.user.nowTimestamp))
/** Whether a share with people works now, but for its maker and a decline: not ended, and its item not in the trash. */
const isOpen = (share) => share.isLink !== 'Y' && !share.trashId && !isEnded(share)

/** Who a share may name for the user: the user, their groups (read when not given), and their party. */
function person(userId, known = null) {
  const groups = known || (userId === ec.user.userId ? Array.from(ec.user.getUserGroupIdSet() || []) : Array.from(find('moqui.security.UserGroupMember', {userId}).conditionDate('fromDate', 'thruDate', null).list())
      .map((member) => member.userGroupId).concat(['ALL_USERS']))
  let partyId
  return {
    userId, groups,
    // read when a share asks for it: most calls have none that does
    get partyId() {
      if (partyId === undefined) partyId = one('moqui.security.UserAccount', {userId})?.partyId || null
      return partyId
    }
  }
}
const isFor = (share, who) => share.userId === who.userId || (!!share.userGroupId && who.groups.includes(share.userGroupId))
  || (!!share.partyId && share.partyId === who.partyId)

/** The user's own answers to shares made with a group or a party of theirs, as {resourceShareId: {acceptedDate, declinedDate}}. */
const answersOf = (userId) => Object.fromEntries(Array.from(find(ANSWER, {userId}).list())
  .map((row) => [row.resourceShareId, {acceptedDate: toMillis(row.acceptedDate), declinedDate: toMillis(row.declinedDate)}]))
/** The user's answer to the share, {acceptedDate, declinedDate}: a share with the user alone has it itself, one with a group or
 * a party for each member (answers() gives the user's answersOf, asked for such a share alone). */
const answerTo = (share, who, answers) => (share.userId === who.userId ? share : answers()[share.resourceShareId]) || {}

/** The level the drive's owner and members have: 0 none, 1 view, 2 edit, 3 manage. */
function memberLevel(drive, who) {
  if (drive.ownerUserId === who.userId) return 3
  let level = 0
  for (const member of find('moqui.resource.ResourceDriveMember', {driveId: drive.driveId}).conditionDate('fromDate', 'thruDate', null).list())
    if (member.userId === who.userId || (member.userGroupId && who.groups.includes(member.userGroupId)))
      level = Math.max(level, LEVELS[member.permissionEnumId] || 1)
  return level
}

/**
 * Run with what sharesOf reads of a drive (its open shares, its people's answers and the makers' levels) kept from the first
 * get#DriveAccess to the last: for a list whose rows each ask the access of a path, and which changes no share meanwhile.
 */
function holding(run) {
  const shared = ec.context.sharedMap
  if (typeof shared[HELD] === 'string') return run()
  shared[HELD] = '{}'
  try { return run() } finally { delete shared[HELD] }
}

/** get#DriveAccess of each of the paths of a drive, in their order. */
const accessOf = (driveId, paths) => holding(() => paths.map((path) =>
  ec.service.sync().name('org.moqui.resource.FileServices.get#DriveAccess').parameters({driveId, path}).call()))

/**
 * The shares of a drive (its row) as they work now. mine(who): those that name the user, not declined by them.
 * counts(share): whether its maker still has the edit right on its path that making it asked for, as the drive's owner or a
 * member, or by a share that counts itself; one with no maker (an application's own) counts. state(share): what it gives now
 * ('works'), or why nothing: 'ended', 'inTrash', 'makerMayNotEdit', or of a link 'makerNotManager'.
 */
function sharesOf(drive) {
  const kept = ec.context.sharedMap[HELD]
  const held = typeof kept === 'string' ? JSON.parse(kept) : null
  const read = held?.[drive.driveId] || {open: null, people: {}}
  const keep = () => {
    if (held) ec.context.sharedMap[HELD] = JSON.stringify(Object.assign(held, {[drive.driveId]: read}))
  }
  const all = () => {
    if (!read.open) {
      read.open = Array.from(find(SHARE, {driveId: drive.driveId}).list()).filter(isOpen).map((share) => ({
        resourceShareId: share.resourceShareId, path: share.path, permissionEnumId: share.permissionEnumId,
        userId: share.userId, userGroupId: share.userGroupId, partyId: share.partyId, createdByUserId: share.createdByUserId,
        declinedDate: toMillis(share.declinedDate)}))
      keep()
    }
    return read.open
  }
  const known = (userId) => read.people[userId] || (read.people[userId] = {groups: null, level: null, answers: null})
  const answers = (userId) => {
    const one = known(userId)
    if (!one.answers) {
      one.answers = answersOf(userId)
      keep()
    }
    return one.answers
  }
  const makerOf = (userId) => {
    const one = known(userId)
    const who = person(userId, one.groups)
    if (one.level == null) {
      Object.assign(one, {groups: who.groups, level: memberLevel(drive, who)})
      keep()
    }
    return {who, level: one.level}
  }
  const mine = (who) => all().filter((share) => isFor(share, who)
    && answerTo(share, who, () => answers(who.userId)).declinedDate == null)
  const counts = (share) => {
    // back from maker to maker, each share looked at once, so two who share with each other hold up neither
    const seen = new Set()
    const waiting = [share]
    while (waiting.length) {
      const next = waiting.pop()
      if (seen.has(next.resourceShareId)) continue
      seen.add(next.resourceShareId)
      if (!next.createdByUserId) return true
      const maker = makerOf(next.createdByUserId)
      if (maker.level >= 2) return true
      const path = clean(next.path)
      waiting.push(...mine(maker.who).filter((held) => held.permissionEnumId === 'RspEdit' && covers(held, path)))
    }
    return false
  }
  const state = (share) => {
    if (isEnded(share)) return 'ended'
    if (share.trashId) return 'inTrash'
    if (share.isLink === 'Y')
      return !share.createdByUserId || makerOf(share.createdByUserId).level >= 3 ? 'works' : 'makerNotManager'
    return counts(share) ? 'works' : 'makerMayNotEdit'
  }
  return {mine, counts, state}
}

/** accept#Share and decline#Share: the user's own answer. For a share with a group or a party it is theirs alone, and the
 * share's own row says nothing of it. */
function answer(shareId, declined) {
  const share = one(SHARE, {resourceShareId: shareId})
  const who = ec.user.userId ? person(ec.user.userId) : null
  if (!share || !who || !isOpen(share) || !isFor(share, who)) {
    ec.message.addError(ec.l10n.localize('Share not found'))
    return
  }
  const now = ec.user.nowTimestamp
  const said = {acceptedDate: declined ? null : now, declinedDate: declined ? now : null}
  if (share.userId === who.userId) {
    share.setAll(said)
    share.update()
    return
  }
  const row = ec.entity.makeValue(ANSWER)
  row.setAll(Object.assign({resourceShareId: shareId, userId: who.userId}, said))
  row.createOrUpdate()
}

/** The shares and links of a path and what is under it go to the trash with the item: they give nothing until it is back,
 * and are none of what is made at the path meanwhile. */
function trashed(driveId, path, trashId) {
  const top = clean(path)
  for (const share of find(SHARE, {driveId, trashId: null}).list()) {
    const at = clean(share.path)
    if (at !== top && !at.startsWith(top + '/')) continue
    share.trashId = trashId
    share.update()
  }
}
/** They work again: the item is back at its path. */
function restored(driveId, trashId) {
  for (const share of find(SHARE, {driveId, trashId}).list()) {
    share.trashId = null
    share.update()
  }
}
/** Those of the path itself work on: another file, or another folder, was put in the item's place as it went to the trash. */
function replaced(driveId, path, trashId, isFile) {
  for (const share of find(SHARE, {driveId, trashId}).list()) {
    if (clean(share.path) !== path || (share.isDirectory === 'Y') === isFile) continue
    share.trashId = null
    share.update()
  }
}
/** They ended: the item was deleted for good. */
function gone(driveId, trashId) {
  for (const share of find(SHARE, {driveId, trashId, revokedDate: null}).list()) {
    share.revokedDate = ec.user.nowTimestamp
    share.update()
  }
}

;({covers, person, isFor, answersOf, answerTo, memberLevel, holding, accessOf, sharesOf, answer, trashed, restored, replaced, gone})
