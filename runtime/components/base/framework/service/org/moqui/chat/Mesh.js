// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Mesh's services (org.moqui.chat.MeshServices; plans/archive/Chat-Mesh.md §4.2, §4.3, CM3;
// docs/interfaces/Chat-Mesh.md). The adapter is crates/moqui-channels/src/mesh: it holds the radio's connection, reads
// each direct message's line and calls the internal operations here with authorization off. A radio is a ChatBridge of
// a mesh network's type (NETWORKS: CbtMeshCore, adapter meshcore; CbtMeshtastic, adapter meshtastic, a radio running
// Meshtastic through the helper the operator installed, CM11b) and its MeshRadio row, which names its network. A
// registered address is of its radio's network (ChatAddress.networkEnumId): a key heard by one network's radio is never
// another network's address.
//
// - The user's own (Settings › Chat › Mesh): getMine (their addresses, follows and the current link code), createCode
//   (a new one-time code), unlinkMine (an address, at once, with its follows), endMyFollow.
// - Internal (the adapter): findSender (who a key is: a registered address's user, or the external actor of a key
//   linked to no one, with its follows), linkAddress (a code from a radio), storeFollow, endFollow, setQuiet, postLine
//   (a line to a followed room: as the user with its CeoInbound mapping, or through ingest#Event as the external actor),
//   openFollowedRoom (run as the user: their room with the node, or a direct room with a person, followed),
//   findAddresses (the keys a radio keeps as contacts).
// - An mr-moqui app's radio (plans/archive/Chat-Mesh.md §4.7, CM9): clientMesh (what the client config gives an app:
//   the server's radios, the user's addresses, their follows' tags and the keys of the people of their direct rooms),
//   fileDirect (messages two apps carried radio to radio with no server, filed once IP returns).
// - Administration (ChatBridgeAdmin): findRadios, storeRadio (a TCP host is local unless chat/mesh@tcp-public-hosts),
//   sendTest, addExternalMember (a heard radio's key into a room).
//
// A follow is a room mapping of the radio's bridge of its own (ChatRoomBridge, externalRoomId follow:(key)#(chatRoomId),
// memberChatActorId the follower's actor), so the room's messages reach the radio through the delivery queue, never the
// follower's own; its MeshFollow row keeps its tag, quiet time and last use.

/** The mesh networks (crates/moqui-channels/src/mesh/drivers): each one's bridge type and adapter, its radios' TCP
 *  port by default, its direct text limit (its traits; a connected radio writes its own to MeshRadio.directTextMax) and
 *  whether its radio is driven through a helper the operator installs. */
const NETWORKS = {
    MnMeshCore: {bridgeType: "CbtMeshCore", adapter: "meshcore", port: 5000, directMax: 160, helper: null},
    MnMeshtastic: {bridgeType: "CbtMeshtastic", adapter: "meshtastic", port: 4403, directMax: 200, helper: "moqui-gpl-helper"}
}
/** The network of a radio added with none named, and of an address linked through no bridge. */
const DEFAULT_NETWORK = "MnMeshCore"
const NETWORK_IDS = Object.keys(NETWORKS)
const BRIDGE_TYPES = NETWORK_IDS.map(id => NETWORKS[id].bridgeType)
const BRIDGE = "moqui.chat.ChatBridge"
const RADIO = "moqui.chat.MeshRadio"
// what the node holding a radio last read of it (D4), written by the adapter and the test request, never on RADIO
const RADIO_STATE = "moqui.chat.MeshRadioState"
// a radio with its state, for the reads that show both
const RADIO_AND_STATE = "moqui.chat.MeshRadioAndState"
const ADDRESS = "moqui.chat.ChatAddress"
const CODE = "moqui.chat.ChatAddressLinkCode"
const FOLLOW = "moqui.chat.MeshFollow"
const MAPPING = "moqui.chat.ChatRoomBridge"
const ROOM = "moqui.chat.ChatRoom"
const MEMBER = "moqui.chat.ChatRoomMember"
const ACTOR = "moqui.chat.ChatActor"
const EXTERNAL_USER = "moqui.chat.ChatExternalUser"
const EXTERNAL = "moqui.chat.ChatEventExternal"
const ACCOUNT = "moqui.security.UserAccount"
const CODE_MINUTES = 15
const CODE_DIGITS = 8
const MAX_FOLLOWS = 20
const NODE_USER = "_NODE_"
/** The most names a person lookup answers when the name is not one person's. */
const MATCHES_SHOWN = 3

/** What a link code is kept as: its SHA-256, never the digits. */
const codeHash = code => String(ec.resource.digestText(String(code), "sha256"))

const find = entity => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()
const {blank, nowMillis: nowMs} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const L = text => ec.l10n.localize(text)
const millis = value => (value == null || value === "" ? null : Number(value))
/** A number of a decimal field (a host decimal, not a JavaScript number), or null. */
const decimalNumber = value => (value == null ? null : typeof value === "object" ? value.toNumber() : Number(value))

function refuse(reasonCode, text) {
    ec.message.addError(L(text))
    return {reasonCode}
}

/** A key as the adapter gives it: 64 lower-case hex digits (a MeshCore public key). */
function keyOf(value) {
    const key = String(value || "")
        .trim()
        .toLowerCase()
    return /^[0-9a-f]{64}$/.test(key) ? key : null
}

/** The key's first 8 bytes in groups of 4 hex digits, as a person compares it with their radio's. */
function fingerprintOf(key) {
    return (
        String(key || "")
            .slice(0, 16)
            .match(/.{1,4}/g)
            ?.join(" ") || ""
    )
}

function accountName(userId) {
    const account = userId ? one(ACCOUNT, {userId}) : null
    return account ? account.userFullName || account.username || userId : userId
}

/** The network of a bridge type, or null for one not a mesh's. */
const networkOfType = typeEnumId => NETWORK_IDS.find(id => NETWORKS[id].bridgeType === typeEnumId) || null

/** The network of bridge `bridgeId`'s radio: its MeshRadio's, else its bridge type's; null for no mesh bridge. */
function networkOfBridge(bridgeId) {
    if (blank(bridgeId)) return null
    const radio = Array.from(find(RADIO).condition("chatBridgeId", bridgeId).list())[0]
    if (radio && NETWORKS[radio.networkEnumId]) return radio.networkEnumId
    const bridge = one(BRIDGE, {chatBridgeId: bridgeId})
    return bridge ? networkOfType(bridge.typeEnumId) : null
}

/** The active address of a key on `network` (on any mesh network when none), if a user linked it. */
function addressOf(key, network) {
    return (
        Array.from(
            find(ADDRESS)
                .condition("networkEnumId", "in", network ? [network] : NETWORK_IDS)
                .condition("externalKey", key)
                .condition("thruDate", null)
                .list()
        )[0] || null
    )
}

/** The external actor of a key on a bridge (made by its first ingested message), if any. */
function externalActorOf(bridgeId, key) {
    const external = Array.from(find(EXTERNAL_USER).condition({chatBridgeId: bridgeId, externalUserId: key}).list())[0]
    if (!external) return null
    return Array.from(find(ACTOR).condition("chatExternalUserId", external.chatExternalUserId).list())[0]?.chatActorId || null
}

/** A local user's actor id, made on first use. */
function localActorOf(userId) {
    const out =
        ec.service
            .sync()
            .name("org.moqui.chat.ChatServices.get#LocalActors")
            .parameter("userIdList", [userId])
            .disableAuthz()
            .call() || {}
    return (out.actorMap || {})[userId] || userId
}

/** Who a key is on a bridge: {address, userId, actorId}. */
function senderOf(bridgeId, key) {
    const address = addressOf(key, networkOfBridge(bridgeId))
    if (address) return {address, userId: address.userId, actorId: localActorOf(address.userId)}
    return {address: null, userId: null, actorId: externalActorOf(bridgeId, key)}
}

function isMember(chatRoomId, actorId) {
    if (!actorId) return false
    const member = one(MEMBER, {chatRoomId, chatActorId: actorId})
    return !!member && !member.leftDate
}

/** The name a follower sees for a room: its name, else (a direct room) its other members'. */
function roomNameOf(room, actorId) {
    if (!room) return ""
    if (room.roomName) return room.roomName
    const others = Array.from(find(MEMBER).condition("chatRoomId", room.chatRoomId).condition("leftDate", null).list())
        .filter(row => row.chatActorId !== actorId)
        .map(row => (row.userId === NODE_USER ? "Node" : row.userId ? accountName(row.userId) : row.chatActorId))
    return others.join(", ") || room.chatRoomId
}

function followsOf(bridgeId, key) {
    return Array.from(
        find(FOLLOW).condition({chatBridgeId: bridgeId, externalKey: key}).condition("thruDate", null).orderBy("tagNum").list()
    )
}

function followView(row, actorId) {
    const room = one(ROOM, {chatRoomId: row.chatRoomId})
    // what goes out on it (CM4): its mapping's filter and digest, which the follower sets
    const mapping = row.chatRoomBridgeId ? one(MAPPING, {chatRoomBridgeId: row.chatRoomBridgeId}) : null
    return {
        meshFollowId: row.meshFollowId,
        tagNum: Number(row.tagNum),
        chatRoomId: row.chatRoomId,
        roomName: roomNameOf(room, actorId),
        chatRoomBridgeId: row.chatRoomBridgeId,
        quietUntil: millis(row.quietUntil),
        lastUsedDate: millis(row.lastUsedDate),
        filterEnumId: mapping?.filterEnumId || "CrfAll",
        digestMinutes: mapping?.digestMinutes == null ? 0 : Number(mapping.digestMinutes)
    }
}

