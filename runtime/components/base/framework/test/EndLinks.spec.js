// The links, codes and tokens that were given out, ended all at once (docs/security/Credentials.md, "Ending access"):
// org.moqui.admin.IdentityServices.revoke#AllAccess with the kinds factorRecoveries, issuedAccess, otherLinks and mcpTokens (and shareLinks and fastTokens) and with countOnly, and the
// same for `moqui operator end-links`, which has no signed-in user and must say why. The runs are in transactions the spec
// rolls back, so the other specs' codes and links are as they were.
// Run: ./moq test framework --spec EndLinks
const USER = "SPEC_ENL_USER"
const LINK_KINDS = ["factorRecoveries", "issuedAccess", "portalLinks", "otherLinks", "mcpTokens", "shareLinks", "fastTokens"]
const later = Date.now() + 86400000

const make = (entityName, fields) => ec.entity.makeValue(entityName).setFields(fields, true, null, null).create()
const one = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz().one()
const millis = value => (value == null ? null : Number(value))
const byOperator = parameters =>
    ec.resource.script("component://framework/service/org/moqui/admin/Identity.js")
        .execute("endAccessByOperator", Object.assign({uid: "0", reason: "Spec restore"}, parameters))

// What each of the spec's rows says of its own end.
const state = () => ({
    resetPassword: one("moqui.security.UserAccount", {userId: USER}).resetPassword,
    earlierReset: one("moqui.security.UserResetPassword", {userResetPasswordId: "SPEC_ENL_RESET"}) != null,
    sentCode: millis(one("moqui.security.UserAuthcFactor", {factorId: "SPEC_ENL_SENT"}).thruDate),
    printedCode: millis(one("moqui.security.UserAuthcFactor", {factorId: "SPEC_ENL_PRINTED"}).thruDate),
    appCode: one("moqui.security.UserAppCode", {codeHash: "spec-enl"}) != null,
    edgeCode: millis(one("moqui.edge.EdgePairingCode", {edgePairingCodeId: "SPEC_ENL_EDGE"}).expireDate),
    registration: millis(one("moqui.security.public.RegistrationChallenge", {registrationChallengeId: "SPEC_ENL_REG"}).expireDate),
    locationLink: one("moqui.maps.LocationShareAudience", {locationShareId: "SPEC_ENL_SHARE", audienceSeqId: "01"}).revokedDate != null,
    locationUser: one("moqui.maps.LocationShareAudience", {locationShareId: "SPEC_ENL_SHARE", audienceSeqId: "02"}).revokedDate != null,
    fileAddress: one("moqui.xmpp.XmppUpload", {xmppUploadId: "SPEC_ENL_UPLOAD"}).tokenHash === "spec-enl",
    turn: one("moqui.agent.AgentRemoteTurn", {turnId: "SPEC_ENL_TURN"}).closedDate != null,
    callback: one("moqui.agent.AgentPushConfig", {pushConfigId: "SPEC_ENL_PUSH"}) != null,
    invite: one("moqui.chat.ChatInviteLink", {chatInviteLinkId: "SPEC_ENL_INVITE"}).revokedDate != null,
    fastToken: millis(one("moqui.xmpp.XmppFastToken", {fastTokenId: "SPEC_ENL_FAST"}).expireDate),
    recovery: one("moqui.security.FactorRecovery", {factorRecoveryId: "SPEC_ENL_RECOVERY"}).statusId
})
const auditRows = () => ec.entity.find("moqui.entity.EntityAuditLog").condition({pkPrimaryValue: "_NA_", changedFieldName: "allAccess"}).disableAuthz().list()
const secretReads = () => {
    ec.factory.flushSecretLog()
    return ec.entity.find("moqui.security.SecretAccessLog").condition("pkText", "in", ["SPEC_ENL_INVITE", "SPEC_ENL_FAST"]).disableAuthz().count()
}

