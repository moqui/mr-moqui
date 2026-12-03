// set#ThreadState's failed targets for an outbox (MD5-5): a target that failed on the server (here an id the database
// cannot take, its read failing) is marked fault: true, which the apps' outbox sends again; one it refused (a store it does
// not know, a message not found) is not, so the outbox does not send it again.
// Run: ./moq test basic-comms --spec InboxStateFaults

spec({
    setupSpec() { login("john.doe") },
})

feature("a target that faulted is marked fault, a refused one is not", {
    allowMessageErrors: true,
    when() {
        const wasDisabled = ec.artifactExecution.disableAuthz()
        let out = {}
        try {
            out = ec.service.sync().name("org.moqui.comms.InboxServices.set#ThreadState").parameters({
                action: "read",
                targetList: [
                    { store: "email", emailMessageId: "INBOX_FAULT\u0000ID" },
                    { store: "elsewhere", threadId: "INBOX_FAULT_OTHER" },
                    { store: "email", emailMessageId: "INBOX_FAULT_NO_SUCH_MESSAGE" },
                ],
            }).call() || {}
        } finally {
            if (!wasDisabled) ec.artifactExecution.enableAuthz()
        }
        ec.message.clearErrors()
        const failed = Array.from(out.failedList || [])
        const of = (key) => failed.find((entry) => entry.key === key) || null
        return {
            count: failed.length,
            faulted: of("email:INBOX_FAULT\u0000ID"),
            unknown: of("elsewhere:INBOX_FAULT_OTHER"),
            missing: of("email:INBOX_FAULT_NO_SUCH_MESSAGE"),
        }
    },
    then({ count, faulted, unknown, missing }) {
        count == 3
        faulted != null && faulted.fault === true
        unknown != null && unknown.fault !== true
        missing != null && missing.fault !== true
    },
})
