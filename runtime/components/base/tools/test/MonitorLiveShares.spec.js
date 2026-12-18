// Monitor › Live location (plans/archive/Location-Sharing.md §1, "Monitor shows counts only"; tools
// screen/System/Monitor/Location.xml, org.moqui.maps.LocationServices.get#LiveShareCounts, LocationShares.js liveCounts):
// the counts follow the shares that are on, by kind (a guest link not taken out, a chat link) and by their end (within
// the hour), a share with both kinds of link in both counts; a stopped share and one past its end that the hourly clean
// has not ended yet are not counted; an ongoing share does not end within the hour while location@allow-ongoing is true.
// The screen, rendered once in html (a plain XML screen), shows the four numbers and nothing of a share: no label,
// purpose, owner, share id or link. The service is no signed-in user's (a share's owner with ALL_USERS alone is refused
// it), and runs under the System app's screens. The counts are compared with those from before the spec's shares at the
// same time of the clock, so other specs' shares in the database do not matter. It stops its shares in cleanup, so it
// runs again on --db existing.
// Run: ./moq test tools --spec MonitorLiveShares
const S = "org.moqui.maps.LocationServices."
const COUNTS = S + "get#LiveShareCounts"
const A = "MON_LIVE_A"
const B = "MON_LIVE_B"
const MINUTE = 60000
const HOUR = 3600000
const NAMES = ["liveCount", "guestLinkCount", "chatLinkCount", "endingSoonCount"]
const shared = {}

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = userId => userId.toLowerCase().replace(/_/g, ".")
// a call as the user, with authorization on: its results, and its errors as text
function as(userId, name, parameters) {
    ec.user.internalLoginUser(username(userId))
    ec.artifactExecution.enableAuthz()
    let out = {}
    let thrown = ""
    try {
        out = ec.service.sync().name(name).parameters(parameters || {}).call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const at = millis => ec.user.setEffectiveTime(millis)
// the four counts as the system, at a time of the clock
function countsAt(millis) {
    at(millis)
    try {
        const out = sys(() => ec.service.sync().name(COUNTS).call())
        return NAMES.map(name => Number(out[name]))
    } finally {
        at(shared.now)
    }
}
// what the counts gained over those of before the spec's shares, at the same time: "live,guest,chat,soon"
const gained = (millis, before) =>
    countsAt(millis)
        .map((count, index) => count - before[index])
        .join(",")
const toUser = userId => ({audienceTypeEnumId: "LsaUser", userId})
const toLink = () => ({audienceTypeEnumId: "LsaLink"})
const linkEntry = shareId =>
    sys(() =>
        ec.entity
            .find("moqui.maps.LocationShareAudience")
            .condition({locationShareId: shareId, audienceTypeEnumId: "LsaLink"})
            .one()
    )

spec({
    stepwise: true,
    setupSpec() {
        shared.now = Math.floor(Date.now() / 1000) * 1000
        at(shared.now)
        sys(() => {
            for (const userId of [A, B])
                if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() === 0)
                    ec.entity
                        .makeValue("moqui.security.UserAccount")
                        .setAll({
                            userId,
                            username: username(userId),
                            userFullName: "Monitor live " + userId.slice(9),
                            disabled: "N"
                        })
                        .create()
        })
        // the times the counts are read at, and the counts there before any share of the spec
        shared.later = shared.now + 2.5 * HOUR
        shared.lastHour = shared.now + 23.5 * HOUR
        shared.before = countsAt(shared.now)
        shared.beforeLater = countsAt(shared.later)
        shared.beforeLastHour = countsAt(shared.lastHour)
    },
    cleanupSpec() {
        at(null)
        for (const userId of [A, B])
            for (const share of Array.from(as(userId, S + "find#MyShares").shareList || []))
                as(userId, S + "stop#Share", {shareId: share.shareId})
        sys(() => ec.entity.find("moqui.chat.ChatLiveShare").condition("ownerUserId", "in", [A, B]).deleteAll())
        ec.user.logoutUser()
    }
})

feature("the counts follow the live shares by kind and by their end, and a stopped share or one past its end is not counted", {
    when() {
        // a share with a user for three hours; one with a guest link for half an hour; one with a user for two hours
        // that gets a guest link and a chat link
        const plain = as(A, S + "create#Share", {
            audienceList: [toUser(B)],
            thruDate: new Date(shared.now + 3 * HOUR),
            label: "MonLiveVanSeven",
            purposeText: "MonLivePurpose"
        })
        const guest = as(A, S + "create#Share", {
            audienceList: [toLink()],
            thruDate: new Date(shared.now + 30 * MINUTE),
            label: "MonLiveGuest"
        })
        const both = as(B, S + "create#Share", {
            audienceList: [toUser(A), toLink()],
            thruDate: new Date(shared.now + 2 * HOUR),
            label: "MonLiveBoth"
        })
        // the chat link as ChatLocationServices.send#LiveLocation writes it with its message (framework ChatLocation spec):
        // the room and message of the share, ids only
        sys(() =>
            ec.entity
                .makeValue("moqui.chat.ChatLiveShare")
                .setAll({
                    chatRoomId: "MON_LIVE_ROOM",
                    eventSeq: 1,
                    locationShareId: both.shareId,
                    ownerUserId: B,
                    createdDate: ec.user.nowTimestamp
                })
                .createOrUpdate()
        )
        Object.assign(shared, {plain, guest, both})
        const started = gained(shared.now, shared.before)
        // the link of the share with both is taken out by its owner, then the guest link's share is stopped
        const revoked = as(B, S + "revoke#Audience", {
            shareId: both.shareId,
            audienceSeqId: linkEntry(both.shareId).audienceSeqId
        })
        const linkOut = gained(shared.now, shared.before)
        const stopped = as(A, S + "stop#Share", {shareId: guest.shareId})
        const afterStop = gained(shared.now, shared.before)
        // two and a half hours on, with no clean run: the two hour share is past its end, the three hour one ends within
        // the hour
        const pastEnd = gained(shared.later, shared.beforeLater)
        return {plain, guest, both, started, revoked, linkOut, stopped, afterStop, pastEnd}
    },
    then({plain, guest, both, started, revoked, linkOut, stopped, afterStop, pastEnd}) {
        plain.errors == "" && guest.errors == "" && both.errors == ""
        !!plain.shareId && !!guest.shareId && !!both.shareId
        // three on, two of them with a guest link, one with a chat link (in both counts), one ending within the hour
        started == "3,2,1,1"
        revoked.errors == ""
        linkOut == "3,1,1,1"
        stopped.errors == ""
        afterStop == "2,0,1,0"
        pastEnd == "1,0,0,1"
    }
})

feature("an ongoing share in the last hour of its window does not end within the hour while location@allow-ongoing is true", {
    when() {
        const ongoing = withConf("location@allow-ongoing", "true", () =>
            as(A, S + "create#Share", {audienceList: [toUser(B)], ongoing: true, label: "MonLiveOngoing"})
        )
        shared.ongoing = ongoing
        // half an hour before its end, with no report and no clean run: its end would be moved forward, or, with the
        // setting off, it ends there
        const moved = withConf("location@allow-ongoing", "true", () => gained(shared.lastHour, shared.beforeLastHour))
        const ends = withConf("location@allow-ongoing", "false", () => gained(shared.lastHour, shared.beforeLastHour))
        return {ongoing, moved, ends}
    },
    then({ongoing, moved, ends}) {
        ongoing.errors == "" && !!ongoing.shareId
        moved == "1,0,0,0"
        ends == "1,0,0,1"
    }
})

feature("Monitor › Live location shows the four counts and nothing of a share, and a share's owner is refused the counts", {
    when() {
        const counts = countsAt(shared.now)
        // a share's owner, with ALL_USERS alone: the service is not one of LocationShareServices
        const owner = as(A, COUNTS)
        const ownerOwn = as(A, S + "find#MyShares")
        // the one render, in html, as an administrator of the System app
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.enableAuthz()
        const str = ec.screen
            .makeTest()
            .rootScreen("component://tools/screen/System.xml")
            .renderMode("html")
            .render("Monitor/Location", {}, null)
        const page = {status: str.status, errors: str.errorMessages.join(" | "), output: String(str.output || "")}
        ec.message.clearErrors()
        const link = linkEntry(shared.both.shareId)
        // each row of the list as "name:value", in its order, the tags taken out
        const rows = Array.from(page.output.matchAll(/<tr[\s\S]*?<\/tr>/g)).map(row =>
            Array.from(row[0].matchAll(/<td[^>]*>([\s\S]*?)<\/td>/g))
                .map(cell => cell[1].replace(/<[^>]*>/g, "").trim())
                .join(":")
        )
        const kept = [
            shared.plain.shareId,
            shared.both.shareId,
            shared.ongoing.shareId,
            "MonLiveVanSeven",
            "MonLivePurpose",
            "MonLiveBoth",
            "MonLiveOngoing",
            "Monitor live",
            username(A),
            username(B),
            A,
            B,
            "MON_LIVE_ROOM",
            "/location/",
            link.tokenSelector
        ]
        return {counts, owner, ownerOwn, page, rows, shown: kept.filter(text => page.output.includes(text))}
    },
    then({counts, owner, ownerOwn, page, rows, shown}) {
        // refused for the grant, not for a parameter: the owner's own read of the same services' file passes
        /not authorized/i.test(owner.errors)
        owner.liveCount == null
        ownerOwn.errors == "" && ownerOwn.shareList.length == 2
        page.status == 200 && page.errors == ""
        !/Error rendering|Exception in render/.test(page.output)
        page.output.includes("Live location shares")
        counts[0] >= 3 && counts[2] >= 1
        rows.includes("Live shares:" + counts[0])
        rows.includes("With a guest link:" + counts[1])
        rows.includes("With a chat link:" + counts[2])
        rows.includes("Ending within the hour:" + counts[3])
        shown.length == 0
    }
})