/** End a follow and its room mapping (nothing more goes to the radio on it). */
function endFollowRow(row) {
    const now = ec.user.nowTimestamp
    row.set("thruDate", now)
    row.update()
    if (row.chatRoomBridgeId)
        find(MAPPING).condition("chatRoomBridgeId", row.chatRoomBridgeId).condition("thruDate", null).updateAll({thruDate: now})
}

// ---------- the user's own: Settings › Chat › Mesh ----------

function getMine() {
    const userId = ec.user.userId
    const out = {enabled: false, radioList: [], addressList: [], followList: [], codeExpireDate: null}
    if (!userId) return out
    const bridges = Array.from(find(BRIDGE).condition("typeEnumId", "in", BRIDGE_TYPES).list()).filter(
        row => row.statusId !== "CbsDisabled"
    )
    const radios = bridges.length
        ? Array.from(
              find(RADIO)
                  .condition(
                      "chatBridgeId",
                      "in",
                      bridges.map(row => row.chatBridgeId)
                  )
                  .list()
          )
        : []
    out.radioList = radios.map(row => ({
        name: row.radioName || bridges.find(b => b.chatBridgeId === row.chatBridgeId)?.name || "",
        fingerprint: row.publicKey ? fingerprintOf(row.publicKey) : ""
    }))
    const addresses = Array.from(
        find(ADDRESS)
            .condition("userId", userId)
            .condition("networkEnumId", "in", NETWORK_IDS)
            .condition("thruDate", null)
            .orderBy("linkedDate")
            .list()
    )
    out.addressList = addresses.map(row => ({
        chatAddressId: row.chatAddressId,
        addressName: row.addressName || "",
        fingerprint: row.fingerprint || "",
        linkedDate: millis(row.linkedDate),
        lastHeardDate: millis(row.lastHeardDate),
        allowPeer: row.allowPeer === "Y"
    }))
    const actorId = userId
    for (const address of addresses) {
        for (const row of Array.from(
            find(FOLLOW).condition("chatAddressId", address.chatAddressId).condition("thruDate", null).orderBy("tagNum").list()
        )) {
            out.followList.push(
                Object.assign(followView(row, actorId), {addressName: address.addressName || address.fingerprint})
            )
        }
    }
    const code = Array.from(
        find(CODE)
            .condition({userId, usedDate: null})
            .condition("expireDate", "greater", ec.user.nowTimestamp)
            .orderBy("-createdDate")
            .limit(1)
            .list()
    )[0]
    if (code) {
        out.codeExpireDate = millis(code.expireDate)
    }
    out.enabled = radios.length > 0 || addresses.length > 0
    return out
}

function createCode() {
    const userId = ec.user.userId
    if (!userId) return refuse("notSignedIn", "Sign in first")
    // a sign-in in the last five minutes: refused, the service adds its error and the X-Moqui-Reauth header, so a form asks
    // and sends again. It is asked of a signed-in user also here, where authorization is off: a call does not pass that on
    if (ec.service.sync().name("org.moqui.sso.RecentAuthServices.require#RecentAuth").call()?.recent !== true)
        return {reasonCode: "reauthRequired"}
    const now = ec.user.nowTimestamp
    // a new code replaces the earlier ones not yet used
    find(CODE).condition({userId, usedDate: null}).condition("expireDate", "greater", now).updateAll({expireDate: now})
    let code = null
    for (let tries = 0; tries < 10 && !code; tries++) {
        const candidate = String(ec.user.randomCode(CODE_DIGITS))
        if (
            !find(CODE)
                .condition({codeHash: codeHash(candidate), usedDate: null})
                .condition("expireDate", "greater", now)
                .count()
        )
            code = candidate
    }
    if (!code) return refuse("noCode", "No code could be made: try again")
    const row = ec.entity.makeValue(CODE)
    row.setSequencedIdPrimary()
    const expire = new Date(nowMs() + CODE_MINUTES * 60000)
    row.setFields(
        // a code links a radio of any mesh network: the address takes the network of the radio it came through
        {codeHash: codeHash(code), userId, networkEnumId: null, createdDate: now, expireDate: expire},
        true,
        null,
        null
    )
    row.create()
    return {linkCode: code, codeExpireDate: expire.getTime()}
}

function unlinkMine(p) {
    const address = one(ADDRESS, {chatAddressId: p.chatAddressId})
    if (!address || address.thruDate || (address.userId !== ec.user.userId && !ec.user.hasPermission("ChatBridgeAdmin")))
        return refuse("notFound", "No such address")
    return {endedCount: endAddress(address)}
}

/** End an address, at once: its radio is a stranger's again, its follows and its command key end. The follows ended. */
function endAddress(address) {
    address.setFields({thruDate: ec.user.nowTimestamp, commandKey: null, commandLoginKey: null}, true, null, null)
    address.update()
    let ended = 0
    for (const row of Array.from(
        find(FOLLOW).condition("chatAddressId", address.chatAddressId).condition("thruDate", null).list()
    )) {
        endFollowRow(row)
        ended++
    }
    return ended
}

/** Internal (admin/Identity.js, where an account's access ends): unlink the radios of userId, or the one chatAddressId, and
 *  with them all the link code not used yet. The addresses ended. Who may do it is the caller's to check. */
function revokeUserAddresses(p) {
    if (!p.userId) throw new Error("userId is required")
    let addresses = find(ADDRESS).condition("userId", p.userId).condition("thruDate", null)
    if (p.chatAddressId) addresses = addresses.condition("chatAddressId", p.chatAddressId)
    else {
        const now = ec.user.nowTimestamp
        find(CODE).condition({userId: p.userId, usedDate: null}).condition("expireDate", "greater", now).updateAll({expireDate: now})
    }
    // not the whole rows, which have the apps' command keys
    const rows = Array.from(addresses.selectField("chatAddressId").list())
    for (const address of rows) endAddress(address)
    return {revokedCount: rows.length}
}

function endMyFollow(p) {
    const row = one(FOLLOW, {meshFollowId: p.meshFollowId})
    const address = row?.chatAddressId ? one(ADDRESS, {chatAddressId: row.chatAddressId}) : null
    if (!row || row.thruDate || !address || (address.userId !== ec.user.userId && !ec.user.hasPermission("ChatBridgeAdmin")))
        return refuse("notFound", "No such follow")
    endFollowRow(row)
    return {}
}

// ---------- internal: the adapter ----------

function findSender(p) {
    const key = keyOf(p.externalKey)
    if (!key) return {reasonCode: "badKey"}
    const sender = senderOf(p.chatBridgeId, key)
    const out = {
        linked: !!sender.address,
        chatAddressId: sender.address?.chatAddressId || null,
        userId: sender.userId,
        userName: sender.userId ? accountName(sender.userId) : null,
        chatActorId: sender.actorId,
        accountOpen: false,
        followList: [],
        memberRoomCount: 0
    }
    if (sender.address) {
        const account = one(ACCOUNT, {userId: sender.userId})
        out.accountOpen = !!account && !!ec.user.accountOpen(account.username)
        sender.address.set("lastHeardDate", ec.user.nowTimestamp)
        sender.address.update()
    }
    if (sender.actorId) {
        out.followList = followsOf(p.chatBridgeId, key).map(row =>
            Object.assign(followView(row, sender.actorId), {member: isMember(row.chatRoomId, sender.actorId)})
        )
        out.memberRoomCount = find(MEMBER).condition("chatActorId", sender.actorId).condition("leftDate", null).count()
    }
    return out
}

function linkAddress(p) {
    const key = keyOf(p.externalKey)
    const given = String(p.linkCode || "").trim()
    if (!key || !/^[0-9]{8}$/.test(given)) return {reasonCode: "badCode"}
    const code = Array.from(
        find(CODE)
            .condition({codeHash: codeHash(given), usedDate: null})
            .condition("expireDate", "greater", ec.user.nowTimestamp)
            // held until it is used below: of two radios that send it at once the second waits, and finds it used
            .forUpdate(true)
            .list()
    )[0]
    if (!code || code.usedDate) return {reasonCode: "badCode"}
    // the network of the radio the code came through
    const network = networkOfBridge(p.chatBridgeId) || DEFAULT_NETWORK
    const known = addressOf(key, network)
    if (known)
        return {
            reasonCode: known.userId === code.userId ? "linkedAlready" : "keyLinked",
            userId: known.userId,
            userName: accountName(known.userId)
        }
    const account = one(ACCOUNT, {userId: code.userId})
    if (!account || !ec.user.accountOpen(account.username)) return {reasonCode: "badCode"}
    const now = ec.user.nowTimestamp
    const address = ec.entity.makeValue(ADDRESS)
    address.setSequencedIdPrimary()
    address.setFields(
        {
            userId: code.userId,
            networkEnumId: network,
            externalKey: key,
            addressName: String(p.addressName || "").slice(0, 60) || null,
            fingerprint: fingerprintOf(key),
            chatBridgeId: p.chatBridgeId || null,
            linkedDate: now,
            lastHeardDate: now
        },
        true,
        null,
        null
    )
    address.create()
    code.set("usedDate", now)
    code.set("chatAddressId", address.chatAddressId)
    code.update()
    return {
        reasonCode: null,
        chatAddressId: address.chatAddressId,
        userId: code.userId,
        userName: accountName(code.userId),
        fingerprint: address.fingerprint
    }
}

