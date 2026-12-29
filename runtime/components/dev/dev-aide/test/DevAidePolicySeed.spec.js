// The tool policy rules of the dev agent and its workers are seed-initial (data/DevAideAgentPolicyData.xml,
// DevAideWorkerData.xml): an admin may reorder them, and a
// reload of the component's seed data leaves the order as the admin left it, with no collision on the unique
// AGENT_TOOL_POLICY_SEQ (agentId, sequenceNum) that fixed ids and places loaded over it would hit.
// Run: ./moq test dev-aide --spec DevAidePolicySeed
const POLICY = "moqui.agent.AgentToolPolicy"
const sys = run => {
    const was = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!was) ec.artifactExecution.enableAuthz()
    }
}
const place = id => Number(ec.entity.find(POLICY).condition("agentToolPolicyId", id).useCache(false).one().sequenceNum)
// two updates through a free place, as reorder#AgentToolPolicies does, so the unique index never sees a duplicate
const swap = (a, b) => {
    const [first, second] = [place(a), place(b)]
    ec.entity.find(POLICY).condition("agentToolPolicyId", a).updateAll({sequenceNum: 100000})
    ec.entity.find(POLICY).condition("agentToolPolicyId", b).updateAll({sequenceNum: first})
    ec.entity.find(POLICY).condition("agentToolPolicyId", a).updateAll({sequenceNum: second})
}

const PAIRS = [["DEV_AIDE_10", "DEV_AIDE_20"], ["DEV_EXPLORE_10", "DEV_EXPLORE_20"], ["DEV_REVIEW_10", "DEV_REVIEW_20"]]

spec({
    cleanupSpec() {
        sys(() => {
            for (const [first, second] of PAIRS) if (place(first) != 10) swap(first, second)
        })
    }
})

feature("an admin's reorder of the rules of the dev agent and its workers survives a reload of the component's seed data", {
    when() {
        return sys(() => {
            for (const [first, second] of PAIRS) swap(first, second)
            const messages = [], failures = []
            const loaded = ec.entity.makeDataLoader().componentNameList(["dev-aide"]).dataTypes(["seed"]).load(messages, failures)
            return {loaded, failures, places: PAIRS.map(pair => pair.map(place).join()).join(" ")}
        })
    },
    then({loaded, failures, places}) {
        loaded > 0
        failures.length == 0
        places == "20,10 20,10 20,10"
    }
})
