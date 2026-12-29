// What a client that keeps data offline relies on (plans/archive/Mobile-Desktop.md MD5): the mail change cursor
// (EmailClientServices.get#MailChanges, the Inbox's mailChanges), requests made once by their clientRef
// (ClientSyncServices, the Inbox's state and Chat's edit and react), conflicts (save#Draft's baseStamp, a state target's
// seen) and files sent in chunks (uploadChunk, uploadStatus, then upload by uploadId), with the jobs that clean them up.
// Run: ./moq test basic-comms --spec BasicCommsSync
const root = "component://basic-comms/screen/BasicComms.xml"
const OWNER = "basic.comms.sync"
const OTHER = "basic.comms.sync.other"
const MESSAGE = "moqui.basic.email.EmailMessage"
const MAIL = "org.moqui.mail.EmailClientServices."
const SYNC = "org.moqui.edge.ClientSyncServices."
// with IronStone installed its inbox source answers the Inbox, and has no change cursor of its own yet
const bossInstalled = !!ec.resource.getLocationReference("component://mr-boss/screen/Comms.xml")?.getExists()
let accountId = null
let identity = null
let inboxId = null
let cursor = 0
const ids = {}

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
// as the screens call them, authorized by the app's screen; each service checks the user itself
function attempt(name, parameters) {
    let out = {}
    let thrown = ""
    try {
        // The send registers a worker. Replay must be authorized by the real app grant.
        if (name.endsWith(".send#Compose") || parameters?.operation === "send#Compose") {
            ec.artifactExecution.push(root, "AT_XML_SCREEN", "AUTHZA_VIEW", true)
            try {
                out = call(name, parameters) || {}
            } finally {
                ec.artifactExecution.pop()
            }
        } else out = sys(() => call(name, parameters || {})) || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
function request(path, parameters, method) {
    const str = ec.screen
        .makeTest()
        .rootScreen(root)
        .render(path, parameters || {}, method || null)
    const output = String(str.output || "")
    ec.message.clearErrors()
    let json = null
    try {
        json = JSON.parse(output)
    } catch (err) {
        json = null
    }
    return {status: str.status, errors: str.errorMessages.join(" | "), json: json || {}}
}
const op = (operation, parameters) =>
    attempt("org.moqui.comms.InboxServices.run#Operation", {operation, parameters: parameters || {}}).result || {}
const changes = (afterSeq, limit) => attempt(MAIL + "get#MailChanges", {afterSeq, limit: limit || 200})
const message = emailMessageId => sys(() => ec.entity.find(MESSAGE).condition("emailMessageId", emailMessageId).one())
const setFields = (emailMessageId, fields) =>
    sys(() => {
        const row = ec.entity.find(MESSAGE).condition("emailMessageId", emailMessageId).one()
        row.setFields(fields, true, null, null)
        row.update()
    })
function makeUser(username) {
    sys(() => {
        const userId = username.replace(/\./g, "_").toUpperCase()
        if (ec.entity.find("moqui.security.UserAccount").condition("username", username).count() == 0) {
            const user = ec.entity.makeValue("moqui.security.UserAccount")
            user.setFields({userId, username, userFullName: "Sync " + username, disabled: "N"}, true, null, null)
            user.create()
        }
        // BasicComms is opened by BASIC_COMMS_USERS, not ALL_USERS; IronStone's Comms, when installed, by BOSS_USERS
        for (const group of ["BASIC_COMMS_USERS", "BOSS_USERS"]) {
            if (ec.entity.find("moqui.security.UserGroup").condition("userGroupId", group).count() == 0) continue
            const found = ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", group)
            if (found.condition("userId", userId).count() > 0) continue
            const member = ec.entity.makeValue("moqui.security.UserGroupMember")
            member.setFields({userGroupId: group, userId, fromDate: ec.user.nowTimestamp}, true, null, null)
            member.create()
        }
    })
}
function makeMessage(subject, rootId) {
    return sys(() => {
        const row = ec.entity.makeValue(MESSAGE)
        row.setSequencedIdPrimary()
        row.setFields(
            {
                emailAccountId: accountId,
                emailFolderId: inboxId,
                subject,
                statusId: "ES_RECEIVED",
                isRead: "N",
                fromAddress: "pat@example.org",
                messageDate: ec.user.nowTimestamp,
                rootEmailMessageId: rootId || null,
                parentEmailMessageId: rootId || null
            },
            true,
            null,
            null
        )
        row.create()
        return row.emailMessageId
    })
}
const draftOf = (clientRef, subject, baseStamp) => ({
    fromValue: identity,
    clientRef,
    toJson: JSON.stringify([{value: "pat@example.org", label: "pat@example.org"}]),
    subject,
    body: "<p>" + subject + "</p>",
    baseStamp
})
const compose = (name, parameters) => attempt("org.moqui.comms.ComposeServices." + name, parameters)
const capture = ec.factory.getTool("MailCapture")
const threadOf = (page, threadId) => Array.from(page.changes || []).find(change => change.threadId === threadId) || null

spec({
    stepwise: true,
    setupSpec() {
        makeUser(OWNER)
        makeUser(OTHER)
        ec.user.internalLoginUser(OWNER)
        accountId = sys(() =>
            call(MAIL + "create#EmailAccount", {
                accountKindEnumId: "EakHosted",
                emailAddress: "sync.owner@example.com",
                accountName: "Sync",
                smtpHost: "127.0.0.1",
                smtpPort: "1",
                smtpStartTls: "N"
            })
        ).emailAccountId
        inboxId = sys(() =>
            ec.entity
                .find("moqui.basic.email.EmailFolder")
                .condition("emailAccountId", accountId)
                .condition("folderKindEnumId", "EfkInbox")
                .one()
        ).emailFolderId
        const row = sys(() => ec.entity.find("moqui.basic.email.EmailIdentity").condition("emailAccountId", accountId).list())[0]
        identity = "identity:" + row.emailIdentityId
        // the chunks of these specs are a few bytes
        setConf("client-sync@upload-min-chunk-bytes", "1")
        capture.enable()
    },
    cleanupSpec() {
        ec.user.setEffectiveTime(null)
        capture.reset()
    }
})

feature("the first read starts the cursor; arrivals then page in the order they committed, one change per thread", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const first = changes(null)
        // a user with no cursor gets no rows; this one has one now
        ids.first = makeMessage("First")
        ids.second = makeMessage("Second")
        ids.third = makeMessage("Third")
        ids.reply = makeMessage("Re: First", ids.first)
        setFields(ids.first, {bccAddresses: "incoming-hidden@example.org"})
        const page1 = changes(first.lastSeq, 2)
        const page2 = changes(page1.lastSeq, 2)
        const screen = request("Inbox/Mail/mailChanges", {afterSeq: String(first.lastSeq), limit: "5"}, null)
        const none = request("Inbox/Mail/mailChanges", {afterSeq: String(page2.lastSeq)}, null)
        cursor = page2.lastSeq
        return {first, page1, page2, screen, none}
    },
    then({first, page1, page2, screen, none}) {
        first.errors == ""
        first.reset == true
        first.changes.length == 0
        page1.errors == ""
        page1.reset == false
        page1.more == true
        page1.changes.map(change => change.threadId).join(",") == [ids.second, ids.third].join(",")
        page1.changes[0].kind == "new"
        page1.changes[0].messages.length == 1
        page1.changes[0].messages[0].isRead == false
        page2.more == false
        page2.changes.length == 1
        page2.changes[0].threadId == ids.first
        page2.changes[0].messages.map(row => row.emailMessageId).join(",") == [ids.first, ids.reply].join(",")
        page2.changes[0].messages[0].recipientList == null
        !JSON.stringify(page2.changes).includes("incoming-hidden@example.org")
        page2.lastSeq > page1.lastSeq
        screen.json.unsupported == undefined
        screen.json.changes.length == 3
        screen.json.reset == false
        // the stores the cursor does not cover: IronStone's internal messages, none of BasicComms'
        JSON.stringify(screen.json.uncoveredStores) == (bossInstalled ? '["internal"]' : "[]")
        none.json.changes.length == 0
        none.json.lastSeq == page2.lastSeq
    }
})