/** The room a follower means by a name: among the rooms its actor is a current member of, the one named so (exact,
 *  then the start of a word, then anywhere in the name). */
function matchRoom(actorId, wanted) {
    const name = String(wanted || "")
        .trim()
        .toLowerCase()
    if (!name) return {reasonCode: "notFound"}
    const ids = Array.from(find(MEMBER).condition("chatActorId", actorId).condition("leftDate", null).list()).map(
        row => row.chatRoomId
    )
    if (!ids.length) return {reasonCode: "notFound"}
    const rooms = Array.from(find(ROOM).condition("chatRoomId", "in", ids).condition("archivedDate", null).list()).map(room => ({
        room,
        name: roomNameOf(room, actorId)
    }))
    const lower = entry => entry.name.toLowerCase()
    for (const test of [
        entry => lower(entry) === name,
        entry =>
            lower(entry)
                .split(/[\s,]+/)
                .some(word => word.startsWith(name)) || lower(entry).startsWith(name),
        entry => lower(entry).includes(name)
    ]) {
        const found = rooms.filter(test)
        if (found.length === 1) return {room: found[0].room}
        if (found.length > 1) return {reasonCode: "ambiguous", matchList: found.slice(0, 5).map(entry => entry.name)}
    }
    return {reasonCode: "notFound"}
}

function storeFollow(p) {
    const key = keyOf(p.externalKey)
    if (!key) return {reasonCode: "badKey"}
    const sender = senderOf(p.chatBridgeId, key)
    if (!sender.actorId) return {reasonCode: "notFound"}
    let room = null
    if (!blank(p.chatRoomId)) room = one(ROOM, {chatRoomId: p.chatRoomId})
    else {
        const matched = matchRoom(sender.actorId, p.roomName)
        if (!matched.room) return {reasonCode: matched.reasonCode, matchList: matched.matchList || []}
        room = matched.room
    }
    if (!room || room.archivedDate || !isMember(room.chatRoomId, sender.actorId)) return {reasonCode: "notFound"}
    // what the room keeps from the server's eyes, or deletes on a timer, does not go on the mesh
    if (room.encrypted === "Y") return {reasonCode: "encryptedRoom", roomName: roomNameOf(room, sender.actorId)}
    const timer = ec.resource
        .script("component://framework/service/org/moqui/chat/ChatExpiry.js")
        .execute("checkBridge", {chatRoomId: room.chatRoomId}).reasonCode
    if (timer) {
        ec.message.clearErrors()
        return {reasonCode: timer, roomName: roomNameOf(room, sender.actorId)}
    }
    const follows = followsOf(p.chatBridgeId, key)
    const known = follows.find(row => row.chatRoomId === room.chatRoomId)
    if (known) return Object.assign(followView(known, sender.actorId), {created: false, reasonCode: null})
    if (follows.length >= MAX_FOLLOWS) return {reasonCode: "tooMany"}
    let tag = p.tagNum != null && p.tagNum !== "" ? Number(p.tagNum) : null
    if (tag == null || follows.some(row => Number(row.tagNum) === tag)) {
        tag = 1
        while (follows.some(row => Number(row.tagNum) === tag)) tag++
    }
    const now = ec.user.nowTimestamp
    const externalRoomId = `follow:${key}#${room.chatRoomId}`
    let mapping = Array.from(
        find(MAPPING).condition({chatBridgeId: p.chatBridgeId, externalRoomId}).condition("thruDate", null).list()
    )[0]
    if (!mapping) {
        mapping = ec.entity.makeValue(MAPPING)
        mapping.setSequencedIdPrimary()
        mapping.setFields(
            {
                chatRoomId: room.chatRoomId,
                chatBridgeId: p.chatBridgeId,
                externalRoomId,
                externalRoomName: "Mesh " + fingerprintOf(key),
                directionEnumId: "CrbBoth",
                fromDate: now,
                memberChatActorId: sender.actorId
            },
            true,
            null,
            null
        )
        mapping.create()
    }
    const row = ec.entity.makeValue(FOLLOW)
    row.setSequencedIdPrimary()
    row.setFields(
        {
            chatBridgeId: p.chatBridgeId,
            externalKey: key,
            chatAddressId: sender.address?.chatAddressId || null,
            chatActorId: sender.actorId,
            chatRoomId: room.chatRoomId,
            chatRoomBridgeId: mapping.chatRoomBridgeId,
            tagNum: tag,
            fromDate: now
        },
        true,
        null,
        null
    )
    row.create()
    return Object.assign(followView(row, sender.actorId), {created: true, reasonCode: null})
}

function endFollow(p) {
    const key = keyOf(p.externalKey)
    if (!key) return {reasonCode: "badKey"}
    const row = followsOf(p.chatBridgeId, key).find(follow => Number(follow.tagNum) === Number(p.tagNum))
    if (!row) return {reasonCode: "notFound"}
    const view = followView(row, row.chatActorId)
    endFollowRow(row)
    return {reasonCode: null, roomName: view.roomName, tagNum: view.tagNum}
}

function setQuiet(p) {
    const key = keyOf(p.externalKey)
    if (!key) return {reasonCode: "badKey"}
    const rows = followsOf(p.chatBridgeId, key).filter(
        row => p.tagNum == null || p.tagNum === "" || Number(row.tagNum) === Number(p.tagNum)
    )
    if (!rows.length) return {reasonCode: "notFound"}
    const minutes = Number(p.minutes || 0)
    const until = minutes > 0 ? new Date(nowMs() + minutes * 60000) : null
    for (const row of rows) {
        row.set("quietUntil", until)
        row.update()
    }
    return {reasonCode: null, quietUntil: until ? until.getTime() : null, followCount: rows.length}
}

