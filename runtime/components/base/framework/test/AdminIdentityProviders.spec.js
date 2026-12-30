// Sign-in providers and sign-in policy, org.moqui.admin.ConfigurationServices and AccessServices (mr-boss plan/impl-admin.md
// P10; design-admin §6 SignInPolicy, IdentityProviders, IdentityProviderDetail, §8.1): a role mapping never gives a
// privileged group or a sealed grant, whoever asks, and only a group the actor may assign; a change of an endpoint clears the
// stored secret and leaves the provider disabled until a test passes and an access administrator enables it; a secret is
// never returned; the parts are held apart by permission; the sign-in policy the server runs with is read only, and a
// group's sign-in rules are previewed before they are saved. The sign-in's own bounds (an existing account linked only by a
// verified email, no privileged group given or ended) are cargo's (service::sso tests).
// Run: ./moq test framework --spec AdminIdentityProviders
const C = "org.moqui.admin.ConfigurationServices."
const A = "org.moqui.admin.AccessServices."
const FLOW = "moqui.security.sso.AuthFlow"
const OAUTH = "moqui.security.sso.OauthFlow"
const ROLE_MAP = "moqui.security.sso.AuthFlowRoleMap"
const flowId = "SPEC_IDP_FLOW"
const liveFlowId = "SPEC_IDP_LIVE"
const innerFlowId = "SPEC_IDP_INNER"
const privateFlowId = "SPEC_IDP_PRIVATE"
const openIdFlowId = "SPEC_IDP_OPENID"
const users = {config: "SPEC_IDP_CONFIG", access: "SPEC_IDP_ACCESS", none: "SPEC_IDP_NONE", linked: "SPEC_IDP_LINKED",
    member: "SPEC_IDP_MEMBER"}
const groups = {
    config: "SPEC_IDP_CONFIGS",
    access: "SPEC_IDP_ACCESSES",
    staff: "SPEC_IDP_STAFF",
    sealed: "SPEC_IDP_SEALED",
    plain: "SPEC_IDP_PLAIN",
    sensitive: "SPEC_IDP_SENSITIVE",
    assigned: "SPEC_IDP_ASSIGNED"
}
const secret = "spec-idp-secret-9f3k"
// the administrators' password, for the recent sign-in a change of who signs in asks (SEC-ADM-87)
const password = "Spec-idp-admin-5!"

