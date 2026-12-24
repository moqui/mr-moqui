// What was given out and is not a key of an account, ended all at once: the codes, links and tokens that the kinds issuedAccess,
// otherLinks and mcpTokens of org.moqui.admin.IdentityServices.revoke#AllAccess end, and the helper a component ends its own
// with, by a rule on end#ComponentLinks (docs/security/Credentials.md, "Ending access"). Each family is a set:
//
//     {entity, fields, conditions, live, set}
//
// fields are the ones read (the key, and what live asks), so no secret is read; conditions limit the find, live(row) says
// whether a row still works, and set() gives the fields that end it, or null to delete the row. endGiven ends the live rows
// of the sets and answers how many; with countOnly it counts them and writes nothing.
const {find, toMillis} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")

// Whether the row's date field is empty or still to come; and still to come, where an empty one opens nothing.
const before = field => row => (toMillis(row[field]) ?? Infinity) > toMillis(ec.user.nowTimestamp)
const until = field => row => (toMillis(row[field]) ?? 0) > toMillis(ec.user.nowTimestamp)
const now = (...fields) => () => Object.fromEntries(fields.map(field => [field, ec.user.nowTimestamp]))
const isSet = "is-not-null"

// A condition of a set is a value, or isSet for a field that has any.
function liveRows(each) {
    let query = find(each.entity, {})
    for (const [field, value] of Object.entries(each.conditions || {}))
        query = value === isSet ? query.condition(field, isSet, null) : query.condition(field, value)
    const rows = Array.from(query.selectFields(each.fields).orderByKey().list())
    return each.live ? rows.filter(each.live) : rows
}

// End the live rows of the sets, or count them. A row that cannot be written is logged by its entity, counted in failedCount
// and the rest go on.
function endGiven(sets, countOnly) {
    let endedCount = 0
    let failedCount = 0
    for (const each of sets) {
        const rows = liveRows(each)
        if (countOnly) {
            endedCount += rows.length
            continue
        }
        for (const row of rows) {
            try {
                const values = each.set ? each.set(row) : null
                if (values) {
                    for (const [field, value] of Object.entries(values)) row.set(field, value)
                    row.update()
                } else row.delete()
                endedCount++
            } catch (error) {
                ec.logger.error("A row of " + each.entity + " was not ended: " + error.message)
                failedCount++
            }
        }
    }
    return {endedCount, failedCount}
}

const ENDED_ADDRESS = "ended-"
const sets = {
    // the mailed passwords, and the codes that were sent, shown or handed to a program and wait for their use. Those of one
    // account end by impl/IssuedAccess.js
    issuedAccess: [
        {entity: "moqui.security.UserAccount", fields: "userId", conditions: {resetPassword: isSet},
            set: () => ({resetPassword: null, resetPasswordSetDate: null})},
        {entity: "moqui.security.UserResetPassword", fields: "userResetPasswordId"},
        // a sent code, by the factor it was sent for; a printed one has none and stays
        {entity: "moqui.security.UserAuthcFactor", fields: "factorId,thruDate",
            conditions: {factorTypeEnumId: "UafSingleUse", fromFactorId: isSet}, live: before("thruDate"), set: now("thruDate")},
        {entity: "moqui.security.UserAppCode", fields: "codeHash,expireDate", conditions: {usedDate: null},
            live: until("expireDate")},
        {entity: "moqui.security.ClientPairingCode", fields: "clientPairingCodeId,expireDate", conditions: {usedDate: null},
            live: until("expireDate")},
        {entity: "moqui.edge.EdgePairingCode", fields: "edgePairingCodeId,expireDate", conditions: {usedDate: null},
            live: until("expireDate"), set: now("expireDate")},
        {entity: "moqui.server.instance.AppInstancePairing", fields: "appInstanceId,pairingTokenExpireDate",
            conditions: {pairingTokenHash: isSet}, live: until("pairingTokenExpireDate"), set: now("pairingTokenExpireDate")},
        {entity: "moqui.chat.ChatAddressLinkCode", fields: "linkCodeId,expireDate", conditions: {usedDate: null},
            live: until("expireDate"), set: now("expireDate")},
        // a shared device's registration; the registered device is of the kind deviceCredentials
        {entity: "moqui.security.DeviceCredential", fields: "deviceCredentialId,codeExpireDate",
            conditions: {registrationCodeHash: isSet, redeemedDate: null, revokedDate: null}, live: until("codeExpireDate"),
            set: now("codeExpireDate")},
        {entity: "moqui.security.public.RegistrationChallenge", fields: "registrationChallengeId,expireDate",
            conditions: {usedDate: null}, live: until("expireDate"), set: now("expireDate")},
        {entity: "moqui.security.public.SsoHandoff", fields: "ssoHandoffId,expireDate,codeExpireDate", conditions: {usedDate: null},
            live: row => until("expireDate")(row) || until("codeExpireDate")(row), set: now("expireDate", "codeExpireDate")},
        {entity: "moqui.database.SqlRunToken", fields: "tokenHash,expireDate", live: until("expireDate"), set: now("expireDate")}
    ],
    otherLinks: [
        {entity: "moqui.maps.LocationShareAudience", fields: "locationShareId,audienceSeqId",
            conditions: {audienceTypeEnumId: "LsaLink", revokedDate: null}, set: now("revokedDate")},
        // an address of a file over XMPP: the row stays with its file, under no address. One made for a chat file is made
        // again under another address (chat/XmppFederation.js attachmentUrls)
        {entity: "moqui.xmpp.XmppUpload", fields: "xmppUploadId,tokenHash", live: row => !String(row.tokenHash).startsWith(ENDED_ADDRESS),
            set: row => ({tokenHash: ENDED_ADDRESS + row.xmppUploadId})}
    ],
    mcpTokens: [
        {entity: "moqui.agent.AgentRemoteTurn", fields: "turnId,expireDate", conditions: {closedDate: null}, live: until("expireDate"),
            set: now("closedDate")},
        // where a task's updates are posted, with the token its caller gave
        {entity: "moqui.agent.AgentPushConfig", fields: "pushConfigId"}
    ]
}

// The framework's own part of a kind.
const endOwn = (kind, countOnly) => endGiven(sets[kind] || [], countOnly)

;({endGiven, endOwn, isSet, before, until, now, ENDED_ADDRESS})
