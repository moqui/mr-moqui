// Room menu links (docs/tools/Comms.md "Room menu links"; ChatMenuLink.js, ChatMenuLinkServices): an app sets up to 3
// links for a member (checked: member, count, label, a same-server path); only that member reads them; an empty set clears
// them; setting the same list again changes nothing; a member who left reads none.
// Run: ./moq test framework --spec ChatMenuLink
const A = "CHAT_MENULINK_A"
const B = "CHAT_MENULINK_B"
const C = "CHAT_MENULINK_C"
const USERS = [A, B, C]
const CHAT = "org.moqui.chat.ChatServices."
const LINKS = "org.moqui.chat.ChatMenuLinkServices."
const GROUP = "CHAT_MENULINK_SPEC"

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
        for (const userId of USERS) make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "Menu link " + userId.slice(15), disabled: "N"})
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Chat menu link spec"})
        ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
            make("moqui.security.ArtifactGroup", {artifactGroupId: GROUP, description: "Chat menu link spec"})
            make("moqui.security.ArtifactGroupMember", {artifactGroupId: GROUP, artifactName: "org\\.moqui\\.chat\\..*", artifactTypeEnumId: "AT_SERVICE",
                nameIsPattern: "Y", inheritAuthz: "Y"})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: GROUP, userGroupId: GROUP, artifactGroupId: GROUP, authzTypeEnumId: "AUTHZT_ALWAYS",
                authzActionEnumId: "AUTHZA_ALL"})
        })
        for (const userId of USERS) make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId, fromDate: new Date(Date.now() - 60000)})
    })
}
// the app's call: server side, as the system
const setFor = (userId, chatRoomId, linkList) => {
    const out = sys(() => { try { return ec.service.sync().name(LINKS + "set#RoomMenuLinks").parameters({chatRoomId, userId, linkList}).call() || {} }
        catch (err) { return {thrown: String(err.message || err)} } })
    const errors = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const linksOf = (userId, chatRoomId) => Array.from(as(userId, LINKS + "get#RoomMenuLinks", {chatRoomId}).linkList || [])
const row = (chatRoomId, userId) => sys(() => ec.entity.find("moqui.chat.ChatRoomMenuLink").condition({chatRoomId, userId}).one())
const shared = {}

spec({
    stepwise: true,
    setupSpec() { setup() },
    cleanupSpec() { ec.user.logoutUser() }
})

feature("an app sets a member's links, checked; only that member reads them", {
    when() {
        shared.room = as(A, CHAT + "create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Menu link room", memberUserIdList: [B]}).chatRoomId
        const link = (label, path) => ({label, path})
        const notMember = setFor(C, shared.room, [link("Settings", "/apps/settings")])
        const noLabel = setFor(A, shared.room, [link("  ", "/apps/settings")])
        const longLabel = setFor(A, shared.room, [link("x".repeat(41), "/apps/settings")])
        const bad = ["//other.example/x", "https://other.example/x", "apps/settings", "/\\other.example", "/a b", "javascript:alert(1)", "/" + "x".repeat(500)]
            .map((path) => setFor(A, shared.room, [link("Bad", path)]).reasonCode)
        const tooMany = setFor(A, shared.room, [link("One", "/1"), link("Two", "/2"), link("Three", "/3"), link("Four", "/4")])
        const set = setFor(A, shared.room, [link(" Settings ", "/apps/settings?tab=1"), link("Again", "/apps/settings?tab=1"), link("Help", "/apps/help")])
        const mine = linksOf(A, shared.room)
        const other = linksOf(B, shared.room)
        const outsider = linksOf(C, shared.room)
        return {notMember, noLabel, longLabel, bad, tooMany, set, mine, other, outsider}
    },
    then({notMember, noLabel, longLabel, bad, tooMany, set, mine, other, outsider}) {
        notMember.reasonCode == "notMember"
        noLabel.reasonCode == "badLabel"
        longLabel.reasonCode == "badLabel"
        bad.every((code) => code == "badPath")
        tooMany.reasonCode == "tooMany"
        set.errors == ""
        mine.length == 2
        mine[0].label == "Settings"
        mine[0].path == "/apps/settings?tab=1"
        mine[1].path == "/apps/help"
        other.length == 0
        outsider.length == 0
    }
})

feature("setting the same list again changes nothing, and an empty set clears the list", {
    when() {
        const before = String(row(shared.room, A).setDate)
        const same = setFor(A, shared.room, [{label: "Settings", path: "/apps/settings?tab=1"}, {label: "Help", path: "/apps/help"}])
        const after = String(row(shared.room, A).setDate)
        const cleared = setFor(A, shared.room, [])
        const left = linksOf(A, shared.room)
        return {before, same, after, cleared, left}
    },
    then({before, same, after, cleared, left}) {
        same.errors == ""
        before == after
        cleared.errors == ""
        left.length == 0
    }
})

feature("a member who left the room reads no links", {
    when() {
        setFor(B, shared.room, [{label: "Settings", path: "/apps/settings"}])
        const whileIn = linksOf(B, shared.room)
        sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: shared.room, userId: B}).one()
            .set("leftDate", ec.user.nowTimestamp).update())
        const afterLeft = linksOf(B, shared.room)
        return {whileIn, afterLeft}
    },
    then({whileIn, afterLeft}) {
        whileIn.length == 1
        afterLeft.length == 0
    }
})
