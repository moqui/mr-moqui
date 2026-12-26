// Git mirror sets (org/moqui/git/GitMirrorSetServices.xml, MirrorSets.js): a set of file:// sources is used, changed, brought up
// to date with its file and removed, through a file of the spec's own; and the components' own files through the services.
// Run: ./moq test framework --spec GitMirrorSets
const S = "org.moqui.git.GitMirrorSetServices."
const GIT = "org.moqui.git.GitServices."
const MODULE = "component://framework/service/org/moqui/git/MirrorSets.js"
const FILE = "runtime://tmp/spec-git-mirrors.xml"
const NAMES = ["SPEC_GMS_ONE", "SPEC_GMS_TWO", "SPEC_GMS_HAND", "SPEC_GMS_LATE"]
const MINE = "SPEC_GMS_MINE"
const urls = {}
let sets = null
function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try { return run() } finally { if (!wasDisabled) ec.artifactExecution.enableAuthz() }
}
// what `run` returns, with the error it threw or left
function tried(run) {
    ec.message.clearAll()
    let out = null, error = ""
    try { out = run() || {} } catch (err) { error = String(err.message || err) }
    if (ec.message.hasError()) error += ec.message.getErrorsString()
    ec.message.clearAll()
    return {...out, error}
}
const service = (name, parameters) => tried(() => ec.service.sync().name(name).parameters(parameters || {}).disableAuthz().call())
// an operation over the spec's own file
const run = (operation, parameters) => tried(() => sys(() => sets[operation](parameters || {})))
const find = (entity, conditions) => sys(() => {
    const query = ec.entity.find(entity)
    for (const [name, value] of Object.entries(conditions)) query.condition(name, value)
    return Array.from(query.list())
})
const mirror = (name) => find("moqui.resource.GitMirrorSetRepositoryAndState", {url: urls[name]})[0]
const repository = (name) => find("moqui.resource.GitRepository", {repositoryId: mirror(name).repositoryId})[0]
const setNamed = (list, setName) => Array.from(list).find(one => one.setName === setName)
// the file with the sets of `lists`, each a list of source names, one with a depth and patterns of its own as [name, depth, refs]
const writeFile = (lists) => sys(() => ec.resource.getLocationReference(FILE).putText("<git-mirrors>" + Object.entries(lists).map(([name, names]) =>
    `<mirror-set name="${name}" title="Spec ${name}" wait-seconds="0" depth="1" fetch-interval-minutes="60">` +
    names.map(one => [one].flat()).map(([one, own, refs]) =>
        `<repository url="${urls[one]}" for="crate-${one}"${own ? ` depth="${own}"` : ""}${refs ? ` refs="${refs}"` : ""}/>`).join("") + "</mirror-set>").join("") + "</git-mirrors>"))
// a pass of the fetch job on this thread; a file:// source is a local address (SEC-BOS-90)
const pass = () => withConf("git-server@webhook-private-network", "true", () => service(GIT + "fetch#AllGitRepositories"))

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        for (const name of NAMES) {
            const path = "git/" + name + ".git"
            service("store#moqui.resource.GitRepository", {repositoryId: name, repositoryKind: "local", branch: "main", localPath: path})
            sys(() => ec.resource.getLocationReference("git://" + name + "/doc.md").putText("The page of " + name + "\n"))
            urls[name] = "file://" + ec.factory.getRuntimePath() + "/" + path
        }
        service("store#moqui.security.UserAccount", {userId: "SPEC_GMS_READER", username: "spec.gms.reader", userFullName: "Spec reader"})
        // a mirror a person made before
        service("create#moqui.resource.GitRepository", {repositoryId: MINE, repositoryKind: "remote", remoteUrl: urls.SPEC_GMS_HAND})
        sets = ec.resource.script(MODULE).operations(() => [{componentName: "spec", location: FILE}])
    },
    cleanupSpec() {
        for (const {mirrorSetId} of find("moqui.resource.GitMirrorSet", {})) service(S + "delete#MirrorSet", {mirrorSetId, deleteRepositories: true})
        for (const repositoryId of [MINE, ...NAMES]) service(GIT + "delete#GitRepository", {repositoryId})
        sys(() => {
            ec.resource.getLocationReference(FILE).delete()
            ec.entity.find("moqui.security.UserAccount").condition("userId", "SPEC_GMS_READER").deleteAll()
        })
    },
})

