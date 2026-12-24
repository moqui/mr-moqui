// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// People of another network in chat: the actor of one on a bridge and their place in a room, as the bridge services
// (ChatBridgeServices.xml process#InboundItem) and federation (XmppFederation.js) make them. Internal: the callers check
// the room, the mapping and who asks. The locks, always in this order: the bridge's row (a person not seen before), then
// the room's.

const EXTERNAL_USER = 'moqui.chat.ChatExternalUser'
const ACTOR = 'moqui.chat.ChatActor'
const MEMBER = 'moqui.chat.ChatRoomMember'

const { find } = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')

/**
 * The actor (chatActorId) of `externalUserId` on the bridge, made with its external user the first time; its
 * name and avatar kept current. newName: the name of one made here only, left as it is for one known already.
 */
function externalActor(p) {
  const { chatBridgeId, externalUserId, displayName, avatarUrl } = p
  const now = ec.user.nowTimestamp
  // A first sender is made under the bridge lock. Limit the lookup so the second read
  // after waiting for another creator does not reuse a cached empty list.
  const findExternal = () => find(EXTERNAL_USER).condition('chatBridgeId', chatBridgeId).condition('externalUserId', externalUserId).limit(1).one()
  let externalUser = findExternal()
  if (!externalUser) {
    // Serialize creators but allow a concurrent ChatRoomBridge insert to check its foreign key.
    // That insert can hold the ChatUserState lock this sender's join needs.
    find('moqui.chat.ChatBridge').condition('chatBridgeId', chatBridgeId).selectField('chatBridgeId').forNoKeyUpdate(true).one()
    externalUser = findExternal()
  }
  if (!externalUser) {
    externalUser = ec.entity.makeValue(EXTERNAL_USER)
    externalUser.setSequencedIdPrimary()
    externalUser.setFields({ chatBridgeId, externalUserId, displayName: displayName || p.newName, avatarUrl, createdDate: now }, true, null, null)
    externalUser.create()
  } else if ((displayName && displayName !== externalUser.displayName) || (avatarUrl && avatarUrl !== externalUser.avatarUrl)) {
    if (displayName) externalUser.set('displayName', displayName)
    if (avatarUrl) externalUser.set('avatarUrl', avatarUrl)
    externalUser.update()
  }
  let actor = Array.from(find(ACTOR).condition('chatExternalUserId', externalUser.chatExternalUserId).list())[0]
  if (!actor) {
    actor = ec.entity.makeValue(ACTOR)
    actor.setSequencedIdPrimary()
    actor.setFields({ kindEnumId: 'CakExternal', chatExternalUserId: externalUser.chatExternalUserId, createdDate: now }, true, null, null)
    actor.create()
  }
  return { chatActorId: actor.chatActorId }
}

/**
 * The external actor a member of the room, with its join event, when it has no member row or (`comeBack`) left without
 * being taken out. `sentDate`: the time an old message's sender joins at. Out: removed when a member took them out.
 */
function ensureMember(p) {
  const { chatRoomId, chatActorId, chatBridgeId } = p
  // as add#Member: the room's row lock, then a look again, so two first items make one member
  const room = find('moqui.chat.ChatRoom').condition('chatRoomId', chatRoomId).forUpdate(true).one()
  let member = find(MEMBER).condition('chatRoomId', chatRoomId).condition('chatActorId', chatActorId).forUpdate(true).one()
  if (member && !member.leftDate) return {}
  if (member && (member.removedByUserId || !p.comeBack)) return { removed: true }
  const fields = { roleEnumId: 'CmrMember', joinedDate: ec.user.nowTimestamp, lastReadEventSeq: Number(room.lastEventSeq || 0) }
  if (member) {
    member.setFields(Object.assign({ leftDate: null }, fields), true, null, null)
    member.update()
  } else {
    member = ec.entity.makeValue(MEMBER)
    member.setFields(Object.assign({ chatRoomId, chatActorId, userId: null, notificationLevelEnumId: 'CnlNone', isPinned: 'N', isMuted: 'N' }, fields),
      true, null, null)
    member.create()
  }
  ec.service.sync().name('org.moqui.chat.ChatServices.append#Event').parameters({ chatRoomId, eventTypeEnumId: 'CetMembership',
    senderActorId: chatActorId, content: { action: 'join', chatActorId, external: true }, sentDate: p.sentDate ?? null,
    sourceChatBridgeId: chatBridgeId }).disableAuthz().call()
  return {}
}

const operations = { externalActor, ensureMember }

function execute(op, parameters) {
  if (!operations[op]) throw new Error('Unknown external chat operation ' + op)
  return operations[op](parameters) || {}
}

;({ execute })
