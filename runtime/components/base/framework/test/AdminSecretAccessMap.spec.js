// The secret access map, org.moqui.admin.AccessServices.get#SecretAccessMap (plans/archive/Sealed-Secrets.md §3.10, §4 S13): who
// could read a secret as of a date. An artifact rule (an app gate on an entity's artifact group) made with no change of
// membership shows from its date, through the authorization history (moqui.security.AuthzHistory); a user who gains the
// group's membership is named from then and one who loses it no longer; a user without ADMIN_ACCESS_VIEW is refused.
// Run: ./moq test framework --spec AdminSecretAccessMap
const S = "org.moqui.admin.AccessServices."
const adminUser = "spec.sam.admin"
const adminId = "SPEC_SAM_ADMIN"
const plainUser = "spec.sam.plain"
const plainId = "SPEC_SAM_PLAIN"
const keptId = "SPEC_SAM_KEPT"
const goneId = "SPEC_SAM_GONE"
const newId = "SPEC_SAM_NEW"
const adminsId = "SPEC_SAM_ADMINS"
const teamId = "SPEC_SAM_TEAM"
const artifactGroupId = "SPEC_SAM_SECRETS"
const authzId = "SPEC_SAM_AUTHZ"
const loadedAuthzId = "SPEC_SAM_LOADED"
const deletedId = "SPEC_SAM_DELETED"
const secret = "moqui.basic.email.EmailServer.mailPassword"
const day = 86400000

const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const find = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz()
function as(username, action) {
    ec.user.internalLoginUser(username)
    ec.artifactExecution.enableAuthz()
    try {
        return action()
    } finally {
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
    }
}
function invoke(name, parameters = {}) {
    try {
        const result = ec.service.sync().name(name).parameters(parameters).call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return Object.assign({}, result, {error})
    } catch (e) {
        ec.message.clearErrors()
        return {error: String(e.message || e)}
    }
}
// the users the map names for the secret through the spec's team
const teamUsers = answer =>
    (answer.accessList || [])
        .filter(row => row.secret === secret && row.userGroupId === teamId && row.viaKind === "entity rule")
        .map(row => row.userId)
        .sort()
        .join()

let madeAt = 0

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        const now = Date.now()
        for (const [userId, username] of [
            [adminId, adminUser],
            [plainId, plainUser],
            [keptId, "spec.sam.kept"],
            [goneId, "spec.sam.gone"],
            [newId, "spec.sam.new"],
            [deletedId, "spec.sam.deleted"]
        ])
            make("moqui.security.UserAccount", {userId, username, userFullName: username})
        make("moqui.security.UserGroup", {userGroupId: adminsId, description: "Spec secret map administrators"})
        make("moqui.security.UserGroupPermission", {userGroupId: adminsId, userPermissionId: "ADMIN_ACCESS_VIEW", fromDate: 0})
        make("moqui.security.UserGroupMember", {userGroupId: adminsId, userId: adminId, fromDate: 0})
        // the team's memberships: one kept throughout, one ended five days ago, one begun three days ago
        make("moqui.security.UserGroup", {userGroupId: teamId, description: "Spec secret map team"})
        make("moqui.security.UserGroupMember", {userGroupId: teamId, userId: keptId, fromDate: now - 30 * day})
        make("moqui.security.UserGroupMember", {
            userGroupId: teamId,
            userId: goneId,
            fromDate: now - 30 * day,
            thruDate: now - 5 * day
        })
        make("moqui.security.UserGroupMember", {userGroupId: teamId, userId: newId, fromDate: now - 3 * day})
        // the entity's artifact group, thirty days ago; the team's rule on it ten days ago, with no change of membership
        ec.user.setEffectiveTime(now - 30 * day)
        make("moqui.security.ArtifactGroup", {artifactGroupId, description: "Spec mail server secrets"})
        make("moqui.security.ArtifactGroupMember", {
            artifactGroupId,
            artifactName: "moqui.basic.email.EmailServer",
            artifactTypeEnumId: "AT_ENTITY",
            nameIsPattern: "N",
            inheritAuthz: "N"
        })
        madeAt = now - 10 * day
        ec.user.setEffectiveTime(madeAt)
        make("moqui.security.ArtifactAuthz", {
            artifactAuthzId: authzId,
            userGroupId: teamId,
            artifactGroupId,
            authzTypeEnumId: "AUTHZT_ALLOW",
            authzActionEnumId: "AUTHZA_VIEW"
        })
        ec.user.setEffectiveTime(null)
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        ec.user.setEffectiveTime(null)
        ec.artifactExecution.disableAuthz()
        find("moqui.security.ArtifactAuthz", {artifactAuthzId: authzId}).deleteAll()
        find("moqui.security.ArtifactAuthz", {artifactAuthzId: loadedAuthzId}).deleteAll()
        find("moqui.security.ArtifactGroupMember", {artifactGroupId}).deleteAll()
        find("moqui.security.ArtifactGroup", {artifactGroupId}).deleteAll()
        for (const groupId of [teamId, adminsId]) {
            find("moqui.security.UserGroupPermission", {userGroupId: groupId}).deleteAll()
            find("moqui.security.UserGroupMember", {userGroupId: groupId}).deleteAll()
            find("moqui.security.UserGroup", {userGroupId: groupId}).deleteAll()
        }
        ec.entity
            .find("moqui.security.UserAccount")
            .condition("userId", "in", [adminId, plainId, keptId, goneId, newId, deletedId])
            .disableAuthz()
            .deleteAll()
        ec.entity
            .find("moqui.security.AuthzHistory")
            .condition("pkText", "like", "%SPEC_SAM%")
            .disableAuthz()
            .deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("an artifact rule made with no change of membership shows from its date, through the authorization history", {
    when() {
        return as(adminUser, () => ({
            before: invoke(S + "get#SecretAccessMap", {secret, asOfDate: madeAt - 5 * day}),
            after: invoke(S + "get#SecretAccessMap", {secret, asOfDate: madeAt + day}),
            history: Array.from(
                ec.entity.find("moqui.security.AuthzHistory").condition("pkText", JSON.stringify([authzId])).disableAuthz().list()
            ).map(row => row.changeKind)
        }))
    },
    then({before, after, history}) {
        history.join() == "create"
        before.error == "" && teamUsers(before) == ""
        after.error == "" && teamUsers(after) == [goneId, keptId].sort().join()
        // the map names who and how, never a value: no row carries a field's value
        after.accessList.every(row => !("value" in row))
    }
})