feature("an address gives a mirror its path and its place", {
    when() {
        const {keyOf, segmentsOf} = ec.resource.script(MODULE)
        return {
            same: new Set(["https://github.com/Moqui/candle", "https://github.com/moqui/candle.git", "http://bot@github.com/moqui/candle/"].map(keyOf)).size,
            plain: segmentsOf("https://code.videolan.org/videolan/x264.git").join("/"),
            odd: segmentsOf("https://host.test:8443/-/.github/a b.lock").join("/"),
            deep: segmentsOf("https://host.test/1/2/3/4/5/6/7/8").join("/"),
        }
    },
    then({same, plain, odd, deep}) {
        same == 1
        plain == "code.videolan.org/videolan/x264"
        odd == "host.test_8443/_-/_.github/a_b.lock_"
        deep == "host.test/3/4/5/6/7/8"
    },
})

feature("a set is used with its file's options, and what is mirrored already is taken as it is", {
    when() {
        writeFile({first: ["SPEC_GMS_ONE", "SPEC_GMS_HAND"], second: ["SPEC_GMS_ONE", "SPEC_GMS_TWO"]})
        const offered = setNamed(run("find").mirrorSetList, "first")
        const first = run("store", {componentName: "spec", setName: "first"})
        const second = run("store", {componentName: "spec", setName: "second", fetchDepth: 0, fetchRefPattern: "main", waitSeconds: 0, minFreeGb: 0})
        return {offered, first, second, one: repository("SPEC_GMS_ONE"), two: repository("SPEC_GMS_TWO"), hand: mirror("SPEC_GMS_HAND"),
            ones: find("moqui.resource.GitRepository", {remoteUrl: urls.SPEC_GMS_ONE}).length,
            listed: service(GIT + "find#GitRepositories", {repositoryKind: "remote", pageNoLimit: true}).repositoryList.map(row => row.repositoryId),
            asked: service(GIT + "find#GitRepositories", {mirrorSetId: first.mirrorSetId}).repositoryList.length}
    },
    then({offered, first, second, one, two, hand, ones, listed, asked}) {
        offered.inUse == false
        offered.listedCount == 2
        offered.fetchDepth == 1
        first.error == ""
        first.addedCount == 2
        second.error == ""
        second.addedCount == 2
        // one repository in both sets, made by the first with the file's options
        ones == 1
        one.mirrorSetId == first.mirrorSetId
        /^MIRROR_\d+$/.test(one.repositoryId)
        one.fetchDepth == 1
        one.fetchIntervalMinutes == 60
        one.description == "crate-SPEC_GMS_ONE"
        one.repositoryPath.startsWith("mirror/")
        one.localPath.startsWith("git/") && one.localPath.endsWith("/SPEC_GMS_ONE.git")
        // what was given for the second: the whole history of one branch
        two.fetchDepth == null
        two.fetchRefPattern == "main"
        // the person's own mirror is in the set, and is not the set's
        hand.repositoryId == MINE
        hand.ownerMirrorSetId == null
        // in no list that does not ask for the sets' mirrors
        listed.includes(MINE)
        !listed.includes(one.repositoryId)
        asked == 1
    },
})

