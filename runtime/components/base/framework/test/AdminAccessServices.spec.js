// Delegated access administration, org.moqui.admin.AccessServices and IdentityServices.check#AdministrationPath (mr-boss
// plan/impl-admin.md P3; design-admin §5, §1.1): a custom group is never privileged; grants only from a registered bundle and a
// sealed one only by its holder; memberships only in a registered bundle or a custom group and a privileged one only by a member,
// each dated and ended, never deleted, with a stale revision refused, and a grant proposal by the same rules; the last
// administration path refused with a reason; and a change seen at once by the session it changes. Each case with artifact
// authorization on, as a spec access administrator who holds ADMIN_ACCESS_VIEW and ADMIN_ACCESS_MANAGE through a group of its
// own (not ADMIN), and as john.doe (ADMIN) where a holder or a member is the point. The EECAs themselves are tested in cargo
// (service::eca_tests).
// Run: ./moq test framework --spec AdminAccessServices
const S = "org.moqui.admin.AccessServices."
const adminUser = "spec.access.admin"
const adminId = "SPEC_ACC_ADMIN"
const targetId = "SPEC_ACC_TARGET"
const bundleId = "SPEC_ACC_BUNDLE"
const teamId = "SPEC_ACC_TEAM"
const unregisteredId = "SPEC_ACC_UNREGISTERED"
const sealedGroupId = "SPEC_ACC_SEALED"
const sealedBundleId = "SPEC_ACC_SEALED_BUNDLE"
// an access administrator outside ADMIN who holds the sealed ADMIN_PASSWORD and is in the privileged ADMIN_ADV
const admin2User = "spec.access.admin2"
const admin2Id = "SPEC_ACC_ADMIN2"
const admins2Id = "SPEC_ACC_ADMINS2"
const payBundleId = "SPEC_ACC_PAY"
// a custom group of a plain permission only
const readersId = "SPEC_ACC_READERS"
const appGroupId = "SPEC_ACC_APP"
const preferenceKey = "SPEC_ACC_PAGE_SIZE"
const viewPermission = "SPEC_ACC_VIEW"
// a reader bundle that registers the app's view binding, and two custom groups bound to the app: all actions and view
const readBundleId = "SPEC_ACC_READ_BUNDLE"
const appAllId = "SPEC_ACC_APP_ALL"
const appViewId = "SPEC_ACC_APP_VIEW"
// two launcher groups, whose members see only their part: each denies a section, which a group of the application allows
const sectionId = "SPEC_ACC_SECTION"
const rootId = "SPEC_ACC_ROOT"
const sectionTeamId = "SPEC_ACC_SECTION_TEAM"
const launcherIds = ["SPEC_ACC_LAUNCH_1", "SPEC_ACC_LAUNCH_2"]

const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const find = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz()
const rows = (entityName, conditions) => Array.from(find(entityName, conditions).list())
// Run action signed in as username with artifact authorization on, then as john.doe again.
function as(username, action) {
    ec.user.internalLoginUser(username)
    // who they are is confirmed: an access write, an export and a backup ask (docs/security/Recent-Auth.md)
    signedInAgo()
    ec.artifactExecution.enableAuthz()
    try {
        return action()
    } finally {
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
    }
}
// A service's result, or {error} with its message.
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
const audits = (entityName, fieldName, pk) =>
    rows("moqui.entity.EntityAuditLog", {
        changedEntityName: entityName, changedFieldName: fieldName,
        [entityName === "moqui.security.UserGroupMember" || entityName === "moqui.security.UserGroupPermission" ? "pkRestCombinedValue" : "pkPrimaryValue"]: pk
    })
const groupRevision = groupId => invoke(S + "get#Group", {userGroupId: groupId}).group.revision

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserAccount", {userId: adminId, username: adminUser, userFullName: "Spec access administrator"})
        make("moqui.security.UserAccount", {userId: targetId, username: "spec.access.target", userFullName: "Spec access target"})
        make("moqui.security.UserGroup", {userGroupId: "SPEC_ACC_ADMINS", description: "Spec access administrators"})
        for (const permission of ["ADMIN_ACCESS_VIEW", "ADMIN_ACCESS_MANAGE"])
            make("moqui.security.UserGroupPermission", {
                userGroupId: "SPEC_ACC_ADMINS",
                userPermissionId: permission,
                fromDate: 0
            })
        make("moqui.security.UserGroupMember", {userGroupId: "SPEC_ACC_ADMINS", userId: adminId, fromDate: 0})
        // a registered bundle carrying a plain view permission and the sealed ADMIN_PASSWORD, with an app binding; and the
        // privileged ADMIN_ADV registered too, so only the privileged-group rule refuses its membership
        make("moqui.security.UserGroup", {userGroupId: bundleId, description: "Spec bundle"})
        make("moqui.security.UserGroup", {userGroupId: unregisteredId, description: "Spec unregistered group"})
        // a custom group an instance administrator gave the sealed ADMIN_PASSWORD
        make("moqui.security.UserGroup", {
            userGroupId: sealedGroupId,
            description: "Spec sealed team",
            groupTypeEnumId: "UgtCustomTeam"
        })
        make("moqui.security.UserGroupPermission", {userGroupId: sealedGroupId, userPermissionId: "ADMIN_PASSWORD", fromDate: 0})
        make("moqui.security.ArtifactGroup", {artifactGroupId: appGroupId, description: "Spec app"})
        make("moqui.security.CapabilityBundle", {userGroupId: bundleId, appName: "Spec", description: "Spec bundle"})
        make("moqui.security.CapabilityBundle", {userGroupId: "ADMIN_ADV", appName: "Spec", description: "Spec privileged"})
        make("moqui.security.CapabilityBundlePermission", {
            userGroupId: bundleId,
            userPermissionId: viewPermission,
            capabilityKindEnumId: "CpkView"
        })
        make("moqui.security.CapabilityBundlePermission", {
            userGroupId: bundleId,
            userPermissionId: "ADMIN_PASSWORD",
            capabilityKindEnumId: "CpkSensitive"
        })
        // a permission only the privileged ADMIN_ADV's bundle offers: granted from it only by a member of ADMIN_ADV
        make("moqui.security.CapabilityBundlePermission", {
            userGroupId: "ADMIN_ADV",
            userPermissionId: "SPEC_ACC_ADV_RUN",
            capabilityKindEnumId: "CpkEdit"
        })
        make("moqui.security.CapabilityBundleArtifact", {
            userGroupId: bundleId,
            artifactGroupId: appGroupId,
            authzTypeEnumId: "AUTHZT_ALLOW",
            authzActionEnumId: "AUTHZA_ALL"
        })
        make("moqui.basic.Enumeration", {
            enumId: preferenceKey,
            enumTypeId: "UserPreferenceKey",
            description: "Spec page size",
            optionValue: "number"
        })
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        ec.artifactExecution.disableAuthz()
        const groups = [teamId, bundleId, unregisteredId, sealedGroupId, sealedBundleId, "SPEC_ACC_ADMINS", admins2Id, payBundleId, readersId,
            readBundleId, appAllId, appViewId, ...launcherIds, sectionTeamId]
        for (const authz of rows("moqui.security.ArtifactAuthz", {artifactGroupId: appGroupId}))
            find("moqui.security.ArtifactAuthzFilter", {artifactAuthzId: authz.artifactAuthzId}).deleteAll()
        for (const artifactGroupId of [appGroupId, sectionId, rootId]) find("moqui.security.ArtifactAuthz", {artifactGroupId}).deleteAll()
        for (const entityName of [
            "moqui.security.CapabilityBundleArtifact",
            "moqui.security.CapabilityBundlePermission",
            "moqui.security.CapabilityBundle"
        ])
            ec.entity
                .find(entityName)
                .condition("userGroupId", "in", groups.concat(["ADMIN_ADV"]))
                .deleteAll()
        for (const entityName of [
            "moqui.security.UserGroupPreference",
            "moqui.security.UserGroupPermission",
            "moqui.security.UserGroupMember"
        ])
            ec.entity.find(entityName).condition("userGroupId", "in", groups).deleteAll()
        ec.entity.find("moqui.security.UserGroupMember").condition("userId", "in", [adminId, targetId, admin2Id]).deleteAll()
        ec.entity.find("moqui.security.UserGroup").condition("userGroupId", "in", groups).deleteAll()
        for (const artifactGroupId of [appGroupId, sectionId, rootId]) find("moqui.security.ArtifactGroup", {artifactGroupId}).deleteAll()
        find("moqui.basic.Enumeration", {enumId: preferenceKey}).deleteAll()
        ec.entity.find("moqui.security.UserAccount").condition("userId", "in", [adminId, targetId, admin2Id]).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("a custom group is never privileged, and the list marks privileged groups and sealed grants", {
    when() {
        return as(adminUser, () => ({
            created: invoke(S + "create#Group", {
                userGroupId: teamId,
                description: "Spec team",
                groupTypeEnumId: "UgtCustomTeam"
            }),
            privileged: invoke(S + "create#Group", {
                userGroupId: "ADMIN_ADV",
                description: "Taken",
                groupTypeEnumId: "UgtCustomTeam"
            }),
            again: invoke(S + "create#Group", {userGroupId: teamId, description: "Again", groupTypeEnumId: "UgtCustomTeam"}),
            groups: invoke(S + "find#Groups", {}).groupList
        }))
    },
    then({created, privileged, again, groups}) {
        created.applied == true
        privileged.reasonCode == "PRIVILEGED_GROUP"
        again.reasonCode == "GROUP_EXISTS"
        groups.find(g => g.userGroupId === teamId).kind == "custom"
        groups.find(g => g.userGroupId === bundleId).registered == true
        groups.find(g => g.userGroupId === "ADMIN").privileged == true
        groups.find(g => g.userGroupId === "ADMIN").sealedPermissionIds.includes("ADMIN_PASSWORD")
        groups.find(g => g.userGroupId === unregisteredId).kind == "other"
    }
})

