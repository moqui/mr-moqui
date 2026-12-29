// An account from outside in the wiki (org.moqui.resource.WikiServices get#WikiPageAccess and get#WikiViewScope, WikiAccess.js): one that holds
// EXTERNAL_USER, and one in no group. A space with no restriction is the organization's, so neither finds, reads, changes or adds a page there; a
// row of theirs opens that space or that page alone. They keep no notes of their own (capture#WikiPage). The co-editing socket asks the same service, for a
// user it names. Staff, and a public page's reader, have what they had.
// Run: ./moq test framework --spec WikiOutsideAccounts
const W = "org.moqui.resource.WikiServices."
const [STAFF, GUEST, NONE] = ["WOA_STAFF", "WOA_GUEST", "WOA_NONE"]
const make = (entity, fields) => ec.entity.makeValue(entity).setAll(fields).createOrUpdate()
function as(userId, verb, parameters) {
    ec.user.internalLoginUser(userId)
    ec.artifactExecution.disableAuthz()
    let out = {}
    let error = ""
    try {
        out = ec.service.sync().name(W + verb).parameters(parameters).requireNewTransaction(true).call() || {}
    } catch (e) {
        error = String(e.message || e)
    }
    if (ec.message.hasError()) error = ec.message.getErrorsString()
    ec.message.clearAll()
    return Object.assign({}, out, {error})
}
const save = (wikiSpaceId, pageName) => as(STAFF, "update#WikiPage", {wikiSpaceId, pageName, pageText: "# " + pageName + "\n\nWOATEXT\n"}).wikiPageId
// what the account may do with a page, asked by itself and, as the co-editing socket asks, by another for it
function access(userId, wikiPageId) {
    const rights = ({canView, canUpdate}) => [canView, canUpdate].join()
    const own = rights(as(userId, "get#WikiPageAccess", {wikiPageId}))
    const named = rights(as("john.doe", "get#WikiPageAccess", {wikiPageId, userId}))
    return own === named ? own : own + " / " + named
}
const found = userId =>
    Array.from(as(userId, "search#WikiPages", {text: "woapage", limit: 100}).pageList || [])
        .map(page => page.pagePath)
        .sort()
const read = (userId, wikiPageId) => String(as(userId, "get#WikiPageInfo", {wikiPageId}).pageReference?.getText() ?? "").includes("WOATEXT")
const pages = {}

/** Writes rows of a fixture without entity rules: Mantle, where it is installed, gives a group for people from outside to customers' accounts alone. */
const unruled = (run) => {
    const wasOff = ec.artifactExecution.disableEntityEca()
    try { return run() } finally { if (!wasOff) ec.artifactExecution.enableEntityEca() }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const userId of [STAFF, GUEST, NONE]) make("moqui.security.UserAccount", {userId, username: userId, userFullName: userId})
        for (const [userGroupId, userId] of [["WOA_STAFF", STAFF], ["WOA_GUESTS", GUEST]]) {
            make("moqui.security.UserGroup", {userGroupId, description: userGroupId})
            make("moqui.security.UserGroupMember", {userGroupId, userId, fromDate: 0})
        }
        unruled(() => make("moqui.security.UserGroupPermission", {userGroupId: "WOA_GUESTS", userPermissionId: "EXTERNAL_USER", fromDate: 0}))
        for (const wikiSpaceId of ["SPWOAA", "SPWOAB"]) as(STAFF, "create#WikiSpace", {wikiSpaceId, description: "Spec " + wikiSpaceId, addCreator: false})
        for (const [name, space] of [["WoaPage one", "SPWOAA"], ["WoaPage two", "SPWOAA"], ["WoaPage three", "SPWOAB"]]) pages[name] = save(space, name)
    },
    setup() {
        ec.artifactExecution.disableAuthz()
    }
})

feature("a space open to everybody is not there for an account from outside: no search, read, change or new page", {
    when() {
        const one = pages["WoaPage one"]
        const tried = userId => ({
            found: found(userId),
            read: read(userId, one),
            access: access(userId, one),
            // as one that is not there
            missing: same(as(userId, "get#WikiPageInfo", {wikiPageId: one}).error, as(userId, "get#WikiPageInfo", {wikiPageId: "WOA_NO_SUCH"}).error),
            kept: !as(userId, "capture#WikiPage", {wikiPageId: one, markdown: "From " + userId}).error,
            added: !as(userId, "capture#WikiPage", {wikiSpaceId: "SPWOAA", pageName: "New of " + userId, markdown: "x"}).error,
            saved: !as(userId, "update#WikiPage", {wikiSpaceId: "SPWOAA", wikiPageId: one, pageName: "WoaPage one", pageText: "x"}).error,
            note: !as(userId, "capture#WikiPage", {markdown: "Mine"}).error,
            spaces: Array.from(as(userId, "get#UserWikiSpaces", {userId}).wikiSpaceAndUserList, row => row.wikiSpaceId).filter(id => id.startsWith("SPWOA")),
            pages: Array.from(as(userId, "get#UserSpaceWikiPages", {userId, wikiSpaceId: "SPWOAA"}).wikiPageAndUserList).length
        })
        const same = (left, right) => !!left && left === right
        const nothing = {found: [], read: false, access: "false,false", missing: true, kept: false, added: false, saved: false, note: false, spaces: [], pages: 0}
        const [guest, none, staff] = [GUEST, NONE, STAFF].map(tried)
        return {guest, none, staff, nothing}
    },
    then({guest, none, staff, nothing}) {
        guest == nothing
        none == nothing
        staff.found == ["WoaPage one", "WoaPage three", "WoaPage two"]
        staff.read
        staff.access == "true,true"
        [staff.kept, staff.added, staff.saved, staff.note] == [true, true, true, true]
        staff.spaces == ["SPWOAA", "SPWOAB"]
        staff.pages >= 2
    }
})

feature("a row of theirs opens that space, or that page alone, to view or to change", {
    when() {
        make("moqui.resource.wiki.WikiSpaceUser", {wikiSpaceId: "SPWOAB", userId: GUEST, allowView: "Y"})
        make("moqui.resource.wiki.WikiPageUser", {wikiPageId: pages["WoaPage two"], userId: NONE, allowView: "Y", allowUpdate: "Y"})
        const all = userId => Object.values(pages).map(id => access(userId, id))
        return {guest: all(GUEST), none: all(NONE), guestFound: found(GUEST), noneFound: found(NONE)}
    },
    then({guest, none, guestFound, noneFound}) {
        guest == ["false,false", "false,false", "true,false"]
        none == ["false,false", "true,true", "false,false"]
        guestFound == ["WoaPage three"]
        noneFound == ["WoaPage two"]
    }
})
