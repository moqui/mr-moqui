// The edge node wizard's test (org.moqui.edge.EdgeServices.test#EdgeSetup), which asks the edge node to take mail, webhooks and calls,
// so it runs in a POST (Next of Apply, and the Test step's own button), never as a page is loaded. Its result waits in the user's
// session (edgeTested) for the Test step, which shows it until the wizard ends or the choices are applied again.
function json(name) {
    try {
        return JSON.parse(ec.web.sessionAttributes[name] || "null")
    } catch (error) {
        return null
    }
}

const kept = () => json("edgeTested")

function run() {
    const choices = json("edgeSetup")
    if (!choices) return
    // the address mail in is checked for: the first chosen account's
    const firstAccount = (choices.emailAccountIds || [])[0]
    const account = firstAccount
        ? ec.entity.find("moqui.basic.email.EmailAccount").condition("emailAccountId", firstAccount).disableAuthz().one()
        : null
    // a probe (Practices-App-Dev §4): a failure is shown, not raised
    let error = ""
    let tested = {}
    ec.message.pushErrors()
    try {
        tested = ec.service.sync().name("org.moqui.edge.EdgeServices.test#EdgeSetup").parameters({
            mailOn: !!choices.mailOn, mailAddress: account?.emailAddress || "",
            systemMail: !!choices.systemMail, emailAccountIds: choices.emailAccountIds || [],
            chatOn: !!choices.chatOn, chatBridgeIds: choices.chatBridgeIds || [],
            passOn: !!choices.passOn, passSites: choices.passSites || [], xmppOn: !!choices.xmppOn,
            callsOn: !!choices.callsOn, sipOn: !!choices.sipOn,
        }).call() || {}
        if (ec.message.hasError()) error = ec.message.getErrorsString()
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
    ec.web.sessionAttributes.edgeTested = JSON.stringify({ error, passed: !error && tested.passed === true,
        testList: Array.from(tested.testList || []).map((test) => ({ label: test.label, message: test.message, ok: test.ok === true,
            checked: test.checked !== false })) })
}

;({ kept, run })
