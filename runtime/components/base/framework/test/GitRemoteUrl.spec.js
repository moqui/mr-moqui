// A repository's remoteUrl that is not https (file, ssh, a path: the server's files, its ssh keys) is GIT_REPOSITORY_ADMIN's
// however the row is written (Big-Reviews1 2.2, the GitRepositoryRemoteUrl rule of Git.eecas.xml): a user who may write the
// entity but holds no GIT_REPOSITORY_ADMIN is refused one, a holder and a write with authorization disabled store it and
// its trustedRemoteUrl, which fetch#AllGitRepositories needs (crates/moqui-git, fetch_due), and a value given for
// trustedRemoteUrl is never taken. The rows are written directly, so no fetch runs.
// Run: ./moq test framework --spec GitRemoteUrl
const WRITER = "SPEC_GRU_WRITER"
const HOLDER = "SPEC_GRU_HOLDER"
const REPOS = ["SPEC_GRU_HTTPS", "SPEC_GRU_FILE", "SPEC_GRU_DENIED", "SPEC_GRU_SYS"]
function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const store = (entityName, fields) =>
    sys(() =>
        ec.service
            .sync()
            .name("store#" + entityName)
            .parameters(fields)
            .call()
    )
const repo = id => sys(() => ec.entity.find("moqui.resource.GitRepository").condition("repositoryId", id).one())
// a write as the user signed in, with authorization on: "" or its error
function write(run) {
    try {
        run()
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return error
    } catch (e) {
        ec.message.clearErrors()
        // a refusal is a 403 (Refusals.js denied), never a fault's 500
        lastThrown = {fault: ec.message.isFault(e), kind: e.moquiErrorKind ?? null}
        return String(e.message || e)
    }
}
let lastThrown = null
const create = fields =>
    write(() =>
        ec.entity
            .makeValue("moqui.resource.GitRepository")
            .setAll(Object.assign({repositoryKind: "remote", branch: "main"}, fields))
            .create()
    )
const update = (repositoryId, fields) =>
    write(() => {
        const row = ec.entity.find("moqui.resource.GitRepository").condition("repositoryId", repositoryId).one()
        row.setAll(fields)
        row.update()
    })

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        sys(() => {
            for (const [userId, username] of [
                [WRITER, "spec.gru.writer"],
                [HOLDER, "spec.gru.holder"]
            ])
                if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() === 0)
                    ec.entity
                        .makeValue("moqui.security.UserAccount")
                        .setAll({userId, username, userFullName: username, disabled: "N"})
                        .create()
        })
        // both may write the entity (as the System app's screens let ADMIN); only the holder has GIT_REPOSITORY_ADMIN
        store("moqui.security.UserGroup", {userGroupId: "SPEC_GRU_WRITERS", description: "Spec repository writers"})
        store("moqui.security.UserGroup", {userGroupId: "SPEC_GRU_ADMINS", description: "Spec repository administrators"})
        store("moqui.security.ArtifactGroup", {artifactGroupId: "SPEC_GRU_ART", description: "Spec repository rows"})
        store("moqui.security.ArtifactGroupMember", {
            artifactGroupId: "SPEC_GRU_ART",
            artifactName: "moqui.resource.GitRepository",
            artifactTypeEnumId: "AT_ENTITY",
            nameIsPattern: "N",
            inheritAuthz: "N"
        })
        store("moqui.security.ArtifactAuthz", {
            artifactAuthzId: "SPEC_GRU_AUTHZ",
            userGroupId: "SPEC_GRU_WRITERS",
            artifactGroupId: "SPEC_GRU_ART",
            authzTypeEnumId: "AUTHZT_ALWAYS",
            authzActionEnumId: "AUTHZA_ALL"
        })
        store("moqui.security.UserGroupPermission", {
            userGroupPermissionId: "SPEC_GRU_ADMIN",
            userGroupId: "SPEC_GRU_ADMINS",
            userPermissionId: "GIT_REPOSITORY_ADMIN",
            fromDate: ec.user.nowTimestamp
        })
        for (const [userGroupId, userId] of [
            ["SPEC_GRU_WRITERS", WRITER],
            ["SPEC_GRU_WRITERS", HOLDER],
            ["SPEC_GRU_ADMINS", HOLDER]
        ])
            store("moqui.security.UserGroupMember", {userGroupId, userId, fromDate: ec.user.nowTimestamp})
    },
    cleanupSpec() {
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
        sys(() => {
            ec.entity.find("moqui.resource.GitRepository").condition("repositoryId", "in", REPOS).deleteAll()
            ec.entity.find("moqui.security.ArtifactAuthz").condition("artifactAuthzId", "SPEC_GRU_AUTHZ").deleteAll()
            ec.entity.find("moqui.security.ArtifactGroupMember").condition("artifactGroupId", "SPEC_GRU_ART").deleteAll()
            ec.entity.find("moqui.security.ArtifactGroup").condition("artifactGroupId", "SPEC_GRU_ART").deleteAll()
            ec.entity
                .find("moqui.security.UserGroupMember")
                .condition("userGroupId", "in", ["SPEC_GRU_WRITERS", "SPEC_GRU_ADMINS"])
                .deleteAll()
            ec.entity.find("moqui.security.UserGroupPermission").condition("userGroupId", "SPEC_GRU_ADMINS").deleteAll()
            ec.entity
                .find("moqui.security.UserGroup")
                .condition("userGroupId", "in", ["SPEC_GRU_WRITERS", "SPEC_GRU_ADMINS"])
                .deleteAll()
            ec.entity.find("moqui.security.UserAccount").condition("userId", "in", [WRITER, HOLDER]).deleteAll()
        })
    }
})