const find = (entityName, conditions = {}) => ec.entity.find(entityName).condition(conditions).disableAuthz()
const one = (entityName, conditions) => find(entityName, conditions).one()
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
// signed in as userId by an internal login: a session with no recent sign-in; with `recent`, one that confirmed who it
// is by its password (a password user only), as a change of who signs in through a provider asks (SEC-ADM-87)
function as(userId, action, recent = false) {
    ec.user.internalLoginUser(userId.toLowerCase().replace(/_/g, "."))
    if (recent && (userId === users.config || userId === users.access)) {
        ec.service.sync().name("org.moqui.sso.RecentAuthServices.reauthenticate#User").parameters({password}).disableAuthz().call()
        ec.message.clearErrors()
    }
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
const provider = authFlowId => invoke(C + "find#IdentityProviders", {authFlowId}).provider
const audit = (entityName, fieldName, authFlowId) =>
    Array.from(
        find("moqui.entity.EntityAuditLog", {
            changedEntityName: entityName,
            changedFieldName: fieldName,
            pkPrimaryValue: authFlowId
        }).list()
    )

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const [key, userId] of Object.entries(users))
            make("moqui.security.UserAccount", {
                userId,
                username: userId.toLowerCase().replace(/_/g, "."),
                userFullName: "Spec provider " + key,
                externalUserId: ["linked", "member"].includes(key) ? "spec-sub-" + key : null,
                currentPassword: key === "config" || key === "access" ? ec.user.hashPassword(password) : null,
                passwordHashType: key === "config" || key === "access" ? "argon2" : null
            })
        for (const [key, userGroupId] of Object.entries(groups))
            make("moqui.security.UserGroup", {userGroupId, description: "Spec provider " + key})
        const grant = (userGroupId, permissions) =>
            permissions.forEach(userPermissionId =>
                make("moqui.security.UserGroupPermission", {userGroupId, userPermissionId, fromDate: 0})
            )
        grant(groups.config, ["ADMIN_CONNECTION_VIEW", "ADMIN_CONNECTION_MANAGE", "ADMIN_SETTINGS_VIEW"])
        grant(groups.access, ["ADMIN_ACCESS_VIEW", "ADMIN_ACCESS_MANAGE"])
        grant(groups.sealed, ["ADMIN_PASSWORD"])
        make("moqui.security.UserGroupMember", {userGroupId: groups.config, userId: users.config, fromDate: 0})
        make("moqui.security.UserGroupMember", {userGroupId: groups.access, userId: users.access, fromDate: 0})
        // an instance administrator who signs in through a provider only: no password
        make("moqui.security.UserGroupMember", {userGroupId: "ADMIN", userId: users.linked, fromDate: 0})
        // a bundle that only the holders of a permission assign
        make("moqui.security.CapabilityBundle", {userGroupId: groups.assigned, appName: "Spec", description: "Spec provider bundle",
            delegablePermissionId: "SPEC_IDP_PAYROLL"})
        make("moqui.security.UserGroupMember", {userGroupId: groups.plain, userId: users.member, fromDate: 0})
        for (const userGroupId of [groups.staff, groups.sealed, groups.sensitive])
            make("moqui.security.CapabilityBundle", {userGroupId, appName: "Spec", description: "Spec provider bundle"})
        // a bundle with a sensitive capability (SEC-ADM-90): only a member of ADMIN maps a sign-in role to it
        make("moqui.security.CapabilityBundlePermission", {userGroupId: groups.sensitive, userPermissionId: "SPEC_IDP_PAYROLL",
            capabilityKindEnumId: "CpkSensitive"})
        // a provider that is live, as if tested and enabled: its secret set and its test mark of another configuration
        make(FLOW, {authFlowId: liveFlowId, authFlowTypeEnumId: "AftOauth", description: "Spec live provider", disabled: "N"})
        make(OAUTH, {
            authFlowId: liveFlowId,
            clientTypeEnumId: "OctOauth20",
            clientId: "spec-client",
            secret,
            authorizeUrl: "https://idp.example.com/authorize",
            tokenUrl: "https://idp.example.com/token",
            userInfoUrl: "https://idp.example.com/userinfo"
        })
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        ec.artifactExecution.disableAuthz()
        const flowIds = [flowId, liveFlowId, innerFlowId, privateFlowId, openIdFlowId]
        for (const entityName of [ROLE_MAP, "moqui.security.sso.AuthFlowFieldMap", OAUTH, "moqui.security.sso.OidcFlow", FLOW])
            ec.entity.find(entityName).condition("authFlowId", "in", flowIds).deleteAll()
        const groupIds = Object.values(groups)
        const userIds = Object.values(users)
        ec.entity.find("moqui.security.CapabilityBundlePermission").condition("userGroupId", "in", groupIds).deleteAll()
        ec.entity.find("moqui.security.CapabilityBundle").condition("userGroupId", "in", groupIds).deleteAll()
        ec.entity.find("moqui.security.UserGroupPermission").condition("userGroupId", "in", groupIds).deleteAll()
        ec.entity.find("moqui.security.UserGroupMember").condition("userId", "in", userIds).deleteAll()
        ec.entity.find("moqui.security.UserGroup").condition("userGroupId", "in", groupIds).deleteAll()
        ec.entity.find("moqui.security.UserAccount").condition("userId", "in", userIds).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("a role mapping gives only a registered bundle the actor may assign, never a privileged group or a sealed grant", {
    when() {
        const created = as(users.config, () =>
            invoke(C + "store#IdentityProvider", {
                authFlowId: flowId,
                authFlowTypeEnumId: "AftOauth",
                description: "Spec provider",
                clientTypeEnumId: "OctOauth20",
                clientId: "spec-client",
                secret,
                authorizeUrl: "https://idp.example.com/authorize",
                tokenUrl: "https://idp.example.com/token",
                fieldMapList: [{srcFieldName: "name", dstFieldName: "userFullName"}]
            })
        )
        const mapAs = (userId, roleMapList, extra = {}) =>
            as(
                userId,
                () =>
                    invoke(
                        C + "store#IdentityProvider",
                        Object.assign({authFlowId: flowId, expectedRevision: provider(flowId).revision, roleMapList}, extra)
                    ),
                true
            )
        const out = {
            created,
            saml: as(users.config, () =>
                invoke(C + "store#IdentityProvider", {authFlowTypeEnumId: "AftSaml", description: "Spec SAML"})
            ),
            expression: as(users.config, () =>
                invoke(C + "store#IdentityProvider", {
                    authFlowId: flowId,
                    expectedRevision: created.revision,
                    fieldMapList: [{srcFieldName: "ec.user.loginUser('x')", dstFieldName: "userFullName"}]
                })
            ),
            privileged: mapAs(users.access, [{roleName: "admins", userGroupId: "ADMIN"}]),
            // john.doe is an ADMIN member and holds every sealed permission: still never by a sign-in
            privilegedByMember: (() => {
                ec.artifactExecution.enableAuthz()
                try {
                    return invoke(C + "store#IdentityProvider", {
                        authFlowId: flowId,
                        expectedRevision: provider(flowId).revision,
                        roleMapList: [{roleName: "admins", userGroupId: "ADMIN"}]
                    })
                } finally {
                    ec.artifactExecution.disableAuthz()
                }
            })(),
            sealed: mapAs(users.access, [{roleName: "resetters", userGroupId: groups.sealed}]),
            sensitive: mapAs(users.access, [{roleName: "payroll", userGroupId: groups.sensitive}]),
            unregistered: mapAs(users.access, [{roleName: "plain", userGroupId: groups.plain}]),
            defaultGroup: mapAs(users.access, undefined, {defaultUserGroupId: "ADMIN"}),
            byConfigure: mapAs(users.config, [{roleName: "staff", userGroupId: groups.staff}]),
            rowsAfterRefusals: find(ROLE_MAP, {authFlowId: flowId}).count()
        }
        out.mapped = mapAs(users.access, [{roleName: "staff", userGroupId: groups.staff}], {
            accountLinkEnumId: "AflVerifiedEmail"
        })
        out.detail = as(users.access, () => provider(flowId))
        out.removed = mapAs(users.access, [])
        out.auditRemoved = audit(ROLE_MAP, "userGroupId", flowId).some(
            row => row.oldValueText === groups.staff && !row.newValueText
        )
        return out
    },
    then(out) {
        out.created.applied == true
        out.created.enabled == false
        out.saml.reasonCode == "UNSUPPORTED_TYPE"
        out.expression.error.includes("A claim is a name")
        out.privileged.reasonCode == "PRIVILEGED_GROUP"
        out.privilegedByMember.reasonCode == "PRIVILEGED_GROUP"
        out.sealed.reasonCode == "SEALED_PERMISSION"
        out.sensitive.reasonCode == "SENSITIVE_BUNDLE"
        out.unregistered.reasonCode == "UNREGISTERED_BUNDLE"
        out.defaultGroup.reasonCode == "PRIVILEGED_GROUP"
        out.byConfigure.error.includes("ADMIN_ACCESS_MANAGE is required")
        out.rowsAfterRefusals == 0
        out.mapped.applied == true
        out.detail.roleMapList.length == 1
        out.detail.roleMapList[0].allowed == true
        out.detail.accountLinkEnumId == "AflVerifiedEmail"
        out.detail.fieldMapList[0].dstFieldName == "userFullName"
        out.removed.applied == true
        out.auditRemoved == true
    }
})