feature("the client config names what the app's inbox source supports offline, in server.features", {
    when() {
        ec.user.internalLoginUser(OWNER)
        // the hosts a server page may reach through the app are the conf's (client-pages), and the contact books
        // (dav-server@contact-services, mr-mantle's) give the phone's contacts sync its address (plans/archive/Comms-Messaging2.md
        // §4), on the same render
        const str = withConf("dav-server@contact-services", "mantle.party.ContactDavServices", () =>
            withConf("client-pages@web-hosts", "api.example.com, *.cdn.example.org", () =>
                ec.screen.makeTest().rootScreen("component://webroot/screen/webroot.xml").render("qapps/clientConfig", {}, null)))
        const errors = str.errorMessages.join(" | ")
        ec.message.clearErrors()
        let json = {}
        try {
            json = JSON.parse(String(str.output || ""))
        } catch (err) {
            json = {}
        }
        const features = (json.server && json.server.features) || {}
        const uncovered = Array.from(features.mailChangesUncovered || []).join(",")
        return {errors, json, features, uncovered}
    },
    then({errors, json, features, uncovered}) {
        errors == ""
        json.server.clientApi == 4
        typeof features == "object"
        features.internalSendRef == (bossInstalled ? true : undefined)
        uncovered == (bossInstalled ? "internal" : "")
        // Maps' savePlace keeps a place once by its clientRef, so the apps may queue one saved offline (plans/archive/Maps-Offline.md §2.5)
        features.placeRef == true
        JSON.stringify(features.webHosts) == '["api.example.com","*.cdn.example.org"]'
        JSON.stringify(features.mediaHosts) == "[]"
        features.contacts.addressBooksUrl.endsWith("/dav/addressbooks/" + OWNER + "/")
    }
})

