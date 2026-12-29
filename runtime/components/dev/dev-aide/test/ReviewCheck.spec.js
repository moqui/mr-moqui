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
        right == Array(11).fill(true).join()
        wrong == Array(10).fill(false).join()
    }
})

feature("a wide search is right with three of four facts, each said of its own thing", {
    when() {
        const {planted: {search: {facts}}, factsIn, hoursIn} = evals()
        // the place as a setting or a file: the first name that the fact takes
        const place = where => where.split("|").pop().replace(/\\\\w\+|\\w\+/g, "lib").replace(/\\b|\\/g, "")
        const days = hours => hours.map(one => one % 24 ? `${one} hours` : `${one / 24} days`)
        const line = ([name, hours, where]) => `- \`${name}\`: what it deletes, after ${days(hours).join(", and other things after ")} (${place(where)})`
        const all = facts.map(line)
        // the times of one given to another, and an hour for a day
        const moved = facts.map(([name, , where], at) => line([name, facts[(at + 1) % facts.length][1], where]))
        const table = change => "| Job | After | Where |\n|---|---|---|\n" + facts.map(([name, hours, where]) => `| ${name} | ${change(days(hours).join(", "))} | ${place(where)} |`).join("\n")
        return {all: factsIn(all.join("\n")), most: factsIn(all.slice(3).join("\n")), half: factsIn(all.slice(6).join("\n")),
            moved: factsIn(moved.join("\n")), none: factsIn("It deletes old rows after 30 days."), table: factsIn(table(text => text)),
            hour: factsIn(table(text => text.replace(/\b1 days/g, "1 hour"))), vague: factsIn(all.join("\n").replace(/\([^)]*\)/g, "(the conf)")),
            hours: hoursIn("runs 90, conversations 365 days; a day, 24 hours or one week, at File.js:30 and step-4").join()}
    },
    then({all, most, half, moved, none, table, hour, vague, hours}) {
        all.how == "13 of 13"
        table.how == "13 of 13"
        most.right
        !half.right
        !moved.right
        none.how.startsWith("0 of 13")
        // each of the things that are kept for a day
        hour.how.startsWith("8 of 13")
        !vague.right
        hours == "2160,8760,24,24,168"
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
