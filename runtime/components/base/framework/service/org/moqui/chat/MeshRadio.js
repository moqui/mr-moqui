// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// A mesh radio's custody, health and positions (org.moqui.chat.MeshRadioServices; plans/archive/Chat-Mesh.md §4.11,
// §4.12, CM8; docs/interfaces/Chat-Mesh.md). The node holding each radio (crates/moqui-channels/src/mesh) does what is
// asked here: it reads and seals the key, gives it to a replacement, sets the advert's position, and writes the radio's
// health to its MeshRadioState row, which the readiness check and the screens read.
//
// - Custody (ChatBridgeAdmin): findCare, keepKey, giveKey, forgetKey, setPosition. The key itself is never read here:
//   only whether one is kept, and the public key it belongs to.
// - Health: readiness, the provider chat.meshRadios.
// - Positions: features, the Mesh radios map layer (ChatBridgeAdmin); storeAddressPosition, a person's own switch for
//   their coordinates on the mesh.

const RADIO = "moqui.chat.MeshRadio"
// a radio with what its node last read of it (MeshRadioState), for the health and the screens
const RADIO_AND_STATE = "moqui.chat.MeshRadioAndState"
const BRIDGE = "moqui.chat.ChatBridge"
const ADDRESS = "moqui.chat.ChatAddress"
/** The mesh networks, and whether each one's radio gives its key to the server (its traits' custody: a radio running
 *  Meshtastic keeps its own, CM11b). */
const CUSTODY = {MnMeshCore: true, MnMeshtastic: false}
const NETWORKS = Object.keys(CUSTODY)
/** Whether a radio's network offers key custody (MeshCore for a row that names no network). */
const custodyOffered = row => CUSTODY[row.networkEnumId || "MnMeshCore"] === true
const MINUTE = 60000
/** Not connected for less than this: still connecting (a start, a reconnect's backoff). */
const CONNECTING_MS = 2 * MINUTE
/** A connected radio's row is written each minute: no write for this long and its node may have stopped. */
const SILENT_MS = 3 * MINUTE
/** Connected, but its link lost again and again for this long (the node clears it after 2 minutes up): unstable. */
const UNSTABLE_MS = 5 * MINUTE
/** A battery under this, in millivolts, is low (a single LiPo cell near empty). */
const LOW_BATTERY_MV = 3400
/** The oldest delivery waiting this long: the radio is behind. */
const BEHIND_MS = 60 * MINUTE
/** A budget that held something back within this is short. */
const LIMITED_MS = 10 * MINUTE
const QUEUE_CAP = 50
const FEATURE_CAP = 1000
/** The sealed permission that keeps, gives and deletes a radio's key, besides ChatBridgeAdmin. */
const KEY_PERMISSION = "MESH_RADIO_KEY"

const find = entity => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()
const {blank} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const L = text => ec.l10n.localize(text)
const say = (text, values) => ec.resource.expand(L(text), "", values || {})
const toMillis = value => {
    if (value == null || value === "") return null
    const number = Number(value)
    return Number.isNaN(number) ? new Date(String(value)).getTime() : number
}
const nowMs = () => toMillis(ec.user.nowTimestamp)
const numberOf = value => (value == null || value === "" ? null : typeof value === "object" ? value.toNumber() : Number(value))
const fingerprintOf = key =>
    String(key || "")
        .slice(0, 16)
        .match(/.{1,4}/g)
        ?.join(" ") || ""
const when = millis => (millis == null ? "" : ec.l10n.format(new Date(millis), "yyyy-MM-dd HH:mm"))

function refuse(reasonCode, text) {
    ec.message.addError(L(text))
    return {reasonCode}
}

function admin() {
    if (ec.user.hasPermission("ChatBridgeAdmin")) return true
    ec.message.addError(L("Chat bridges are for administrators"))
    return false
}

function radioOf(meshRadioId) {
    return blank(meshRadioId) ? null : one(RADIO, {meshRadioId: String(meshRadioId).trim()})
}

/** An age as a person reads it: 40 s, 12 min, 3 h, 2 days. */
function ageText(ms) {
    if (ms == null) return ""
    const seconds = Math.max(0, Math.round(ms / 1000))
    if (seconds < 90) return say("${n} s", {n: seconds})
    if (seconds < 90 * 60) return say("${n} min", {n: Math.round(seconds / 60)})
    if (seconds < 36 * 3600) return say("${n} h", {n: Math.round(seconds / 3600)})
    return say("${n} days", {n: Math.round(seconds / 86400)})
}