feature("grants come only from a registered bundle, a sealed one only from its holder, and never from a stale preview", {
    when() {
        const bundleGrant = [{action: "add", bundleGroupId: bundleId}]
        const plainGrant = [
            {action: "add", userPermissionId: viewPermission},
            {action: "add", artifactGroupId: appGroupId}
        ]
        const asAdmin = as(adminUser, () => {
            const preview = invoke(S + "preview#Grants", {userGroupId: teamId, grantList: bundleGrant})
            const sealed = invoke(S + "apply#Grants", {
                userGroupId: teamId,
                grantList: bundleGrant,
                expectedRevision: preview.revision
            })
            const unregistered = invoke(S + "preview#Grants", {
                userGroupId: teamId,
                grantList: [{action: "add", userPermissionId: "SPEC_ACC_OTHER"}]
            })
            const privileged = invoke(S + "preview#Grants", {
                userGroupId: teamId,
                grantList: [{action: "add", userPermissionId: "SPEC_ACC_ADV_RUN"}]
            })
            const plain = invoke(S + "preview#Grants", {userGroupId: teamId, grantList: plainGrant})
            const stale = invoke(S + "apply#Grants", {userGroupId: teamId, grantList: plainGrant, expectedRevision: "stale"})
            const applied = invoke(S + "apply#Grants", {
                userGroupId: teamId,
                grantList: plainGrant,
                expectedRevision: plain.revision,
                reason: "Spec team reads"
            })
            return {preview, sealed, unregistered, privileged, stale, applied}
        })
        // john.doe holds ADMIN_PASSWORD (ADMIN): the sealed grant is his to give, and to end
        const holder = as("john.doe", () => {
            const grant = [{action: "add", userPermissionId: "ADMIN_PASSWORD"}]
            const preview = invoke(S + "preview#Grants", {userGroupId: teamId, grantList: grant})
            const added = invoke(S + "apply#Grants", {
                userGroupId: teamId,
                grantList: grant,
                expectedRevision: preview.revision
            })
            const end = [{action: "end", userPermissionId: "ADMIN_PASSWORD"}]
            const ended = invoke(S + "apply#Grants", {userGroupId: teamId, grantList: end, expectedRevision: added.revision})
            return {added, ended}
        })
        const grants = rows("moqui.security.UserGroupPermission", {userGroupId: teamId})
        return Object.assign(asAdmin, holder, {
            grants,
            authz: rows("moqui.security.ArtifactAuthz", {userGroupId: teamId, artifactGroupId: appGroupId}),
            audit: audits("moqui.security.UserGroupPermission", "fromDate", teamId)
        })
    },
    then({preview, sealed, unregistered, privileged, stale, applied, added, ended, grants, authz, audit}) {
        preview.allowed == false
        preview.changeList.find(c => c.id === "ADMIN_PASSWORD").reasonCode == "SEALED_PERMISSION"
        preview.changeList.find(c => c.id === viewPermission).allowed == true
        sealed.applied == false && sealed.reasonCode == "SEALED_PERMISSION"
        unregistered.reasonCode == "UNREGISTERED_GRANT"
        // a privileged group's bundle is not granted from by a non-member
        privileged.reasonCode == "UNREGISTERED_GRANT"
        stale.reasonCode == "REVISION_CHANGED"
        applied.applied == true && applied.added == 2
        authz.length == 1
        added.applied == true && ended.applied == true
        // the sealed grant is kept as an ended row, not deleted
        grants.find(r => r.userPermissionId === "ADMIN_PASSWORD").thruDate != null
        grants.find(r => r.userPermissionId === viewPermission).thruDate == null
        audit.some(r => r.changeReason === "Spec team reads")
    }
})

