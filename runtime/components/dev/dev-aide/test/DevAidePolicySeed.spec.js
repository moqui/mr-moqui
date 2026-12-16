// The dev agent's tool policy rules are seed-initial (data/DevAideAgentPolicyData.xml): an admin may reorder them, and a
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

spec({
    cleanupSpec() {
        sys(() => {
            if (place("DEV_AIDE_10") != 10) swap("DEV_AIDE_10", "DEV_AIDE_20")
        })
    }
})

feature("an admin's reorder of the dev agent's rules survives a reload of the component's seed data", {
    when() {
        return sys(() => {
            swap("DEV_AIDE_10", "DEV_AIDE_20")
            const messages = [], failures = []
            const loaded = ec.entity.makeDataLoader().componentNameList(["dev-aide"]).dataTypes(["seed"]).load(messages, failures)
            return {loaded, failures, first: place("DEV_AIDE_10"), second: place("DEV_AIDE_20")}
        })
    },
    then({loaded, failures, first, second}) {
        loaded > 0
        failures.length == 0
        first == 20
        second == 10
    }
})
