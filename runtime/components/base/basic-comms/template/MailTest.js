// The test of a mail account's servers (org.moqui.comms.MailSettingsServices.test#MailAccount) signs in to them and sets an account in
// error back to active, so it runs in a transition's POST, never as a page is loaded. Its result waits in the user's session
// for the page the POST goes back to: the wizard's Test step (WIZARD), which reads it each time it shows, and the account's
// own page (ACCOUNT), which shows it once. One result for each of the two, the last one; it holds no password.
const WIZARD = "mailTestWizard"
const ACCOUNT = "mailTestAccount"

// Call it with the account's save committed (a transition with begin-transaction="false"): a server that is slow to answer
// then holds no transaction, and takes no save back.
function run(slot, emailAccountId) {
    ec.message.pushErrors()
    let result = null
    let error = null
    try {
        result = ec.service.sync().name("org.moqui.comms.MailSettingsServices.test#MailAccount").parameter("emailAccountId", emailAccountId).call()
        if (ec.message.hasError()) error = ec.message.getErrorsString()
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
    ec.web.sessionAttributes[slot] = JSON.stringify({ emailAccountId, error, result: error ? null : result })
}

// The account's last result, {error, result}, or null: none, or another account's.
function kept(slot, emailAccountId) {
    const last = JSON.parse(ec.web?.sessionAttributes?.get(slot) || "null")
    return last && last.emailAccountId === emailAccountId ? last : null
}

function take(slot, emailAccountId) {
    const last = kept(slot, emailAccountId)
    if (last) ec.web.sessionAttributes.remove(slot)
    return last
}

;({ WIZARD, ACCOUNT, run, kept, take })