feature(
    "a changed endpoint clears the stored secret and leaves the provider disabled until a test passes and it is enabled again",
    {
        when() {
            const store = (userId, parameters) =>
                as(
                    userId,
                    () =>
                        invoke(
                            C + "store#IdentityProvider",
                            Object.assign({authFlowId: liveFlowId, expectedRevision: provider(liveFlowId).revision}, parameters)
                        ),
                    true
                )
            const out = {before: as(users.config, () => invoke(C + "find#IdentityProviders", {authFlowId: liveFlowId}))}
            out.stale = as(users.config, () =>
                invoke(C + "store#IdentityProvider", {authFlowId: liveFlowId, expectedRevision: "stale", scope: "openid"})
            )
            // a field no secret depends on leaves the provider as it is; the scope asks for a recent sign-in
            out.scopeStale = as(users.config, () =>
                invoke(C + "store#IdentityProvider", {
                    authFlowId: liveFlowId,
                    expectedRevision: provider(liveFlowId).revision,
                    scope: "openid profile"
                })
            )
            out.scope = store(users.config, {scope: "openid profile"})
            // the token endpoint moves and the secret is not entered again
            out.moved = store(users.config, {tokenUrl: "https://elsewhere.example.net/token"})
            out.flowAfter = one(FLOW, {authFlowId: liveFlowId})
            out.secretAfter = one(OAUTH, {authFlowId: liveFlowId}).secret
            out.secretAudit = audit(OAUTH, "secret", liveFlowId).map(row => row.newValueText)
            out.tokenAudit = audit(OAUTH, "tokenUrl", liveFlowId).some(
                row => row.newValueText === "https://elsewhere.example.net/token"
            )
            out.enableUntested = store(users.access, {enabled: true})
            out.enableByConfigure = store(users.config, {enabled: true})
            // the secret entered again with the endpoint: kept, and still disabled until tested
            out.reentered = store(users.config, {tokenUrl: "https://idp.example.com/token", secret})
            out.secretKept = one(OAUTH, {authFlowId: liveFlowId}).secret === secret
            out.plainHttp = store(users.config, {tokenUrl: "http://idp.example.com/token"})
            out.tested = as(users.config, () =>
                invoke(C + "test#IdentityProvider", {authFlowId: liveFlowId, testRoles: "staff, other"})
            )
            // a linked account in ADMIN signs in by a provider: only an instance administrator enables one
            out.enableBeyond = store(users.access, {enabled: true})
            // named on another provider it is not this one's to sign in (review: a provider's id is linked with its
            // provider), so the access administrator enables this one; the account names none again for what follows
            const linkTo = externalAuthFlowId => {
                const row = ec.entity.makeValue("moqui.security.UserAccount")
                row.setFields({userId: users.linked, externalAuthFlowId}, true, null, null)
                row.update()
            }
            linkTo(flowId)
            // an account that signs in by it is in a group the access administrator could not assign, then in an ordinary one alone
            make("moqui.security.UserGroupMember", {userGroupId: groups.assigned, userId: users.member, fromDate: 0})
            out.enableAssigned = store(users.access, {enabled: true})
            find("moqui.security.UserGroupMember", {userGroupId: groups.assigned}).deleteAll()
            out.enableOthers = store(users.access, {enabled: true})
            out.pathOthers = invoke("org.moqui.admin.IdentityServices.check#AdministrationPath", {proposed: {}})
            linkTo(null)
            ec.artifactExecution.enableAuthz()
            try {
                ec.service.sync().name("org.moqui.sso.RecentAuthServices.reauthenticate#User")
                    .parameters({password: "moqui"}).disableAuthz().call()
                ec.message.clearErrors()
                out.enabled = invoke(C + "store#IdentityProvider", {
                    authFlowId: liveFlowId,
                    expectedRevision: provider(liveFlowId).revision,
                    enabled: true
                })
                // the linked administrator has no password: with every provider disabled it is a path no more
                out.path = invoke("org.moqui.admin.IdentityServices.check#AdministrationPath", {
                    proposed: {disabledFlowIds: [liveFlowId]}
                })
            } finally {
                ec.artifactExecution.disableAuthz()
            }
            // a provider that may not use the private network: its test sends nothing to an internal address
            ec.artifactExecution.disableAuthz()
            make(FLOW, {
                authFlowId: innerFlowId,
                authFlowTypeEnumId: "AftOidc",
                description: "Spec inner",
                disabled: "Y",
                allowPrivateNetwork: "N"
            })
            make("moqui.security.sso.OidcFlow", {
                authFlowId: innerFlowId,
                clientTypeEnumId: "OctOther",
                clientId: "spec-client",
                discoveryUri: "https://10.1.2.3/.well-known/openid-configuration"
            })
            out.inner = as(users.config, () => invoke(C + "test#IdentityProvider", {authFlowId: innerFlowId}))
            out.listed = as(users.config, () => invoke(C + "find#IdentityProviders", {}))
            out.none = as(users.none, () => invoke(C + "find#IdentityProviders", {}))
            out.answers = JSON.stringify([out.before, out.moved, out.reentered, out.tested, out.enabled, out.listed])
            return out
        },
        then(out) {
            out.before.provider.enabled == true
            out.before.provider.configuration.secretSet == true
            out.before.provider.configuration.secret === undefined
            out.stale.reasonCode == "STALE_REVISION"
            out.scopeStale.reasonCode == "reauthRequired"
            out.scope.applied == true
            out.scope.enabled == true
            out.moved.applied == true
            out.moved.secretCleared == true
            out.moved.enabled == false
            out.moved.testRequired == true
            out.flowAfter.disabled == "Y"
            !out.secretAfter
            out.secretAudit.some(text => text.includes("cleared"))
            out.tokenAudit == true
            out.enableUntested.reasonCode == "TEST_REQUIRED"
            out.enableByConfigure.error.includes("ADMIN_ACCESS_MANAGE is required")
            out.reentered.applied == true
            out.reentered.secretCleared == false
            out.reentered.enabled == false
            out.secretKept == true
            out.plainHttp.error.includes("must be https")
            out.tested.passed == true
            out.tested.callbackUrl.endsWith("/sso/callback/" + liveFlowId)
            out.tested.grantPreview.length == 2
            out.tested.enabled == false
            out.enableBeyond.reasonCode == "HELD_BEYOND"
            out.enableAssigned.reasonCode == "HELD_BEYOND" && out.enableAssigned.reason.startsWith("1 account ")
            out.enableOthers.applied == true
            // the administrator named on a disabled provider is no path, though another provider is enabled
            out.pathOthers.pathsBefore == out.path.pathsBefore - 1
            out.enabled.applied == true
            out.enabled.enabled == true
            out.path.pathsAfter == out.path.pathsBefore - 1
            out.inner.passed == false
            out.inner.checkList.some(row => row.check === "Provider" && row.text.includes("internal address"))
            out.listed.providerList.find(row => row.authFlowId === liveFlowId).readiness == "enabled"
            out.none.error.includes("ADMIN_CONNECTION_VIEW")
            !out.answers.includes(secret)
        }
    }
)