// ---------- health ----------

/** A radio's health as its row says, at `now`: {state, reasonCode, message}. */
function healthOf(row, now) {
    const statusAt = toMillis(row.lastStatusDate)
    const frameAt = toMillis(row.lastFrameDate)
    const writtenAt = Math.max(frameAt || 0, toMillis(row.airtimeDate) || 0) || null
    const battery = row.batteryMv == null ? null : Number(row.batteryMv)
    const depth = row.queueDepth == null ? 0 : Number(row.queueDepth)
    const cap = row.queueCap == null ? QUEUE_CAP : Number(row.queueCap)
    const oldestAt = toMillis(row.queueOldestDate)
    const unacked = row.unackedCount == null ? 0 : Number(row.unackedCount)
    const used = row.airtimeUsedMs == null ? null : Number(row.airtimeUsedMs)
    const allowed = row.airtimeAllowedMs == null ? null : Number(row.airtimeAllowedMs)
    const limitedAt = toMillis(row.limitedDate)
    const seen = [
        frameAt != null ? say("last frame ${age} ago", {age: ageText(now - frameAt)}) : L("no frame yet"),
        battery != null ? say("battery ${volts} V", {volts: (battery / 1000).toFixed(2)}) : null,
        say("${depth} waiting", {depth}) + (oldestAt != null ? say(", the oldest ${age}", {age: ageText(now - oldestAt)}) : ""),
        say("${count} not acknowledged", {count: unacked}),
        used != null && allowed
            ? say("airtime ${used} of ${allowed} s", {used: Math.round(used / 1000), allowed: Math.round(allowed / 1000)})
            : null
    ]
        .filter(Boolean)
        .join("; ")
    // when it first lost its link and has not stayed connected since (the node keeps it until 2 minutes connected): a
    // radio that drops and comes back over and over is down from then, not connecting again each time
    const downSince = toMillis(row.downSinceDate)
    if (row.statusId !== "MrsConnected") {
        const since = downSince ?? statusAt ?? toMillis(row.createdDate)
        if (since != null && now - since < CONNECTING_MS)
            return {state: "warning", reasonCode: "RADIO_CONNECTING", message: say("Connecting: ${seen}", {seen})}
        return {
            state: "failed",
            reasonCode: "RADIO_DOWN",
            message: say("Not answering since ${since}: messages to it wait, and its rooms say so. ${seen}", {
                since: since == null ? L("it was added") : when(since),
                seen
            })
        }
    }
    if (writtenAt == null || now - writtenAt >= SILENT_MS)
        return {
            state: "failed",
            reasonCode: "RADIO_SILENT",
            message: say("Nothing from it for ${age}: the node holding it may have stopped. ${seen}", {
                age: writtenAt == null ? L("ever") : ageText(now - writtenAt),
                seen
            })
        }
    if (downSince != null && now - downSince >= UNSTABLE_MS)
        return {
            state: "warning",
            reasonCode: "RADIO_UNSTABLE",
            message: say("It keeps losing its link, since ${since}: ${seen}", {since: when(downSince), seen})
        }
    if (battery != null && battery > 0 && battery < LOW_BATTERY_MV)
        return {state: "warning", reasonCode: "LOW_BATTERY", message: say("Its battery is low: ${seen}", {seen})}
    if (depth >= cap) return {state: "warning", reasonCode: "QUEUE_FULL", message: say("Its queue is full: ${seen}", {seen})}
    if (oldestAt != null && now - oldestAt >= BEHIND_MS)
        return {state: "warning", reasonCode: "QUEUE_BEHIND", message: say("It is behind: ${seen}", {seen})}
    if (limitedAt != null && now - limitedAt < LIMITED_MS)
        return {state: "warning", reasonCode: "AIRTIME_SHORT", message: say("Its airtime is short: ${seen}", {seen})}
    return {state: "ready", reasonCode: null, message: say("Connected: ${seen}", {seen})}
}

/** The radios of bridges that are not disabled, with their bridges. */
function liveRadios() {
    const radios = Array.from(find(RADIO_AND_STATE).orderBy("createdDate").list())
    if (!radios.length) return []
    const bridges = {}
    for (const row of find(BRIDGE)
        .condition(
            "chatBridgeId",
            "in",
            radios.map(radio => radio.chatBridgeId)
        )
        .list())
        bridges[row.chatBridgeId] = row
    return radios
        .filter(radio => bridges[radio.chatBridgeId] && bridges[radio.chatBridgeId].statusId !== "CbsDisabled")
        .map(radio => ({radio, bridge: bridges[radio.chatBridgeId]}))
}

