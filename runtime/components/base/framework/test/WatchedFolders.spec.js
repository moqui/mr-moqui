// What a page that lists a folder is told of, beyond the rows it read (docs/logic/Entity-Watch.md, What is watched): the files of a
// git drive are no records of their own, so its repository's state is watched, which every commit, push and fetch writes. A folder of
// the resource database is watched in Rust (moqui-entity, dbresource_tests.rs).
// Run: ./moq test framework --spec WatchedFolders
const list = driveId =>
    JSON.parse(ec.screen.makeTest().rootScreen("component://framework/test/WatchedSpecScreen.xml")
        .render("call", {service: "org.moqui.resource.FileServices.list#Folder", values: JSON.stringify({driveId, path: ""})}, "post").output)

spec({
    setupSpec() { login("john.doe"); ec.artifactExecution.disableAuthz() },
    cleanupSpec() { ec.artifactExecution.enableAuthz() }
})

feature("a folder of a git drive watches the state of its repository, one of another drive no such thing", {
    when() {
        const made = ["gitDb", "folder"].map(storage => call("org.moqui.resource.FileServices.create#Drive", {driveName: "Watched " + storage, storage}).driveId)
        const {repositoryId} = ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", made[0]).one()
        return {repositoryId, git: list(made[0]), folder: list(made[1])}
    },
    then({repositoryId, git, folder}) {
        repositoryId != null
        git.watched == ["moqui.resource.GitRepositoryState " + repositoryId]
        folder.watched == []
        git.errors + folder.errors == ""
    }
})