feature(
    "memberships are given only in registered bundles and custom groups, a privileged one only by a member and a sealed grant only by its holder, and are ended, not deleted",
    {
        when() {
            return as(adminUser, () => {
                const unregistered = invoke(S + "store#Membership", {userGroupId: unregisteredId, userId: targetId})
                const privileged = invoke(S + "store#Membership", {userGroupId: "ADMIN_ADV", userId: targetId})
                const sealed = invoke(S + "store#Membership", {userGroupId: sealedGroupId, userId: targetId})
                const added = invoke(S + "store#Membership", {
                    userGroupId: bundleId,
                    userId: targetId,
                    reason: "Spec bundle member"
                })
                const overlapping = invoke(S + "store#Membership", {userGroupId: bundleId, userId: targetId})
                const stale = invoke(S + "end#Membership", {
                    userGroupId: bundleId,
                    userId: targetId,
                    fromDate: added.fromDate,
                    expectedRevision: "stale"
                })
                const ended = invoke(S + "end#Membership", {
                    userGroupId: bundleId,
                    userId: targetId,
                    fromDate: added.fromDate,
                    expectedRevision: added.revision
                })
                const privilegedEnd = invoke(S + "end#Membership", {
                    userGroupId: "ADMIN",
                    userId: "EX_JOHN_DOE",
                    fromDate: "1265184000000",
                    expectedRevision: "x"
                })
                // a grant proposal (an account an app provisions, an invitation) by the same rules, nothing written
                const proposal = invoke(S + "check#GrantProposal", {
                    bundleGroupIdList: [bundleId, "ADMIN_ADV", unregisteredId]
                })
                return {unregistered, privileged, sealed, added, overlapping, stale, ended, privilegedEnd, proposal}
            })
        },
        then({unregistered, privileged, sealed, added, overlapping, stale, ended, privilegedEnd, proposal}) {
            const proposed = Object.fromEntries(Array.from(proposal.bundleList).map(row => [row.bundleGroupId, row]))
            proposal.allowed == false && proposed[bundleId].allowed == true
            proposed.ADMIN_ADV.allowed == false && proposed.ADMIN_ADV.reasonCode == "PRIVILEGED_GROUP"
            proposed[unregisteredId].reasonCode == "UNREGISTERED_BUNDLE"
            unregistered.reasonCode == "UNREGISTERED_BUNDLE"
            privileged.reasonCode == "PRIVILEGED_GROUP"
            sealed.reasonCode == "SEALED_PERMISSION"
            added.applied == true
            overlapping.reasonCode == "MEMBERSHIP_EXISTS"
            stale.reasonCode == "REVISION_CHANGED"
            ended.applied == true
            privilegedEnd.reasonCode == "PRIVILEGED_GROUP"
            rows("moqui.security.UserGroupMember", {userGroupId: bundleId, userId: targetId}).length == 1
            rows("moqui.security.UserGroupMember", {userGroupId: bundleId, userId: targetId})[0].thruDate != null
            audits("moqui.security.UserGroupMember", "thruDate", bundleId).length >= 1
            audits("moqui.security.UserGroupMember", "fromDate", bundleId).some(r => r.changeReason === "Spec bundle member")
        }
    }
)

// SEC-ADM-90: an access administrator gives their own account no privileged bundle (a privileged group, or one that grants a
// sealed permission, even one they hold), by a membership or a grant proposal; they give it to another account, and a plain
// bundle to their own
feature("an access administrator gives their own account no privileged or sensitive bundle nor one whose sensitive grants they lack, a plain one yes, and a group they are in no grant; a member of ADMIN does, marked", {
    when() {
        const now = ec.user.timestampMillis(ec.user.nowTimestamp)
        const advFrom = now - 1000
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserGroup", {userGroupId: sealedBundleId, description: "Spec sealed bundle"})
        make("moqui.security.CapabilityBundle", {userGroupId: sealedBundleId, appName: "Spec", description: "Spec sealed bundle"})
        make("moqui.security.UserGroupPermission", {userGroupId: sealedBundleId, userPermissionId: "ADMIN_PASSWORD", fromDate: 0})
        // a permission of the bundle the team does not have yet
        make("moqui.security.CapabilityBundlePermission", {userGroupId: bundleId, userPermissionId: "SPEC_ACC_TEAM_RUN",
            capabilityKindEnumId: "CpkEdit"})
        make("moqui.security.UserGroup", {userGroupId: readersId, description: "Spec readers", groupTypeEnumId: "UgtCustomTeam"})
        make("moqui.security.UserGroupPermission", {userGroupId: readersId, userPermissionId: viewPermission, fromDate: 0})
        // a sensitive capability a bundle of its own registers, which the team is given before it is joined
        make("moqui.security.UserGroup", {userGroupId: payBundleId, description: "Spec payroll bundle"})
        make("moqui.security.CapabilityBundle", {userGroupId: payBundleId, appName: "Spec", description: "Spec payroll bundle"})
        make("moqui.security.CapabilityBundlePermission", {userGroupId: payBundleId, userPermissionId: "SPEC_ACC_PAYROLL",
            capabilityKindEnumId: "CpkSensitive"})
        make("moqui.security.UserAccount", {userId: admin2Id, username: admin2User, userFullName: "Spec access administrator 2"})
        make("moqui.security.UserGroup", {userGroupId: admins2Id, description: "Spec access administrators 2"})
        for (const permission of ["ADMIN_ACCESS_VIEW", "ADMIN_ACCESS_MANAGE", "ADMIN_PASSWORD"])
            make("moqui.security.UserGroupPermission", {userGroupId: admins2Id, userPermissionId: permission, fromDate: 0})
        make("moqui.security.UserGroupMember", {userGroupId: admins2Id, userId: admin2Id, fromDate: 0})
        make("moqui.security.UserGroupMember", {userGroupId: "ADMIN_ADV", userId: admin2Id, fromDate: advFrom, thruDate: now + 86400000})
        ec.artifactExecution.enableAuthz()
        const advRow = () => rows("moqui.security.UserGroupMember", {userGroupId: "ADMIN_ADV", userId: admin2Id})
            .find(row => ec.user.timestampMillis(row.fromDate) === advFrom)
        const advRevision = () => String(ec.user.timestampMillis(advRow().lastUpdatedStamp))
        // an access administrator outside ADMIN who holds ADMIN_PASSWORD and is in ADMIN_ADV
        const holder = as(admin2User, () => ({
            own: invoke(S + "store#Membership", {userGroupId: sealedBundleId, userId: admin2Id, reason: "Spec own"}),
            ownProposal: invoke(S + "apply#GrantProposal", {userId: admin2Id, bundleGroupIdList: [sealedBundleId], reason: "Spec own"}),
            other: invoke(S + "store#Membership", {userGroupId: sealedBundleId, userId: targetId, reason: "Spec other"}),
            // the privileged group they are in: kept longer refused, ended sooner allowed
            extended: invoke(S + "store#Membership", {userGroupId: "ADMIN_ADV", userId: admin2Id, fromDate: advFrom,
                thruDate: now + 2 * 86400000, expectedRevision: advRevision(), reason: "Spec longer"}),
            shortened: invoke(S + "store#Membership", {userGroupId: "ADMIN_ADV", userId: admin2Id, fromDate: advFrom,
                thruDate: now + 3600000, expectedRevision: advRevision(), reason: "Spec shorter"})
        }))
        const plain = as(adminUser, () => {
            // a bundle with a sensitive capability (ADMIN_PASSWORD, CpkSensitive) is not one's own to take
            const sensitive = invoke(S + "store#Membership", {userGroupId: bundleId, userId: adminId, reason: "Spec own sensitive"})
            // a group of plain grants (SPEC_ACC_VIEW, which one does not hold) is, audit-logged
            const reader = invoke(S + "store#Membership", {userGroupId: readersId, userId: adminId, reason: "Spec own reader"})
            const readerEnded = invoke(S + "end#Membership", {userGroupId: readersId, userId: adminId, fromDate: reader.fromDate,
                expectedRevision: reader.revision})
            return {sensitive, reader, readerEnded}
        })
        // the team given the sensitive permission first, as another administrator could: then not one's own to join
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserGroupPermission", {userGroupId: teamId, userPermissionId: "SPEC_ACC_PAYROLL", fromDate: 0})
        ec.artifactExecution.enableAuthz()
        plain.unheld = as(adminUser, () =>
            invoke(S + "store#Membership", {userGroupId: teamId, userId: adminId, reason: "Spec own unheld"}))
        ec.artifactExecution.disableAuthz()
        find("moqui.security.UserGroupPermission", {userGroupId: teamId, userPermissionId: "SPEC_ACC_PAYROLL"}).deleteAll()
        ec.artifactExecution.enableAuthz()
        // a membership of the team that starts tomorrow, which an administrator gives them
        const future = as("john.doe", () =>
            invoke(S + "store#Membership", {userGroupId: teamId, userId: adminId, fromDate: now + 86400000, reason: "Spec future"}))
        const grant = [{action: "add", userPermissionId: "SPEC_ACC_TEAM_RUN"}]
        const ownGroup = as(adminUser, () => {
            const preview = invoke(S + "preview#Grants", {userGroupId: teamId, grantList: grant})
            const applied = invoke(S + "apply#Grants", {userGroupId: teamId, grantList: grant, expectedRevision: preview.revision})
            return {preview, applied}
        })
        // a member of ADMIN takes a sealed bundle, and adds to a group they are in, marked on the audit log
        const admin = as("john.doe", () => {
            const own = invoke(S + "store#Membership", {userGroupId: sealedBundleId, userId: "EX_JOHN_DOE", reason: "Spec admin own"})
            const team = invoke(S + "store#Membership", {userGroupId: teamId, userId: "EX_JOHN_DOE", reason: "Spec admin team"})
            const preview = invoke(S + "preview#Grants", {userGroupId: teamId, grantList: grant})
            return {own, team, preview}
        })
        // john.doe's own memberships of the feature off again: the team's sign-in policy below is no administrator's
        ec.artifactExecution.disableAuthz()
        find("moqui.security.UserGroupMember", {userGroupId: teamId, userId: "EX_JOHN_DOE"}).deleteAll()
        ec.artifactExecution.enableAuthz()
        const members = userId => rows("moqui.security.UserGroupMember", {userGroupId: sealedBundleId, userId}).length
        const advThru = ec.user.timestampMillis(advRow().thruDate)
        ec.artifactExecution.disableAuthz()
        advRow().delete()
        ec.artifactExecution.enableAuthz()
        return {holder, plain, future, ownGroup, admin, ownRows: members(admin2Id), otherRows: members(targetId), advThru, now,
            marked: audits("moqui.security.UserGroupMember", "fromDate", sealedBundleId)
                .some(row => String(row.changeReason || "").includes("[own access, ADMIN member]"))}
    },
    then(r) {
        r.holder.own.applied == false && r.holder.own.reasonCode == "OWN_ACCOUNT"
        r.holder.ownProposal.applied == false && r.holder.ownProposal.reasonCode == "OWN_ACCOUNT"
        r.ownRows == 0
        r.holder.other.applied == true
        r.otherRows == 1
        r.holder.extended.applied == false && r.holder.extended.reasonCode == "OWN_ACCOUNT"
        r.holder.shortened.applied == true
        r.advThru <= r.now + 3600000
        r.plain.sensitive.applied == false && r.plain.sensitive.reasonCode == "OWN_ACCOUNT"
        r.plain.reader.applied == true && r.plain.readerEnded.applied == true
        r.plain.unheld.applied == false && r.plain.unheld.reasonCode == "OWN_ACCOUNT" && r.plain.unheld.reason.includes("SPEC_ACC_PAYROLL")
        r.future.applied == true
        r.ownGroup.preview.allowed == false && r.ownGroup.preview.reasonCode == "OWN_GROUP"
        r.ownGroup.applied.applied == false && r.ownGroup.applied.reasonCode == "OWN_GROUP"
        r.admin.own.applied == true
        r.admin.team.applied == true
        r.admin.preview.allowed == true
        r.marked
    }
})