feature("the fetch job clones a set's repositories, and what stands against an option is said", {
    when() {
        const first = setNamed(run("find").mirrorSetList, "first"), mirrorSetId = first.mirrorSetId
        const fetched = pass()
        const after = run("get", {mirrorSetId})
        const again = pass()
        run("fetch", {mirrorSetId})
        return {first, fetched, after, again, asked: pass(), one: mirror("SPEC_GMS_ONE").repositoryId,
            page: sys(() => ec.resource.getLocationReference("git://" + mirror("SPEC_GMS_TWO").repositoryId + "/doc.md").getText()),
            pattern: run("store", {mirrorSetId, fetchRefPattern: "main:other"}).error,
            depth: run("store", {mirrorSetId, fetchDepth: -1}).error,
            outside: run("store", {componentName: "spec", setName: "third", directory: "/etc/mirrors"}).error,
            moved: run("store", {mirrorSetId, directory: "/etc/mirrors"}).error,
            unknown: run("fetch", {mirrorSetId: "NONE"}).error}
    },
    then({first, fetched, after, again, asked, one, page, pattern, depth, outside, moved, unknown}) {
        first.waitingCount == 2
        fetched.failedIds.length == 0
        fetched.fetchedIds.includes(one)
        after.mirrorSet.fetchedCount == 1
        after.repositoryList.find(row => row.repositoryId === one).state == "fetched"
        page == "The page of SPEC_GMS_TWO\n"
        again.fetchedIds.length == 0
        asked.fetchedIds.length == 1
        pattern.includes("another name")
        depth.includes("fetchDepth")
        outside.includes("No component has a mirror set third")
        moved.includes("remove the set")
        unknown.includes("NONE")
    },
})

feature("a set's options are changed for the repositories it made, and it is paused", {
    when() {
        const {mirrorSetId} = setNamed(run("find").mirrorSetList, "first")
        const changed = run("store", {mirrorSetId, fetchDepth: 0, fetchIntervalMinutes: 0, waitSeconds: 0})
        const one = repository("SPEC_GMS_ONE"), mine = find("moqui.resource.GitRepository", {repositoryId: MINE})[0]
        run("fetch", {mirrorSetId})
        run("pause", {mirrorSetId, paused: true})
        const refused = run("fetch", {mirrorSetId}).error, paused = pass()
        run("pause", {mirrorSetId, paused: false})
        return {changed, one, mine, refused, paused, resumed: pass()}
    },
    then({changed, one, mine, refused, paused, resumed}) {
        changed.error == ""
        one.fetchDepth == null
        one.fetchIntervalMinutes == null
        mine.fetchIntervalMinutes == null
        refused.includes("is paused")
        paused.fetchedIds.length == 0
        resumed.fetchedIds.length == 1
    },
})

feature("a repository its file gives a depth and patterns of its own has those, whatever the set's", {
    when() {
        const second = setNamed(run("find").mirrorSetList, "second"), {mirrorSetId} = second, repositoryId = mirror("SPEC_GMS_TWO").repositoryId
        const depths = {}, note = (name) => { depths[name] = [repository("SPEC_GMS_TWO").fetchDepth, repository("SPEC_GMS_ONE").fetchDepth].map(depth => depth ?? 0).join() }
        const synced = (own, refs) => {
            writeFile({first: ["SPEC_GMS_ONE", "SPEC_GMS_HAND"], second: [["SPEC_GMS_ONE", 4], ["SPEC_GMS_TWO", own, refs]]})
            return run("sync")
        }
        const first = synced(2)
        note("given")
        run("store", {mirrorSetId, fetchDepth: 5})
        note("options")
        service("update#moqui.resource.GitRepository", {repositoryId, fetchDepth: 3})
        synced(2)
        note("byHand")
        synced("two")
        const problems = Array.from(run("find").problemList)
        note("wrong")
        run("store", {mirrorSetId, fetchDepth: 0})
        const patterns = [], pattern = () => patterns.push(repository("SPEC_GMS_TWO").fetchRefPattern)
        synced(null, "HEAD")
        pattern()
        run("store", {mirrorSetId, fetchRefPattern: "refs/tags/v*"})
        pattern()
        synced(null, "main:other")
        problems.push(...run("find").problemList)
        pattern()
        run("store", {mirrorSetId, fetchRefPattern: "main"})
        synced(null)
        return {first, depths, problems, patterns, last: repository("SPEC_GMS_TWO"), shown: run("get", {mirrorSetId}).repositoryList.find(row => row.url === urls.SPEC_GMS_ONE).ownFetchDepth}
    },
    then({first, depths, problems, patterns, last, shown}) {
        first.error == ""
        first.addedCount + first.droppedCount == 0
        // the other is the first set's, which gives it none, so the second's depth for it is only noted
        depths.given == "2,0"
        shown == 4
        depths.options == "2,0"
        // what a person set since stays until the file changes
        depths.byHand == "3,0"
        problems.length == 2
        problems[0].includes("SPEC_GMS_TWO")
        depths.wrong == "5,0"
        // the file's, not what the set is given; with one that is refused, the set's
        patterns.join() == "HEAD,HEAD,refs/tags/v*"
        problems[1].includes("SPEC_GMS_TWO") && problems[1].includes("another name")
        last.fetchRefPattern == "main"
        last.fetchDepth == null
    },
})

