// Composer suggestions (docs/tools/Comms.md "Composer suggestions"; ChatSuggest.js, ChatSuggestServices): an app sets up to 3
// drafts for a member (checked: member, count, text); the member reads only the texts; a use gives the text, the refs and
// clears the list; a dismiss gives the refs and clears it; a message by the member clears it (ChatSuggest.secas.xml), and
// a message by another member does not; and every change goes to the member as a room push.
// Run: ./moq test framework --spec ChatSuggest
const A = "CHAT_SUGGEST_A"
const B = "CHAT_SUGGEST_B"
const C = "CHAT_SUGGEST_C"
const USERS = [A, B, C]
const CHAT = "org.moqui.chat.ChatServices."
const SUGGEST = "org.moqui.chat.ChatSuggestServices."
const GROUP = "CHAT_SUGGEST_SPEC"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
function as(userId, name, parameters) {
    ec.user.internalLoginUser(username(userId))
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
function setup() {
    sys(() => {
        const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).createOrUpdate()
        for (const userId of USERS) make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "Suggest " + userId.slice(13), disabled: "N"})
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Chat suggest spec"})
        ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
            make("moqui.security.ArtifactGroup", {artifactGroupId: GROUP, description: "Chat suggest spec"})
            make("moqui.security.ArtifactGroupMember", {artifactGroupId: GROUP, artifactName: "org\\.moqui\\.chat\\..*", artifactTypeEnumId: "AT_SERVICE",
                nameIsPattern: "Y", inheritAuthz: "Y"})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: GROUP, userGroupId: GROUP, artifactGroupId: GROUP, authzTypeEnumId: "AUTHZT_ALWAYS",
                authzActionEnumId: "AUTHZA_ALL"})
        })
        for (const userId of USERS) make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId, fromDate: new Date(Date.now() - 60000)})
    })
}
// the app's call: server side, as the system
const setFor = (userId, chatRoomId, suggestionList, sourceRef) => {
    const out = sys(() => { try { return ec.service.sync().name(SUGGEST + "set#ComposerSuggestions").parameters({chatRoomId, userId, suggestionList, sourceRef}).call() || {} }
        catch (err) { return {thrown: String(err.message || err)} } })
    const errors = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const texts = (userId, chatRoomId) => Array.from(as(userId, SUGGEST + "get#ComposerSuggestions", {chatRoomId}).suggestionList || [])
const shared = {}

spec({
    stepwise: true,
    setupSpec() { setup() },
    cleanupSpec() { ec.user.logoutUser() }
})

feature("an app sets a member's suggestions, checked; the member reads the texts only", {
    when() {
        shared.room = as(A, CHAT + "create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Suggest room", memberUserIdList: [B]}).chatRoomId
        const notMember = setFor(C, shared.room, [{text: "hi"}])
        const tooMany = setFor(A, shared.room, ["a", "b", "c", "d"])
        const empty = setFor(A, shared.room, [{text: "   "}])
        const long = setFor(A, shared.room, ["x".repeat(201)])
        const set = setFor(A, shared.room, [{text: " Yes ", ref: "r1"}, {text: "Yes", ref: "dup"}, {text: "Later", ref: "r2"}, "Tell me more"], "set-1")
        const mine = texts(A, shared.room)
        const other = texts(B, shared.room)
        const outsider = texts(C, shared.room)
        return {notMember, tooMany, empty, long, set, mine, other, outsider}
    },
    then({notMember, tooMany, empty, long, set, mine, other, outsider}) {
        notMember.reasonCode == "notMember"
        tooMany.reasonCode == "tooMany"
        empty.reasonCode == "badText"
        long.reasonCode == "badText"
        set.errors == ""
        set.suggestionList.length == 3
        mine.map((one) => one.text).join("|") == "Yes|Later|Tell me more"
        mine.every((one) => one.ref === undefined)
        other.length == 0
        outsider.length == 0
    }
})

feature("a use gives the text, its ref and the set's ref, and clears the list; a stale use is refused", {
    when() {
        const stale = as(A, SUGGEST + "use#ComposerSuggestion", {chatRoomId: shared.room, index: 1, text: "Not this"})
        const used = as(A, SUGGEST + "use#ComposerSuggestion", {chatRoomId: shared.room, index: 1, text: "Later"})
        const after = texts(A, shared.room)
        const again = as(A, SUGGEST + "use#ComposerSuggestion", {chatRoomId: shared.room, index: 0})
        return {stale, used, after, again}
    },
    then({stale, used, after, again}) {
        stale.reasonCode == "none"
        used.errors == ""
        used.text == "Later"
        used.ref == "r2"
        used.sourceRef == "set-1"
        used.userId == A
        after.length == 0
        again.reasonCode == "none"
    }
})

feature("a dismiss gives the refs that were shown and clears the list; a second one finds none", {
    when() {
        setFor(A, shared.room, [{text: "One", ref: "d1"}, {text: "Two"}], "set-2")
        const dismissed = as(A, SUGGEST + "dismiss#ComposerSuggestions", {chatRoomId: shared.room})
        const after = texts(A, shared.room)
        const again = as(A, SUGGEST + "dismiss#ComposerSuggestions", {chatRoomId: shared.room})
        return {dismissed, after, again}
    },
    then({dismissed, after, again}) {
        dismissed.dismissed == true
        Array.from(dismissed.refList).join("|") == "d1"
        dismissed.sourceRef == "set-2"
        after.length == 0
        again.dismissed == false
    }
})

feature("a message by the member clears their list; a message by another member, or in a thread, does not", {
    when() {
        setFor(A, shared.room, ["Keep me"], "set-3")
        const root = as(B, CHAT + "send#Message", {chatRoomId: shared.room, body: "<p>from B</p>"})
        const afterOther = texts(A, shared.room)
        as(A, CHAT + "send#Message", {chatRoomId: shared.room, body: "<p>in a thread</p>", threadRootEventSeq: root.eventSeq})
        const afterThread = texts(A, shared.room)
        const sent = as(A, CHAT + "send#Message", {chatRoomId: shared.room, body: "<p>from A</p>"})
        const afterMine = texts(A, shared.room)
        return {afterOther, afterThread, sent, afterMine}
    },
    then({afterOther, afterThread, sent, afterMine}) {
        afterOther.length == 1
        afterThread.length == 1
        sent.errors == ""
        afterMine.length == 0
    }
})

feature("an empty set clears the list, and setting the same list again changes nothing", {
    when() {
        setFor(A, shared.room, ["Same"], "s")
        const before = sys(() => ec.entity.find("moqui.chat.ChatComposerSuggestion").condition({chatRoomId: shared.room, userId: A}).one().setDate)
        const same = setFor(A, shared.room, ["Same"], "s")
        const after = sys(() => ec.entity.find("moqui.chat.ChatComposerSuggestion").condition({chatRoomId: shared.room, userId: A}).one().setDate)
        const cleared = setFor(A, shared.room, [])
        const left = texts(A, shared.room)
        return {before, same, after, cleared, left}
    },
    then({before, same, after, cleared, left}) {
        same.errors == ""
        String(before) == String(after)
        cleared.errors == ""
        left.length == 0
    }
})
