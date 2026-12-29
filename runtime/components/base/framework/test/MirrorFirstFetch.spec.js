// A mirror's first fetch, as its drive (FileServices.create#Drive) or its wiki space (WikiServices.create#WikiSpace) is made:
// it runs once the rows are committed, since a fetch has its own transactions, which do not see the repository before. The
// mirror then has the remote's files, and a fetch that fails is a warning beside the drive, which stays.
// Run: ./moq test framework --spec MirrorFirstFetch
const F = "org.moqui.resource.FileServices."
const W = "org.moqui.resource.WikiServices."
const SOURCE = "SPEC_MFF_SRC"
const SPACE = "SPMFF"
const made = {drives: [], repositories: [SOURCE]}
let remoteUrl = null
function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
// the service's results with the messages and errors it left
function invoke(name, parameters) {
    ec.message.clearAll()
    const out = ec.service.sync().name(name).parameters(parameters).disableAuthz().call() || {}
    const texts = Array.from(ec.message.messages || []).map(String).join("\n")
    const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
    ec.message.clearAll()
    return Object.assign({}, out, {texts, error})
}
const repo = (repositoryId) => sys(() => ec.entity.find("moqui.resource.GitRepositoryState").condition("repositoryId", repositoryId).one())
// a file:// mirror is a local address, fetched only where private networks are allowed (SEC-BOS-90)
const fetching = (run) => withConf("git-server@webhook-private-network", "true", run)

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        const path = "git/" + SOURCE + ".git"
        invoke("store#moqui.resource.GitRepository", {repositoryId: SOURCE, repositoryKind: "local", branch: "main", localPath: path})
        invoke("org.moqui.git.GitServices.init#GitRepository", {repositoryId: SOURCE})
        sys(() => {
            ec.resource.getLocationReference("git://" + SOURCE + "/" + SPACE + ".md").putText("The remote's page\n")
        })
        remoteUrl = "file://" + ec.factory.getRuntimePath() + "/" + path
    },
    cleanupSpec() {
        sys(() => {
            for (const driveId of made.drives) ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).deleteAll()
            ec.entity.find("moqui.resource.wiki.WikiSpaceUser").condition("wikiSpaceId", SPACE).deleteAll()
            ec.entity.find("moqui.resource.wiki.WikiSpace").condition("wikiSpaceId", SPACE).deleteAll()
        })
        for (const repositoryId of made.repositories.reverse()) invoke("org.moqui.git.GitServices.delete#GitRepository", {repositoryId})
    },
})

feature("a drive made as a mirror has the remote's files at once, and is indexed", {
    when() {
        const drive = fetching(() => invoke(F + "create#Drive", {driveName: "Spec first fetch", storage: "mirror", remoteUrl}))
        made.drives.push(drive.driveId)
        made.repositories.push(drive.repositoryId)
        return {drive, row: repo(drive.repositoryId),
            text: sys(() => ec.resource.getLocationReference("git://" + drive.repositoryId + "/" + SPACE + ".md").getText()),
            stored: sys(() => ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", drive.driveId).one())}
    },
    then({drive, row, text, stored}) {
        drive.error == ""
        drive.texts == ""
        row.lastFetchDate != null
        row.lastFetchError == null
        text == "The remote's page\n"
        stored.indexedVersionName == row.headCommitId
    },
})

feature("a wiki space made as a mirror has the remote's root page at once", {
    when() {
        const space = fetching(() => invoke(W + "create#WikiSpace", {wikiSpaceId: SPACE, description: "Spec first fetch",
            repositoryKind: "remote", remoteUrl}))
        made.repositories.push(space.repositoryId)
        return {space, row: repo(space.repositoryId),
            text: sys(() => ec.resource.getLocationReference(space.rootPageLocation).getText())}
    },
    then({space, row, text}) {
        space.error == ""
        space.texts == ""
        row.lastFetchError == null
        text == "The remote's page\n"
    },
})

feature("a first fetch that fails is a warning with the fetch's own reason, kept on the repository, and the drive stays", {
    when() {
        const drive = fetching(() => invoke(F + "create#Drive", {driveName: "Spec no remote", storage: "mirror",
            remoteUrl: remoteUrl + ".not-there"}))
        made.drives.push(drive.driveId)
        made.repositories.push(drive.repositoryId)
        return {drive, row: repo(drive.repositoryId),
            stored: sys(() => ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", drive.driveId).count())}
    },
    then({drive, row, stored}) {
        drive.error == ""
        drive.texts.includes("The first fetch of ")
        !drive.texts.includes("is not defined")
        row.lastFetchError != null
        stored == 1
    },
})