// a 403, not a fault (Refusals.js)
function denied(permission) {
    throw ec.resource
        .script("component://framework/service/org/moqui/Refusals.js")
        .denied("PERMISSION_DENIED: " + permission + " is required")
}

function readiness(p) {
    if (String(p.providerKey || "") !== "chat.meshRadios") throw new Error("Unknown mesh readiness check " + p.providerKey)
    if (!ec.user.hasPermission("ChatBridgeAdmin") && !ec.user.hasPermission("ADMIN_CONNECTION_VIEW"))
        denied("ADMIN_CONNECTION_VIEW")
    const now = nowMs()
    const live = liveRadios()
    if (!live.length)
        return {
            checks: [
                {
                    checkKey: "chat.meshRadios",
                    title: L("Mesh radios"),
                    state: "ready",
                    reasonCode: null,
                    message: L("No mesh radio is attached"),
                    subject: L("Instance")
                }
            ]
        }
    return {
        checks: live.map(({radio, bridge}) =>
            Object.assign(
                {
                    checkKey: "chat.meshRadio." + radio.meshRadioId,
                    title: L("Mesh radio"),
                    subject: bridge.name || radio.radioName || radio.meshRadioId
                },
                healthOf(radio, now)
            )
        )
    }
}

// ---------- custody ----------

function findCare() {
    if (!admin()) return {radioList: []}
    const now = nowMs()
    return {
        radioList: Array.from(find(RADIO_AND_STATE).orderBy("createdDate").list()).map(row => {
            const health = healthOf(row, now)
            let pending = false
            try {
                pending = !blank(row.keyRequestJson)
            } catch (err) {
                pending = false
            }
            return {
                meshRadioId: row.meshRadioId,
                // its key is read or given only over a link no other machine can read (serial, a loopback address)
                keyLinkSafe: linkSafe(row),
                // its network gives the key at all (CM11b)
                keyOffered: custodyOffered(row),
                keyAllowed: ec.user.hasPermission(KEY_PERMISSION),
                keyKept: !blank(row.keySealed),
                keyFingerprint: row.keyPublicKey ? fingerprintOf(row.keyPublicKey) : "",
                keyMatches: !blank(row.keyPublicKey) && row.keyPublicKey === row.publicKey,
                keyKeptDate: toMillis(row.keyKeptDate),
                keyKeptText: when(toMillis(row.keyKeptDate)),
                keyGivenDate: toMillis(row.keyGivenDate),
                keyGivenText: when(toMillis(row.keyGivenDate)),
                keyPending: pending,
                keyResultText: row.keyResultText || null,
                advertLatitude: numberOf(row.advertLatitude),
                advertLongitude: numberOf(row.advertLongitude),
                unackedCount: row.unackedCount == null ? 0 : Number(row.unackedCount),
                queueDepth: row.queueDepth == null ? 0 : Number(row.queueDepth),
                queueOldestDate: toMillis(row.queueOldestDate),
                lastFrameDate: toMillis(row.lastFrameDate),
                batteryMv: row.batteryMv == null ? null : Number(row.batteryMv),
                healthState: health.state,
                healthText: health.message
            }
        })
    }
}

/**
 * Whether the link to a radio cannot be read by another machine: serial (USB), or TCP to a loopback address literal (a
 * name, even localhost, may resolve elsewhere). A trusted network is not enough: the key would cross it in the clear
 * (crates/moqui-channels/src/mesh/custody.rs link_safe, which the node checks again).
 */
function linkSafe(row) {
    if (row.connectionKind === "serial") return !blank(row.serialPath)
    if (row.connectionKind !== "tcp") return false
    const host = String(row.tcpHost || "")
        .trim()
        .toLowerCase()
        .replace(/^\[|\]$/g, "")
    return /^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(host) || host === "::1" || host === "0:0:0:0:0:0:0:1"
}

/** Whether the caller may act on a radio's key: ChatBridgeAdmin, the sealed MESH_RADIO_KEY and a recent sign-in. */
function keyCaller() {
    if (!admin()) return {reasonCode: "notAllowed"}
    return sealedCaller(KEY_PERMISSION, "A radio's key needs the Mesh radio key permission")
}