// the reads of the recoveries' secrets and the radios' command keys, which are counted
const countedReads = () => {
    ec.factory.flushSecretLog()
    return Array.from(ec.entity.find("moqui.security.SecretAccessLog").condition("entityName", "in",
        ["moqui.security.FactorRecovery", "moqui.chat.ChatAddress"]).disableAuthz().list()).reduce((sum, row) => sum + Number(row.accessCount), 0)
}

function rolledBack(action) {
    const began = ec.transaction.begin(null)
    try {
        return action()
    } finally {
        ec.transaction.rollback(began, "Spec links rolled back", null)
    }
}
function refusal(action) {
    try {
        action()
        return ""
    } catch (error) {
        return String(error.message || error)
    } finally {
        ec.message.clearErrors()
    }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        const now = ec.user.nowTimestamp
        make("moqui.security.UserAccount", {userId: USER, username: "spec.endlinks", userFullName: "Spec end links",
            resetPassword: "spec-enl", resetPasswordSetDate: now})
        make("moqui.security.UserResetPassword", {userResetPasswordId: "SPEC_ENL_RESET", userId: USER, resetPassword: "spec-enl", fromDate: now})
        make("moqui.security.UserAuthcFactor", {factorId: "SPEC_ENL_SENT", userId: USER, factorTypeEnumId: "UafSingleUse",
            fromFactorId: "UserAccountEmail", fromDate: now, thruDate: later})
        make("moqui.security.UserAuthcFactor", {factorId: "SPEC_ENL_PRINTED", userId: USER, factorTypeEnumId: "UafSingleUse",
            fromDate: now, thruDate: later})
        make("moqui.security.FactorRecovery", {factorRecoveryId: "SPEC_ENL_RECOVERY", userId: USER, statusId: "FrecRequested",
            requestedDate: now, expireDate: later, cancelHash: "spec-enl", cancelToken: "spec-enl"})
        make("moqui.security.UserAppCode", {codeHash: "spec-enl", userId: USER, expireDate: later})
        make("moqui.edge.EdgePairingCode", {edgePairingCodeId: "SPEC_ENL_EDGE", codeHash: "spec-enl", createdDate: now, expireDate: later})
        make("moqui.security.public.RegistrationChallenge", {registrationChallengeId: "SPEC_ENL_REG", tokenHash: "spec-enl", expireDate: later})
        make("moqui.maps.LocationShare", {locationShareId: "SPEC_ENL_SHARE", ownerUserId: USER, fromDate: now, thruDate: later})
        make("moqui.maps.LocationShareAudience", {locationShareId: "SPEC_ENL_SHARE", audienceSeqId: "01", audienceTypeEnumId: "LsaLink",
            tokenHash: "spec-enl", tokenSelector: "SPEC_ENL", fromDate: now})
        make("moqui.maps.LocationShareAudience", {locationShareId: "SPEC_ENL_SHARE", audienceSeqId: "02", audienceTypeEnumId: "LsaUser",
            userId: USER, fromDate: now})
        make("moqui.xmpp.XmppUpload", {xmppUploadId: "SPEC_ENL_UPLOAD", tokenHash: "spec-enl", userId: USER, fileName: "spec.txt",
            createdDate: now, completedDate: now})
        make("moqui.agent.AgentRemoteTurn", {turnId: "SPEC_ENL_TURN", tokenHash: "spec-enl", createdDate: now, expireDate: later})
        make("moqui.agent.AgentPushConfig", {pushConfigId: "SPEC_ENL_PUSH", userId: USER, url: "https://example.org/spec", createdDate: now})
        make("moqui.chat.ChatAddress", {chatAddressId: "SPEC_ENL_RADIO", userId: USER, networkEnumId: "MnMeshCore",
            externalKey: "e0".repeat(32), addressName: "Spec radio", linkedDate: now, commandKey: "spec-enl"})
        make("moqui.chat.ChatInviteLink", {chatInviteLinkId: "SPEC_ENL_INVITE", tokenHash: "spec-enl", tokenText: "spec-enl",
            createdByUserId: USER, createdDate: now})
        make("moqui.xmpp.XmppFastToken", {fastTokenId: "SPEC_ENL_FAST", userId: USER, appPasswordId: "SPEC_ENL", token: "spec-enl",
            createdDate: now, expireDate: later})
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const [entityName, conditions] of [
            ["moqui.xmpp.XmppFastToken", {fastTokenId: "SPEC_ENL_FAST"}],
            ["moqui.chat.ChatAddress", {chatAddressId: "SPEC_ENL_RADIO"}],
            ["moqui.chat.ChatInviteLink", {chatInviteLinkId: "SPEC_ENL_INVITE"}],
            ["moqui.agent.AgentPushConfig", {pushConfigId: "SPEC_ENL_PUSH"}],
            ["moqui.agent.AgentRemoteTurn", {turnId: "SPEC_ENL_TURN"}],
            ["moqui.xmpp.XmppUpload", {xmppUploadId: "SPEC_ENL_UPLOAD"}],
            ["moqui.maps.LocationShareAudience", {locationShareId: "SPEC_ENL_SHARE"}],
            ["moqui.maps.LocationShare", {locationShareId: "SPEC_ENL_SHARE"}],
            ["moqui.security.public.RegistrationChallenge", {registrationChallengeId: "SPEC_ENL_REG"}],
            ["moqui.edge.EdgePairingCode", {edgePairingCodeId: "SPEC_ENL_EDGE"}],
            ["moqui.security.UserAppCode", {codeHash: "spec-enl"}],
            ["moqui.security.FactorRecovery", {userId: USER}],
            ["moqui.security.UserAuthcFactor", {userId: USER}],
            ["moqui.security.UserResetPassword", {userId: USER}],
            ["moqui.security.UserAccount", {userId: USER}]
        ])
            ec.entity.find(entityName).condition(conditions).disableAuthz().deleteAll()
    }
})