feature("a state change by clientRef happens once: the retry answers duplicate and changes nothing", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const target = JSON.stringify([{store: "email", threadId: ids.second}])
        const first = request("Inbox/Mail/state", {targetsJson: target, action: "read", clientRef: "sync-read-1"}, "post")
        // made unread elsewhere since: a second effect would read it again
        setFields(ids.second, {isRead: "N"})
        const retry = request("Inbox/Mail/state", {targetsJson: target, action: "read", clientRef: "sync-read-1"}, "post")
        const refs = sys(() =>
            ec.entity.find("moqui.service.OperationReceipt").condition("callerKey", "sync-read-1").list()
        ).length
        const page = changes(cursor)
        cursor = page.lastSeq
        return {first, retry, refs, page, isRead: message(ids.second).isRead}
    },
    then({first, retry, refs, page, isRead}) {
        first.errors == ""
        first.json.updatedCount == 1
        first.json.duplicate == false
        retry.json.duplicate == true
        retry.json.updatedCount == 1
        isRead == "N"
        refs == 1
        page.changes.length == 1
        threadOf(page, ids.second).kind == "state"
        threadOf(page, ids.second).messages[0].isRead == false
    }
})

feature("a queued action whose seen state changed on the server is not done, and says so with the state now", {
    when() {
        ec.user.internalLoginUser(OWNER)
        // read on another device since the client saw it unread
        setFields(ids.third, {isRead: "Y"})
        // the framework's: an app's inbox source checks seen through check#SeenState too
        const out = attempt("org.moqui.comms.InboxServices.set#ThreadState", {
            action: "unread",
            targetList: [
                {store: "email", threadId: ids.third, seen: {isRead: false}},
                {store: "email", threadId: ids.first, seen: {isRead: false}}
            ]
        })
        return {out, third: message(ids.third).isRead}
    },
    then({out, third}) {
        out.updatedCount == 1
        out.failedList.length == 1
        out.failedList[0].key == "email:" + ids.third
        out.failedList[0].reason == "conflict"
        out.failedList[0].current.isRead == true
        third == "Y"
    }
})

feature("deleteForever leaves a tombstone: the thread is deleted with its message removed", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const trashed = op("set#ThreadState", {action: "trash", targetList: [{store: "email", threadId: ids.third}]})
        const moved = changes(cursor)
        const deleted = op("set#ThreadState", {action: "deleteForever", targetList: [{store: "email", threadId: ids.third}]})
        const page = changes(moved.lastSeq)
        cursor = page.lastSeq
        return {trashed, moved, deleted, page, gone: message(ids.third)}
    },
    then({trashed, moved, deleted, page, gone}) {
        trashed.updatedCount == 1
        threadOf(moved, ids.third).kind == "move"
        threadOf(moved, ids.third).messages[0].emailFolderId != inboxId
        deleted.updatedCount == 1
        gone == null
        threadOf(page, ids.third).kind == "delete"
        threadOf(page, ids.third).deleted == true
        threadOf(page, ids.third).removedMessageIds.includes(ids.third)
    }
})

