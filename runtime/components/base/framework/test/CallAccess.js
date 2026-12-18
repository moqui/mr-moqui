// Use the Comms app's actual grant for work the call screens register on commit.
// The test runner's synchronous fixture authority does not transfer to a worker.
function grant(userId) {
    ec.entity.makeValue("moqui.security.UserGroupMember")
        .setFields({userGroupId: "BASIC_COMMS_USERS", userId, fromDate: 0}, true, null, null)
        .createOrUpdate()
}

function invoke(name, parameters) {
    ec.artifactExecution.push("component://basic-comms/screen/BasicComms.xml", "AT_XML_SCREEN", "AUTHZA_VIEW", true)
    try {
        // The Calls transitions delegate participant and ownership checks to the service.
        return ec.service.sync().name(name).parameters(parameters || {}).disableAuthz().call() || {}
    } finally {
        ec.artifactExecution.pop()
    }
}
;({grant, invoke})