// SEC-ADM-90: a binding a sensitive bundle registers is plain only as far as a plain bundle registers it too: a reader
// bundle's view binding of the app makes a group's view binding one's own to join, not its binding of all actions
feature("an own membership of a group bound past what a plain bundle registers is refused, one bound as far is not", {
    when() {
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserGroup", {userGroupId: readBundleId, description: "Spec app readers bundle"})
        make("moqui.security.CapabilityBundle", {userGroupId: readBundleId, appName: "Spec", description: "Spec app readers bundle"})
        make("moqui.security.CapabilityBundleArtifact", {userGroupId: readBundleId, artifactGroupId: appGroupId,
            authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_VIEW"})
        for (const [groupId, action] of [[appAllId, "AUTHZA_ALL"], [appViewId, "AUTHZA_VIEW"]]) {
            make("moqui.security.UserGroup", {userGroupId: groupId, description: "Spec app " + action, groupTypeEnumId: "UgtCustomTeam"})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: groupId, userGroupId: groupId, artifactGroupId: appGroupId,
                authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: action})
        }
        ec.artifactExecution.enableAuthz()
        return as(adminUser, () => {
            const all = invoke(S + "store#Membership", {userGroupId: appAllId, userId: adminId, reason: "Spec own app all"})
            const view = invoke(S + "store#Membership", {userGroupId: appViewId, userId: adminId, reason: "Spec own app view"})
            const viewEnded = view.applied
                ? invoke(S + "end#Membership", {userGroupId: appViewId, userId: adminId, fromDate: view.fromDate,
                    expectedRevision: view.revision})
                : null
            return {all, view, viewEnded}
        })
    },
    then({all, view, viewEnded}) {
        all.applied == false && all.reasonCode == "OWN_ACCOUNT" && all.reason.includes(appGroupId)
        view.applied == true && viewEnded.applied == true
    }
})

feature("one leaves a launcher group whose deny keeps nothing that a group they stay in allows", {
    when() {
        ec.artifactExecution.disableAuthz()
        make("moqui.security.ArtifactGroup", {artifactGroupId: sectionId, description: "Spec section"})
        for (const [userGroupId, authzTypeEnumId] of [...launcherIds.map(id => [id, "AUTHZT_DENY"]), [sectionTeamId, "AUTHZT_ALLOW"]]) {
            make("moqui.security.UserGroup", {userGroupId, description: "Spec launcher", groupTypeEnumId: "UgtCustomTeam"})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: userGroupId, userGroupId, artifactGroupId: sectionId,
                authzTypeEnumId, authzActionEnumId: "AUTHZA_ALL"})
        }
        // each launcher group opens the application the section is of, as the view group does
        make("moqui.security.ArtifactGroup", {artifactGroupId: rootId, description: "Spec root"})
        for (const userGroupId of [...launcherIds, appViewId])
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: userGroupId + "_ROOT", userGroupId, artifactGroupId: rootId,
                authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_VIEW"})
        ec.artifactExecution.enableAuthz()
        return as(adminUser, () => {
            const join = userGroupId => invoke(S + "store#Membership", {userGroupId, userId: adminId, reason: "Spec launcher"})
            const leave = (userGroupId, joined) => invoke(S + "end#Membership", {userGroupId, userId: adminId, fromDate: joined.fromDate,
                expectedRevision: joined.revision})
            const [first, second] = launcherIds.map(join)
            const team = join(sectionTeamId)
            const app = join(appViewId)
            return {
                joined: [first, second, team, app].map(out => out.applied),
                // the other launcher group denies the section still
                other: leave(launcherIds[0], first),
                last: leave(launcherIds[1], second),
                team: leave(sectionTeamId, team),
                // who is in a group that opens the application would have the section by it
                shared: leave(launcherIds[1], second),
                app: leave(appViewId, app),
                nothingAllowed: leave(launcherIds[1], second)
            }
        })
    },
    then({joined, other, last, team, shared, app, nothingAllowed}) {
        joined == [true, true, true, true]
        other.applied == true
        last.applied == false && last.reasonCode == "OWN_ACCOUNT"
        shared.applied == false && shared.reasonCode == "OWN_ACCOUNT"
        team.applied == true && app.applied == true && nothingAllowed.applied == true
    }
})

