// Ongoing location shares (location@allow-ongoing; LocationShares.js create, report, clean, remind): refused while the
// setting is off; an ongoing share keeps a real end, never more than location@max-share-hours ahead, moved forward on a
// report when less than half of the window is left (the answer carries it) and by the hourly clean when no report came;
// a share that is not ongoing ends as before; Stop and a device key's revoke end it, and it is not moved after; the
// setting turned off ends it at its current end; and the owner is reminded every location@ongoing-reminder-days, once.
// The people come from test/data/LocationRoomAudienceTestData.xml. Its shares are stopped in cleanup, so it runs again on
// --db existing.
// Run: ./moq test framework --spec LocationOngoing
const S = "org.moqui.maps.LocationServices."
const SAM = "LRA_SAM"
const ANA = "LRA_ANA"
const LUIS = "LRA_LUIS"
const OMAR = "LRA_OMAR"
const USERNAMES = {LRA_SAM: "lra.sam", LRA_ANA: "lra.ana", LRA_LUIS: "lra.luis", LRA_OMAR: "lra.omar"}
const MINUTE = 60000
const HOUR = 3600000
const DAY = 86400000
const WINDOW = 24 * HOUR
const shared = {}

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
// a call as the user, with authorization on: its results, and its errors as text
function as(userId, verbNoun, parameters) {
    ec.user.internalLoginUser(USERNAMES[userId])
    ec.artifactExecution.enableAuthz()
    let out = {}
    let thrown = ""
    try {
        out = ec.service.sync().name(S + verbNoun).parameters(parameters || {}).call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const at = millis => ec.user.setEffectiveTime(millis)
const later = millis => {
    shared.now += millis
    at(shared.now)
    return shared.now
}
const toUser = userId => ({audienceTypeEnumId: "LsaUser", userId})
const shareRow = shareId => sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", shareId).one())
const thruOf = shareId => ec.user.timestampMillis(shareRow(shareId).thruDate)
const report = (shareId, latitude) => {
    later(6000)
    return as(SAM, "report#Position", {shareId, latitude, longitude: "-111.9", observedDate: new Date(shared.now)})
}
const clean = () => sys(() => ec.service.sync().name(S + "clean#LocationShares").call() || {})
const capture = () => ec.factory.getTool("NotificationCapture")
const messagesOf = topic =>
    capture()
        .getMessages(topic)
        .map(row => Object.assign({userIds: Array.from(row.userIds || [])}, typeof row.message === "string" ? JSON.parse(row.message) : row.message))

spec({
    stepwise: true,
    setupSpec() {
        sys(() => ec.entity.makeDataLoader().location("component://framework/test/data/LocationRoomAudienceTestData.xml").load())
        shared.now = Math.floor(Date.now() / 1000) * 1000
        at(shared.now)
        setConf("location@allow-ongoing", "true")
        capture().enable()
        capture().clear()
    },
    cleanupSpec() {
        capture().disable()
        capture().clear()
        for (const userId of [SAM, LUIS])
            for (const share of Array.from(as(userId, "find#MyShares").shareList || [])) as(userId, "stop#Share", {shareId: share.shareId})
        ec.user.logoutUser()
    }
})

feature("an ongoing share is refused while location@allow-ongoing is off, and taken with a real end within the window when on", {
    when() {
        shared.refused = withConf("location@allow-ongoing", "false", () =>
            as(SAM, "create#Share", {audienceList: [toUser(ANA)], ongoing: true}))
        shared.made = as(SAM, "create#Share", {audienceList: [toUser(ANA)], ongoing: true, label: "Ongoing spec"})
        shared.shareId = shared.made.shareId
        shared.mine = Array.from(as(SAM, "find#MyShares").shareList || []).find(row => row.shareId === shared.shareId)
    },
    then() {
        shared.refused.reasonCode == "ONGOING_OFF"
        shared.refused.shareId == null
        shared.made.errors == ""
        shared.shareId != null
        shareRow(shared.shareId).thruDate != null
        thruOf(shared.shareId) <= shared.now + WINDOW
        thruOf(shared.shareId) > shared.now
        shared.mine.ongoing === true
        shareRow(shared.shareId).ongoing == "Y"
    }
})

feature("a report moves the end forward only when less than half of the window is left, and the answer carries the end", {
    when() {
        shared.firstThru = thruOf(shared.shareId)
        shared.early = report(shared.shareId, "40.1")
        later(13 * HOUR)
        capture().clear()
        shared.moved = report(shared.shareId, "40.2")
        shared.changed = messagesOf("locationShare:" + shared.shareId).filter(row => row.event === "changed")
    },
    then() {
        shared.early.statusCode == 200
        shared.early.thruDate == shared.firstThru
        shared.moved.statusCode == 200
        shared.moved.thruDate == shared.now + WINDOW
        thruOf(shared.shareId) == shared.now + WINDOW
        shared.changed.length == 1
        shared.changed[0].thruDate == shared.now + WINDOW
        shared.changed[0].userIds.includes(ANA)
    }
})

feature("with no report the hourly clean moves an ongoing share's end forward, and a share that is not ongoing ends as before", {
    when() {
        shared.plain = as(SAM, "create#Share", {audienceList: [toUser(ANA)], thruDate: new Date(shared.now + 2 * HOUR)}).shareId
        later(13 * HOUR)
        shared.cleaned = clean()
    },
    then() {
        shared.cleaned.movedCount >= 1
        thruOf(shared.shareId) == shared.now + WINDOW
        shareRow(shared.plain).endedDate != null
        shareRow(shared.plain).ongoing == "N"
        as(ANA, "get#Share", {shareId: shared.plain}).reasonCode == "SHARE_NOT_FOUND"
        as(ANA, "get#Share", {shareId: shared.shareId}).errors == ""
    }
})

feature("Stop ends an ongoing share at once: its reader sees no position, and the clean moves it no more", {
    when() {
        shared.stopped = as(SAM, "create#Share", {audienceList: [toUser(ANA)], ongoing: true}).shareId
        report(shared.stopped, "40.3")
        shared.readBefore = as(ANA, "get#Share", {shareId: shared.stopped})
        as(SAM, "stop#Share", {shareId: shared.stopped})
        shared.readAfter = as(ANA, "get#Share", {shareId: shared.stopped})
        shared.listed = Array.from(as(ANA, "find#SharedWithMe").shareList || []).some(row => row.shareId === shared.stopped)
        shared.endAtStop = thruOf(shared.stopped)
        later(13 * HOUR)
        clean()
    },
    then() {
        shared.readBefore.latest != null
        shared.readAfter.reasonCode == "SHARE_NOT_FOUND"
        shared.readAfter.latest == null
        !shared.listed
        shareRow(shared.stopped).endedDate != null
        thruOf(shared.stopped) == shared.endAtStop
    }
})

feature("a device key's revoke ends an ongoing share it sends, and it is not moved after", {
    when() {
        // a device key of Luis's, as the app's sign-in makes one (named), and a share sent from it
        const keys = () => sys(() => Array.from(ec.entity.find("moqui.security.UserLoginKey").condition("userId", LUIS).list()).map(row => row.loginKey))
        ec.user.internalLoginUser(USERNAMES[LUIS])
        const before = keys()
        const key = ec.user.getLoginKey()
        const hash = keys().find(found => !before.includes(found))
        sys(() => {
            const row = ec.entity.find("moqui.security.UserLoginKey").condition("loginKey", hash).one()
            row.deviceName = "Luis phone"
            row.update()
        })
        ec.user.internalLoginUser(USERNAMES[LUIS])
        ec.user.loginUserKey(key)
        ec.artifactExecution.enableAuthz()
        shared.deviceShare = ec.service.sync().name(S + "create#Share")
            .parameters({audienceList: [toUser(ANA)], ongoing: true}).call().shareId
        ec.message.clearErrors()
        shared.sentFrom = shareRow(shared.deviceShare).userLoginKeyId
        sys(() => ec.service.sync().name("org.moqui.impl.UserServices.revoke#UserDeviceKey").parameters({loginKey: hash}).call())
        ec.message.clearErrors()
        shared.revokedEnd = thruOf(shared.deviceShare)
        later(13 * HOUR)
        clean()
    },
    then() {
        shared.sentFrom != null
        shareRow(shared.deviceShare).revokedDate != null
        shareRow(shared.deviceShare).endedDate != null
        thruOf(shared.deviceShare) == shared.revokedEnd
        as(ANA, "get#Share", {shareId: shared.deviceShare}).reasonCode == "SHARE_NOT_FOUND"
    }
})

feature("turned off, location@allow-ongoing moves no end: the ongoing share ends at its current end", {
    when() {
        shared.endWhenOff = thruOf(shared.shareId)
        withConf("location@allow-ongoing", "false", () => {
            later(6 * HOUR)
            shared.offReport = report(shared.shareId, "40.4")
            shared.offClean = clean()
            later(shared.endWhenOff - shared.now + MINUTE)
            shared.offEnd = clean()
        })
    },
    then() {
        shared.offReport.statusCode == 200
        shared.offReport.thruDate == shared.endWhenOff
        shared.offClean.movedCount == 0
        shared.offEnd.endedCount >= 1
        shareRow(shared.shareId).endedDate != null
        thruOf(shared.shareId) == shared.endWhenOff
    }
})

feature("every location@ongoing-reminder-days the owner gets one notice listing each ongoing share and its audience, once a day", {
    when() {
        const first = as(OMAR, "create#Share", {audienceList: [toUser(SAM)], ongoing: true, label: "Omar one"}).shareId
        const second = as(OMAR, "create#Share", {audienceList: [toUser(ANA)], ongoing: true, label: "Omar two"}).shareId
        shared.omarShares = [first, second]
        // started 31 days ago, as a share kept on by its moving end
        sys(() =>
            ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", "in", shared.omarShares)
                .updateAll({fromDate: new Date(shared.now - 31 * DAY)})
        )
        capture().clear()
        shared.firstRun = sys(() => ec.service.sync().name(S + "remind#OngoingShares").call() || {})
        shared.notices = messagesOf("LocationOngoingReminder").filter(row => row.userIds.includes(OMAR))
        later(HOUR)
        shared.secondRun = sys(() => ec.service.sync().name(S + "remind#OngoingShares").call() || {})
        shared.noticesAfter = messagesOf("LocationOngoingReminder").filter(row => row.userIds.includes(OMAR))
        for (const shareId of shared.omarShares) as(OMAR, "stop#Share", {shareId})
    },
    then() {
        shared.firstRun.remindedCount >= 1
        shared.notices.length == 1
        shared.notices[0].shareList.length == 2
        shared.notices[0].shareList.map(row => row.shareId).sort().join(",") == shared.omarShares.slice().sort().join(",")
        shared.notices[0].shareList.some(row => row.audienceText.includes("Sam Rivera"))
        shared.notices[0].shareList.some(row => row.audienceText.includes("Ana Rivera"))
        shared.secondRun.remindedCount == 0
        shared.noticesAfter.length == 1
    }
})
