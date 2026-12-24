// A wiki page's own restriction (org.moqui.resource.WikiServices get#WikiPageAccess, move#WikiPage, clone#WikiSpace): it goes
// with the page when the page above it is moved, which only those who may change both do; a copy of a space with its history
// has the pages its maker may view; and it holds in a chat room's space, whose other pages follow the room's rights.
// Run: ./moq test framework --spec WikiPageRestriction
const W = "org.moqui.resource.WikiServices."
const ANA = "WPR_ANA"
const BEN = "WPR_BEN"
function as(userId, name, parameters) {
    ec.user.internalLoginUser(userId)
    ec.artifactExecution.disableAuthz()
    const out = ec.service.sync().name(name).parameters(parameters).requireNewTransaction(true).call() || {}
    const errors = ec.message.hasError() ? ec.message.getErrorsString() : ""
    const messages = ec.message.messagesString
    ec.message.clearAll()
    return Object.assign({}, out, {errors, messages})
}
const make = (entity, fields) => ec.entity.makeValue(entity).setAll(fields).createOrUpdate()
const save = (wikiSpaceId, parentPath, pageName) =>
    as(ANA, W + "update#WikiPage", {wikiSpaceId, parentPath, pageName, pageText: "# " + pageName + "\n"}).wikiPageId
// the page is for its readers alone, and Ana is one
function restrict(wikiPageId) {
    make("moqui.resource.wiki.WikiPage", {wikiPageId, restrictView: "Y"})
    make("moqui.resource.wiki.WikiPageUser", {wikiPageId, userId: ANA, allowView: "Y", allowUpdate: "Y"})
}
const access = (userId, wikiPageId) => {
    const {canView, canUpdate} = as(userId, W + "get#WikiPageAccess", {wikiPageId})
    return [canView, canUpdate]
}
const paths = wikiSpaceId =>
    Array.from(ec.entity.find("moqui.resource.wiki.WikiPage").condition("wikiSpaceId", wikiSpaceId).list())
        .map(page => page.pagePath)
        .filter(path => path)
        .sort()

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const userId of [ANA, BEN]) make("moqui.security.UserAccount", {userId, username: userId, userFullName: userId})
        as(ANA, W + "create#WikiSpace", {wikiSpaceId: "SPWPRA", description: "Spec restricted pages"})
        make("moqui.resource.wiki.WikiSpaceUser", {wikiSpaceId: "SPWPRA", userId: BEN, allowView: "Y", allowUpdate: "Y"})
    },
    setup() {
        ec.artifactExecution.disableAuthz()
    }
})

feature("a page moves with the pages under it, for one who may change them all, and a copy has what its maker may view and says what it leaves out", {
    when() {
        const team = save("SPWPRA", "", "Team")
        const plan = save("SPWPRA", "Team", "Plan")
        const pay = save("SPWPRA", "Team", "Pay")
        restrict(pay)
        const moved = as(ANA, W + "move#WikiPage", {wikiPageId: team, toPageName: "Crew"})
        const byBen = as(BEN, W + "move#WikiPage", {wikiPageId: team, toPageName: "People"})
        const planByBen = as(BEN, W + "move#WikiPage", {wikiPageId: plan, toParentPath: "Crew", toPageName: "Plans"})
        const after = paths("SPWPRA")
        const copied = as(BEN, W + "clone#WikiSpace", {baseWikiSpaceId: "SPWPRA", wikiSpaceId: "SPWPRB", copyHistory: true})
        const latest = as(BEN, W + "clone#WikiSpace", {baseWikiSpaceId: "SPWPRA", wikiSpaceId: "SPWPRC"})
        const whole = as(ANA, W + "clone#WikiSpace", {baseWikiSpaceId: "SPWPRA", wikiSpaceId: "SPWPRD"})
        const copies = [paths("SPWPRB"), paths("SPWPRC"), paths("SPWPRD")]
        return {moved, byBen, planByBen, after, copied, latest, whole, copies, ana: access(ANA, pay), ben: access(BEN, pay)}
    },
    then({moved, byBen, planByBen, after, copied, latest, whole, copies, ana, ben}) {
        moved.errors == ""
        moved.movedPageIdList.length == 3
        byBen.errors.includes("A page below this one is restricted")
        planByBen.errors == ""
        after == ["Crew", "Crew/Pay", "Crew/Plans"]
        copied.errors == ""
        latest.errors == ""
        whole.errors == ""
        copied.messages.includes("Not in the copy, as you may not view them: 1 pages")
        latest.messages.includes("Not in the copy, as you may not view them: 1 pages")
        !whole.messages.includes("Not in the copy")
        copies == [["Crew", "Crew/Plans"], ["Crew", "Crew/Plans"], ["Crew", "Crew/Pay", "Crew/Plans"]]
        ana == [true, true]
        ben == [false, false]
    }
})

feature("a room's pages are its members', and a restricted one its readers'", {
    when() {
        const {chatRoomId} = as(ANA, "org.moqui.chat.ChatServices.create#Room", {
            roomTypeEnumId: "CrtPrivate",
            roomName: "Spec crew",
            memberUserIdList: [BEN]
        })
        const {wikiSpaceId} = as(ANA, "org.moqui.chat.RoomBoardServices.ensure#ChatRoomSpace", {chatRoomId})
        const notes = save(wikiSpaceId, "", "Notes")
        const own = save(wikiSpaceId, "", "Own")
        restrict(own)
        return {notes: [access(ANA, notes), access(BEN, notes)], own: [access(ANA, own), access(BEN, own)]}
    },
    then({notes, own}) {
        notes == [[true, true], [true, true]]
        own == [[true, true], [false, false]]
    }
})
