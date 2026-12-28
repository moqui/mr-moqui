// Two users, three different authorities, one source dispatcher. Reusing the same source after a share
// or a membership ends must check the parent again. Run ./moq accept framework --spec DocumentSourceAccess
const P = "ACC_DOC"
const owner = P + "_OWNER"
const reader = P + "_READER"
const drive = {kind: "drive", driveId: P, path: "rates.txt"}
const wiki = {kind: "wiki", attachment: "rates.txt"}
const git = {kind: "git", repositoryId: P, path: "rates.txt"}
const services = "org.moqui.resource."
const open = source => call(services + "DocumentSourceServices.open#DocumentSource", {source})
const make = (entity, fields) => {
    const row = ec.entity.makeValue(entity)
    row.setFields(fields, true, null, null)
    row.create()
}
const as = (username, action) => {
    ec.user.internalLoginUser(username)
    ec.artifactExecution.enableAuthz()
    try { return action() } finally { ec.user.logoutUser() }
}
function system(action) {
    const off = ec.artifactExecution.disableAuthz()
    try { return action() } finally { if (!off) ec.artifactExecution.enableAuthz() }
}
// the same files for a screen of the user's that opens or imports them (DocumentSources.js fileFor)
function placed(...sources) {
    const out = ec.screen.makeTest().rootScreen("component://framework/test/screen/FileFor.xml")
        .render("file", {asked: JSON.stringify(sources.map(source => [source]))}, "post")
    if (out.errorMessages.length) throw new Error(out.errorMessages.join("; "))
    return out.jsonObject.answers
}
let shareId
spec({
    requires: ["git"],
    setupSpec() {
        system(() => {
            make("moqui.security.UserGroup", {userGroupId: P, description: "Assist documents"})
            make("moqui.security.UserGroupPermission", {userGroupPermissionId: P, userGroupId: P, userPermissionId: "AgentUse", fromDate: 0})
            for (const userId of [reader, owner]) {
                make("moqui.security.UserAccount", {userId, username: userId, userFullName: userId})
                make("moqui.security.UserGroupMember", {userGroupId: P, userId, fromDate: 0})
            }
            make("moqui.resource.GitRepository", {repositoryId: P, repositoryKind: "db", description: "Document revisions"})
            ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                make("moqui.security.ArtifactGroup", {artifactGroupId: P, description: "Repository"})
                make("moqui.security.ArtifactGroupMember", {artifactGroupId: P, artifactName: P,
                    artifactTypeEnumId: "AT_GIT_REPOSITORY", nameIsPattern: "N", inheritAuthz: "N"})
                make("moqui.security.ArtifactAuthz", {artifactAuthzId: P, userGroupId: P, artifactGroupId: P,
                    authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_ALL"})
            })
        })
        as(owner, () => system(() => {
            const commit = text => call("org.moqui.git.GitServices.commit#GitFiles",
                {repositoryId: P, fileMap: {"rates.txt": text}, message: text}).commitId
            git.revision = commit("old")
            commit("new")
            const rootLocation = "dbresource://drive/spec/" + P
            make("moqui.resource.ResourceDrive", {driveId: P, driveName: P, driveKindEnumId: "RdkShared",
                rootLocation, ownerUserId: owner, createdDate: ec.user.nowTimestamp})
            ec.resource.getLocationReference(rootLocation + "/rates.txt").putText("today")
            shareId = call(services + "FileServices.share#Resource", {driveId: P, path: drive.path, sharedWithUserId: reader}).shareId
            call(services + "WikiServices.create#WikiSpace", {wikiSpaceId: P, description: "Document access"})
            wiki.wikiPageId = call(services + "WikiServices.update#WikiPage",
                {wikiSpaceId: P, pageName: "Prices", pageText: "See attached"}).wikiPageId
            ec.resource.getLocationReference("dbresource://WikiSpace/" + P + "/Prices/_attachments/rates.txt").putText("wiki")
        }))
    }
})
feature("opens a visible revision and wiki attachment, then denies a withdrawn share and private page", {
    when() {
        const files = [drive, wiki]
        const missing = [{...drive, path: "none.txt"}, {...wiki, attachment: "none.txt"}, {kind: "mail", store: "email", attachmentId: P}]
        const had = as(reader, () => placed(...files))
        const first = as(reader, () => [open(drive), open(wiki), open(git), open({...git, revision: "main"})])
        as(owner, () => system(() => {
            call(services + "FileServices.revoke#Share", {shareId})
            const row = ec.entity.find("moqui.resource.wiki.WikiPage").condition("wikiPageId", wiki.wikiPageId).one()
            row.restrictView = "Y"
            row.update()
        }))
        const again = as(reader, () => [open(drive), open(wiki), open(git)])
        return {first, again, had, gone: as(reader, () => placed(...files, ...missing)), kept: as(owner, () => placed(drive))}
    },
    then({first, again, had, gone, kept}) {
        had.map(file => file.size).join() == "5,4" && had.every(file => file.location.startsWith("dbresource://"))
        // withdrawn, private and missing read the same
        gone.every(file => JSON.stringify(file) === JSON.stringify(gone[0])) && gone[0].reasonCode == "unavailable"
        kept[0].size == 5
        first[0].fileName == "rates.txt"
        first[1].fileName == "rates.txt"
        first[2].text == "old" && first[2].version == git.revision
        first[3].text == "new"
        again[0].reasonCode == "unavailable"
        again[1].reasonCode == "unavailable"
        again[2].text == "old"
    }
})
