// SEC-AI-87: Tools › Policies stores no rule without a tool pattern: a row with none decides no tool and is left out of
// the agent's policy, so the form and its transition refuse it. A rule has an id of its own and a place unique for its
// agent: a changed place another rule holds trades the two, through free places past the last one (Framework-Comms 2.3).
const POLICY = 'moqui.agent.AgentToolPolicy'
const one = (p) => ec.entity.find(POLICY).condition(p).disableAuthz().one()
const SERVICES = 'org.moqui.agent.AgentAdminServices'
spec({
    cleanup() {
        ec.artifactExecution.disableAuthz()
        ec.entity.find(POLICY).condition('agentId', 'assist').condition('sequenceNum', 'between', [9900, 9999]).deleteAll()
        ec.entity.find(POLICY).condition('agentId', 'assist').condition('toolPattern', 'spec_zero').deleteAll()
        ec.message.clearErrors()
    },
})
feature("a policy rule is stored only with a tool pattern", {
    when() {
        login('john.doe')
        const store = (toolPattern) => {
            const render = screenTest('apps').render('system/Llm/Tools/Policies/storePolicy',
                {agentId: 'assist', sequenceNum: '9901', toolPattern, approvalModeEnumId: 'AgamNever'}, 'post')
            const errors = Array.from(render.errorMessages || [])
            ec.message.clearErrors()
            return errors
        }
        const blank = store('  ')
        const none = one({agentId: 'assist', sequenceNum: 9901})
        const named = store('test_never')
        return {blank, none, named, row: one({agentId: 'assist', sequenceNum: 9901})}
    },
    then({blank, none, named, row}) {
        blank.some(error => error.includes('needs a tool pattern'))
        none == null
        named.length == 0
        row.toolPattern == 'test_never'
        row.agentToolPolicyId != null
    },
})
feature("a rule stored from the form at place 0 is at place 0, not after the last", {
    when() {
        login('john.doe')
        ec.artifactExecution.disableAuthz()
        const taken = one({agentId: 'assist', sequenceNum: 0})
        ec.artifactExecution.enableAuthz()
        const render = screenTest('apps').render('system/Llm/Tools/Policies/storePolicy',
            {agentId: 'assist', sequenceNum: '0', toolPattern: 'spec_zero', approvalModeEnumId: 'AgamNever'}, 'post')
        const errors = Array.from(render.errorMessages || [])
        ec.message.clearErrors()
        return {taken, errors, row: one({agentId: 'assist', toolPattern: 'spec_zero'})}
    },
    then({taken, errors, row}) {
        taken == null
        errors.length == 0
        row.sequenceNum == 0
    },
})

feature("two rules trade places, and no two rules of an agent are at one place", {
    when() {
        login('john.doe')
        const store = (params) => call(`${SERVICES}.store#AgentToolPolicy`, Object.assign({agentId: 'assist'}, params)).agentToolPolicyId
        const wide = store({sequenceNum: 9910, toolPattern: 'spec_swap_*', approvalModeEnumId: 'AgamNever'})
        const exact = store({sequenceNum: 9920, toolPattern: 'spec_swap_tool', approvalModeEnumId: 'AgamPolicy'})
        // the first rule in order whose pattern matches decides
        const winner = () => Array.from(ec.entity.find(POLICY).condition('agentId', 'assist').condition('sequenceNum', 'between', [9900, 9999])
            .orderBy('sequenceNum').disableAuthz().list()).find((rule) =>
                new RegExp('^' + rule.toolPattern.replace(/\*/g, '.*') + '$').test('spec_swap_tool'))?.agentToolPolicyId
        const before = winner()
        // the exact rule asks for the wide one's place: they trade
        store({agentToolPolicyId: exact, sequenceNum: 9910, toolPattern: 'spec_swap_tool', approvalModeEnumId: 'AgamPolicy'})
        const after = winner()
        const places = {wide: one({agentToolPolicyId: wide}).sequenceNum, exact: one({agentToolPolicyId: exact}).sequenceNum}
        ec.message.pushErrors()
        ec.service.sync().name(`${SERVICES}.reorder#AgentToolPolicies`).parameters({agentId: 'assist',
            placeList: [{agentToolPolicyId: wide, sequenceNum: 9930}, {agentToolPolicyId: exact, sequenceNum: 9930}]}).call()
        const duplicate = ec.message.errorsString
        ec.message.clearErrors()
        ec.message.popErrors()
        ec.message.pushErrors()
        ec.service.sync().name(`${SERVICES}.store#AgentToolPolicy`).parameters({agentId: 'assist', sequenceNum: 9910, toolPattern: 'spec_taken'}).call()
        const taken = ec.message.errorsString
        ec.message.clearErrors()
        ec.message.popErrors()
        // the unique index itself, for a writer that goes around the services
        const twin = ec.entity.makeValue(POLICY)
        twin.setSequencedIdPrimary()
        twin.setFields({agentId: 'assist', sequenceNum: 9910, toolPattern: 'spec_twin'}, true, null, null)
        let indexRefused = false
        try { ec.transaction.runRequireNew(10, 'spec twin rule', () => twin.create()) } catch (e) { indexRefused = true }
        ec.message.clearErrors()
        return {wide, exact, before, after, places, duplicate, taken, indexRefused}
    },
    then({wide, exact, before, after, places, duplicate, taken, indexRefused}) {
        before == wide
        after == exact
        places.exact == 9910
        places.wide == 9920
        duplicate.includes('one sequence')
        taken.includes('at that sequence')
        indexRefused == true
    },
})
