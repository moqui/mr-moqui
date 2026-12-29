// CC0 plus patent grant. Who the wiki counts as from outside, for its own rules (WikiServices.xml, Access): an account that holds EXTERNAL_USER,
// or is in no group besides ALL_USERS, the framework's one rule of it (ec.user.isOutsideAccount). A space with no restriction is open to
// everybody of the organization, which such an account is not of: only its own rows, or a chat room, let it in.
const {find} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')

// Whether userId is an account from outside; what cannot be read counts as one. False for the ADMIN group, which sees all, and with no user
// (internal work, a public page).
function outside(userId) {
    if (!userId) return false
    try {
        const groups = Array.from(ec.user.getUserGroupIdSet(userId))
        if (groups.includes('ADMIN')) return false
        if (userId === ec.user.userId) return ec.user.isOutsideAccount()
        if (groups.every(id => id === 'ALL_USERS')) return true
        const out = ec.service.sync().name('org.moqui.chat.ChatServices.get#ExternalUsers').parameters({userIdList: [userId]}).disableAuthz().call()
        return out?.anyExternal !== false
    } catch (e) {
        ec.logger.error(`Could not read whether the account ${userId} is one from outside, treating it as one: ${e}`)
        return true
    }
}
// The spaces the user's own rows let them view.
const memberSpaceIds = userId => new Set(userId ? find('moqui.resource.wiki.WikiSpaceUser', {userId}).list()
    .filter(row => row.allowView === 'Y' || row.allowAdmin === 'Y').map(row => row.wikiSpaceId) : [])
;({outside, memberSpaceIds})