feature("another access administrator adds one to a group that allows a sign-in from where one's own is not allowed", {
    when() {
        const groups = {near: "SPEC_ACC_NEAR", far: "SPEC_ACC_FAR"}
        ec.artifactExecution.disableAuthz()
        for (const [userGroupId, ipAllowed] of [[groups.near, "10.0.1.*"], [groups.far, "10.0.1.*,10.9.*.*"]])
            make("moqui.security.UserGroup", {userGroupId, description: "Spec addresses", groupTypeEnumId: "UgtCustomTeam", ipAllowed})
        const limit = ipAllowed => ec.service.sync().name("update#moqui.security.UserAccount").parameters({userId: adminId, ipAllowed})
            .disableAuthz().call()
        limit("10.0.*.*")
        ec.artifactExecution.enableAuthz()
        try {
            // a member of ADMIN widens their own, marked in the audit log
            const admin = as("john.doe", () => ["10.0.*.*", ""].map(ipAllowed => {
                ec.service.sync().name("org.moqui.impl.UserServices.update#UserAccount").parameters({userId: "EX_JOHN_DOE", ipAllowed})
                    .disableAuthz().call()
                return ec.message.errorsString || ""
            }))
            return as(adminUser, () => {
                const join = (userGroupId, more = {}) => invoke(S + "store#Membership", {userGroupId, userId: adminId, reason: "Spec addresses", ...more})
                const other = invoke(S + "store#Membership", {userGroupId: groups.far, userId: targetId, reason: "Spec addresses"})
                return {admin, far: join(groups.far), near: join(groups.near), other,
                    own: ec.resource.script("component://framework/service/org/moqui/admin/Identity.js").ipAllowedRefusal(adminId, "10.*.*.*"),
                    narrower: ec.resource.script("component://framework/service/org/moqui/admin/Identity.js").ipAllowedRefusal(adminId, "10.0.7.*")}
            })
        } finally {
            ec.artifactExecution.disableAuthz()
            limit("")
            find("moqui.security.UserAccount", {userId: "EX_JOHN_DOE"}).updateAll({ipAllowed: null})
            for (const userGroupId of Object.values(groups)) {
                find("moqui.security.UserGroupMember", {userGroupId}).deleteAll()
                find("moqui.security.UserGroup", {userGroupId}).deleteAll()
            }
            ec.artifactExecution.enableAuthz()
        }
    },
    then({admin, far, near, other, own, narrower}) {
        admin == ["", ""]
        audits("moqui.security.UserAccount", "ipAllowed", "EX_JOHN_DOE").map(row => row.changeReason || "").filter(Boolean) == ["[own access, ADMIN member]"]
        far.applied == false && far.reasonCode == "OWN_ACCOUNT"
        near.applied == true && other.applied == true
        own.reasonCode == "OWN_ACCOUNT"
        narrower == null
    }
})

feature("one's own memberships count from their start: what is kept, and each period of a group, is asked of the dates it is for", {
    when() {
        const [near, later, far] = ["SPEC_ACC_NEAR", "SPEC_ACC_LATER", "SPEC_ACC_FAR"]
        const now = Date.now(), day = 86400000
        ec.artifactExecution.disableAuthz()
        for (const [userGroupId, ipAllowed] of [[near, "10.0.1.*"], [later, "10.0.*.*"], [far, "10.9.*.*"]]) {
            make("moqui.security.UserGroup", {userGroupId, description: "Spec dates", groupTypeEnumId: "UgtCustomTeam", ipAllowed})
            make("moqui.security.CapabilityBundle", {userGroupId, appName: "Spec", description: "Spec dates"})
        }
        const member = (userGroupId, from, thru) => make("moqui.security.UserGroupMember", {userGroupId, userId: adminId,
            fromDate: new Date(now + from * day), thruDate: thru == null ? null : new Date(now + thru * day)})
        member(near, -1, null)
        member(far, -1, 2)
        ec.artifactExecution.enableAuthz()
        try {
            return as(adminUser, () => {
                const {stamp} = ec.resource.script("component://framework/service/org/moqui/admin/Access.js").lib
                const held = userGroupId => rows("moqui.security.UserGroupMember", {userGroupId, userId: adminId})[0]
                const end = (userGroupId, days) => {
                    const row = held(userGroupId)
                    return invoke(S + "end#Membership", {userGroupId, userId: adminId, userGroupMemberId: row.userGroupMemberId, reason: "Spec dates",
                        thruDate: days == null ? null : new Date(now + days * day), expectedRevision: stamp(row)})
                }
                const propose = (userGroupId, days) => invoke(S + "apply#GrantProposal", {userId: adminId, bundleGroupIdList: [userGroupId],
                    reason: "Spec dates", fromDate: days == null ? null : new Date(now + days * day)})
                const out = {
                    // in date now, so left as it is; a period after it is a new one
                    again: propose(far), next: propose(far, 3),
                    nextStored: invoke(S + "store#Membership", {userGroupId: far, userId: adminId, reason: "Spec dates", fromDate: new Date(now + 3 * day)}),
                    longer: end(far, 4)
                }
                ec.artifactExecution.disableAuthz()
                find("moqui.security.UserGroupMember", {userGroupId: far, userId: adminId}).deleteAll()
                member(later, 3, null)
                ec.artifactExecution.enableAuthz()
                return {...out, nowEnded: end(near), endedThen: end(near, 3)}
            })
        } finally {
            ec.artifactExecution.disableAuthz()
            for (const userGroupId of [near, later, far]) {
                find("moqui.security.UserGroupMember", {userGroupId}).deleteAll()
                find("moqui.security.CapabilityBundle", {userGroupId}).deleteAll()
                find("moqui.security.UserGroup", {userGroupId}).deleteAll()
            }
            ec.artifactExecution.enableAuthz()
        }
    },
    then({again, next, nextStored, longer, nowEnded, endedThen}) {
        again.applied == true && again.addedGroupIds == []
        next.applied == false && next.reasonCode == "OWN_ACCOUNT"
        nextStored.applied == false && nextStored.reasonCode == "OWN_ACCOUNT"
        longer.applied == false && longer.reasonCode == "MEMBERSHIP_ENDS_SOONER"
        nowEnded.applied == false && nowEnded.reasonCode == "OWN_ACCOUNT"
        nowEnded.reason.includes("another access administrator, or a member of ADMIN, ends")
        // from then the other group's list holds in its place
        endedThen.applied == true
    }
})

feature("the last administration path is refused with a reason", {
    when() {
        const ending = rows("moqui.security.UserGroupMember", {userGroupId: "ADMIN"}).map(row => ({
            userGroupMemberId: row.userGroupMemberId,
            userGroupId: "ADMIN",
            userId: row.userId,
            fromDate: row.fromDate,
            thruDate: ec.user.nowTimestamp
        }))
        return as("john.doe", () => ({
            none: invoke("org.moqui.admin.IdentityServices.check#AdministrationPath", {proposed: {}}),
            allEnded: invoke("org.moqui.admin.IdentityServices.check#AdministrationPath", {proposed: {memberships: ending}}),
            // the same periods named by the old key, with no id: each is the stored period it names, not one more beside it
            byOldKey: invoke("org.moqui.admin.IdentityServices.check#AdministrationPath", {
                proposed: {memberships: ending.map(({userGroupMemberId, ...row}) => row)}
            }),
            factor: invoke(S + "store#Group", {
                userGroupId: "ADMIN",
                expectedRevision: groupRevision("ADMIN"),
                requireAuthcFactor: "Y"
            }),
            nonMember: as(adminUser, () =>
                invoke(S + "store#Group", {userGroupId: "ADMIN", expectedRevision: "x", requireAuthcFactor: "N"})
            )
        }))
    },
    then({none, allEnded, byOldKey, factor, nonMember}) {
        none.allowed == true && none.pathsBefore > 0
        allEnded.allowed == false && allEnded.reasonCode == "ADMINISTRATION_PATH" && allEnded.pathsAfter == 0
        byOldKey.allowed == false && byOldKey.reasonCode == "ADMINISTRATION_PATH" && byOldKey.pathsAfter == 0
        factor.applied == false && factor.reasonCode == "ADMINISTRATION_PATH" && factor.reason.includes("administrator")
        nonMember.reasonCode == "PRIVILEGED_GROUP"
        rows("moqui.security.UserGroup", {userGroupId: "ADMIN"})[0].requireAuthcFactor != "Y"
    }
})

