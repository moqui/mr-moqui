// Workflow.spec.js observes the committed result after the test runner drains this spec's service workers.
spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    },
    cleanupSpec() {
        ec.artifactExecution.enableAuthz()
    }
})

feature("commit a registered action for the transaction rule", {
    when() {
        const jobName = "WF_SpecExample"
        ec.entity.makeValue("moqui.service.job.ServiceJob")
            .setAll({jobName, serviceName: "example.WorkflowServices.execute#Example"}).create()
        return call("org.moqui.workflow.WorkflowServices.start#Workflow",
            {jobName, requestId: "spec-workflow-committed", input: {recordId: "EX_100"}})
    },
    then(out) {
        out.jobRunId != null
        out.repeated == false
    }
})