function postLine(p) {
    const key = keyOf(p.externalKey)
    const text = String(p.text || "").trim()
    if (!key || !text) return {outcome: "rejected", reasonCode: "malformed"}
    const sender = senderOf(p.chatBridgeId, key)
    const follows = followsOf(p.chatBridgeId, key)
    const tagged = p.tagNum != null && p.tagNum !== ""
    let follow = null
    if (tagged) follow = follows.find(row => Number(row.tagNum) === Number(p.tagNum))
    else
        follow = follows
            .slice()
            .sort(
                (a, b) =>
                    (millis(b.lastUsedDate) || millis(b.fromDate) || 0) - (millis(a.lastUsedDate) || millis(a.fromDate) || 0)
            )[0]
    if (!follow) return {outcome: "rejected", reasonCode: tagged ? "noTag" : "noRoom"}
    const room = one(ROOM, {chatRoomId: follow.chatRoomId})
    const roomName = roomNameOf(room, sender.actorId)
    const mapping = one(MAPPING, {chatRoomBridgeId: follow.chatRoomBridgeId})
    if (
        !room ||
        !mapping ||
        mapping.thruDate ||
        !isMember(follow.chatRoomId, sender.actorId) ||
        follow.chatActorId !== sender.actorId
    ) {
        // taken out of the room, or the key changed hands: the follow ends, in a transaction of its own
        ec.transaction.runRequireNew(30, "A mesh follow was not ended", () => endFollowRow(follow))
        return {outcome: "rejected", reasonCode: "notMember", roomName, tagNum: Number(follow.tagNum)}
    }
    const externalEventId = String(p.externalEventId || "")
    if (!/^[A-Za-z0-9_.:-]{1,128}$/.test(externalEventId)) return {outcome: "rejected", reasonCode: "malformed"}
    const out = {chatRoomId: follow.chatRoomId, roomName, tagNum: Number(follow.tagNum)}
    // a message of the key's posted before, in whichever of its rooms (the one used last, or a tag, may be another now)
    const knownOf = () =>
        Array.from(
            find(EXTERNAL)
                .condition({chatBridgeId: p.chatBridgeId, externalEventId})
                .condition("externalRoomId", "like", `follow:${key}#%`)
                .useCache(false)
                .list()
        )[0]
    const duplicateOf = known =>
        known.chatRoomId === follow.chatRoomId
            ? Object.assign(out, {outcome: "duplicate", eventSeq: known.eventSeq ?? null})
            : {outcome: "duplicate", eventSeq: known.eventSeq ?? null, chatRoomId: known.chatRoomId}
    // an app's line (plans/archive/Chat-Mesh.md §4.7) carries mesh.<ref>, so its later send over IP is a duplicate
    const clientRef = blank(p.clientRef) ? null : String(p.clientRef)
    if (clientRef && !/^[A-Za-z0-9_.:-]{1,64}$/.test(clientRef)) return {outcome: "rejected", reasonCode: "malformed"}
    if (sender.address) {
        // a registered address posts as its user (plans/archive/Chat-Mesh.md §4.3), its CeoInbound mapping written
        // first in the message's transaction, so the bridge is the message's origin wherever it is read (a chat
        // command's sender rule)
        const account = one(ACCOUNT, {userId: sender.userId})
        if (!account || !ec.user.accountOpen(account.username))
            return Object.assign(out, {outcome: "rejected", reasonCode: "accountClosed"})
        const began = ec.transaction.begin(null)
        try {
            const known = knownOf()
            if (known) {
                ec.transaction.commit(began)
                return duplicateOf(known)
            }
            const now = ec.user.nowTimestamp
            const external = ec.entity.makeValue(EXTERNAL)
            external.setSequencedIdPrimary()
            external.setFields(
                {
                    chatRoomId: follow.chatRoomId,
                    chatBridgeId: p.chatBridgeId,
                    chatRoomBridgeId: mapping.chatRoomBridgeId,
                    externalRoomId: mapping.externalRoomId,
                    externalEventId,
                    originEnumId: "CeoInbound",
                    originDate:
                        p.originDate != null && !Number.isNaN(Number(p.originDate)) ? new Date(Number(p.originDate)) : now,
                    createdDate: now
                },
                true,
                null,
                null
            )
            external.create()
            const escape = value =>
                String(value).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;")
            const sent =
                ec.service
                    .sync()
                    .name("org.moqui.chat.ChatServices.send#Message")
                    .parameters({
                        chatRoomId: follow.chatRoomId,
                        senderUserId: sender.userId,
                        clientRef,
                        body: "<p>" + escape(text).replace(/\r?\n/g, "<br>") + "</p>"
                    })
                    .disableAuthz()
                    .call() || {}
            if (ec.message.hasError()) {
                ec.transaction.rollback(began, "A line from a mesh radio was refused", null)
                return Object.assign(out, {outcome: "rejected", reasonCode: sent.reasonCode || "refused"})
            }
            if (sent.duplicate) {
                // the app's message posted before (by the mesh with another timestamp, or over IP): not again
                ec.transaction.rollback(began, "A line from a mesh radio was posted before", null)
                return Object.assign(out, {outcome: "duplicate", eventSeq: sent.eventSeq ?? null})
            }
            external.set("eventSeq", sent.eventSeq)
            external.update()
            follow.set("lastUsedDate", ec.user.nowTimestamp)
            follow.update()
            out.eventSeq = sent.eventSeq
            out.outcome = "accepted"
            ec.transaction.commit(began)
        } catch (err) {
            ec.transaction.rollback(began, "A line from a mesh radio was not posted", err)
            // the same message posted by another worker at once in the same room: the unique key (bridge, room, event) of
            // its mapping stopped this one. Two workers with it for two rooms of the key at once each post it
            const raced = knownOf()
            if (raced) {
                ec.message.clearErrors()
                return duplicateOf(raced)
            }
            throw err
        }
        return out
    } else {
        const known = knownOf()
        if (known) return duplicateOf(known)
        // a key linked to no one is an external actor of the bridge, in the rooms it was added to: the bridge layer's input
        const ingested =
            ec.service
                .sync()
                .name("org.moqui.chat.ChatBridgeServices.ingest#Event")
                .parameters({
                    chatBridgeId: p.chatBridgeId,
                    transactionId: externalEventId,
                    transportVerified: true,
                    itemList: [
                        {
                            itemId: "1",
                            type: "message",
                            externalRoomId: mapping.externalRoomId,
                            externalEventId,
                            externalUserId: key,
                            displayName: blank(p.displayName) ? null : String(p.displayName).slice(0, 60),
                            text,
                            originDate: p.originDate != null ? Number(p.originDate) : null
                        }
                    ]
                })
                .disableAuthz()
                .call() || {}
        if (ec.message.hasError()) return Object.assign(out, {outcome: "rejected", reasonCode: ingested.reasonCode || "refused"})
        const item = Array.from(ingested.outcomeList || [])[0] || {}
        out.outcome = item.outcome || "rejected"
        out.reasonCode = item.reasonCode || null
        out.eventSeq = item.eventSeq ?? null
    }
    follow.set("lastUsedDate", ec.user.nowTimestamp)
    follow.update()
    return out
}

/**
 * The one person the current user means by `name` (a username, a full name, or a first name only one has), among those
 * the people search would find for them: an active account that is not the system's (an agent's, the node's: a
 * username starting with _), no external user (EXTERNAL_USER), and no one get#RefusedUsers refuses them, a user who
 * blocked them included (SEC-COM-01; asked for the current user although this runs with authorization off). An
 * external caller so reaches only the people of their own rooms. A name that is several people's names at most
 * MATCHES_SHOWN of them, all of them people the caller could find anyway.
 */
function reachablePerson(name) {
    const wanted = String(name || "")
        .trim()
        .toLowerCase()
    if (!wanted || wanted.length > 100) return {reasonCode: "notFound"}
    const cf = ec.entity.conditionFactory
    const accountsWhere = condition =>
        Array.from(
            find(ACCOUNT)
                .condition(condition)
                .condition("userId", "not-equals", ec.user.userId)
                .selectField("userId")
                .selectField("username")
                .selectField("userFullName")
                .selectField("disabled")
                .orderBy("userId")
                .limit(50)
                .list()
        )
    // exact username, then exact full name, then a first name: each step a query of its own, so no limit on a
    // wider one drops the exact match
    const steps = [
        () => accountsWhere(cf.makeCondition("username", "equals", wanted, false, true)),
        () => accountsWhere(cf.makeCondition("userFullName", "equals", wanted, false, true)),
        () =>
            accountsWhere(cf.makeCondition("userFullName", "like", wanted.replace(/[\\%_]/g, "") + " %", false, true)).filter(
                row =>
                    String(row.userFullName || "")
                        .toLowerCase()
                        .split(/\s+/)[0] === wanted
            )
    ]
    for (const step of steps) {
        const found = reachableOf(step())
        if (found.length === 1) return {account: found[0]}
        if (found.length > 1)
            return {
                reasonCode: "ambiguous",
                matchList: found.slice(0, MATCHES_SHOWN).map(row => row.userFullName || row.username)
            }
    }
    return {reasonCode: "notFound"}
}

/** Of `rows`, the accounts the current user could find in the people search; none when a check cannot answer. */
function reachableOf(rows) {
    // no system account (an agent's, the node's: a username starting with _), checked here as well as by any query
    const accounts = rows.filter(
        row => row.disabled !== "Y" && row.userId !== NODE_USER && !String(row.username || "").startsWith("_")
    )
    if (!accounts.length) return []
    const ids = accounts.map(row => row.userId)
    const outside = ec.service
        .sync()
        .name("org.moqui.chat.ChatServices.get#ExternalUsers")
        .parameter("userIdList", ids)
        .disableAuthz()
        .call()
    if (!outside || ec.message.hasError()) return []
    const external = new Set(Array.from(outside.externalUserIdList || []))
    const inside = ids.filter(id => !external.has(id))
    if (!inside.length) return []
    const refusedOut = ec.service
        .sync()
        .name("org.moqui.chat.ChatServices.get#RefusedUsers")
        .parameters({userIdList: inside, hook: "chat-target", blocks: true, answerWithAuthzOff: true})
        .disableAuthz()
        .call()
    // a check that did not answer refuses everyone
    if (!refusedOut || ec.message.hasError()) return []
    const refused = new Set(Array.from(refusedOut.refusedUserIdList || []))
    return accounts.filter(row => inside.includes(row.userId) && !refused.has(row.userId))
}

/** Run as the address's user (the adapter's as_user): their room with the node (kind node, tag 0), or a direct room
 *  with the person named personName (kind person), found or made and followed. */
function openFollowedRoom(p) {
    const key = keyOf(p.externalKey)
    const address = key ? addressOf(key, networkOfBridge(p.chatBridgeId)) : null
    if (!address || address.userId !== ec.user.userId) return {reasonCode: "notLinked"}
    let chatRoomId = null
    let tagNum = null
    if (p.kind === "node") {
        // who may have it, by open#NodeRoom's own rule: that they may not is the answer, any other failure is this call's
        // (the line that asked for the room was not taken then, and may come again)
        if (!ec.user.hasPermission("CHAT_COMMAND") && !ec.user.hasPermission("SSH_SHELL")) return {reasonCode: "notAllowed"}
        const opened = ec.service.sync().name("org.moqui.chat.ChatCommandServices.open#NodeRoom").disableAuthz().call() || {}
        if (!opened.chatRoomId && !ec.message.hasError()) ec.message.addError("The room with the node was not opened")
        if (ec.message.hasError()) return {}
        chatRoomId = opened.chatRoomId
        tagNum = 0
    } else {
        const matched = reachablePerson(p.personName)
        if (matched.reasonCode) return matched
        const match = matched.account
        const made =
            ec.service
                .sync()
                .name("org.moqui.chat.ChatServices.create#Room")
                .parameters({roomTypeEnumId: "CrtDirect", memberUserIdList: [match.userId]})
                .disableAuthz()
                .call() || {}
        if (ec.message.hasError() || !made.chatRoomId) {
            ec.message.clearErrors()
            return {reasonCode: made.reasonCode || "notAllowed"}
        }
        chatRoomId = made.chatRoomId
    }
    const followed = storeFollow({chatBridgeId: p.chatBridgeId, externalKey: key, chatRoomId, tagNum})
    return Object.assign({chatRoomId}, followed)
}