// ADMIN asks a factor, and the only one of john.doe, its one administrator here, ends in five days: when another membership ends
// on day three there is still a path, on day ten none.
feature("a factor that ends before the other administrators do is no administration path from then on", {
    when() {
        const now = Date.now(), day = 86400000
        const john = "EX_JOHN_DOE"
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserAuthcFactor", {factorId: "SPEC_ACC_ENDS", userId: john, factorTypeEnumId: "UafTotp", factorOption: "x",
            needsValidation: "N", fromDate: new Date(now - day), thruDate: new Date(now + 5 * day)})
        ec.artifactExecution.enableAuthz()
        const othersEnd = days => ({
            groups: {ADMIN: {requireAuthcFactor: "Y"}},
            memberships: [{userGroupId: "ADMIN", userId: adminId, fromDate: new Date(now), thruDate: new Date(now + days * day)}]
        })
        const [before, after] = as("john.doe", () => [3, 10].map(days =>
            invoke("org.moqui.admin.IdentityServices.check#AdministrationPath", {proposed: othersEnd(days)})))
        ec.artifactExecution.disableAuthz()
        find("moqui.security.UserAuthcFactor", {factorId: "SPEC_ACC_ENDS"}).deleteAll()
        ec.artifactExecution.enableAuthz()
        return {before, after}
    },
    then({before, after}) {
        before.allowed == true
        after.allowed == false && after.reasonCode == "ADMINISTRATION_PATH" && after.pathsAfter == 0
    }
})

feature("two administrators who both leave on later dates keep a third: the last one's end is refused from when the other is gone", {
    when() {
        const now = Date.now(), day = 86400000
        ec.artifactExecution.disableAuthz()
        const account = {userId: adminId, terminateDate: new Date(now + 5 * day)}
        make("moqui.security.UserGroupMember", {userGroupMemberId: "SPEC_ACC_LEAVES", userGroupId: "ADMIN", userId: adminId, fromDate: new Date(now - day)})
        const ended = () => as("john.doe", () => invoke("org.moqui.admin.IdentityServices.check#AdministrationPath", {
            proposed: {accounts: {EX_JOHN_DOE: {disabled: "Y"}, [adminId]: {currentPassword: "set"}}}}))
        const stays = ended()
        ec.artifactExecution.disableAuthz()
        call("update#moqui.security.UserAccount", account)
        const leaves = ended()
        const other = as("john.doe", () => invoke("org.moqui.admin.IdentityServices.check#AdministrationPath", {proposed: {}}))
        ec.artifactExecution.disableAuthz()
        call("update#moqui.security.UserAccount", {userId: adminId, terminateDate: null})
        find("moqui.security.UserGroupMember", {userGroupMemberId: "SPEC_ACC_LEAVES"}).deleteAll()
        ec.artifactExecution.enableAuthz()
        return {stays, leaves, other}
    },
    then({stays, leaves, other}) {
        stays.allowed == true && other.allowed == true
        leaves.allowed == false && leaves.reasonCode == "ADMINISTRATION_PATH" && leaves.reason.includes(" from 2")
    }
})

feature("a membership change is seen at once by the session it changes", {
    when() {
        // the access administrator's own membership of a group of plain grants (SEC-ADM-06)
        return as(adminUser, () => {
            const before = ec.user.isInGroup(readersId)
            const added = invoke(S + "store#Membership", {userGroupId: readersId, userId: adminId})
            const period = {userGroupMemberId: added.userGroupMemberId, expectedRevision: added.revision}
            const wrongUser = invoke(S + "store#Membership", {...period, userGroupId: readersId, userId: targetId})
            const wrongGroup = invoke(S + "end#Membership", {...period, userGroupId: teamId, userId: adminId})
            const during = {member: ec.user.isInGroup(readersId), permission: ec.user.hasPermission(viewPermission)}
            const ended = invoke(S + "end#Membership", {
                userGroupId: readersId,
                userId: adminId,
                userGroupMemberId: added.userGroupMemberId,
                expectedRevision: added.revision
            })
            return {
                before,
                added,
                during,
                wrongUser,
                wrongGroup,
                ended,
                after: ec.user.isInGroup(readersId),
                afterPermission: ec.user.hasPermission(viewPermission)
            }
        })
    },
    then({before, added, during, wrongUser, wrongGroup, ended, after, afterPermission}) {
        wrongUser.reasonCode == "MEMBERSHIP_UNAVAILABLE"
        wrongGroup.reasonCode == "MEMBERSHIP_UNAVAILABLE"
        before == false
        added.applied == true && ended.applied == true
        !!added.userGroupMemberId && ended.userGroupMemberId == added.userGroupMemberId
        during.member == true && during.permission == true
        after == false && afterPermission == false
    }
})

feature("a group's sign-in policy and preferences are typed, revisioned and audit-logged", {
    when() {
        return as(adminUser, () => {
            const revision = groupRevision(teamId)
            const stored = invoke(S + "store#Group", {
                userGroupId: teamId,
                expectedRevision: revision,
                ipAllowed: "10.0.*.*",
                requireAuthcFactor: "Y",
                reason: "Spec team policy"
            })
            const stale = invoke(S + "store#Group", {userGroupId: teamId, expectedRevision: revision, description: "Stale"})
            const badIp = invoke(S + "store#Group", {
                userGroupId: teamId,
                expectedRevision: stored.revision,
                ipAllowed: "not an address"
            })
            const unregistered = invoke(S + "store#GroupPreference", {
                userGroupId: teamId,
                preferenceKey: "SPEC_ACC_NONE",
                preferenceValue: "1"
            })
            // an enumeration of another type is no preference key
            const otherType = invoke(S + "store#GroupPreference", {userGroupId: teamId, preferenceKey: "CrtPrivate", preferenceValue: "1"})
            const badValue = invoke(S + "store#GroupPreference", {userGroupId: teamId, preferenceKey, preferenceValue: "many"})
            const preference = invoke(S + "store#GroupPreference", {
                userGroupId: teamId,
                preferenceKey,
                preferenceValue: "25",
                reason: "Spec page size"
            })
            return {stored, stale, badIp, unregistered, otherType, badValue, preference}
        })
    },
    then({stored, stale, badIp, unregistered, otherType, badValue, preference}) {
        stored.applied == true
        stale.reasonCode == "REVISION_CHANGED"
        badIp.error.includes("Allowed IPs")
        unregistered.reasonCode == "UNREGISTERED_PREFERENCE" && otherType.reasonCode == "UNREGISTERED_PREFERENCE"
        badValue.error.includes("number")
        preference.applied == true
        audits("moqui.security.UserGroup", "ipAllowed", teamId).some(
            r => r.changeReason === "Spec team policy" && r.newValueText === "10.0.*.*"
        )
        audits("moqui.security.UserGroup", "requireAuthcFactor", teamId).length == 1
        audits("moqui.security.UserGroupPreference", "preferenceValue", teamId).some(r => r.newValueText === "25")
    }
})

