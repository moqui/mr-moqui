// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The shares of a drive's files and folders with people (moqui.resource.ResourceShare; a public link is check#PublicShareToken's):
// whose a share is, who declined it, and whether it gives anything now; and what becomes of the shares of a path, a link too,
// while its item is in the trash (ResourceShare.trashId). For the file services alone, which check the access.
const {clean} = ec.resource.script('component://framework/service/org/moqui/resource/DrivePaths.js')
const {find, one, toMillis} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const SHARE = 'moqui.resource.ResourceShare'
const DECLINE = 'moqui.resource.ResourceShareDecline'
const LEVELS = {RdpView: 1, RdpEdit: 2, RdpManage: 3}

const covers = (share, path) => {
  const top = clean(share.path)
  return top === '' || path === top || path.startsWith(top + '/')
}
/** Whether a share with people works now, but for its maker and a decline: not ended, and its item not in the trash. */
const isOpen = (share) => share.isLink !== 'Y' && share.revokedDate == null && !share.trashId
  && (share.expireDate == null || toMillis(share.expireDate) > toMillis(ec.user.nowTimestamp))

/** Who a share may name for the user: the user, their groups, and their party. */
function person(userId) {
  const groups = userId === ec.user.userId ? Array.from(ec.user.getUserGroupIdSet() || [])
    : Array.from(find('moqui.security.UserGroupMember', {userId}).conditionDate('fromDate', 'thruDate', null).list())
      .map((member) => member.userGroupId).concat(['ALL_USERS'])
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

/** The user's own answers no to shares made with a group or a party of theirs, as {resourceShareId: date}. */
const declinesOf = (userId) => Object.fromEntries(Array.from(find(DECLINE, {userId}).list())
  .map((row) => [row.resourceShareId, row.declinedDate]))
/** When the user declined the share: a share with the user alone says it itself, one with a group for each member. */
const declinedDate = (share, who, declines) => (share.userId === who.userId ? share.declinedDate : declines[share.resourceShareId]) ?? null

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
 * The shares of a drive (its row) as they work now. mine(who): those that name the user, not declined by them.
 * counts(share): whether its maker still has the edit right on its path that making it asked for, as the drive's owner or a
 * member, or by a share that counts itself; one with no maker (an application's own) counts.
 */
function sharesOf(drive) {
  let open = null
  const all = () => open || (open = Array.from(find(SHARE, {driveId: drive.driveId}).list()).filter(isOpen))
  const people = {}
  const makerOf = (userId) => {
    if (!people[userId]) {
      const who = person(userId)
      people[userId] = {who, level: memberLevel(drive, who), declines: null}
    }
    return people[userId]
  }
  const mine = (who, declines = declinesOf(who.userId)) =>
    all().filter((share) => isFor(share, who) && declinedDate(share, who, declines) == null)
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
      if (!maker.declines) maker.declines = declinesOf(maker.who.userId)
      const path = clean(next.path)
      waiting.push(...mine(maker.who, maker.declines).filter((held) => held.permissionEnumId === 'RspEdit' && covers(held, path)))
    }
    return false
  }
  return {mine, counts}
}

/** accept#Share and decline#Share: the user's own answer. For a share with a group or a party it is theirs alone. */
function answer(shareId, declined) {
  const share = one(SHARE, {resourceShareId: shareId})
  const who = ec.user.userId ? person(ec.user.userId) : null
  if (!share || !who || !isOpen(share) || !isFor(share, who)) {
    ec.message.addError(ec.l10n.localize('Share not found'))
    return
  }
  const alone = share.userId === who.userId
  if (!alone) {
    const row = ec.entity.makeValue(DECLINE)
    row.setFields({resourceShareId: shareId, userId: who.userId, declinedDate: declined ? ec.user.nowTimestamp : null}, true, null, null)
    row.createOrUpdate()
  }
  if (!declined) share.acceptedDate = ec.user.nowTimestamp
  if (alone) share.declinedDate = declined ? ec.user.nowTimestamp : null
  if (alone || !declined) share.update()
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

;({covers, person, isFor, isOpen, declinesOf, declinedDate, memberLevel, sharesOf, answer, trashed, restored, replaced, gone})
