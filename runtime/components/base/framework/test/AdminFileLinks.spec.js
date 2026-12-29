// The open public file links of an account, org.moqui.admin.IdentityServices find#AccountFileLinks and
// end#AccountFileLinks: listed with ADMIN_IDENTITY_VIEW and without the link's token or its hash, ended one or all with
// ADMIN_IDENTITY_MANAGE after a recent sign-in, also when the account is disabled; the account's shares with people stay.
// Run: ./moq test framework --spec AdminFileLinks
const S = "org.moqui.admin.IdentityServices."
const password = "Spec-file-links-9!"
const operatorId = "SPEC_AFL_OPERATOR"
const makerId = "SPEC_AFL_MAKER"
const otherId = "SPEC_AFL_OTHER"
const day = 86400000

const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    // setFields leaves who made it and when to the create
    for (const name of ["createdByUserId", "createdDate"]) if (fields[name]) row.set(name, fields[name])
    row.create()
}
const share = id => ec.entity.find("moqui.resource.ResourceShare").condition("resourceShareId", id).disableAuthz().one()
function as(username, action) {
    ec.user.internalLoginUser(username)
    ec.artifactExecution.enableAuthz()
    try {
        return action()
    } finally {
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    }
}
function invoke(name, parameters = {}) {
    let out = {}
    let thrown = ""
    try {
        out = ec.service.sync().name(S + name).parameters(parameters).call() || {}
    } catch (e) {
        thrown = String(e.message || e)
    }
    const error = thrown + (ec.message.hasError() ? ec.message.getErrorsString() : "")
    ec.message.clearErrors()
    return Object.assign({}, out, {error})
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserAccount", {userId: operatorId, username: "spec.links.operator", userFullName: "Spec links operator",
            currentPassword: ec.user.hashPassword(password), passwordHashType: "argon2", passwordSalt: "", passwordBase64: "N"})
        make("moqui.security.UserAccount", {userId: makerId, username: "spec.links.maker", userFullName: "Spec links maker", disabled: "Y"})
        make("moqui.security.UserAccount", {userId: otherId, username: "spec.links.other", userFullName: "Spec links other"})
        make("moqui.security.UserGroup", {userGroupId: "SPEC_AFL_OPERATORS", description: "Spec links operators"})
        for (const userPermissionId of ["ADMIN_IDENTITY_VIEW", "ADMIN_IDENTITY_MANAGE"])
            make("moqui.security.UserGroupPermission", {userGroupId: "SPEC_AFL_OPERATORS", userPermissionId, fromDate: 0})
        make("moqui.security.UserGroupMember", {userGroupId: "SPEC_AFL_OPERATORS", userId: operatorId, fromDate: 0})
        make("moqui.resource.ResourceDrive", {driveId: "SPEC_AFL_DRIVE", driveName: "Spec drive", ownerUserId: makerId})
        const at = days => new Date(Date.now() + days * day)
        const link = (n, fields) => make("moqui.resource.ResourceShare", Object.assign({resourceShareId: "SPEC_AFL_" + n,
            driveId: "SPEC_AFL_DRIVE", path: "file-" + n + ".txt", isDirectory: "N", isLink: "Y", linkTokenHash: "spec-hash-" + n,
            permissionEnumId: "RspView", createdByUserId: makerId, createdDate: at(-n)}, fields))
        link(1, {linkLabel: "For the printer"})
        link(2, {expireDate: at(5)})
        link(3, {expireDate: at(-1)})
        link(4, {revokedDate: at(-2)})
        link(5, {isLink: "N", linkTokenHash: null, userId: otherId})
        link(6, {createdByUserId: otherId})
        link(7, {})
    },
    cleanupSpec() {
        ec.artifactExecution.enableAuthz()
        ec.user.logoutUser()
    }
})

feature("an account's open public file links are listed for who may see accounts, without the token", {
    when() {
        const listed = as("spec.links.operator", () => invoke("find#AccountFileLinks", {userId: makerId}))
        const own = as("spec.links.other", () => invoke("find#AccountFileLinks"))
        const refused = as("spec.links.other", () => invoke("find#AccountFileLinks", {userId: makerId}))
        return {listed, own, refused}
    },
    then({listed, own, refused}) {
        listed.error == ""
        listed.fileLinkList.map(link => link.shareId).join() == "SPEC_AFL_1,SPEC_AFL_2,SPEC_AFL_7"
        listed.fileLinkCount == 3
        listed.fileLinkList[0].path == "file-1.txt" && listed.fileLinkList[0].driveName == "Spec drive"
        listed.fileLinkList[0].linkLabel == "For the printer" && listed.fileLinkList[1].expireDate > Date.now()
        !JSON.stringify(listed.fileLinkList).includes("spec-hash")
        own.fileLinkList.map(link => link.shareId).join() == "SPEC_AFL_6"
        refused.error.includes("ADMIN_IDENTITY_VIEW")
    }
})

feature("an administrator ends one of the links, then all of them, after a recent sign-in", {
    when() {
        const refused = as("spec.links.other", () => invoke("end#AccountFileLinks", {userId: makerId, allLinks: true}))
        return as("spec.links.operator", () => {
            const stale = invoke("end#AccountFileLinks", {userId: makerId, allLinks: true})
            ec.service.sync().name("org.moqui.sso.RecentAuthServices.reauthenticate#User").parameters({password}).disableAuthz().call()
            const unnamed = invoke("end#AccountFileLinks", {userId: makerId})
            const single = invoke("end#AccountFileLinks", {userId: makerId, shareIdList: ["SPEC_AFL_2", "SPEC_AFL_6"]})
            const left = invoke("find#AccountFileLinks", {userId: makerId}).fileLinkCount
            const all = invoke("end#AccountFileLinks", {userId: makerId, allLinks: true, reason: "Left the company"})
            return {refused, stale, unnamed, single, left, all}
        })
    },
    then({refused, stale, unnamed, single, left, all}) {
        refused.error.includes("ADMIN_IDENTITY_MANAGE")
        stale.reasonCode == "reauthRequired"
        unnamed.error.includes("Name the file links")
        single.endedCount == 1 && left == 2
        all.endedCount == 2
        share("SPEC_AFL_1").revokedDate != null && share("SPEC_AFL_2").revokedDate != null
        // a share with a person, and another account's link, are left
        share("SPEC_AFL_5").revokedDate == null && share("SPEC_AFL_6").revokedDate == null
        ec.entity.find("moqui.entity.EntityAuditLog").condition({changedFieldName: "fileLinks", pkPrimaryValue: makerId}).disableAuthz()
            .count() == 2
    }
})