feature("another access administrator loosens the sign-in rules of one's own group, or ends one's membership of a group that limits one", {
    when() {
        const policy = fields => invoke(S + "store#Group", Object.assign({userGroupId: teamId, expectedRevision: groupRevision(teamId),
            reason: "Spec own rules"}, fields))
        const end = (userGroupId, userId, reason) => {
            const row = rows("moqui.security.UserGroupMember", {userGroupId, userId})
                .find(found => !found.thruDate || ec.user.timestampMillis(found.thruDate) > Date.now())
            return invoke(S + "end#Membership", {userGroupId, userId, userGroupMemberId: row.userGroupMemberId,
                expectedRevision: String(ec.user.timestampMillis(row.lastUpdatedStamp)), reason})
        }
        // they are in the team from tomorrow
        const own = as(adminUser, () => ({
            noFactor: policy({requireAuthcFactor: "N"}),
            wider: policy({ipAllowed: "10.0.*.*, 10.1.*.*"}),
            anywhere: policy({ipAllowed: ""}),
            preview: invoke(S + "preview#GroupSignInRules", {userGroupId: teamId, requireAuthcFactor: "N"}),
            narrower: policy({ipAllowed: "10.0.2-4.*,10.0.9.1", description: "Spec team"}),
            left: end(teamId, adminId)
        }))
        const admin = as("john.doe", () => {
            const noFactor = policy({requireAuthcFactor: "N"})
            const joined = invoke(S + "store#Membership", {userGroupId: teamId, userId: "EX_JOHN_DOE", reason: "Spec admin joins"})
            return {noFactor, joined, loosened: policy({ipAllowed: ""}), left: end(teamId, "EX_JOHN_DOE", "Spec admin leaves")}
        })
        // with no rule left the team limits nobody
        own.leftAfter = as(adminUser, () => end(teamId, adminId))
        return {own, admin}
    },
    then({own, admin}) {
        [own.noFactor, own.wider, own.anywhere].map(out => out.reasonCode).join() == "OWN_GROUP,OWN_GROUP,OWN_GROUP"
        own.preview.allowed == false && own.preview.reasonCode == "OWN_GROUP"
        own.narrower.applied == true
        own.left.applied == false && own.left.reasonCode == "OWN_ACCOUNT"
        admin.noFactor.applied == true && admin.joined.applied == true && admin.loosened.applied == true && admin.left.applied == true
        audits("moqui.security.UserGroup", "requireAuthcFactor", teamId).some(row => row.changeReason === "Spec own rules")
        audits("moqui.security.UserGroup", "ipAllowed", teamId)
            .some(row => String(row.changeReason || "") === "Spec own rules [own access, ADMIN member]")
        own.leftAfter.applied == true
    }
})

feature("ending a permission keeps its scheduled successor", {
    when() {
        const grant = {userGroupId: sealedGroupId, userPermissionId: viewPermission}
        const entity = "moqui.security.UserGroupPermission"
        const next = ec.user.timestampMillis(ec.user.nowTimestamp) + 86400000
        signedInAgo()
        ec.artifactExecution.disableAuthz()
        try {
            make(entity, {...grant, fromDate: 0, thruDate: next})
            make(entity, {...grant, fromDate: next})
        } finally {
            ec.artifactExecution.enableAuthz()
        }
        const request = {userGroupId: sealedGroupId, grantList: [{action: "end", userPermissionId: viewPermission}]}
        const preview = invoke(S + "preview#Grants", request)
        const ended = invoke(S + "apply#Grants", {...request, expectedRevision: preview.revision})
        const again = invoke(S + "preview#Grants", request)
        const periods = rows(entity, grant)
        const successor = periods.find(row => row.thruDate == null)
        const add = {userGroupId: sealedGroupId, grantList: [{action: "add", userPermissionId: viewPermission}]}
        const gap = invoke(S + "preview#Grants", add)
        const restored = invoke(S + "apply#Grants", {...add, expectedRevision: gap.revision})
        const laterEnd = invoke(S + "preview#Grants", {
            userGroupId: sealedGroupId,
            grantList: [{action: "end", userPermissionId: viewPermission, thruDate: next + 86400000}]
        })
        const after = rows(entity, grant)
        return {ended, again, periods, successor, gap, restored, laterEnd, next, after}
    },
    then({ended, again, periods, successor, gap, restored, laterEnd, next, after}) {
        ended.applied == true && ended.ended == 1
        again.changeList[0].noChange == true
        periods.length == 2
        periods.filter(row => row.thruDate == null).length == 1
        gap.changeList[0].thruDate == next
        restored.applied == true && restored.added == 1
        laterEnd.changeList[0].noChange == true
        after.length == 3
        after.some(row => row.userGroupPermissionId === successor.userGroupPermissionId && row.thruDate == null)
        after.some(row => row.thruDate != null && ec.user.timestampMillis(row.thruDate) === next)
    }
})

feature("a membership proposal fills only the time before a scheduled return", {
    when() {
        const fromDate = ec.user.timestampMillis(ec.user.nowTimestamp) + 86400000
        const next = fromDate + 86400000
        const key = {userGroupId: bundleId, userId: targetId}
        const proposal = {userId: targetId, bundleGroupIdList: [bundleId], fromDate}
        return as(adminUser, () => {
            const future = invoke(S + "store#Membership", {...key, fromDate: next})
            const grant = invoke(S + "apply#GrantProposal", proposal)
            const repeat = invoke(S + "apply#GrantProposal", proposal)
            const periods = rows("moqui.security.UserGroupMember", key)
            return {future, grant, repeat, periods, fromDate, next}
        })
    },
    then({future, grant, repeat, periods, fromDate, next}) {
        future.applied == true && grant.applied == true && repeat.applied == true
        grant.addedGroupIds.length == 1 && repeat.addedGroupIds.length == 0
        periods.some(row => row.userGroupMemberId == future.userGroupMemberId && !row.thruDate)
        periods.some(row => ec.user.timestampMillis(row.fromDate) == fromDate && ec.user.timestampMillis(row.thruDate) == next)
    }
})