feature("a cursor older than the log kept, past the last change, or not read for too long answers reset", {
    when() {
        ec.user.internalLoginUser(OWNER)
        makeMessage("Fourth")
        const current = changes(cursor)
        const past = changes(current.lastSeq + 5)
        // the log purged before now, its reader active
        sys(() => {
            const state = ec.entity.find("moqui.basic.email.EmailUserState").condition("userId", "BASIC_COMMS_SYNC").one()
            state.set("lastReadDate", Number(ec.user.nowTimestamp) + 86400000)
            // its catch-up window over, as it is long before a purge
            state.set("catchUpFromDate", null)
            state.set("catchUpThruDate", null)
            state.update()
        })
        const purged = sys(() =>
            call(MAIL + "clean#UserMailChanges", {userId: "BASIC_COMMS_SYNC", before: Number(ec.user.nowTimestamp) + 1000})
        )
        const old = changes(cursor)
        const atEnd = changes(current.lastSeq)
        // not read for longer than the log is kept: the cursor and its log go
        const dropped = sys(() =>
            call(MAIL + "clean#UserMailChanges", {
                userId: "BASIC_COMMS_SYNC",
                before: Number(ec.user.nowTimestamp) + 2 * 86400000
            })
        )
        // a dormant cursor notes nothing until it is read again
        const quiet = makeMessage("While dormant")
        const noted = sys(() =>
            ec.entity.find("moqui.basic.email.EmailUserChange").condition("userId", "BASIC_COMMS_SYNC").count()
        )
        const again = changes(current.lastSeq)
        // another device, asleep as long: its cursor is behind the numbers, never caught up by a new sequence
        const stale = changes(cursor)
        const after = changes(again.lastSeq)
        cursor = again.lastSeq
        return {current, past, purged, old, atEnd, dropped, noted, again, stale, after, quiet}
    },
    then({current, past, purged, old, atEnd, dropped, noted, again, stale, after, quiet}) {
        current.changes.length == 1
        current.reset == false
        past.reset == true
        purged.removedCount > 0
        old.reset == true
        old.lastSeq == current.lastSeq
        atEnd.reset == false
        atEnd.changes.length == 0
        dropped.removedCount == 0
        noted == 0
        again.reset == true
        again.lastSeq > current.lastSeq
        stale.reset == true
        after.reset == false
    }
})

feature("a caught-up cursor answers reset when its user is added to an account, and again when removed", {
    when() {
        ec.user.internalLoginUser(OTHER)
        const start = changes(null)
        const caughtUp = changes(start.lastSeq)
        ec.user.internalLoginUser(OWNER)
        const privateDraft = makeMessage("Private draft")
        setFields(privateDraft, {statusId: "ES_DRAFT", bccAddresses: "private@example.org"})
        ec.user.internalLoginUser(OTHER)
        const privatePage = changes(caughtUp.lastSeq)
        ec.user.internalLoginUser(OWNER)
        sys(() =>
            call(MAIL + "add#EmailAccountUser", {
                emailAccountId: accountId,
                userId: "BASIC_COMMS_SYNC_OTHER",
                permissionEnumId: "EapRead"
            })
        )
        ec.user.internalLoginUser(OTHER)
        const added = changes(caughtUp.lastSeq)
        ec.user.internalLoginUser(OWNER)
        setFields(privateDraft, {isRead: "Y"})
        ec.user.internalLoginUser(OTHER)
        const next = changes(added.lastSeq)
        ec.user.internalLoginUser(OWNER)
        sys(() => call(MAIL + "remove#EmailAccountUser", {emailAccountId: accountId, userId: "BASIC_COMMS_SYNC_OTHER"}))
        ec.user.internalLoginUser(OTHER)
        const removed = changes(next.lastSeq)
        return {caughtUp, added, next, removed, privateDraft, privatePage}
    },
    then({caughtUp, added, next, removed, privateDraft, privatePage}) {
        caughtUp.reset == false
        privatePage.changes.length == 0
        added.reset == true
        added.lastSeq > caughtUp.lastSeq
        next.reset == false
        threadOf(next, privateDraft).messages[0].recipientList[0].address == "private@example.org"
        removed.reset == true
        removed.changes.length == 0
    }
})

feature("after a reset, a change a writer committed late without a note is caught up at the next read", {
    when() {
        ec.user.internalLoginUser(OWNER)
        sys(() => call(MAIL + "reset#MailChanges", {userIdList: ["BASIC_COMMS_SYNC"]}))
        const reset = changes(cursor)
        // the late writer: its change is in the row, its note missed (no cursor then)
        const late = makeMessage("Late writer")
        sys(() => ec.entity.find("moqui.basic.email.EmailUserChange").condition("rootEmailMessageId", late).deleteAll())
        const page = changes(reset.lastSeq)
        cursor = page.lastSeq
        return {reset, page, late}
    },
    then({reset, page, late}) {
        reset.reset == true
        page.reset == false
        threadOf(page, late) != null
        threadOf(page, late).messages.length == 1
    }
})