/** Why the caller may not do what needs the sealed `permission` (`text`, when they lack it) and a recent sign-in. */
function sealedCaller(permission, text) {
    if (!ec.user.hasPermission(permission)) return refuse("notAllowed", text)
    // require#RecentAuth, with authorization on (this file's operations run with it off, which that service would take
    // as a job's call and pass): refused, it adds its error and the X-Moqui-Reauth header, so a browser form asks the
    // user to confirm who they are and sends again
    ec.artifactExecution.enableAuthz()
    let recent
    try {
        recent = ec.service.sync().name("org.moqui.sso.RecentAuthServices.require#RecentAuth").call() || {}
    } finally {
        ec.artifactExecution.disableAuthz()
    }
    if (recent.recent !== true) return {reasonCode: "reauthRequired"}
    return null
}

/**
 * A request of the key for the node holding the radio, which it does and clears: for the radio the caller saw
 * (expectKey, its key as its row says), within two minutes, and only over a link no other machine can read.
 */
function askKey(row, op) {
    if (!custodyOffered(row))
        return refuse("notOffered", "This radio's network keeps its key in the radio: it is not kept on the server")
    if (!linkSafe(row))
        return refuse(
            "unsafeLink",
            "This radio is on a network link, which is not encrypted, so its key would cross the network: attach it by USB, or on this machine (a loopback address)"
        )
    if (blank(row.publicKey)) return refuse("notSeen", "The radio has not said who it is yet: wait for it to connect")
    row.set("keyRequestJson", JSON.stringify({op, requestedBy: ec.user.userId, at: nowMs(), expectKey: row.publicKey}))
    row.set("keyResultText", L("Waiting for the radio"))
    row.update()
    return {}
}

function keepKey(p) {
    const refused = keyCaller()
    if (refused) return refused
    const row = radioOf(p.meshRadioId)
    if (!row) return refuse("notFound", "No such radio")
    // a kept key of another radio (the one this replaced) is never overwritten: it is deleted first
    if (!blank(row.keySealed) && row.keyPublicKey !== row.publicKey)
        return refuse("otherKeyKept", "The key of another radio is kept: delete the kept key first")
    return askKey(row, "keep")
}

function giveKey(p) {
    const refused = keyCaller()
    if (refused) return refused
    const row = radioOf(p.meshRadioId)
    if (!row) return refuse("notFound", "No such radio")
    if (blank(row.keySealed))
        return refuse("noKeyKept", "No key of this radio is kept: keep it first, from the radio it belongs to")
    return askKey(row, "give")
}

function forgetKey(p) {
    const refused = keyCaller()
    if (refused) return refused
    const row = radioOf(p.meshRadioId)
    if (!row) return refuse("notFound", "No such radio")
    row.set("keySealed", null)
    row.set("keyPublicKey", null)
    row.set("keyKeptDate", null)
    // a request the node has not done yet is withdrawn: its outcome is not written over this (custody.rs step)
    row.set("keyRequestJson", null)
    row.set("keyResultText", L("The kept key was deleted"))
    row.update()
    return {}
}

function setPosition(p) {
    if (!admin()) return {}
    const row = radioOf(p.meshRadioId)
    if (!row) return refuse("notFound", "No such radio")
    if (p.clear === true || p.clear === "true") {
        row.set("advertLatitude", null)
        row.set("advertLongitude", null)
    } else {
        const latitude = blank(p.latitude) ? NaN : Number(String(p.latitude).trim())
        const longitude = blank(p.longitude) ? NaN : Number(String(p.longitude).trim())
        // 0, 0 is how a radio says it has none
        if (
            !Number.isFinite(latitude) ||
            !Number.isFinite(longitude) ||
            Math.abs(latitude) > 90 ||
            Math.abs(longitude) > 180 ||
            (latitude === 0 && longitude === 0)
        )
            return refuse("badPosition", "A position is a latitude and a longitude in degrees")
        row.set("advertLatitude", Math.round(latitude * 1e6) / 1e6)
        row.set("advertLongitude", Math.round(longitude * 1e6) / 1e6)
    }
    row.update()
    return {}
}

// ---------- positions ----------

function extentOf(value) {
    const extent = value && typeof value === "object" ? value : {}
    const [west, south, east, north] = ["west", "south", "east", "north"].map(side => Number(extent[side]))
    const valid =
        [west, south, east, north].every(Number.isFinite) &&
        Math.abs(west) <= 180 &&
        Math.abs(east) <= 180 &&
        Math.abs(south) <= 90 &&
        Math.abs(north) <= 90 &&
        south <= north
    if (!valid) throw new Error("The map extent is not west, south, east and north in degrees")
    return {west, south, east, north}
}

