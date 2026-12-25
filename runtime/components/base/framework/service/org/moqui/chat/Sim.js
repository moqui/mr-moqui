// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The phone's SIM texts on the server (org.moqui.chat.SimServices; plans/archive/Comms-Messaging2.md §2,
// docs/interfaces/SIM.md). A SIM bridge (ChatBridge typeEnumId CbtSim, adapter sim, crates/moqui-channels/src/sim.rs)
// is one phone install of a user: found by ownerUserId and deviceInstallId (plain fields; configJson is encrypted:
// {phoneName, lines: [{subId, number, carrier, countryIso}], pushService, importDone, ownerUserId}), and deviceLoginKey,
// the stored hash of the device key that last posted from the phone, which every post sets. pushService false: the
// phone has no push service, so it takes what waits every 15 minutes (get#RoomBridges' phone says so for the room's
// line).
//
// Every operation here is the phone's own, through /qapps (simBridge, simIn, simOutbox, simFile, simSent): taken only
// from a request signed in by a device key of the bridge's owner (ec.user.loginKeyKind device, ec.user.loginKeyId)
// with the bridge's install id, and only while chat@sim-sync is not false.
//
// - storeBridge: the phone's check-in (made, enabled again, its lines and name), or the sync turned off (the bridge
//   disabled, its rooms kept or left and deleted by retention).
// - ensureRoom: the room of one SIM thread (a CrtExternal room the owner owns, as an SMS pair room is), keyed by the
//   other number in E.164, x:<sender> for a sender that is no number, or g:<32 hex> for a group (the first 32 hex
//   digits of the SHA-256 of the other members' keys, sorted and joined by ","; the keys in the mapping's metadataJson
//   and externalRoomName).
// - receiveItems: texts from the phone (a live one or the import's): only the item fields listed in ITEM_FIELDS, the
//   files kept by the server and named sim:upload/<id> (never an address from the phone), the rooms ensured, then
//   ingest#Event under the bridge's mark (transportVerified, so ownerEcho is honored), an old text as backfill.
// - outbox, file, finishSend: what waits for the phone to send, a file of it, and what came of a send.