feature("The operator's run counts each kind and writes nothing, then ends them and says who asked and why", {
    when() {
        const before = state()
        ec.user.logoutUser()
        ec.artifactExecution.disableAuthz()
        const readsBefore = secretReads()
        const counted = byOperator({kindList: LINK_KINDS, countOnly: true})
        const readsAfter = secretReads()
        const afterCount = state()
        const auditedByCount = auditRows().length
        const ended = rolledBack(() => {
            const reads = countedReads()
            const answer = byOperator({kindList: LINK_KINDS})
            const audit = auditRows()
            byOperator({kindList: ["meshRadios"]})
            const read = countedReads() - reads
            const {cancelHash, cancelToken} = one("moqui.security.FactorRecovery", {factorRecoveryId: "SPEC_ENL_RECOVERY"})
            const {thruDate, commandKey} = one("moqui.chat.ChatAddress", {chatAddressId: "SPEC_ENL_RADIO"})
            return {answer, read, secrets: [cancelHash, cancelToken, commandKey].filter(Boolean).length, radioEnded: !!thruDate,
                state: state(), again: byOperator({kindList: LINK_KINDS, countOnly: true}),
                audit: audit.map(row => ({by: row.changedByUserId, reason: row.changeReason, summary: row.newValueText}))}
        })
        return {before, counted, readsBefore, readsAfter, afterCount, auditedByCount, ended, now: Date.now() + 1000}
    },
    then({before, counted, readsBefore, readsAfter, afterCount, auditedByCount, ended, now}) {
        counted.failedKinds.length == 0 && LINK_KINDS.every(kind => counted.revokedCounts[kind] >= 0)
        counted.revokedCounts.issuedAccess >= 6 && counted.revokedCounts.otherLinks >= 2 && counted.revokedCounts.mcpTokens >= 2
        counted.revokedCounts.shareLinks >= 1 && counted.revokedCounts.fastTokens >= 1
        counted.revokedCounts.factorRecoveries >= 1 && before.recovery == "FrecRequested"
        // the links' and tokens' own texts are read by none of it
        readsAfter == readsBefore
        JSON.stringify(afterCount) == JSON.stringify(before) && auditedByCount == 0
        ended.answer.failedKinds.length == 0 && ended.read == 0
        ended.radioEnded && ended.secrets == 0
        LINK_KINDS.every(kind => ended.answer.revokedCounts[kind] == counted.revokedCounts[kind])
        LINK_KINDS.every(kind => ended.again.revokedCounts[kind] == 0)
        ended.state.resetPassword == null && !ended.state.earlierReset
        ended.state.sentCode <= now && ended.state.printedCode == later
        !ended.state.appCode && ended.state.edgeCode <= now && ended.state.registration <= now
        ended.state.locationLink && !ended.state.locationUser && !ended.state.fileAddress
        ended.state.invite && ended.state.fastToken <= now
        ended.state.turn && !ended.state.callback && ended.state.recovery == "FrecCancelled"
        ended.audit.length == 1 && ended.audit[0].by == null
        ended.audit[0].reason == "moqui operator (uid 0): Spec restore" && ended.audit[0].summary.includes("issuedAccess: ")
    }
})