// SEC-ADM-87: what decides who signs in through a provider (its endpoint, its secret, its mappings, enabling it) changes
// only after a recent sign-in; its name does not ask. SEC-ADM-84: on a production instance a repointed provider loses the
// private network an instance administrator allowed the old address.
feature("a provider's sign-in parts change only after a recent sign-in, and a repointed one loses the private network", {
    when() {
        ec.artifactExecution.disableAuthz()
        make(FLOW, {authFlowId: privateFlowId, authFlowTypeEnumId: "AftOauth", description: "Spec private", disabled: "Y",
            allowPrivateNetwork: "Y"})
        make(OAUTH, {authFlowId: privateFlowId, clientTypeEnumId: "OctOauth20", clientId: "spec-client",
            authorizeUrl: "https://idp.example.com/authorize", tokenUrl: "https://idp.example.com/token",
            userInfoUrl: "https://idp.example.com/userinfo"})
        ec.artifactExecution.enableAuthz()
        const store = (parameters, recent) =>
            as(users.config, () => invoke(C + "store#IdentityProvider",
                Object.assign({authFlowId: privateFlowId, expectedRevision: provider(privateFlowId).revision}, parameters)), recent)
        const out = {}
        out.named = store({description: "Spec private renamed"}, false)
        out.stale = store({tokenUrl: "https://inner.example.net/token"}, false)
        out.staleSecret = store({secret}, false)
        out.privateBefore = one(FLOW, {authFlowId: privateFlowId}).allowPrivateNetwork
        out.moved = withConf("instance@purpose", "production", () => store({tokenUrl: "https://inner.example.net/token"}, true))
        out.privateAfter = one(FLOW, {authFlowId: privateFlowId}).allowPrivateNetwork
        // SEC-WEB-84: whether the provider's round trip confirms a sign-in is shown and set here, after a recent sign-in
        out.promptsStale = store({reauthPrompts: "Y"}, false)
        out.prompts = store({reauthPrompts: "Y"}, true)
        out.promptsRow = one(OAUTH, {authFlowId: privateFlowId}).reauthPrompts
        out.promptsShown = as(users.config, () => provider(privateFlowId)).configuration.reauthPrompts
        return out
    },
    then(out) {
        out.promptsStale.reasonCode == "reauthRequired"
        out.prompts.applied == true
        out.promptsRow == "Y"
        out.promptsShown == true
        out.named.applied == true
        out.stale.reasonCode == "reauthRequired"
        out.staleSecret.reasonCode == "reauthRequired"
        out.privateBefore == "Y"
        out.moved.applied == true
        out.privateAfter == "N"
    }
})

