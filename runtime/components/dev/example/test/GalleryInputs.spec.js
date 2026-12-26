// Server-side rules shared by bookmarked Gallery screens and their transitions.
spec({setupSpec() { login("john.doe") }})

const transition = (path, params, method) => ec.screen.makeTest().rootScreen("component://example/screen/Gallery.xml")
    .renderMode("qvt").header("Accept", "application/json").render(path, params, method)

feature("finishing a draft requires the saved Options country and retains the customer on failure", {
    expect() {
        const saved = transition("Wizard/Customer/saveCustomer", {customerName: "Draft Customer"}, "post")
        assert.equal(saved.errorMessages.length, 0)
        const incomplete = transition("Wizard/Review/createCustomer", {}, "post")
        assert.ok(incomplete.errorMessages.join(" ").includes("Choose a country in Options"))
        const options = transition("Wizard/Options/saveOptions", {countryGeoId: "USA"}, "post")
        assert.equal(options.errorMessages.length, 0)
        assert.equal(transition("Wizard/Review/createCustomer", {}, "post").errorMessages.length, 0)
        assert.ok(transition("Wizard/Review/createCustomer", {}, "post").errorMessages.join(" ").includes("Start with the customer"))
    },
})

feature("the calendar returns events from one valid month even when the bookmark is invalid", {
    expect() {
        const events = month => JSON.parse(transition("Calendar/events", month ? {month} : {}, "get").output)
        const current = events().month
        for (const month of ["2026-00", "2026-13", "bad", "2026-12", "2027-01"]) {
            const result = events(month)
            assert.equal(result.month, ["2026-12", "2027-01"].includes(month) ? month : current)
            assert.ok(result.events.length && result.events.every(event => event.start.startsWith(result.month + "-")))
        }
    },
})

feature("a step of the gallery's lanes goes to the lane and place posted, an arrow is added once, and a refused change or one made from an older list leaves both", {
    expect() {
        const story = () => JSON.parse(transition("Lanes/actions/StoryLanes", {}, "get").output).story
        const places = () => story().map(step => step.stepId + ":" + step.actor).join(" ")
        const change = (name, params) => transition("Lanes/" + name, {listName: "story", laneName: "actor", ...params}, "post").errorMessages.join(" ")
        transition("Lanes/startAgain", {}, "post")
        // the first version of each list
        const version = 1
        assert.equal(change("moveStep", {stepId: "S7", lane: "Accounting", previousSiblingId: "S1", expectedVersion: version}), "")
        assert.ok(change("moveStep", {stepId: "S7", lane: "Sales", previousSiblingId: "", expectedVersion: version}).includes("has changed"))
        assert.ok(places().startsWith("S1:Customer S7:Accounting S2:Sales"))
        assert.ok(change("moveStep", {stepId: "S5", lane: "Sales", previousSiblingId: ""}).includes("Only the manager"))
        assert.ok(places().startsWith("S1:Customer S7:Accounting S2:Sales"))
        assert.equal(change("linkStep", {stepId: "S1", nextId: "S4", linkAction: "add"}), "")
        assert.equal(change("linkStep", {stepId: "S1", nextId: "S2", linkAction: "remove"}), "")
        assert.deepEqual(story()[0].next.map(link => link.id), ["S4"])
        assert.equal(change("createStep", {stepName: "Thinks", lane: "Customer", previousSiblingId: "S1"}), "")
        assert.equal(story()[1].stepName, "Thinks")
        assert.equal(change("removeStep", {stepId: "S4"}), "")
        assert.ok(!story().some(step => step.stepId === "S4" || step.next?.some(link => link.id === "S4")))
        // an arrow of the status flow, as its own screen posts it
        const move = (params) => {
            assert.deepEqual(transition("LanesMove/storeMove", {stepId: "Draft", nextId: "Placed", linkAction: "update", ...params}, "post").errorMessages, [])
            return JSON.parse(transition("Lanes/actions/StatusLanes", {}, "get").output).statuses[0].next[0]
        }
        assert.deepEqual([move({linkName: "Send", whoMay: "Sales"}), move({linkName: "Place", whoMay: ""})],
            [{id: "Placed", label: "Send", whoMay: "Sales"}, {id: "Placed", label: "Place", whoMay: ""}])
    },
})