feature("a remoteUrl that is not https is stored by a holder of GIT_REPOSITORY_ADMIN or the system, never by another writer", {
    when() {
        const file = "file:///srv/git/spec.git"
        ec.user.internalLoginUser("spec.gru.writer")
        const denied = create({repositoryId: "SPEC_GRU_DENIED", remoteUrl: file})
        const deniedThrown = lastThrown
        // through the entity-auto service, as the System app's screens write: the answer a web request would get
        let deniedStatus
        try {
            ec.service.sync().name("create#moqui.resource.GitRepository")
                .parameters({repositoryId: "SPEC_GRU_DENIED", repositoryKind: "remote", remoteUrl: file}).call()
            deniedStatus = ec.message.errorStatus()
        } catch (e) {
            deniedStatus = "thrown " + ec.message.isFault(e) + " " + (e.moquiErrorKind ?? "") + " " + e.message
        } finally {
            ec.message.clearErrors()
        }
        const https = create({repositoryId: "SPEC_GRU_HTTPS", remoteUrl: "https://git.example.com/x.git", trustedRemoteUrl: file})
        const toSsh = update("SPEC_GRU_HTTPS", {remoteUrl: "git@192.0.2.1:x.git"})
        ec.user.internalLoginUser("spec.gru.holder")
        const byHolder = create({repositoryId: "SPEC_GRU_FILE", remoteUrl: file})
        ec.user.internalLoginUser("spec.gru.writer")
        // the writer edits the holder's row: the URL given again unchanged, a forged mark, then the URL left out
        const sameUrl = update("SPEC_GRU_FILE", {description: "edited", remoteUrl: file, trustedRemoteUrl: "/etc"})
        const afterSame = repo("SPEC_GRU_FILE")
        const other = update("SPEC_GRU_FILE", {remoteUrl: "file:///srv/git/other.git"})
        const described = update("SPEC_GRU_FILE", {description: "again"})
        const bySystem = sys(() => create({repositoryId: "SPEC_GRU_SYS", remoteUrl: "/srv/git/sys.git"}))
        ec.user.internalLoginUser("john.doe")
        return {
            denied,
            deniedThrown,
            deniedStatus,
            https,
            toSsh,
            byHolder,
            sameUrl,
            afterSame,
            other,
            described,
            bySystem,
            file,
            deniedRow: repo("SPEC_GRU_DENIED"),
            httpsRow: repo("SPEC_GRU_HTTPS"),
            fileRow: repo("SPEC_GRU_FILE"),
            sysRow: repo("SPEC_GRU_SYS")
        }
    },
    then({
        denied,
        deniedThrown,
        deniedStatus,
        https,
        toSsh,
        byHolder,
        sameUrl,
        afterSame,
        other,
        described,
        bySystem,
        file,
        deniedRow,
        httpsRow,
        fileRow,
        sysRow
    }) {
        denied.includes("GIT_REPOSITORY_ADMIN")
        deniedStatus == 403
        deniedThrown.fault === false
        deniedThrown.kind == "Unauthorized"
        deniedRow == null
        https == ""
        httpsRow.trustedRemoteUrl == null
        toSsh.includes("GIT_REPOSITORY_ADMIN")
        httpsRow.remoteUrl == "https://git.example.com/x.git"
        byHolder == ""
        sameUrl == ""
        afterSame.description == "edited"
        afterSame.trustedRemoteUrl == file
        other.includes("GIT_REPOSITORY_ADMIN")
        described == ""
        fileRow.remoteUrl == file
        fileRow.trustedRemoteUrl == file
        bySystem == ""
        sysRow.trustedRemoteUrl == "/srv/git/sys.git"
    }
})