feature("the map names a user who gains the group and drops one who loses it, as of each date", {
    when() {
        return as(adminUser, () => ({
            weekAgo: invoke(S + "get#SecretAccessMap", {secret, asOfDate: Date.now() - 7 * day}),
            now: invoke(S + "get#SecretAccessMap", {secret}),
            oneUser: invoke(S + "get#SecretAccessMap", {secret, userId: newId})
        }))
    },
    then({weekAgo, now, oneUser}) {
        teamUsers(weekAgo) == [goneId, keptId].sort().join()
        teamUsers(now) == [keptId, newId].sort().join()
        oneUser.accessList.length > 0 && oneUser.accessList.every(row => row.userId === newId)
        // what a service decides in code is named and not reconstructed
        now.accessList.some(row => row.secret === secret && row.viaKind === "service" && row.reconstructed === false)
    }
})

feature("a user without ADMIN_ACCESS_VIEW is refused the map", {
    when() {
        return as(plainUser, () => invoke(S + "get#SecretAccessMap", {secret}))
    },
    then(refused) {
        refused.error.includes("ADMIN_ACCESS_VIEW")
        !refused.accessList
    }
})

feature("a membership deleted, not end-dated, is named as of a date before its delete", {
    when() {
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserGroupMember", {userGroupId: teamId, userId: deletedId, fromDate: Date.now() - 30 * day})
        find("moqui.security.UserGroupMember", {userGroupId: teamId, userId: deletedId}).deleteAll()
        ec.artifactExecution.enableAuthz()
        return as(adminUser, () => ({
            weekAgo: invoke(S + "get#SecretAccessMap", {secret, asOfDate: Date.now() - 7 * day}),
            now: invoke(S + "get#SecretAccessMap", {secret})
        }))
    },
    then({weekAgo, now}) {
        teamUsers(weekAgo).split(",").includes(deletedId)
        !teamUsers(now).split(",").includes(deletedId)
    }
})

feature("an artifact rule loaded with entity ECA rules off is still recorded in the authorization history", {
    when() {
        ec.artifactExecution.disableAuthz()
        const xml = `<entity-facade-xml type="seed"><moqui.security.ArtifactAuthz artifactAuthzId="${loadedAuthzId}"
            userGroupId="${adminsId}" artifactGroupId="${artifactGroupId}" authzTypeEnumId="AUTHZT_ALLOW"
            authzActionEnumId="AUTHZA_VIEW"/></entity-facade-xml>`
        ec.entity.makeDataLoader().xmlText(xml).disableEntityEca(true).load()
        ec.artifactExecution.enableAuthz()
        return {
            kinds: Array.from(
                ec.entity.find("moqui.security.AuthzHistory").condition("pkText", JSON.stringify([loadedAuthzId])).disableAuthz().list()
            ).map(row => row.changeKind)
        }
    },
    then({kinds}) {
        kinds.join() == "create"
    }
})