/** Whether a room's message still goes to the follow of `externalKey` on `chatRoomId` (the adapter, before each send):
 *  the follow is in force, its address still linked to an open account, and its follower still in the room. One that
 *  is not is ended. Out tagNum and quietUntil, else reasonCode followGone, notLinked, accountClosed or notMember. */
function checkFollowOut(p) {
    const key = keyOf(p.externalKey)
    const follow = key ? followsOf(p.chatBridgeId, key).find(row => row.chatRoomId === p.chatRoomId) : null
    if (!follow) return {reasonCode: "followGone"}
    let reasonCode = null
    if (follow.chatAddressId) {
        const address = one(ADDRESS, {chatAddressId: follow.chatAddressId})
        if (!address || address.thruDate || address.externalKey !== key) reasonCode = "notLinked"
        else {
            const account = one(ACCOUNT, {userId: address.userId})
            if (!account || !ec.user.accountOpen(account.username)) reasonCode = "accountClosed"
        }
    }
    if (!reasonCode && !isMember(follow.chatRoomId, follow.chatActorId)) reasonCode = "notMember"
    if (reasonCode) {
        endFollowRow(follow)
        return {reasonCode}
    }
    return {reasonCode: null, tagNum: Number(follow.tagNum), quietUntil: millis(follow.quietUntil)}
}

/** The registered addresses of bridge `chatBridgeId`'s network (of every mesh network when none). */
function findAddresses(p) {
    const network = networkOfBridge(p?.chatBridgeId)
    return {
        addressList: Array.from(
            find(ADDRESS)
                .condition("networkEnumId", "in", network ? [network] : NETWORK_IDS)
                .condition("thruDate", null)
                .list()
        ).map(row => ({externalKey: row.externalKey, addressName: row.addressName || row.fingerprint || ""}))
    }
}

// ---------- administration ----------

function admin() {
    if (ec.user.hasPermission("ChatBridgeAdmin")) return true
    ec.message.addError(L("Chat bridges are for administrators"))
    return false
}

/** Whether a TCP host is loopback or private, or a name kept to the local network (checked again, resolved, at
 *  connect: crates/moqui-channels/src/mesh). */
function localHost(host) {
    const name = String(host || "")
        .trim()
        .toLowerCase()
        .replace(/^\[|\]$/g, "")
    if (!name) return false
    if (name === "localhost" || name.endsWith(".localhost")) return true
    const v4 = name.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/)
    if (v4) {
        const [a, b] = [Number(v4[1]), Number(v4[2])]
        return a === 127 || a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 169 && b === 254)
    }
    if (name.includes(":")) return name === "::1" || /^f[cd]/.test(name) || /^fe[89ab]/.test(name)
    return !name.includes(".") || /\.(local|lan|home\.arpa|internal)$/.test(name)
}

function publicHostsAllowed() {
    return (
        String(ec.factory.getConfValue("chat/mesh@tcp-public-hosts") || "")
            .trim()
            .toLowerCase() === "true"
    )
}

function findRadios() {
    if (!admin()) return {radioList: []}
    const radios = Array.from(find(RADIO_AND_STATE).orderBy("createdDate").list())
    const bridges = {}
    if (radios.length)
        for (const row of find(BRIDGE)
            .condition(
                "chatBridgeId",
                "in",
                radios.map(radio => radio.chatBridgeId)
            )
            .list())
            bridges[row.chatBridgeId] = row
    // whether each radio's linked addresses are verified senders, as the adapter itself says (its link_trusted)
    const caps = radios.length
        ? ec.service
              .sync()
              .name("org.moqui.chat.ChatServices.get#BridgeCapabilities")
              .parameter(
                  "chatBridgeIdList",
                  radios.map(radio => radio.chatBridgeId)
              )
              .disableAuthz()
              .call()?.capabilityMap || {}
        : {}
    const statuses = {}
    for (const row of find("moqui.basic.StatusItem").condition("statusTypeId", "in", ["MeshRadio", "ChatBridge"]).list())
        statuses[row.statusId] = row.description
    const networkNames = {}
    for (const row of find("moqui.basic.Enumeration").condition("enumId", "in", NETWORK_IDS).list())
        networkNames[row.enumId] = row.description
    return {
        networkList: NETWORK_IDS.map(id => ({
            networkEnumId: id,
            name: networkNames[id] || id,
            port: NETWORKS[id].port,
            helperName: NETWORKS[id].helper
        })),
        publicHostsAllowed: publicHostsAllowed(),
        radioList: radios.map(row => {
            let heard = {}
            try {
                heard = JSON.parse(String(row.heardJson || "{}")) || {}
            } catch (err) {
                heard = {}
            }
            const bridge = bridges[row.chatBridgeId] || {}
            return {
                meshRadioId: row.meshRadioId,
                chatBridgeId: row.chatBridgeId,
                name: bridge.name || row.radioName || row.meshRadioId,
                bridgeStatusId: bridge.statusId || null,
                connectionKind: row.connectionKind,
                serialPath: row.serialPath || null,
                tcpHost: row.tcpHost || null,
                tcpPort: row.tcpPort ?? null,
                networkEnumId: networkOf(row),
                networkText: networkNames[networkOf(row)] || networkOf(row),
                connectionText:
                    row.connectionKind === "tcp"
                        ? `TCP ${row.tcpHost}:${row.tcpPort || NETWORKS[networkOf(row)].port}`
                        : `USB ${row.serialPath || ""}`,
                publicKey: row.publicKey || null,
                fingerprint: row.publicKey ? fingerprintOf(row.publicKey) : "",
                radioName: row.radioName || null,
                // a radio driven through a helper says its region and preset by name (CM11b)
                presetText: NETWORKS[networkOf(row)].helper
                    ? [row.regionName, row.presetName].filter(part => !blank(part)).join(" ")
                    : row.frequencyKhz
                      ? `${(Number(row.frequencyKhz) / 1000).toFixed(3)} MHz, ${Number(row.bandwidthHz || 0) / 1000} kHz, SF ${row.spreadingFactor}, CR ${row.codingRate}, ${row.txPowerDbm} dBm`
                      : "",
                // a radio driven through a helper (CM11b): whether it was found, its version, the radio's region,
                // preset and utilisation as the helper said them
                helperName: NETWORKS[networkOf(row)].helper,
                helperFound: row.helperFound === "Y" ? true : row.helperFound === "N" ? false : null,
                helperVersion: row.helperVersion || null,
                regionName: row.regionName || null,
                presetName: row.presetName || null,
                firmwareVersion: row.firmwareVersion || null,
                channelUtilPct: decimalNumber(row.channelUtilPct),
                airUtilTxPct: decimalNumber(row.airUtilTxPct),
                directTextMax: row.directTextMax == null ? NETWORKS[networkOf(row)].directMax : Number(row.directTextMax),
                strangersEnabled: row.strangersEnabled === "Y",
                trustNetwork: row.trustNetwork === "Y",
                linkTrusted: caps[row.chatBridgeId]?.senderVerified === true,
                statusId: row.statusId || null,
                statusText: statuses[row.statusId] || null,
                lastError: row.lastError || null,
                lastErrorDate: millis(row.lastErrorDate),
                lastFrameDate: millis(row.lastFrameDate),
                batteryMv: row.batteryMv ?? null,
                heardDate: millis(row.heardDate),
                contactList: Array.from(heard.contacts || []),
                messageList: Array.from(heard.messages || []),
                testResultText: row.testResultText || null,
                testPending: !blank(row.testRequestJson),
                // its airtime budget (CM4), as the node holding it last wrote it
                airtimeBudgetPct: decimalNumber(row.airtimeBudgetPct),
                airtimeWindowMinutes: row.airtimeWindowMinutes == null ? null : Number(row.airtimeWindowMinutes),
                queueCap: row.queueCap == null ? null : Number(row.queueCap),
                airtimeUsedMs: row.airtimeUsedMs == null ? null : Number(row.airtimeUsedMs),
                airtimeAllowedMs: row.airtimeAllowedMs == null ? null : Number(row.airtimeAllowedMs),
                airtimeLegalPct: decimalNumber(row.airtimeLegalPct),
                airtimeMeasured: row.airtimeMeasured === "Y",
                airtimeDate: millis(row.airtimeDate),
                queueDepth: row.queueDepth == null ? 0 : Number(row.queueDepth),
                droppedCount: row.droppedCount == null ? 0 : Number(row.droppedCount),
                limitedDate: millis(row.limitedDate)
            }
        })
    }
}

/** A radio row's network (MeshCore for one written before it named one). */
const networkOf = row => (row && NETWORKS[row.networkEnumId] ? row.networkEnumId : DEFAULT_NETWORK)