feature("a set follows its file: what it gained is added, what it lost is marked and kept", {
    when() {
        writeFile({first: ["SPEC_GMS_HAND", "SPEC_GMS_LATE"], second: ["SPEC_GMS_ONE", "SPEC_GMS_TWO"]})
        const synced = run("sync"), first = setNamed(run("find").mirrorSetList, "first")
        const dropped = find("moqui.resource.GitMirrorSetRepository", {mirrorSetId: first.mirrorSetId, url: urls.SPEC_GMS_ONE})[0]
        const again = run("sync")
        // a file that does not parse, or is gone, changes nothing
        sys(() => ec.resource.getLocationReference(FILE).putText("<git-mirrors><mirror-set"))
        const broken = run("sync"), offered = run("find")
        writeFile({first: ["SPEC_GMS_HAND", "SPEC_GMS_LATE", "SPEC_GMS_ONE"], second: ["SPEC_GMS_ONE", "SPEC_GMS_TWO"]})
        run("sync")
        return {synced, first, dropped, again, broken, offered, late: repository("SPEC_GMS_LATE"),
            back: find("moqui.resource.GitMirrorSetRepository", {mirrorSetId: first.mirrorSetId, url: urls.SPEC_GMS_ONE})[0]}
    },
    then({synced, first, dropped, again, broken, offered, late, back}) {
        synced.error == ""
        synced.addedCount == 1
        synced.droppedCount == 1
        first.repositoryCount == 3
        first.droppedCount == 1
        dropped.droppedDate != null
        late.mirrorSetId == first.mirrorSetId
        again.addedCount == 0
        again.droppedCount == 0
        broken.addedCount + broken.droppedCount == 0
        offered.problemList.length == 1
        setNamed(offered.mirrorSetList, "first").inFile == false
        setNamed(offered.mirrorSetList, "first").repositoryCount == 3
        back.droppedDate == null
    },
})

feature("an address corrected in the file is that of the mirror the set made, and never of one a person made", {
    when() {
        const {LATE, HAND} = {LATE: urls.SPEC_GMS_LATE, HAND: urls.SPEC_GMS_HAND}
        const late = repository("SPEC_GMS_LATE").repositoryId
        const remoteUrl = (repositoryId) => find("moqui.resource.GitRepository", {repositoryId})[0].remoteUrl
        const lists = {first: ["SPEC_GMS_HAND", "SPEC_GMS_LATE", "SPEC_GMS_ONE"], second: ["SPEC_GMS_ONE", "SPEC_GMS_TWO"]}
        // the same repositories, without the .git
        urls.SPEC_GMS_LATE = LATE.replace(/\.git$/, "")
        urls.SPEC_GMS_HAND = HAND.replace(/\.git$/, "")
        writeFile(lists)
        const synced = run("sync"), corrected = [remoteUrl(late), remoteUrl(MINE)]
        urls.SPEC_GMS_LATE = LATE
        urls.SPEC_GMS_HAND = HAND
        writeFile(lists)
        run("sync")
        return {synced, corrected, LATE, HAND, back: remoteUrl(late)}
    },
    then({synced, corrected, LATE, HAND, back}) {
        synced.addedCount == 0
        synced.droppedCount == 0
        corrected[0] + ".git" == LATE
        corrected[1] == HAND
        back == LATE
    },
})

