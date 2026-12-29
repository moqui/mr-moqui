// The git mirror sets (docs/interfaces/Git-Hosting.md, Mirror sets): the lists of repositories in each component's
// git-mirrors.xml, kept as read-only mirrors (GitRepository of kind remote) with the options chosen for the set. The
// fetches are the mirror fetch job's (crates/moqui-git/src/fetch_due.rs); here are the rows it goes by. Each function is the
// operation of a service of GitMirrorSetServices.xml, which needs GIT_REPOSITORY_ADMIN.
const {denied, refused} = ec.resource.script("component://framework/service/org/moqui/Refusals.js")
const {text, find, rows} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const SET = "moqui.resource.GitMirrorSet"
const MEMBER = "moqui.resource.GitMirrorSetRepository"
const MEMBER_STATE = "moqui.resource.GitMirrorSetRepositoryAndState"
const REPOSITORY = "moqui.resource.GitRepository"
const GIT = "org.moqui.git.GitServices."
const FETCH_JOB = "fetch_AllGitRepositories_frequent"
const FILE = "git-mirrors.xml"
const DEFAULT_WAIT = 10, DEFAULT_FREE_GB = 20
const number = value => (text(value) === "" ? null : Number(value))
const say = (template, values) => ec.resource.expand(template, "", values)
// a service of the framework, on the authority of the permission each operation asks for
function call(name, parameters, own) {
    const service = ec.service.sync().name(name).parameters(parameters).disableAuthz()
    return (own ? service.requireNewTransaction(true) : service).call() || {}
}
// `run` for one of many repositories: what it throws or leaves in ec.message is given back as text, not the caller's error
function alone(run) {
    ec.message.pushErrors()
    try {
        run()
        return ec.message.hasError() ? ec.message.getErrorsString() : null
    } catch (err) {
        return ec.message.hasError() ? ec.message.getErrorsString() : String(err.message || err)
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

// ---- the files ----

// each component's file, by the component's name
function componentFiles() {
    const files = []
    for (const componentName of Object.keys(ec.factory.getComponentBaseLocations())) {
        const location = "component://" + componentName + "/" + FILE
        if (ec.resource.getLocationReference(location)?.getExists()) files.push({componentName, location})
    }
    return files
}
const nameOf = (componentName, setName) => componentName + "/" + setName
// the sets of the files by nameOf, and a text for each file or set that cannot be used: the others are still given
function readSets(files) {
    const sets = new Map(), problems = []
    for (const {componentName, location} of files) {
        const root = MNode.parse(location)
        if (!root || root.name !== "git-mirrors") {
            problems.push({componentName, problem: say("${location} is not a file of mirror sets: it is left out", {location})})
            continue
        }
        for (const node of root.children("mirror-set")) {
            const setName = text(node.attribute("name")), name = nameOf(componentName, setName)
            if (!setName || sets.has(name)) {
                problems.push({componentName, problem: say("${location} has a mirror set with no name, or two of the name ${setName}", {location, setName})})
                continue
            }
            const repositories = new Map()
            for (const entry of node.children("repository")) {
                const url = text(entry.attribute("url"))
                if (!url || repositories.has(keyOf(url))) continue
                let depth = number(entry.attribute("depth"))
                if (depth != null && !(Number.isInteger(depth) && depth > 0)) {
                    problems.push({componentName, problem: say("${location}: the depth of ${url} is not a whole number above 0, so it has the depth of its set", {location, url})})
                    depth = null
                }
                let refs = text(entry.attribute("refs")) || null
                const wrong = refs ? Array.from(call(GIT + "check#GitFetchOptions", {fetchRefPattern: refs}).problemList || []) : []
                if (wrong.length) {
                    problems.push({componentName, problem: location + ": " + url + ": " + wrong.join("; ")})
                    refs = null
                }
                repositories.set(keyOf(url), {url, packages: text(entry.attribute("for")), own: {ownFetchDepth: depth, ownFetchRefPattern: refs}})
            }
            sets.set(name, {componentName, setName, title: text(node.attribute("title")) || setName, description: text(node.attribute("description")),
                fetchDepth: number(node.attribute("depth")), fetchRefPattern: text(node.attribute("refs")) || null,
                waitSeconds: number(node.attribute("wait-seconds")) ?? DEFAULT_WAIT,
                fetchIntervalMinutes: number(node.attribute("fetch-interval-minutes")), repositories})
        }
    }
    for (const {problem} of problems) ec.logger.error("Git mirror sets: " + problem)
    return {sets, problems}
}

// ---- what a URL gives ----

// what the addresses of one repository have in common, whether they end in .git or not
const keyOf = url => text(url).replace(/^[a-z][a-z0-9+.-]*:\/\//i, "").replace(/^[^/@]*@/, "").replace(/\/+$/, "").replace(/\.git$/i, "").toLowerCase()
// host, owner and name as segments a repository path and a directory take
function segmentsOf(url) {
    const plain = text(url).replace(/^[a-z][a-z0-9+.-]*:\/\//i, "").replace(/^[^/@]*@/, "").replace(/\/+$/, "").replace(/\.git$/i, "")
    const segments = plain.split("/").filter(part => part !== "").map(part => part.replace(/[^A-Za-z0-9._-]/g, "_")
        .replace(/^(?=[.-])/, "_").replace(/(\.git|\.lock)$/i, "$1_"))
    // a path has eight segments at most, with the word before them
    return segments.length > 7 ? segments.slice(0, 1).concat(segments.slice(-6)) : segments
}

// ---- the operations, over the sets of `files` ----

function operations(files) {
    const read = () => readSets(files())
    const optionsOf = row => ({fetchIntervalMinutes: row.fetchIntervalMinutes ?? null, fetchDepth: row.fetchDepth ?? null,
        fetchRefPattern: row.fetchRefPattern ?? null})
    // the options of one repository of the set `row`: a depth and patterns its file gives the repository alone (`own`, as
    // its GitMirrorSetRepository has them) stand before the set's
    const optionsFor = (row, own) => ({...optionsOf(row), ...(own.ownFetchDepth == null ? {} : {fetchDepth: own.ownFetchDepth}),
        ...(own.ownFetchRefPattern == null ? {} : {fetchRefPattern: own.ownFetchRefPattern})})
    function setRow(p) {
        const row = p.mirrorSetId ? find(SET, {mirrorSetId: p.mirrorSetId}).one()
            : p.setName ? find(SET, {componentName: p.componentName, setName: p.setName}).one() : null
        if (!row && p.mirrorSetId) throw refused("MIRROR_SET_UNKNOWN: " + say("No mirror set ${mirrorSetId} is in use", {mirrorSetId: p.mirrorSetId}))
        return row
    }
    const mustBeInUse = p => {
        const row = setRow(p)
        if (!row) throw refused("MIRROR_SET_UNKNOWN: " + ec.l10n.localize("Name the mirror set"))
        return row
    }

    // an option left out is `before`; 0 (for the patterns *) is none
    const option = (value, before) => (text(value) === "" ? before ?? null : Number(value) === 0 ? null : Number(value))
    function chosen(p, before) {
        const pattern = text(p.fetchRefPattern)
        const values = {
            fetchIntervalMinutes: option(p.fetchIntervalMinutes, before.fetchIntervalMinutes),
            fetchDepth: option(p.fetchDepth, before.fetchDepth),
            fetchRefPattern: pattern === "" ? before.fetchRefPattern ?? null : pattern === "*" ? null : pattern,
            waitSeconds: number(p.waitSeconds) ?? before.waitSeconds ?? DEFAULT_WAIT,
            minFreeGb: number(p.minFreeGb) ?? before.minFreeGb ?? DEFAULT_FREE_GB,
        }
        for (const [name, value] of Object.entries(values)) {
            if (name !== "fetchRefPattern" && value != null && !(Number.isInteger(Number(value)) && Number(value) >= 0))
                throw refused("MIRROR_SET_OPTION: " + say("${name} is a whole number, 0 or more", {name}))
        }
        return values
    }
    function check(values, directory) {
        const {problemList} = call(GIT + "check#GitFetchOptions", {fetchDepth: values.fetchDepth, fetchRefPattern: values.fetchRefPattern,
            localPath: directory ? directory + "/mirror.git" : null})
        const problems = Array.from(problemList || [])
        if (problems.length) throw refused("MIRROR_SET_OPTION: " + problems.join("; "))
    }

    // the row of one more mirror, made by the set `row`
    function make(row, {url, packages, own}) {
        const repositoryId = "MIRROR_" + ec.entity.sequencedIdPrimary("moqui.resource.GitMirrorSet.repository", null, null)
        const segments = segmentsOf(url)
        const failed = alone(() => call("create#" + REPOSITORY, {repositoryId, repositoryKind: "remote", remoteUrl: url, mirrorSetId: row.mirrorSetId,
            description: packages ? packages.split(",").map(text).join(", ").slice(0, 250) : null,
            localPath: (row.directory || "git") + "/" + segments.join("/") + ".git", ...optionsFor(row, own)}))
        if (failed) return {failed}
        // its address names where it is from; one that is taken leaves it its id
        const repositoryPath = ["mirror", ...segments].join("/")
        const pathless = alone(() => call(GIT + "set#GitRepositoryPath", {repositoryId, repositoryPath}))
        if (pathless) ec.logger.warn(`Git mirror ${repositoryId} of ${url} has no path of its own: ${pathless}`)
        return {repositoryId}
    }
    // The set's repositories as its file has them now: one it gained is made, or taken as it is when it is mirrored
    // already; one it lost is marked, and stays
    function take(row, listed) {
        const {mirrorSetId} = row, done = {added: 0, dropped: 0, problems: []}
        const members = new Map(rows(MEMBER, {mirrorSetId}).map(member => [keyOf(member.url), member]))
        let mirrors = null
        for (const [key, entry] of listed.repositories) {
            const member = members.get(key)
            if (member) {
                // only a depth and patterns the file changed: what a person gave the repository since stays
                const {ownFetchDepth, ownFetchRefPattern} = entry.own, {fetchDepth, fetchRefPattern} = optionsFor(row, entry.own)
                const changed = {...(number(member.ownFetchDepth) === ownFetchDepth ? {} : {fetchDepth}),
                    ...((member.ownFetchRefPattern ?? null) === ownFetchRefPattern ? {} : {fetchRefPattern})}
                const reshaped = Object.keys(changed).length > 0
                if (member.droppedDate != null || member.url !== entry.url || reshaped)
                    call("update#" + MEMBER, {mirrorSetId, repositoryId: member.repositoryId, url: entry.url, ...entry.own, droppedDate: null})
                // the address as it was corrected in the file, of a mirror the set made: a fetch follows no redirect
                const made = find(REPOSITORY, {repositoryId: member.repositoryId}).one()
                if (made?.mirrorSetId === mirrorSetId && (made.remoteUrl !== entry.url || reshaped))
                    call("update#" + REPOSITORY, {repositoryId: made.repositoryId, remoteUrl: entry.url, ...changed})
                continue
            }
            mirrors ??= new Map(Array.from(find(REPOSITORY, {repositoryKind: "remote"}).selectField("repositoryId,remoteUrl").orderBy("-repositoryId").list())
                .map(mirror => [keyOf(mirror.remoteUrl), mirror.repositoryId]))
            let repositoryId = mirrors.get(key)
            if (!repositoryId) {
                const made = make(row, entry)
                if (made.failed) {
                    done.problems.push(entry.url + ": " + made.failed)
                    ec.logger.error(`Git mirror set ${mirrorSetId}: ${entry.url} is left out: ${made.failed}`)
                    continue
                }
                repositoryId = made.repositoryId
                mirrors.set(key, repositoryId)
            }
            call("store#" + MEMBER, {mirrorSetId, repositoryId, url: entry.url, ...entry.own, droppedDate: null})
            done.added++
        }
        for (const [key, member] of members) {
            if (listed.repositories.has(key) || member.droppedDate != null) continue
            call("update#" + MEMBER, {mirrorSetId, repositoryId: member.repositoryId, droppedDate: ec.user.nowTimestamp})
            done.dropped++
        }
        return done
    }
    // Start a pass of the fetch job now; one that runs already goes on alone, and the next finds what it left
    function start() {
        const failed = alone(() => ec.service.job(FETCH_JOB).run())
        if (failed) ec.logger.warn(`Git mirror sets: the fetches start with the job's next run: ${failed}`)
    }

    // counts of a set's repositories by how their last fetch went
    function counts(members) {
        const found = {repositoryCount: members.length, fetchedCount: 0, waitingCount: 0, failedCount: 0, droppedCount: 0, archivedCount: 0}
        for (const member of members) {
            found[stateOf(member) + "Count"]++
            if (member.droppedDate != null) found.droppedCount++
        }
        return found
    }
    const stateOf = member => (member.archivedDate != null ? "archived" : member.lastFetchDate == null ? "waiting"
        : Number(member.fetchFailCount || 0) > 0 ? "failed" : "fetched")
    // a set as the screens and services give it: from its row, its file or both
    function shown(row, listed, members) {
        const defaults = listed ? {fetchIntervalMinutes: listed.fetchIntervalMinutes, fetchDepth: listed.fetchDepth,
            fetchRefPattern: listed.fetchRefPattern, waitSeconds: listed.waitSeconds, minFreeGb: DEFAULT_FREE_GB, directory: null} : {}
        return {componentName: (row || listed).componentName, setName: (row || listed).setName, title: listed?.title ?? row.setName,
            description: listed?.description ?? null, inFile: !!listed, inUse: !!row, listedCount: listed ? listed.repositories.size : 0,
            ...(row ? {mirrorSetId: row.mirrorSetId, ...optionsOf(row), waitSeconds: row.waitSeconds, minFreeGb: row.minFreeGb, directory: row.directory,
                paused: row.paused === "Y", heldReason: row.heldReason, fetchRequestedDate: row.fetchRequestedDate, createdDate: row.createdDate,
                ...counts(members)} : defaults)}
    }

    return {
        // every set of the files, and those in use whose file has them no more
        find() {
            const {sets, problems} = read()
            const used = new Map(rows(SET).map(row => [nameOf(row.componentName, row.setName), row]))
            const members = new Map()
            for (const member of used.size ? Array.from(find(MEMBER_STATE).list()) : []) {
                if (!members.has(member.mirrorSetId)) members.set(member.mirrorSetId, [])
                members.get(member.mirrorSetId).push(member)
            }
            const list = [], of = row => (row && members.get(row.mirrorSetId)) || []
            for (const [name, listed] of sets) list.push(shown(used.get(name), listed, of(used.get(name))))
            for (const [name, row] of used) if (!sets.has(name)) list.push(shown(row, null, of(row)))
            return {mirrorSetList: list, problemList: problems.map(one => one.problem)}
        },
        get(p) {
            const row = setRow(p), {sets} = read()
            const listed = sets.get(row ? nameOf(row.componentName, row.setName) : nameOf(p.componentName, p.setName))
            if (!row && !listed) throw refused("MIRROR_SET_UNKNOWN: " + say("No component has a mirror set ${setName}", {setName: text(p.setName)}))
            const members = row ? Array.from(find(MEMBER_STATE, {mirrorSetId: row.mirrorSetId}).orderBy("url").list()) : []
            const repositoryList = row ? members.map(member => ({...member.getMap(), state: stateOf(member), madeBySet: member.ownerMirrorSetId === row.mirrorSetId}))
                : Array.from(listed.repositories.values()).map(({url, packages, own}) => ({url, description: packages || null, ...own}))
            return {mirrorSet: shown(row, listed, members), repositoryList}
        },
        store(p) {
            const before = setRow(p), {sets} = read()
            const listed = sets.get(before ? nameOf(before.componentName, before.setName) : nameOf(p.componentName, p.setName))
            if (!before && !listed) throw refused("MIRROR_SET_UNKNOWN: " + say("No component has a mirror set ${setName}", {setName: text(p.setName)}))
            const values = chosen(p, before || listed)
            const directory = text(p.directory).replace(/\/+$/, "") || null
            if (directory && !directory.startsWith("/"))
                throw refused("MIRROR_SET_OPTION: " + ec.l10n.localize("The directory is an absolute path on the server"))
            if (before && directory && directory !== before.directory)
                throw refused("MIRROR_SET_OPTION: " + ec.l10n.localize("The clones stay where the set was added: remove the set and add it again to have them in another directory"))
            check(values, before ? null : directory)
            if (before) {
                call("update#" + SET, {mirrorSetId: before.mirrorSetId, ...values, heldReason: null})
                find(REPOSITORY, {mirrorSetId: before.mirrorSetId}).updateAll(optionsOf(values))
                for (const member of rows(MEMBER, {mirrorSetId: before.mirrorSetId}))
                    if (member.ownFetchDepth != null || member.ownFetchRefPattern != null)
                        find(REPOSITORY, {repositoryId: member.repositoryId, mirrorSetId: before.mirrorSetId}).updateAll(optionsFor(values, member))
                return {mirrorSetId: before.mirrorSetId, addedCount: 0, problemList: []}
            }
            const {mirrorSetId} = call("create#" + SET, {componentName: listed.componentName, setName: listed.setName, ...values, directory, paused: "N",
                createdByUserId: ec.user.userId, createdDate: ec.user.nowTimestamp})
            const {added, problems} = take(find(SET, {mirrorSetId}).one(), listed)
            if (p.startFetches) start()
            return {mirrorSetId, addedCount: added, problemList: problems}
        },
        pause(p) {
            const {mirrorSetId} = mustBeInUse(p)
            call("update#" + SET, {mirrorSetId, paused: p.paused ? "Y" : "N"})
            if (!p.paused && p.startFetches) start()
            return {mirrorSetId}
        },
        fetch(p) {
            const {mirrorSetId, paused} = mustBeInUse(p)
            if (paused === "Y") throw refused("MIRROR_SET_PAUSED: " + ec.l10n.localize("The mirror set is paused: resume it to fetch its repositories"))
            call("update#" + SET, {mirrorSetId, fetchRequestedDate: ec.user.nowTimestamp})
            if (p.startFetches) start()
            return {mirrorSetId}
        },
        // each set in use as its file has it now; a set whose component or file is not there stays as it is
        sync() {
            const {sets} = read()
            const total = {addedCount: 0, droppedCount: 0, problemList: []}
            for (const row of rows(SET)) {
                const listed = sets.get(nameOf(row.componentName, row.setName))
                if (!listed) continue
                const failed = alone(() => {
                    const {added, dropped, problems} = take(row, listed)
                    total.addedCount += added
                    total.droppedCount += dropped
                    total.problemList.push(...problems)
                    if (added || dropped) ec.logger.info(`Git mirror set ${row.mirrorSetId} (${row.setName}): ${added} repositories more, ${dropped} not in its file any more`)
                })
                if (failed) {
                    total.problemList.push(row.setName + ": " + failed)
                    ec.logger.error(`Git mirror set ${row.mirrorSetId} (${row.setName}) is not brought up to date: ${failed}`)
                }
            }
            return total
        },
        // The set goes. A repository it made goes to another set that has it, or is deleted when that was asked, or stays as a
        // mirror like one a person made; one it did not make is left as it is.
        remove(p) {
            const {mirrorSetId} = mustBeInUse(p)
            const result = {deletedCount: 0, keptCount: 0, directoryKeptList: [], problemList: []}
            // no more fetches of it start while its repositories go
            call("update#" + SET, {mirrorSetId, paused: "Y"}, p.deleteRepositories)
            const others = new Map(rows(SET).filter(row => row.mirrorSetId !== mirrorSetId).map(row => [row.mirrorSetId, row]))
            for (const {repositoryId} of Array.from(find(REPOSITORY, {mirrorSetId}).selectField("repositoryId").orderBy("repositoryId").list())) {
                const member = rows(MEMBER, {repositoryId}).find(one => others.has(one.mirrorSetId))
                const heir = member && others.get(member.mirrorSetId)
                if (!heir && p.deleteRepositories) {
                    const failed = alone(() => {
                        const {directoryKept} = call(GIT + "delete#GitRepository", {repositoryId}, true)
                        if (directoryKept) result.directoryKeptList.push(String(directoryKept))
                    })
                    if (!failed) {
                        result.deletedCount++
                        continue
                    }
                    result.problemList.push(repositoryId + ": " + failed)
                    ec.logger.error(`Git mirror set ${mirrorSetId}: ${repositoryId} is not deleted: ${failed}`)
                }
                call("update#" + REPOSITORY, {repositoryId, mirrorSetId: heir ? heir.mirrorSetId : null, ...(heir ? optionsFor(heir, member) : {})})
                result.keptCount++
            }
            find(MEMBER, {mirrorSetId}).deleteAll()
            call("delete#" + SET, {mirrorSetId})
            return result
        },
    }
}

const PERMISSION = "GIT_REPOSITORY_ADMIN"
// `operation` over the components' files, for a holder of the permission or the system (a job)
function execute(operation, parameters) {
    if (!ec.artifactExecution.authzDisabled() && !ec.user.hasPermission(PERMISSION))
        throw denied("PERMISSION_DENIED: " + say("The git mirror sets need ${permission}", {permission: PERMISSION}))
    return operations(componentFiles)[operation](parameters || {})
}
;({execute, operations, keyOf, segmentsOf})
