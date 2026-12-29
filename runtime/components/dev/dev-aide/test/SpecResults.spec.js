/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// What the last runs of the specs say of a scenario's steps (src/hemp/results.rs, whose own tests have the whole rule), on
// Dev AIDE's scenario Model Data and its spec EntityModeler: the join by the step's tag, the labels, the counts on the
// scenario and the Overview's card, and that a result changes no state (H39). The runtime of a test run is one of its own,
// so the result file written here is no other run's.
// Run: ./moq test dev-aide --spec SpecResults
const hemp = (name, parameters) =>
    ec.service
        .sync()
        .name("org.moqui.devaide.HempServices." + name)
        .parameters(Object.assign({component: "dev-aide"}, parameters))
        .call() || {}
const SPEC = "test/EntityModeler.spec.js"
const RESULT = "runtime://tmp/spec-results/dev-aide/" + SPEC + ".json"
const hashNow = () => ec.resource.digestText(ec.resource.getLocationText("component://dev-aide/" + SPEC, false), "sha256")

// the last result of the spec: features by name, each {outcome, line, hash}
const keep = features => {
    const ran = {date: "2026-12-01T10:00:00.000Z", hash: hashNow(), moqui: "0.1.0 test"}
    const each = Object.entries(features).map(([name, came]) => Object.assign({name}, ran, came))
    ec.resource.getLocationReference(RESULT).putText(JSON.stringify(Object.assign({spec: "dev-aide/" + SPEC, features: each}, ran)))
}
const ENTITY = "the entity view reads an entity with its fields' origin and its table"
const TYPED = "a run needs the table's name typed back"
const EXTEND = "the extend tier never sees a destructive change"
const steps = () => {
    const found = hemp("get#HempScenarios", {scenario: "ModelData"})
    return Object.assign({all: found.file.resultsText}, Object.fromEntries(found.steps.map(step => [step.id, step.result])))
}
const overview = () => ec.service.sync().name("org.moqui.devaide.OverviewServices.get#HempOverview").parameters({component: "dev-aide"}).call()

spec({
    setupSpec() {
        login("john.doe")
    },
    cleanupSpec() {
        ec.resource.getLocationReference(RESULT).delete()
    }
})

feature("a step has what the last run of its features came to, and the worst of them decides", {
    when() {
        keep({
            [ENTITY]: {outcome: "passed", hash: "of an earlier text"},
            [TYPED]: {outcome: "failed", line: "Condition not satisfied: refused"},
            [EXTEND]: {outcome: "passed"}
        })
        const seen = overview()
        return {found: steps(), seen, card: seen.cards.find(card => card.name == "High Level Test Scenario")}
    },
    then({found, seen, card}) {
        found.ctcz7.outcome == "passed"
        found.ctcz7.about == "olderSpec"
        found.ctcz7.note == "older than the spec"
        found.cz5o9.outcome == "failed"
        found.cz5o9.line == "Condition not satisfied: refused"
        found.cz5o9.feature == TYPED
        found.cz5o9.note == ""
        found.czxut.outcomeText == "not run"
        found.all == "7 steps: 1 failed, 1 passed, 5 not run; 1 older than the spec"
        card.coverageText.includes("steps: 1 failed, 1 passed")
        seen.resultsText.startsWith("1 failed, 1 passed")
    }
})

feature("of results that are not about these files the newest shows, an agent's as its copy", {
    when() {
        keep({[ENTITY]: {outcome: "passed", hash: "of an earlier text"}, [EXTEND]: {outcome: "passed"}, [TYPED]: {outcome: "passed"}})
        const run = (moquiOf, outcome) => {
            const row = ec.entity.makeValue("moqui.dev.DevAideSpecRun")
            row.setFields({userId: ec.user.userId, treeHash: "a copy", moquiOf, componentName: "dev-aide", ranDate: ec.user.nowTimestamp,
                featureResults: JSON.stringify({moqui: "0.1.0 test", specs: [{spec: SPEC, hash: hashNow(),
                    features: [{name: ENTITY, outcome}, {name: TYPED, outcome}, {name: EXTEND, outcome}]}]})}, true, null, null)
            row.setSequencedIdPrimary().create()
        }
        const already = ec.artifactExecution.disableAuthz()
        run("server", "failed")
        run("agent", "ignored")
        if (!already) ec.artifactExecution.enableAuthz()
        return steps()
    },
    then(found) {
        found.ctcz7.outcome == "failed"
        found.ctcz7.about == "agentCopy"
        found.ctcz7.note == "an agent's copy"
        // the local run is about these files: a newer one of a copy does not take its place
        found.cz5o9.outcome == "passed"
        found.cz5o9.note == ""
    }
})

// the Overview counts the state of every activity of the component's stories
feature("a result changes no activity's state", {
    when() {
        keep({[TYPED]: {outcome: "failed", line: "Condition not satisfied: refused"}})
        const failed = {overview: overview(), step: steps().cz5o9}
        ec.resource.getLocationReference(RESULT).delete()
        const already = ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.dev.DevAideSpecRun").condition("treeHash", "a copy").deleteAll()
        if (!already) ec.artifactExecution.enableAuthz()
        return {failed, without: overview(), step: steps().cz5o9}
    },
    then({failed, without, step}) {
        failed.step.outcomeText == "failed"
        step.outcomeText == "not run"
        without.resultsText == ""
        without.states.length > 1
        without.states == failed.overview.states
        without.activities == failed.overview.activities
    }
})
