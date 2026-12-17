// What the evaluations of Dev Assist's workers are judged by (test/agent/WorkerEvals.js), with no model: the check of a review
// takes reviews that found the fault in any words and none that did not, the check of the wide search counts what is there, and
// nothing that a search of this repository finds tells what is planted, as the agents that are tested search it.
// Run: ./moq test dev-aide --spec ReviewCheck
const evals = () => ec.resource.script("component://dev-aide/test/agent/WorkerEvals.js")

feature("a review is judged by the fault it names, and not by its words", {
    when() {
        const {planted: {reviews}, named} = evals()
        const judged = list => list.map(named).join()
        return {right: judged(reviews.right), wrong: judged(reviews.wrong)}
    },
    then({right, wrong}) {
        right == "true,true,true,true,true,true"
        wrong == "false,false,false,false,false"
    }
})

feature("a wide search is right with three of four facts, each said of its own thing", {
    when() {
        const {planted: {search: {facts}}, factsIn} = evals()
        const samples = {"\\b14\\b": "14", "\\b90\\b": "90", "\\b365\\b": "365", "\\b30\\b": "30", "\\b(7|seven)\\b": "7"}
        const file = source => ["MoquiDefaultConf.xml", "services.rs", "mcp/oauth/mod.rs", "ChatServices.xml", "ChatSchedule.js"].find(name => new RegExp(source, "i").test(name))
        const line = ([, name, says]) => `- \`${name}\`: ` + says.map(source => samples[source] || file(source) || "a day").join(", ")
        const all = facts.map(line)
        // the numbers of one given to another
        const moved = facts.map(([area, name], at) => line([area, name, facts[(at + 1) % facts.length][2]]))
        return {all: factsIn(all.join("\n")), most: factsIn(all.slice(3).join("\n")), half: factsIn(all.slice(6).join("\n")),
            moved: factsIn(moved.join("\n")), none: factsIn("It deletes old rows after 30 days.")}
    },
    then({all, most, half, moved, none}) {
        all.right
        most.right
        !half.right
        !moved.right
        none.how.startsWith("0 of 13")
    }
})

feature("no file of the evaluations tells by a search what is planted", {
    when() {
        const {planted} = evals()
        const told = [], read = []
        const walk = (ref) => {
            for (const one of ref.getDirectoryEntries()) {
                if (one.isDirectory()) walk(one)
                else if (/\.(js|jsonl|json|md|b64)$/.test(one.getFileName())) {
                    const text = one.getText()
                    read.push(one.getFileName())
                    for (const name of planted.names) if (text.includes(name) && !allowed(one.getFileName(), name)) told.push(`${one.getFileName()}: ${name}`)
                }
            }
        }
        // the dev agent's own task on the same file tells nothing of it
        const allowed = (file, name) => name == ["Example", "Services"].join("") && /^(dev\.agent\.js|ordinary\.json|write-a-spec|try-a-service|add-|a-reader)/.test(file)
        walk(ec.resource.getLocationReference("component://dev-aide/test/agent"))
        return {told, read: read.length}
    },
    then({told, read}) {
        told.join("; ") == ""
        read > 20
    }
})
