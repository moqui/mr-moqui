// org.moqui.mail.EmailServices.roll#DkimKey's guards (plans/archive/Sealed-Secrets.md §3.11; crates/moqui-mail/src/auth.rs
// roll_dkim_key, whose DNS and selector rules are unit tested in auth_tests.rs): next and switch need the sealed
// KEY_ROTATE beside ADMIN (an ADMIN without it is refused) and a recent sign-in, refused with reasonCode
// reauthRequired, which reaches the caller (a declared out-parameter), and status needs neither. Nothing is rolled here:
// each call that would roll one is refused first.
// Run: ./moq test framework --spec DkimRoll
const S = "org.moqui.mail.EmailServices.roll#DkimKey"
const PASSWORD = "Dkim-roll-spec-9!"
// in ADMIN and ADMIN_ADV, which holds KEY_ROTATE
const HOLDER = "DKIM_ROLL_SPEC_HOLDER"
// in ADMIN alone
const ADMIN = "DKIM_ROLL_SPEC_ADMIN"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = userId => userId.toLowerCase().replace(/_/g, ".")
// a call as the signed-in user, with authorization on as a screen's transition runs it
function call(parameters) {
    const wasDisabled = ec.artifactExecution.authzDisabled()
    if (wasDisabled) ec.artifactExecution.enableAuthz()
    let out = {}
    try {
        out = ec.service.sync().name(S).parameters(parameters).call() || {}
    } catch (err) {
        out = {thrown: String(err.message || err)}
    } finally {
        if (wasDisabled) ec.artifactExecution.disableAuthz()
    }
    const errors = [...ec.message.errors].join(" | ")
    ec.message.clearAll()
    return Object.assign({errors}, out)
}

spec({
    setupSpec() {
        sys(() => {
            for (const [userId, groups] of [
                [HOLDER, ["ADMIN", "ADMIN_ADV"]],
                [ADMIN, ["ADMIN"]]
            ]) {
                if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one() == null) {
                    const account = ec.entity.makeValue("moqui.security.UserAccount")
                    account.setFields({userId, username: username(userId), userFullName: "DKIM roll spec"}, true, null, null)
                    account.create()
                }
                const account = ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()
                account.setFields(
                    {
                        currentPassword: ec.user.hashPassword(PASSWORD),
                        passwordHashType: "argon2",
                        passwordSalt: "",
                        passwordBase64: "N",
                        disabled: "N",
                        disabledDateTime: null,
                        requirePasswordChange: "N"
                    },
                    true,
                    null,
                    null
                )
                account.update()
                ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                    ec.entity.find("moqui.security.UserGroupMember").condition("userId", userId).deleteAll()
                    for (const userGroupId of groups) {
                        const member = ec.entity.makeValue("moqui.security.UserGroupMember")
                        member.setFields({userGroupId, userId, fromDate: 0}, true, null, null)
                        member.create()
                    }
                })
            }
        })
    },
    cleanupSpec() {
        sys(() => {
            ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                for (const userId of [HOLDER, ADMIN])
                    ec.entity.find("moqui.security.UserGroupMember").condition("userId", userId).deleteAll()
            })
        })
        ec.user.logoutUser()
    }
})

feature("next and switch need KEY_ROTATE and a recent sign-in, and the refusal reaches the caller", {
    when() {
        // signed in by an internal login: a session, not a recent sign-in
        ec.user.internalLoginUser(username(ADMIN))
        const admin = call({action: "next"})
        ec.user.internalLoginUser(username(HOLDER))
        const stale = call({action: "next"})
        const staleSwitch = call({action: "switch", force: true})
        const status = call({})
        return {admin, stale, staleSwitch, status}
    },
    then({admin, stale, staleSwitch, status}) {
        // refused: by the service's own authorization, or failing that by its KEY_ROTATE check
        /KEY_ROTATE|not authorized/.test(admin.errors + (admin.thrown || ""))
        stale.reasonCode == "reauthRequired"
        stale.errors.includes("sign in again")
        staleSwitch.reasonCode == "reauthRequired"
        status.reasonCode == null
        status.thrown == null
    }
})