function storeRadio(p) {
    if (!admin()) return {}
    const kind = String(p.connectionKind || "")
        .trim()
        .toLowerCase()
    let row = blank(p.meshRadioId) ? null : one(RADIO, {meshRadioId: p.meshRadioId})
    if (!blank(p.meshRadioId) && !row) return refuse("notFound", "No such radio")
    // a radio's network is chosen when it is added, never changed after
    if (!row && !blank(p.networkEnumId) && !NETWORKS[p.networkEnumId])
        return refuse("badNetwork", "A radio runs MeshCore or Meshtastic")
    const network = row ? networkOf(row) : blank(p.networkEnumId) ? DEFAULT_NETWORK : p.networkEnumId
    const effectiveKind = kind || row?.connectionKind || ""
    if (!["serial", "tcp"].includes(effectiveKind))
        return refuse("badConnection", "A radio is on USB (a serial path) or TCP (a host and port)")
    const serialPath = blank(p.serialPath) ? row?.serialPath || null : String(p.serialPath).trim()
    const tcpHost = blank(p.tcpHost) ? row?.tcpHost || null : String(p.tcpHost).trim()
    const tcpPort = blank(p.tcpPort) ? Number(row?.tcpPort || NETWORKS[network].port) : Number(p.tcpPort)
    if (effectiveKind === "serial" && (!serialPath || !/^[A-Za-z0-9_./:\\-]{1,200}$/.test(serialPath)))
        return refuse("badSerialPath", "Give the radio's serial port: /dev/ttyACM0, COM5")
    if (effectiveKind === "tcp") {
        if (!tcpHost || !/^[A-Za-z0-9_.:[\]-]{1,200}$/.test(tcpHost)) return refuse("badHost", "Give the radio's host")
        if (!(tcpPort >= 1 && tcpPort <= 65535)) return refuse("badPort", "A port is from 1 to 65535")
        // a TCP companion has no authentication: anyone on its network can use it (plans/archive/Chat-Mesh.md §4.2)
        if (!localHost(tcpHost) && !publicHostsAllowed())
            return refuse(
                "publicHost",
                "A radio's TCP host is a loopback or private address (chat/mesh@tcp-public-hosts allows any)"
            )
    }
    const name = blank(p.name) ? null : String(p.name).trim().slice(0, 100)
    if (!row && !name) return refuse("noName", "A radio needs a name")
    const budgetRefused = budgetRefusal(p, row)
    if (budgetRefused) return budgetRefused
    // whose word makes a line a user's server command, as the trusted mark does
    const trustRefused =
        p.trustNetwork === "Y"
            ? ec.resource
                  .script("component://framework/service/org/moqui/chat/MeshRadio.js")
                  .sealedCaller("MESH_ADMIN_TRUST", "Trusting a radio's network needs the Mesh admin trust permission")
            : null
    if (trustRefused) return trustRefused
    const stored =
        ec.service
            .sync()
            .name("org.moqui.chat.ChatBridgeServices.store#Bridge")
            .parameters({
                chatBridgeId: row?.chatBridgeId || null,
                name,
                typeEnumId: row ? null : NETWORKS[network].bridgeType,
                adapterName: row ? null : NETWORKS[network].adapter,
                configJson: row ? null : "{}"
            })
            .call() || {}
    if (ec.message.hasError()) return {}
    const now = ec.user.nowTimestamp
    const created = !row
    // a network trusted for one host or link is not trusted for another until an administrator says so again
    const reachChanged =
        !created && (row.connectionKind !== effectiveKind || (effectiveKind === "tcp" && row.tcpHost !== tcpHost))
    if (created) {
        row = ec.entity.makeValue(RADIO)
        row.setSequencedIdPrimary()
        row.setFields(
            {
                chatBridgeId: stored.chatBridgeId,
                networkEnumId: network,
                createdDate: now,
                strangersEnabled: "N"
            },
            true,
            null,
            null
        )
    }
    row.setFields(
        {
            connectionKind: effectiveKind,
            serialPath: effectiveKind === "serial" ? serialPath : null,
            tcpHost: effectiveKind === "tcp" ? tcpHost : null,
            tcpPort: effectiveKind === "tcp" ? tcpPort : null
        },
        true,
        null,
        null
    )
    if (p.strangersEnabled === "Y" || p.strangersEnabled === "N") row.set("strangersEnabled", p.strangersEnabled)
    setBudget(row, p)
    // the region's limit comes with the radio's preset (the adapter writes both at connect): until then a share is kept
    // as given and cut to the limit once the radio reports its channel
    if (!blank(p.airtimeBudgetPct) && legalPct(row) == null)
        ec.message.addMessage(
            L("The radio has not reported its channel yet: the share is cut to the region's limit once it does"),
            "warning"
        )
    if (reachChanged) row.set("trustNetwork", "N")
    if (p.trustNetwork === "Y" || p.trustNetwork === "N") row.set("trustNetwork", p.trustNetwork)
    if (created) {
        row.create()
        ec.entity.makeValue(RADIO_STATE).setAll({meshRadioId: row.meshRadioId, statusId: "MrsNotConnected"}).create()
    } else row.update()
    // a radio driven through a helper: it connects only once the operator installed it (CM11b)
    if (created && NETWORKS[network].helper)
        ec.message.addMessage(
            ec.resource.expand(
                L(
                    "This radio needs ${helper} on the server (GPL-3.0, beside moqui in the packages; otherwise cargo install --git https://github.com/moqui/mr-gpl-helper)"
                ),
                "",
                {helper: NETWORKS[network].helper}
            ),
            "warning"
        )
    return {meshRadioId: row.meshRadioId, chatBridgeId: row.chatBridgeId}
}

const budgetNumber = value => (blank(value) ? null : Number(value))

/** Why a radio's airtime budget settings (CM4) are refused, if they are: a share of the window in percent, never above
 *  the region's limit for its channel (airtimeLegalPct, which the adapter writes with the radio's preset), the window
 *  in minutes (at most an hour, as a duty cycle is measured), the queue cap. */
function budgetRefusal(p, row) {
    const share = budgetNumber(p.airtimeBudgetPct)
    const window = budgetNumber(p.airtimeWindowMinutes)
    const cap = budgetNumber(p.queueCap)
    const legal = legalPct(row)
    if (share != null && !(share > 0 && share <= 100))
        return refuse("badBudget", "An airtime budget is a share of time above 0 and up to 100%")
    if (share != null && legal != null && share > legal)
        return refuse(
            "overLegal",
            ec.resource.expand("This radio's channel allows at most ${legal}% of the time", "", {legal})
        )
    if (window != null && !(Number.isInteger(window) && window >= 1 && window <= 60))
        return refuse("badWindow", "An airtime window is 1 to 60 minutes")
    if (cap != null && !(Number.isInteger(cap) && cap >= 1 && cap <= 10000))
        return refuse("badQueueCap", "A queue cap is 1 to 10000 messages")
    return null
}

/** The region's limit for a radio's channel, as its state last said it (null for none, or a radio not opened yet). */
function legalPct(row) {
    if (!row || blank(row.meshRadioId)) return null
    return decimalNumber(one(RADIO_STATE, {meshRadioId: row.meshRadioId})?.airtimeLegalPct)
}

/** A radio's budget settings from `p` onto its row: each one given is set, an empty one cleared to its default. */
function setBudget(row, p) {
    if (p.airtimeBudgetPct != null) row.set("airtimeBudgetPct", budgetNumber(p.airtimeBudgetPct))
    if (p.airtimeWindowMinutes != null) row.set("airtimeWindowMinutes", budgetNumber(p.airtimeWindowMinutes))
    if (p.queueCap != null) row.set("queueCap", budgetNumber(p.queueCap))
}

function sendTest(p) {
    if (!admin()) return {}
    const row = one(RADIO, {meshRadioId: p.meshRadioId})
    if (!row) return refuse("notFound", "No such radio")
    const to = String(p.toKey || "")
        .trim()
        .toLowerCase()
    if (to && !keyOf(to)) return refuse("badKey", "Send to a radio it hears, or to its public channel")
    const text = String(p.text || "").trim() || "Test from " + (row.radioName || "the server")
    // on the radio's state: the node holding it sends it, clears it and answers in testResultText
    const state = one(RADIO_STATE, {meshRadioId: row.meshRadioId}) || ec.entity.makeValue(RADIO_STATE).set("meshRadioId", row.meshRadioId)
    state.set(
        "testRequestJson",
        JSON.stringify({to: to || null, text: text.slice(0, 140), requestedBy: ec.user.userId, at: nowMs()})
    )
    state.set("testResultText", L("Waiting for the radio"))
    state.createOrUpdate()
    return {}
}

function addExternalMember(p) {
    if (!admin()) return {}
    const key = keyOf(p.externalKey)
    if (!key) return refuse("badKey", "Not a radio's key")
    const bridge = one(BRIDGE, {chatBridgeId: p.chatBridgeId})
    const room = one(ROOM, {chatRoomId: p.chatRoomId})
    if (!bridge || !networkOfType(bridge.typeEnumId) || !room) return refuse("notFound", "No such radio or room")
    if (addressOf(key, networkOfBridge(bridge.chatBridgeId)))
        return refuse("keyLinked", "That radio is a user's address: they follow rooms themselves")
    if (room.roomTypeEnumId === "CrtDirect" || room.encrypted === "Y")
        return refuse("notBridged", "A direct or encrypted room is not carried on the mesh")
    const people = ec.resource.script("component://framework/service/org/moqui/chat/ChatExternal.js")
    const {chatActorId} = people.execute("externalActor", {
        chatBridgeId: bridge.chatBridgeId,
        externalUserId: key,
        newName: blank(p.displayName) ? fingerprintOf(key) : String(p.displayName).slice(0, 60)
    })
    const placed = people.execute("ensureMember", {
        chatRoomId: room.chatRoomId,
        chatActorId,
        chatBridgeId: bridge.chatBridgeId
    })
    if (placed.removed) return refuse("notMember", "That radio was taken out of the room")
    return storeFollow({chatBridgeId: bridge.chatBridgeId, externalKey: key, chatRoomId: room.chatRoomId})
}

