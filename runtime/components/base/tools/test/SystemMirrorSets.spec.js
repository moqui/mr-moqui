// The Mirror Sets screens (System, Resources): the list of the components' sets, one added from its options dialog, its page,
// and its removal. The set is given a disk to keep free that no disk has, so the fetch job it starts fetches nothing.
// Run: ./moq test tools --spec SystemMirrorSets
const SET = {componentName: "framework", setName: "opensearch"}
const URL = "https://github.com/opensearch-project/OpenSearch"
const PATH = "system/Resource/"
const find = (entity, conditions) => {
    const query = ec.entity.find(entity).disableAuthz()
    for (const [name, value] of Object.entries(conditions)) query.condition(name, value)
    return query
}
const inUse = () => find("moqui.resource.GitMirrorSet", SET).one()
function rendered(path, parameters, method) {
    const render = screenTest("apps").render(PATH + path, parameters || null, method || null)
    const errors = Array.from(render.errorMessages || []).join("\n")
    ec.message.clearAll()
    return {errors, output: String(render.output || "")}
}

spec({
    setupSpec() { login("john.doe") },
    cleanupSpec() {
        const left = inUse()
        if (left) ec.service.sync().name("org.moqui.git.GitMirrorSetServices.delete#MirrorSet").parameters({mirrorSetId: left.mirrorSetId, deleteRepositories: true})
            .disableAuthz().call()
    },
})

feature("a mirror set is added, shown and removed from the System screens", {
    when() {
        const list = rendered("MirrorSetList")
        const options = rendered("MirrorSetOptions", SET)
        const added = rendered("MirrorSetOptions/storeMirrorSet", {...SET, fetchIntervalMinutes: "10080", waitSeconds: "5", fetchDepth: "",
            fetchRefPattern: "", minFreeGb: "100000000"}, "post")
        const set = inUse(), {mirrorSetId} = set
        const repository = find("moqui.resource.GitRepository", {mirrorSetId}).one()
        const page = rendered("MirrorSetDetail", {mirrorSetId})
        const repositories = rendered("GitRepositoryList")
        const paused = rendered("MirrorSetDetail/pauseMirrorSet", {mirrorSetId, paused: "Y"}, "post"), pausedSet = inUse()
        const refused = rendered("MirrorSetOptions/storeMirrorSet", {mirrorSetId, fetchRefPattern: "main:other", minFreeGb: "100000000"}, "post")
        const removed = rendered("MirrorSetDetail/removeMirrorSet", {mirrorSetId, deleteRepositories: "Y"}, "post")
        return {list, options, added, set, repository, page, repositories, paused, pausedSet, refused, removed, left: inUse(),
            gone: find("moqui.resource.GitRepository", {repositoryId: repository.repositoryId}).count()}
    },
    then({list, options, added, set, repository, page, repositories, paused, pausedSet, refused, removed, left, gone}) {
        list.errors == ""
        list.output.includes("OpenSearch")
        list.output.includes("Not added")
        options.errors == ""
        options.output.includes("storeMirrorSet")
        added.errors == ""
        set.waitSeconds == 5
        set.fetchDepth == null
        repository.remoteUrl == URL
        repository.fetchIntervalMinutes == 10080
        page.errors == ""
        page.output.includes(URL)
        page.output.includes("full history")
        repositories.errors == ""
        !repositories.output.includes(repository.repositoryId)
        paused.errors == ""
        pausedSet.paused == "Y"
        refused.errors.includes("another name")
        removed.errors == ""
        left == null
        gone == 0
    },
})