// ASVS 6.8.4: how strong and how recent the sign-in at an OpenID provider must be, which crates/moqui-core/src/service/sso.rs
// check_assurance holds an ID token to
feature("what an enabled OpenID provider must say of a sign-in is set by an access administrator after a recent sign-in, the provider left as it is", {
    when() {
        ec.artifactExecution.disableAuthz()
        make(FLOW, {authFlowId: openIdFlowId, authFlowTypeEnumId: "AftOidc", description: "Spec OpenID", disabled: "N"})
        make("moqui.security.sso.OidcFlow", {authFlowId: openIdFlowId, clientTypeEnumId: "OctOther", clientId: "spec-client",
            discoveryUri: "https://idp.example.com/.well-known/openid-configuration"})
        ec.artifactExecution.enableAuthz()
        const store = (parameters, recent, userId = users.access) =>
            as(userId, () => invoke(C + "store#IdentityProvider",
                Object.assign({authFlowId: openIdFlowId, expectedRevision: provider(openIdFlowId).revision}, parameters)), recent)
        const required = {requiredAcr: "urn:example:gold", requiredAmr: "mfa hwk", maxSignInMinutes: "30"}
        const out = {
            stale: store(required, false),
            none: store({maxSignInMinutes: "0"}, true),
            // SEC-ADM-213: an enabled provider's is the access administrator's, as its default group is
            byConfigure: store(required, true, users.config),
            stored: store(required, true),
            shown: as(users.config, () => provider(openIdFlowId)).configuration,
            changesEnabled: as(users.access, () => provider(openIdFlowId)).assuranceChangeList
        }
        // a disabled provider's is the connection administrator's: the access administrator who enables it is told of it
        out.disabled = store({enabled: false}, true, users.config)
        out.changesDisabled = as(users.access, () => provider(openIdFlowId)).assuranceChangeList
        out.loosened = store({requiredAcr: "", maxSignInMinutes: "600"}, true, users.config)
        out.told = as(users.access, () => provider(openIdFlowId))
        // as it was again: nothing to tell of it
        out.back = store({requiredAcr: "urn:example:gold"}, true, users.config)
        out.toldBack = as(users.access, () => provider(openIdFlowId)).assuranceChangeList
        return out
    },
    then({stale, none, byConfigure, stored, shown, changesEnabled, disabled, changesDisabled, loosened, told, back, toldBack}) {
        byConfigure.error.includes("ADMIN_ACCESS_MANAGE is required")
        stale.reasonCode == "reauthRequired"
        none.error.includes("whole number of minutes")
        stored.applied == true
        stored.enabled == true
        shown.requiredAcr == "urn:example:gold"
        shown.requiredAmr == "mfa hwk"
        shown.maxSignInMinutes == "30"
        changesEnabled.length == 0 && changesDisabled.length == 0
        disabled.applied == true && loosened.applied == true && back.applied == true
        told.enabled == false && told.configuration.requiredAcr == "" && told.configuration.maxSignInMinutes == "600"
        told.assuranceChangeList.map(row => row.field + "=" + row.before).join() == "requiredAcr=urn:example:gold,maxSignInMinutes=30"
        toldBack.map(row => row.field).join() == "maxSignInMinutes"
    }
})