// ---------- an app's radio (plans/archive/Chat-Mesh.md §4.7, CM9) ----------

/** The most direct rooms whose peers' keys the client config gives. */
const PEER_ROOMS = 200
/** The most messages of one filing, the longest text, how far ahead and back a sender's timestamp may be. */
const FILE_MAX = 50
/** A filed message is what a radio carried: the mesh's direct text limit, in UTF-8 bytes. */
const FILE_TEXT_MAX = 160
/** The most reports a user files in one room in a day (another member's messages they say they received). */
const REPORTS_A_DAY = 50
const FILE_AHEAD_SECONDS = 10 * 60
const FILE_BACK_SECONDS = 30 * 24 * 3600
const REF_LENGTH = 10
const FILED = "moqui.chat.MeshDirectFiled"

const htmlOf = text =>
    "<p>" +
    String(text)
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;")
        .replace(/\r?\n/g, "<br>") +
    "</p>"

/** The user's active mesh addresses, of every mesh network. */
function addressesOfUser(userId) {
    return Array.from(
        find(ADDRESS)
            .condition("userId", userId)
            .condition("networkEnumId", "in", NETWORK_IDS)
            .condition("thruDate", null)
            .orderBy("linkedDate")
            .list()
    )
}

/** A network's name as an app reads it (meshcore, meshtastic): its adapter's. */
const networkName = id => NETWORKS[id]?.adapter || NETWORKS[DEFAULT_NETWORK].adapter

/** A radio's direct text limit: what it wrote from its network's traits, else its network's own. */
const directMaxOf = row => (row.directTextMax == null ? NETWORKS[networkOf(row)].directMax : Number(row.directTextMax))

/** What the client config gives an app of the current user (a device key's request): null when the server has no mesh
 *  radio and the user no address. */
function clientMesh() {
    const userId = ec.user.userId
    if (!userId) return {mesh: null}
    const bridges = Array.from(find(BRIDGE).condition("typeEnumId", "in", BRIDGE_TYPES).list()).filter(
        row => row.statusId !== "CbsDisabled"
    )
    const radios = bridges.length
        ? Array.from(
              find(RADIO)
                  .condition(
                      "chatBridgeId",
                      "in",
                      bridges.map(row => row.chatBridgeId)
                  )
                  .list()
          )
        : []
    const addresses = addressesOfUser(userId)
    if (!radios.length && !addresses.length) return {mesh: null}
    const follows = []
    for (const address of addresses) {
        for (const row of Array.from(
            find(FOLLOW).condition("chatAddressId", address.chatAddressId).condition("thruDate", null).orderBy("tagNum").list()
        )) {
            const view = followView(row, userId)
            follows.push({key: address.externalKey, tag: view.tagNum, chatRoomId: view.chatRoomId, roomName: view.roomName})
        }
    }
    // the people of the user's direct rooms with a radio of their own: an app with no server writes to them radio to radio
    const peers = []
    const memberRooms = Array.from(find(MEMBER).condition("userId", userId).condition("leftDate", null).list()).map(
        row => row.chatRoomId
    )
    const directs = memberRooms.length
        ? Array.from(
              find(ROOM)
                  .condition("chatRoomId", "in", memberRooms)
                  .condition("roomTypeEnumId", "CrtDirect")
                  .condition("archivedDate", null)
                  .orderBy("chatRoomId")
                  .limit(PEER_ROOMS)
                  .list()
          )
        : []
    for (const room of directs) {
        // its messages disappear: none is written radio to radio, as none is filed (fileRoomOf)
        if (Number(room.messageTimerSeconds) > 0) continue
        const others = Array.from(
            find(MEMBER).condition("chatRoomId", room.chatRoomId).condition("leftDate", null).list()
        ).filter(row => row.userId !== userId)
        if (others.length !== 1 || !others[0].userId) continue
        // only radios whose owner lets the people of their direct rooms write to them radio to radio (allowPeer)
        const keys = addressesOfUser(others[0].userId)
            .filter(row => row.allowPeer === "Y")
            .map(row => row.externalKey)
        if (!keys.length) continue
        peers.push({
            chatRoomId: room.chatRoomId,
            userId: others[0].userId,
            name: accountName(others[0].userId),
            encrypted: room.encrypted === "Y",
            keys
        })
    }
    return {
        mesh: {
            radios: radios
                .filter(row => keyOf(row.publicKey))
                .map(row => ({
                    key: keyOf(row.publicKey),
                    name: row.radioName || bridges.find(b => b.chatBridgeId === row.chatBridgeId)?.name || "",
                    network: networkName(networkOf(row)),
                    directMax: directMaxOf(row)
                })),
            addresses: addresses.map(row => ({
                chatAddressId: row.chatAddressId,
                network: networkName(row.networkEnumId),
                key: row.externalKey,
                name: row.addressName || row.fingerprint || "",
                hasCommandKey: !blank(row.commandKey)
            })),
            follows,
            peers,
            // the smallest of the server's radios' direct text limits (their networks' traits), MeshCore's with none
            directMax: radios.length ? Math.min(...radios.map(directMaxOf)) : NETWORKS[DEFAULT_NETWORK].directMax,
            refLength: REF_LENGTH
        }
    }
}

/** A filing's room: its two members, or why a message of it is refused. */
function fileRoomOf(chatRoomId, userId) {
    const room = blank(chatRoomId) ? null : one(ROOM, {chatRoomId: String(chatRoomId)})
    if (!room || room.roomTypeEnumId !== "CrtDirect" || room.archivedDate) return {reasonCode: "notFound"}
    const members = Array.from(find(MEMBER).condition("chatRoomId", room.chatRoomId).condition("leftDate", null).list())
        .map(row => row.userId)
        .filter(id => id)
    if (!members.includes(userId)) return {reasonCode: "notFound"}
    if (members.length !== 2) return {reasonCode: "notDirect"}
    if (room.encrypted === "Y") return {reasonCode: "encryptedRoom"}
    const timer = ec.resource
        .script("component://framework/service/org/moqui/chat/ChatExpiry.js")
        .execute("checkBridge", {chatRoomId: room.chatRoomId}).reasonCode
    if (timer) {
        ec.message.clearErrors()
        return {reasonCode: timer}
    }
    return {room, members}
}

/** The UTF-8 bytes of a text. */
const utf8Length = text => encodeURIComponent(String(text)).replace(/%[0-9A-F]{2}/gi, "x").length

/** The short form of a clientRef: the first 10 hex digits of its SHA-256 (what an app's line carries). */
const shortRefOf = clientRef => String(ec.resource.digestText(String(clientRef), "sha256")).slice(0, REF_LENGTH)

/** The current user's address may be written to radio to radio by the people of their direct rooms (allowPeer). */
function storeAddressPeer(p) {
    const address = one(ADDRESS, {chatAddressId: p.chatAddressId})
    if (!address || address.thruDate || address.userId !== ec.user.userId) return refuse("notFound", "No such address")
    const allow = p.allowPeer === true || String(p.allowPeer) === "true" || String(p.allowPeer) === "Y"
    address.set("allowPeer", allow ? "Y" : "N")
    address.update()
    return {allowPeer: allow}
}

/** One message of a filing, in a transaction of its own (the room's checks lock it). */
function fileOne(item, userId, nowSeconds) {
    const began = ec.transaction.begin(null)
    let filedOf = () => null
    try {
        const out = fileChecked(item, userId, nowSeconds, finder => (filedOf = finder))
        const withdraw = out.withdraw
        delete out.withdraw
        if (out.rollback) {
            delete out.rollback
            ec.transaction.rollback(began, "A mesh message was not filed", null)
        } else {
            ec.transaction.commit(began)
            // the report the sender's filing confirmed: withdrawn once the filing is kept, on its own, so a refusal there
            // (a bridge that takes no deletes, the report gone) never takes the sender's message with it
            if (withdraw) withdrawReport(withdraw)
        }
        return out
    } catch (err) {
        ec.transaction.rollback(began, "A mesh message was not filed", err)
        ec.message.clearErrors()
        // filed by the other app at once: its unique key stopped this one
        const raced = filedOf()
        ec.logger.info(`A mesh message filed in ${item.chatRoomId} stopped: ${err && err.message ? err.message : err}`)
        if (raced) return {outcome: "duplicate", eventSeq: raced.eventSeq ?? null, verified: raced.verified === "Y"}
        ec.logger.warn(`A mesh message filed in ${item.chatRoomId} failed: ${err && err.message ? err.message : err}`)
        return {outcome: "rejected", reasonCode: "failed"}
    }
}

/** A report its sender's own filing confirmed, redacted as its filer's and marked as redacted by the sender, in a
 *  transaction of its own; a failure is logged and the filing stands. */
