// Ask Assist from a reply. The message and attachment are checked together on every use, even if
// the bytes are still in storage. Run ./moq accept basic-comms --spec AssistMessageDocuments
const P = "ACC_ASSIST_MAIL"
const owner = P + "_OWNER"
const other = P + "_OTHER"
const location = "dbresource://email/" + P + "/reply/figures.txt"
const source = {kind: "mail", store: "email", attachmentId: P}
function system(action) {
    const off = ec.artifactExecution.disableAuthz()
    try { return action() } finally { if (!off) ec.artifactExecution.enableAuthz() }
}
function make(name, fields) {
    const row = ec.entity.makeValue(name)
    row.setFields(fields, true, null, null)
    row.create()
}
function open(username) {
    ec.user.internalLoginUser(username)
    ec.artifactExecution.enableAuthz()
    try { return call("org.moqui.resource.DocumentSourceServices.open#DocumentSource", {source}) }
    finally { ec.user.logoutUser() }
}
function listed(username, thread, simulatedPage = false) {
    ec.user.internalLoginUser(username)
    ec.artifactExecution.enableAuthz()
    ec.message.pushErrors()
    try {
        if (simulatedPage) return agentTool("/apps/BasicComms/Inbox/Mail?thread=" + thread, "mail_attachments", {thread})
        // The screen supplies the inherited service grant. Still run under the actual mailbox user.
        ec.artifactExecution.push("component://basic-comms/screen/BasicComms.xml", "AT_XML_SCREEN", "AUTHZA_VIEW", true)
        try {
            return ec.resource.script("component://framework/service/org/moqui/resource/DocumentSources.js").mailAttachments(thread)
        } finally {
            ec.artifactExecution.pop()
        }
    } catch (e) {
        if (username === owner) throw e
        return {refused: true}
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
        ec.user.logoutUser()
    }
}
spec({
    setupSpec() {
        system(() => {
            make("moqui.security.UserGroup", {userGroupId: P, description: "Documents"})
            make("moqui.security.UserGroupPermission", {userGroupPermissionId: P, userGroupId: P, userPermissionId: "AgentUse", fromDate: 0})
            for (const userId of [owner, other]) {
                make("moqui.security.UserAccount", {userId, username: userId, userFullName: userId})
                for (const userGroupId of [P, "BASIC_COMMS_USERS"])
                    if (ec.entity.find("moqui.security.UserGroup").condition("userGroupId", userGroupId).count())
                        make("moqui.security.UserGroupMember", {userGroupId, userId, fromDate: 0})
            }
            make("moqui.basic.email.EmailAccount", {emailAccountId: P, ownerUserId: owner, accountKindEnumId: "EakHosted",
                emailAddress: "assist.spec@example.com", accountName: "Test mail", statusId: "EasActive"})
            make("moqui.basic.email.EmailFolder", {emailFolderId: P, emailAccountId: P, folderName: "Inbox", folderPath: "INBOX",
                folderKindEnumId: "EfkInbox", subscribed: "Y", sequenceNum: 1})
            for (const emailMessageId of [P, P + "_REPLY"])
                make("moqui.basic.email.EmailMessage", {emailMessageId, rootEmailMessageId: P, emailAccountId: P, emailFolderId: P,
                    statusId: "ES_RECEIVED", fromAddress: "pat@example.org", toAddresses: "assist.spec@example.com",
                    subject: "Figures", body: "See attached", contentType: "text/plain", messageDate: ec.user.nowTimestamp,
                    receivedDate: ec.user.nowTimestamp, isRead: "N", messageId: "<" + emailMessageId + "@example.org>"})
            ec.resource.getLocationReference(location).putText("Figures")
            make("moqui.basic.email.EmailMessageAttachment", {emailMessageAttachmentId: P, emailMessageId: P + "_REPLY",
                attachmentLocation: location, fileName: "figures.txt", contentType: "text/plain", fileSize: 7})
        })
    }
})
feature("only the mailbox owner can read the reply attachment until the message is removed", {
    when() {
        const thread = "email:" + P
        const files = listed(owner, thread)
        const noPage = listed(owner, thread, true)
        const denied = listed(other, thread)
        const mine = open(owner)
        const theirs = open(other)
        system(() => {
            ec.entity.find("moqui.basic.email.EmailMessageAttachment").condition("emailMessageAttachmentId", P).deleteAll()
            ec.entity.find("moqui.basic.email.EmailMessage").condition("emailMessageId", P + "_REPLY").deleteAll()
        })
        return {files, noPage, denied, mine, theirs, removed: open(owner), after: listed(owner, thread)}
    },
    then({files, noPage, denied, mine, theirs, removed, after}) {
        files.attachments.length == 1
        files.attachments[0].name == "figures.txt"
        files.attachments[0].message == "email:" + P + "_REPLY"
        !JSON.stringify(files).includes("See attached") && !JSON.stringify(files).includes("dbresource")
        noPage.attachments.length == 0
        denied.refused || denied.attachments.length == 0
        after.attachments.length == 0
        mine.fileName == "figures.txt" && mine.location == null
        Array.from(mine.contentBytes).length == 7
        theirs.reasonCode == "unavailable"
        removed.reasonCode == "unavailable"
    }
})