const BRIDGE = "moqui.chat.ChatBridge"
const ROOM = "moqui.chat.ChatRoom"
const MEMBER = "moqui.chat.ChatRoomMember"
const MAPPING = "moqui.chat.ChatRoomBridge"
const EXTERNAL = "moqui.chat.ChatEventExternal"
const EVENT = "moqui.chat.ChatEvent"
const DELIVERY = "moqui.chat.ChatBridgeDelivery"
const ATTACHMENT = "moqui.chat.ChatAttachment"
const TYPE = "CbtSim"
const ADAPTER = "sim"
const DEFAULT_MAX_ROOMS = 2000
const MAX_ITEMS = 50
const MAX_FILES = 20
const MAX_ITEM_FILES = 10
const MAX_LINES = 4
const MAX_TEXT = 65536
// a text older than this when it comes is backfill: kept at its own time, notifying nobody (the phone notified of it)
const BACKFILL_MILLIS = 10 * 60000
const ITEM_FIELDS = [
    "type",
    "externalRoomId",
    "externalEventId",
    "externalUserId",
    "text",
    "originDate",
    "subId",
    "ownerEcho",
    "files",
    "members"
]
const INSTALL = /^[0-9a-f]{32}$/
const E164 = /^\+[1-9][0-9]{4,14}$/
const NAMED = /^x:[a-z0-9][a-z0-9 ._&'+-]{0,49}$/
const GROUP = /^g:[0-9a-f]{32}$/
const EVENT_ID = /^[sm]:[0-9]{1,19}:[0-9]{1,15}(:[0-9]{1,2})?$/

const find = entity => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()
const {blank, nowMillis: nowMs} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const {disabledByAdmin} = ec.resource.script("component://framework/service/org/moqui/chat/PersonalBridge.js")
const L = text => ec.l10n.localize(text)

/** A refusal of the phone's post: no error (the transition's transaction stays), its reason in the answer. */
function deny(reasonCode, text) {
    return {reasonCode, reason: L(text)}
}

function refuse(reasonCode, text) {
    ec.message.addError(L(text))
    return {reasonCode}
}

function parseJson(text, fallback) {
    try {
        const value = JSON.parse(String(text || ""))
        return value == null ? fallback : value
    } catch (err) {
        return fallback
    }
}

function configOf(bridge) {
    const config = parseJson(bridge && bridge.configJson, {})
    return config && typeof config === "object" && !Array.isArray(config) ? config : {}
}

function metadataOf(mapping) {
    const metadata = parseJson(mapping && mapping.metadataJson, {})
    return metadata && typeof metadata === "object" && !Array.isArray(metadata) ? metadata : {}
}

/** A list parameter as given: a list, or its JSON text (a form field); null for anything else. */
function listOf(value) {
    if (value == null || value === "") return []
    if (typeof value === "string") {
        const parsed = parseJson(value, null)
        return Array.isArray(parsed) ? parsed : null
    }
    if (Array.isArray(value) || typeof value.length === "number") return Array.from(value)
    return null
}

/** Whether users may sync their phone's SIM texts (chat@sim-sync, on unless false). */
function syncAllowed() {
    return (
        String(ec.factory.getConfValue("chat@sim-sync") || "")
            .trim()
            .toLowerCase() !== "false"
    )
}

/** A room's key: E.164, x:<sender>, or g:<32 hex>. */
function roomKeyOk(key) {
    return E164.test(key) || NAMED.test(key) || GROUP.test(key)
}

/** The largest file the phone posts: chat@attachment-max-bytes (25 MB by default), as a chat file. */
function maxFileBytes() {
    const max = Number(ec.factory.getConfValue("chat@attachment-max-bytes"))
    return max > 0 ? max : 26214400
}

/** A person's key: E.164 or x:<sender>. */
function personKeyOk(key) {
    return E164.test(key) || NAMED.test(key)
}

/** The key of a group of the other members' keys: g: and the first 32 hex digits of the SHA-256 of them sorted, joined by ",". */
function groupKey(members) {
    const sorted = Array.from(new Set(members)).sort()
    return "g:" + String(ec.resource.digestText(sorted.join(","), "sha256")).slice(0, 32)
}

/**
 * Who may post: the current user, signed in by one of their device keys, with a SIM bridge of theirs of that install,
 * while chat@sim-sync is not false. Out: the bridge, or a reasonCode (httpStatus 401, 403 or 200).
 */
function phoneBridge(installId, opts) {
    const me = ec.user.userId
    if (!me) return {reasonCode: "notSignedIn", httpStatus: 401}
    if (ec.user.loginKeyKind !== "device" || blank(ec.user.loginKeyId)) return {reasonCode: "deviceKeyRequired", httpStatus: 403}
    if (!syncAllowed()) return {reasonCode: "syncOff", httpStatus: 200}
    const install = String(installId || "")
        .trim()
        .toLowerCase()
    if (!INSTALL.test(install)) return {reasonCode: "notThisPhone", httpStatus: 403}
    const bridge = Array.from(
        find(BRIDGE)
            .condition("typeEnumId", TYPE)
            .condition("ownerUserId", me)
            .condition("deviceInstallId", install)
            .forUpdate(!!(opts && opts.lock))
            .list()
    )[0]
    if (!bridge) return {reasonCode: "notThisPhone", httpStatus: 403}
    if (bridge.statusId === "CbsDisabled" && !(opts && opts.disabledOk))
        return {reasonCode: "bridgeDisabled", httpStatus: 200, bridge}
    return {bridge, install}
}

/** A post from the phone: the bridge is connected, last seen now, and keyed to this request's device key. */
function touch(bridge) {
    const fields = {deviceLoginKey: String(ec.user.loginKeyId), lastStatusDate: ec.user.nowTimestamp}
    if (bridge.statusId !== "CbsConnected" && bridge.statusId !== "CbsDisabled")
        Object.assign(fields, {statusId: "CbsConnected", lastError: null})
    bridge.setFields(fields, true, null, null)
    bridge.update()
}

/** The phone's lines as kept: at most 4 of {subId, number (E.164 or none), carrier, countryIso}. */
function linesOf(value) {
    const given = listOf(value)
    if (given === null || given.length > MAX_LINES) return null
    const lines = []
    for (const line of given) {
        if (!line || typeof line !== "object") return null
        const subId = Number(line.subId)
        const number = blank(line.number) ? null : String(line.number).trim()
        if (!Number.isInteger(subId) || (number && !E164.test(number))) return null
        lines.push({
            subId,
            number,
            carrier: blank(line.carrier) ? null : String(line.carrier).slice(0, 100),
            countryIso: blank(line.countryIso) ? null : String(line.countryIso).trim().toLowerCase().slice(0, 2)
        })
    }
    return lines
}

/**
 * simBridge: the phone's check-in, or its sync turned on or off. sync (true): the user's SIM bridge of this install
 * made, or enabled again, with the phone's name and lines (pushService and importDone as given, else kept); every post
 * sets its device key. sync false: the bridge is disabled, and with deleteRooms its rooms are left by their owner,
 * archived, unmapped and deleted by retention within a day. An administrator's disable of one of the user's SIM
 * bridges holds for a new install of theirs too (syncOff). Out: chatBridgeId, created, importDone, reasonCode
 * (httpStatus for the transition).
 */
function storeBridge(p) {
    const me = ec.user.userId
    if (!me) return {reasonCode: "notSignedIn", httpStatus: 401}
    if (ec.user.loginKeyKind !== "device" || blank(ec.user.loginKeyId)) return {reasonCode: "deviceKeyRequired", httpStatus: 403}
    const install = String(p.installId || "")
        .trim()
        .toLowerCase()
    if (!INSTALL.test(install))
        return Object.assign(deny("badInstall", "The phone install id is 32 hex digits"), {httpStatus: 400})
    // the user's row lock: two first check-ins of one install make one bridge
    find("moqui.security.UserAccount").condition("userId", me).selectField("userId").forUpdate(true).one()
    let bridge = Array.from(
        find(BRIDGE).condition("typeEnumId", TYPE).condition("ownerUserId", me).condition("deviceInstallId", install).list()
    )[0]
    // one an administrator disabled is not turned on again by its phone, and while its user has one no other install of
    // theirs makes a new bridge; another phone's bridge they have already goes on
    const stopped = bridge
        ? disabledByAdmin(bridge)
        : Array.from(find(BRIDGE).condition({typeEnumId: TYPE, ownerUserId: me, statusId: "CbsDisabled"}).list()).some(disabledByAdmin)
    const now = ec.user.nowTimestamp
    if (p.sync === false) {
        if (!bridge) return {chatBridgeId: null}
        bridge.setFields(
            {
                statusId: "CbsDisabled",
                lastStatusDate: now,
                deviceLoginKey: String(ec.user.loginKeyId),
                lastError: stopped ? bridge.lastError : "disconnected: " + L("Texts on the server turned off on the phone")
            },
            true,
            null,
            null
        )
        bridge.update()
        if (p.deleteRooms === true) dropRooms(bridge)
        ec.service.sync().name("org.moqui.chat.ChatServices.wake#BridgeDelivery").disableAuthz().call()
        return {chatBridgeId: bridge.chatBridgeId, importDone: !!configOf(bridge).importDone}
    }
    if (!syncAllowed() || stopped)
        return Object.assign(deny("syncOff", "Texts on the server are turned off on this server"), {httpStatus: 200})
    const lines = linesOf(p.lines)
    if (lines === null)
        return Object.assign(deny("badLines", "A phone has at most 4 SIM lines, each with its subscription and number"), {
            httpStatus: 400
        })
    const phoneName = (String(p.phoneName || "").trim() || L("Phone")).slice(0, 100)
    const config = bridge ? configOf(bridge) : {}
    Object.assign(config, {
        phoneName,
        lines,
        ownerUserId: me,
        pushService: p.pushService === true || p.pushService === false ? p.pushService : config.pushService !== false,
        importDone: p.importDone === true || p.importDone === false ? p.importDone : !!config.importDone
    })
    const fields = {
        configJson: JSON.stringify(config),
        name: ec.resource.expand("SIM texts of ${phoneName}", "", {phoneName}).slice(0, 255),
        deviceLoginKey: String(ec.user.loginKeyId),
        statusId: "CbsConnected",
        lastStatusDate: now,
        lastError: null
    }
    let created = false
    if (bridge) {
        bridge.setFields(fields, true, null, null)
        bridge.update()
    } else {
        bridge = ec.entity.makeValue(BRIDGE)
        bridge.setSequencedIdPrimary()
        bridge.setFields(
            Object.assign(fields, {
                typeEnumId: TYPE,
                adapterName: ADAPTER,
                ownerUserId: me,
                deviceInstallId: install,
                createdDate: now
            }),
            true,
            null,
            null
        )
        bridge.create()
        created = true
    }
    // the delivery worker starts the bridge's adapter, and what waited goes to the phone
    ec.service.sync().name("org.moqui.chat.ChatServices.wake#BridgeDelivery").disableAuthz().call()
    return {chatBridgeId: bridge.chatBridgeId, created, importDone: !!config.importDone}
}

/** The sync off, its rooms deleted: each room left by its owner, archived, unmapped, and its texts deleted by retention. */
function dropRooms(bridge) {
    const now = ec.user.nowTimestamp
    for (const mapping of Array.from(
        find(MAPPING).condition("chatBridgeId", bridge.chatBridgeId).condition("thruDate", null).list()
    )) {
        mapping.setFields({thruDate: now}, true, null, null)
        mapping.update()
        const room = find(ROOM).condition("chatRoomId", mapping.chatRoomId).forUpdate(true).one()
        if (!room) continue
        room.setFields({archivedDate: now, retentionDays: 1}, true, null, null)
        room.update()
        // its texts older than a day at once; the daily retention job takes the rest
        ec.service
            .sync()
            .name("org.moqui.chat.ChatServices.clean#RoomRetention")
            .parameters({chatRoomId: room.chatRoomId, retentionDays: 1})
            .disableAuthz()
            .call()
        const member = one(MEMBER, {chatRoomId: room.chatRoomId, userId: bridge.ownerUserId})
        if (member && !member.leftDate) {
            member.setFields({leftDate: now}, true, null, null)
            member.update()
            ec.service
                .sync()
                .name("org.moqui.chat.ChatServices.record#UserChange")
                .parameter("changeList", [
                    {
                        userIdList: [bridge.ownerUserId],
                        changeKind: "membership",
                        chatRoomId: room.chatRoomId,
                        change: {member: false, roleEnumId: null, action: "left"},
                        pushMessage: {kind: "room", action: "left", chatRoomId: room.chatRoomId}
                    }
                ])
                .disableAuthz()
                .call()
        }
    }
}

/**
 * Internal (receiveItems, in a transaction of its own): the room of one SIM thread, found or made under the bridge's row
 * lock: a CrtExternal room the bridge's owner owns and is the one local member of, with a mapping both ways. A group's
 * room needs its members' keys the first time (members, whose groupKey is externalRoomId). subId, the SIM the thread last
 * used, is kept in the mapping's metadataJson. Past maxRooms (2000) nothing is made: reasonCode roomLimit.
 */
function ensureRoom(p) {
    const chatBridgeId = p.chatBridgeId
    const externalRoomId = String(p.externalRoomId || "")
    if (!roomKeyOk(externalRoomId)) return refuse("badRoom", "A SIM room is a number, a sender or a group")
    const bridge = find(BRIDGE).condition("chatBridgeId", chatBridgeId).forUpdate(true).one()
    if (!bridge || bridge.typeEnumId !== TYPE || !bridge.ownerUserId) return refuse("unknownBridge", "Not a SIM bridge")
    const owner = bridge.ownerUserId
    const subId = p.subId != null && Number.isInteger(Number(p.subId)) ? Number(p.subId) : null
    const now = ec.user.nowTimestamp
    const originAt = Number(p.originDate) > 0 && Number(p.originDate) < Number(now) ? new Date(Number(p.originDate)) : now
    let mapping = Array.from(
        find(MAPPING)
            .condition("chatBridgeId", chatBridgeId)
            .condition("externalRoomId", externalRoomId)
            .condition("thruDate", null)
            .list()
    )[0]
    let room = mapping ? one(ROOM, {chatRoomId: mapping.chatRoomId}) : null
    let created = false
    if (room) {
        const metadata = metadataOf(mapping)
        if (subId != null && metadata.subId !== subId) {
            metadata.subId = subId
            mapping.setFields({metadataJson: JSON.stringify(metadata)}, true, null, null)
            mapping.update()
        }
        return {chatRoomId: room.chatRoomId, chatRoomBridgeId: mapping.chatRoomBridgeId, created}
    }
    let members = null
    if (GROUP.test(externalRoomId)) {
        members = Array.from(new Set(listOf(p.members) || [])).map(String)
        if (members.length < 2 || members.length > 20 || !members.every(personKeyOk))
            return refuse("noMembers", "A group room names its members")
        if (groupKey(members) !== externalRoomId) return refuse("badRoom", "A group room is the key of its members")
        members.sort()
    }
    const maxRooms = Number(configOf(bridge).maxRooms) > 0 ? Math.floor(Number(configOf(bridge).maxRooms)) : DEFAULT_MAX_ROOMS
    if (find(MAPPING).condition("chatBridgeId", chatBridgeId).condition("thruDate", null).count() >= maxRooms)
        return {reasonCode: "roomLimit"}
    const theirs = members ? members.map(key => key.replace(/^x:/, "")).join(", ") : externalRoomId.replace(/^x:/, "")
    room = ec.entity.makeValue(ROOM)
    room.setSequencedIdPrimary()
    room.setFields(
        {
            roomTypeEnumId: "CrtExternal",
            roomName: theirs.slice(0, 255),
            topic: (members
                ? ec.resource.expand("Group texts with ${theirs} on this phone", "", {theirs})
                : ec.resource.expand("Texts with ${theirs} on this phone", "", {theirs})
            ).slice(0, 255),
            visibilityEnumId: "CrvMembers",
            lastEventSeq: 0,
            // dated by the text that makes it: an import's rooms stay in their own order, below newer rooms
            lastEventDate: originAt
        },
        true,
        null,
        null
    )
    // An inbound worker creates the room on behalf of the bridge owner.
    room.set("createdByUserId", owner)
    room.create()
    // a mapping whose room is gone ends, and the thread gets a new room
    if (mapping) {
        mapping.setFields({thruDate: now}, true, null, null)
        mapping.update()
    }
    const metadata = {}
    if (members) metadata.members = members
    if (subId != null) metadata.subId = subId
    mapping = ec.entity.makeValue(MAPPING)
    mapping.setSequencedIdPrimary()
    mapping.setFields(
        {
            chatRoomId: room.chatRoomId,
            chatBridgeId,
            externalRoomId,
            externalRoomName: theirs.slice(0, 255),
            directionEnumId: "CrbBoth",
            fromDate: now,
            metadataJson: Object.keys(metadata).length ? JSON.stringify(metadata) : null
        },
        true,
        null,
        null
    )
    mapping.create()
    created = true
    const actorOf =
        ec.service
            .sync()
            .name("org.moqui.chat.ChatServices.get#LocalActors")
            .parameter("userIdList", [owner])
            .disableAuthz()
            .call()?.actorMap || {}
    const row = ec.entity.makeValue(MEMBER)
    row.setFields(
        {
            chatRoomId: room.chatRoomId,
            chatActorId: actorOf[owner],
            userId: owner,
            roleEnumId: "CmrOwner",
            joinedDate: now,
            lastReadEventSeq: 0,
            notificationLevelEnumId: "CnlAll",
            isPinned: "N",
            isMuted: "N"
        },
        true,
        null,
        null
    )
    row.create()
    ec.service
        .sync()
        .name("org.moqui.chat.ChatServices.record#UserChange")
        .parameter("changeList", [
            {
                userIdList: [owner],
                changeKind: "membership",
                chatRoomId: room.chatRoomId,
                change: {member: true, roleEnumId: "CmrOwner", action: "joined"},
                pushMessage: {kind: "room", action: "joined", chatRoomId: room.chatRoomId}
            }
        ])
        .disableAuthz()
        .call()
    return {chatRoomId: room.chatRoomId, chatRoomBridgeId: mapping.chatRoomBridgeId, created}
}

/** Internal (receiveItems): the caller checked and the bridge touched, in a transaction of its own. */
function checkPhone(p) {
    const found = phoneBridge(p.installId, {lock: true})
    if (!found.bridge || found.reasonCode) return {reasonCode: found.reasonCode, httpStatus: found.httpStatus}
    touch(found.bridge)
    if (p.importDone === true) {
        const config = configOf(found.bridge)
        if (config.importDone !== true) {
            config.importDone = true
            found.bridge.setFields({configJson: JSON.stringify(config)}, true, null, null)
            found.bridge.update()
        }
    }
    return {chatBridgeId: found.bridge.chatBridgeId}
}

/**
 * An item of the phone checked: null when it is good, else why not (its reasonCode), the item alone refused. files are
 * the post's files; used holds the indexes earlier items took (a file is one item's: its stored copy is read once).
 */
function itemRefusal(item, files, used) {
    if (!item || typeof item !== "object" || Array.isArray(item)) return "malformed"
    if (Object.keys(item).some(key => !ITEM_FIELDS.includes(key))) return "unknownField"
    if (item.type !== "message") return "malformed"
    const room = String(item.externalRoomId || "")
    if (!roomKeyOk(room)) return "badRoom"
    if (!EVENT_ID.test(String(item.externalEventId || ""))) return "badEvent"
    const echo = item.ownerEcho === true
    if (item.ownerEcho != null && typeof item.ownerEcho !== "boolean") return "malformed"
    const sender = blank(item.externalUserId) ? null : String(item.externalUserId)
    if (!echo && (!sender || !personKeyOk(sender))) return "badSender"
    if (echo && sender && !personKeyOk(sender)) return "badSender"
    // in a thread of one, the other is the sender
    if (!echo && !GROUP.test(room) && sender !== room) return "badSender"
    if (item.text != null && (typeof item.text !== "string" || item.text.length > MAX_TEXT)) return "malformed"
    const origin = Number(item.originDate)
    if (!Number.isFinite(origin) || origin <= 0) return "badDate"
    if (item.subId != null && !Number.isInteger(Number(item.subId))) return "malformed"
    if (item.members != null) {
        const members = listOf(item.members)
        if (!GROUP.test(room) || members === null || members.length < 2 || members.length > 20 || !members.every(personKeyOk))
            return "badMembers"
    }
    const indexes = item.files == null ? [] : listOf(item.files)
    if (
        indexes === null ||
        indexes.length > MAX_ITEM_FILES ||
        indexes.some(at => !Number.isInteger(at) || at < 0 || at >= files.length)
    )
        return "badFiles"
    if (new Set(indexes).size !== indexes.length || indexes.some(at => used.has(at))) return "fileReused"
    if (indexes.some(at => !files[at] || typeof files[at] !== "object")) return "badFiles"
    if (indexes.some(at => Number(files[at].size) > maxFileBytes())) return "fileTooLarge"
    if (blank(item.text) && !indexes.length) return "empty"
    return null
}

/**
 * simIn: texts from the phone, live or the import's: itemList (at most 50) and fileList (at most 20, an item's files their
 * indexes, each file one item's). Only a post that is not a list or is over those limits is refused whole (400); an item
 * that breaks a rule (another field than ITEM_FIELDS, a bad key, id or sender, a file over chat@attachment-max-bytes or
 * taken by an earlier item) is rejected alone, with its reasonCode, and the others are taken. A date ahead of the
 * server's clock is taken as now. Each file is kept by the server and the item's media set to its sim:upload/<id>; an
 * item seen before (ChatEventExternal) is a duplicate; the rooms are ensured; then one ingest#Event under the bridge's
 * mark (transportVerified), a text older than 10 minutes as backfill. A stored file no message took is removed, however
 * the post ends. Out: outcomeList [{externalEventId, outcome, reasonCode}], reasonCode, httpStatus.
 */
function receiveItems(p) {
    const items = listOf(p.itemList)
    const files = listOf(p.fileList) || []
    if (items === null) return Object.assign(deny("malformed", "The items are a list"), {httpStatus: 400})
    if (items.length > MAX_ITEMS || files.length > MAX_FILES)
        return Object.assign(deny("tooMany", "A post has at most 50 items and 20 files"), {httpStatus: 400})
    const checked =
        ec.service
            .sync()
            .name("org.moqui.chat.SimServices.check#SimPhone")
            .parameters({installId: p.installId, importDone: p.importDone === true})
            .requireNewTransaction(true)
            .disableAuthz()
            .call() || {}
    if (!checked.chatBridgeId) {
        ec.message.clearErrors()
        return {reasonCode: checked.reasonCode || "notThisPhone", httpStatus: checked.httpStatus || 403, outcomeList: []}
    }
    const chatBridgeId = checked.chatBridgeId
    const outcomeList = []
    const work = []
    // each item on its own: one that breaks a rule is rejected, and the rest go on
    const used = new Set()
    for (const item of items) {
        const reasonCode = itemRefusal(item, files, used)
        const id =
            item && typeof item === "object" && !blank(item.externalEventId) ? String(item.externalEventId).slice(0, 64) : null
        if (reasonCode) {
            ec.logger.warn(`SIM bridge ${chatBridgeId}: item ${id} from the phone rejected: ${reasonCode}`)
            outcomeList.push({externalEventId: id, outcome: "rejected", reasonCode})
            continue
        }
        for (const at of Array.from(item.files || [])) used.add(at)
        const known = one(EXTERNAL, {chatBridgeId, externalRoomId: item.externalRoomId, externalEventId: item.externalEventId})
        if (known)
            outcomeList.push({
                externalEventId: item.externalEventId,
                outcome: known.originEnumId === "CeoOutbound" ? "echo" : "duplicate",
                reasonCode: null
            })
        else work.push(item)
    }
    // the rooms, each in a transaction of its own (ingest refuses an unmapped room); a group's with its members
    const roomOf = {}
    for (const item of work) {
        const key = item.externalRoomId
        if (roomOf[key] && !roomOf[key].reasonCode) continue
        const room =
            ec.service
                .sync()
                .name("org.moqui.chat.SimServices.ensure#Room")
                .parameters({
                    chatBridgeId,
                    externalRoomId: key,
                    // a group's members from any item of the room, so a first item refused leaves the rest a room
                    members: item.members || (work.find((other) => other.externalRoomId === key && other.members) || {}).members || null,
                    subId: item.subId ?? null,
                    originDate: Math.min(Number(item.originDate), nowMs())
                })
                .requireNewTransaction(true)
                .disableAuthz()
                .call() || {}
        const failed = ec.message.hasError() || !room.chatRoomId
        if (failed) ec.message.clearErrors()
        roomOf[key] = failed ? {reasonCode: room.reasonCode || "noRoom"} : room
    }
    const now = nowMs()
    const stored = {}
    const taken = new Set()
    try {
        return ingestItems(p, {chatBridgeId, work, roomOf, files, stored, taken, outcomeList, now})
    } finally {
        // a file no message took (its text refused, the ingest refused) is not kept
        for (const item of work) {
            if (taken.has(item.externalEventId)) continue
            for (const at of Array.from(item.files || [])) {
                if (stored[at]) ec.resource.getLocationReference(`dbresource://chat-sim/${chatBridgeId}/${stored[at]}`).delete()
            }
        }
    }
}

/** receiveItems' ingest of the items it took: their files stored, then ingest#Event under the bridge's mark. */
function ingestItems(p, {chatBridgeId, work, roomOf, files, stored, taken, outcomeList, now}) {
    const ingestList = []
    for (const item of work) {
        const room = roomOf[item.externalRoomId]
        if (room.reasonCode) {
            outcomeList.push({externalEventId: item.externalEventId, outcome: "rejected", reasonCode: room.reasonCode})
            continue
        }
        // the files kept by the server, named by an id only it makes; the adapter reads each once (sim:upload/<id>)
        const media = []
        for (const at of Array.from(item.files || [])) {
            const file = files[at]
            if (!stored[at]) {
                const id = String(
                    ec.resource.digestText(chatBridgeId + "|" + item.externalEventId + "|" + at + "|" + now, "sha256")
                ).slice(0, 32)
                ec.resource.getLocationReference(`dbresource://chat-sim/${chatBridgeId}/${id}`).putUpload(file)
                stored[at] = id
            }
            media.push({
                url: "sim:upload/" + stored[at],
                contentType: blank(file.contentType) ? null : String(file.contentType).slice(0, 100),
                fileName: blank(file.fileName) ? null : String(file.fileName).slice(0, 200),
                size: Number(file.size) || null
            })
        }
        // a phone clock ahead of the server's: taken as now
        const origin = Math.min(Number(item.originDate), now)
        const entry = {
            itemId: item.externalEventId,
            type: "message",
            externalRoomId: item.externalRoomId,
            externalEventId: item.externalEventId,
            externalUserId:
                item.ownerEcho === true
                    ? blank(item.externalUserId)
                        ? "owner"
                        : String(item.externalUserId)
                    : String(item.externalUserId),
            text: blank(item.text) ? "" : String(item.text),
            originDate: origin,
            media
        }
        if (item.ownerEcho === true) entry.ownerEcho = true
        if (now - origin > BACKFILL_MILLIS) entry.backfill = true
        ingestList.push(entry)
    }
    if (ingestList.length) {
        const ids = ingestList
            .map(item => item.externalEventId)
            .sort()
            .join(",")
        const transactionId = "sim:" + chatBridgeId + ":" + String(ec.resource.digestText(ids, "sha256")).slice(0, 40)
        const shared = ec.context.sharedMap
        const marked = shared._chatBridgeWebhook
        shared._chatBridgeWebhook = chatBridgeId
        let ingested
        try {
            ingested =
                ec.service
                    .sync()
                    .name("org.moqui.chat.ChatBridgeServices.ingest#Event")
                    .parameters({chatBridgeId, transactionId, transportVerified: true, itemList: ingestList})
                    .disableAuthz()
                    .call() || {}
        } finally {
            shared._chatBridgeWebhook = marked === undefined ? null : marked
        }
        if (ec.message.hasError()) {
            const reason = ec.message.errorsString
            ec.message.clearErrors()
            return {reasonCode: ingested.reasonCode || "refused", reason, httpStatus: 400, outcomeList}
        }
        for (const outcome of Array.from(ingested.outcomeList || [])) {
            outcomeList.push({externalEventId: outcome.itemId, outcome: outcome.outcome, reasonCode: outcome.reasonCode || null})
        }
    }
    for (const outcome of outcomeList) if (outcome.outcome === "accepted") taken.add(outcome.externalEventId)
    return {chatBridgeId, outcomeList}
}

/** The numbers a room's texts go to: its number, a short code's digits, or a group's members. */
function numbersOf(mapping) {
    const key = String(mapping.externalRoomId || "")
    const plain = one => String(one).replace(/^x:/, "")
    if (GROUP.test(key)) return Array.from(metadataOf(mapping).members || []).map(plain)
    return [plain(key)]
}

/** The pending deliveries of the bridge that the phone sends, each with its event and mapping. */
function pendingOf(chatBridgeId, chatBridgeDeliveryId) {
    let rows = find(DELIVERY).condition("chatBridgeId", chatBridgeId).condition("statusId", "CdsPending")
    if (chatBridgeDeliveryId) rows = rows.condition("chatBridgeDeliveryId", chatBridgeDeliveryId)
    const out = []
    for (const row of Array.from(rows.orderBy("createdDate").limit(50).list())) {
        const event = one(EVENT, {chatRoomId: row.chatRoomId, eventSeq: row.eventSeq})
        const mapping = one(MAPPING, {chatRoomBridgeId: row.chatRoomBridgeId})
        // a key that is not the SIM's (a mapping not made by ensure#Room) is never handed to the phone to text
        if (
            !event ||
            !mapping ||
            !roomKeyOk(String(mapping.externalRoomId || "")) ||
            event.eventTypeEnumId !== "CetMessage" ||
            event.redactedDate
        )
            continue
        out.push({row, event, mapping, content: parseJson(event.contentJson, {}) || {}})
    }
    return out
}

/**
 * simOutbox: what waits for the phone to send, oldest first, at most 50: [{chatBridgeDeliveryId, externalRoomId, numbers,
 * subId (the SIM the thread last used, else none: Android's default), text, files: [{index, contentType, size}]}].
 */
function outbox(p) {
    const found = phoneBridge(p.installId, {})
    if (!found.bridge || found.reasonCode) return {reasonCode: found.reasonCode, httpStatus: found.httpStatus, deliveryList: []}
    touch(found.bridge)
    const deliveryList = pendingOf(found.bridge.chatBridgeId, null).map(({row, event, mapping, content}) => ({
        chatBridgeDeliveryId: row.chatBridgeDeliveryId,
        externalRoomId: mapping.externalRoomId,
        numbers: numbersOf(mapping),
        subId: metadataOf(mapping).subId ?? null,
        text: event.bodyText || "",
        files: Array.from(content.attachments || []).map((file, index) => ({
            index,
            contentType: file.contentType || null,
            size: file.fileSize != null ? Number(file.fileSize) : null
        }))
    }))
    return {chatBridgeId: found.bridge.chatBridgeId, deliveryList}
}

/** simFile: file index of a pending delivery of the bridge: its location, name and type for the response, else a reasonCode. */
function file(p) {
    const found = phoneBridge(p.installId, {})
    if (!found.bridge || found.reasonCode) return {reasonCode: found.reasonCode, httpStatus: found.httpStatus}
    touch(found.bridge)
    const pending = pendingOf(found.bridge.chatBridgeId, String(p.chatBridgeDeliveryId || ""))[0]
    const listed = pending ? Array.from(pending.content.attachments || [])[Number(p.index)] : null
    const row = listed ? one(ATTACHMENT, {chatAttachmentId: listed.chatAttachmentId}) : null
    if (
        !row ||
        row.chatRoomId !== pending.row.chatRoomId ||
        Number(row.eventSeq) !== Number(pending.row.eventSeq) ||
        blank(row.location)
    ) {
        return {reasonCode: "notFound", httpStatus: 404}
    }
    return {location: row.location, fileName: row.fileName || "file", contentType: row.contentType || null}
}

/**
 * simSent: what came of a send of the phone. sent: the delivery accepted with remoteEventId externalEventId (a pending
 * one, or one failed as phoneUnreachable, which the late send corrects), and its ChatEventExternal (CeoOutbound) so the
 * text never comes back as the phone's; failed: CdsFailed simFailed with Android's result code; uncertain: CdsUncertain;
 * delivered: the delivery's receipt (note#DeliveryReceipt). The room hears of it. Out: outcome (accepted, failed,
 * uncertain, delivered, duplicate, stale), reasonCode.
 */
function finishSend(p) {
    const found = phoneBridge(p.installId, {})
    if (!found.bridge || found.reasonCode) return {reasonCode: found.reasonCode, httpStatus: found.httpStatus}
    touch(found.bridge)
    const chatBridgeId = found.bridge.chatBridgeId
    const status = String(p.status || "")
    if (!["sent", "failed", "uncertain", "delivered"].includes(status))
        return Object.assign(deny("badStatus", "A send is sent, failed, uncertain or delivered"), {httpStatus: 400})
    const row = find(DELIVERY)
        .condition("chatBridgeDeliveryId", String(p.chatBridgeDeliveryId || ""))
        .condition("chatBridgeId", chatBridgeId)
        .forUpdate(true)
        .one()
    if (!row) return {reasonCode: "notFound", httpStatus: 404}
    const externalEventId = blank(p.externalEventId) ? null : String(p.externalEventId)
    if (externalEventId && !EVENT_ID.test(externalEventId))
        return Object.assign(deny("badEvent", "The phone names its text by its id"), {httpStatus: 400})
    const now = ec.user.nowTimestamp
    const pending = row.statusId === "CdsPending"
    const late = row.statusId === "CdsFailed" && row.reasonCode === "phoneUnreachable"
    let outcome = "stale"
    if (status === "sent") {
        if (!externalEventId) return Object.assign(deny("badEvent", "The phone names its text by its id"), {httpStatus: 400})
        if (row.statusId === "CdsAccepted" && row.remoteEventId === externalEventId) outcome = "duplicate"
        else if (pending || late) {
            row.setFields(
                {
                    statusId: "CdsAccepted",
                    remoteEventId: externalEventId,
                    acceptedDate: now,
                    reasonCode: null,
                    lastError: null,
                    leaseOwner: null,
                    leaseExpireDate: null,
                    nextAttemptDate: null
                },
                true,
                null,
                null
            )
            row.update()
            const mapping = one(MAPPING, {chatRoomBridgeId: row.chatRoomBridgeId})
            const externalRoomId = mapping ? mapping.externalRoomId : null
            if (externalRoomId && !one(EXTERNAL, {chatBridgeId, externalRoomId, externalEventId})) {
                const external = ec.entity.makeValue(EXTERNAL)
                external.setSequencedIdPrimary()
                external.setFields(
                    {
                        chatRoomId: row.chatRoomId,
                        eventSeq: Number(row.eventSeq),
                        chatBridgeId,
                        chatRoomBridgeId: row.chatRoomBridgeId,
                        externalRoomId,
                        externalEventId,
                        originEnumId: "CeoOutbound",
                        originDate: now,
                        createdDate: now
                    },
                    true,
                    null,
                    null
                )
                external.create()
            }
            outcome = "accepted"
        }
    } else if (status === "failed" && pending) {
        const code = blank(p.errorCode) ? "" : String(p.errorCode).slice(0, 40)
        row.setFields(
            {
                statusId: "CdsFailed",
                reasonCode: "simFailed",
                lastError: code
                    ? ec.resource.expand("The phone did not send it (${code})", "", {code})
                    : L("The phone did not send it"),
                leaseOwner: null,
                leaseExpireDate: null
            },
            true,
            null,
            null
        )
        row.update()
        outcome = "failed"
    } else if (status === "uncertain" && pending) {
        row.setFields(
            {
                statusId: "CdsUncertain",
                reasonCode: "uncertain",
                lastError: L("The phone may or may not have sent it"),
                leaseOwner: null,
                leaseExpireDate: null
            },
            true,
            null,
            null
        )
        row.update()
        outcome = "uncertain"
    } else if (status === "delivered") {
        const remote = row.remoteEventId || externalEventId
        if (remote) {
            const noted =
                ec.service
                    .sync()
                    .name("org.moqui.chat.ChatBridgeServices.note#DeliveryReceipt")
                    .parameters({chatBridgeId, remoteEventId: remote, status: "delivered", receiptDate: now})
                    .disableAuthz()
                    .call() || {}
            outcome = noted.found ? "delivered" : "stale"
        }
        return {outcome, reasonCode: null}
    }
    if (outcome === "accepted" || outcome === "failed" || outcome === "uncertain") {
        ec.service
            .sync()
            .name("org.moqui.chat.ChatBridgeServices.push#DeliveryState")
            .parameters({chatRoomId: row.chatRoomId, eventSeq: Number(row.eventSeq)})
            .disableAuthz()
            .call()
    }
    return {outcome, reasonCode: null}
}

/**
 * The answer of a /qapps sim transition to the phone: out as JSON without its httpStatus, which is the response's status
 * (else the status of the errors, ec.message.errorStatus: 500 with a fault, which the phone's outbox tries again, 401 or
 * 403, which it holds until a sign-in, 400 with refusals, 200 without: MD5-5); the errors as reason, and the reasonCode
 * failed for a fault, refused otherwise.
 */
function respond(p) {
    const out = Object.assign({}, p.out || {})
    const errors = ec.message.hasError() ? ec.message.errorsString : null
    const errorStatus = ec.message.errorStatus()
    ec.message.clearErrors()
    const status = Number(out.httpStatus) || (errors ? errorStatus : 200)
    delete out.httpStatus
    if (errors && !out.reason) out.reason = errors
    if (status !== 200 && !out.reasonCode) out.reasonCode = status === 500 ? "failed" : "refused"
    // written as it is: sendJsonResponse answers 200 whatever the status set
    ec.web.response.setStatus(status)
    ec.web.response.setContentType("application/json")
    ec.web.response.write(JSON.stringify(out))
    return {}
}

const operations = {storeBridge, ensureRoom, checkPhone, receiveItems, outbox, file, finishSend, respond}

function execute(op, parameters) {
    if (!operations[op]) throw new Error("Unknown SIM operation " + op)
    // each operation checks who may do it itself (the phone of the current user's own bridge, or an internal caller);
    // its rows are written with authorization off, and it is back on after, however the operation ends
    const authzWasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return operations[op](parameters) || {}
    } finally {
        if (!authzWasDisabled) ec.artifactExecution.enableAuthz()
    }
}

;({execute})