// No transaction of the spec's is in place, so each group of rows ends in its own. SPEC_ENL_2's new value has
// a character the database keeps in no text, and the last set names no entity.
feature("A row that cannot be written stays alone: the other rows of its group and of the other sets end", {
    when() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        const upload = "moqui.xmpp.XmppUpload"
        const ids = [1, 2, 3].map(number => "SPEC_ENL_" + number)
        for (const id of ids)
            make(upload, {xmppUploadId: id, tokenHash: id, userId: USER, fileName: "spec-group.txt", createdDate: ec.user.nowTimestamp})
        const {endGiven} = ec.resource.script("component://framework/service/org/moqui/admin/GivenLinks.js")
        const mine = {entity: upload, fields: "xmppUploadId,tokenHash", conditions: {fileName: "spec-group.txt"}}
        const written = endGiven([
            Object.assign({set: row => ({tokenHash: row.xmppUploadId === ids[1] ? String.fromCharCode(0) : "ended " + row.xmppUploadId})}, mine),
            {entity: "moqui.spec.NoSuchEntity", fields: "id"}
        ], false)
        const hashes = ids.map(id => one(upload, {xmppUploadId: id}).tokenHash)
        const deleted = endGiven([mine], false)
        return {written, hashes, deleted, left: ec.entity.find(upload).condition({fileName: "spec-group.txt"}).disableAuthz().count()}
    },
    then({written, hashes, deleted, left}) {
        written.endedCount == 2 && written.failedCount == 2
        hashes.join() == "ended SPEC_ENL_1,SPEC_ENL_2,ended SPEC_ENL_3"
        deleted.endedCount == 3 && deleted.failedCount == 0 && left == 0
    }
})

// a reason with a character the database keeps in no text
feature("The operator's run answers its counts, and names the audit row, when that row cannot be written", {
    when() {
        ec.user.logoutUser()
        ec.artifactExecution.disableAuthz()
        return rolledBack(() => byOperator({kindList: ["mcpTokens"], reason: "Spec" + String.fromCharCode(0) + "restore"}))
    },
    then(answer) {
        answer.failedKinds.join() == "auditRow" && answer.revokedCounts.mcpTokens >= 2
    }
})

feature("The operator's run needs a reason and known kinds, and is not for a signed-in user", {
    when() {
        ec.user.logoutUser()
        ec.artifactExecution.disableAuthz()
        const noReason = refusal(() => byOperator({kindList: LINK_KINDS, reason: " "}))
        const unknown = refusal(() => byOperator({kindList: ["issuedAccess", "spec"]}))
        ec.user.internalLoginUser("john.doe")
        const signedIn = refusal(() => byOperator({kindList: LINK_KINDS}))
        return {noReason, unknown, signedIn, state: state()}
    },
    then({noReason, unknown, signedIn, state}) {
        noReason.includes("Give the reason")
        unknown.includes("Unknown kinds: spec")
        signedIn.includes("use revoke#AllAccess")
        state.resetPassword == "spec-enl" && !state.locationLink && state.callback
    }
})
