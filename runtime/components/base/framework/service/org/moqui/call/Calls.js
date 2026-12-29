// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Calls (plans/archive/Comms-Framework.md §5.4, §6.3): the state machine of org.moqui.call.CallServices. A call is a
// CallSession; its people are CallParticipants; each way one is in it is a CallLeg; a leg's signaling socket is its
// CallConnection, whose generation fences an older socket of the same leg. Every write checks the current user's part
// in the call (or their room, for a group call) and the call's state, with the session row locked, so two answers,
// a repeated request or a stale tab settle on one outcome. Nothing here touches media: the host's rtc module does,
// told by send#MediaControl after the commit. History is never deleted.

const SESSION = 'moqui.call.CallSession'
const PARTICIPANT = 'moqui.call.CallParticipant'
const LEG = 'moqui.call.CallLeg'
const CONNECTION = 'moqui.call.CallConnection'
const USER_LOG = 'moqui.call.CallUserLog'
const MEDIA_NODE = 'moqui.call.CallMediaNode'
const LINK = 'moqui.call.CallLink'
const GUEST = 'moqui.call.CallGuest'

const KIND_CODES = { CskDirect: 'direct', CskGroup: 'group', CskMeeting: 'meeting', CskPhone: 'phone' }
const STATUS_CODES = { CssRinging: 'ringing', CssActive: 'active', CssEnded: 'ended' }
const LEG_CODES = {
  ClsOffered: 'offered', ClsAnswered: 'answered', ClsDeclined: 'declined', ClsCanceled: 'canceled',
  ClsTimedOut: 'timedOut', ClsFailed: 'failed', ClsLeft: 'left',
}
const ADMISSION_CODES = {
  CasInvited: 'invited', CasWaiting: 'waiting', CasAdmitted: 'admitted', CasDenied: 'denied', CasRevoked: 'revoked',
}
const END_CODES = {
  CerHangup: 'hangup', CerDeclined: 'declined', CerNoAnswer: 'noAnswer', CerCanceled: 'canceled',
  CerConnectionLost: 'connectionLost', CerMediaNodeLost: 'mediaNodeLost', CerEmpty: 'empty', CerFailed: 'failed',
  CerRemoved: 'removed', CerMerged: 'merged', CerTransferred: 'transferred', CerRefused: 'refused', CerMoved: 'moved',
}
const OPEN_LEG = ['ClsOffered', 'ClsAnswered']
// V5: transfers, queues (CallTransfers.js, CallQueues.js)
const TRANSFER = 'moqui.call.CallTransfer'
const QUEUE_ENTRY = 'moqui.call.CallQueueEntry'
const OPEN_TRANSFER = ['CtsRinging', 'CtsConsulting']
const TRANSFER_CODES = { CtsRinging: 'ringing', CtsConsulting: 'consulting', CtsCompleted: 'completed', CtsCanceled: 'canceled', CtsFailed: 'failed' }
const IDENTITY_CODES = { CikLocal: 'local', CikGuest: 'guest', CikPhone: 'phone' }
const LEG_TYPE_CODES = { CltWeb: 'web', CltGuest: 'guest', CltSipDevice: 'sipDevice', CltPstn: 'pstn', CltScreen: 'screen', CltAgent: 'agent', CltBrowser: 'browser' }

/** Seconds a call rings before it is missed. */
const ringSeconds = () => Math.max(10, Number(ec.factory.getConfValue('calls@ring-seconds') || 45))
/**
 * A leg whose socket closed and did not come back in this long has left: a minute, so a phone that loses its network
 * comes back to the call by itself without a new ring (plans/archive/Comms-Messaging.md §8.3 item 11).
 */
const RECONNECT_GRACE_MS = 60000
// a browser leg the user put on hold (call waiting, hold#OwnLeg) is kept this long with no socket: the page's socket may
// reconnect or the page reload while it is held (the page rebinds it as it resumes)
const HELD_KEEP_MS = 30 * 60000
/** A connection with no heartbeat in this long is gone (the host refreshes every 20 seconds). */
const HEARTBEAT_STALE_MS = 75000
/** An answered leg that never connected its media in this long has left. */
const NEVER_CONNECTED_MS = 120000
/** A media node with no heartbeat in this long is lost. */
const MEDIA_NODE_STALE_MS = 60000
/** The most people a call rings. */
const MAX_INVITEES = 50
/** The most browser legs a user has in a call, a tab each (join#Call). */
const MAX_TABS = 4
/** The most rooms get#RoomCalls answers at once. */
const MAX_ROOM_CALLS = 100
/** The most guests who join by one link in a minute (calls@guest-joins-per-minute, 20 by default). */
const guestJoinsPerMinute = () => Math.max(1, Number(ec.factory.getConfValue('calls@guest-joins-per-minute')) || 20)
/** How long a guest's credential lasts. */
const GUEST_HOURS = 4
/** How long a call link lasts by default, and at most, in hours. */
const LINK_HOURS = 24 * 7
const LINK_MAX_HOURS = 24 * 90

const {find, one, rows, toMillis: ms, nowMillis: nowMs} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const comms = ec.resource.script('component://framework/service/org/moqui/ui/CommsLinks.js')
const guardedCalls = ec.resource.script('component://framework/service/org/moqui/call/CallGuarded.js')
const accountPolicy = ec.resource.script('component://framework/service/org/moqui/agent/AccountPolicy.js')
/** A desk or soft phone's leg (V4), which the SIP engine rings and answers; a user's own legs in the browser are the others. */
const isDeviceLeg = (leg) => leg.legTypeEnumId === 'CltSipDevice'
/** A user's own leg in a browser: not a phone's (V4) nor a number dialed for them (V3), nor a native screen share's. */
const isTabLeg = (leg) => !isDeviceLeg(leg) && !['CltPstn', 'CltScreen', 'CltAgent', 'CltBrowser'].includes(leg.legTypeEnumId)
/** The id a page says its browser tab has (moqui.tab): 8 to 32 small hexadecimal digits; null for anything else, as for a page that says none. */
const tabOf = (value) => (/^[0-9a-f]{8,32}$/.test(String(value ?? '')) ? String(value) : null)
/** What others are told of a leg's tab, where a user is in a call with more than one: its first four digits. */
const tabLabel = (leg) => (leg.tabId ? String(leg.tabId).slice(0, 4) : null)
/** A voice agent's leg (join#AgentLeg): its media is the media node's own, not a socket's. */
const isAgentLeg = (leg) => leg.legTypeEnumId === 'CltAgent'
/** The Assist presenter's call tab (join#BrowserLeg, plans/archive/Assist-Presenter.md §2.4): publish-only, never a person in the call. */
const isBrowserLeg = (leg) => leg.legTypeEnumId === 'CltBrowser'
/** A native screen share's leg (add#ScreenLeg): it publishes the screen of its page leg's participant and ends with that leg. */
const isScreenLeg = (leg) => leg.legTypeEnumId === 'CltScreen'
/**
 * A forwarded leg (V3): a number dialed for a user (their mobile, a forward; the leg is under their participant) or for a
 * ring group's fallback (a phone participant with the role CprForward). The other phone legs are the far end's.
 */
function isForwardLeg(leg) {
  if (leg.legTypeEnumId !== 'CltPstn') return false
  const participant = one(PARTICIPANT, { callParticipantId: leg.callParticipantId })
  return !!participant && (participant.identityKindEnumId === 'CikLocal' || participant.roleEnumId === 'CprForward')
}
/** The media node a call from a phone must use: its SIP engine's (startFromDevice), for start to take. */
let preferredNode = null

/**
 * Media encryption (W8; the enumeration CallEncryptionMode, by enumCode): dtls-srtp, hop by hop through the SFU; e2ee-sframe,
 * end to end, SFrame in the browsers with per-sender keys sent over Olm (docs/interfaces/WebRTC.md "Encrypted calls").
 * A call's mode is set at its start and never lowered. Any mode but dtls-srtp counts as end to end: an unknown one is
 * refused what an encrypted call is refused, never treated as plain.
 */
const PLAIN_MEDIA = 'dtls-srtp'
const E2EE_MEDIA = 'e2ee-sframe'
const isE2ee = (session) => !!session && !!session.encryptionMode && session.encryptionMode !== PLAIN_MEDIA
const truthy = (value) => value === true || ['true', 'y', 'yes', '1'].includes(String(value == null ? '' : value).trim().toLowerCase())
/** A sender's SFrame KID is its leg's keyIndex times this, plus its epoch (WebrootCallKeys.js). */
const KID_SPAN = 65536

/**
 * The direct path (plans/archive/Comms-Messaging.md §8.3 item 15, docs/interfaces/WebRTC.md "The direct path"): the user
 * preference that keeps a user's calls on the media server, so the other side never sees their network address
 * (Settings, Calls: Always relay my calls), and the property that turns the direct path off for the server.
 */
const ALWAYS_RELAY_PREF = 'CALL_ALWAYS_RELAY'
const directPathOn = () => !['false', 'n', 'no', '0'].includes(String(ec.factory.getConfValue('calls@direct-path') || '').trim().toLowerCase())

/** A refusal: an error for the user and a reason code for the caller. */
function refuse(reasonCode, text) {
  ec.message.addError(ec.l10n.localize(text))
  return { reasonCode }
}

