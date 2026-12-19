// A batch of the positions a device kept with no network (report#Positions, LocationShares.js reportBatch), and the
// battery level a report carries: the batch is taken in time order, the newest becomes the latest and is pushed once,
// each goes on a kept trail, one not later than the newest taken is a duplicate (the same batch again is taken once),
// a bad one is dropped without refusing the rest, the batch counts as one report for the rate, and a viewer reads the
// battery level. The people come from test/data/LocationRoomAudienceTestData.xml. Its shares are stopped in cleanup, so
// it runs again on --db existing.
// Run: ./moq test framework --spec LocationBatch
const S = "org.moqui.maps.LocationServices."
const SAM = "LRA_SAM"
const ANA = "LRA_ANA"
const USERNAMES = {LRA_SAM: "lra.sam", LRA_ANA: "lra.ana"}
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
const later = millis => {
    shared.now += millis
    ec.user.setEffectiveTime(shared.now)
    return shared.now
}
const point = (seconds, latitude, batteryLevel) => ({
    latitude,
    longitude: -111.9,
    accuracy: 5,
    batteryLevel,
    observedDate: shared.start + seconds * 1000
})
const batch = (shareId, points) => as(SAM, "report#Positions", {shareId, positions: JSON.stringify(points)})
const capture = () => ec.factory.getTool("NotificationCapture")
const positionsPushed = shareId =>
    capture()
        .getMessages("locationShare:" + shareId)
        .map(row => (typeof row.message === "string" ? JSON.parse(row.message) : row.message))
        .filter(row => row.event === "position")

spec({
    stepwise: true,
    setupSpec() {
        sys(() => ec.entity.makeDataLoader().location("component://framework/test/data/LocationRoomAudienceTestData.xml").load())
        shared.now = Math.floor(Date.now() / 1000) * 1000
        ec.user.setEffectiveTime(shared.now)
        capture().enable()
        capture().clear()
        const made = as(SAM, "create#Share", {
            audienceList: [{audienceTypeEnumId: "LsaUser", userId: ANA}],
            thruDate: new Date(shared.now + 3600000),
            keepTrail: true,
            label: "Batch spec"
        })
        shared.shareId = made.shareId
        shared.start = shared.now
        later(600000)
    },
    cleanupSpec() {
        capture().disable()
        capture().clear()
        for (const share of Array.from(as(SAM, "find#MyShares").shareList || [])) as(SAM, "stop#Share", {shareId: share.shareId})
        ec.user.logoutUser()
    }
})

feature("a batch out of order is taken in time order, kept on the trail, and only its newest is pushed", {
    when() {
        capture().clear()
        shared.first = batch(shared.shareId, [point(30, 40.3, 81), point(10, 40.1, 83), point(20, 40.2, 82)])
        shared.pushed = positionsPushed(shared.shareId)
        shared.read = as(ANA, "get#Share", {shareId: shared.shareId})
        // the viewer's live list (the app's People and the Maps screens read it), as the viewer
        ec.user.internalLoginUser(USERNAMES[ANA])
        shared.live = ec.resource.script("component://framework/service/org/moqui/maps/MapConfig.js").execute("liveShares", {})
    },
    then() {
        shared.first.errors == ""
        shared.first.statusCode == 200
        shared.first.taken == 3
        shared.first.duplicates == 0
        shared.first.throughDate == shared.start + 30000
        shared.pushed.length == 1
        shared.pushed[0].latitude == 40.3
        shared.pushed[0].batteryLevel == 81
        shared.read.trailCount == 3
        shared.read.trailList.map(row => row.latitude).join(",") == "40.1,40.2,40.3"
        shared.read.latest.batteryLevel == 81
        Array.from(shared.live.locationShares).find(row => row.shareId == shared.shareId).latest.batteryLevel == 81
    }
})

feature("the same batch sent again is taken once, and a bad position is dropped without refusing the rest", {
    when() {
        later(6000)
        shared.again = batch(shared.shareId, [point(10, 40.1, 83), point(20, 40.2, 82), point(30, 40.3, 81)])
        later(6000)
        shared.mixed = batch(shared.shareId, [point(40, 95, 80), point(50, 40.5, 120), point(60, 40.6, 79), {latitude: 40.7}])
        shared.read = as(ANA, "get#Share", {shareId: shared.shareId})
    },
    then() {
        shared.again.statusCode == 200
        shared.again.taken == 0
        shared.again.duplicates == 3
        shared.mixed.statusCode == 200
        shared.mixed.errors == ""
        shared.mixed.taken == 1
        shared.mixed.dropped == 3
        shared.mixed.throughDate == shared.start + 60000
        shared.read.trailCount == 4
        shared.read.latest.latitude == 40.6
    }
})

feature("a batch counts as one report for the rate, and an empty or oversized batch is refused", {
    when() {
        shared.soon = batch(shared.shareId, [point(70, 40.7, 78)])
        later(6000)
        shared.empty = batch(shared.shareId, [])
        shared.big = batch(shared.shareId, Array.from({length: 501}, (_, i) => point(100 + i, 40.8, 77)))
        shared.single = as(SAM, "report#Position", {
            shareId: shared.shareId,
            latitude: "40.9",
            longitude: "-111.9",
            batteryLevel: "76",
            observedDate: new Date(shared.start + 615000)
        })
        later(6000)
        shared.badBattery = as(SAM, "report#Position", {
            shareId: shared.shareId,
            latitude: "40.9",
            longitude: "-111.9",
            batteryLevel: "101",
            observedDate: new Date(shared.start + 620000)
        })
        shared.read = as(ANA, "get#Share", {shareId: shared.shareId})
    },
    then() {
        shared.soon.statusCode == 429
        shared.soon.reasonCode == "RATE_LIMITED"
        shared.empty.reasonCode == "BAD_BATCH"
        shared.big.reasonCode == "BAD_BATCH"
        shared.single.statusCode == 200
        shared.badBattery.reasonCode == "BAD_BATTERY"
        shared.read.latest.batteryLevel == 76
    }
})

feature("replaying an approximate position within its stored minute cannot replace the latest point", {
    when() {
        const made = as(SAM, "create#Share", {
            audienceList: [{audienceTypeEnumId: "LsaUser", userId: ANA}],
            thruDate: new Date(shared.now + 3600000),
            precisionEnumId: "LspApproximate"
        })
        const minute = (Math.floor(shared.now / 60000) + 1) * 60000
        later(180000)
        const fix = {...point(0, 41, 76), observedDate: minute + 30000}
        const first = batch(made.shareId, [fix])
        later(61000)
        capture().clear()
        const retry = batch(made.shareId, [{...fix, latitude: 42, observedDate: minute + 10000}, fix])
        return {first, retry, pushes: positionsPushed(made.shareId)}
    },
    then({first, retry, pushes}) {
        first.taken == 1
        retry.errors == ""
        retry.taken == 0
        retry.duplicates == 2
        pushes.length == 0
    }
})
