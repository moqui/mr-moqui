// Making videos (docs/ai/Built-In-Models.md, "Making videos") with the fake engine: org.moqui.agent.VideoServices' request, its
// refusals, the job's own services in turn (whose turn it is, progress and cancel, a server that cannot make one, expiry) and
// whose videos are whose. The whole job, with
// the media helper and the file in Files, is tools' VideosPage. Run: moqui test framework --spec MakeVideo
const MODEL = "video-spec-fake"
const VIDEO = "moqui.llm.LlmVideo"
const USER_ID = "VIDEO_SPEC_NOBODY"
const USERNAME = "video.spec.nobody"

const sys = (work) => {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return work()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const videos = (verb, parameters) => sys(() => ec.service.sync().name("org.moqui.agent.VideoServices." + verb)
    .parameters(parameters || {}).call()) || {}
const make = (entity, fields) => {
    const row = ec.entity.makeValue(entity)
    row.setFields(fields, true, null, null)
    row.create()
}
const mine = () => ec.entity.find(VIDEO).condition("userId", "in", [ec.user.userId, USER_ID])
// a job as request#Video leaves it, or later
const job = (llmVideoId, fields) => sys(() => make(VIDEO, Object.assign({llmVideoId, userId: ec.user.userId, prompt: "A fox",
    width: 832, height: 480, seconds: 1, statusId: "LvdWaiting", progress: 0, requestedDate: ec.user.nowTimestamp}, fields)))
const as = (username, work) => {
    logout()
    assert.ok(ec.user.internalLoginUser(username))
    try {
        return work()
    } finally {
        logout()
        assert.ok(ec.user.internalLoginUser("john.doe"))
    }
}
const withoutModel = (work) => {
    sys(() => ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", "video").deleteAll())
    try {
        return work()
    } finally {
        sys(() => make("moqui.llm.LlmFeatureBinding", {featureId: "video", modelId: MODEL, reasoningLevel: "none"}))
    }
}
const removeAll = () => sys(() => {
    mine().deleteAll()
    ec.entity.find("moqui.llm.LlmFeatureBinding").condition({featureId: "video", modelId: MODEL}).deleteAll()
    ec.entity.find("moqui.llm.LlmModel").condition("modelId", MODEL).deleteAll()
    for (const row of Array.from(ec.entity.find("moqui.security.user.NotificationMessage").condition("topic", "VideoMade")
        .condition("messageJson", "like", "%VID_SPEC_%").list())) {
        ec.entity.find("moqui.security.user.NotificationMessageUser").condition("notificationMessageId", row.notificationMessageId).deleteAll()
        row.delete()
    }
    ec.entity.find("moqui.security.UserAccount").condition("userId", USER_ID).deleteAll()
})

spec({
    requires: ["llm"],
    setupSpec() {
        login("john.doe")
        removeAll()
        sys(() => {
            make("moqui.llm.LlmModel", {modelId: MODEL, llmEndpointId: "local", providerModel: "fake:video"})
            make("moqui.llm.LlmFeatureBinding", {featureId: "video", modelId: MODEL, reasoningLevel: "none"})
            make("moqui.security.UserAccount", {userId: USER_ID, username: USERNAME, userFullName: "Spec Video Nobody"})
        })
    },
    cleanup() { sys(() => mine().deleteAll()) },
    cleanupSpec() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        removeAll()
    },
})

feature("check#Video fills in what was left out, and refuses a size, a length and a user it does not make one for", {
    when() {
        const reason = (parameters) => videos("check#Video", Object.assign({prompt: "A fox"}, parameters)).reasonCode
        return {
            found: videos("get#VideoModel"),
            whole: videos("check#Video", {prompt: "A fox"}),
            wide: reason({width: 1280, height: 704}),
            long: reason({seconds: 6}),
            silent: reason({prompt: " "}),
            nobody: as(USERNAME, () => ({check: reason(), request: videos("request#Video", {prompt: "A fox"})})),
        }
    },
    then({found, whole, wide, long, silent, nobody}) {
        found.available == true
        found.maxSeconds == 5
        Array.from(found.sizeList, (size) => size.width + "x" + size.height).join() == "832x480,480x832"
        whole.width == 832
        whole.height == 480
        whole.seconds == 5
        wide == "invalid"
        long == "invalid"
        silent == "invalid"
        nobody.check == "refused"
        nobody.request.reasonCode == "refused"
        !nobody.request.llmVideoId
    }
})

feature("a waiting video is claimed once, tells how far it is, and a canceled one stops the model", {
    when() {
        job("VID_SPEC_1")
        const claimed = videos("claim#Video")
        const second = videos("claim#Video")
        job("VID_SPEC_2")
        const going = videos("note#VideoProgress", {llmVideoId: "VID_SPEC_1", fraction: 0.4})
        const shown = videos("get#Videos", {llmVideoId: "VID_SPEC_1"}).videoList[0]
        const others = as(USERNAME, () => ({list: videos("get#Videos").videoList.length,
            cancel: videos("cancel#Video", {llmVideoId: "VID_SPEC_1"}).reasonCode,
            file: videos("get#VideoFile", {llmVideoId: "VID_SPEC_1"}).reasonCode,
            remove: videos("delete#Video", {llmVideoId: "VID_SPEC_1"}).reasonCode}))
        const early = videos("delete#Video", {llmVideoId: "VID_SPEC_1"}).reasonCode
        const canceled = videos("cancel#Video", {llmVideoId: "VID_SPEC_1"}).video
        const told = videos("note#VideoProgress", {llmVideoId: "VID_SPEC_1", fraction: 0.5})
        const again = videos("cancel#Video", {llmVideoId: "VID_SPEC_1"}).reasonCode
        videos("delete#Video", {llmVideoId: "VID_SPEC_1"})
        return {claimed, second, going, shown, others, early, canceled, told, again,
            left: Array.from(videos("get#Videos").videoList, (video) => video.llmVideoId).join()}
    },
    then({claimed, second, going, shown, others, early, canceled, told, again, left}) {
        claimed.llmVideoId == "VID_SPEC_1"
        claimed.username == "john.doe"
        !second.llmVideoId
        going.cancel == false
        shown.state == "making"
        shown.progress == 0.4
        others.list == 0
        others.cancel == "notFound"
        others.file == "notFound"
        others.remove == "notFound"
        early == "active"
        canceled.state == "canceled"
        told.cancel == true
        again == "ended"
        left == "VID_SPEC_2"
    }
})

feature("the users take turns, each one's oldest first", {
    when() {
        const at = (seconds) => new Date(Number(ec.user.nowTimestamp) + seconds * 1000)
        job("VID_SPEC_1", {requestedDate: at(-9)})
        job("VID_SPEC_2", {requestedDate: at(-8)})
        job("VID_SPEC_3", {requestedDate: at(-7), userId: USER_ID})
        const turns = [1, 2, 3, 4].map(() => videos("claim#Video"))
        return {order: turns.map((turn) => (turn.llmVideoId || "none").slice(-4)).join(), second: turns[1].username}
    },
    then({order, second}) {
        // the first user has one being made, or had one last, when the other's comes up
        order == "EC_1,EC_3,EC_2,none"
        second == USERNAME
    }
})

feature("a server without the model puts a video back, and one on its way into Files is not canceled", {
    when() {
        job("VID_SPEC_1")
        videos("claim#Video")
        const ran = withoutModel(() => videos("run#Video", {llmVideoId: "VID_SPEC_1"}))
        const back = videos("get#Videos", {llmVideoId: "VID_SPEC_1"}).videoList[0]
        const begun = sys(() => ec.entity.find(VIDEO).condition("llmVideoId", "VID_SPEC_1").one().attemptCount)
        job("VID_SPEC_2", {statusId: "LvdSaving"})
        const late = videos("cancel#Video", {llmVideoId: "VID_SPEC_2"}).reasonCode
        return {ran, back, begun, late, saving: videos("get#Videos", {llmVideoId: "VID_SPEC_2"}).videoList[0].state,
            stop: videos("note#VideoProgress", {llmVideoId: "VID_SPEC_2", fraction: 0.9}).cancel}
    },
    then({ran, back, begun, late, saving, stop}) {
        ran.requeue == true
        begun == 0
        back.state == "waiting"
        back.startedDate == null
        late == "ended"
        saving == "making"
        stop == true
    }
})

feature("a user has three videos going at most", {
    when() {
        for (const id of ["VID_SPEC_1", "VID_SPEC_2", "VID_SPEC_3"]) job(id)
        const out = videos("request#Video", {prompt: "A fox"})
        return {out, helper: videos("get#VideoProvider").available}
    },
    then({out, helper}) {
        // where the server has no media helper that is said first
        out.reasonCode == (helper ? "tooMany" : "notAvailable")
        !!out.errorText
    }
})

feature("expire#Videos fails what will not end and forgets what ended long ago", {
    when() {
        const ago = (hours) => new Date(Number(ec.user.nowTimestamp) - hours * 3600000)
        // one whose server said nothing of it for a while, however short it was at it, is begun a second time, not a third; one
        // that goes on, however long
        const cutOff = {statusId: "LvdMaking", startedDate: ago(0.4), requestedDate: ago(1), lastUpdatedStamp: ago(0.3)}
        job("VID_SPEC_1", Object.assign({attemptCount: 2}, cutOff))
        job("VID_SPEC_7", Object.assign({attemptCount: 1}, cutOff))
        job("VID_SPEC_2", {statusId: "LvdMaking", startedDate: ago(2), requestedDate: ago(30)})
        job("VID_SPEC_6", {statusId: "LvdSaving", startedDate: ago(0.4), requestedDate: ago(1), lastUpdatedStamp: ago(0.3)})
        job("VID_SPEC_3", {requestedDate: ago(25), userId: USER_ID, prompt: "A ${1 + 1} fox"})
        job("VID_SPEC_4", {statusId: "LvdDone", requestedDate: ago(24 * 31), endedDate: ago(24 * 31)})
        job("VID_SPEC_5", {statusId: "LvdDone", requestedDate: ago(24 * 29), endedDate: ago(24 * 29)})
        // no model meanwhile, so the one put back is not taken up here
        const out = withoutModel(() => videos("expire#Videos"))
        const states = Object.fromEntries(Array.from(videos("get#Videos").videoList, (video) => [video.llmVideoId.slice(-1), video.state + (video.reasonCode || "")]))
        // each is told why; the page, which is an administrator's, is linked for one alone
        const told = Object.fromEntries(["1", "3"].map((id) => {
            const row = sys(() => ec.entity.find("moqui.security.user.NotificationMessage").condition("topic", "VideoMade")
                .condition("messageJson", "like", `%VID_SPEC_${id}%`).one())
            return [id, row ? {title: row.titleText, link: row.linkText || null} : null]
        }))
        return {out, states, told, other: as(USERNAME, () => videos("get#Videos").videoList[0])}
    },
    then({out, states, told, other}) {
        out.failedCount == 3
        out.deletedCount == 1
        states["1"] == "failedstale"
        states["2"] == "making"
        other.reasonCode == "stale"
        /^Your video was not made: It waited too long/.test(told["1"].title)
        told["1"].link == "/qapps/system/Llm/Models/Videos"
        told["3"].title == told["1"].title
        told["3"].link == null
        states["4"] == null
        states["5"] == "done"
        states["6"] == "failedstale"
        states["7"] == "waiting"
    }
})