feature("a seen check that finds nothing keeps the request's clientRef, and a message newer than the one seen is a conflict", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const gone = JSON.stringify([{store: "email", threadId: "NO_SUCH_THREAD", seen: {isRead: false}}])
        const first = request("Inbox/Mail/state", {targetsJson: gone, action: "read", clientRef: "sync-gone-1"}, "post")
        const retry = request("Inbox/Mail/state", {targetsJson: gone, action: "read", clientRef: "sync-gone-1"}, "post")
        // a reply came after the client saw the thread: its read does not take the reply unseen
        const reply = makeMessage("Re: Second", ids.second)
        const newer = attempt("org.moqui.comms.InboxServices.set#ThreadState", {
            action: "read",
            targetList: [{store: "email", threadId: ids.second, seen: {latestMessageId: ids.second}}]
        })
        // labels compare only the ones the action changes
        const labels = attempt(MAIL + "check#SeenState", {
            rootEmailMessageId: ids.second,
            seen: {labelIds: ["OTHER_LABEL"]},
            onlyLabelIds: ["L1"]
        })
        const unknown = attempt(MAIL + "check#SeenState", {rootEmailMessageId: "NO_SUCH_THREAD", seen: {isRead: true}})
        return {first, retry, newer, labels, unknown, reply}
    },
    then({first, retry, newer, labels, unknown, reply}) {
        first.errors == ""
        first.json.failedList.length == 1
        retry.json.duplicate == true
        newer.updatedCount == 0
        newer.failedList[0].reason == "conflict"
        newer.failedList[0].current.latestMessageId == reply
        labels.conflict == false
        unknown.errors == ""
        unknown.found == false
    }
})

feature("a queued change the server has already made is done, not a conflict, unless a newer message came", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const thread = makeMessage("Fourth")
        // read online since the client's mirror saw it unread: the read queued offline from the mirror is done
        setFields(thread, {isRead: "Y"})
        const seen = {isRead: false, latestMessageId: thread}
        const read = attempt("org.moqui.comms.InboxServices.set#ThreadState", {
            action: "read",
            targetList: [{store: "email", threadId: thread, seen}]
        })
        // a reply came, and was read: the read still does not take a message the client did not see
        const reply = makeMessage("Re: Fourth", thread)
        setFields(reply, {isRead: "Y"})
        const newer = attempt("org.moqui.comms.InboxServices.set#ThreadState", {
            action: "read",
            targetList: [{store: "email", threadId: thread, seen}]
        })
        return {thread, reply, read, newer}
    },
    then({thread, reply, read, newer}) {
        read.errors == ""
        read.updatedCount == 1
        read.failedList.length == 0
        read.doneKeys[0] == "email:" + thread
        newer.updatedCount == 0
        newer.failedList[0].reason == "conflict"
        newer.failedList[0].current.latestMessageId == reply
    }
})

feature("a draft saved elsewhere since the client's copy is kept: the save answers conflict with the server's draft", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const start = Number(ec.user.nowTimestamp)
        ec.user.setEffectiveTime(start)
        const first = compose("save#ComposeDraft", draftOf("sync-draft-1", "First draft"))
        ec.user.setEffectiveTime(start + 1000)
        const elsewhere = compose("save#ComposeDraft", draftOf("sync-draft-1", "Saved elsewhere", first.draftStamp))
        ec.user.setEffectiveTime(start + 2000)
        const stale = compose("save#ComposeDraft", draftOf("sync-draft-1", "The stale copy", first.draftStamp))
        // a file added keeps the stamp, so the copy that added it still saves
        ids.draft = first.emailMessageId
        const upload = compose("upload#ComposeAttachment", {emailMessageId: ids.draft, contentFile: uploadedFile("a.txt", "A")})
        ec.user.setEffectiveTime(start + 3000)
        const after = compose("save#ComposeDraft", draftOf("sync-draft-1", "After the file", elsewhere.draftStamp))
        const data = compose("get#ComposeData", {emailMessageId: ids.draft})
        // its answer lost: the same save sent again, with the stamp it had, is not a conflict with itself
        ec.user.setEffectiveTime(start + 4000)
        const retried = compose("save#ComposeDraft", draftOf("sync-draft-1", "After the file", elsewhere.draftStamp))
        // by its saveRef too, after a later edit from here changed the content it brings
        ec.user.setEffectiveTime(start + 5000)
        const own = compose(
            "save#ComposeDraft",
            Object.assign(draftOf("sync-draft-1", "Own edit", retried.draftStamp), {saveRef: "sync-save-1"})
        )
        ec.user.setEffectiveTime(start + 6000)
        const ownAgain = compose(
            "save#ComposeDraft",
            Object.assign(draftOf("sync-draft-1", "Own edit again", retried.draftStamp), {saveRef: "sync-save-1"})
        )
        // another save with a stale stamp, its content not the draft's: a conflict
        const notOwn = compose(
            "save#ComposeDraft",
            Object.assign(draftOf("sync-draft-1", "From elsewhere", retried.draftStamp), {saveRef: "sync-save-2"})
        )
        // a send after its save's answer was lost: the draft holds what the send brings, so it goes
        ec.user.setEffectiveTime(start + 7000)
        const second = compose("save#ComposeDraft", draftOf("sync-draft-2", "Sent after a lost save"))
        ec.user.setEffectiveTime(start + 8000)
        const sent = compose(
            "send#Compose",
            Object.assign(draftOf("sync-draft-2", "Sent after a lost save", second.draftStamp - 500), {holdSeconds: 0})
        )
        ec.user.setEffectiveTime(null)
        return {
            first,
            elsewhere,
            stale,
            upload,
            after,
            data,
            retried,
            own,
            ownAgain,
            notOwn,
            sent,
            subject: message(ids.draft).subject
        }
    },
    then({first, elsewhere, stale, upload, after, data, retried, own, ownAgain, notOwn, sent, subject}) {
        sent.errors == ""
        sent.conflict == false
        // claimed in send#Compose's transaction, it goes once that commits (EmailClientServices.send#Draft)
        sent.statusId == "ES_READY"
        sent.sendError == null
        retried.conflict == false
        own.conflict == false
        ownAgain.conflict == false
        notOwn.conflict == true
        subject == "Own edit again"
        first.errors == ""
        first.draftStamp != null
        elsewhere.errors == ""
        elsewhere.conflict == false
        elsewhere.draftStamp != first.draftStamp
        stale.errors == ""
        stale.conflict == true
        stale.emailMessageId == first.emailMessageId
        stale.compose.subject == "Saved elsewhere"
        upload.errors == ""
        after.errors == ""
        after.conflict == false
        data.compose.draftStamp == after.draftStamp
    }
})