function withdrawReport(withdraw) {
    try {
        ec.transaction.runRequireNew(30, "A confirmed mesh report was not withdrawn", () => {
            ec.service
                .sync()
                .name("org.moqui.chat.ChatServices.redact#Message")
                .parameters({
                    chatRoomId: withdraw.chatRoomId,
                    eventSeq: Number(withdraw.eventSeq),
                    senderUserId: withdraw.filedBy,
                    reason: L("Confirmed by its sender")
                })
                .disableAuthz()
                .call()
            if (ec.message.hasError()) throw new Error(ec.message.errorsString)
            find("moqui.chat.ChatEvent")
                .condition({chatRoomId: withdraw.chatRoomId, eventSeq: Number(withdraw.eventSeq)})
                .updateAll({redactedByUserId: withdraw.confirmedBy})
        })
    } catch (err) {
        ec.message.clearErrors()
        ec.logger.warn(
            `A mesh report ${withdraw.eventSeq} in ${withdraw.chatRoomId} was not withdrawn: ${err && err.message ? err.message : err}`
        )
    }
}

/** A filed text as one line: its white space collapsed (a radio carries a line). */
const oneLine = text =>
    String(text ?? "")
        .split(/\s+/)
        .filter(word => word)
        .join(" ")

/** fileOne's checks and its filing, in its transaction; `found` is given how to find the message filed before.
 *
 *  Forgery (plans/archive/Chat-Mesh.md §4.7): the radios authenticate a message to the radio that received it, never to
 *  the server, so a receiver's word that the other member sent something proves nothing. The sender's own filing is
 *  their message, posted as them and verified. A receiver's filing is a report, posted as the receiver (never as the
 *  other member), its text saying whose message it reports, with content.mesh.reportedFrom; when the sender files the
 *  same message their message is posted and the report redacted. */
function fileChecked(item, userId, nowSeconds, found) {
    const where = fileRoomOf(item.chatRoomId, userId)
    if (where.reasonCode) return {outcome: "rejected", reasonCode: where.reasonCode}
    const key = keyOf(item.senderKey)
    const address = key ? addressOf(key) : null
    // only a key of one of the room's two members: never a third person's
    if (!address || !where.members.includes(address.userId)) return {outcome: "rejected", reasonCode: "notMemberKey"}
    const stamp = Number(item.senderStamp)
    if (!Number.isInteger(stamp) || stamp > nowSeconds + FILE_AHEAD_SECONDS) return {outcome: "rejected", reasonCode: "badTime"}
    if (stamp < nowSeconds - FILE_BACK_SECONDS) return {outcome: "rejected", reasonCode: "tooOld"}
    const text = oneLine(item.text)
    if (!text || utf8Length(text) > FILE_TEXT_MAX) return {outcome: "rejected", reasonCode: "badText"}
    const textHash = String(ec.resource.digestText(text, "sha256"))
    const own = address.userId === userId
    const clientRef =
        own && !blank(item.clientRef) && /^[A-Za-z0-9_.:-]{1,64}$/.test(String(item.clientRef)) ? String(item.clientRef) : null
    // the sender's own filing names its message by its clientRef alone; a report by the reference it read
    const given = /^[0-9a-f]{10}$/.test(String(item.reference || "")) ? String(item.reference) : null
    const reference = own ? (clientRef ? shortRefOf(clientRef) : null) : given
    const chatRoomId = where.room.chatRoomId
    // one filing of a room at a time: the day's count of reports and the look for one filed before hold against
    // another filing at once
    find(ROOM).condition("chatRoomId", chatRoomId).forUpdate(true).one()
    // filed before: by the sender's key, timestamp and text, or by the sender's key and the reference
    const filedOf = () =>
        Array.from(find(FILED).condition({chatRoomId, senderKey: key, senderStamp: stamp, textHash}).useCache(false).list())[0] ||
        (reference
            ? Array.from(find(FILED).condition({chatRoomId, senderKey: key, reference}).useCache(false).list())[0]
            : null) ||
        null
    found(filedOf)
    // filed before only when its text is this one's: a reference with another text is another message (a confirmation
    // never withdraws a report of something else)
    const known = [filedOf()].filter(row => row && row.textHash === textHash)[0] || null
    const sentDate = stamp * 1000
    const post = (senderUserId, body, meshOrigin, ref) => {
        const sent =
            ec.service
                .sync()
                .name("org.moqui.chat.ChatServices.send#Message")
                .parameters({chatRoomId, senderUserId, clientRef: ref, body: htmlOf(body), meshOrigin})
                .disableAuthz()
                .call() || {}
        if (ec.message.hasError()) {
            ec.logger.warn(`A mesh message filed in ${chatRoomId} was refused: ${ec.message.errorsString}`)
            ec.message.clearErrors()
            return {reasonCode: sent.reasonCode || "refused"}
        }
        return sent
    }
    if (known) {
        // the sender files what the other reported: their message posted, the report redacted
        if (own && known.verified !== "Y") {
            const sent = post(address.userId, text, {senderKey: key, sentDate, verified: true}, clientRef)
            if (sent.reasonCode) return {outcome: "rejected", reasonCode: sent.reasonCode, rollback: true}
            known.setFields(
                {
                    eventSeq: sent.eventSeq,
                    verified: "Y",
                    confirmedDate: ec.user.nowTimestamp,
                    reference: known.reference || reference
                },
                false,
                null,
                null
            )
            known.update()
            const withdraw =
                known.reportEventSeq != null
                    ? {chatRoomId, eventSeq: known.reportEventSeq, filedBy: known.filedByUserId, confirmedBy: address.userId}
                    : null
            return {outcome: "confirmed", eventSeq: sent.eventSeq ?? null, verified: true, withdraw}
        }
        const seq = known.verified === "Y" ? known.eventSeq : known.reportEventSeq
        return {outcome: "duplicate", eventSeq: seq ?? null, verified: known.verified === "Y"}
    }
    let eventSeq = null
    let reportEventSeq = null
    let duplicate = false
    if (own) {
        const sent = post(address.userId, text, {senderKey: key, sentDate, verified: true}, clientRef)
        if (sent.reasonCode) return {outcome: "rejected", reasonCode: sent.reasonCode, rollback: true}
        eventSeq = sent.eventSeq
        // the sender's message the server's radio posted before (by its clientRef): kept as it was
        duplicate = !!sent.duplicate
    } else {
        const since = new Date(nowMs() - 24 * 3600 * 1000)
        const reports = find(FILED)
            .condition({chatRoomId, filedByUserId: userId})
            .condition("reportEventSeq", "is-not-null", null)
            .condition("filedDate", "greater-equals", since)
            .useCache(false)
            .count()
        if (reports >= REPORTS_A_DAY) return {outcome: "rejected", reasonCode: "tooMany"}
        const otherName = accountName(address.userId)
        const body = L("Reports {name}'s mesh message:").replace("{name}", otherName) + " \u201c" + text + "\u201d"
        const sent = post(
            userId,
            body,
            {reportedFrom: address.userId, reportedFromName: otherName, senderKey: key, sentDate, verified: false},
            null
        )
        if (sent.reasonCode) return {outcome: "rejected", reasonCode: sent.reasonCode, rollback: true}
        reportEventSeq = sent.eventSeq
    }
    const row = ec.entity.makeValue(FILED)
    row.setSequencedIdPrimary()
    row.setFields(
        {
            chatRoomId,
            senderKey: key,
            senderStamp: stamp,
            textHash,
            reference,
            eventSeq,
            reportEventSeq,
            senderUserId: address.userId,
            filedByUserId: userId,
            verified: own ? "Y" : "N",
            filedDate: ec.user.nowTimestamp
        },
        true,
        null,
        null
    )
    row.create()
    return {outcome: duplicate ? "duplicate" : "filed", eventSeq: own ? eventSeq : reportEventSeq, verified: own}
}

/** Messages two apps carried radio to radio with no server, filed by the current user's app once IP returns: each on
 *  its own (one refused or failing leaves the rest), filed once by its sender key, timestamp and text. */
function fileDirect(p) {
    const userId = ec.user.userId
    if (!userId) return refuse("notSignedIn", "Sign in first")
    const list = Array.from(p.messageList || [])
    if (list.length > FILE_MAX) return refuse("tooMany", "At most 50 messages at once")
    const nowSeconds = Math.floor(nowMs() / 1000)
    const resultList = list.map((item, index) =>
        Object.assign({index, reasonCode: null, eventSeq: null, verified: false}, fileOne(item || {}, userId, nowSeconds))
    )
    return {resultList}
}

const operations = {
    storeAddressPeer,
    getMine,
    createCode,
    unlinkMine,
    revokeUserAddresses,
    endMyFollow,
    findSender,
    linkAddress,
    storeFollow,
    endFollow,
    setQuiet,
    postLine,
    openFollowedRoom,
    checkFollowOut,
    findAddresses,
    findRadios,
    storeRadio,
    sendTest,
    addExternalMember,
    clientMesh,
    fileDirect
}

function execute(op, parameters) {
    if (!operations[op]) throw new Error("Unknown mesh operation " + op)
    // each operation checks who may do it itself (the current user's own, an administrator's, or an internal caller's);
    // its rows are written with authorization off, and it is back on after, however the operation ends
    const authzWasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return operations[op](parameters) || {}
    } finally {
        if (!authzWasDisabled) ec.artifactExecution.enableAuthz()
    }
}

;({execute})
