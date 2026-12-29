// Location shares and the groups they are with (docs/tools/Maps.md "Live location"): the owner is told how many people a group brings and as of
// when, a group is taken only when find#ShareGroups offers it, and what named people share with one person ends together. LSG_OWNER is in
// the group LSG_CLUB with LSG_ONE and LSG_TWO; LSG_THREE joins it later and LSG_OTHER is in no group.
// Run: ./moq test framework --spec LocationShareGroups
const S = "org.moqui.maps.LocationServices."
const [OWNER, ONE, TWO, THREE, OTHER] = ["OWNER", "ONE", "TWO", "THREE", "OTHER"].map(name => "LSG_" + name)
const [CLUB, STRANGE] = ["LSG_CLUB", "LSG_STRANGE"]
const USERS = [OWNER, ONE, TWO, THREE, OTHER]
const HOUR = 3600000
const DAY = 24 * HOUR
// a Tuesday at noon
const TUESDAY = Date.UTC(2031, 2, 4, 12)

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const make = (entity, fields) => sys(() => ec.entity.makeValue(entity).setAll(fields).createOrUpdate())
const joins = (userId, userGroupId, when) =>
    make("moqui.security.UserGroupMember", {userGroupId, userId, fromDate: new Date(when)})
const rows = (entity, fields) => sys(() => Array.from(ec.entity.find(entity).condition(fields).list()))
function as(userId, verbNoun, parameters = {}) {
    ec.user.internalLoginUser(userId.toLowerCase())
    ec.artifactExecution.enableAuthz()
    let out = {}
    let thrown = ""
    try {
        out =
            ec.service
                .sync()
                .name(S + verbNoun)
                .parameters(parameters)
                .call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return {errors, ...out}
}
const share = (userId, ...audience) =>
    as(userId, "create#Share", {audienceList: audience, thruDate: new Date(Number(ec.user.nowTimestamp) + 20 * HOUR)})
const toUser = userId => ({audienceTypeEnumId: "LsaUser", userId})
const toGroup = userGroupId => ({audienceTypeEnumId: "LsaUserGroup", userGroupId})
const people = shareId =>
    Array.from(as(OWNER, "find#MyShares").shareList || [])
        .find(each => each.shareId === shareId)
        ?.audienceList.map(row => row.groupName + ": " + row.peopleText)
        .join()

spec({
    setupSpec() {
        ec.user.setEffectiveTime(TUESDAY)
        sys(() => {
            for (const userId of USERS)
                make("moqui.security.UserAccount", {
                    userId,
                    username: userId.toLowerCase(),
                    userFullName: userId,
                    timeZone: "UTC"
                })
        })
        for (const userGroupId of [CLUB, STRANGE])
            make("moqui.security.UserGroup", {userGroupId, description: "Spec " + userGroupId.slice(4).toLowerCase()})
        for (const userId of [OWNER, ONE, TWO]) joins(userId, CLUB, TUESDAY - DAY)
        joins(OTHER, STRANGE, TUESDAY - DAY)
    },
    cleanupSpec() {
        ec.user.logoutUser()
    }
})

feature("the owner is told how many people a group brings and as of when; who joined later is counted when it is added again", {
    when() {
        const {shareId, errors} = share(OWNER, toGroup(CLUB))
        const today = people(shareId)
        // Wednesday, at one in the night
        ec.user.setEffectiveTime(TUESDAY + 13 * HOUR)
        joins(THREE, CLUB, TUESDAY + 13 * HOUR)
        const next = people(shareId)
        as(OWNER, "update#Share", {shareId, addAudienceList: [toGroup(CLUB)]})
        const again = people(shareId)
        as(OWNER, "stop#Share", {shareId})
        ec.user.setEffectiveTime(TUESDAY)
        return {errors, today, next, again}
    },
    then({errors, today, next, again}) {
        errors == ""
        today == "Spec club: 2 people, as of 12:00"
        next == "Spec club: 2 people, as of Tuesday"
        again == "Spec club: 3 people, as of 01:00"
    }
})

feature("the groups offered are those the user is in, and another is refused", {
    when: () => ({
        offered: as(OWNER, "find#ShareGroups").groupList,
        named: as(OWNER, "find#ShareGroups", {userGroupIdList: [STRANGE]}).groupList,
        refused: share(OWNER, toGroup(STRANGE))
    }),
    then({offered, named, refused}) {
        offered.map(group => group.userGroupId + " " + group.groupName).join() == "LSG_CLUB Spec club"
        named.map(group => group.groupName).join() == "Spec strange"
        refused.reasonCode == "GROUP_NOT_ALLOWED"
        rows("moqui.maps.LocationShare", {ownerUserId: OWNER, endedDate: null}).length == 0
    }
})

feature("what named people, or a group's, share with one person ends, and what others share or with others stays", {
    when() {
        const ids = {
            alone: share(ONE, toUser(OTHER)).shareId,
            both: share(TWO, toUser(OTHER), toUser(OWNER)).shareId,
            club: share(ONE, toGroup(CLUB)).shareId,
            outside: share(THREE, toUser(OTHER)).shareId
        }
        const seen = () => {
            const listed = Array.from(as(OTHER, "find#SharedWithMe").shareList || [], row => row.shareId)
            return Object.keys(ids)
                .filter(key => listed.includes(ids[key]))
                .sort()
                .join()
        }
        const end = parameters =>
            sys(() =>
                ec.service
                    .sync()
                    .name(S + "end#SharesWithUser")
                    .parameters(parameters)
                    .call()
            )
        const before = seen()
        const nobody = end({userId: OTHER}).endedCount
        const afterNobody = seen()
        const ended = end({userId: OTHER, ownerUserIdList: [ONE], userGroupId: CLUB}).endedCount
        const isOpen = key => rows("moqui.maps.LocationShare", {locationShareId: ids[key]})[0]?.endedDate == null
        return {before, nobody, afterNobody, ended, after: seen(), open: Object.keys(ids).filter(isOpen).sort().join()}
    },
    then({before, nobody, afterNobody, ended, after, open}) {
        before == "alone,both,outside"
        nobody == 0
        afterNobody == before
        // THREE is in the club from Wednesday
        ended == 1
        after == "outside"
        open == "both,club,outside"
    }
})