feature("a file sent in chunks goes on after a partial and a wrong offset, and the draft takes it by uploadId", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const chunk = (offset, text) =>
            request(
                "Inbox/Compose/uploadChunk",
                {
                    uploadId: "sync-up-1",
                    offset: String(offset),
                    total: "10",
                    fileName: "hello.txt",
                    contentType: "text/plain",
                    chunk: uploadedFile("hello.txt", text)
                },
                "post"
            ).json
        const part = chunk(0, "Hello")
        const status = request("Inbox/Compose/uploadStatus", {uploadId: "sync-up-1"}, null).json
        const again = chunk(0, "Hello")
        const gap = chunk(7, "rld")
        const early = compose("upload#ComposeAttachment", {emailMessageId: ids.draft, uploadId: "sync-up-1"})
        const last = chunk(5, "World")
        const attached = compose("upload#ComposeAttachment", {emailMessageId: ids.draft, uploadId: "sync-up-1"})
        const file = sys(() =>
            ec.entity
                .find("moqui.basic.email.EmailMessageAttachment")
                .condition("emailMessageId", ids.draft)
                .condition("fileName", "hello.txt")
                .one()
        )
        const text = file ? sys(() => ec.resource.getLocationReference(file.attachmentLocation).getText()) : null
        const noted = changes(cursor)
        cursor = noted.lastSeq
        ec.user.internalLoginUser(OTHER)
        const other = attempt(SYNC + "take#Upload", {uploadId: "sync-up-1"})
        const otherStatus = attempt(SYNC + "get#UploadStatus", {uploadId: "sync-up-1"})
        return {part, status, again, gap, early, last, attached, text, other, otherStatus, noted}
    },
    then({part, status, again, gap, early, last, attached, text, other, otherStatus, noted}) {
        threadOf(noted, ids.draft).messages[0].hasAttachment == true
        part.accepted == true
        part.received == 5
        part.complete == false
        status.found == true
        status.received == 5
        again.accepted == false
        again.received == 5
        gap.accepted == false
        gap.received == 5
        early.errors.includes("not complete")
        last.accepted == true
        last.complete == true
        last.received == 10
        attached.errors == ""
        attached.attachmentList.some(file => file.name == "hello.txt")
        text == "HelloWorld"
        other.errors.includes("not found")
        otherStatus.found == false
    }
})

feature("uploads are limited: a small chunk other than the last, and more open uploads than allowed, are refused", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const chunk = (uploadId, text, total) =>
            attempt(SYNC + "upload#Chunk", {uploadId, offset: 0, total, fileName: "x.txt", chunk: uploadedFile("x.txt", text)})
        const small = withConf("client-sync@upload-min-chunk-bytes", "4", () => chunk("sync-small-1", "abc", 10))
        const lastSmall = withConf("client-sync@upload-min-chunk-bytes", "4", () => chunk("sync-small-2", "abc", 3))
        const open = withConf("client-sync@upload-max-count", "1", () => [
            chunk("sync-open-1", "ab", 10),
            chunk("sync-open-2", "ab", 10)
        ])
        const big = withConf("client-sync@upload-max-mb", "1", () => chunk("sync-big-1", "ab", 2 * 1048576))
        return {small, lastSmall, open, big}
    },
    then({small, lastSmall, open, big}) {
        small.errors.includes("at least 4 bytes")
        lastSmall.errors == ""
        lastSmall.complete == true
        open[0].errors == ""
        open[1].errors.includes("At most 1 uploads")
        big.errors.includes("MB of uploads")
    }
})