feature("disabled authorization cannot transfer a protected binding or change its meaning", {
    when() {
        const security = "moqui.security."
        const userGroupId = unregisteredId
        const entityFilterSetId = "SPEC_ACC_ACTIVE"
        const artifactAuthzId = "SPEC_ACC_GLOBAL"
        const artifactGroupId = appGroupId
        const member = {artifactGroupId, artifactName: "SpecRoot", artifactTypeEnumId: "AT_XML_SCREEN"}
        const binding = {artifactAuthzId, userGroupId, artifactGroupId, authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_ALL"}
        const filter = {artifactAuthzId, entityFilterSetId}
        const entityFilterId = "SPEC_ACC_RULE"
        const policy = (type, fields) => make(security + type, fields)
        const get = (type, fields) => find(security + type, fields).one()
        return as("john.doe", () => {
            ec.artifactExecution.disableAuthz()
            policy("EntityFilterSet", {entityFilterSetId, organizationScope: "Active"})
            policy("EntityFilter", {entityFilterId, entityFilterSetId, entityName: security + "UserAccount", filterMap: "({userId:'A'})"})
            policy("ArtifactGroupMember", member)
            policy("ArtifactAuthz", binding)
            policy("ArtifactAuthzFilter", filter)
            const refused = []
            try {
                as(adminUser, () => {
                    ec.artifactExecution.disableAuthz()
                    // A protected binding in one group must neither disappear nor seal the other in a batch.
                    const guard = ec.resource.script("component://framework/service/org/moqui/admin/GrantGuard.js")
                    const allowed = guard.grantableGroups([userGroupId, bundleId])
                    assert.ok(!allowed.has(userGroupId))
                    assert.ok(allowed.has(bundleId))
                    const attempts = [
                        () => policy("UserGroupMember", {userId: adminId, userGroupId, fromDate: 0}),
                        () => policy("UserGroupMember", {userId: targetId, userGroupId, fromDate: 0}),
                        () => policy("ArtifactAuthz", {...binding, artifactAuthzId: "SPEC_ACC_BAD", userGroupId: "SPEC_ACC_ADMINS"}),
                        () => get("ArtifactAuthz", {artifactAuthzId}).set("userGroupId", "SPEC_ACC_ADMINS").update(),
                        () => get("ArtifactAuthzFilter", filter).delete(),
                        () => get("EntityFilterSet", {entityFilterSetId}).set("organizationScope", "Member").update(),
                        () => get("EntityFilter", {entityFilterId}).set("entityName", security + "UserGroup").update(),
                        () => get("ArtifactGroupMember", member).delete()
                    ]
                    for (const attempt of attempts) {
                        try {
                            attempt()
                            refused.push(false)
                        } catch (error) {
                            refused.push(String(error).includes("Protected authorization change"))
                            ec.message.clearErrors()
                        }
                    }
                })
            } finally {
                ec.artifactExecution.disableAuthz()
                get("ArtifactAuthzFilter", filter).delete()
                get("ArtifactAuthz", {artifactAuthzId}).delete()
                get("ArtifactGroupMember", member).delete()
                get("EntityFilter", {entityFilterId}).delete()
                get("EntityFilterSet", {entityFilterSetId}).delete()
            }
            return {refused}
        })
    },
    then({refused}) {
        refused == [true, true, true, true, true, true, true, true]
    }
})

feature("a registered active-only grant requires matching current authority, including through a custom group", {
    when() {
        const sec = "moqui.security."
        const artifactGroupId = "SPEC_ACC_COPY"
        const active = "SPEC_ACC_COPY_ACTIVE"
        const member = "SPEC_ACC_COPY_MEMBER"
        const custom = "SPEC_ACC_COPY_HOLDER"
        const target = "SPEC_ACC_COPY_TARGET"
        const request = {userGroupId: target, grantList: [{action: "add", artifactGroupId, bundleGroupId: bundleId}]}
        const form = {artifactGroupId, authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_ALL"}
        const registration = {userGroupId: bundleId, artifactGroupId}
        const held = {artifactAuthzId: "SPEC_ACC_COPY_AUTHZ"}
        const grant = (change = request) => as(adminUser, () => {
            const preview = invoke(S + "preview#Grants", change)
            return invoke(S + "apply#Grants", {...change, expectedRevision: preview.revision})
        })
        return as("john.doe", () => {
            ec.artifactExecution.disableAuthz()
            try {
                for (const userGroupId of [custom, target]) make(sec + "UserGroup", {userGroupId, groupTypeEnumId: "UgtCustomTeam"})
                make(sec + "UserGroupMember", {userGroupId: custom, userId: adminId, fromDate: 0})
                make(sec + "ArtifactGroup", {artifactGroupId, authorizationArea: "SPEC"})
                make(sec + "ArtifactGroupMember", {artifactGroupId, artifactTypeEnumId: "AT_XML_SCREEN", artifactName: "SpecCopyRoot"})
                make(sec + "EntityFilterSet", {entityFilterSetId: active, organizationScope: "Active"})
                make(sec + "EntityFilterSet", {entityFilterSetId: member, organizationScope: "Member"})
                make(sec + "CapabilityBundleArtifact", {...registration, ...form})
                make(sec + "CapabilityBundleArtifactFilter", {...registration, entityFilterSetId: active})
                const revoked = grant()
                ec.artifactExecution.disableAuthz()
                make(sec + "ArtifactAuthz", {...form, ...held, userGroupId: custom, authzActionEnumId: "AUTHZA_VIEW"})
                make(sec + "ArtifactAuthzFilter", {...held, entityFilterSetId: active})
                const readOnly = grant()
                ec.artifactExecution.disableAuthz()
                find(sec + "ArtifactAuthz", held).one().set("authzActionEnumId", "AUTHZA_ALL").update()
                make(sec + "ArtifactAuthzFilter", {...held, entityFilterSetId: member, applyCond: "true"})
                const narrowed = grant()
                ec.artifactExecution.disableAuthz()
                find(sec + "ArtifactAuthzFilter", {...held, entityFilterSetId: member}).deleteAll()
                const deny = {artifactAuthzId: "SPEC_ACC_DENY"}
                make(sec + "ArtifactAuthz", {...form, ...deny, userGroupId: "SPEC_ACC_ADMINS", authzTypeEnumId: "AUTHZT_DENY", authzActionEnumId: "AUTHZA_VIEW"})
                const denied = grant()
                ec.artifactExecution.disableAuthz()
                find(sec + "ArtifactAuthz", deny).deleteAll()
                // Narrow the registration to member access. Taking its active rule alone would
                // turn the target's existing binding into every-organization access.
                const existing = {artifactAuthzId: "SPEC_ACC_EXISTING"}
                make(sec + "ArtifactAuthz", {...form, ...existing, userGroupId: target})
                make(sec + "CapabilityBundleArtifactFilter", {...registration, entityFilterSetId: member})
                make(sec + "ArtifactAuthzFilter", {...held, entityFilterSetId: member})
                const scoped = grant({userGroupId: target, grantList: [{action: "add", artifactGroupId,
                    bundleGroupId: bundleId, entityFilterSetId: active}]})
                ec.artifactExecution.disableAuthz()
                find(sec + "ArtifactAuthzFilter", {...held, entityFilterSetId: member}).deleteAll()
                find(sec + "CapabilityBundleArtifactFilter", {...registration, entityFilterSetId: member}).deleteAll()
                find(sec + "ArtifactAuthz", existing).deleteAll()
                const applied = grant()
                const copied = rows(sec + "ArtifactAuthz", {artifactGroupId, userGroupId: target})
                const filters = copied.flatMap(row => rows(sec + "ArtifactAuthzFilter", {artifactAuthzId: row.artifactAuthzId}))
                return {revoked, readOnly, narrowed, denied, scoped, applied, filters, active}
            } finally {
                ec.artifactExecution.disableAuthz()
                for (const row of rows(sec + "ArtifactAuthz", {artifactGroupId}))
                    find(sec + "ArtifactAuthzFilter", {artifactAuthzId: row.artifactAuthzId}).deleteAll()
                find(sec + "ArtifactAuthz", {artifactGroupId}).deleteAll()
                find(sec + "CapabilityBundleArtifactFilter", registration).deleteAll()
                find(sec + "CapabilityBundleArtifact", registration).deleteAll()
                find(sec + "ArtifactGroupMember", {artifactGroupId}).deleteAll()
                find(sec + "ArtifactGroup", {artifactGroupId}).deleteAll()
                for (const entityFilterSetId of [member, active]) find(sec + "EntityFilterSet", {entityFilterSetId}).deleteAll()
                find(sec + "UserGroupMember", {userGroupId: custom}).deleteAll()
                for (const userGroupId of [target, custom]) find(sec + "UserGroup", {userGroupId}).deleteAll()
            }
        })
    },
    then({revoked, readOnly, narrowed, denied, scoped, applied, filters, active}) {
        revoked.reasonCode == "UNREGISTERED_GRANT"
        readOnly.reasonCode == "UNREGISTERED_GRANT"
        narrowed.reasonCode == "UNREGISTERED_GRANT"
        denied.reasonCode == "UNREGISTERED_GRANT"
        scoped.reasonCode == "SEALED_GRANT"
        applied.applied == true
        filters.length == 1 && filters[0].entityFilterSetId == active
    }
})