function currentUser() {
  return ec.user.userId || null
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

function isExternal(userId) {
  const out = ec.service.sync().name('org.moqui.chat.ChatServices.get#ExternalUsers')
    .parameter('userIdList', [userId]).disableAuthz().call()
  return out?.anyExternal !== false
}

const callPath = (callSessionId) => '/Calls/Call?callSessionId=' + encodeURIComponent(callSessionId)

/** A call's page in the Comms app of a user: each user's asked once here, as a list of calls and the views of one ask for many. */
const appRoots = new Map()
function callLink(callSessionId, userId) {
  const key = userId || ''
  if (!appRoots.has(key)) appRoots.set(key, comms.appRoot(userId))
  return appRoots.get(key) + callPath(callSessionId)
}

/**
 * The live media nodes, this node's edge node first (plans/archive/Edge-Node.md §5.4: a paired node's calls have their media on
 * the edge node), then newest heartbeat first; one that is draining takes no new call.
 */
function liveMediaNodes() {
  const since = new Date(nowMs() - MEDIA_NODE_STALE_MS)
  const nodes = Array.from(find(MEDIA_NODE).condition('heartbeatDate', '>=', since).orderBy('-heartbeatDate').list())
  return nodes.sort((a, b) => (b.edgeLinked === 'Y' ? 1 : 0) - (a.edgeLinked === 'Y' ? 1 : 0))
}

/**
 * Cascading media nodes (W7, plans/archive/Comms-Framework.md §6.3 "Cluster"): with media-server@cascade-enabled a leg's media is on the
 * node its signaling socket is on, when that node holds media, and the node relays to the call's node (its origin).
 * Off by default: every leg's media is on the call's node.
 */
const cascadeOn = () => ['true', 'y', 'yes', '1'].includes(String(ec.factory.getConfValue('media-server@cascade-enabled') || '').trim().toLowerCase())

/** The node holding a leg's media: its own (a leg node, W7), else the call's. */
function legNode(session, callLegId) {
  const leg = callLegId ? one(LEG, { callLegId }) : null
  return (leg && leg.mediaNodeId) || session.mediaNodeId
}

/** The other nodes holding legs of the call (its leg nodes, W7). */
function edgeNodes(session) {
  return Array.from(new Set(rows(LEG, { callSessionId: session.callSessionId }).map((leg) => leg.mediaNodeId)
    .filter((node) => node && node !== session.mediaNodeId)))
}

function lockSession(callSessionId) {
  return find(SESSION).condition('callSessionId', callSessionId).forUpdate(true).one()
}

function participantsOf(callSessionId) {
  return rows(PARTICIPANT, { callSessionId })
}

function legsOf(callSessionId) {
  return Array.from(find(LEG).condition('callSessionId', callSessionId).orderBy('offeredDate').list())
}

function participantOf(callSessionId, userId) {
  return userId ? one(PARTICIPANT, { callSessionId, userId }) : null
}

/** Whether the user is a current member of the room (a group call's room members may join it). */
function roomMember(chatRoomId, userId) {
  if (!chatRoomId) return false
  const access = ec.service.sync().name('org.moqui.chat.ChatServices.get#RoomAccess')
    .parameters({ chatRoomId, userId }).disableAuthz().call()
  return !!access?.isMember && !access?.isArchived
}

/**
 * Whether the calls of a room are for its members alone (ChatRoom.callMembersOnly): no link of it leads into them, nobody else is added
 * to them, by their number neither, and they are not merged with another call.
 */
function membersOnly(chatRoomId) {
  return !!chatRoomId && one('moqui.chat.ChatRoom', { chatRoomId })?.callMembersOnly === 'Y'
}

/** Internal (CallTransfers.js): why the call takes in nobody more by hand, a user (userId) who is no member of its room or a number; null for no reason. */
function closedTo(p) {
  const session = one(SESSION, { callSessionId: p.callSessionId })
  return { isClosed: !!session && membersOnly(session.chatRoomId) && !(p.userId && roomMember(session.chatRoomId, p.userId)) }
}

/** Whether the user may see the call: a participant not taken out of it, or a member of the room of a group call. */
function canSee(session, userId) {
  if (!session || !userId) return false
  // however they came into it, who is not in the room is not in a call that is its members' alone
  if (session.statusId !== 'CssEnded' && membersOnly(session.chatRoomId) && !roomMember(session.chatRoomId, userId)) return false
  const participant = participantOf(session.callSessionId, userId)
  if (participant && participant.admissionStatusId !== 'CasRevoked') return true
  // out of the call since they left its room (leaveRoom): the room decides again, as for someone who was never in it
  if (participant && !participant.leftRoomDate) return false
  if (linkOwner(session) === userId) return true
  // a phone call in its number pair's room (C4-SMS) is shown there, but the room's members are not in it
  return session.kindEnumId !== 'CskDirect' && session.kindEnumId !== 'CskPhone' && roomMember(session.chatRoomId, userId)
}

/**
 * The calls going on in each of the rooms, by its id: there is one, but beside a direct call or a phone's (C4-SMS) a link of
 * the room has a meeting of its own (linkCall). The call the room's people have comes first, then a link's meeting, then a
 * phone's, which its members are not in; of each kind the newest.
 */
function roomSessions(chatRoomIds) {
  const rank = (s) => s.kindEnumId === 'CskPhone' ? 2 : s.callLinkId ? 1 : 0
  const byRoom = {}
  if (chatRoomIds.length) {
    for (const s of find(SESSION).condition('chatRoomId', 'in', chatRoomIds).condition('statusId', '!=', 'CssEnded').orderBy('-startedDate').list()) {
      (byRoom[s.chatRoomId] = byRoom[s.chatRoomId] || []).push(s)
    }
  }
  for (const list of Object.values(byRoom)) list.sort((a, b) => rank(a) - rank(b))
  return byRoom
}

/** The call going on in a room, or null. */
function roomSession(chatRoomId) {
  return roomSessions([chatRoomId])[chatRoomId]?.[0] || null
}

/** Whether the user may join the room's call: the one going on (session), else one that starts now. */
function mayJoinRoomCall(session, chatRoomId, userId) {
  return session ? canSee(session, userId) : roomMember(chatRoomId, userId)
}

/** The owner of the call link a meeting was opened by. */
function linkOwner(session) {
  if (!session.callLinkId) return null
  return one(LINK, { callLinkId: session.callLinkId })?.ownerUserId || null
}

/** Whether the user keeps their calls on the media server (Settings, Calls: Always relay my calls). */
function alwaysRelays(userId) {
  const pref = userId ? one('moqui.security.UserPreference', { userId, preferenceKey: ALWAYS_RELAY_PREF }) : null
  return truthy(pref?.preferenceValue)
}

/**
 * Whether the call's two people send their media to each other directly, peer to peer, before the media server
 * (decided 2026-11-16, plans/archive/Comms-Messaging.md §8.3 item 15): a direct call (a direct room's call of two), every
 * answered leg a browser's, of two users of this server, neither of whom keeps their calls on the media server, with no
 * recording or captions going on (the media server makes them). A guest, a phone, a third person, either one's Always
 * relay, or moqui_conf__calls__direct_path=false keeps the call on the media server; the pages of a direct call move there when it
 * stops being one. An encrypted call stays encrypted on either path: the SFrame keys are the same.
 */
function directPath(session, legs, participants) {
  if (!directPathOn() || session.kindEnumId !== 'CskDirect' || session.statusId === 'CssEnded' || session.relayedDate) return false
  const open = legs.filter((leg) => OPEN_LEG.includes(leg.statusId))
  if (open.some((leg) => leg.statusId === 'ClsAnswered' && leg.legTypeEnumId !== 'CltWeb')) return false
  const people = participants.filter((p) => open.some((leg) => leg.callParticipantId === p.callParticipantId))
  if (people.length > 2 || people.some((p) => p.identityKindEnumId !== 'CikLocal' || !p.userId)) return false
  // each person one page in the call, or two while they move it to another device (move#Call: the new leg and the leg it
  // moves from, until finishMove closes that one), so a move stays on the direct path (plans/archive/Comms-Messaging2.md §1)
  const pages = open.filter((leg) => leg.statusId === 'ClsAnswered' && isTabLeg(leg))
  for (const p of people) {
    const own = pages.filter((leg) => leg.callParticipantId === p.callParticipantId)
    if (own.length > 2) return false
    if (own.length === 2 && !own.some((leg) => leg.movedFromLegId && own.some((other) => other.callLegId === leg.movedFromLegId))) return false
  }
  if (people.some((p) => alwaysRelays(p.userId))) return false
  if (find('moqui.call.CallRecording').condition('callSessionId', session.callSessionId)
    .condition('statusId', 'in', ['CrsRecording', 'CrsPaused']).count() > 0) return false
  const captions = one('moqui.call.CallCaptions', { callSessionId: session.callSessionId })
  return !(captions && captions.captionsOn === 'Y')
}

/** Whether a room is of a record, of which an external user has nothing, though they have a member row (ChatServices.xml get#RoomAccess). */
const isRecordRoom = (room) => room.roomTypeEnumId === 'CrtRecord' || room.visibilityEnumId === 'CrvRecord' || !!room.recordEntityName

/**
 * What a call is called: its room's name, for who is in that room now; null for a direct call and a phone's, whose name is that of the
 * people in it, for someone added to the call by hand, who is not told the name of a room they are not in, and for an external user in a
 * record's room, which is not theirs to read.
 */
function roomNameOf(session, userId) {
  if (!session.chatRoomId || !userId || ['CskDirect', 'CskPhone'].includes(session.kindEnumId)) return null
  const room = one('moqui.chat.ChatRoom', { chatRoomId: session.chatRoomId })
  if (!room?.roomName || room.roomTypeEnumId === 'CrtDirect') return null
  if (!find('moqui.chat.ChatRoomMember').condition({ chatRoomId: session.chatRoomId, userId }).condition('leftDate', null).count()) return null
  return isRecordRoom(room) && isExternal(userId) ? null : room.roomName
}

/** The call as a client sees it. */
const stageRules = ec.resource.script('component://framework/service/org/moqui/call/CallStage.js')
const shareModes = ['CsmAnyone', 'CsmHosts', 'CsmAsk']

function stageInfo(session) {
  // what each presentation request asked for (a board's id) stays with the call engine: legs, guests among them, see
  // only who asked (requests)
  const { requested, ...stage } = stageRules.read(session)
  return { stage, stageRevision: Number(session.revision || 1),
    shareModeEnumId: session.shareModeEnumId || 'CsmAnyone' }
}

function publishStage(session) {
  mediaControl(session, Object.assign({ action: 'stage', revision: Number(session.revision) }, stageInfo(session)))
}

function setShareMode(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  const member = session && participantOf(session.callSessionId, me)
  if (!member || session.statusId === 'CssEnded') return refuse('notFound', 'Call not found')
  if (member.roleEnumId !== 'CprHost' || member.admissionStatusId !== 'CasAdmitted') return refuse('notAllowed', 'Only a host changes who may present')
  if (!shareModes.includes(p.shareModeEnumId)) return refuse('invalidMode', 'Unknown share mode')
  if (p.shareModeEnumId !== (session.shareModeEnumId || 'CsmAnyone')) {
    stageRules.setMode(session, p.shareModeEnumId)
    session.set('shareModeEnumId', p.shareModeEnumId)
    const published = bump(session)
    session.update()
    if (!published) publishStage(session)
    pushState(session, 'shareMode')
  }
  return { call: view(session, me) }
}

/**
 * Whether userId may save the ended call's live transcript (plans/archive/Machine-Learning.md §2.9, D20): one was kept in it, its
 * rows are kept still, and the user is a host (an admitted host, or the owner of its call link; D8).
 */
function transcriptSavable(session, userId) {
  if (!userId || session.statusId !== 'CssEnded') return false
  if (!one('moqui.call.CallCaptions', { callSessionId: session.callSessionId })?.transcriptStartedDate) return false
  const host = one(PARTICIPANT, { callSessionId: session.callSessionId, userId })
  if (!(host?.roleEnumId === 'CprHost' && host.admissionStatusId === 'CasAdmitted') && linkOwner(session) !== userId) return false
  return find('moqui.call.CallTranscript').condition('callSessionId', session.callSessionId)
    .condition('transcriptStartedDate', '!=', null).count() > 0
}

function view(session, forUserId) {
  const participants = participantsOf(session.callSessionId)
  const legs = legsOf(session.callSessionId)
  const e2ee = isE2ee(session)
  // W8: each leg's crypto device, key index and connection generation (a new one is a reconnect: senders rotate)
  const generations = {}
  if (e2ee) {
    const open = legs.filter((leg) => leg.statusId === 'ClsAnswered' && leg.cryptoDeviceId).map((leg) => leg.callLegId)
    if (open.length) {
      for (const conn of find(CONNECTION).condition('callLegId', 'in', open).selectField('callLegId').selectField('generation').list()) {
        generations[conn.callLegId] = Math.max(generations[conn.callLegId] || 0, Number(conn.generation || 0))
      }
    }
  }
  const keyInfo = (leg) => e2ee ? { deviceId: leg.cryptoDeviceId || null, keyIndex: leg.keyIndex != null ? Number(leg.keyIndex) : null,
    keyGeneration: generations[leg.callLegId] || 0 } : {}
  // the answered legs a socket holds now (live): a page that is in the call elsewhere is moved (move#Call), one whose socket
  // is gone (a reload) joins its leg again
  const answeredIds = legs.filter((leg) => leg.statusId === 'ClsAnswered').map((leg) => leg.callLegId)
  const live = new Set(answeredIds.length ? Array.from(find(CONNECTION).condition('callLegId', 'in', answeredIds)
    .condition('statusId', 'CcsActive').selectField('callLegId').list()).map((conn) => conn.callLegId) : [])
  const names = userNames(participants.map((p) => p.userId).concat([session.startedByUserId]))
  let myLeg = null
  const list = participants.map((p) => {
    const own = legs.filter((leg) => leg.callParticipantId === p.callParticipantId)
    const inIt = own.filter((leg) => leg.statusId === 'ClsAnswered' && !isScreenLeg(leg) && !isBrowserLeg(leg))
    // in the call with more than one tab: each of those legs says which (tab), and only then
    const pages = inIt.filter(isTabLeg)
    const tabInfo = (leg) => pages.length > 1 && pages.includes(leg) ? { tab: tabLabel(leg) } : {}
    if (forUserId && p.userId === forUserId) {
      // the user's leg in a browser: a phone's leg is the SIP engine's, never one a tab answers or joins; the newest
      // answered one. The view is one for all of the user's tabs: a page that has a tab goes by its own leg (join#Call)
      const tabs = own.filter(isTabLeg)
      myLeg = newestFirst(tabs.filter((leg) => leg.statusId === 'ClsAnswered'))[0] || tabs.find((leg) => leg.statusId === 'ClsOffered') ||
        tabs[tabs.length - 1] || null
    }
    return {
      callParticipantId: p.callParticipantId,
      userId: p.userId || null,
      displayName: p.displayName || names[p.userId] || p.userId,
      role: p.roleEnumId === 'CprHost' ? 'host' : p.roleEnumId === 'CprGuest' ? 'guest' : 'member',
      identity: IDENTITY_CODES[p.identityKindEnumId] || 'local',
      admission: ADMISSION_CODES[p.admissionStatusId] || null,
      inCall: inIt.length > 0,
      agent: own.some(isAgentLeg),
      // Assist in calls (D39): a member the host switched on directs Assist; a host always does
      assistDirector: p.assistDirector === 'Y',
      browser: own.some((leg) => isBrowserLeg(leg) && leg.statusId === 'ClsAnswered'),
      ringing: own.some((leg) => leg.statusId === 'ClsOffered'),
      legs: own.map((leg) => Object.assign({ callLegId: leg.callLegId, status: LEG_CODES[leg.statusId] || null,
        type: LEG_TYPE_CODES[leg.legTypeEnumId] || 'web', held: !!leg.heldDate && leg.statusId === 'ClsAnswered',
        live: live.has(leg.callLegId), movedFromLegId: leg.movedFromLegId || null,
        screenOfLegId: leg.screenOfLegId || null }, tabInfo(leg), keyInfo(leg))),
      // on hold with every leg: who holds the call in one tab may be in it in another
      onHold: inIt.length > 0 && inIt.every((leg) => leg.heldDate),
    }
  })
  // V5: the call's transfer going on, for its controls
  const transfer = Array.from(find(TRANSFER).condition('callSessionId', session.callSessionId)
    .condition('statusId', 'in', OPEN_TRANSFER).limit(1).list())[0]
  return {
    callSessionId: session.callSessionId,
    ...stageInfo(session),
    kind: KIND_CODES[session.kindEnumId] || null,
    status: STATUS_CODES[session.statusId] || null,
    revision: Number(session.revision || 1),
    chatRoomId: session.chatRoomId || null,
    roomName: roomNameOf(session, forUserId),
    video: session.video === 'Y',
    startedByUserId: session.startedByUserId || null,
    startedByName: names[session.startedByUserId] || null,
    startedDate: ms(session.startedDate),
    ringExpireDate: ms(session.ringExpireDate),
    answeredDate: ms(session.answeredDate),
    endedDate: ms(session.endedDate),
    endReason: END_CODES[session.endReasonEnumId] || null,
    encryptionMode: session.encryptionMode || null,
    e2ee,
    // the media path: direct, peer to peer, or through the media server (directPath)
    direct: directPath(session, legs, participants),
    participants: list,
    myLegId: myLeg ? myLeg.callLegId : null,
    myLegStatus: myLeg ? LEG_CODES[myLeg.statusId] || null : null,
    // an ended call's live transcript this user may save from the call's page (§2.9)
    transcriptSavable: transcriptSavable(session, forUserId),
    transfer: transfer ? { callTransferId: transfer.callTransferId, kind: transfer.kindEnumId === 'CtkAttended' ? 'attended' : 'blind',
      status: TRANSFER_CODES[transfer.statusId] || null, fromUserId: transfer.fromUserId || null,
      mine: !!forUserId && transfer.fromUserId === forUserId, targetName: transfer.reasonText || transfer.targetId || null } : null,
    url: callLink(session.callSessionId, forUserId),
  }
}

/** Pushes a call message to each user's tabs on chatUser:<userId>, after the commit; its kind is always 'call'. */
function push(userIds, message) {
  for (const userId of new Set(userIds.filter((id) => id))) {
    ec.service.sync().name('org.moqui.chat.ChatServices.push#Signal').parameters({
      topic: 'chatUser:' + userId, userIdList: [userId], message: Object.assign({}, message, { kind: 'call' }),
    }).disableAuthz().call()
  }
}

function participantUserIds(callSessionId) {
  return participantsOf(callSessionId).map((p) => p.userId).filter((id) => id)
}

/**
 * Pushes the call's new state to everyone in it, each with their own view: someone taken out of it hears that they left and
 * that it ended, and nothing in between.
 */
function pushState(session, action, extra) {
  const hears = (p) => p.admissionStatusId !== 'CasRevoked' || p.userId === extra?.leftBy || session.statusId === 'CssEnded'
  for (const userId of new Set(participantsOf(session.callSessionId).filter(hears).map((p) => p.userId).filter((id) => id))) {
    push([userId], Object.assign({ action, callSessionId: session.callSessionId, revision: Number(session.revision || 1),
      call: view(session, userId) }, extra || {}))
  }
  if (!COUNT_KEPT.has(action)) tellRoom(session.chatRoomId)
  ringEnded(session, action, extra || {})
}

/** The actions of pushState after which as many people are in the call as before: the room is told nothing. */
const COUNT_KEPT = new Set(['shareMode', 'rekey', 'tab', 'held', 'resumed', 'relayed', 'moving', 'legMoved', 'screenLeg', 'screenEnded',
  'presenterLeft', 'guestWaiting', 'called', 'denied', 'declined', 'timedOut'])

/**
 * The members of a call's room hear that it began or ended, or how many are in it now (publish#RoomCall, which has
 * sendRoomCall send it once this commits).
 */
function tellRoom(chatRoomId) {
  if (!chatRoomId) return
  ec.service.sync().name('org.moqui.call.CallServices.publish#RoomCall').parameter('chatRoomId', chatRoomId).disableAuthz().call()
}

/**
 * Tells the native apps whose ring screen shows the call that its ring is over (send#WebPush with kind ringEnded: FCM
 * only, high priority, a minute to live). Answered or declined, the ring ends for that user's other devices; timed out,
 * or ended before anyone answered (canceled), for everyone in the call.
 */
function ringEnded(session, action, extra) {
  let userIds
  if (action === 'answered') userIds = [extra.answeredBy]
  else if (action === 'declined') userIds = [extra.declinedBy]
  else if (action === 'timedOut' || (action === 'ended' && !session.answeredDate)) userIds = participantUserIds(session.callSessionId)
  else return
  userIds = [...new Set(userIds.filter((id) => id))]
  if (!userIds.length) return
  // after the commit, as the ring (COM-UI-032)
  ec.service.special().name('org.moqui.ui.NotificationServices.send#WebPush').parameters({
    userIdList: userIds, kind: 'ringEnded', reason: action, callSessionId: session.callSessionId, topic: 'IncomingCall',
    tag: 'call-' + session.callSessionId, ttlSeconds: 60, urgency: 'high',
  }).registerOnCommit()
}

/** The session's next revision; a stage left by legs no longer in the call is changed and published (true then). */
function bump(session) {
  session.set('revision', Number(session.revision || 1) + 1)
  let changed = false
  if (session.stageStateJson) {
    const stage = stageRules.read(session)
    if (session.statusId === 'CssEnded') changed = stageRules.end(session)
    else {
      const ids = new Set([stage.callLegId, ...(stage.requests || []).map(r => r.callLegId || r)].filter(Boolean))
      if (ids.size) {
        const live = new Set(Array.from(find(LEG).condition('callSessionId', session.callSessionId)
          .condition('statusId', 'ClsAnswered').condition('callLegId', 'in', [...ids]).selectField('callLegId').list(), leg => leg.callLegId))
        for (const id of ids) if (!live.has(id) && stageRules.leave(session, id)) changed = true
      }
    }
    if (changed) publishStage(session)
  }
  return changed
}

/** A CetCall event in the call's room: its start and its end, so the room's timeline shows the call. */
function roomEvent(session, action, extra) {
  if (!session.chatRoomId) return
  ec.service.sync().name('org.moqui.chat.ChatServices.append#Event').parameters({
    chatRoomId: session.chatRoomId, eventTypeEnumId: 'CetCall', senderUserId: session.startedByUserId,
    content: Object.assign({ callSessionId: session.callSessionId, action, kind: KIND_CODES[session.kindEnumId] || null,
      video: session.video === 'Y' }, extra || {}),
  }).disableAuthz().call()
}

/**
 * Tells the media node of a leg (its own, W7, else the call's) to close it, or every node of the call to close the
 * room, after the commit.
 */
function mediaControl(session, message) {
  if (!session.mediaNodeId) return
  const nodes = message.callLegId ? [legNode(session, message.callLegId)] : [session.mediaNodeId].concat(edgeNodes(session))
  for (const node of nodes) {
    ec.service.sync().name('org.moqui.call.CallServices.send#MediaControl').parameters({
      mediaNodeId: node, message: Object.assign({ callSessionId: session.callSessionId }, message),
    }).disableAuthz().call()
  }
}

/** Tells a leg node (W7) the call's room there relays to the call's node: a phone leg's media is on that leg node. */
function linkLegNode(session, node) {
  if (!node || node === session.mediaNodeId || !session.mediaNodeId) return
  ec.service.sync().name('org.moqui.call.CallServices.send#MediaControl').parameters({
    mediaNodeId: node, message: { action: 'link', callSessionId: session.callSessionId, originNodeId: session.mediaNodeId },
  }).disableAuthz().call()
}

/**
 * Whether a leg's change concerns the call's transcript: one is kept, or (a bind) the call's room keeps transcripts and
 * none was turned on in the call yet. A call that started quietly keeps none until a host asks (start#CallTranscript).
 */
function transcriptConcerned(callSessionId, change) {
  const row = one('moqui.call.CallCaptions', { callSessionId })
  if (row && row.transcriptOn === 'Y') return true
  if (change !== 'legBound' || row?.transcriptStartedDate) return false
  const session = one(SESSION, { callSessionId })
  return !!session?.chatRoomId && session.quiet !== 'Y' && find('moqui.chat.ChatRoom').condition({ chatRoomId: session.chatRoomId, keepCallTranscript: 'Y' }).count() > 0
}

/**
 * The call's recording (W5, CallRecordings.js) hears of a leg bound (a late joiner's notice), a leg gone, or the end;
 * only while one is going. A leg bound while captions are on gets their notice (W6). It never fails the call's own change.
 */
function recordingChange(callSessionId, change, callLegId) {
  // W6: a leg that joins while captions are on gets their notice, logged per leg (CallCaptions.js)
  if (change === 'legBound' && callLegId && find('moqui.call.CallCaptions').condition({ callSessionId, captionsOn: 'Y' }).count() > 0) {
    ec.service.sync().name('org.moqui.call.CallCaptionServices.note#CaptionsLeg').parameters({ callSessionId, callLegId })
      .disableAuthz().call()
  }
  // Assist in calls (§2.8): a leg that leaves takes its "Yes?" window with it (failure tolerant: the hourly
  // expire#Recordings takes one left behind)
  if (change === 'legLeft' && callLegId) {
    try {
      find('moqui.call.CallAssistNamed').condition({ callSessionId, callLegId }).deleteAll()
    } catch (err) {
      ec.logger.warn(`Assist in call ${callSessionId}: the window of leg ${callLegId} was not deleted: ${err && err.message ? err.message : err}`)
    }
  }
  // a kept transcript (plans/archive/Machine-Learning.md §2.9): a leg's notice, or its leaving, or the room's default at a host's bind
  if ((change === 'legBound' || change === 'legLeft') && callLegId && transcriptConcerned(callSessionId, change)) {
    ec.service.sync().name('org.moqui.call.CallCaptionServices.note#TranscriptChange').parameters({ callSessionId, change, callLegId })
      .disableAuthz().call()
  }
  if (find('moqui.call.CallRecording').condition('callSessionId', callSessionId)
    .condition('statusId', 'in', ['CrsRecording', 'CrsPaused']).count() === 0) return
  ec.service.sync().name('org.moqui.call.CallRecordingServices.note#CallChange')
    .parameters({ callSessionId, change, callLegId: callLegId || null }).disableAuthz().call()
}

/**
 * A leg joins the call (a browser's bound, a phone answered), or what is allowed around somebody in it changed (recheckGuarded), and
 * somebody in it is now a guarded account with no models around it (docs/ai/Guarded-Accounts.md): its voice agents and
 * presenters leave, and its captions stop with their transcript and Assist,
 * in this transaction, before the leg has media. Asked only when there is one of these. `session` is the caller's, locked. A
 * fault is logged and the rest goes on; the media node is told of the captions first.
 */
function guardedJoined(session) {
  const callSessionId = session.callSessionId
  const agents = rows(LEG, { callSessionId, statusId: 'ClsAnswered' }).filter((leg) => isAgentLeg(leg) || isBrowserLeg(leg))
  const captioned = find('moqui.call.CallCaptions').condition({ callSessionId, captionsOn: 'Y' }).count() > 0
  if ((!agents.length && !captioned) || !guardedCalls.inCall(callSessionId).length) return
  ec.message.pushErrors()
  const tolerant = (label, act) => {
    try {
      act()
      if (ec.message.hasError()) ec.logger.error(`Call ${callSessionId}, a guarded account in it: ${label}: ${ec.message.errorsString}`)
    } catch (err) {
      ec.logger.error(`Call ${callSessionId}, a guarded account in it: ${label}: ${err && err.message ? err.message : err}`)
    } finally {
      ec.message.clearErrors()
    }
  }
  try {
    if (captioned) {
      tolerant('its captions were not stopped', () => ec.service.sync()
        .name('org.moqui.call.CallCaptionServices.stop#GuardedCaptions').parameter('callSessionId', callSessionId).disableAuthz().call())
    }
    for (const leg of agents) {
      tolerant(`the agent leg ${leg.callLegId} did not leave`, () => {
        if (isAgentLeg(leg)) mediaControl(session, { action: 'stopAgent', callLegId: leg.callLegId })
        leaveLeg(session, leg, 'CerHangup', one(PARTICIPANT, { callParticipantId: leg.callParticipantId })?.userId || null)
      })
    }
  } finally {
    ec.message.popErrors()
  }
}

/**
 * recheck#GuardedCalls (AccountPolicy.js): an account became a guarded one, or its policy changed. In each running call of the user,
 * or with no user in every one, the agents and captions stop when one of the people in it now has none around them. Each call stands
 * alone: a fault is logged and the rest goes on.
 */
function recheckGuarded(p) {
  let running = find(SESSION).condition('statusId', '!=', 'CssEnded')
  if (p.userId) {
    const mine = Array.from(find(PARTICIPANT).condition('userId', p.userId).selectField('callSessionId')
      .orderBy('-lastUpdatedStamp,-callParticipantId').limit(100).list()).map((x) => x.callSessionId)
    if (!mine.length) return {}
    running = running.condition('callSessionId', 'in', mine)
  }
  for (const { callSessionId } of Array.from(running.selectField('callSessionId').orderBy('callSessionId').list())) {
    try {
      ec.transaction.runRequireNew(null, 'Could not ask a call again for its guarded accounts', () => {
        const session = lockSession(callSessionId)
        if (session && session.statusId !== 'CssEnded') guardedJoined(session)
      })
    } catch (err) {
      ec.logger.error(`Call ${callSessionId} was not asked again for its guarded accounts: ${err && err.message ? err.message : err}`)
    }
  }
  return {}
}

/** The refusal of an agent's leg while a guarded account is in the call or its room, or null. */
function guardedAgentRefusal(session) {
  return guardedCalls.around(session).length
    ? refuse('guardedInCall', 'Someone in this call or its room has an account without AI, so no agent can join it') : null
}

/** Sets UserStatus.inCall from the user's answered legs of calls that have not ended, publishing a change. */
function updatePresence(userIds) {
  for (const userId of new Set(userIds.filter((id) => id))) {
    const participantIds = Array.from(find(PARTICIPANT).condition('userId', userId).selectField('callParticipantId')
      .orderBy('-lastUpdatedStamp,-callParticipantId').limit(100).list()).map((p) => p.callParticipantId)
    let inCall = false
    if (participantIds.length) {
      const sessionIds = Array.from(find(LEG).condition('callParticipantId', 'in', participantIds)
        .condition('statusId', 'ClsAnswered').selectField('callSessionId').list()).map((leg) => leg.callSessionId)
      if (sessionIds.length) {
        inCall = find(SESSION).condition('callSessionId', 'in', sessionIds).condition('statusId', '!=', 'CssEnded')
          .count() > 0
      }
    }
    const row = find('moqui.security.UserStatus').condition('userId', userId).forUpdate(true).one()
    const flag = inCall ? 'Y' : 'N'
    if (row && (row.inCall || 'N') === flag) continue
    if (row) {
      row.set('inCall', flag)
      row.update()
    } else {
      const created = ec.entity.makeValue('moqui.security.UserStatus')
      created.setFields({ userId, inCall: flag }, true, null, null)
      created.create()
    }
    ec.service.sync().name('org.moqui.chat.ChatServices.publish#UserStatus').parameters({ userId, force: true })
      .disableAuthz().call()
  }
}

function setLog(callSessionId, userId, fields) {
  const row = one(USER_LOG, { callSessionId, userId })
  if (row) {
    row.setFields(fields, true, null, null)
    row.update()
  } else {
    const created = ec.entity.makeValue(USER_LOG)
    created.setFields(Object.assign({ callSessionId, userId }, fields), true, null, null)
    created.create()
  }
}

function makeParticipant(session, userId, role, admission) {
  // the user's chat actor (C1): a local actor's id is its userId, made on first use
  const chatActorId = userId ? (ec.service.sync().name('org.moqui.chat.ChatServices.get#LocalActors')
    .parameter('userIdList', [userId]).disableAuthz().call()?.actorMap || {})[userId] || null : null
  const p = ec.entity.makeValue(PARTICIPANT)
  p.setSequencedIdPrimary()
  p.setFields({
    callSessionId: session.callSessionId, identityKindEnumId: 'CikLocal', userId, chatActorId, roleEnumId: role,
    admissionStatusId: admission, admittedDate: admission === 'CasAdmitted' ? ec.user.nowTimestamp : null,
  }, true, null, null)
  p.create()
  return p
}

function makeLeg(session, participant, status, legType) {
  const now = ec.user.nowTimestamp
  const leg = ec.entity.makeValue(LEG)
  leg.setSequencedIdPrimary()
  leg.setFields({
    callSessionId: session.callSessionId, callParticipantId: participant.callParticipantId, legTypeEnumId: legType || 'CltWeb',
    statusId: status, offeredDate: now, answeredDate: status === 'ClsAnswered' ? now : null,
  }, true, null, null)
  leg.create()
  return leg
}

function seconds(from, to) {
  const start = ms(from)
  const end = ms(to)
  return start && end && end > start ? Math.round((end - start) / 1000) : 0
}

/** The seconds somebody was in a call with these legs, those that closed: a time they were in it with two of them counts once. */
function timeIn(legs) {
  const times = legs.map((leg) => [ms(leg.answeredDate), ms(leg.leftDate)]).filter(([from, thru]) => from && thru && thru > from)
    .sort((a, b) => a[0] - b[0])
  let total = 0
  let until = 0
  for (const [from, thru] of times) {
    total += Math.max(0, thru - Math.max(from, until))
    until = Math.max(until, thru)
  }
  return Math.round(total / 1000)
}

/** The call's meeting-board grants are asked again once this commits (CollabServices.recheck#MeetingBoards). */
function recheckBoards(callSessionId) {
  if (!ec.factory.hasFeature('collab')) return
  ec.service.sync().name('org.moqui.resource.CollabServices.recheck#MeetingBoards').parameter('callSessionId', callSessionId)
    .disableAuthz().call()
}

/** Ends a leg; an answered leg's time goes in its user's log. */
function closeLeg(leg, status, reason) {
  // a screen leg its page leg's end closed already (a list of the call's legs read before is behind)
  if (isScreenLeg(leg) && one(LEG, { callLegId: leg.callLegId })?.statusId === 'ClsLeft') return
  const now = ec.user.nowTimestamp
  const wasAnswered = leg.statusId === 'ClsAnswered'
  // which tab it was is of nobody's interest once it closed
  leg.setFields({ statusId: status, endReasonEnumId: reason || leg.endReasonEnumId || null, leftDate: now, tabId: null },
    true, null, null)
  leg.update()
  recheckBoards(leg.callSessionId)
  for (const conn of rows(CONNECTION, { callLegId: leg.callLegId, statusId: 'CcsActive' })) {
    conn.setFields({ statusId: 'CcsClosed', closedDate: now }, true, null, null)
    conn.update()
  }
  if (wasAnswered) {
    const participant = one(PARTICIPANT, { callParticipantId: leg.callParticipantId })
    if (participant?.userId) {
      const theirs = rows(LEG, { callParticipantId: participant.callParticipantId }).filter((other) => !isScreenLeg(other))
      setLog(leg.callSessionId, participant.userId, { durationSeconds: timeIn(theirs) })
      // V5: an agent who answered a queue call goes into the queue's wrap-up, once no leg of theirs is in it
      if (!theirs.some((other) => other.statusId === 'ClsAnswered') && find(QUEUE_ENTRY).condition('callSessionId', leg.callSessionId).condition('statusId', 'CqeAnswered')
        .condition('answeredUserId', participant.userId).count()) {
        v5('CallQueues', 'legClosed', { callSessionId: leg.callSessionId, userId: participant.userId })
      }
    }
    recordingChange(leg.callSessionId, 'legLeft', leg.callLegId)
  }
  // Assist in calls: its leg gone, however (a leave, its worker gone, a host's removal, the call's end), turns it off
  if (isAgentLeg(leg) && find('moqui.call.CallCaptions').condition({ callSessionId: leg.callSessionId, assistOn: 'Y',
    assistLegId: leg.callLegId }).count() > 0) {
    ec.service.sync().name('org.moqui.call.CallCaptionServices.note#AssistLeft')
      .parameters({ callSessionId: leg.callSessionId, callLegId: leg.callLegId }).disableAuthz().call()
  }
  if (!isScreenLeg(leg)) endScreenLegsOf(leg.callSessionId, leg.callLegId)
}
/**
 * The screen legs of a page leg (add#ScreenLeg) end with it, whatever ended it (a leave, a hang-up, its socket gone, the
 * call's end, a move); the media node drops them, and the stage that named one is cleared by the next bump.
 */
function endScreenLegsOf(callSessionId, legId) {
  const screens = rows(LEG, { callSessionId, screenOfLegId: legId, statusId: 'ClsAnswered' })
  if (!screens.length) return false
  const session = one(SESSION, { callSessionId })
  for (const screen of screens) {
    closeLeg(screen, 'ClsLeft', 'CerHangup')
    if (session) mediaControl(session, { action: 'closeLeg', callLegId: screen.callLegId })
  }
  return true
}

/** V5: an operation of CallQueues.js or CallTransfers.js. */
function v5(script, op, parameters) {
  return ec.resource.script(`component://framework/service/org/moqui/call/${script}.js`).execute(op, parameters) || {}
}

/** V5: a call waits for a transfer's target, or in a queue: its far end stays though nobody here is in it. */
function farEndWaits(callSessionId) {
  return find(TRANSFER).condition('callSessionId', callSessionId).condition('statusId', 'in', OPEN_TRANSFER).count() > 0 ||
    find(QUEUE_ENTRY).condition('callSessionId', callSessionId).condition('statusId', 'CqeWaiting').count() > 0
}

/** The far end's answered phone legs (not numbers dialed for people here). */
function answeredPhoneCount(callSessionId) {
  return rows(LEG, { callSessionId, legTypeEnumId: 'CltPstn', statusId: 'ClsAnswered' }).filter((leg) => !isForwardLeg(leg)).length
}

/**
 * Whether a phone call is over: nobody here is in it, nothing waits (a transfer, a queue), and no two phones are left
 * talking to each other (a call transferred to an outside number bridges the two, V5).
 */
function phoneCallOver(session) {
  if (localAnsweredCount(session.callSessionId)) return false
  if (farEndWaits(session.callSessionId)) return false
  return answeredPhoneCount(session.callSessionId) < 2
}

/**
 * V5: someone answered (a tab, a phone, a forwarded or added number): a queue call's entry is answered, and a transfer
 * whose target this is goes on (CallTransfers.js answered).
 */
function afterAnswer(session, userId, callLegId) {
  if (find(QUEUE_ENTRY).condition('callSessionId', session.callSessionId).condition('statusId', 'CqeWaiting').count()) {
    v5('CallQueues', 'answered', { callSessionId: session.callSessionId, userId })
  }
  if (find(TRANSFER).condition('callSessionId', session.callSessionId).condition('statusId', 'in', OPEN_TRANSFER).count()) {
    v5('CallTransfers', 'answered', { callSessionId: session.callSessionId, userId, callLegId })
  }
}

/**
 * Ends the call: its open legs close, the callees it rang and nobody answered have missed it. keepRoom (a merge, V5)
 * leaves the media room to the legs that moved out of it; it goes when they have.
 */
function endSession(session, reason, keepRoom) {
  if (session.statusId === 'CssEnded') return
  const now = ec.user.nowTimestamp
  // a recording stops first, so the legs closing below do not resume it
  recordingChange(session.callSessionId, 'ended')
  ec.resource.script('component://framework/service/org/moqui/call/CallBoards.js').finish(session)
  for (const leg of legsOf(session.callSessionId)) {
    if (leg.statusId === 'ClsAnswered') {
      closeLeg(leg, 'ClsLeft', reason)
    } else if (leg.statusId === 'ClsOffered') {
      closeLeg(leg, reason === 'CerNoAnswer' ? 'ClsTimedOut' : 'ClsCanceled', reason)
      // a phone or a number still ringing stops (V3, V4; an added or transferred-to number, V5)
      if (isDeviceLeg(leg) || leg.legTypeEnumId === 'CltPstn') sipLegControl(session, leg.callLegId, 'hangup')
    }
  }
  for (const log of rows(USER_LOG, { callSessionId: session.callSessionId })) {
    if (!log.outcomeEnumId) {
      log.set('outcomeEnumId', 'CuoMissed')
      log.update()
    }
  }
  session.setFields({ statusId: 'CssEnded', endedDate: now, endReasonEnumId: reason }, true, null, null)
  bump(session)
  session.update()
  recheckBoards(session.callSessionId)
  // V5: its queue entries were abandoned, its transfer is over
  if (find(QUEUE_ENTRY).condition('callSessionId', session.callSessionId).condition('statusId', 'CqeWaiting').count()) {
    v5('CallQueues', 'sessionEnded', { callSessionId: session.callSessionId })
  }
  if (find(TRANSFER).condition('callSessionId', session.callSessionId).condition('statusId', 'in', OPEN_TRANSFER).count()) {
    v5('CallTransfers', 'sessionEnded', { callSessionId: session.callSessionId })
  }
  const duration = seconds(session.answeredDate, now)
  // who missed it: the room's push of a missed call goes to them (plans/archive/Comms-Messaging.md §7.2 rule 6)
  const missedBy = rows(USER_LOG, { callSessionId: session.callSessionId, outcomeEnumId: 'CuoMissed' }).map((l) => l.userId).filter((id) => id)
  roomEvent(session, 'ended', { endReason: END_CODES[reason] || null, durationSeconds: duration,
    missedUserIdList: missedBy.length ? missedBy : null })
  if (!keepRoom) mediaControl(session, { action: 'closeRoom' })
  pushState(session, 'ended')
  // everyone who was in it, the leg that just left too (updatePresence publishes only a change)
  updatePresence(participantsOf(session.callSessionId).filter((p) => p.admissionStatusId === 'CasAdmitted')
    .map((p) => p.userId))
  const missed = rows(USER_LOG, { callSessionId: session.callSessionId, outcomeEnumId: 'CuoMissed' }).map((l) => l.userId)
  if (missed.length) {
    ec.service.sync().name('org.moqui.call.CallServices.publish#MissedCounts').parameter('userIdList', missed)
      .disableAuthz().call()
  }
}

/** Legs, the newest first (offered later; of the same moment, the later id). */
function newestFirst(legs) {
  return legs.slice().sort((a, b) => ((ms(b.offeredDate) || 0) - (ms(a.offeredDate) || 0)) ||
    (String(b.callLegId).length - String(a.callLegId).length) || (String(b.callLegId) > String(a.callLegId) ? 1 : -1))
}

function legOfMine(session, userId, statuses) {
  const participant = participantOf(session.callSessionId, userId)
  if (!participant) return { participant: null, leg: null }
  const legs = newestFirst(rows(LEG, { callParticipantId: participant.callParticipantId })
    .filter((leg) => statuses.includes(leg.statusId) && isTabLeg(leg)))
  return { participant, leg: legs[0] || null }
}

/** The user's own answered browser leg: callLegId when given (one of theirs), else their newest. */
function answeredLegOfMine(session, userId, callLegId) {
  const mine = legOfMine(session, userId, ['ClsAnswered'])
  if (!callLegId || !mine.participant) return mine.leg
  return rows(LEG, { callParticipantId: mine.participant.callParticipantId, callLegId, statusId: 'ClsAnswered' }).find(isTabLeg) || null
}

/** The answered browser legs of a participant, the newest first: a tab each. */
function tabLegs(participant) {
  return participant ? newestFirst(rows(LEG, { callParticipantId: participant.callParticipantId, statusId: 'ClsAnswered' }).filter(isTabLeg)) : []
}

/** Whether a socket holds the leg now. */
function hasSocket(leg) {
  const since = nowMs() - HEARTBEAT_STALE_MS
  return rows(CONNECTION, { callLegId: leg.callLegId, statusId: 'CcsActive' }).some((conn) => (ms(conn.lastHeartbeatDate) || 0) >= since)
}

/** The leg is of this tab from now on, and no other leg of its user in the call is. */
function setTab(leg, tab) {
  if (!tab || leg.tabId === tab) return
  for (const other of rows(LEG, { callParticipantId: leg.callParticipantId, tabId: tab })) {
    if (other.callLegId === leg.callLegId) continue
    other.set('tabId', null)
    other.update()
  }
  leg.set('tabId', tab)
  leg.update()
}

/**
 * The user's answered leg that is the tab's: the one it had (a reload), else one no page has, which says no tab and holds no
 * socket (a call started or opened by a form, or the page of an older client that is gone): it is the tab's from now on. Null
 * for none: a leg of another tab is never this one's, whether that is there now or not, or one page would take the
 * connection from the other.
 */
function legOfTab(session, participant, tab) {
  const legs = tabLegs(participant)
  const own = legs.find((leg) => leg.tabId === tab)
  if (own) return own
  const free = legs.find((leg) => !leg.tabId && !hasSocket(leg))
  if (!free) return null
  setTab(free, tab)
  // the others tell it from the user's other legs
  if (legs.length > 1) {
    bump(session)
    session.update()
    pushState(session, 'tab', { callLegId: free.callLegId })
  }
  return free
}

/** Makes room for one more leg of a user who is in the call with as many tabs as may be: those whose socket is lost leave. Whether there is. */
function roomForTab(session, participant) {
  const legs = tabLegs(participant)
  for (const leg of legs.slice().reverse()) {
    if (legs.length < MAX_TABS) break
    // one on hold is kept without its socket, and one that never had any may be on its way
    if (leg.heldDate || hasSocket(leg) || !rows(CONNECTION, { callLegId: leg.callLegId }).length) continue
    closeLeg(leg, 'ClsLeft', 'CerConnectionLost')
    mediaControl(session, { action: 'closeLeg', callLegId: leg.callLegId })
    legs.splice(legs.indexOf(leg), 1)
  }
  return legs.length < MAX_TABS
}

function answeredLegCount(callSessionId) {
  // a screen leg is its participant's share, not a way they are in the call; a voice agent is not a person in it, so
  // the call ends when the last person leaves
  return find(LEG).condition('callSessionId', callSessionId).condition('statusId', 'ClsAnswered')
    .condition('legTypeEnumId', 'not-in', ['CltScreen', 'CltAgent', 'CltBrowser']).count()
}

// ---------- voice agents (docs/interfaces/Call-Agent.md) ----------

/** The UserPreference of an agent user naming the service that decides whether it joins a call of its room. */
const AGENT_SERVICE_PREF = 'moqui.call.agentService'
/**
 * The services an agent's preference may name (calls/agent@services). A user sets their own preferences and a room
 * owner may make a member an agent, so the preference alone would let anyone run any service as a call's starter.
 */
const agentServices = () => listedServices('calls/agent@services')
const listedServices = (setting) => new Set(String(ec.factory.getConfValue(setting) || '').split(',')
  .map((name) => name.trim()).filter((name) => name))
/**
 * Whether join#AgentLeg may name a service for the agent's events (calls/agent@event-services, or one of the services
 * above): the media node calls it as internal work, so the conf says which, there too (rtc/agent.rs).
 */
const isEventService = (service) => listedServices('calls/agent@event-services').has(service) || agentServices().has(service)

/**
 * A call started in a room with agent members: each agent whose user has the moqui.call.agentService preference has
 * that service called after the commit, with { callSessionId, agentUserId, startedByUserId, video }. The service decides
 * (its own rules: who may call, when) and joins with join#AgentLeg, or does nothing. No preference, no agent in the call.
 */
function offerAgents(session, agentUserIds, startedByUserId) {
  let allowed = null
  for (const agentUserId of new Set(agentUserIds)) {
    const pref = one('moqui.security.UserPreference', { userId: agentUserId, preferenceKey: AGENT_SERVICE_PREF })
    const service = String(pref?.preferenceValue || '').trim()
    if (!service) continue
    if (!allowed) allowed = agentServices()
    if (!allowed.has(service)) {
      ec.logger.warn(`The agent service ${service} of user ${agentUserId} is not in calls/agent@services: the agent is not asked to join call ${session.callSessionId}`)
      continue
    }
    ec.service.special().name(service).parameters({ callSessionId: session.callSessionId, agentUserId, startedByUserId,
      video: session.video === 'Y' }).registerOnCommit()
  }
}

/** The answered agent leg of a call, by its id, with its session locked; or a refusal. */
function agentLegOf(callLegId) {
  const found = callLegId ? one(LEG, { callLegId }) : null
  if (!found || !isAgentLeg(found)) return { refusal: refuse('notFound', 'Call not found') }
  const session = lockSession(found.callSessionId)
  const leg = one(LEG, { callLegId })
  if (!session) return { refusal: refuse('notFound', 'Call not found') }
  return { session, leg }
}

/**
 * Internal (join#AgentLeg): an agent member of the call's room joins it as an answered CltAgent leg, and the call's
 * media node starts its media (rtc/agent.rs: the speech worker of calls/agent@url) after the commit.
 */
function joinAgent(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  if (isE2ee(session)) return refuse('encrypted', 'This call is end-to-end encrypted, so an agent cannot hear it')
  const guarded = guardedAgentRefusal(session)
  if (guarded) return guarded
  if (p.eventService && !isEventService(p.eventService)) {
    ec.logger.warn(`The event service ${p.eventService} of join#AgentLeg is not in calls/agent@event-services: the agent does not join call ${session.callSessionId}`)
    return refuse('eventServiceRefused', 'This service cannot take an agent\'s events: it is not in calls/agent@event-services')
  }
  if (!session.mediaNodeId) return refuse('mediaUnavailable', 'The call has no media server')
  const member = session.chatRoomId && p.agentUserId ? Array.from(find('moqui.chat.ChatRoomMember')
    .condition({ chatRoomId: session.chatRoomId, userId: p.agentUserId }).list())[0] : null
  if (!member || member.roleEnumId !== 'CmrAgent' || member.leftDate) return refuse('notAllowed', 'Only an agent of the call\'s room can join it as an agent')
  let participant = participantOf(session.callSessionId, p.agentUserId)
  // a participant a host removed stays out
  if (participant && ['CasRevoked', 'CasDenied'].includes(participant.admissionStatusId)) return refuse('notAllowed', 'This agent was removed from the call')
  if (participant) {
    const open = rows(LEG, { callParticipantId: participant.callParticipantId, statusId: 'ClsAnswered' }).find(isAgentLeg)
    if (open) return { callLegId: open.callLegId, callParticipantId: participant.callParticipantId, repeated: true }
  } else {
    participant = makeParticipant(session, p.agentUserId, 'CprMember', 'CasAdmitted')
  }
  const leg = makeLeg(session, participant, 'ClsAnswered', 'CltAgent')
  leg.set('joinedDate', ec.user.nowTimestamp)
  leg.update()
  if (session.statusId === 'CssRinging') session.setFields({ statusId: 'CssActive', answeredDate: ec.user.nowTimestamp }, true, null, null)
  else if (!session.answeredDate) session.set('answeredDate', ec.user.nowTimestamp)
  bump(session)
  session.update()
  mediaControl(session, {
    action: 'startAgent', callLegId: leg.callLegId, eventService: p.eventService || null, session: p.sessionOptions || {},
    events: p.eventList || null, roomEvents: p.roomEventList || null,
    // whom the built-in worker's model calls count against (quotas, LlmCall rows): the agent, else the call's host
    userId: p.principalUserId || p.agentUserId || session.startedByUserId || null,
  })
  pushState(session, 'joined', { joinedBy: p.agentUserId, callLegId: leg.callLegId })
  return { callLegId: leg.callLegId, callParticipantId: participant.callParticipantId }
}

/**
 * Internal (join#BrowserLeg; plans/archive/Assist-Presenter.md §2.4): the presenter's chat user, an agent member of the call's
 * room, gets an answered CltBrowser leg for its call tab, which binds it from the worker's browser as a publish-only leg.
 * Its own leg again when it has one. Never in an encrypted call (D11).
 */
function joinBrowser(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  if (isE2ee(session)) return refuse('encrypted', 'This call is end-to-end encrypted, so the presenter cannot join it')
  const guarded = guardedAgentRefusal(session)
  if (guarded) return guarded
  if (!session.mediaNodeId) return refuse('mediaUnavailable', 'The call has no media server')
  const member = session.chatRoomId && p.agentUserId ? Array.from(find('moqui.chat.ChatRoomMember')
    .condition({ chatRoomId: session.chatRoomId, userId: p.agentUserId }).list())[0] : null
  if (!member || member.roleEnumId !== 'CmrAgent' || member.leftDate) return refuse('notAllowed', 'Only an agent of the call\'s room can present in it')
  let participant = participantOf(session.callSessionId, p.agentUserId)
  if (participant && ['CasRevoked', 'CasDenied'].includes(participant.admissionStatusId)) return refuse('notAllowed', 'This agent was removed from the call')
  if (participant) {
    const open = rows(LEG, { callParticipantId: participant.callParticipantId, statusId: 'ClsAnswered' }).find(isBrowserLeg)
    if (open) return { callLegId: open.callLegId, callParticipantId: participant.callParticipantId, repeated: true }
  } else {
    participant = makeParticipant(session, p.agentUserId, 'CprMember', 'CasAdmitted')
  }
  const leg = makeLeg(session, participant, 'ClsAnswered', 'CltBrowser')
  bump(session)
  session.update()
  pushState(session, 'joined', { joinedBy: p.agentUserId, callLegId: leg.callLegId })
  return { callLegId: leg.callLegId, callParticipantId: participant.callParticipantId }
}

/**
 * Internal (present#BrowserLeg): the presenter's call tab, now sending the content tab, takes the stage (kind browser),
 * unless another presenter holds it. Out: presented.
 */
function presentBrowser(p) {
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  if (!leg || !isBrowserLeg(leg) || leg.statusId !== 'ClsAnswered') return refuse('notFound', 'Leg not found')
  const session = lockSession(leg.callSessionId)
  if (!session || session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  const before = session.stageStateJson || null
  const presented = stageRules.presentFor(session, leg.callLegId)
  if ((session.stageStateJson || null) !== before) {
    const published = bump(session)
    session.update()
    if (!published) publishStage(session)
  }
  return { presented }
}

/**
 * Internal (notice#Presenter): the presenter's notice to every leg of the call, kept for legs that join later
 * (plans/archive/Assist-Presenter.md §2.10); guestsView also tells the media node whether guests get the presenter's video.
 */
function noticePresenter(p) {
  const session = p.callSessionId ? one(SESSION, { callSessionId: p.callSessionId }) : null
  if (!session || session.statusId === 'CssEnded') return {}
  mediaControl(session, { action: 'presenterNotice', presenterLegId: p.callLegId || null, guestsView: truthy(p.guestsView),
    frame: Object.assign({ rtc: 'presenter' }, p.notice || {}) })
  return {}
}

/**
 * Internal (tell#AssistLook, after a commit): a host let Assist look at shared screens or not, or Assist went off: the
 * share on the stage now says it to every leg.
 */
function lookChanged(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || session.statusId === 'CssEnded' || !stageRules.lookChanged(session)) return {}
  const published = bump(session)
  session.update()
  if (!published) publishStage(session)
  return {}
}

/** Internal (CallAssistLook.js): a frame of Assist's looking, for the leg whose share it is (callLegId) or every leg. */
function lookFrame(p) {
  const session = p.callSessionId ? one(SESSION, { callSessionId: p.callSessionId }) : null
  if (!session || session.statusId === 'CssEnded') return {}
  mediaControl(session, Object.assign({ action: 'assistLook', frame: Object.assign({ rtc: 'assistLook' }, p.frame) },
    p.callLegId ? { callLegId: p.callLegId } : {}))
  return {}
}

/** Internal (leave#BrowserLeg): the presenter's call tab leaves (its session ended); the call goes on. */
function leaveBrowser(p) {
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  if (!leg || !isBrowserLeg(leg)) return refuse('notFound', 'Leg not found')
  const session = lockSession(leg.callSessionId)
  if (!session || leg.statusId !== 'ClsAnswered' || session.statusId === 'CssEnded') return { repeated: true }
  const participant = one(PARTICIPANT, { callParticipantId: leg.callParticipantId })
  leaveLeg(session, leg, p.reason === 'removed' ? 'CerRemoved' : 'CerHangup', participant?.userId || null)
  return {}
}

/** Internal (send#AgentLeg): a JSON message to the agent leg's speech worker (say, clear), after the commit. */
function sendAgent(p) {
  const { refusal, session, leg } = agentLegOf(p.callLegId)
  if (refusal) return refusal
  if (leg.statusId !== 'ClsAnswered' || session.statusId === 'CssEnded') return refuse('notInCall', 'The agent is not in the call')
  if (!p.message || typeof p.message !== 'object') return refuse('invalid', 'The message must be an object')
  mediaControl(session, { action: 'agentMessage', callLegId: leg.callLegId, message: p.message })
  return {}
}

/** Internal (leave#AgentLeg): the agent leaves; its media stops. The call goes on while a person is in it. */
function leaveAgent(p) {
  const { refusal, session, leg } = agentLegOf(p.callLegId)
  if (refusal) return refusal
  if (!edgeCallerAllowed(session, leg)) {
    return refuse('notAllowed', 'The edge node ends agent legs only of calls whose media is on it')
  }
  if (leg.statusId !== 'ClsAnswered' || session.statusId === 'CssEnded') return { repeated: true }
  mediaControl(session, { action: 'stopAgent', callLegId: leg.callLegId })
  const participant = one(PARTICIPANT, { callParticipantId: leg.callParticipantId })
  leaveLeg(session, leg, 'CerHangup', participant?.userId || null)
  return {}
}

/** How many people are in each call of callSessionIds, a person with two legs once: callSessionId to the number. */
function inCounts(callSessionIds) {
  const people = {}
  if (callSessionIds.length) {
    for (const leg of find(LEG).condition('callSessionId', 'in', callSessionIds).condition('statusId', 'ClsAnswered')
      .condition('legTypeEnumId', 'not-in', ['CltScreen', 'CltAgent', 'CltBrowser'])
      .selectField('callSessionId').selectField('callParticipantId').list()) {
      (people[leg.callSessionId] = people[leg.callSessionId] || new Set()).add(leg.callParticipantId)
    }
  }
  return Object.fromEntries(callSessionIds.map((id) => [id, people[id] ? people[id].size : 0]))
}

// ---------- end-to-end encrypted calls (W8) ----------

/**
 * The refusal of a browser that cannot be in an end-to-end encrypted call, or null: it must say it has
 * RTCRtpScriptTransform (scriptTransform), and name a crypto device of the user's (cryptoDeviceId, a ChatDevice with its
 * keys uploaded, not revoked), to which the others send their keys.
 */
function e2eeClientRefusal(p, userId) {
  if (!truthy(p.scriptTransform)) {
    return refuse('unsupportedClient', 'This call is end-to-end encrypted, and this browser cannot encrypt call media (it has no RTCRtpScriptTransform)')
  }
  const deviceId = String(p.cryptoDeviceId || '').trim()
  const device = deviceId && userId ? one('moqui.chat.ChatDevice', { userId, deviceId }) : null
  if (!device || device.revokedDate || !device.ed25519Key) {
    return refuse('noCryptoDevice', 'This call is end-to-end encrypted, and this browser has no encryption device for you')
  }
  return null
}

/** Puts the browser's crypto device on its leg, and the leg's key index when it has none (the session row is locked). */
function setLegDevice(session, leg, deviceId) {
  const changes = { cryptoDeviceId: String(deviceId).trim() }
  if (leg.keyIndex == null) {
    let top = 0
    for (const other of rows(LEG, { callSessionId: session.callSessionId })) top = Math.max(top, Number(other.keyIndex || 0))
    changes.keyIndex = top + 1
  }
  leg.setFields(changes, true, null, null)
  leg.update()
}

/**
 * Whether every call of a room is end-to-end encrypted: an encrypted room's always, a direct one too (Comms-Messaging
 * §6.1 rule 4), and another room's when its owners' policy asks. A plain direct room keeps the caller's choice.
 */
function roomRequiresE2ee(chatRoomId) {
  if (!chatRoomId) return false
  const room = one('moqui.chat.ChatRoom', { chatRoomId })
  return room?.encrypted === 'Y' || room?.callE2eeRequired === 'Y'
}

/**
 * register#CallDevice: the user's browser leg in an end-to-end encrypted call names its crypto device (a page that joins
 * a call it started from a form, or after a reload with another device). Everyone in the call hears the new roster.
 */
function registerDevice(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  if (!isE2ee(session)) return refuse('notEncrypted', 'This call is not end-to-end encrypted')
  const leg = answeredLegOfMine(session, me, p.callLegId || null)
  if (!leg) return refuse('notFound', 'Call not found')
  const refusal = e2eeClientRefusal(p, me)
  if (refusal) return refusal
  if (leg.cryptoDeviceId === String(p.cryptoDeviceId).trim()) return { callLegId: leg.callLegId, call: view(session, me), repeated: true }
  setLegDevice(session, leg, p.cryptoDeviceId)
  bump(session)
  session.update()
  pushState(session, 'rekey', { callLegId: leg.callLegId })
  return { callLegId: leg.callLegId, call: view(session, me) }
}

/** set#RoomCallEncryption: a room's owner or moderator makes every new call of the room end-to-end encrypted, or not. */
function setRoomEncryption(p) {
  const me = currentUser()
  if (!me || !p.chatRoomId) return refuse('notFound', 'Chat room not found')
  const access = ec.service.sync().name('org.moqui.chat.ChatServices.get#RoomAccess').parameters({ chatRoomId: p.chatRoomId, userId: me })
    .disableAuthz().call() || {}
  if (!access.isMember) return refuse('notFound', 'Chat room not found')
  if (access.room?.roomTypeEnumId === 'CrtDirect') return refuse('notAllowed', 'A direct room has no settings: start an encrypted call instead')
  if (!access.canModerate && !access.isOwner) return refuse('notAllowed', 'Only a moderator or owner may change the room')
  const room = find('moqui.chat.ChatRoom').condition('chatRoomId', p.chatRoomId).forUpdate(true).one()
  const flag = truthy(p.required) ? 'Y' : 'N'
  // an encrypted room's calls are encrypted, and that is not a setting (rule 4)
  if (room.encrypted === 'Y' && flag === 'N') return refuse('notAllowed', 'Every call in an encrypted room is end-to-end encrypted')
  if ((room.callE2eeRequired || 'N') !== flag) {
    room.set('callE2eeRequired', flag)
    room.update()
  }
  return { required: flag === 'Y' }
}

/**
 * Internal (ChatKeys.js revokeDevice): a revoked crypto device's legs in end-to-end encrypted calls leave them: it gets no
 * new keys, and everyone else rotates theirs as the roster changes.
 */
function deviceRevoked(p) {
  if (!p.userId || !p.deviceId) return {}
  const legs = Array.from(find(LEG).condition('cryptoDeviceId', p.deviceId).condition('statusId', 'ClsAnswered').list())
  for (const leg of legs) {
    const participant = one(PARTICIPANT, { callParticipantId: leg.callParticipantId })
    if (participant?.userId !== p.userId) continue
    const session = lockSession(leg.callSessionId)
    if (!session || session.statusId === 'CssEnded') continue
    leaveLeg(session, leg, 'CerRemoved', p.userId)
  }
  return {}
}

// ---------- operations ----------

/**
 * The call-target providers' answer for the users the current user would call, transfer a call to or add to one (an app
 * keeps them to the user's organizations, IronStone BOSS): the ones refused. With no provider every enabled user may be
 * called; a provider that fails refuses them all in its suite (strict: this guards who may be reached). call#Providers says
 * whom the providers of two suites refuse together. A guarded account (docs/ai/Guarded-Accounts.md) and somebody it shares no chat room
 * with do not reach each other, unless a provider says that they may.
 */
function refusedTargets(userIds) {
  const ids = Array.from(new Set((userIds || []).filter((id) => id)))
  if (!ids.length) return []
  const guardedOf = (asked, allowed) => ec.resource.script('component://framework/service/org/moqui/chat/RoomReach.js')
    .guardedRefused(currentUser(), asked, allowed)
  ec.message.pushErrors()
  try {
    const out = ec.service.sync().name('org.moqui.ui.ShellServices.call#Providers').parameters({ hook: 'call-target',
      parameters: { userIdList: ids } }).call() || {}
    if (out.unavailable === true) return guardedOf(ids, [])
    if (Array.from(out.failedParts || []).length) {
      ec.logger.warn(`A call-target provider failed for ${ids.join(', ')}: its suite refuses every one`)
    }
    const refused = Array.from(out.refusedUserIdList || []).map(String)
    return refused.concat(guardedOf(ids.filter((id) => !refused.includes(id)), out.allowedUserIdList))
  } catch (err) {
    ec.logger.warn(`The call-target providers failed for ${ids.join(', ')}: ${err && err.message ? err.message : err}`)
    return ids
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

function start(p) {
  const me = currentUser()
  if (!me) return refuse('notSignedIn', 'Sign in to make a call')
  const key = p.idempotencyKey ? String(p.idempotencyKey).slice(0, 200) : null
  if (key) {
    const prior = Array.from(find(SESSION).condition('startedByUserId', me).condition('idempotencyKey', key)
      .orderBy('-startedDate').limit(1).list())[0]
    if (prior) {
      const legs = legOfMine(prior, me, ['ClsAnswered', 'ClsLeft'])
      return { callSessionId: prior.callSessionId, callLegId: legs.leg?.callLegId || null, call: view(prior, me), repeated: true }
    }
  }

  let chatRoomId = p.chatRoomId || null
  const quiet = truthy(p.quiet)
  if (quiet && !chatRoomId) return refuse('notAllowed', 'Only the call of a chat room starts quietly')
  let invitees = []
  let agents = []
  let kind
  if (chatRoomId) {
    const access = ec.service.sync().name('org.moqui.chat.ChatServices.get#RoomAccess').parameter('chatRoomId', chatRoomId).call()
    if (!access?.canPost) return refuse('notFound', 'Chat room not found')
    const called = quiet ? null : callQuietRoom(p, chatRoomId, me)
    if (called) return called
    // the room's row is locked until this commits: of two who start its call at once, the second finds the first's
    const room = find('moqui.chat.ChatRoom').condition('chatRoomId', chatRoomId).forUpdate(true).one()
    const isDirect = room.roomTypeEnumId === 'CrtDirect'
    if (quiet && isDirect) return refuse('notAllowed', 'Only the call of a group room starts quietly')
    const current = roomSession(chatRoomId)
    // one the host removed from the call hears nothing of it, nor does a member of a phone call in the room (C4-SMS)
    if (current && !canSee(current, me)) return refuse('notAllowed', 'A call you may not join is going on in this room')
    // an encrypted call was asked for, or the room's policy asks for one: a call going on that is not is never offered in
    // its place (no downgrade)
    if (current && !isE2ee(current) && (truthy(p.requireE2ee) || roomRequiresE2ee(chatRoomId))) {
      return Object.assign(refuse('callNotEncrypted', 'A call that is not end-to-end encrypted is going on in this room'),
        { callSessionId: current.callSessionId })
    }
    if (current) return { callSessionId: current.callSessionId, call: view(current, me), reasonCode: 'callActive' }
    const members = Array.from(find('moqui.chat.ChatRoomMember').condition('chatRoomId', chatRoomId).selectField('userId')
      .selectField('leftDate').selectField('roleEnumId').list())
      .filter((m) => m.userId && (isDirect || !m.leftDate) && m.userId !== me)
    invitees = members.filter((m) => m.roleEnumId !== 'CmrAgent').map((m) => m.userId)
    // an agent member is not rung: its agent service, when it has one, is asked after the commit (offerAgents)
    agents = members.filter((m) => m.roleEnumId === 'CmrAgent' && !m.leftDate).map((m) => m.userId)
    kind = isDirect && invitees.length === 1 ? 'CskDirect' : 'CskGroup'
    // a member who blocked the caller is not invited: no leg, no ring and no callee log (no missed call); the caller is
    // told nothing, the call rings on until it ends
    invitees = withoutBlockers(invitees, me, null)
    // a quiet start rings nobody and asks no agent; who comes joins by themselves
    if (quiet) invitees = agents = []
  } else {
    if (isExternal(me)) return refuse('notAllowed', 'Start a call from a chat room you are in')
    const asked = Array.isArray(p.calleeUserIdList) ? p.calleeUserIdList : String(p.calleeUserIdList || '').split(',')
    invitees = Array.from(new Set(asked.map((id) => String(id || '').trim()).filter((id) => id && id !== me)))
    if (!invitees.length) return refuse('noCallee', 'Choose someone to call')
    const known = Array.from(find('moqui.security.UserAccount').condition('userId', 'in', invitees)
      .selectField('userId').selectField('username').list()).filter((a) => ec.user.accountOpen(a.username)).map((a) => a.userId)
    if (known.length !== invitees.length) return refuse('noCallee', 'Choose someone to call')
    // an app's call-target providers may keep the people called to the user's own (the same answer as for no such user)
    if (refusedTargets(invitees).length) return refuse('noCallee', 'Choose someone to call')
    // one who blocked the caller (plans/archive/Comms-Messaging.md §18.3 phase 11): the same answer as for no such user
    if (withoutBlockers(invitees, me, null).length !== invitees.length) return refuse('noCallee', 'Choose someone to call')
    const room = ec.service.sync().name('org.moqui.chat.ChatServices.create#Room')
      .parameters({ roomTypeEnumId: 'CrtDirect', memberUserIdList: invitees }).call()
    if (ec.message.hasError() || !room?.chatRoomId) return { reasonCode: 'failed' }
    chatRoomId = room.chatRoomId
    kind = invitees.length === 1 ? 'CskDirect' : 'CskGroup'
  }
  if (invitees.length > MAX_INVITEES) invitees = invitees.slice(0, MAX_INVITEES)
  // W8: end to end when asked, or when the room's policy says so; a browser that names its device is checked now (one
  // that does not, a form's start, names it before its media binds: register#CallDevice)
  const e2ee = truthy(p.requireE2ee) || roomRequiresE2ee(chatRoomId)
  if (e2ee && preferredNode) return refuse('unsupportedClient', 'A phone cannot start an end-to-end encrypted call')
  if (e2ee && (p.cryptoDeviceId || p.scriptTransform != null)) {
    const refusal = e2eeClientRefusal(p, me)
    if (refusal) return refusal
  }

  const nodes = liveMediaNodes().filter((n) => n.draining !== 'Y' && (!preferredNode || n.instanceId === preferredNode))
  if (!nodes.length) return refuse('mediaUnavailable', 'Calls are not available: no media server is running')

  const now = ec.user.nowTimestamp
  const session = ec.entity.makeValue(SESSION)
  session.setSequencedIdPrimary()
  session.setFields({
    chatRoomId, kindEnumId: kind, statusId: kind === 'CskDirect' ? 'CssRinging' : 'CssActive', revision: 1,
    directionEnumId: 'CdrInternal', video: p.video === false || p.video === 'false' || p.video === 'N' ? 'N' : 'Y',
    startedByUserId: me, idempotencyKey: key, startedDate: now,
    ringExpireDate: quiet ? null : new Date(nowMs() + ringSeconds() * 1000), mediaNodeId: nodes[0].instanceId, mediaGeneration: 1,
    encryptionMode: e2ee ? E2EE_MEDIA : PLAIN_MEDIA,
    // nobody is rung, so nobody answers: it goes on from its start, as a link's meeting
    quiet: quiet ? 'Y' : null, answeredDate: quiet ? now : null,
  }, true, null, null)
  session.create()
  const host = makeParticipant(session, me, 'CprHost', 'CasAdmitted')
  const myLeg = makeLeg(session, host, 'ClsAnswered')
  setTab(myLeg, tabOf(p.tab))
  if (e2ee && p.cryptoDeviceId) setLegDevice(session, myLeg, p.cryptoDeviceId)
  setLog(session.callSessionId, me, { roleEnumId: 'CurCaller', outcomeEnumId: 'CuoPlaced', logDate: now })
  for (const userId of invitees) {
    const participant = makeParticipant(session, userId, 'CprMember', 'CasInvited')
    makeLeg(session, participant, 'ClsOffered')
    setLog(session.callSessionId, userId, { roleEnumId: 'CurCallee', logDate: now })
  }
  roomEvent(session, 'started')
  ring(session, invitees, me)
  offerAgents(session, agents, me)
  tellRoom(chatRoomId)
  updatePresence([me])
  return { callSessionId: session.callSessionId, callLegId: myLeg.callLegId, call: view(session, me) }
}

/**
 * An ordinary start in a room whose call began quietly: it is a call from now on, as if it began so. Those who are in the room and not in
 * the call are rung, once in its time, the caller is in it at once, and a room that keeps transcripts keeps one from here. It goes on
 * with its host. Null where nobody only walked in, and start goes on. The call is locked and never the room's row before it, as
 * whoever ends a call holds the call and then the room (append#Event).
 */
function callQuietRoom(p, chatRoomId, me) {
  const going = roomSession(chatRoomId)
  if (going?.quiet !== 'Y') return null
  const session = lockSession(going.callSessionId)
  if (session.statusId === 'CssEnded' || session.quiet !== 'Y' || !canSee(session, me)) return null
  // start says why it does not take the place of an encrypted one
  if (!isE2ee(session) && (truthy(p.requireE2ee) || roomRequiresE2ee(chatRoomId))) return null
  const isIn = isInCall(session, me)
  const joined = isIn ? null : join({ callSessionId: session.callSessionId, tab: p.tab, cryptoDeviceId: p.cryptoDeviceId || null,
    scriptTransform: p.scriptTransform != null ? p.scriptTransform : null, deferDevice: true })
  if (joined && !joined.callLegId) return joined
  const now = ec.user.nowTimestamp
  const known = new Map(participantsOf(session.callSessionId).filter((x) => x.userId).map((x) => [x.userId, x]))
  const open = new Set(legsOf(session.callSessionId).filter((leg) => OPEN_LEG.includes(leg.statusId)).map((leg) => leg.callParticipantId))
  // not who is in it, nor one the host removed
  const absent = (userId) => userId !== me && !(known.has(userId) &&
    (open.has(known.get(userId).callParticipantId) || (known.get(userId).admissionStatusId === 'CasRevoked' && !known.get(userId).leftRoomDate)))
  const members = rows('moqui.chat.ChatRoomMember', { chatRoomId }).filter((m) => m.userId && !m.leftDate && absent(m.userId))
  const invitees = withoutBlockers(members.filter((m) => m.roleEnumId !== 'CmrAgent').map((m) => m.userId), me, null).slice(0, MAX_INVITEES)
  for (const userId of invitees) {
    makeLeg(session, known.get(userId) || makeParticipant(session, userId, 'CprMember', 'CasInvited'), 'ClsOffered')
    if (!one(USER_LOG, { callSessionId: session.callSessionId, userId })) setLog(session.callSessionId, userId, { roleEnumId: 'CurCallee', logDate: now })
  }
  session.setFields({ quiet: null, ringExpireDate: new Date(nowMs() + ringSeconds() * 1000) }, true, null, null)
  bump(session)
  session.update()
  pushState(session, 'called', { calledBy: me })
  ring(session, invitees, me)
  offerAgents(session, members.filter((m) => m.roleEnumId === 'CmrAgent').map((m) => m.userId), me)
  // in it already with another tab, they come into it with this one as into any call that goes on
  return Object.assign({ callSessionId: session.callSessionId, call: view(session, me) }, isIn ? { reasonCode: 'callActive' } : { callLegId: joined.callLegId })
}

/** Rings the invitees' tabs, and their devices by Web Push (expiring with the ring). */
/**
 * userIds less those who blocked the caller: the user fromUserId in chat, or the outside number fromNumber on their
 * Blocked list (plans/archive/Comms-Messaging.md §18.3 phase 11). A failure is logged and everyone rings.
 */
function withoutBlockers(userIds, fromUserId, fromNumber) {
  if (!userIds.length || (!fromUserId && !fromNumber)) return userIds
  try {
    const out = ec.resource.script('component://framework/service/org/moqui/chat/ChatBlocks.js').execute('blockersOf',
      { senderUserId: fromUserId || null, fromNumber: fromNumber || null, userIdList: userIds }) || {}
    const blockers = new Set(Array.from(out.userIdList || []))
    return blockers.size ? userIds.filter((userId) => !blockers.has(userId)) : userIds
  } catch (err) {
    ec.logger.warn(`Blocks not checked for a call, all rung: ${err && err.message ? err.message : err}`)
    return userIds
  }
}

function ring(session, userIds, fromUserId, fromName, fromNumber) {
  userIds = withoutBlockers(userIds, fromUserId, fromNumber)
  if (!userIds.length) return
  const from = { userId: fromUserId || null, name: fromName || userNames([fromUserId])[fromUserId] || fromUserId }
  for (const userId of userIds) {
    push([userId], { action: 'ring', callSessionId: session.callSessionId, revision: Number(session.revision || 1),
      from, video: session.video === 'Y', callKind: KIND_CODES[session.kindEnumId], chatRoomId: session.chatRoomId,
      expiresAt: ms(session.ringExpireDate), call: view(session, userId) })
  }
  // a native app gets the call too (callSessionId, chatRoomId, fromName, callerNumber, video, expiresAt), to show it as an incoming call:
  // after the commit, so a call that rolls back rings no phone (COM-UI-032), and on do not disturb only from a person on
  // the user's allowed list or as the same person's (or number's) second call within 3 minutes (plans/archive/Comms-Messaging.md
  // §7.2 rule 4); the desk and soft phones below too. In a transaction of its own: one that fails rings everyone, logged.
  let devices = userIds
  ec.message.pushErrors()
  try {
    const out = ec.service.sync().name('org.moqui.chat.ChatPushServices.filter#RingUsers').parameters({ userIdList: userIds,
      fromUserId: fromUserId || null, fromNumber: fromNumber || null, callSessionId: session.callSessionId })
      .requireNewTransaction(true).disableAuthz().call()
    if (ec.message.hasError()) ec.logger.warn(`Call ${session.callSessionId}: do not disturb not checked, all rung: ${ec.message.errorsString}`)
    else if (Array.isArray(out?.ringUserIdList)) devices = out.ringUserIdList
  } catch (err) {
    ec.logger.warn(`Call ${session.callSessionId}: do not disturb not checked, all rung: ${err && err.message ? err.message : err}`)
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
  if (devices.length) ec.service.special().name('org.moqui.ui.NotificationServices.send#WebPush').parameters({
    userIdList: devices, title: ec.l10n.localize('Call from') + ' ' + from.name, linkList: comms.links(callPath(session.callSessionId), session.chatRoomId),
    topic: 'IncomingCall', tag: 'call-' + session.callSessionId, ttlSeconds: ringSeconds(), urgency: 'high',
    callSessionId: session.callSessionId, chatRoomId: session.chatRoomId || null, fromName: from.name,
    video: session.video === 'Y', expiresAt: ms(session.ringExpireDate),
    // a phone leg's caller, sealed to the app, which names them from the phone's contacts (plans/archive/Comms-Messaging2.md §4)
    callerNumber: fromNumber || null,
  }).registerOnCommit()
  // and their desk and soft phones (V4, SipDeviceServices); a failure leaves the tabs ringing. A phone cannot take an end-to-end
  // encrypted call (W8): it is not rung.
  if (isE2ee(session) || !devices.length) return
  ec.message.pushErrors()
  try {
    ec.service.sync().name('org.moqui.call.SipDeviceServices.ring#SipDevices').parameters({ callSessionId: session.callSessionId,
      userIdList: devices, fromUserId: fromUserId || null, fromName: from.name }).disableAuthz().call()
    if (ec.message.hasError()) ec.logger.error(`Call ${session.callSessionId}: phones not rung: ${ec.message.errorsString}`)
  } catch (err) {
    ec.logger.error(`Call ${session.callSessionId}: phones not rung: ${err && err.message ? err.message : err}`)
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

/** Tells the SIP engine of the leg's node about one leg ({action: 'answer' | 'hangup'}), after the commit; logged if not. */
function sipLegControl(session, callLegId, action) {
  if (!session.mediaNodeId) return
  ec.message.pushErrors()
  try {
    ec.service.sync().name('org.moqui.call.VoiceServices.send#SipControl').parameters({
      instanceId: legNode(session, callLegId), message: { action, callSessionId: session.callSessionId, callLegId },
    }).disableAuthz().call()
    if (ec.message.hasError()) ec.logger.error(`SIP engine not told to ${action} leg ${callLegId}: ${ec.message.errorsString}`)
  } catch (err) {
    ec.logger.error(`SIP engine not told to ${action} leg ${callLegId}: ${err && err.message ? err.message : err}`)
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

/**
 * The first answer won for this participant: their other offers end (V4): the tabs' legs close, and each phone that rings
 * for them is canceled by the SIP engine.
 */
function cancelSiblingOffers(session, participant, winningLegId) {
  for (const other of rows(LEG, { callParticipantId: participant.callParticipantId, statusId: 'ClsOffered' })) {
    if (other.callLegId === winningLegId) continue
    closeLeg(other, 'ClsCanceled', 'CerCanceled')
    if (isDeviceLeg(other) || isForwardLeg(other)) sipLegControl(session, other.callLegId, 'hangup')
  }
}

/**
 * The first answer won: for an inbound phone call every other offer ends, whoever it rang (V3: a ring group's members,
 * their phones, a forwarded number), and those rung who did not answer have it as missed but seen (someone answered);
 * for other calls the winner's own other offers (cancelSiblingOffers).
 */
function cancelOffers(session, participant, winningLegId) {
  if (!(session.kindEnumId === 'CskPhone' && session.directionEnumId === 'CdrInbound')) {
    cancelSiblingOffers(session, participant, winningLegId)
    return
  }
  const others = new Set()
  for (const other of rows(LEG, { callSessionId: session.callSessionId, statusId: 'ClsOffered' })) {
    if (other.callLegId === winningLegId) continue
    closeLeg(other, 'ClsCanceled', 'CerCanceled')
    if (isDeviceLeg(other) || isForwardLeg(other)) sipLegControl(session, other.callLegId, 'hangup')
    const p = one(PARTICIPANT, { callParticipantId: other.callParticipantId })
    if (p?.userId && p.userId !== participant?.userId) others.add(p.userId)
  }
  for (const userId of others) {
    const log = one(USER_LOG, { callSessionId: session.callSessionId, userId })
    if (log && !log.outcomeEnumId) setLog(session.callSessionId, userId, { outcomeEnumId: 'CuoMissed', seenDate: ec.user.nowTimestamp })
  }
}

/** A phone that placed this call (a CltSipDevice leg the caller is in) hears the answer: its INVITE gets its 200. */
function answerCallerDevices(session) {
  for (const leg of rows(LEG, { callSessionId: session.callSessionId, legTypeEnumId: 'CltSipDevice', statusId: 'ClsAnswered' })) {
    sipLegControl(session, leg.callLegId, 'answer')
  }
}

function answer(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  const tab = tabOf(p.tab)
  const mine = participantOf(session.callSessionId, me)
  const answered = tabLegs(mine)
  if (answered.length) {
    const leg = tab ? legOfTab(session, mine, tab) : answered[0]
    // the first answer wins: another tab may join after (join#Call)
    if (!leg) return refuse('answeredElsewhere', 'You answered this call in another tab')
    return { callLegId: leg.callLegId, call: view(session, me), repeated: true }
  }
  const offered = legOfMine(session, me, ['ClsOffered'])
  if (!offered.leg) return refuse('notRinging', 'This call is not ringing for you')
  // W8: a browser that cannot take part in an encrypted call does not answer it (the ring goes on for the user's others)
  if (isE2ee(session)) {
    const refusal = e2eeClientRefusal(p, me)
    if (refusal) return refusal
  }
  const now = ec.user.nowTimestamp
  offered.leg.setFields({ statusId: 'ClsAnswered', answeredDate: now }, true, null, null)
  offered.leg.update()
  setTab(offered.leg, tab)
  if (isE2ee(session)) setLegDevice(session, offered.leg, p.cryptoDeviceId)
  offered.participant.setFields({ admissionStatusId: 'CasAdmitted', admittedDate: now }, true, null, null)
  offered.participant.update()
  setLog(session.callSessionId, me, { outcomeEnumId: 'CuoAnswered' })
  // the user's phones that ring for this call stop (V4), and for a phone call everyone else rung for it (V3)
  cancelOffers(session, offered.participant, offered.leg.callLegId)
  if (session.statusId === 'CssRinging') session.setFields({ statusId: 'CssActive', answeredDate: now }, true, null, null)
  else if (!session.answeredDate) session.set('answeredDate', now)
  bump(session)
  session.update()
  afterAnswer(session, me, offered.leg.callLegId)
  pushState(session, 'answered', { answeredBy: me, callLegId: offered.leg.callLegId })
  updatePresence([me])
  if (session.kindEnumId === 'CskPhone' && session.directionEnumId === 'CdrInbound') phoneControl(session, 'answer')
  answerCallerDevices(session)
  return { callLegId: offered.leg.callLegId, call: view(session, me) }
}

function decline(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return { call: view(session, me), repeated: true }
  const offered = legOfMine(session, me, ['ClsOffered'])
  if (!offered.leg) return refuse('notRinging', 'This call is not ringing for you')
  declineRing(session, offered.participant, offered.leg, me)
  return { call: view(session, me) }
}

/**
 * A user declined the call on one of their legs, a tab (decline) or a phone (deviceEvent): their ring ends on every leg
 * (the tabs' close, the SIP engine cancels each phone, V4) and stays declined. A direct call nobody else is rung for ends;
 * an inbound phone call nobody else is rung for goes to voicemail (V2: the SIP engine starts it, begin#Voicemail).
 */
function declineRing(session, participant, leg, userId) {
  closeLeg(leg, 'ClsDeclined', 'CerDeclined')
  cancelSiblingOffers(session, participant, leg.callLegId)
  setLog(session.callSessionId, userId, { outcomeEnumId: 'CuoDeclined' })
  const stillRinging = find(LEG).condition('callSessionId', session.callSessionId).condition('statusId', 'ClsOffered').count()
  if (session.kindEnumId === 'CskDirect' && !stillRinging) {
    endSession(session, 'CerDeclined')
    return
  }
  bump(session)
  session.update()
  pushState(session, 'declined', { declinedBy: userId })
  // V5: a transfer's target declined: the transfer decides (the target's voicemail, or back to the consult)
  if (find(TRANSFER).condition('callSessionId', session.callSessionId).condition('statusId', 'in', OPEN_TRANSFER).count() &&
    v5('CallTransfers', 'declined', { callSessionId: session.callSessionId, userId }).handled) return
  // V5: a queue agent declined its offer: the call waits on in the queue, offered to another agent on its next tick; it does
  // not go to voicemail (nor on through a handling plan it had before it was transferred to the queue)
  if (find(QUEUE_ENTRY).condition('callSessionId', session.callSessionId).condition('statusId', 'CqeWaiting').count()) {
    v5('CallQueues', 'declined', { callSessionId: session.callSessionId, userId })
    return
  }
  // V3: the call's handling plan goes on (a ring group's next member, a forward), or to voicemail
  if (session.kindEnumId === 'CskPhone' && session.directionEnumId === 'CdrInbound' && !stillRinging) {
    phoneControl(session, 'voicemail', { reason: 'declined', stepToken: routeStepToken(session.callSessionId) })
  }
}

function join(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  const tab = tabOf(p.tab)
  let participant = participantOf(session.callSessionId, me)
  const answered = tabLegs(participant)
  const mine = tab ? legOfTab(session, participant, tab) : answered[0]
  if (mine) return { callLegId: mine.callLegId, call: view(session, me), repeated: true }
  // the user is in the call already, in another tab: this one is a leg beside it
  const beside = answered.length > 0
  if (!beside && legOfMine(session, me, ['ClsOffered']).leg) return answer(p)
  if (participant && ['CasRevoked', 'CasDenied'].includes(participant.admissionStatusId) && !participant.leftRoomDate) {
    return refuse('notAllowed', 'You were removed from this call')
  }
  if (session.kindEnumId === 'CskDirect' && !participant) return refuse('notFound', 'Call not found')
  const owner = !participant && linkOwner(session) === me
  if (answeredLegCount(session.callSessionId) >= MAX_INVITEES) return refuse('callFull', 'The call is full')
  // W8: a browser joins an encrypted call with its device; the owner opening a link's meeting from a form (deferDevice)
  // names it before the media binds, as the starter of a call from a form does
  const deferred = p.deferDevice === true && !p.cryptoDeviceId && p.scriptTransform == null
  if (isE2ee(session) && !deferred) {
    const refusal = e2eeClientRefusal(p, me)
    if (refusal) return refusal
  }
  if (beside && !roomForTab(session, participant)) {
    return refuse('tooManyTabs', 'You are in this call in four tabs already: leave it in one of them first')
  }
  const now = ec.user.nowTimestamp
  if (participant) {
    participant.setFields({ admissionStatusId: 'CasAdmitted', admittedDate: participant.admittedDate || now,
      revokedDate: null, leftRoomDate: null }, true, null, null)
    participant.update()
  } else {
    participant = makeParticipant(session, me, owner ? 'CprHost' : 'CprMember', 'CasAdmitted')
  }
  // three pages are no direct path: the call stays on the media server, as after a third person
  if (beside && directPath(session, legsOf(session.callSessionId), participantsOf(session.callSessionId))) session.set('relayedDate', now)
  const leg = makeLeg(session, participant, 'ClsAnswered')
  setTab(leg, tab)
  if (isE2ee(session) && !deferred) setLegDevice(session, leg, p.cryptoDeviceId)
  // one more tab of somebody who is in it answers nothing
  if (!beside) setLog(session.callSessionId, me, Object.assign({ outcomeEnumId: 'CuoAnswered' },
    one(USER_LOG, { callSessionId: session.callSessionId, userId: me }) ? {} : { roleEnumId: 'CurCallee', logDate: now }))
  if (!beside && session.statusId === 'CssRinging') session.setFields({ statusId: 'CssActive', answeredDate: now }, true, null, null)
  bump(session)
  session.update()
  pushState(session, 'joined', { joinedBy: me })
  updatePresence([me])
  return { callLegId: leg.callLegId, call: view(session, me) }
}

function leave(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return { call: view(session, me), repeated: true }
  // one of the user's screen legs (the page's Stop, the socket's leave of it): the share ends, the call goes on
  const screen = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  if (screen && isScreenLeg(screen) && screen.callSessionId === session.callSessionId) {
    if (screen.statusId !== 'ClsAnswered') return { call: view(session, me), repeated: true }
    if (one(PARTICIPANT, { callParticipantId: screen.callParticipantId })?.userId !== me) return refuse('notFound', 'Call not found')
    return leaveLeg(session, screen, 'CerHangup', me)
  }
  // the leg named (one of the user's, as two are while a move to another device goes on), else their newest
  const leg = answeredLegOfMine(session, me, p.callLegId || null)
  if (!leg) {
    // one of theirs that has left already: the page says it on its socket and by a request
    const gone = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
    if (p.callLegId && !(gone?.callSessionId === session.callSessionId && one(PARTICIPANT, { callParticipantId: gone.callParticipantId })?.userId === me)) {
      return refuse('notFound', 'Call not found')
    }
    return { call: view(session, me), repeated: true }
  }
  // left for a page that was lost, by the generation of its connection: a page that joined the leg since stays in the call
  if (p.generation && find(CONNECTION).condition('callLegId', leg.callLegId).condition('generation', '>', Number(p.generation)).count() > 0) {
    return { call: view(session, me), reasonCode: 'cameBack' }
  }
  return leaveLeg(session, leg, 'CerHangup', me)
}

/**
 * A leg leaves; the call ends with its last leg, or a ringing direct call when its caller hangs up. A direct call goes on
 * while the one who left has another leg in it (another tab, join#Call; a move to another device that did not connect, move#Call),
 * and so does the ring of who calls.
 */
function leaveLeg(session, leg, reason, userId) {
  closeLeg(leg, 'ClsLeft', reason)
  mediaControl(session, { action: 'closeLeg', callLegId: leg.callLegId })
  if (isScreenLeg(leg)) {
    // the share ends (its Stop, the phone's capture stopped, its connection lost); the call goes on
    bump(session)
    session.update()
    pushState(session, 'screenEnded', { callLegId: leg.callLegId, screenOfLegId: leg.screenOfLegId || null })
    return { call: view(session, userId) }
  }
  if (isBrowserLeg(leg)) {
    // the presenter's call tab left (its End, a host's removal, its socket lost): its session ends, after the commit
    // so the presenter's rows see this leg gone; the call goes on
    stageRules.leave(session, leg.callLegId)
    bump(session)
    session.update()
    pushState(session, 'presenterLeft', { callLegId: leg.callLegId })
    ec.service.special().name('org.moqui.agent.PresenterServices.legLeft#Presenter')
      .parameters({ callLegId: leg.callLegId, reason }).registerOnCommit()
    return { call: view(session, userId) }
  }
  const remaining = answeredLegCount(session.callSessionId)
  // a leg of the same person that is in the call: one whose media connected or that a socket holds, not a move to
  // another device that never bound (move#Call)
  const stillIn = rows(LEG, { callParticipantId: leg.callParticipantId, statusId: 'ClsAnswered' })
    .filter((other) => !isScreenLeg(other)).some((other) => !!other.joinedDate || !!other.heldDate || rows(CONNECTION, { callLegId: other.callLegId, statusId: 'CcsActive' }).length > 0)
  if (session.statusId === 'CssRinging' && !stillIn) {
    endSession(session, 'CerCanceled')
  } else if ((session.kindEnumId === 'CskDirect' && !stillIn) || (remaining === 0 && !farEndWaits(session.callSessionId)) ||
    (session.kindEnumId === 'CskPhone' && phoneCallOver(session))) {
    endSession(session, remaining === 0 && !['CskDirect', 'CskPhone'].includes(session.kindEnumId) ? 'CerEmpty' : reason)
  } else {
    bump(session)
    session.update()
    pushState(session, 'left', { leftBy: userId || null })
    updatePresence([userId])
  }
  return { call: view(session, userId) }
}

function end(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return { call: view(session, me), repeated: true }
  const participant = participantOf(session.callSessionId, me)
  const host = participant?.roleEnumId === 'CprHost'
  if (!host && session.kindEnumId !== 'CskDirect') return refuse('notAllowed', 'Only the host ends the call for everyone')
  if (!participant) return refuse('notFound', 'Call not found')
  endSession(session, session.statusId === 'CssRinging' ? 'CerCanceled' : 'CerHangup')
  return { call: view(session, me) }
}

/**
 * move#Call, "Move to this device" (plans/archive/Comms-Messaging.md §8.3 item 6): the user, in the call on another device or
 * tab, takes it to this one. A new browser leg of the same participant joins the call, answered, and names the leg it
 * moves from (fromLegId, else the newest of theirs); that leg, and no other of the user's, leaves only once the new one's media
 * is connected (note#MediaEvent connected, finishMove), so the others hear no gap. An encrypted call is taken only by a browser that can take part, as
 * for join#Call; the new leg gets its own key index, and the roster's change rotates the keys. A call on the direct path
 * stays there (directPath allows the new leg beside the one it moves from): the new leg binds direct, the other page
 * connects to it while its connection to the old leg goes on, and the new leg's `connected` peer frame is its media event.
 */
function move(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  const participant = participantOf(session.callSessionId, me)
  const answered = tabLegs(participant)
  const tab = tabOf(p.tab)
  const isPending = (other) => other.movedFromLegId && !other.joinedDate
  const from = answered.find((other) => !isPending(other) && (!p.fromLegId || other.callLegId === p.fromLegId))
  // one move of a leg at a time: one that has not connected yet is replaced by this one, and moves from the user's real leg
  const pending = answered.filter((other) => isPending(other) && (other.movedFromLegId === from?.callLegId || (tab && other.tabId === tab)))
  if (!from) return refuse('notInCall', 'You are not in this call: join it instead')
  if (isE2ee(session)) {
    const refusal = e2eeClientRefusal(p, me)
    if (refusal) return refusal
  }
  for (const other of pending) {
    closeLeg(other, 'ClsLeft', 'CerCanceled')
    mediaControl(session, { action: 'closeLeg', callLegId: other.callLegId })
  }
  const leg = makeLeg(session, participant, 'ClsAnswered')
  leg.set('movedFromLegId', from.callLegId)
  leg.update()
  setTab(leg, tab)
  if (isE2ee(session)) setLegDevice(session, leg, p.cryptoDeviceId)
  bump(session)
  session.update()
  pushState(session, 'moving', { callLegId: leg.callLegId, fromLegId: from.callLegId })
  return { callLegId: leg.callLegId, movedFromLegId: from.callLegId, call: view(session, me) }
}

/**
 * The native screen share's leg (plans/archive/Comms-Whiteboard.md §3.6, plans/archive/MM-Spike.md): a second answered leg of the
 * caller's own participant (CltScreen) that publishes only the screen. The caller's page relays its rtc frames on its own
 * socket (bind#Connection checks the leg is the socket user's), and asks for the stage with it. One at a time: an older
 * one closes. Not in an end-to-end encrypted call until the app has SFrame (bindLeg refuses it there too).
 */
function addScreenLeg(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  // an encrypted call's screen leg is sealed by the app with SFrame under its own key, which the page makes and sends
  const sealed = isE2ee(session)
  if (sealed && !truthy(p.sframe)) {
    return refuse('e2eeScreen', 'Sharing the phone screen in an end-to-end encrypted call needs a newer app')
  }
  const participant = participantOf(session.callSessionId, me)
  const answered = participant && participant.admissionStatusId === 'CasAdmitted'
    ? rows(LEG, { callParticipantId: participant.callParticipantId, statusId: 'ClsAnswered' }) : []
  // the page's own leg (named, else the newest), whose share this is: on the media server, with a connection now
  const pages = newestFirst(answered.filter((leg) => leg.legTypeEnumId === 'CltWeb' && !leg.heldDate))
  const page = p.callLegId ? pages.find((leg) => leg.callLegId === p.callLegId) : pages[0]
  if (!page) return refuse('notInCall', 'Join the call before sharing your screen')
  if (!rows(CONNECTION, { callLegId: page.callLegId, statusId: 'CcsActive' }).length) {
    return refuse('notConnected', 'Connect to the call before sharing your screen')
  }
  if (sealed && !page.cryptoDeviceId) {
    return refuse('noCryptoDevice', 'This call is end-to-end encrypted, and this page has not named its encryption device')
  }
  if (directPath(session, legsOf(session.callSessionId), participantsOf(session.callSessionId))) {
    return refuse('notRelayed', 'The call moves to the media server before you share your screen')
  }
  for (const old of answered.filter(isScreenLeg)) {
    closeLeg(old, 'ClsLeft', 'CerCanceled')
    mediaControl(session, { action: 'closeLeg', callLegId: old.callLegId })
  }
  const leg = makeLeg(session, participant, 'ClsAnswered', 'CltScreen')
  leg.set('screenOfLegId', page.callLegId)
  leg.update()
  // the page's device holds its keys: the roster names it for the screen leg too, with a key index of the leg's own
  if (sealed) setLegDevice(session, leg, page.cryptoDeviceId)
  bump(session)
  session.update()
  pushState(session, 'screenLeg', { callLegId: leg.callLegId, screenOfLegId: page.callLegId })
  return { callLegId: leg.callLegId, screenOfLegId: page.callLegId, call: view(session, me) }
}

/**
 * The media of a leg that moves the call (move#Call) connected: the leg it moves from leaves, its page hears legMoved (and the
 * media node's ended), and the call goes on with the new one. The user's other tabs stay in it.
 */
function finishMove(callLegId) {
  const first = one(LEG, { callLegId })
  const session = first ? lockSession(first.callSessionId) : null
  if (!session || session.statusId === 'CssEnded') return
  const leg = one(LEG, { callLegId })
  if (leg.statusId !== 'ClsAnswered') return
  const others = rows(LEG, { callParticipantId: leg.callParticipantId, statusId: 'ClsAnswered' })
    .filter((other) => other.callLegId === leg.movedFromLegId && isTabLeg(other))
  if (!others.length) return
  for (const other of others) {
    closeLeg(other, 'ClsLeft', 'CerMoved')
    mediaControl(session, { action: 'closeLeg', callLegId: other.callLegId })
  }
  bump(session)
  session.update()
  pushState(session, 'legMoved', { callLegId: leg.callLegId, fromLegIds: others.map((other) => other.callLegId) })
}

/**
 * hold#OwnLeg, call waiting (plans/archive/Comms-Messaging.md §8.3 item 7): the user puts their own leg in a call on hold to
 * answer another, or takes it off (binding the leg again does that too). The leg stays in the call while its page's
 * socket is open, and for half an hour (HELD_KEEP_MS) without one; everyone in the call is told (held, resumed).
 */
function holdOwn(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  const leg = answeredLegOfMine(session, me, p.callLegId || null)
  if (!leg) return refuse('notFound', 'Call not found')
  const held = truthy(p.held)
  if (!!leg.heldDate === held) return { callLegId: leg.callLegId, call: view(session, me), repeated: true }
  leg.set('heldDate', held ? ec.user.nowTimestamp : null)
  leg.update()
  // a page on hold sends no media: its screen share ends
  if (held) endScreenLegsOf(session.callSessionId, leg.callLegId)
  bump(session)
  session.update()
  pushState(session, held ? 'held' : 'resumed', { callLegId: leg.callLegId })
  return { callLegId: leg.callLegId, call: view(session, me) }
}

function bind(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  const participant = leg ? one(PARTICIPANT, { callParticipantId: leg.callParticipantId }) : null
  if (!leg || leg.callSessionId !== session.callSessionId || participant?.userId !== me) {
    return refuse('notFound', 'Call not found')
  }
  // the direct path: the socket only carries the two pages' signaling to each other, through the call's media node
  const direct = truthy(p.direct)
  if (direct && (leg.legTypeEnumId !== 'CltWeb' || !directPath(session, legsOf(session.callSessionId), participantsOf(session.callSessionId)))) {
    return refuse('notDirect', 'This call goes through the media server')
  }
  // a browser leg of a call on the direct path that joins the media server moves the call there for good: the other
  // page's view flips and it follows, whatever this page's reason (a timeout, a reload, another device, an older page)
  const moving = !direct && leg.legTypeEnumId === 'CltWeb' && !session.relayedDate &&
    directPath(session, legsOf(session.callSessionId), participantsOf(session.callSessionId))
  const bound = bindLeg(session, leg, participant, p.signalingNodeId, me, direct)
  if (bound.reasonCode) return bound
  if (direct) bound.direct = true
  // a leg on hold (call waiting, hold#OwnLeg) whose page joins its media again is back in the call
  if (leg.heldDate && leg.legTypeEnumId === 'CltWeb') {
    leg.set('heldDate', null)
    leg.update()
    bump(session)
    session.update()
    pushState(session, 'resumed', { callLegId: leg.callLegId })
    bound.call = view(session, me)
  }
  if (moving) {
    session.set('relayedDate', ec.user.nowTimestamp)
    bump(session)
    session.update()
    pushState(session, 'relayed', { callLegId: leg.callLegId })
    bound.call = view(session, me)
  }
  return bound
}

/**
 * The node a leg's media goes to as it binds (W7): with media-server@cascade-enabled the node of its signaling socket, when that is
 * a live media node not draining, and the leg was not sent back to the call's node (its relay link refused); else the
 * call's.
 */
function bindNode(session, leg, signalingNodeId) {
  if (!cascadeOn() || !signalingNodeId || signalingNodeId === session.mediaNodeId || leg.mediaNodePinned === 'Y') {
    return session.mediaNodeId
  }
  // a call whose media is on the edge node does not cascade (plans/archive/Edge-Node.md §5.4): the edge link carries no relay
  // link between media nodes, so every leg's media stays on the edge node
  const callNode = session.mediaNodeId ? one(MEDIA_NODE, { instanceId: session.mediaNodeId }) : null
  if (callNode && callNode.edgeLinked === 'Y') return session.mediaNodeId
  const live = liveMediaNodes().some((n) => n.instanceId === signalingNodeId && n.draining !== 'Y')
  return live ? signalingNodeId : session.mediaNodeId
}

/**
 * Binds a socket to an admitted leg that is in the call: the leg's next generation, the older connection fenced. A
 * `direct` leg's signaling goes through the call's media node, where the other page's does too.
 */
function bindLeg(session, leg, participant, signalingNodeId, forUserId, direct) {
  if (participant.admissionStatusId !== 'CasAdmitted') return refuse('notAdmitted', 'You are not in this call yet')
  if (leg.statusId !== 'ClsAnswered') return refuse('legClosed', 'You are not in this call')
  // W8: a browser's leg in an encrypted call has named its crypto device; no other leg (a guest's, a phone's) has media in it
  if (isE2ee(session) && (!['CltWeb', 'CltScreen'].includes(leg.legTypeEnumId) || !leg.cryptoDeviceId)) {
    return refuse('noCryptoDevice', 'This call is end-to-end encrypted, and this browser has not named its encryption device')
  }
  const node = direct ? session.mediaNodeId : bindNode(session, leg, signalingNodeId)
  if (leg.mediaNodeId !== node) {
    leg.set('mediaNodeId', node)
    leg.update()
  }
  const now = ec.user.nowTimestamp
  const latest = find(CONNECTION).condition('callLegId', leg.callLegId).orderBy('-generation').limit(1).list()
  let generation = Number(latest.length ? latest[0].generation || 0 : 0)
  let replaced = false
  for (const conn of rows(CONNECTION, { callLegId: leg.callLegId, statusId: 'CcsActive' })) {
    conn.setFields({ statusId: 'CcsReplaced', closedDate: now }, true, null, null)
    conn.update()
    replaced = true
  }
  // the old page's screen share went with it (its release finds its connection replaced): the stage is free again
  if (replaced && stageRules.rebound(session, leg.callLegId)) {
    const published = bump(session)
    session.update()
    if (!published) publishStage(session)
  }
  generation += 1
  const conn = ec.entity.makeValue(CONNECTION)
  conn.setSequencedIdPrimary()
  conn.setFields({
    callLegId: leg.callLegId, generation, signalingNodeId: signalingNodeId || null, connectedDate: now,
    lastHeartbeatDate: now, statusId: 'CcsActive',
  }, true, null, null)
  conn.create()
  guardedJoined(session)
  recordingChange(session.callSessionId, 'legBound', leg.callLegId)
  // the presenter's call tab connected again: it presents again once this commits (plans/archive/Assist-Presenter.md §2.4)
  if (replaced && isBrowserLeg(leg)) {
    ec.service.special().name('org.moqui.agent.PresenterServices.rebound#Presenter')
      .parameters({ callLegId: leg.callLegId }).registerOnCommit()
  }
  // W8: a new connection of a leg (a reconnect, a reload) is a new key generation: everyone hears the roster and rotates
  if (isE2ee(session)) {
    bump(session)
    session.update()
    pushState(session, 'rekey', { callLegId: leg.callLegId })
  }
  return {
    isHost: participant.roleEnumId === 'CprHost',
    screenLeg: isScreenLeg(leg), screenOfLegId: isScreenLeg(leg) ? leg.screenOfLegId || null : null,
    // the presenter's call tab: offered no tracks, its video the screen from its first packet (plans/archive/Assist-Presenter.md §2.4)
    publishOnly: isBrowserLeg(leg),
    // a member's page may follow and send follow frames; so does the presenter's call tab, for its content tab's screens
    memberScreen: !!forUserId && (leg.legTypeEnumId === 'CltWeb' || isBrowserLeg(leg)) && participant.identityKindEnumId === 'CikLocal',
    ...stageInfo(session),
    callConnectionId: conn.callConnectionId, generation, mediaNodeId: node, originNodeId: session.mediaNodeId,
    callLegId: leg.callLegId, call: forUserId ? view(session, forUserId) : null,
  }
}

function heartbeat(p) {
  const list = Array.isArray(p.connectionList) ? p.connectionList : []
  if (!list.length) return { updatedCount: 0 }
  const wanted = new Map(list.map((c) => [String(c.callLegId) + ':' + Number(c.generation), true]))
  const legIds = Array.from(new Set(list.map((c) => String(c.callLegId))))
  const now = ec.user.nowTimestamp
  let updatedCount = 0
  for (const conn of find(CONNECTION).condition('callLegId', 'in', legIds).condition('statusId', 'CcsActive').list()) {
    if (!wanted.has(conn.callLegId + ':' + Number(conn.generation))) continue
    conn.set('lastHeartbeatDate', now)
    conn.update()
    updatedCount++
  }
  return { updatedCount }
}

function release(p) {
  const conn = find(CONNECTION).condition('callLegId', p.callLegId).condition('generation', Number(p.generation || 0)).one()
  if (!conn) return { released: false }
  const leg = one(LEG, {callLegId:p.callLegId})
  const session = leg && lockSession(leg.callSessionId)
  const current = session && one(CONNECTION, {callConnectionId:conn.callConnectionId})
  if (!current || current.statusId !== 'CcsActive') return { released: false }
  if (stageRules.leave(session,p.callLegId)) {
    const published = bump(session)
    session.update()
    if (!published) publishStage(session)
  }
  conn.setFields({ statusId: 'CcsClosed', closedDate: ec.user.nowTimestamp }, true, null, null)
  conn.update()
  return { released: true }
}

/**
 * Whether the caller may act for this call's media: anyone but the edge link's delegate user (plans/archive/Edge-Node.md §5.4),
 * which may only for a call whose media (the leg's node, else the call's) is on this node's edge node.
 */
function edgeCallerAllowed(session, leg) {
  if (ec.user.username !== '_edge_') return true
  const nodeId = (leg && leg.mediaNodeId) || (session && session.mediaNodeId)
  const node = nodeId ? one(MEDIA_NODE, { instanceId: nodeId }) : null
  return !!node && node.edgeLinked === 'Y'
}

/**
 * For the engine services of the other modules (Voice.js, Voicemail.js, SipDevices.js, Ivr.js, CallQueues.js,
 * CallTransfers.js; plans/archive/Edge-Node.md §5.4 "Voice (SIP)", E8): whether the caller may act for a call (callSessionId, or
 * a leg's, callLegId) or as a node (instanceId): anyone but the edge link's delegate user, which may only for a call
 * whose media is on this node's edge node, or as that node.
 */
function edgeAllowed(p) {
  if (ec.user.username !== '_edge_') return { allowed: true }
  if (p.instanceId) {
    const node = one(MEDIA_NODE, { instanceId: p.instanceId })
    return { allowed: !!node && node.edgeLinked === 'Y' }
  }
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  const callSessionId = p.callSessionId || leg?.callSessionId
  const session = callSessionId ? one(SESSION, { callSessionId }) : null
  if (!session || (leg && leg.callSessionId !== session.callSessionId)) return { allowed: false }
  return { allowed: edgeCallerAllowed(session, leg) }
}

function mediaEvent(p) {
  const leg = one(LEG, { callLegId: p.callLegId })
  if (!leg) return {}
  if (!edgeCallerAllowed(one(SESSION, { callSessionId: leg.callSessionId }), leg)) {
    return refuse('notAllowed', 'The edge node notes media events only of calls whose media is on it')
  }
  const conn = find(CONNECTION).condition('callLegId', p.callLegId).condition('generation', Number(p.generation || 0)).one()
  if (!conn || conn.statusId !== 'CcsActive') return {}
  if (p.event === 'connected' && !leg.joinedDate) {
    leg.set('joinedDate', ec.user.nowTimestamp)
    leg.update()
    // a leg that moves the call to another device (move#Call): the user's leg it moves from leaves now
    if (leg.movedFromLegId && leg.statusId === 'ClsAnswered') finishMove(leg.callLegId)
  } else if (p.event === 'relayRefused') {
    // the call's node refused its leg node's relay link, or the link never connected (W7): the leg's media goes to the
    // call's node when it reconnects
    const session = one(SESSION, { callSessionId: leg.callSessionId })
    leg.setFields({ mediaNodeId: session ? session.mediaNodeId : null, mediaNodePinned: 'Y' }, true, null, null)
    leg.update()
  } else if (p.event === 'quality' && p.quality) {
    leg.set('qualityJson', JSON.stringify(p.quality).slice(0, 4000))
    leg.update()
  }
  return {}
}

/** Each item on its own: one that fails is logged by name and the rest go on. */
function eachSafely(label, items) {
  let done = 0
  for (const item of items) {
    ec.message.pushErrors()
    try {
      const out = ec.service.sync().name('org.moqui.call.CallServices.expire#Item')
        .parameters(Object.assign({ itemKind: label }, item)).requireNewTransaction(true).disableAuthz().call()
      if (ec.message.hasError()) {
        ec.logger.error(`Call cleanup ${label} ${JSON.stringify(item)} failed: ${ec.message.errorsString}`)
      } else if (out?.done) {
        done++
      }
    } catch (err) {
      ec.logger.error(`Call cleanup ${label} ${JSON.stringify(item)} failed: ${err && err.message ? err.message : err}`)
    } finally {
      ec.message.clearErrors()
      ec.message.popErrors()
    }
  }
  return done
}

function expire() {
  const now = nowMs()
  const ringing = Array.from(find(SESSION).condition('statusId', 'CssRinging')
    .condition('ringExpireDate', '<', new Date(now)).selectField('callSessionId').limit(500).list())
    .map((s) => ({ callSessionId: s.callSessionId }))
  const offered = Array.from(find(LEG).condition('statusId', 'ClsOffered')
    .condition('offeredDate', '<', new Date(now - ringSeconds() * 1000)).selectField('callLegId').limit(500).list())
    .map((l) => ({ callLegId: l.callLegId }))
  const staleSince = new Date(now - HEARTBEAT_STALE_MS)
  const closedSince = new Date(now - RECONNECT_GRACE_MS)
  const answered = Array.from(find(LEG).condition('statusId', 'ClsAnswered').selectField('callLegId')
    .selectField('answeredDate').selectField('legTypeEnumId').selectField('heldDate').limit(2000).list())
    // a phone's leg has no socket here: the SIP engine reports its end; an agent's leg ends with its media (leave#AgentLeg)
    .filter((leg) => !['CltPstn', 'CltSipDevice', 'CltAgent'].includes(leg.legTypeEnumId))
  const lost = []
  for (const leg of answered) {
    const conns = rows(CONNECTION, { callLegId: leg.callLegId })
    const active = conns.find((c) => c.statusId === 'CcsActive')
    // a leg on hold is kept without its socket for a while (call waiting)
    if (leg.heldDate && ms(leg.heldDate) > now - HELD_KEEP_MS) continue
    if (active) {
      if (ms(active.lastHeartbeatDate) < staleSince.getTime()) lost.push({ callLegId: leg.callLegId })
    } else if (conns.length) {
      const last = Math.max(...conns.map((c) => ms(c.closedDate) || 0))
      if (last < closedSince.getTime()) lost.push({ callLegId: leg.callLegId })
    } else if ((ms(leg.answeredDate) || 0) < now - NEVER_CONNECTED_MS) {
      lost.push({ callLegId: leg.callLegId })
    }
  }
  const liveNodes = new Set(liveMediaNodes().map((n) => n.instanceId))
  const orphaned = Array.from(find(SESSION).condition('statusId', '!=', 'CssEnded').selectField('callSessionId')
    .selectField('mediaNodeId').limit(2000).list()).filter((s) => s.mediaNodeId && !liveNodes.has(s.mediaNodeId))
    .map((s) => ({ callSessionId: s.callSessionId }))
  // W7: a leg whose media is on another node than the call's (a leg node) that stopped leaves; the call goes on
  const orphanedCalls = new Set(orphaned.map((s) => s.callSessionId))
  // the live nodes are left out in the query, so the limit is spent only on legs whose node stopped
  let edgeFind = find(LEG).condition('statusId', 'in', OPEN_LEG).condition('mediaNodeId', '!=', null)
  if (liveNodes.size) edgeFind = edgeFind.condition('mediaNodeId', 'not-in', Array.from(liveNodes))
  const edgeLost = Array.from(edgeFind
    .selectField('callLegId').selectField('callSessionId').selectField('mediaNodeId').limit(2000).list())
    .filter((leg) => !liveNodes.has(leg.mediaNodeId) && !orphanedCalls.has(leg.callSessionId))
    .map((leg) => ({ callLegId: leg.callLegId }))
  // a meeting nobody is in or waiting for, a while after it started (a link opened and left)
  const startedBefore = new Date(now - NEVER_CONNECTED_MS)
  const empty = Array.from(find(SESSION).condition('statusId', 'CssActive').condition('kindEnumId', 'CskMeeting')
    .condition('startedDate', '<', startedBefore).selectField('callSessionId').limit(500).list())
    .filter((s) => find(LEG).condition('callSessionId', s.callSessionId).condition('statusId', 'in', OPEN_LEG).count() === 0)
    .map((s) => ({ callSessionId: s.callSessionId }))
  const expiredGuests = Array.from(find(GUEST).condition('revokedDate', null).condition('credentialExpireDate', '<', new Date(now))
    .selectField('callGuestId').limit(500).list()).map((g) => ({ callGuestId: g.callGuestId }))
  return {
    endedCount: eachSafely('ringing', ringing) + eachSafely('mediaNodeLost', orphaned) + eachSafely('empty', empty),
    legCount: eachSafely('offered', offered) + eachSafely('connectionLost', lost) + eachSafely('guestExpired', expiredGuests) +
      eachSafely('edgeLost', edgeLost),
  }
}

/** One cleanup item, in its own transaction. */
function expireItem(p) {
  if (p.itemKind === 'guestExpired') {
    const guest = one(GUEST, { callGuestId: p.callGuestId })
    if (!guest || guest.revokedDate) return { done: false }
    revokeGuest(guest, 'CerHangup')
    return { done: true }
  }
  if (p.itemKind === 'empty') {
    const session = lockSession(p.callSessionId)
    if (!session || session.statusId === 'CssEnded') return { done: false }
    if (find(LEG).condition('callSessionId', session.callSessionId).condition('statusId', 'in', OPEN_LEG).count() > 0) return { done: false }
    endSession(session, 'CerEmpty')
    return { done: true }
  }
  if (p.itemKind === 'ringing' || p.itemKind === 'mediaNodeLost') {
    const session = lockSession(p.callSessionId)
    if (!session || session.statusId === 'CssEnded') return { done: false }
    if (p.itemKind === 'ringing' && session.statusId !== 'CssRinging') return { done: false }
    endSession(session, p.itemKind === 'ringing' ? 'CerNoAnswer' : 'CerMediaNodeLost')
    return { done: true }
  }
  const leg = one(LEG, { callLegId: p.callLegId })
  if (!leg) return { done: false }
  const session = lockSession(leg.callSessionId)
  const current = one(LEG, { callLegId: p.callLegId })
  if (!session || session.statusId === 'CssEnded') return { done: false }
  const participant = one(PARTICIPANT, { callParticipantId: current.callParticipantId })
  if (p.itemKind === 'offered' && current.statusId === 'ClsOffered') {
    // a phone call that rings longer than calls@ring-seconds before voicemail (its box's rings, V2) keeps ringing until then
    if (session.statusId === 'CssRinging' && (ms(session.ringExpireDate) || 0) > nowMs()) return { done: false }
    closeLeg(current, 'ClsTimedOut', 'CerNoAnswer')
    if (isDeviceLeg(current)) sipLegControl(session, current.callLegId, 'hangup')
    if (participant?.userId) {
      const log = one(USER_LOG, { callSessionId: session.callSessionId, userId: participant.userId })
      if (log && !log.outcomeEnumId) setLog(session.callSessionId, participant.userId, { outcomeEnumId: 'CuoMissed' })
      ec.service.sync().name('org.moqui.call.CallServices.publish#MissedCounts')
        .parameter('userIdList', [participant.userId]).disableAuthz().call()
    }
    bump(session)
    session.update()
    pushState(session, 'timedOut')
    return { done: true }
  }
  if (p.itemKind === 'connectionLost' && current.statusId === 'ClsAnswered') {
    if (current.heldDate && ms(current.heldDate) > nowMs() - HELD_KEEP_MS) return { done: false }
    leaveLeg(session, current, 'CerConnectionLost', participant?.userId || null)
    return { done: true }
  }
  if (p.itemKind === 'edgeLost' && OPEN_LEG.includes(current.statusId) && current.mediaNodeId &&
    current.mediaNodeId !== session.mediaNodeId && !liveMediaNodes().some((n) => n.instanceId === current.mediaNodeId)) {
    if (current.statusId === 'ClsOffered') {
      closeLeg(current, 'ClsFailed', 'CerMediaNodeLost')
      bump(session)
      session.update()
      pushState(session, 'left')
    } else {
      leaveLeg(session, current, 'CerMediaNodeLost', participant?.userId || null)
    }
    return { done: true }
  }
  return { done: false }
}

function get(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? one(SESSION, { callSessionId: p.callSessionId }) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  return { call: view(session, me) }
}

/**
 * Of the rooms chatRoomIds, those the user is a member of or has a call in, the only ones mayJoinRoomCall can say yes to (the
 * owner of a link of a room is a member, or its meeting is the room's no more: detachRoom). It reads the user's own rows and
 * nothing of a room or a call that is not theirs, so the time of the answer tells nothing of one either.
 */
function partOfRooms(userId, chatRoomIds) {
  const members = Array.from(find('moqui.chat.ChatRoomMember').condition('userId', userId).condition('chatRoomId', 'in', chatRoomIds)
    .selectField('chatRoomId').selectField('leftDate').list())
  const part = new Set(members.filter((member) => !member.leftDate).map((member) => member.chatRoomId))
  // who left a direct room is a member of it still
  const left = members.filter((member) => member.leftDate).map((member) => member.chatRoomId)
  if (left.length) {
    for (const room of find('moqui.chat.ChatRoom').condition('chatRoomId', 'in', left).condition('roomTypeEnumId', 'CrtDirect')
      .selectField('chatRoomId').list()) part.add(room.chatRoomId)
  }
  // someone added to a room's call by hand is no member of the room
  const calls = Array.from(find(PARTICIPANT).condition('userId', userId).condition('admissionStatusId', '!=', 'CasRevoked')
    .selectField('callSessionId').selectField('callParticipantId').orderBy('-lastUpdatedStamp,-callParticipantId').limit(100).list())
    .map((participant) => participant.callSessionId)
  if (calls.length) {
    for (const session of find(SESSION).condition('callSessionId', 'in', calls).condition('chatRoomId', 'in', chatRoomIds)
      .condition('statusId', '!=', 'CssEnded').selectField('chatRoomId').list()) part.add(session.chatRoomId)
  }
  return chatRoomIds.filter((id) => part.has(id))
}

/**
 * get#RoomCalls: of the rooms named, those whose call the user may join, each with the call going on in it (or null) and how
 * many are in it. Any other room is left out, as one there is none of: no answer says which it was.
 */
function roomCalls(p) {
  const me = currentUser()
  const given = p.chatRoomIdList == null ? [] : Array.isArray(p.chatRoomIdList) ? p.chatRoomIdList : String(p.chatRoomIdList).split(',')
  const ids = Array.from(new Set(given.map((id) => String(id == null ? '' : id).trim()).filter((id) => id)))
  if (ids.length > MAX_ROOM_CALLS) return refuse('tooManyRooms', 'Ask for the calls of at most 100 rooms at once')
  if (!me || !ids.length) return { roomCallList: [] }
  const known = partOfRooms(me, ids)
  const going = Object.fromEntries(Object.entries(roomSessions(known)).map(([id, list]) => [id, list[0]]))
  const mine = known.filter((id) => mayJoinRoomCall(going[id] || null, id, me))
  const counts = inCounts(mine.filter((id) => going[id]).map((id) => going[id].callSessionId))
  return { roomCallList: mine.map((chatRoomId) => {
    const session = going[chatRoomId]
    return session ? { chatRoomId, callSessionId: session.callSessionId, inCount: counts[session.callSessionId],
      startedDate: ms(session.startedDate), isE2ee: isE2ee(session) }
      : { chatRoomId, callSessionId: null, inCount: 0, startedDate: null, isE2ee: roomRequiresE2ee(chatRoomId) }
  }) }
}

/**
 * send#RoomCall: the room's call as it is now, to the members who may join it, on chatUser:<userId>: {type: 'roomCall',
 * chatRoomId, callSessionId (null when none goes on), inCount}. The rule is mayJoinRoomCall's, asked for all of them at
 * once: not one the host removed, nor an external user in a room of a record; and as with the room's events, not one who
 * has the room out of sight (Spam & blocked). It names nobody.
 */
function sendRoomCall(p) {
  const room = p.chatRoomId ? one('moqui.chat.ChatRoom', { chatRoomId: p.chatRoomId }) : null
  if (!room) return { userIdList: [] }
  const isDirect = room.roomTypeEnumId === 'CrtDirect'
  const session = roomSession(room.chatRoomId)
  let userIds = rows('moqui.chat.ChatRoomMember', { chatRoomId: room.chatRoomId })
    .filter((member) => member.userId && (isDirect || !member.leftDate) && !member.filterEnumId).map((member) => member.userId)
  if (session) {
    const participants = participantsOf(session.callSessionId).filter((x) => x.userId)
    const removed = new Set(participants.filter((x) => x.admissionStatusId === 'CasRevoked' && !x.leftRoomDate).map((x) => x.userId))
    const inIt = new Set(participants.map((x) => x.userId))
    const membersJoin = !room.archivedDate && !['CskDirect', 'CskPhone'].includes(session.kindEnumId)
    userIds = userIds.filter((userId) => !removed.has(userId) && (membersJoin || inIt.has(userId)))
  }
  if (userIds.length && isRecordRoom(room)) {
    const external = new Set(ec.service.sync().name('org.moqui.chat.ChatServices.get#ExternalUsers')
      .parameter('userIdList', userIds).disableAuthz().call()?.externalUserIdList || [])
    userIds = userIds.filter((userId) => !external.has(userId))
  }
  const message = { type: 'roomCall', chatRoomId: room.chatRoomId, callSessionId: session ? session.callSessionId : null,
    inCount: session ? inCounts([session.callSessionId])[session.callSessionId] : 0 }
  if (userIds.length) {
    ec.service.sync().name('org.moqui.chat.ChatServices.push#Signal').parameters({ topic: 'chatUser', userIdList: userIds, message })
      .disableAuthz().call()
  }
  return { userIdList: userIds }
}

/** The calls ringing for the user or that the user is in. */
function active() {
  const me = currentUser()
  if (!me) return { callList: [] }
  const participants = Array.from(find(PARTICIPANT).condition('userId', me).selectField('callParticipantId')
    .selectField('callSessionId').orderBy('-lastUpdatedStamp,-callParticipantId').limit(100).list())
  if (!participants.length) return { callList: [] }
  const sessions = Array.from(find(SESSION).condition('callSessionId', 'in', participants.map((x) => x.callSessionId))
    .condition('statusId', '!=', 'CssEnded').orderBy('-startedDate').limit(10).list())
  const callList = sessions.map((s) => view(s, me)).filter((c) => ['offered', 'answered'].includes(c.myLegStatus))
  return { callList }
}

// ---------- call links and guests (W3) ----------

/** Whether a link's owner still has an open account: the links of one disabled for good or past its end date take no one until it is open again. */
function linkOwnerOpen(link) {
  const owner = one('moqui.security.UserAccount', { userId: link.ownerUserId })
  return !!owner && !!ec.user.accountOpen(owner.username)
}

/** The link a token names, when it is not revoked or expired and its owner's account is open. */
function linkByToken(token) {
  if (!/^[A-Za-z0-9_-]{16,64}$/.test(String(token || ''))) return null
  const link = find(LINK).condition('tokenHash', ec.user.singleUseCodeHash(String(token))).one()
  if (!link || link.revokedDate) return null
  if (link.expireDate && ms(link.expireDate) <= nowMs()) return null
  return linkOwnerOpen(link) ? link : null
}

/**
 * Whether a guest comes into the link's meeting without being let in: by the link's policy, until someone in that meeting
 * removed a guest or turned one away. A guest is known only by the name they give, so the one sent out is not told from
 * the next, and from then on every guest of the meeting waits to be let in. A call that others of the link's room began
 * takes a guest straight in only while the link's owner is in it: nobody else in it has said that it is open to who has
 * the link.
 */
function straightIn(link, session) {
  if (link.policyEnumId !== 'ClpLink') return false
  if (session && session.callLinkId !== link.callLinkId && !isInCall(session, link.ownerUserId)) return false
  return !session || find(PARTICIPANT).condition('callSessionId', session.callSessionId).condition('identityKindEnumId', 'CikGuest')
    .condition('admissionStatusId', 'in', ['CasRevoked', 'CasDenied']).count() === 0
}

/** Whether the user is in the call now, with an answered leg. */
function isInCall(session, userId) {
  const participant = participantOf(session.callSessionId, userId)
  return !!participant && participant.admissionStatusId === 'CasAdmitted' &&
    rows(LEG, { callParticipantId: participant.callParticipantId }).some((leg) => leg.statusId === 'ClsAnswered')
}

/** A link to a meeting for people with no account; the token is in the answer only. */
function createLink(p) {
  const me = currentUser()
  if (!me) return refuse('notSignedIn', 'Sign in to make a call link')
  const name = String(p.name || '').trim().slice(0, 100)
  if (!name) return refuse('noName', 'Give the link a name')
  const guarded = accountPolicy.refusalOf('allowLinks')
  if (guarded) return refuse(guarded.reasonCode, guarded.text)
  if (p.shareModeEnumId && !shareModes.includes(p.shareModeEnumId)) return refuse('invalidMode', 'Unknown share mode')
  const chatRoomId = p.chatRoomId || null
  if (chatRoomId) {
    const access = ec.service.sync().name('org.moqui.chat.ChatServices.get#RoomAccess').parameter('chatRoomId', chatRoomId).call()
    if (!access?.canPost) return refuse('notFound', 'Chat room not found')
    if (membersOnly(chatRoomId)) return refuse('membersOnly', 'The calls of this room are for its members alone, so no link leads into them')
  }
  const hours = Math.min(Math.max(Number(p.expiryHours) || LINK_HOURS, 1), LINK_MAX_HOURS)
  if (p.wikiPageId && !ec.resource.script('component://framework/service/org/moqui/call/CallBoards.js').readable(p.wikiPageId))
    return refuse('notFound','Board not found')
  const token = ec.user.randomString(32)
  const link = ec.entity.makeValue(LINK)
  link.setSequencedIdPrimary()
  link.setFields({
    wikiPageId:p.wikiPageId || null, tokenHash: ec.user.singleUseCodeHash(token), name, ownerUserId: me, chatRoomId, shareModeEnumId:p.shareModeEnumId || 'CsmAnyone',
    policyEnumId: p.policy === 'link' ? 'ClpLink' : 'ClpLobby', video: p.video === false || p.video === 'false' ? 'N' : 'Y',
    createdDate: ec.user.nowTimestamp, expireDate: new Date(nowMs() + hours * 3600000),
    e2eeRequired: truthy(p.requireE2ee) || roomRequiresE2ee(chatRoomId) ? 'Y' : 'N',
  }, true, null, null)
  link.create()
  return { callLinkId: link.callLinkId, token, path: '/call/' + token }
}

function linkView(link) {
  const active = linkCall(link)
  const waiting = active ? find(PARTICIPANT).condition('callSessionId', active.callSessionId)
    .condition('admissionStatusId', 'CasWaiting').count() : 0
  return {
    callLinkId: link.callLinkId, name: link.name, wikiPageId:link.wikiPageId || null, shareModeEnumId:link.shareModeEnumId || 'CsmAnyone', policy: link.policyEnumId === 'ClpLink' ? 'link' : 'lobby',
    video: link.video !== 'N', chatRoomId: link.chatRoomId || null, createdDate: ms(link.createdDate),
    expireDate: ms(link.expireDate), lastUsedDate: ms(link.lastUsedDate), callSessionId: active ? active.callSessionId : null,
    waitingCount: waiting, e2ee: link.e2eeRequired === 'Y',
  }
}

/** The user's links that still work, newest first. */
function findLinks() {
  const me = currentUser()
  if (!me) return { linkList: [] }
  const linkList = Array.from(find(LINK).condition('ownerUserId', me).condition('revokedDate', null)
    .condition('expireDate', '>', new Date(nowMs())).orderBy('-createdDate').limit(100).list()).map(linkView)
  return { linkList }
}

/** A guest leaves the call: their credential ends and their legs close. After a removal (CerRemoved) guests of the call wait to be let in (straightIn). */
function revokeGuest(guest, reason) {
  // Every exit holds the session before changing a guest or their participant.
  // The last member and guest may leave the same call at the same time.
  const participant = one(PARTICIPANT, { callGuestId: guest.callGuestId })
  const session = participant ? lockSession(participant.callSessionId) : null
  const now = ec.user.nowTimestamp
  if (!guest.revokedDate) {
    guest.set('revokedDate', now)
    guest.update()
  }
  if (!participant) return
  recheckBoards(participant.callSessionId)
  if (reason === 'CerRemoved' && !['CasRevoked', 'CasDenied'].includes(participant.admissionStatusId)) {
    participant.setFields({ admissionStatusId: 'CasRevoked', revokedDate: now }, true, null, null)
    participant.update()
  }
  if (!session || session.statusId === 'CssEnded') return
  for (const leg of rows(LEG, { callParticipantId: participant.callParticipantId })) {
    if (leg.statusId === 'ClsAnswered') {
      leaveLeg(session, leg, reason, null)
    } else if (leg.statusId === 'ClsOffered') {
      closeLeg(leg, 'ClsCanceled', reason)
      bump(session)
      session.update()
      pushState(session, 'left')
    }
  }
}

/** The owner revokes a link: it takes no one more, and its guests are removed. */
function revokeLink(p) {
  const me = currentUser()
  const link = me && p.callLinkId ? find(LINK).condition('callLinkId', p.callLinkId).forUpdate(true).one() : null
  if (!link || link.ownerUserId !== me) return refuse('notFound', 'Call link not found')
  if (link.revokedDate) return { revoked: true, repeated: true }
  endLink(link)
  return { revoked: true }
}

function endLink(link) {
  link.set('revokedDate', ec.user.nowTimestamp)
  link.update()
  for (const guest of rows(GUEST, { callLinkId: link.callLinkId })) {
    if (!guest.revokedDate) revokeGuest(guest, 'CerRemoved')
  }
}

/** Internal (admin/Identity.js, where an account's access ends): every open link of userId ends as its owner ends one. */
function revokeUserLinks(p) {
  if (!p.userId) throw new Error('userId is required')
  const ids = rows(LINK, { ownerUserId: p.userId }).filter(link => !link.revokedDate).map(link => link.callLinkId)
  let revokedCount = 0
  for (const callLinkId of ids) {
    const link = find(LINK).condition('callLinkId', callLinkId).forUpdate(true).one()
    if (!link || link.revokedDate) continue
    endLink(link)
    revokedCount++
  }
  return { revokedCount }
}

/**
 * Whether a call is being recorded, as a page may show it before its person is in the call (the notice of D-V5, in the
 * lobby): {state: recording or paused, ackRequired}, or null. Nothing else of the recording.
 */
function lobbyRecording(callSessionId) {
  if (!callSessionId) return null
  const recording = Array.from(find('moqui.call.CallRecording').condition('callSessionId', callSessionId)
    .condition('statusId', 'in', ['CrsRecording', 'CrsPaused']).orderBy('-startedDate').limit(1).list())[0]
  return recording ? { state: recording.statusId === 'CrsRecording' ? 'recording' : 'paused', ackRequired: recording.ackRequired === 'Y' } : null
}

/** The token check of the /call/<token> route: what the public page may show of a link that works. */
function checkToken(p) {
  const link = linkByToken(p.token)
  if (!link) return { valid: false, routeContext: null }
  const owner = userNames([link.ownerUserId])[link.ownerUserId] || null
  const going = linkCall(link)
  return {
    valid: true,
    routeContext: { name: link.name, ownerName: owner, policy: straightIn(link, going) ? 'link' : 'lobby', video: link.video !== 'N',
      encrypted: link.e2eeRequired === 'Y', recording: going ? lobbyRecording(going.callSessionId) : null },
  }
}

/**
 * Whether the link's owner may post in the link's room now: a meeting of theirs is the room's (its events, Assist's answers) only then,
 * and never of a room whose calls are for its members alone.
 */
function linkRoomOpen(link) {
  if (!link.chatRoomId || membersOnly(link.chatRoomId)) return false
  const access = ec.service.sync().name('org.moqui.chat.ChatServices.get#RoomAccess')
    .parameters({ chatRoomId: link.chatRoomId, userId: link.ownerUserId }).disableAuthz().call()
  return !!access?.canPost
}

/**
 * A meeting going on is the room's no more: Assist and the presenter, who are in it as the room's members, leave it, and
 * nothing of it is posted there. The people in it stay; an open board the link's owner may read no more closes, for all.
 */
function detachRoom(callSessionId) {
  for (const leg of rows(LEG, { callSessionId, statusId: 'ClsAnswered' })) {
    if (isAgentLeg(leg)) leaveAgent({ callLegId: leg.callLegId })
    else if (isBrowserLeg(leg)) leaveBrowser({ callLegId: leg.callLegId })
  }
  const session = lockSession(callSessionId)
  if (!session || session.statusId === 'CssEnded' || !session.chatRoomId) return session
  tellRoom(session.chatRoomId)
  session.set('chatRoomId', null)
  const stageChanged = stageRules.closeUnreadable(session, linkOwner(session))
  const published = bump(session)
  session.update()
  if (stageChanged && !published) publishStage(session)
  pushState(session, 'left')
  return session
}

/**
 * The call going on that a link leads into, or null: the meeting it opened, else the call its room has, whoever began it, while
 * the link's owner may post there. Those who came by a link and the room's members are in one call. A direct call and a phone's
 * are of the people in them, not of the room: the link has a meeting beside those.
 */
function linkCall(link) {
  const own = Array.from(find(SESSION).condition('callLinkId', link.callLinkId).condition('statusId', '!=', 'CssEnded')
    .orderBy('-startedDate').limit(1).list())[0]
  if (own || !link.chatRoomId) return own || null
  const ofRoom = (roomSessions([link.chatRoomId])[link.chatRoomId] || []).find((s) => !['CskDirect', 'CskPhone'].includes(s.kindEnumId))
  return ofRoom && linkRoomOpen(link) ? ofRoom : null
}

/** The call a link leads into (linkCall), locked, or null when none goes on. Its own meeting is its room's while the owner may post there. */
function lockLinkCall(link) {
  const going = linkCall(link)
  let session = going ? lockSession(going.callSessionId) : null
  if (session?.callLinkId === link.callLinkId && session.chatRoomId && !linkRoomOpen(link)) session = detachRoom(session.callSessionId)
  return session && session.statusId !== 'CssEnded' ? session : null
}

/**
 * The meeting of a link, locked: the call it leads into, else a new one (its owner is not in it until they open it); null
 * where no media server runs. It begins in a transaction of its own, which locks the room's row and no call, as whoever
 * ends a call holds the call and then the room (append#Event). The call found may have ended meanwhile: then once more.
 */
function linkSession(link) {
  for (let tries = 0; tries < 5; tries++) {
    const going = lockLinkCall(link)
    if (going) return going
    if (!ec.transaction.runRequireNew(60, 'Could not begin the meeting of a call link', () => beginLinkCall(link))) return null
  }
  throw new Error(`Each meeting of call link ${link.callLinkId} ended as it began`)
}

/** Begins the meeting of a link where none goes on; false where no media server runs. */
function beginLinkCall(link) {
  const ofRoom = linkRoomOpen(link)
  // as for start#Call: of a call that begins in the room at once with this, there is one
  if (ofRoom) find('moqui.chat.ChatRoom').condition('chatRoomId', link.chatRoomId).forUpdate(true).one()
  if (linkCall(link)) return true
  const nodes = liveMediaNodes().filter((n) => n.draining !== 'Y')
  if (!nodes.length) return false
  const now = ec.user.nowTimestamp
  const session = ec.entity.makeValue(SESSION)
  session.setSequencedIdPrimary()
  session.setFields({
    shareModeEnumId:link.shareModeEnumId || 'CsmAnyone', chatRoomId: ofRoom ? link.chatRoomId : null, callLinkId: link.callLinkId, kindEnumId: 'CskMeeting', statusId: 'CssActive', revision: 1,
    directionEnumId: 'CdrInternal', video: link.video !== 'N' ? 'Y' : 'N', startedByUserId: link.ownerUserId, startedDate: now,
    answeredDate: now, mediaNodeId: nodes[0].instanceId, mediaGeneration: 1,
    encryptionMode: link.e2eeRequired === 'Y' || roomRequiresE2ee(link.chatRoomId) ? E2EE_MEDIA : PLAIN_MEDIA,
  }, true, null, null)
  session.create()
  tellRoom(session.chatRoomId)
  return true
}

/**
 * The owner opens a link's meeting from Calls: it starts when none is going, and they are its host. The call its room has
 * already they join as any member does, and it keeps its hosts.
 */
function openLink(p) {
  const me = currentUser()
  const link = me && p.callLinkId ? one(LINK, { callLinkId: p.callLinkId }) : null
  if (!link || link.ownerUserId !== me || link.revokedDate || (link.expireDate && ms(link.expireDate) <= nowMs())) {
    return refuse('notFound', 'Call link not found')
  }
  const session = linkSession(link)
  if (!session) return refuse('mediaUnavailable', 'Calls are not available: no media server is running')
  // as for start#Call: no call that is not encrypted in the place of one that has to be
  if (link.e2eeRequired === 'Y' && !isE2ee(session)) {
    return Object.assign(refuse('callNotEncrypted', 'A call that is not end-to-end encrypted is going on in this room'),
      { callSessionId: session.callSessionId })
  }
  const joined = join({ callSessionId: session.callSessionId, cryptoDeviceId: p.cryptoDeviceId || null,
    scriptTransform: p.scriptTransform != null ? p.scriptTransform : null, deferDevice: true })
  // the link's board goes on the stage of its own meeting, and on that of the room's call where anyone may present
  const mayStage = session.callLinkId === link.callLinkId || (session.shareModeEnumId || 'CsmAnyone') === 'CsmAnyone'
  if (joined.callLegId && link.wikiPageId && mayStage && !stageRules.read(session).kind &&
      !one('moqui.call.CallBoard',{callSessionId:session.callSessionId,wikiPageId:link.wikiPageId})) {
    if (stageRules.recurring(session, joined.callLegId, link.wikiPageId)) {
      const published = bump(session)
      session.update()
      if (!published) publishStage(session)
      joined.call = view(session,me)
    }
  }
  return Object.assign({ callSessionId: session.callSessionId }, joined)
}

/** A guest opens a link with their name: they are in the meeting, or wait in its lobby. The credential is for their page. */
function guestJoin(p) {
  const link = linkByToken(p.token)
  if (!link) return refuse('notFound', 'This link has expired or was not found.')
  // W8: a guest has no crypto device, so an end-to-end encrypted meeting takes none (checked again below, for a meeting
  // that became encrypted by its room's policy)
  if (link.e2eeRequired === 'Y') return refuse('encryptedNoGuests', 'This meeting is end-to-end encrypted: guests cannot join it')
  const name = String(p.displayName || '').replace(/[\u0000-\u001f\u007f]/g, '').trim().slice(0, 60)
  if (!name) return refuse('noName', 'Give your name')
  const session = linkSession(link)
  if (!session) return refuse('mediaUnavailable', 'Calls are not available: no media server is running')
  if (isE2ee(session)) return refuse('encryptedNoGuests', 'This meeting is end-to-end encrypted: guests cannot join it')
  // joins by one link are limited whatever the client: each makes rows and pushes the name to the people in the call
  const joinedLately = find(GUEST).condition('callLinkId', link.callLinkId)
    .condition('createdDate', '>=', new Date(nowMs() - 60000)).count()
  if (joinedLately >= guestJoinsPerMinute()) {
    return refuse('tooManyJoins', 'Many people are joining by this link: try again in a minute')
  }
  // a place is held by a guest who is waiting or in the call (an open leg), not by one who left or whose leg timed out
  const guests = find(LEG).condition('callSessionId', session.callSessionId).condition('legTypeEnumId', 'CltGuest')
    .condition('statusId', 'in', OPEN_LEG).count()
  if (guests >= MAX_INVITEES) return refuse('callFull', 'The call is full')
  const now = ec.user.nowTimestamp
  const credential = ec.user.randomString(40)
  const admitted = straightIn(link, session)
  const guest = ec.entity.makeValue(GUEST)
  guest.setSequencedIdPrimary()
  guest.setFields({
    callLinkId: link.callLinkId, callSessionId: session.callSessionId, displayName: name,
    credentialHash: ec.user.singleUseCodeHash(credential), credentialExpireDate: new Date(nowMs() + GUEST_HOURS * 3600000),
    createdDate: now, admittedDate: admitted ? now : null,
  }, true, null, null)
  guest.create()
  const participant = ec.entity.makeValue(PARTICIPANT)
  participant.setSequencedIdPrimary()
  participant.setFields({
    callSessionId: session.callSessionId, identityKindEnumId: 'CikGuest', callGuestId: guest.callGuestId, displayName: name,
    roleEnumId: 'CprGuest', admissionStatusId: admitted ? 'CasAdmitted' : 'CasWaiting', admittedDate: admitted ? now : null,
  }, true, null, null)
  participant.create()
  const leg = makeLeg(session, participant, admitted ? 'ClsAnswered' : 'ClsOffered', 'CltGuest')
  link.set('lastUsedDate', now)
  link.update()
  bump(session)
  session.update()
  pushState(session, admitted ? 'joined' : 'guestWaiting', { guestName: name })
  // the link's owner hears of a guest even when not in the meeting
  if (!participantOf(session.callSessionId, link.ownerUserId)) {
    push([link.ownerUserId], {
      action: admitted ? 'joined' : 'guestWaiting', callSessionId: session.callSessionId,
      revision: Number(session.revision || 1), guestName: name, call: view(session, link.ownerUserId),
    })
  }
  return { credential, callSessionId: session.callSessionId, callLegId: leg.callLegId, admission: admitted ? 'admitted' : 'waiting' }
}

/** The guest a credential names, with their participant and link, when it still works. */
function guestOf(credential) {
  if (!/^[A-Za-z0-9_-]{20,80}$/.test(String(credential || ''))) return null
  const guest = find(GUEST).condition('credentialHash', ec.user.singleUseCodeHash(String(credential))).one()
  if (!guest || guest.revokedDate || ms(guest.credentialExpireDate) <= nowMs()) return null
  const link = one(LINK, { callLinkId: guest.callLinkId })
  if (!link || link.revokedDate || !linkOwnerOpen(link)) return null
  const participant = one(PARTICIPANT, { callGuestId: guest.callGuestId })
  return participant ? { guest, participant, link } : null
}

/** What a guest's page may know: whether they are let in, whether the call goes on, and the names in it. */
function guestState(p) {
  const g = guestOf(p.credential)
  if (!g) return { admission: 'gone', callStatus: null, people: [] }
  const session = one(SESSION, { callSessionId: g.participant.callSessionId })
  const legs = rows(LEG, { callParticipantId: g.participant.callParticipantId })
  const admitted = session ? participantsOf(session.callSessionId).filter((x) => x.admissionStatusId === 'CasAdmitted') : []
  const names = userNames(admitted.map((x) => x.userId))
  return {
    admission: ADMISSION_CODES[g.participant.admissionStatusId] || null,
    callStatus: session ? STATUS_CODES[session.statusId] : null,
    callLegId: (legs.find((leg) => OPEN_LEG.includes(leg.statusId)) || {}).callLegId || null,
    callSessionId: g.participant.callSessionId,
    people: g.participant.admissionStatusId === 'CasAdmitted' ? admitted.map((x) => ({ displayName: x.displayName || names[x.userId] || '' })) : [],
    recording: session && session.statusId !== 'CssEnded' ? lobbyRecording(session.callSessionId) : null,
  }
}

/** A guest's socket binds their leg (the host's /callws, after the credential frame). */
function guestBind(p) {
  const g = guestOf(p.credential)
  if (!g || g.participant.callSessionId !== p.callSessionId) return refuse('notFound', 'Call not found')
  const session = lockSession(p.callSessionId)
  if (!session || session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  if (!leg || leg.callParticipantId !== g.participant.callParticipantId) return refuse('notFound', 'Call not found')
  const participant = one(PARTICIPANT, { callParticipantId: g.participant.callParticipantId })
  return bindLeg(session, leg, participant, p.signalingNodeId, null)
}

/** A guest leaves: their leg closes and their credential ends. */
function guestLeave(p) {
  const g = guestOf(p.credential)
  if (!g) return { left: false }
  revokeGuest(g.guest, 'CerHangup')
  return { left: true }
}

/** The owner of the call link a guest came by. */
function guestLinkOwner(participant) {
  const guest = participant.callGuestId ? one(GUEST, { callGuestId: participant.callGuestId }) : null
  return guest ? one(LINK, { callLinkId: guest.callLinkId })?.ownerUserId || null : null
}

/** Someone in the call (or the owner of the link the guest came by, or the call was opened by) lets a waiting guest in, or not. */
function admitOrDeny(p, admit) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  if (session.statusId === 'CssEnded') return refuse('callEnded', 'The call has ended')
  const target = p.callParticipantId ? one(PARTICIPANT, { callParticipantId: p.callParticipantId }) : null
  const isOf = !!target && target.callSessionId === session.callSessionId
  if (!isInCall(session, me) && linkOwner(session) !== me && !(isOf && guestLinkOwner(target) === me)) {
    return refuse('notAllowed', 'Join the call to let people in')
  }
  if (!isOf) return refuse('notFound', 'Call not found')
  if (target.admissionStatusId !== 'CasWaiting') return { call: view(session, me), repeated: true }
  const now = ec.user.nowTimestamp
  target.setFields(admit ? { admissionStatusId: 'CasAdmitted', admittedDate: now } : { admissionStatusId: 'CasDenied', revokedDate: now },
    true, null, null)
  target.update()
  if (!admit) recheckBoards(session.callSessionId)
  for (const leg of rows(LEG, { callParticipantId: target.callParticipantId, statusId: 'ClsOffered' })) {
    if (admit) {
      leg.setFields({ statusId: 'ClsAnswered', answeredDate: now }, true, null, null)
      leg.update()
    } else {
      closeLeg(leg, 'ClsDeclined', 'CerDeclined')
    }
  }
  if (target.callGuestId) {
    const guest = one(GUEST, { callGuestId: target.callGuestId })
    if (guest) {
      guest.set(admit ? 'admittedDate' : 'revokedDate', now)
      guest.update()
    }
  }
  bump(session)
  session.update()
  pushState(session, admit ? 'admitted' : 'denied', { participantName: target.displayName || null })
  return { call: view(session, me) }
}

/** Takes a user out of a call not ended: they are no longer admitted (with fields), and their legs, a phone's too, close. */
function takeOut(session, participant, reason, fields) {
  participant.setFields(Object.assign({ admissionStatusId: 'CasRevoked', revokedDate: ec.user.nowTimestamp }, fields || {}), true, null, null)
  participant.update()
  recheckBoards(session.callSessionId)
  let ringing = false
  for (const leg of rows(LEG, { callParticipantId: participant.callParticipantId })) {
    if (session.statusId === 'CssEnded') break
    if (!['ClsAnswered', 'ClsOffered'].includes(leg.statusId)) continue
    if (isDeviceLeg(leg)) sipLegControl(session, leg.callLegId, 'hangup')
    if (leg.statusId === 'ClsAnswered') leaveLeg(session, leg, reason, participant.userId)
    else {
      closeLeg(leg, 'ClsCanceled', reason)
      ringing = true
    }
  }
  if (ringing && session.statusId !== 'CssEnded') {
    bump(session)
    session.update()
    pushState(session, 'left', { leftBy: participant.userId })
  }
  updatePresence([participant.userId])
}

/**
 * A user is no longer a member of a room, taken out or gone by themselves (ChatServices.remove#Member, once it committed):
 * out of the room's calls that go on, as from its messages and boards, and with them the guests who came into those by a link
 * of theirs, which leads there no more. A meeting of their own call link goes on with them, and is the room's no more
 * (detachRoom). Back in the room they may join again (canSee, join), unless the call's host had removed them.
 */
function leaveRoom(p) {
  if (!p.chatRoomId || !p.userId || roomMember(p.chatRoomId, p.userId)) return {}
  for (const { callSessionId } of rows(SESSION, { chatRoomId: p.chatRoomId }).filter((s) => s.statusId !== 'CssEnded')) {
    let session = lockSession(callSessionId)
    if (!session || session.statusId === 'CssEnded' || ['CskDirect', 'CskPhone'].includes(session.kindEnumId)) continue
    if (linkOwner(session) === p.userId) {
      detachRoom(callSessionId)
      continue
    }
    for (const guest of participantsOf(callSessionId)) {
      if (guest.callGuestId && guestLinkOwner(guest) === p.userId) revokeGuest(one(GUEST, { callGuestId: guest.callGuestId }), 'CerHangup')
    }
    session = lockSession(callSessionId)
    if (session.statusId === 'CssEnded') continue
    const participant = participantOf(callSessionId, p.userId)
    if (!participant || participant.admissionStatusId === 'CasRevoked') continue
    takeOut(session, participant, p.removed ? 'CerRemoved' : 'CerHangup', { leftRoomDate: ec.user.nowTimestamp })
  }
  return {}
}

/** The host (or the link's owner) removes someone from the call: their legs close, a user cannot come back, and a guest only when let in (straightIn). */
function removeParticipant(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  const mine = participantOf(session.callSessionId, me)
  if (mine?.roleEnumId !== 'CprHost' && linkOwner(session) !== me) return refuse('notAllowed', 'Only the host removes people')
  const target = p.callParticipantId ? one(PARTICIPANT, { callParticipantId: p.callParticipantId }) : null
  if (!target || target.callSessionId !== session.callSessionId || target.userId === me) return refuse('notFound', 'Call not found')
  if (target.callGuestId) {
    const guest = one(GUEST, { callGuestId: target.callGuestId })
    if (guest) revokeGuest(guest, 'CerRemoved')
  } else {
    takeOut(session, target, 'CerRemoved', { leftRoomDate: null })
  }
  return { call: view(lockSession(session.callSessionId), me) }
}

const OUTCOME_CODES = { CuoPlaced: 'placed', CuoAnswered: 'answered', CuoMissed: 'missed', CuoDeclined: 'declined' }
const OUTCOMES = { placed: 'CuoPlaced', answered: 'CuoAnswered', missed: 'CuoMissed', declined: 'CuoDeclined' }

/**
 * The user's call history, newest first, a page at a time: each call with the others in it, its kind, its outcome for
 * the user (placed, answered, missed, declined), when and how long, and whether a missed one is unseen. outcome filters.
 */
function history(p) {
  const me = currentUser()
  if (!me) return { callList: [], callListCount: 0 }
  const pageSize = Math.min(Math.max(Number(p.pageSize) || 20, 1), 100)
  const pageIndex = Math.max(Number(p.pageIndex) || 0, 0)
  const outcome = OUTCOMES[p.outcome] || null
  // the phone's Recents page by time (plans/archive/Comms-Messaging2.md §3, One call log): only the rows before beforeDate
  const before = ms(p.beforeDate)
  const filtered = (query) => {
    let out = query.condition('userId', me)
    if (outcome) out = out.condition('outcomeEnumId', outcome)
    if (before != null && !Number.isNaN(before)) out = out.condition('logDate', '<', new Date(before))
    return out
  }
  const callListCount = filtered(find(USER_LOG)).count()
  const rowsOf = Array.from(filtered(find(USER_LOG)).orderBy('-logDate').offset(pageIndex * pageSize).limit(pageSize).list())
  if (!rowsOf.length) return { callList: [], callListCount }
  const ids = rowsOf.map((r) => r.callSessionId)
  const sessions = new Map(Array.from(find(SESSION).condition('callSessionId', 'in', ids).list()).map((s) => [s.callSessionId, s]))
  const people = Array.from(find(PARTICIPANT).condition('callSessionId', 'in', ids).selectField('callParticipantId').selectField('callSessionId')
    .selectField('userId').selectField('displayName').selectField('roleEnumId').selectField('identityKindEnumId').list())
  const names = userNames(people.map((x) => x.userId))
  // the phone legs' numbers (a forward the call went on to left out), so the phone meets a provider call's number in its own log
  const forwards = new Set(people.filter((x) => x.identityKindEnumId === 'CikLocal' || x.roleEnumId === 'CprForward').map((x) => x.callParticipantId))
  const phoneLegs = Array.from(find(LEG).condition('callSessionId', 'in', ids).condition('legTypeEnumId', 'CltPstn')
    .selectField('callSessionId').selectField('callParticipantId').selectField('phoneNumber').selectField('offeredDate').orderBy('offeredDate').list())
    .filter((leg) => leg.phoneNumber && !forwards.has(leg.callParticipantId))
  // the calls of the page that kept a live transcript (§2.9), asked once
  const kept = new Set(Array.from(find('moqui.call.CallCaptions').condition('callSessionId', 'in', ids).condition('transcriptStartedDate', '!=', null)
    .selectField('callSessionId').list()).map((row) => row.callSessionId))
  const callList = rowsOf.map((log) => {
    const session = sessions.get(log.callSessionId) || {}
    const others = people.filter((x) => x.callSessionId === log.callSessionId && x.userId !== me)
    const otherNumberList = [...new Set(phoneLegs.filter((leg) => leg.callSessionId === log.callSessionId).map((leg) => leg.phoneNumber))]
    return {
      callSessionId: log.callSessionId,
      outcome: OUTCOME_CODES[log.outcomeEnumId] || (session.statusId === 'CssEnded' ? 'missed' : 'ringing'),
      role: log.roleEnumId === 'CurCaller' ? 'caller' : 'callee',
      kind: KIND_CODES[session.kindEnumId] || null,
      video: session.video === 'Y',
      // W8: an end-to-end encrypted call is called back encrypted (History's Call back)
      e2ee: isE2ee(session),
      status: STATUS_CODES[session.statusId] || null,
      chatRoomId: session.chatRoomId || null,
      startedDate: ms(log.logDate || session.startedDate),
      durationSeconds: Number(log.durationSeconds || 0),
      unseen: log.outcomeEnumId === 'CuoMissed' && !log.seenDate,
      otherUserIdList: others.map((x) => x.userId).filter((id) => id),
      otherNames: others.map((x) => x.displayName || names[x.userId] || x.userId),
      otherNumberList,
      // the live transcript kept in it, which the user may save (History's Transcript opens the call's page)
      transcriptSavable: kept.has(log.callSessionId) && transcriptSavable(sessions.get(log.callSessionId), me),
      url: callLink(log.callSessionId, me),
    }
  })
  return { callList, callListCount }
}

/** The user's missed calls not seen yet. */
function countMissed(p) {
  const me = currentUser()
  const userId = p.userId || me
  if (!userId) return { missedCount: 0 }
  if (userId !== me && !ec.artifactExecution.authzDisabled()) return refuse('notAllowed', 'Another user\'s calls are read only internally')
  return { missedCount: find(USER_LOG).condition('userId', userId).condition('outcomeEnumId', 'CuoMissed')
    .condition('seenDate', null).count() }
}

/** The user saw their missed calls: they no longer count. */
function markMissedSeen() {
  const me = currentUser()
  if (!me) return { markedCount: 0 }
  let markedCount = 0
  const now = ec.user.nowTimestamp
  for (const log of find(USER_LOG).condition('userId', me).condition('outcomeEnumId', 'CuoMissed').condition('seenDate', null)
    .limit(1000).list()) {
    log.set('seenDate', now)
    log.update()
    markedCount++
  }
  if (markedCount) {
    ec.service.sync().name('org.moqui.call.CallServices.publish#MissedCounts').parameter('userIdList', [me]).disableAuthz().call()
  }
  return { markedCount }
}

/** The ICE servers (TURN, with a credential for the leg) of an admitted leg in the call: its media node's and external. */
function iceServersOf(session, leg) {
  const node = session.mediaNodeId ? one(MEDIA_NODE, { instanceId: session.mediaNodeId }) : null
  const out = ec.service.sync().name('org.moqui.call.CallServices.make#IceServers').parameters({
    callLegId: leg.callLegId, turnUrls: node?.turnUrls || '', mediaNodeId: session.mediaNodeId,
  }).disableAuthz().call() || {}
  return { iceServers: out.iceServers || [] }
}

function iceServers(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? one(SESSION, { callSessionId: p.callSessionId }) : null
  if (!session || !canSee(session, me) || session.statusId === 'CssEnded') return refuse('notFound', 'Call not found')
  const leg = answeredLegOfMine(session, me, p.callLegId || null)
  if (!leg || participantOf(session.callSessionId, me).admissionStatusId !== 'CasAdmitted') return { iceServers: [], reasonCode: 'notAdmitted' }
  return iceServersOf(session, leg)
}

function guestIceServers(p) {
  const g = guestOf(p.credential)
  if (!g || g.participant.admissionStatusId !== 'CasAdmitted') return { iceServers: [] }
  const session = one(SESSION, { callSessionId: g.participant.callSessionId })
  const leg = rows(LEG, { callParticipantId: g.participant.callParticipantId }).find((l) => l.statusId === 'ClsAnswered')
  if (!session || session.statusId === 'CssEnded' || !leg) return { iceServers: [] }
  return iceServersOf(session, leg)
}

function registerNode(p) {
  const row = find(MEDIA_NODE).condition('instanceId', p.instanceId).one()
  const now = ec.user.nowTimestamp
  // the edge link keeps only the edge node's own row (plans/archive/Edge-Node.md §5.4): never a row another media node
  // registered, and a media node's own heartbeat never takes an edge row over or ends it
  const linked = row && row.edgeLinked === 'Y'
  if (row && !!p.edgeLinked !== linked) {
    ec.logger.warn(`Media node ${p.instanceId}: a ${p.edgeLinked ? 'link-kept' : 'registered'} heartbeat for a row the ${linked ? 'edge link keeps' : 'node registers'} is refused`)
    return refuse('notAllowed', `Media node ${p.instanceId} is not ${p.edgeLinked ? "this node's edge node" : 'a node of this cluster'}`)
  }
  if (p.stopping) {
    if (row) row.delete()
    return {}
  }
  if (row) {
    row.setFields({ mediaAddress: p.mediaAddress || row.mediaAddress, turnUrls: p.turnUrls || null, heartbeatDate: now,
      draining: p.draining ? 'Y' : 'N' }, true, null, null)
    if (p.startedDate) row.set('startedDate', p.startedDate)
    row.update()
  } else {
    const created = ec.entity.makeValue(MEDIA_NODE)
    created.setFields({ instanceId: p.instanceId, mediaAddress: p.mediaAddress || null, turnUrls: p.turnUrls || null,
      startedDate: p.startedDate || now, heartbeatDate: now, draining: p.draining ? 'Y' : 'N', edgeLinked: p.edgeLinked ? 'Y' : 'N' }, true, null, null)
    created.create()
  }
  return {}
}

function capabilities() {
  const supported = !!ec.factory.hasFeature('rtc')
  const live = liveMediaNodes().filter((n) => n.draining !== 'Y')
  // call media is configured by its switch (plans/archive/Runtime-Config.md 3.2)
  const configured = supported && String(ec.factory.getConfValue('media-server@enabled') || '').trim().toLowerCase() === 'true'
  const reasonCode = live.length ? null : !supported && !live.length ? 'notBuilt' : 'noMediaServer'
  return { supported, configured, active: live.length > 0, reasonCode, e2ee: supported }
}

// ---------- phone legs (V1; org.moqui.call.VoiceServices and Voice.js) ----------

/** The answered legs of people here: browsers, their desk phones, and numbers dialed for them (V3); not the far end's. */
function localAnsweredCount(callSessionId) {
  return rows(LEG, { callSessionId, statusId: 'ClsAnswered' })
    .filter((leg) => ['CltWeb', 'CltGuest', 'CltSipDevice'].includes(leg.legTypeEnumId) || isForwardLeg(leg)).length
}

/** The far end's phone legs that are open: not the numbers dialed for people here (V3). */
function phoneLegsOf(callSessionId) {
  return rows(LEG, { callSessionId, legTypeEnumId: 'CltPstn' }).filter((leg) => OPEN_LEG.includes(leg.statusId) && !isForwardLeg(leg))
}

/**
 * The token of the step an inbound call's handling plan is on (V3, CallRoute.stepSeq), null for a call with none: the
 * voicemail control carries it, so the engine's begin#Voicemail for a step the plan has since left does nothing.
 */
function routeStepToken(callSessionId) {
  const route = one('moqui.call.CallRoute', { callSessionId })
  return route ? String(Number(route.stepSeq) || 0) : null
}

/** Tells the SIP engine on the call's node about its phone legs ({action: 'answer'}, and extra), after the commit. */
function phoneControl(session, action, extra) {
  if (!session.mediaNodeId) return
  for (const leg of phoneLegsOf(session.callSessionId)) {
    // one that cannot be told is logged, as a node that is gone is; the answer stands
    ec.message.pushErrors()
    try {
      ec.service.sync().name('org.moqui.call.VoiceServices.send#SipControl').parameters({
        instanceId: leg.mediaNodeId || session.mediaNodeId,
        message: Object.assign({ action, callSessionId: session.callSessionId, callLegId: leg.callLegId }, extra || {}),
      }).disableAuthz().call()
      if (ec.message.hasError()) ec.logger.error(`SIP engine not told to ${action} leg ${leg.callLegId}: ${ec.message.errorsString}`)
    } catch (err) {
      ec.logger.error(`SIP engine not told to ${action} leg ${leg.callLegId}: ${err && err.message ? err.message : err}`)
    } finally {
      ec.message.clearErrors()
      ec.message.popErrors()
    }
  }
}

/**
 * A phone leg that answered hears the call's notices, as a browser leg that binds gets their rtc frames: the recording's
 * (note#CallChange) and, while captions are on, the captions' (note#CaptionsLeg), each logged per leg.
 */
function phoneJoined(session, leg) {
  guardedJoined(session)
  recordingChange(session.callSessionId, 'legBound', leg.callLegId)
}

function makePhoneParticipant(session, displayName, admission) {
  const p = ec.entity.makeValue(PARTICIPANT)
  p.setSequencedIdPrimary()
  p.setFields({
    callSessionId: session.callSessionId, identityKindEnumId: 'CikPhone', displayName, roleEnumId: 'CprMember',
    admissionStatusId: admission, admittedDate: admission === 'CasAdmitted' ? ec.user.nowTimestamp : null,
  }, true, null, null)
  p.create()
  return p
}

/**
 * Internal (Voice.js place#PhoneCall and receive#PhoneCall, which checked the user, the number and the policy): a phone
 * call. Outbound: the user is in it at once and the number rings (a CltPstn leg offered until the SIP engine says it
 * answered). Inbound: the phone is in it (its leg answered) and the user is rung like any callee; silent (V2: the user is
 * busy, the call goes straight to voicemail) offers the user's leg without ringing it, and with no userId (V2: the
 * voicemail access number) nobody is rung and the call is active at once. ringExpireSeconds (V2) keeps an inbound call
 * ringing past calls@ring-seconds while its voicemail waits for more rings. chatRoomId (C4-SMS) is the room of the number
 * pair (our number, theirs), where the call's start and end are shown with the pair's texts; it changes nothing else.
 */
function startPhone(p) {
  const userId = p.userId
  const outbound = p.direction !== 'inbound'
  const key = outbound && p.idempotencyKey ? String(p.idempotencyKey).slice(0, 200) : null
  if (key) {
    const prior = Array.from(find(SESSION).condition('startedByUserId', userId).condition('idempotencyKey', key)
      .orderBy('-startedDate').limit(1).list())[0]
    if (prior) {
      const mine = legOfMine(prior, userId, ['ClsAnswered', 'ClsLeft'])
      const phone = rows(LEG, { callSessionId: prior.callSessionId, legTypeEnumId: 'CltPstn' })[0]
      return { callSessionId: prior.callSessionId, callLegId: mine.leg?.callLegId || null, phoneLegId: phone?.callLegId || null,
        call: view(prior, userId), repeated: true }
    }
  }
  const now = ec.user.nowTimestamp
  const session = ec.entity.makeValue(SESSION)
  session.setSequencedIdPrimary()
  const expireSeconds = Math.max(ringSeconds(), Number(p.ringExpireSeconds) || 0)
  session.setFields({
    kindEnumId: 'CskPhone', statusId: outbound || userId || p.ringing ? 'CssRinging' : 'CssActive', revision: 1,
    directionEnumId: outbound ? 'CdrOutbound' : 'CdrInbound',
    video: 'N', startedByUserId: outbound ? userId : null, idempotencyKey: key, startedDate: now,
    ringExpireDate: new Date(nowMs() + expireSeconds * 1000), mediaNodeId: p.mediaNodeId, mediaGeneration: 1,
    encryptionMode: 'dtls-srtp', chatRoomId: p.chatRoomId || null,
  }, true, null, null)
  session.create()
  if (session.chatRoomId) roomEvent(session, 'started', { phoneNumber: p.phoneNumber || null })
  const name = p.displayName || p.phoneNumber
  let userLeg
  let phoneLeg
  if (outbound) {
    const host = makeParticipant(session, userId, 'CprHost', 'CasAdmitted')
    userLeg = makeLeg(session, host, 'ClsAnswered')
    const phone = makePhoneParticipant(session, name, 'CasInvited')
    phoneLeg = makeLeg(session, phone, 'ClsOffered', 'CltPstn')
    setLog(session.callSessionId, userId, { roleEnumId: 'CurCaller', outcomeEnumId: 'CuoPlaced', logDate: now })
  } else {
    const phone = makePhoneParticipant(session, name, 'CasAdmitted')
    phoneLeg = makeLeg(session, phone, 'ClsAnswered', 'CltPstn')
    if (userId) {
      const callee = makeParticipant(session, userId, 'CprMember', 'CasInvited')
      userLeg = makeLeg(session, callee, 'ClsOffered')
      setLog(session.callSessionId, userId, { roleEnumId: 'CurCallee', logDate: now })
    }
  }
  phoneLeg.set('phoneNumber', p.phoneNumber)
  phoneLeg.update()
  if (outbound) updatePresence([userId])
  else if (userId && !p.silent) ring(session, [userId], null, name, p.phoneNumber || null)
  return { callSessionId: session.callSessionId, callLegId: userLeg ? userLeg.callLegId : null, phoneLegId: phoneLeg.callLegId,
    call: view(session, userId) }
}

/**
 * Internal (the SIP engine, through Voice.js note#PhoneLeg): what a phone leg did. answered: the number picked up;
 * failed or busy: it never did, and the call ends; ended or canceled: the far end hung up, and the call ends with its last
 * phone leg. A repeat, or an event for a leg that is closed, answers as it is.
 */
function phoneEvent(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  const leg = session && p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  if (session && leg && leg.callSessionId === session.callSessionId && isDeviceLeg(leg)) return deviceEvent(session, leg, p)
  if (session && leg && leg.callSessionId === session.callSessionId && isForwardLeg(leg)) return forwardEvent(session, leg, p)
  if (!session || !leg || leg.callSessionId !== session.callSessionId || leg.legTypeEnumId !== 'CltPstn') {
    return { reasonCode: 'notFound' }
  }
  if (session.statusId === 'CssEnded' || !OPEN_LEG.includes(leg.statusId)) return { repeated: true }
  const now = ec.user.nowTimestamp
  const participant = one(PARTICIPANT, { callParticipantId: leg.callParticipantId })
  if (p.event === 'answered') {
    if (leg.statusId === 'ClsAnswered') return { repeated: true }
    leg.setFields({ statusId: 'ClsAnswered', answeredDate: now, joinedDate: now }, true, null, null)
    leg.update()
    participant.setFields({ admissionStatusId: 'CasAdmitted', admittedDate: now }, true, null, null)
    participant.update()
    if (session.statusId === 'CssRinging') session.setFields({ statusId: 'CssActive', answeredDate: now }, true, null, null)
    bump(session)
    session.update()
    // V5: a number added to the call, or a transfer's target
    afterAnswer(session, null, leg.callLegId)
    pushState(session, 'answered', { callLegId: leg.callLegId })
    phoneJoined(session, leg)
    answerCallerDevices(session)
    return {}
  }
  if (p.event === 'failed' || p.event === 'busy' || p.event === 'declined') {
    if (leg.statusId === 'ClsAnswered') return phoneEvent(Object.assign({}, p, { event: 'ended' }))
    const busy = p.event === 'busy' || p.event === 'declined'
    closeLeg(leg, busy ? 'ClsDeclined' : 'ClsFailed', busy ? 'CerDeclined' : 'CerFailed')
    phoneLegGone(session, leg, busy ? 'CerDeclined' : 'CerFailed')
    return {}
  }
  if (p.event === 'ended' || p.event === 'canceled') {
    const wasAnswered = leg.statusId === 'ClsAnswered'
    closeLeg(leg, wasAnswered ? 'ClsLeft' : 'ClsCanceled', wasAnswered ? 'CerHangup' : 'CerCanceled')
    phoneLegGone(session, leg, session.statusId === 'CssRinging' ? 'CerCanceled' : 'CerHangup')
    return {}
  }
  if (p.event === 'held' || p.event === 'resumed') {
    pushState(session, p.event, { callLegId: leg.callLegId })
  }
  return {}
}

/**
 * A phone leg closed (it failed, was refused or hung up). A transfer it was part of hears of it first (V5: the party being
 * transferred left, or the number transferred to failed). A phone call ends with its last phone leg, or when nothing is
 * left of it (phoneCallOver: two phones bridged by a transfer, one hung up); another kind of call (a meeting with a
 * number added) goes on.
 */
function phoneLegGone(session, leg, reason) {
  if (find(TRANSFER).condition('callSessionId', session.callSessionId).condition('statusId', 'in', OPEN_TRANSFER).count()) {
    v5('CallTransfers', 'legGone', { callSessionId: session.callSessionId, callLegId: leg.callLegId })
  }
  if (session.kindEnumId === 'CskPhone' && (!phoneLegsOf(session.callSessionId).length || phoneCallOver(session))) {
    endSession(session, reason)
    return
  }
  bump(session)
  session.update()
  pushState(session, 'left')
}

/**
 * Internal (VoicemailServices.begin#Voicemail, V2): an inbound phone call goes to voicemail, its phone leg answered by the
 * SIP engine with no one else in it. The users still rung stop ringing, in their tabs and on their phones (V4), and
 * missed it (CallUserLog, as a call that rang out; one who declined keeps that); the call is active with the phone alone until it hangs up. Refused (reasonCode) when the
 * call is not an inbound phone call (notFound), has ended (callEnded) or someone answered it (answered).
 */
function phoneToVoicemail(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  const leg = session && p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  if (!session || !leg || leg.callSessionId !== session.callSessionId || leg.legTypeEnumId !== 'CltPstn' ||
    session.kindEnumId !== 'CskPhone' || session.directionEnumId !== 'CdrInbound') return { reasonCode: 'notFound' }
  if (session.statusId === 'CssEnded' || leg.statusId !== 'ClsAnswered') return { reasonCode: 'callEnded' }
  if (localAnsweredCount(session.callSessionId)) return { reasonCode: 'answered' }
  for (const offered of rows(LEG, { callSessionId: session.callSessionId, statusId: 'ClsOffered' })) {
    closeLeg(offered, 'ClsTimedOut', 'CerNoAnswer')
    // a desk or soft phone still ringing for it (V4) is canceled: the call stays up, so its room does not close them
    if (isDeviceLeg(offered) || isForwardLeg(offered)) sipLegControl(session, offered.callLegId, 'hangup')
  }
  const callees = participantsOf(session.callSessionId).filter((x) => x.userId).map((x) => x.userId)
  const missed = []
  for (const userId of callees) {
    const log = one(USER_LOG, { callSessionId: session.callSessionId, userId })
    if (log && !log.outcomeEnumId) {
      setLog(session.callSessionId, userId, { outcomeEnumId: 'CuoMissed' })
      missed.push(userId)
    }
  }
  if (session.statusId === 'CssRinging') session.set('statusId', 'CssActive')
  bump(session)
  session.update()
  pushState(session, 'timedOut')
  if (missed.length) {
    ec.service.sync().name('org.moqui.call.CallServices.publish#MissedCounts').parameter('userIdList', missed)
      .disableAuthz().call()
  }
  return { userIdList: callees, phoneNumber: leg.phoneNumber || null,
    displayName: one(PARTICIPANT, { callParticipantId: leg.callParticipantId })?.displayName || null }
}

// ---------- desk and soft phones (V4; org.moqui.call.SipDeviceServices and SipDevices.js) ----------

/**
 * Internal (the SIP engine, through note#PhoneLeg): what a phone's leg did. A ringing phone that answers wins only if
 * none of the user's legs answered first (a tab, or another phone): then the user is in the call on it, their other
 * offers end, and an inbound phone call's trunk leg and a calling phone are answered; else it is hung up. A phone that
 * refuses its ring (busy) declines it, as a tab does (declineRing); one that fails or is canceled while it rings just
 * stops; one in the call that hangs up leaves it, as a tab that leaves.
 */
function deviceEvent(session, leg, p) {
  if (session.statusId === 'CssEnded' || !OPEN_LEG.includes(leg.statusId)) {
    // the call or the leg ended here first: a late answer is hung up
    if (p.event === 'answered') sipLegControl(session, leg.callLegId, 'hangup')
    return { repeated: true }
  }
  const participant = one(PARTICIPANT, { callParticipantId: leg.callParticipantId })
  const userId = participant?.userId || null
  const now = ec.user.nowTimestamp
  if (p.event === 'answered') {
    if (leg.statusId === 'ClsAnswered') return { repeated: true }
    // the first answer wins: the user's own other leg, or for a phone call anyone's (V3)
    const inboundPhone = session.kindEnumId === 'CskPhone' && session.directionEnumId === 'CdrInbound'
    // an offer made after the call was answered (an added person, a transfer's target, V5) is not one of its forks
    const lateOffer = !!session.answeredDate && (ms(leg.offeredDate) || 0) >= (ms(session.answeredDate) || 0)
    const answeredFirst = rows(LEG, { callParticipantId: leg.callParticipantId, statusId: 'ClsAnswered' }).length > 0 ||
      (inboundPhone && !lateOffer && localAnsweredCount(session.callSessionId) > 0)
    if (answeredFirst || !participant) {
      closeLeg(leg, 'ClsCanceled', 'CerCanceled')
      sipLegControl(session, leg.callLegId, 'hangup')
      return { won: false }
    }
    leg.setFields({ statusId: 'ClsAnswered', answeredDate: now, joinedDate: now }, true, null, null)
    leg.update()
    participant.setFields({ admissionStatusId: 'CasAdmitted', admittedDate: now }, true, null, null)
    participant.update()
    setLog(session.callSessionId, userId, { outcomeEnumId: 'CuoAnswered' })
    cancelOffers(session, participant, leg.callLegId)
    if (session.statusId === 'CssRinging') session.setFields({ statusId: 'CssActive', answeredDate: now }, true, null, null)
    else if (!session.answeredDate) session.set('answeredDate', now)
    bump(session)
    session.update()
    afterAnswer(session, userId, leg.callLegId)
    pushState(session, 'answered', { answeredBy: userId, callLegId: leg.callLegId, onPhone: true })
    updatePresence([userId])
    if (session.kindEnumId === 'CskPhone' && session.directionEnumId === 'CdrInbound') phoneControl(session, 'answer')
    answerCallerDevices(session)
    phoneJoined(session, leg)
    return { won: true }
  }
  if (['ended', 'canceled', 'failed', 'busy', 'declined'].includes(p.event)) {
    if (leg.statusId === 'ClsAnswered') return leaveLeg(session, leg, 'CerHangup', userId)
    // V3: a phone's decline (603, or 600 busy everywhere) is the user's, as a tab's is: their ring ends on every leg
    if (p.event === 'declined' && participant && userId) {
      declineRing(session, participant, leg, userId)
      return {}
    }
    // a phone busy on another call (486) ends only its own ring; the user's tabs and other phones ring on
    if (p.event === 'busy') {
      closeLeg(leg, 'ClsDeclined', 'CerDeclined')
      bump(session)
      session.update()
      pushState(session, 'left')
      return {}
    }
    closeLeg(leg, p.event === 'failed' ? 'ClsFailed' : 'ClsCanceled', p.event === 'failed' ? 'CerFailed' : 'CerCanceled')
    return {}
  }
  if (p.event === 'held' || p.event === 'resumed') pushState(session, p.event, { callLegId: leg.callLegId })
  return {}
}

// ---------- call handling (V3; org.moqui.call.CallHandlingServices and CallHandling.js) ----------

/**
 * Internal (the SIP engine, through note#PhoneLeg): what a forwarded number did (a user's mobile, a forward, a ring
 * group's fallback). It answers: it wins only if nobody here answered first (else it is hung up), then everyone else's
 * ring ends, the caller's leg is answered, and the user is in the call on it. It ends while ringing (busy, declined,
 * failed, canceled): only that leg; when nothing else rings the call's plan goes on (its next step, or voicemail). It
 * hangs up in the call: it leaves, as a phone that hangs up.
 */
function forwardEvent(session, leg, p) {
  if (session.statusId === 'CssEnded' || !OPEN_LEG.includes(leg.statusId)) {
    if (p.event === 'answered') sipLegControl(session, leg.callLegId, 'hangup')
    return { repeated: true }
  }
  const participant = one(PARTICIPANT, { callParticipantId: leg.callParticipantId })
  const userId = participant?.userId || null
  const now = ec.user.nowTimestamp
  if (p.event === 'answered') {
    if (leg.statusId === 'ClsAnswered') return { repeated: true }
    if (localAnsweredCount(session.callSessionId) > 0) {
      closeLeg(leg, 'ClsCanceled', 'CerCanceled')
      sipLegControl(session, leg.callLegId, 'hangup')
      return { won: false }
    }
    leg.setFields({ statusId: 'ClsAnswered', answeredDate: now, joinedDate: now }, true, null, null)
    leg.update()
    participant.setFields({ admissionStatusId: 'CasAdmitted', admittedDate: now }, true, null, null)
    participant.update()
    if (userId) setLog(session.callSessionId, userId, { outcomeEnumId: 'CuoAnswered' })
    cancelOffers(session, participant, leg.callLegId)
    if (session.statusId === 'CssRinging') session.setFields({ statusId: 'CssActive', answeredDate: now }, true, null, null)
    else if (!session.answeredDate) session.set('answeredDate', now)
    bump(session)
    session.update()
    afterAnswer(session, userId, leg.callLegId)
    pushState(session, 'answered', { answeredBy: userId, callLegId: leg.callLegId, onPhone: true, forwarded: true })
    if (userId) updatePresence([userId])
    phoneControl(session, 'answer')
    phoneJoined(session, leg)
    return { won: true }
  }
  if (['ended', 'canceled', 'failed', 'busy', 'declined'].includes(p.event)) {
    if (leg.statusId === 'ClsAnswered') return leaveLeg(session, leg, 'CerHangup', userId)
    const refused = p.event === 'busy' || p.event === 'declined'
    closeLeg(leg, refused ? 'ClsDeclined' : p.event === 'failed' ? 'ClsFailed' : 'ClsCanceled',
      refused ? 'CerDeclined' : p.event === 'failed' ? 'CerFailed' : 'CerCanceled')
    bump(session)
    session.update()
    pushState(session, 'left')
    const stillRinging = find(LEG).condition('callSessionId', session.callSessionId).condition('statusId', 'ClsOffered').count()
    if (!stillRinging && session.statusId === 'CssRinging' && session.directionEnumId === 'CdrInbound') {
      phoneControl(session, 'voicemail', { reason: 'noAnswer', stepToken: routeStepToken(session.callSessionId) })
    }
    return {}
  }
  if (p.event === 'held' || p.event === 'resumed') pushState(session, p.event, { callLegId: leg.callLegId })
  return {}
}

/**
 * Internal (Voice.js dialForward): a forwarded leg that was not dialed (refused by the policy or the limits) closes as
 * failed, CerRefused, so it does not count toward the limits.
 */
function closeForward(p) {
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  if (!leg || leg.statusId !== 'ClsOffered') return {}
  closeLeg(leg, 'ClsFailed', 'CerRefused')
  return {}
}

/**
 * Internal (CallHandling.js): a step of an inbound phone call's plan rings: each user (their tabs, Web Push and phones,
 * with a CallUserLog row as callee or ring group member) and each number (a forwarded leg, under the user's participant,
 * or for a ring group's fallback a phone participant with the role CprForward, offered until the SIP engine dials it).
 * The call rings on for ringSeconds. Answers the forwarded legs to dial.
 */
function ringStep(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || session.statusId === 'CssEnded') return { reasonCode: 'callEnded', forwardLegList: [] }
  const now = ec.user.nowTimestamp
  const role = p.role === 'ringGroupMember' ? 'CurRingGroupMember' : p.role === 'queueAgent' ? 'CurQueueAgent' : 'CurCallee'
  const participantFor = (userId) => {
    let participant = participantOf(session.callSessionId, userId)
    if (!participant) participant = makeParticipant(session, userId, 'CprMember', 'CasInvited')
    if (!one(USER_LOG, { callSessionId: session.callSessionId, userId })) setLog(session.callSessionId, userId, { roleEnumId: role, logDate: now })
    return participant
  }
  const users = Array.from(new Set(Array.from(p.userIdList || []).filter((id) => id)))
  for (const userId of users) makeLeg(session, participantFor(userId), 'ClsOffered')
  const forwardLegList = []
  // W8: an end-to-end encrypted call rings no numbers (a user's mobile, a forward): a phone cannot decrypt it
  const numbers = Array.from(p.numberList || [])
  if (isE2ee(session) && numbers.length) {
    ec.logger.info(`Call ${session.callSessionId} is end-to-end encrypted: ${numbers.length} forwarded number(s) not rung`)
    numbers.length = 0
  }
  for (const n of numbers) {
    let participant
    if (n.userId) participant = participantFor(n.userId)
    else {
      participant = makePhoneParticipant(session, n.number, 'CasInvited')
      participant.set('roleEnumId', 'CprForward')
      participant.update()
    }
    const leg = makeLeg(session, participant, 'ClsOffered', 'CltPstn')
    leg.set('phoneNumber', n.number)
    leg.update()
    forwardLegList.push({ callLegId: leg.callLegId, number: n.number, userId: n.userId || null, byAdmin: !!n.byAdmin })
  }
  session.set('ringExpireDate', new Date(nowMs() + Math.max(Number(p.ringSeconds) || ringSeconds(), 10) * 1000))
  if (session.statusId !== 'CssActive') session.set('statusId', 'CssRinging')
  bump(session)
  session.update()
  const caller = participantsOf(session.callSessionId).find((x) => x.identityKindEnumId === 'CikPhone' && x.roleEnumId !== 'CprForward')
  const callerLeg = caller ? rows(LEG, { callSessionId: session.callSessionId, callParticipantId: caller.callParticipantId })[0] : null
  ring(session, users, null, p.displayName || caller?.displayName || null, callerLeg?.phoneNumber || null)
  return { forwardLegList }
}

/**
 * Internal (CallHandling.js advance): a step is over: its offers that still ring end (the tabs, phones and forwarded
 * numbers), and the users rung missed it. reasonCode answered when someone answered first.
 */
function closeOffers(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || session.statusId === 'CssEnded') return { reasonCode: 'callEnded' }
  if (localAnsweredCount(session.callSessionId)) return { reasonCode: 'answered' }
  const missed = []
  for (const offered of rows(LEG, { callSessionId: session.callSessionId, statusId: 'ClsOffered' })) {
    if (offered.legTypeEnumId === 'CltPstn' && !isForwardLeg(offered)) continue
    closeLeg(offered, 'ClsTimedOut', 'CerNoAnswer')
    if (isDeviceLeg(offered) || isForwardLeg(offered)) sipLegControl(session, offered.callLegId, 'hangup')
  }
  for (const log of rows(USER_LOG, { callSessionId: session.callSessionId })) {
    if (!log.outcomeEnumId) {
      setLog(session.callSessionId, log.userId, { outcomeEnumId: 'CuoMissed' })
      missed.push(log.userId)
    }
  }
  bump(session)
  session.update()
  pushState(session, 'timedOut')
  if (missed.length) {
    ec.service.sync().name('org.moqui.call.CallServices.publish#MissedCounts').parameter('userIdList', missed).disableAuthz().call()
  }
  const caller = participantsOf(session.callSessionId).find((x) => x.identityKindEnumId === 'CikPhone' && x.roleEnumId !== 'CprForward')
  return { displayName: caller?.displayName || null }
}

/**
 * Internal (SipDevices.js receiveDeviceCall, as the phone's user): a call from a phone to other users, as start makes it from
 * a tab, on the media node of the phone's SIP engine, the caller's leg being the phone's.
 */
function startFromDevice(p) {
  preferredNode = p.mediaNodeId || null
  let out
  try {
    out = start({ calleeUserIdList: p.calleeUserIdList, video: false })
  } finally {
    preferredNode = null
  }
  if (!out.callSessionId || !out.callLegId) return out
  deviceCaller({ callLegId: out.callLegId, sipDeviceId: p.sipDeviceId })
  return { callSessionId: out.callSessionId, callLegId: out.callLegId }
}

/** Internal: the caller's leg of a call placed from a phone is that phone's (a CltSipDevice leg). */
function deviceCaller(p) {
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  if (!leg) return { reasonCode: 'notFound' }
  leg.setFields({ legTypeEnumId: 'CltSipDevice', sipDeviceId: p.sipDeviceId, joinedDate: ec.user.nowTimestamp }, true, null, null)
  leg.update()
  return {}
}

// ---------- transfer, add, hold and merge (V5; org.moqui.call.CallTransferServices and CallTransfers.js) ----------

/** Tells the SIP engine of the call's node about one leg, with more than sipLegControl sends, after the commit. */
function sipMessage(session, message) {
  if (!session.mediaNodeId) return
  ec.message.pushErrors()
  try {
    ec.service.sync().name('org.moqui.call.VoiceServices.send#SipControl').parameters({ instanceId: legNode(session, message.callLegId),
      message: Object.assign({ callSessionId: session.callSessionId }, message) }).disableAuthz().call()
    if (ec.message.hasError()) ec.logger.error(`SIP engine not told to ${message.action} leg ${message.callLegId}: ${ec.message.errorsString}`)
  } catch (err) {
    ec.logger.error(`SIP engine not told to ${message.action} leg ${message.callLegId}: ${err && err.message ? err.message : err}`)
  } finally {
    ec.message.clearErrors()
    ec.message.popErrors()
  }
}

/**
 * Internal (CallTransfers.js): a number joins the call as one more far end (an added participant, a transfer's target):
 * a phone participant and its leg, offered until the SIP engine dials it (VoiceServices dialTransfer) and it answers.
 */
function addPhoneLeg(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || session.statusId === 'CssEnded') return { reasonCode: 'callEnded' }
  // W8: a phone number cannot be in an end-to-end encrypted call (CallTransfers.js dialNumber refuses first)
  if (isE2ee(session)) return { reasonCode: 'encrypted' }
  const participant = makePhoneParticipant(session, p.displayName || p.phoneNumber, 'CasInvited')
  const leg = makeLeg(session, participant, 'ClsOffered', 'CltPstn')
  // the user who added it: their limits at once and per day count it (Voice.js dialForward)
  leg.setFields({ phoneNumber: p.phoneNumber, dialedByUserId: p.dialedByUserId || null }, true, null, null)
  leg.update()
  bump(session)
  session.update()
  pushState(session, 'added', { callLegId: leg.callLegId })
  return { callLegId: leg.callLegId, callParticipantId: participant.callParticipantId }
}

/**
 * Internal (CallTransfers.js): the call is offered to users (an added person, a transfer's target): their tabs and phones
 * ring (ringStep). A direct call becomes a group call first, so it does not end when one of its two people leaves.
 */
function offerUsers(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || session.statusId === 'CssEnded') return { reasonCode: 'callEnded' }
  if (session.kindEnumId === 'CskDirect') {
    session.set('kindEnumId', 'CskGroup')
    session.update()
  }
  return ringStep(p)
}

/** Internal (CallTransfers.js): a user's open legs in the call end (a canceled consult's target): offers stop, a leg in it leaves. */
function closeUserLegs(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  const participant = session ? participantOf(session.callSessionId, p.userId) : null
  if (!session || !participant || session.statusId === 'CssEnded') return {}
  for (const leg of rows(LEG, { callParticipantId: participant.callParticipantId })) {
    if (leg.statusId === 'ClsOffered') {
      closeLeg(leg, 'ClsCanceled', 'CerCanceled')
      if (isDeviceLeg(leg) || isForwardLeg(leg)) sipLegControl(session, leg.callLegId, 'hangup')
    } else if (leg.statusId === 'ClsAnswered') {
      if (isDeviceLeg(leg)) sipLegControl(session, leg.callLegId, 'hangup')
      else mediaControl(session, { action: 'closeLeg', callLegId: leg.callLegId })
      closeLeg(leg, 'ClsLeft', 'CerRemoved')
    }
  }
  bump(session)
  session.update()
  pushState(session, 'left', { leftBy: p.userId })
  updatePresence([p.userId])
  return {}
}

/** Internal (CallTransfers.js): a phone leg of the call ends here (a canceled consult's number): the engine hangs it up. */
function closePhoneLeg(p) {
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  const session = leg ? lockSession(leg.callSessionId) : null
  if (!session || !OPEN_LEG.includes(leg.statusId)) return {}
  sipLegControl(session, leg.callLegId, 'hangup')
  closeLeg(leg, leg.statusId === 'ClsAnswered' ? 'ClsLeft' : 'ClsCanceled', leg.statusId === 'ClsAnswered' ? 'CerRemoved' : 'CerCanceled')
  bump(session)
  session.update()
  pushState(session, 'left')
  return {}
}

/**
 * Internal (CallTransfers.js): the transferring user leaves (CerTransferred) with every leg they are in the call with: their
 * tabs', and their phones', which the engine hangs up. The leg given says who: the one the transfer was asked for from, which may
 * have left since while another of theirs stayed. The call goes on with its far end while the transfer's target rings or a queue holds it.
 */
function transferLeave(p) {
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  const session = leg ? lockSession(leg.callSessionId) : null
  const participant = session ? one(PARTICIPANT, { callParticipantId: leg.callParticipantId }) : null
  const theirs = participant ? rows(LEG, { callParticipantId: participant.callParticipantId, statusId: 'ClsAnswered' })
    .filter((other) => isTabLeg(other) || isDeviceLeg(other) || isForwardLeg(other)) : []
  if (!theirs.length) return {}
  for (const other of theirs) {
    if (isTabLeg(other)) mediaControl(session, { action: 'closeLeg', callLegId: other.callLegId })
    else sipLegControl(session, other.callLegId, 'hangup')
    closeLeg(other, 'ClsLeft', 'CerTransferred')
  }
  const userId = participant.userId || null
  if (session.kindEnumId === 'CskPhone' ? phoneCallOver(session) : answeredLegCount(session.callSessionId) === 0) {
    endSession(session, 'CerTransferred')
  } else {
    bump(session)
    session.update()
    pushState(session, 'left', { leftBy: userId, transferred: true })
  }
  if (userId) updatePresence([userId])
  return {}
}

/** Internal (VoiceServices hold#PhoneCall, CallTransfers.js): a leg is on hold (held true) or back: its heldDate, everyone told. */
function setHeld(p) {
  const leg = p.callLegId ? one(LEG, { callLegId: p.callLegId }) : null
  const session = leg ? lockSession(leg.callSessionId) : null
  if (!session || leg.statusId !== 'ClsAnswered') return {}
  const held = p.held === true || p.held === 'true'
  if (!!leg.heldDate === held) return { repeated: true }
  leg.set('heldDate', held ? ec.user.nowTimestamp : null)
  leg.update()
  // a page on hold sends no media: its screen share ends
  if (held) endScreenLegsOf(session.callSessionId, leg.callLegId)
  bump(session)
  session.update()
  pushState(session, held ? 'held' : 'resumed', { callLegId: leg.callLegId })
  return {}
}

/** Internal (CallTransfers.js): a call becomes a meeting (it goes on as long as anyone is in it), or another kind. */
function setKind(p) {
  const session = p.callSessionId ? lockSession(p.callSessionId) : null
  if (!session || session.statusId === 'CssEnded') return { reasonCode: 'callEnded' }
  if (session.kindEnumId !== p.kindEnumId) {
    session.set('kindEnumId', p.kindEnumId)
    bump(session)
    session.update()
    pushState(session, 'converted', { kind: KIND_CODES[p.kindEnumId] || null })
  }
  return { call: view(session, currentUser()) }
}

/**
 * Internal (CallTransfers.js merge#Calls, which checked the user is in both and both are on one media node): the other
 * call's people and legs move into this one, which becomes a meeting. The user's own legs in the other call close (they
 * are in this one). A browser leg that moved is told (push moved) and joins this call's room again with the same leg; a
 * phone leg is moved by its SIP engine (control move) and hears this call's notices (phoneJoined). The other call ends
 * (CerMerged), its media room going with its last leg.
 */
function mergeInto(p) {
  const me = currentUser()
  const target = p.callSessionId ? lockSession(p.callSessionId) : null
  const source = p.fromCallSessionId ? lockSession(p.fromCallSessionId) : null
  if (!target || !source || target.statusId === 'CssEnded' || source.statusId === 'CssEnded') return { reasonCode: 'callEnded' }
  // W8: legs of an encrypted call never move into another call, nor others into one (CallTransfers.js merge refuses first)
  if (isE2ee(target) || isE2ee(source)) return { reasonCode: 'encrypted' }
  const now = ec.user.nowTimestamp
  const moved = []
  // the source call's Assist presenter does not move: its call tab leaves, and its session ends after the commit
  // (plans/archive/Assist-Presenter.md §2.1: one session per call, ended with it)
  for (const leg of rows(LEG, { callSessionId: source.callSessionId, statusId: 'ClsAnswered' }).filter(isBrowserLeg)) {
    leaveLeg(source, leg, 'CerMerged', null)
  }
  for (const participant of participantsOf(source.callSessionId)) {
    const open = rows(LEG, { callParticipantId: participant.callParticipantId }).filter((leg) => OPEN_LEG.includes(leg.statusId))
    if (participant.userId && participant.userId === me) {
      for (const leg of open) {
        if (isDeviceLeg(leg)) sipLegControl(source, leg.callLegId, 'hangup')
        else if (isTabLeg(leg)) mediaControl(source, { action: 'closeLeg', callLegId: leg.callLegId })
        closeLeg(leg, leg.statusId === 'ClsAnswered' ? 'ClsLeft' : 'ClsCanceled', 'CerMerged')
      }
      continue
    }
    if (!open.length) continue
    let into = participant.userId ? participantOf(target.callSessionId, participant.userId) : null
    if (!into) {
      participant.set('callSessionId', target.callSessionId)
      participant.update()
      into = participant
    }
    for (const leg of open) {
      // a phone's media stays on its SIP engine's node, now a leg node of the target call when that is another (W7)
      const phone = leg.legTypeEnumId === 'CltPstn' || isDeviceLeg(leg)
      const node = leg.mediaNodeId || (phone && source.mediaNodeId !== target.mediaNodeId ? source.mediaNodeId : null)
      leg.setFields({ callSessionId: target.callSessionId, callParticipantId: into.callParticipantId, mediaNodeId: node }, true, null, null)
      leg.update()
      for (const conn of rows(CONNECTION, { callLegId: leg.callLegId, statusId: 'CcsActive' })) {
        conn.setFields({ statusId: 'CcsReplaced', closedDate: now }, true, null, null)
        conn.update()
      }
      moved.push({ leg, userId: participant.userId || null })
    }
    const log = participant.userId ? one(USER_LOG, { callSessionId: target.callSessionId, userId: participant.userId }) : null
    if (participant.userId && !log) {
      setLog(target.callSessionId, participant.userId, { roleEnumId: 'CurCallee', outcomeEnumId: 'CuoAnswered', logDate: now })
    } else if (log && !['CuoPlaced', 'CuoAnswered'].includes(log.outcomeEnumId) && open.some((leg) => leg.statusId === 'ClsAnswered')) {
      // missed or declined there before, and in it now: the log says who was in a call (CallGuarded.js heardIn)
      setLog(target.callSessionId, participant.userId, { outcomeEnumId: 'CuoAnswered' })
    }
  }
  target.setFields({ kindEnumId: 'CskMeeting', statusId: 'CssActive', answeredDate: target.answeredDate || now }, true, null, null)
  bump(target)
  target.update()
  // an agent of one call and a guarded account of the other
  guardedJoined(target)
  const movedUsers = new Set()
  for (const { leg, userId } of moved) {
    if (leg.legTypeEnumId === 'CltPstn' || isDeviceLeg(leg)) {
      linkLegNode(target, leg.mediaNodeId)
      sipMessage(target, { action: 'move', callLegId: leg.callLegId, fromCallSessionId: source.callSessionId })
      if (leg.statusId === 'ClsAnswered') phoneJoined(target, leg)
    } else {
      mediaControl(source, { action: 'closeLeg', callLegId: leg.callLegId })
      if (userId) movedUsers.add(userId)
    }
  }
  for (const userId of movedUsers) {
    push([userId], { action: 'moved', callSessionId: source.callSessionId, toCallSessionId: target.callSessionId,
      revision: Number(target.revision || 1), call: view(target, userId) })
  }
  endSession(source, 'CerMerged', true)
  pushState(target, 'merged', { fromCallSessionId: source.callSessionId })
  return { call: view(target, me), movedCount: moved.length }
}

/**
 * The call-context of a call for the current user (§3.3): who its phone caller is and their open records (a screen pop),
 * from the call-context providers of the apps the user may open (ShellServices.call#Providers, as this user: each in
 * its own transaction, one that fails left out and named in failedParts). For a call they may see; a call with no phone
 * far end has no number and asks nobody.
 */
function context(p) {
  const me = currentUser()
  const session = me && p.callSessionId ? one(SESSION, { callSessionId: p.callSessionId }) : null
  if (!session || !canSee(session, me)) return refuse('notFound', 'Call not found')
  const phone = rows(LEG, { callSessionId: session.callSessionId, legTypeEnumId: 'CltPstn' })
    .filter((leg) => leg.phoneNumber && !isForwardLeg(leg)).sort((a, b) => (ms(a.offeredDate) || 0) - (ms(b.offeredDate) || 0))[0]
  const number = phone ? phone.phoneNumber : null
  const out = { number, contactList: [], recordList: [], failedParts: [], unavailable: false }
  if (!number) return out
  const answers = ec.service.sync().name('org.moqui.ui.ShellServices.call#Providers')
    .parameters({ hook: 'call-context', parameters: { number } }).call() || {}
  ec.message.clearErrors()
  out.unavailable = !!answers.unavailable
  out.failedParts = Array.from(answers.failedParts || [])
  for (const answer of Array.from(answers.results || [])) {
    for (const contact of Array.from(answer.contactList || []).slice(0, 10)) {
      out.contactList.push(Object.assign({}, contact, { sourceId: answer.sourceId }))
    }
    for (const record of Array.from(answer.recordList || []).slice(0, 20)) {
      out.recordList.push(Object.assign({}, record, { sourceId: answer.sourceId }))
    }
  }
  return out
}

/** The current user's call preferences kept on the server: alwaysRelay (Settings, Calls). */
function preferences() {
  const me = currentUser()
  if (!me) return refuse('notSignedIn', 'Sign in to see your call settings')
  return { alwaysRelay: alwaysRelays(me), directPathEnabled: directPathOn() }
}

/**
 * Sets the current user's call preferences: alwaysRelay keeps their calls on the media server, so the person they call
 * never sees their network address. It holds from the next call or reconnect; a call on the direct path goes on there.
 */
function setPreferences(p) {
  const me = currentUser()
  if (!me) return refuse('notSignedIn', 'Sign in to change your call settings')
  if (p.alwaysRelay != null && p.alwaysRelay !== '') ec.user.setPreference(ALWAYS_RELAY_PREF, truthy(p.alwaysRelay) ? 'Y' : 'N')
  return preferences()
}

const operations = {
  meetingBoards: p => ec.resource.script('component://framework/service/org/moqui/call/CallBoards.js').list(p),
  createMeetingBoard: p => ec.resource.script('component://framework/service/org/moqui/call/CallBoards.js').create(p),
  boardDrawing: p => ec.resource.script('component://framework/service/org/moqui/call/CallBoards.js').drawing(p,{bump,publishStage}),
  guestBoardIdentity: p => {
    const g = guestOf(p.credential)
    return g ? {callGuestId:g.guest.callGuestId,callSessionId:g.participant.callSessionId,callLinkId:g.guest.callLinkId} : {}
  },
  addScreenLeg,
  changeStage: p => stageRules.change(p, { lockSession, guestOf, mediaControl, bump, refuse, linkOwner }),
  preferences, setPreferences, setShareMode,
  addPhoneLeg, offerUsers, closeUserLegs, closePhoneLeg, transferLeave, setHeld, setKind, mergeInto, context,
  startFromDevice, deviceCaller, ringStep, closeOffers, closeForward,
  refusedTargets: (p) => ({ refusedUserIdList: refusedTargets(Array.from(p.userIdList || [])) }),
  joinAgent, sendAgent, leaveAgent, joinBrowser, leaveBrowser, presentBrowser, noticePresenter, lookChanged, lookFrame,
  // who sees a call, for the scripts of the call's other parts (CallRecordings.js): the session's row and the user
  canSee: (p) => ({ canSee: canSee(p.session, p.userId) }),
  closedTo,
  start, startPhone, phoneEvent, phoneToVoicemail, answer, decline, join, leave, end, move, holdOwn, bind, heartbeat, release, mediaEvent, expire, expireItem, get, active, roomCalls, sendRoomCall,
  registerNode, capabilities, history, countMissed, markMissedSeen, createLink, findLinks, revokeLink, revokeUserLinks, checkToken, openLink,
  guestJoin, guestState, guestBind, guestLeave, admit: (p) => admitOrDeny(p, true), deny: (p) => admitOrDeny(p, false),
  removeParticipant, leaveRoom, iceServers, guestIceServers, registerDevice, setRoomEncryption, deviceRevoked, edgeAllowed, recheckGuarded,
}

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown call operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