// The scan of the joined file (docs/security/Attack-Surface-Files.md, "The malware scan"): the EICAR test string is split over
// two chunks, so neither has it. In two halves here too, so that no scanner takes the repository for infected.
feature("with a malware scanner set, an upload is complete only once its joined file passed", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const scanner = ec.factory.getTool("MalwareScanner")
        const EICAR = ["X5O!P%@AP[4\\PZX54(P^)7CC)7}$EICAR", "-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*"]
        const send = (uploadId, parts, only) => {
            const total = parts.join("").length
            let offset = 0
            let out = null
            parts.forEach((text, i) => {
                if (only == null || only === i)
                    out = request(
                        "Inbox/Compose/uploadChunk",
                        {
                            uploadId,
                            offset: String(offset),
                            total: String(total),
                            fileName: "x.bin",
                            chunk: uploadedFile("x.bin", text)
                        },
                        "post"
                    )
                offset += text.length
            })
            return out
        }
        const complete = uploadId => request("Inbox/Compose/uploadStatus", {uploadId}, null).json
        return withConf("client-sync@upload-min-chunk-bytes", "4", () => {
            const scanned = withConf("resource-facade/malware-scan@address", scanner.start(), () => {
                const bad = send("sync-scan-bad", EICAR)
                const badLeft = complete("sync-scan-bad")
                scanner.stop()
                const down = send("sync-scan-ok", ["Hello", "World"])
                const waiting = complete("sync-scan-ok")
                scanner.start()
                // the last chunk again, all of it held
                const again = send("sync-scan-ok", ["Hello", "World"], 1)
                return {bad, badLeft, down, waiting, again}
            })
            const before = scanner.connections()
            const off = send("sync-scan-off", EICAR)
            return Object.assign(scanned, {off, contacted: scanner.connections() - before})
        })
    },
    then({bad, badLeft, down, waiting, again, off, contacted}) {
        bad.errors.includes("the check for malware found something in it")
        !bad.json.complete
        badLeft.found == false
        down.status == 503
        JSON.stringify(down.json).includes("could not be checked for malware just now")
        waiting.found == true && waiting.received == 10 && waiting.complete == false
        again.json.complete == true
        contacted == 0
        off.json.complete == true
    }
})

// v5.0.0-14.2.8 and v5.0.0-5.2.5 (docs/security/proofs/): a mail's attachments come in chunks, and a chunk is no picture and no
// archive, so the joined file is held to the settings. What each takes off or refuses is proved in moqui-core's arrival_tests.rs.
feature("a file sent in chunks is held to the deployer's rules once it is whole", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const block = (name, data) => `\0\0\0${String.fromCharCode(data.length)}${name}${data}crc.`
        const picture = extra => "\x89PNG\r\n\x1a\n" + block("IHDR", "\0\0\0\x01\0\0\0\x01\x08\0\0\0\0") + extra + block("IDAT", "pixel") + block("IEND", "")
        // a tar of one entry of a kind: "0" a file, "2" a symbolic link
        const tar = kind => {
            const head = sum => `b${"\0".repeat(99)}0000644\0${"0000000\0".repeat(2)}${"0".repeat(11)}\0${"0".repeat(11)}\0${sum}${kind}` +
                `${kind === "2" ? "/etc/passwd" : ""}`.padEnd(100, "\0") + "ustar\x0000".padEnd(255, "\0")
            const sum = Array.from(head(" ".repeat(8))).reduce((total, char) => total + char.charCodeAt(0), 0)
            return head(sum.toString(8).padStart(6, "0") + "\0 ") + "\0".repeat(1024)
        }
        const send = (uploadId, text) => {
            const parts = [text.slice(0, 20), text.slice(20)]
            const out = parts.map((part, i) => attempt(SYNC + "upload#Chunk", {uploadId, offset: i * 20, total: text.length,
                fileName: "x.bin", chunk: uploadedFile("x.bin", part, "application/octet-stream", true)})).pop()
            const status = attempt(SYNC + "get#UploadStatus", {uploadId})
            const taken = status.complete ? attempt(SYNC + "take#Upload", {uploadId}) : {}
            return {errors: out.errors, found: status.found, complete: status.complete, size: taken.fileSize}
        }
        const all = at => ({photo: send("sync-photo-" + at, picture(block("tEXt", "Author\0Pat"))), link: send("sync-link-" + at, tar("2")),
            file: send("sync-file-" + at, tar("0"))})
        return withConf("client-sync@upload-min-chunk-bytes", "4", () => ({
            plain: picture("").length,
            off: all("off"),
            on: withConf("resource-facade/uploads@remove-image-metadata", "true", () =>
                withConf("resource-facade/uploads@refuse-archive-links", "true", () => all("on")))
        }))
    },
    then({plain, off, on}) {
        off.photo.complete && off.photo.size > plain
        off.link.complete && off.file.complete
        on.photo.complete && on.photo.size == plain
        on.link.errors.includes("it holds links to other files")
        on.link.found == false
        on.file.complete && on.file.size == off.file.size
    }
})