feature("the sign-in policy the server runs with is read only, and a group's sign-in rules are previewed before they are saved", {
    when() {
        const policy = userId => as(userId, () => invoke(C + "get#EffectiveSettings", {settingGroup: "Sign-in policy"}))
        const out = {
            config: policy(users.config),
            access: policy(users.access),
            accessAll: as(users.access, () => invoke(C + "get#EffectiveSettings", {})),
            none: policy(users.none),
            change: (() => {
                ec.artifactExecution.enableAuthz()
                try {
                    return invoke(C + "store#InstancePreference", {
                        settingKey: "signin.minLength",
                        value: "4",
                        expectedRevision: ""
                    })
                } finally {
                    ec.artifactExecution.disableAuthz()
                }
            })()
        }
        // the access administrators' own group: its one member has no factor
        out.preview = as(users.access, () =>
            invoke(A + "preview#GroupSignInRules", {userGroupId: groups.staff, requireAuthcFactor: "Y"})
        )
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserGroupMember", {userGroupId: groups.staff, userId: users.none, fromDate: 0})
        out.previewMember = as(users.access, () =>
            invoke(A + "preview#GroupSignInRules", {userGroupId: groups.staff, requireAuthcFactor: "Y", ipAllowed: "10.0.0.*"})
        )
        const memberEmail = value =>
            ec.service.sync().name("update#moqui.security.UserAccount").parameters({userId: users.none, emailAddress: value}).call()
        memberEmail("sign-in-rules@example.invalid")
        out.previewMailed = as(users.access, () =>
            invoke(A + "preview#GroupSignInRules", {userGroupId: groups.staff, requireAuthcFactor: "Y"})
        )
        ec.artifactExecution.disableAuthz()
        memberEmail(null)
        out.previewBad = as(users.access, () =>
            invoke(A + "preview#GroupSignInRules", {userGroupId: groups.staff, ipAllowed: "not an address"})
        )
        out.previewPlain = as(users.access, () =>
            invoke(A + "preview#GroupSignInRules", {userGroupId: groups.plain, requireAuthcFactor: "Y"})
        )
        out.previewNone = as(users.none, () => invoke(A + "preview#GroupSignInRules", {userGroupId: groups.staff}))
        out.stored = one("moqui.security.UserGroup", {userGroupId: groups.staff}).requireAuthcFactor
        return out
    },
    then(out) {
        out.config.settingList.find(row => row.settingKey === "signin.minLength").value == "8"
        out.config.settingList.find(row => row.settingKey === "signin.minLength").source == "default"
        out.config.settingList.find(row => row.settingKey === "signin.minLength").editable == false
        out.config.settingList.find(row => row.settingKey === "signin.sessionMinutes").value == "60"
        out.config.settingList.find(row => row.settingKey === "signin.recoveryWaitHours")?.value == "72"
        out.config.settingList.every(row => !row.masked)
        out.config.settingList.find(row => row.settingKey === "signin.adminResetOnly")?.value == "false"
        out.config.settingList.length == 26
        out.access.settingList.length == 26
        out.accessAll.settingList.every(row => ["Sign-in", "Sign-in policy"].includes(row.settingGroup))
        out.none.error.includes("ADMIN_SETTINGS_VIEW")
        out.change.reasonCode == "NOT_REGISTERED"
        out.preview.allowed == true
        out.preview.memberCount == 0
        out.previewMember.memberCount == 1
        out.previewMember.membersWithoutFactor == 1
        out.previewMember.membersWithNoWay == 1
        out.previewMember.summary.includes("1 of 1 member has neither a confirmed factor nor an email address and could not sign in")
        out.previewMailed.membersWithNoWay == 0
        out.previewMailed.summary.includes("1 of 1 member has no confirmed factor and would sign in with a code sent by email")
        out.previewMember.changed == true
        out.previewBad.reasonCode == "IP_INVALID"
        out.previewPlain.reasonCode == "UNREGISTERED_BUNDLE"
        out.previewNone.error.includes("ADMIN_ACCESS_VIEW")
        out.stored != "Y"
    }
})
