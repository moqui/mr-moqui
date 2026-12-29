// The paths and the folder walk of the drive file services (org/moqui/resource/DrivePaths.js), and the list of a shared
// folder that uses them (list#PublicShare): the paths below a folder as they are documented, each file in order, and a walk
// that stops at its limits and says so.
// Run: ./moq test framework --spec DrivePaths
const lib = "component://framework/service/org/moqui/resource/DrivePaths.js"

// a folder tree as nested objects: a name with an object is a folder, any other a file
const tree = {
    "a.txt": 1,
    docs: {"b.txt": 1, deep: {"c.txt": 1}},
    photos: {"d.png": 1}
}
const children = path => {
    const folder = path ? path.split("/").reduce((at, name) => at[name], tree) : tree
    return Object.entries(folder).map(([name, value]) => ({name, isFile: typeof value !== "object"}))
}

feature("a path below a drive's or a shared folder's top is cleaned, and one that is not below it is none", {
    when() {
        const {clean, pathWithin, inTrash} = ec.resource.script(lib)
        return {clean, pathWithin, inTrash}
    },
    then({clean, pathWithin, inTrash}) {
        clean("/docs//./b.txt/") == "docs/b.txt"
        pathWithin("docs/b.txt") == "docs/b.txt"
        pathWithin("") == "" && pathWithin(null) == ""
        pathWithin("a..b/c.txt") == "a..b/c.txt"
        pathWithin("docs/../a.txt") == null
        inTrash(".trash/old.txt") && !inTrash("docs/.trash")
    }
})

feature("a folder walk gives each file with its path, and is not whole past a limit", {
    when() {
        const {walkFiles} = ec.resource.script(lib)
        const walk = limits => {
            const files = []
            const whole = walkFiles({
                children,
                onFile: (child, path) => files.length < (limits.maxFiles ?? 100) && !!files.push(path),
                ...limits
            })
            return {files: files.join(" "), whole}
        }
        return {all: walk({}), files: walk({maxFiles: 2}), folders: walk({maxFolders: 2}), exact: walk({maxFolders: 3, maxDepth: 2}),
            depth: walk({maxDepth: 1})}
    },
    then({all, files, folders, exact, depth}) {
        all.whole && all.files == "a.txt docs/b.txt docs/deep/c.txt photos/d.png"
        !files.whole && files.files == "a.txt docs/b.txt"
        !folders.whole
        exact.whole && exact.files == all.files
        // the folders within the depth are all read
        !depth.whole && depth.files == "a.txt docs/b.txt photos/d.png"
    }
})