feature("chat edits and reactions by clientRef happen once; a file in chunks goes to a room", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const room = request("Chat/createRoom", {roomTypeEnumId: "private", roomName: "Sync room"}, "post").json.chatRoomId
        const sent = request("Chat/send", {chatRoomId: room, body: "<p>Hello</p>", clientRef: "sync-chat-1"}, "post").json
        const react = () =>
            request(
                "Chat/react",
                {chatRoomId: room, eventSeq: String(sent.eventSeq), key: "👍", clientRef: "sync-react-1"},
                "post"
            ).json
        const reacted = react()
        const reactedAgain = react()
        const edit = () =>
            request(
                "Chat/edit",
                {chatRoomId: room, eventSeq: String(sent.eventSeq), body: "<p>Hello again</p>", clientRef: "sync-edit-1"},
                "post"
            ).json
        const edited = edit()
        const editedAgain = edit()
        const count = type =>
            sys(() =>
                ec.entity.find("moqui.chat.ChatEvent").condition("chatRoomId", room).condition("eventTypeEnumId", type).count()
            )
        request(
            "Chat/uploadChunk",
            {
                uploadId: "sync-up-2",
                offset: "0",
                total: "4",
                fileName: "note.txt",
                contentType: "text/plain",
                chunk: uploadedFile("note.txt", "Note")
            },
            "post"
        )
        const uploaded = request("Chat/upload", {chatRoomId: room, uploadId: "sync-up-2"}, "post").json
        return {
            reacted,
            reactedAgain,
            edited,
            editedAgain,
            reactions: count("CetReaction"),
            redactions: count("CetRedaction"),
            edits: count("CetEdit"),
            uploaded
        }
    },
    then({reacted, reactedAgain, edited, editedAgain, reactions, redactions, edits, uploaded}) {
        reacted.added == true
        reacted.duplicate == false
        reactedAgain.duplicate == true
        reactedAgain.added == true
        reactions == 1
        redactions == 0
        edited.editEventSeq != null
        editedAgain.duplicate == true
        editedAgain.editEventSeq == edited.editEventSeq
        edits == 1
        uploaded.uploadList.length == 1
        uploaded.uploadList[0].fileName == "note.txt"
        uploaded.uploadList[0].fileSize == 4
    }
})

feature("the jobs clean up: an upload left past its hours, and a clientRef past its days", {
    when() {
        ec.user.internalLoginUser(OWNER)
        const old = Number(ec.user.nowTimestamp) - 3 * 86400000
        sys(() => {
            const upload = ec.entity.find("moqui.basic.client.ClientUpload").condition("uploadId", "sync-up-1").one()
            upload.set("lastChunkDate", old)
            upload.update()
        })
        const uploads = sys(() => call(SYNC + "clean#ClientUploads", {hours: 24}))
        let refs, retained
        const receipt = () => ec.entity.find("moqui.service.OperationReceipt").condition("callerKey", "sync-read-1")
        const expiry = sys(() => ec.user.timestampMillis(receipt().one().expireDate))
        ec.user.setEffectiveTime(expiry + 1)
        try {
            sys(() => call(SYNC + "clean#ClientRequests", {days: 90}))
            retained = sys(() => receipt().count())
            refs = sys(() => call(SYNC + "clean#ClientRequests", {}))
        } finally {
            ec.user.setEffectiveTime(null)
        }
        const status = attempt(SYNC + "get#UploadStatus", {uploadId: "sync-up-1"})
        const kept = attempt(SYNC + "get#UploadStatus", {uploadId: "sync-up-2"})
        const left = sys(() =>
            ec.entity.find("moqui.service.OperationReceipt").condition("callerKey", "sync-read-1").count()
        )
        return {uploads, refs, status, kept, retained, left}
    },
    then({uploads, refs, status, kept, retained, left}) {
        uploads.removedCount == 1
        retained == 1
        refs.removedCount >= 1
        status.found == false
        kept.found == true
        left == 0
    }
})