/** Whether a point is in the extent; one that crosses the antimeridian (west east of east) wraps. */
function within(box, latitude, longitude) {
    if (latitude < box.south || latitude > box.north) return false
    return box.west <= box.east ? longitude >= box.west && longitude <= box.east : longitude >= box.west || longitude <= box.east
}

/** features: the server's radios and the radios they heard with a position, for a bridge administrator only. */
function features(p) {
    const box = extentOf(p.extent)
    const limit = Math.max(0, Math.min(Math.floor(Number(p.limit) || 0), FEATURE_CAP))
    if (!limit || !ec.user.hasPermission("ChatBridgeAdmin")) return {features: [], truncated: false}
    // a radio linked to a user is never on the layer: its position is its person's to share
    const linked = new Set(
        Array.from(
            find(ADDRESS).condition("networkEnumId", "in", NETWORKS).condition("thruDate", null).selectField("externalKey").list()
        ).map(row => String(row.externalKey || "").toLowerCase())
    )
    const now = nowMs()
    const out = []
    const seen = new Set()
    for (const {radio, bridge} of liveRadios()) {
        const name = bridge.name || radio.radioName || radio.meshRadioId
        const latitude = numberOf(radio.advertLatitude)
        const longitude = numberOf(radio.advertLongitude)
        if (latitude != null && longitude != null && within(box, latitude, longitude)) {
            seen.add(String(radio.publicKey || radio.meshRadioId).toLowerCase())
            out.push({
                featureId: "radio:" + radio.meshRadioId,
                label: say("${name} (this server's radio)", {name}),
                geometry: {type: "Point", coordinates: [longitude, latitude]},
                links: []
            })
        }
        let heard = {}
        try {
            heard = JSON.parse(String(radio.heardJson || "{}")) || {}
        } catch (err) {
            heard = {}
        }
        for (const contact of Array.from(heard.contacts || [])) {
            const key = String(contact.key || "").toLowerCase()
            const lat = Number(contact.lat)
            const lon = Number(contact.lon)
            if (!key || seen.has(key) || linked.has(key) || contact.lat == null || contact.lon == null) continue
            if (!Number.isFinite(lat) || !Number.isFinite(lon) || !within(box, lat, lon)) continue
            seen.add(key)
            const heardAt = toMillis(contact.lastHeard)
            const words = [
                contact.kind ? L(String(contact.kind)) : null,
                contact.hops == null ? L("flood") : say("${hops} hops", {hops: contact.hops}),
                heardAt != null
                    ? say("heard ${age} ago by ${name}", {age: ageText(now - heardAt), name})
                    : say("heard by ${name}", {name})
            ].filter(Boolean)
            out.push({
                featureId: "heard:" + key.slice(0, 16),
                label: String(contact.name || fingerprintOf(key)).slice(0, 60) + " (" + words.join(", ") + ")",
                geometry: {type: "Point", coordinates: [lon, lat]},
                links: []
            })
        }
    }
    out.sort((a, b) => a.label.localeCompare(b.label))
    return {features: out.slice(0, limit), truncated: out.length > limit}
}

function storeAddressPosition(p) {
    const row = blank(p.chatAddressId) ? null : one(ADDRESS, {chatAddressId: String(p.chatAddressId).trim()})
    const mine = row && row.userId === ec.user.userId
    if (!row || row.thruDate || (!mine && !ec.user.hasPermission("ChatBridgeAdmin")))
        return refuse("notFound", "No such address of yours")
    const on = p.sendPosition === true || p.sendPosition === "true"
    // a person's position goes out only by their own choice: an administrator may only turn it off
    if (on && !mine) return refuse("notYours", "Only its own user lets their position go out on the mesh")
    row.set("sendPosition", on ? "Y" : "N")
    row.update()
    return {}
}

const operations = {findCare, keepKey, giveKey, forgetKey, setPosition, readiness, features, storeAddressPosition}

function execute(op, parameters) {
    if (!operations[op]) throw new Error("Unknown mesh radio operation " + op)
    // each operation checks who may do it itself; its rows are written with authorization off, and it is back on
    // after, however the operation ends
    const authzWasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return operations[op](parameters || {}) || {}
    } finally {
        if (!authzWasDisabled) ec.artifactExecution.enableAuthz()
    }
}

;({execute, sealedCaller})