feature("a removed set leaves the mirrors of others, and takes the ones it left when it is used again", {
    when() {
        writeFile({first: ["SPEC_GMS_HAND", "SPEC_GMS_LATE", "SPEC_GMS_ONE"], second: [["SPEC_GMS_ONE", 4], "SPEC_GMS_TWO"]})
        run("sync")
        const list = run("find").mirrorSetList, first = setNamed(list, "first"), second = setNamed(list, "second")
        const one = mirror("SPEC_GMS_ONE").repositoryId, late = repository("SPEC_GMS_LATE")
        const removed = run("remove", {mirrorSetId: first.mirrorSetId, deleteRepositories: true})
        const heir = find("moqui.resource.GitRepository", {repositoryId: one})[0]
        const mine = find("moqui.resource.GitRepository", {repositoryId: MINE}).length
        const gone = find("moqui.resource.GitRepository", {repositoryId: late.repositoryId}).length
        // kept: a mirror like one a person made, which the set takes as it is when it is used again
        const kept = run("remove", {mirrorSetId: second.mirrorSetId})
        const two = find("moqui.resource.GitRepository", {remoteUrl: urls.SPEC_GMS_TWO})[0]
        const again = run("store", {componentName: "spec", setName: "second"})
        return {first, second, removed, heir, mine, gone, kept, two, again, members: mirror("SPEC_GMS_TWO").repositoryId}
    },
    then({first, second, removed, heir, mine, gone, kept, two, again, members}) {
        removed.error == ""
        removed.problemList.length == 0
        removed.deletedCount == 1
        // of the other set now, with that one's options
        heir.mirrorSetId == second.mirrorSetId
        heir.fetchRefPattern == "main"
        heir.fetchDepth == 4
        mine == 1
        gone == 0
        kept.deletedCount == 0
        kept.keptCount == 2
        two.mirrorSetId == null
        again.error == ""
        members == two.repositoryId
    },
})

feature("the services give the components' own sets, to a holder of GIT_REPOSITORY_ADMIN only", {
    when() {
        const found = service(S + "find#MirrorSets"), forks = setNamed(found.mirrorSetList, "moqui-forks")
        const used = service(S + "store#MirrorSet", {componentName: "framework", setName: "moqui-forks", startFetches: false})
        const got = service(S + "get#MirrorSet", {mirrorSetId: used.mirrorSetId})
        const candle = got.repositoryList.find(row => row.url.endsWith("/moqui/candle"))
        const fonts = service(S + "get#MirrorSet", {componentName: "framework", setName: "javascript"}).repositoryList
            .find(row => row.url.endsWith("/fontsource/font-files"))
        service(S + "delete#MirrorSet", {mirrorSetId: used.mirrorSetId, deleteRepositories: true})
        // the operations themselves with authorization on, as a screen's call has it: an administrator, then a user of no group
        const asked = (operation) => tried(() => ec.resource.script(MODULE).execute(operation))
        const admin = asked("find")
        ec.user.internalLoginUser("spec.gms.reader")
        const denied = ["find", "sync"].map(operation => asked(operation).error)
        ec.user.internalLoginUser("john.doe")
        return {found, forks, used, got, candle, fonts, admin, denied, left: find("moqui.resource.GitMirrorSet", {setName: "moqui-forks"}).length}
    },
    then({found, forks, used, got, candle, fonts, admin, denied, left}) {
        found.problemList.length == 0
        setNamed(found.mirrorSetList, "chromium").fetchDepth == 1
        forks.componentName == "framework"
        used.error == ""
        used.addedCount == forks.listedCount
        got.mirrorSet.waitingCount == forks.listedCount
        candle.repositoryPath == "mirror/github.com/moqui/candle"
        candle.localPath == "git/github.com/moqui/candle.git"
        fonts.ownFetchDepth == 1
        fonts.ownFetchRefPattern == "HEAD"
        left == 0
        admin.error == ""
        admin.mirrorSetList.length >= 13
        denied.every(error => error.includes("GIT_REPOSITORY_ADMIN"))
    },
})
