// BasicComms, the framework's Comms app (plans/archive/Comms-Framework.md §3, A1): the screens render the same under an app's own
// mount (IronStone's /qapps/Comms, when it is installed) with that app's extensions, and the launcher has one Comms; a
// user with no party (users only) uses the mail settings; the user search leaves out disabled and system accounts; the
// provider hooks answer for the apps the user may open, and a hook nobody declares is unavailable; Settings, Chat apps
// says which app passwords work with XMPP apps; Settings, Chat keeps the people whose calls ring through do not disturb and
// shows a user's mesh radios (BasicCommsMesh.spec.js has the rules). The every-screen render is not a regression test (one sweep per app per
// mode belongs in test/acceptance/).
// Run: ./moq test basic-comms --spec BasicComms
const root = "component://basic-comms/screen/BasicComms.xml"
const webroot = "component://webroot/screen/webroot.xml"
const USER = "BASIC_COMMS_SPEC"
const DISABLED = "BASIC_COMMS_SPEC_OFF"
const bossInstalled = !!ec.resource.getLocationReference("component://mr-boss/screen/Comms.xml")?.getExists()

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
// The owner removes an account through Settings. The worker rechecks the screen grant after commit.
function removeAccount(emailAccountId) {
    ec.artifactExecution.push(root, "AT_XML_SCREEN", "AUTHZA_VIEW", true)
    try {
        call("org.moqui.mail.EmailClientServices.delete#EmailAccount", {emailAccountId, deleteLocalCopies: true})
    } finally {
        ec.artifactExecution.pop()
    }
}
function render(rootLocation, path, mode, parameters) {
    let test = ec.screen.makeTest().rootScreen(rootLocation).renderMode(mode)
    if (mode === "qvt") test = test.withStaticData()
    const str = test.render(path, Object.assign({lastStandalone: "-2"}, parameters || {}), null)
    const output = String(str.output || "")
    ec.message.clearErrors()
    return {
        status: str.status,
        errors: str.errorMessages.join(" | "),
        output,
        broken: /Error rendering|Exception in render/.test(output)
    }
}
function makeUser(userId, username, disabled) {
    sys(() => {
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() == 0) {
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields(
                {userId, username, userFullName: "Basic Comms " + username, disabled: disabled ? "Y" : "N"},
                true,
                null,
                null
            )
            account.create()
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

spec({
    setupSpec() {
        makeUser(USER, "basic.comms.spec", false)
        makeUser(DISABLED, "basic.comms.spec.off", true)
    }
})

feature("a user with no party sees the mail settings, the wizard and no Internal account without an app for it", {
    when() {
        ec.user.internalLoginUser("basic.comms.spec")
        const index = render(root, "Settings/Index", "qvt", {})
        const list = render(root, "Settings/MailAccounts/List", "qvt", {})
        const wizard = render(root, "Settings/MailAccounts/Add/Address", "qvt", {lastStandalone:"-3", fresh: "Y"})
        // as the screens call them: authorized by the app's screen, here by the spec
        const accounts = sys(() => call("org.moqui.comms.MailSettingsServices.get#MailAccountList", {})) || {}
        accounts.errors = ec.message.hasError() ? ec.message.errorsString : ""
        ec.message.clearErrors()
        const providers = sys(() => call("org.moqui.ui.ShellServices.get#Providers", {hook: "inbox-source"})) || {}
        // SMTP alone is not an incoming mailbox. The existing Account render also checks its route back to this mount's Inbox.
        const hosted = sys(() => call("org.moqui.mail.EmailClientServices.create#EmailAccount", {
            accountKindEnumId: "EakHosted", emailAddress: "basic.comms.spec@example.invalid", accountName: "Spec hosted mail",
            statusId: "EasActive", smtpHost: "127.0.0.1", smtpPort: "1", smtpStartTls: "N", smtpSsl: "N"
        })) || {}
        const accountErrors = ec.message.hasError() ? ec.message.errorsString : ""
        ec.message.clearErrors()
        const hostedAccountId = hosted.emailAccountId
        const accountDetail = render(root, "Settings/MailAccounts/Account", "qvt", {lastStandalone:"-3", emailAccountId: hostedAccountId, setup: "done"})
        const shared = sys(() => call("org.moqui.mail.EmailClientServices.create#EmailAccount", {
            accountKindEnumId: "EakShared", emailAddress: "basic.comms.shared@example.invalid", statusId: "EasActive",
            smtpHost: "127.0.0.1", smtpPort: "1", smtpStartTls: "N", smtpSsl: "N"
        })) || {}
        const remote = sys(() => call("org.moqui.mail.EmailClientServices.create#EmailAccount", {
            accountKindEnumId: "EakExternal", emailAddress: "basic.comms.remote@example.invalid", statusId: "EasActive",
            storeHost: "127.0.0.1", storePort: "1", storeProtocol: "imap"
        })) || {}
        const classified = sys(() => call("org.moqui.comms.MailSettingsServices.get#MailAccountList", {})) || {}
        const capabilities = {
            errors: ec.message.hasError() ? ec.message.errorsString : "",
            hosted: classified.accountList?.find(account => account.emailAccountId === hostedAccountId),
            shared: classified.accountList?.find(account => account.emailAccountId === shared.emailAccountId),
            remote: classified.accountList?.find(account => account.emailAccountId === remote.emailAccountId)
        }
        ec.message.clearErrors()
        let refusedSync = {}, refusalThrown = ""
        try { refusedSync = sys(() => call("org.moqui.comms.MailSettingsServices.sync#UserAccounts", {emailAccountId: hostedAccountId})) || {} }
        catch (error) { refusalThrown = String(error.message || error) }
        capabilities.refusedSyncError = refusalThrown + (ec.message.hasError() ? ec.message.errorsString : "")
        capabilities.started = refusedSync.startedList || []
        ec.message.clearErrors()
        // Exercise the actual banner action for first-sync states without another Account render.
        const accountSource = ec.resource.getLocationText("component://basic-comms/screen/BasicComms/Settings/MailAccounts/Account.xml", false)
        const setupBannerAction = /        setupDoneSyncText = [\s\S]*?(?=\n        \/\/ how it signs in:)/.exec(accountSource)?.[0]
        assert.ok(setupBannerAction, "the Account setup banner action exists")
        const setupBannerProblems = []
        for (const scenario of [
            {account: capabilities.remote, expected: "The first sync is under way"},
            {account: Object.assign({}, capabilities.remote, {lastSyncText: "just now"}), expected: "Your mail is ready in the Inbox"},
            {account: Object.assign({}, capabilities.remote, {statusId: "EasError", problemText: "The last sync failed"}), expected: "The last sync failed"},
            {account: Object.assign({}, capabilities.remote, {statusId: "EasPaused", problemText: "Sync is paused"}), expected: "Sync is paused"},
            {account: {hasIncomingServer: false}, expected: "The account is ready"}
        ]) {
            const state = {account: scenario.account, L: text => text, setupDoneSyncText: null}
            runInContext(setupBannerAction, state)
            if (!String(state.setupDoneSyncText).startsWith(scenario.expected)) setupBannerProblems.push(scenario.expected)
            if (scenario.expected !== "The first sync is under way" && String(state.setupDoneSyncText).includes("under way"))
                setupBannerProblems.push("stale first-sync message")
        }
        const inboxLinkProblems = []
        const links = accountDetail.output.match(/<m-link\b[^>]*>[\s\S]*?<\/m-link>/g) || []
        for (const label of ["Open the Inbox", "Open in the Inbox"]) {
            const link = links.find(item => item.includes(label))
            const href = link?.match(/\bhref="([^"]+)"/)?.[1] || ""
            // With BasicComms as this test's root, the same relative destination starts at /Inbox.
            if (!/^\/Inbox(?:\/Mail)?\?/.test(href)) inboxLinkProblems.push(label + ": missing enabled Inbox link")
            const parameters = href.split("?")[1]?.replace(/&amp;/g, "&").split("&") || []
            if (!parameters.includes("account=" + encodeURIComponent(hostedAccountId))) inboxLinkProblems.push(label + ": account not retained")
        }
        // the account is this run's own: its owner deletes it, so a later run starts with no mail account again
        for (const emailAccountId of [hostedAccountId, shared.emailAccountId, remote.emailAccountId])
            if (emailAccountId) removeAccount(emailAccountId)
        const deleteErrors = ec.message.hasError() ? ec.message.errorsString : ""
        ec.message.clearErrors()
        // removed now; each account and its mail are deleted after the call commits, on a service worker
        ec.factory.waitWorkerPoolEmpty(50)
        const accountLeft =sys(() => ec.entity.find("moqui.basic.email.EmailAccount").condition("emailAccountId", hostedAccountId).count())
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const internalShown = Array.from(accounts.accountList || []).some(account => account.isInternal)
        const internalSource = Array.from(providers.providerList || []).length > 0
        return {index, list, wizard, accounts, internalShown, internalSource, accountDetail, hostedAccountId, accountErrors, capabilities, setupBannerProblems, inboxLinkProblems, deleteErrors, accountLeft}
    },
    then({index, list, wizard, accounts, internalShown, internalSource, accountDetail, hostedAccountId, accountErrors, capabilities, setupBannerProblems, inboxLinkProblems, deleteErrors, accountLeft}) {
        index.status == 200
        index.output.includes("Identities and signatures")
        list.status == 200
        !list.broken
        wizard.status == 200
        !wizard.broken
        wizard.output.includes('draft-form="AccountOptions"')
        wizard.output.includes('draft-parameter="emailAccountId"')
        accounts.errors == ""
        accounts.mailAccountCount == 0
        accountErrors == ""
        !!hostedAccountId
        accountDetail.status == 200
        accountDetail.output.includes("Mail gateway")
        !accountDetail.output.includes("Bring in mail from")
        !accountDetail.output.includes("The sync maps the server's folders here")
        accountDetail.output.includes("no external mailbox is synced")
        accountDetail.output.includes("no external provider copy")
        !accountDetail.output.includes("your mail stays with your provider")
        accountDetail.errors == ""
        !accountDetail.broken
        accountDetail.output.includes("Spec hosted mail")
        accountDetail.output.includes("Delivered here")
        accountDetail.output.includes("Outgoing server (SMTP)")
        !accountDetail.output.includes("Waiting for the first sync")
        !accountDetail.output.includes("Sync now")
        capabilities.errors == ""
        capabilities.hosted.deliveredHere
        capabilities.hosted.hasServer
        !capabilities.hosted.hasIncomingServer
        capabilities.hosted.canSend
        capabilities.hosted.serverText.includes("SMTP 127.0.0.1")
        !capabilities.hosted.canSync
        !capabilities.hosted.canPause
        !capabilities.hosted.canResume
        capabilities.shared.deliveredHere
        capabilities.shared.statusLabel == "Delivered here"
        !capabilities.shared.canSync
        capabilities.remote.hasIncomingServer
        !capabilities.remote.deliveredHere
        capabilities.remote.statusLabel == "Waiting for the first sync"
        capabilities.remote.canSync
        capabilities.remote.canPause
        capabilities.refusedSyncError.includes("no incoming mailbox to sync")
        capabilities.started.length == 0
        setupBannerProblems.length == 0
        inboxLinkProblems.length == 0
        deleteErrors == ""
        accountLeft == 0
        // the Internal account is listed only when an app the user may open answers for it
        internalShown == internalSource
    }
})

feature("an .mbox file of one's own Files is imported into a folder of an account one may send from, and only there", {
    requires: ["imap"],
    when() {
        const Mail = "org.moqui.mail.EmailClientServices."
        const account = fields => sys(() => call(Mail + "create#EmailAccount", Object.assign({statusId: "EasActive", smtpHost: "127.0.0.1",
            smtpPort: "1", smtpStartTls: "N", smtpSsl: "N"}, fields))).emailAccountId
        const folderOf = (emailAccountId, folderKindEnumId) => sys(() => ec.entity.find("moqui.basic.email.EmailFolder")
            .condition({emailAccountId, folderKindEnumId}).one()).emailFolderId
        const message = name => `From x@example.invalid Mon Oct 12 10:00:00 2026\r\nFrom: x@example.invalid\r\nSubject: ${name}\r\nMessage-ID: <${name}@example.invalid>\r\n\r\nHello.\r\n\r\n`
        // an account of another user's, which this one may only read
        const readOnly = account({accountKindEnumId: "EakShared", emailAddress: "basic.comms.readonly@example.invalid"})
        const owner = ec.user.userId
        sys(() => ec.entity.makeValue("moqui.basic.email.EmailAccountUser").setSequencedIdPrimary()
            .setAll({emailAccountId: readOnly, userId: USER, permissionEnumId: "EapRead", fromDate: ec.user.nowTimestamp}).create())
        ec.user.internalLoginUser("basic.comms.spec")
        const own = account({accountKindEnumId: "EakHosted", emailAddress: "basic.comms.import@example.invalid", accountName: "Spec old mail"})
        const source = {kind: "drive", path: "old mail.mbox"}
        source.driveId = sys(() => call("org.moqui.resource.FileServices.ensure#PersonalDrive", {})).driveId
        const root_ = sys(() => ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", source.driveId).one()).rootLocation.replace(/\/+$/, "")
        const file = ec.resource.getLocationReference(root_ + "/" + source.path)
        sys(() => file.putText(message("one") + message("two")))
        const fileSource = JSON.stringify(source)
        const archive = folderOf(own, "EfkArchive")
        const count = () => sys(() => ec.entity.find("moqui.basic.email.EmailMessage").condition("emailAccountId", "in", [own, readOnly]).count())
        const post = parameters => {
            const out = ec.screen.makeTest().rootScreen(root).render("Settings/MailAccounts/Import/importFile", parameters, "post")
            ec.message.clearErrors()
            return {errors: out.errorMessages.join(" | "), count: count(), output: String(out.output || "")}
        }
        const out = {archive, folders: [folderOf(own, "EfkInbox"), folderOf(readOnly, "EfkArchive"), folderOf(own, "EfkTrash")],
            qvt: render(root, "Settings/MailAccounts/Import", "qvt", {lastStandalone: "-3", fileSource}),
            tui: render(root, "Settings/MailAccounts/Import", "tui", {lastStandalone: "-3", fileSource}), opened: count(),
            refused: post({fileSource, emailFolderId: folderOf(readOnly, "EfkArchive")}),
            gone: post({fileSource: JSON.stringify({...source, path: "none.mbox"}), emailFolderId: archive}),
            imported: post({fileSource, emailFolderId: archive}), again: post({fileSource, emailFolderId: archive}),
            inArchive: sys(() => ec.entity.find("moqui.basic.email.EmailMessage").condition("emailFolderId", archive).count())}
        sys(() => file.delete())
        removeAccount(own)
        assert.ok(ec.user.internalLoginUser("john.doe"))
        assert.ok(ec.user.userId === owner)
        removeAccount(readOnly)
        ec.message.clearErrors()
        ec.factory.waitWorkerPoolEmpty(50)
        return out
    },
    then({archive, folders, qvt, tui, opened, refused, gone, imported, again, inArchive}) {
        // each names the file and offers the folders of the user's own account, its Archive chosen
        [qvt, tui].every(({errors, broken, output}) => errors === "" && !broken && output.includes("old mail.mbox · ") && output.includes("Spec old mail · Archive"))
        qvt.output.includes(archive) && qvt.output.includes(folders[0]) && !qvt.output.includes(folders[1]) && !qvt.output.includes(folders[2])
        opened == 0
        refused.errors.includes("You may not change the mail") && refused.count == 0
        gone.errors == "This file is not there, or you may not open it." && gone.count == 0
        imported.errors == "" && imported.count == 2 && inArchive == 2
        again.errors == "" && again.count == 2
    }
})

feature("the user search finds active people by name and leaves out disabled and system accounts", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const byName = sys(() => call("org.moqui.comms.CommsServices.search#Users", {term: "basic comms"})).userList
        const agent = sys(() => call("org.moqui.comms.CommsServices.search#Users", {term: "_agent"})).userList
        return {byName, agent}
    },
    then({byName, agent}) {
        byName.map(user => user.id).includes(USER)
        !byName.map(user => user.id).includes(DISABLED)
        agent.length == 0
    }
})

// plans/archive/Comms-Messaging.md §7.2 rule 4: the people whose calls ring through do not disturb (CHAT_DND_ALLOWED, read by
// org.moqui.chat.ChatPushServices.filter#RingUsers), kept beside the hours in Settings, Chat (its qvt render)
feature("the do not disturb allowed list keeps users, not oneself, and Settings Chat lists them by name", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        // the screen's transitions call these as the user (the screen's grant); here directly
        const store = (action, userId) => {
            try {
                sys(() => call("org.moqui.comms.ChatScreenServices.store#DndAllowed", {action, userId}))
                return ""
            } catch (err) {
                return String(err && err.message ? err.message : err)
            } finally {
                ec.message.clearErrors()
            }
        }
        const prefsNow = () => sys(() => call("org.moqui.comms.ChatScreenServices.get#ChatPrefs", {})).prefs
        const added = store("add", USER)
        const again = store("add", USER)
        const self = store("add", ec.user.userId)
        const nobody = store("add", "NO_SUCH_USER")
        const prefs = prefsNow()
        // read receipts to people texting a business RCS number (plans/archive/Comms-Messaging2.md §1): off until chosen
        sys(() => call("org.moqui.comms.ChatScreenServices.store#ChatPrefs", {rcsReadReceipts: "Y"}))
        const rcsOn = prefsNow().rcsReadReceipts
        // a radio of the user's (docs/interfaces/Chat-Mesh.md), linked as the adapter links one: Settings, Chat shows Mesh
        const meshKey = "b1c2d3e4f5a6" + "0".repeat(52)
        const mesh = sys(() => {
            ec.entity.find("moqui.chat.ChatAddress").condition("externalKey", meshKey).condition("thruDate", null).updateAll({thruDate: ec.user.nowTimestamp})
            // a code is made after the user confirmed who they are
            call("org.moqui.sso.RecentAuthServices.reauthenticate#User", {password: "moqui"})
            const code = call("org.moqui.chat.MeshServices.create#LinkCode", {}).linkCode
            return call("org.moqui.chat.MeshServices.link#Address", {externalKey: meshKey, addressName: "Spec handheld", linkCode: code})
        })
        // a number routed to john (plans/archive/JMP-Chat.md J3): Settings, Chat offers its texts through JMP
        const jmpNumber = "+15550009201"
        sys(() => ec.entity.makeValue("moqui.call.PhoneNumber").setAll({phoneNumber: jmpNumber, routeTypeEnumId: "PnrUser", routeId: ec.user.userId}).createOrUpdate())
        const page = render(root, "Settings/Chat", "qvt", {})
        sys(() => ec.entity.find("moqui.call.PhoneNumber").condition("phoneNumber", jmpNumber).deleteAll())
        sys(() => call("org.moqui.chat.MeshServices.unlink#Address", {chatAddressId: mesh.chatAddressId}))
        const removed = store("remove", USER)
        sys(() => call("org.moqui.comms.ChatScreenServices.store#ChatPrefs", {rcsReadReceipts: "N"}))
        const after = prefsNow()
        return {added, again, self, nobody, prefs, rcsOn, page, removed, after}
    },
    then({added, again, self, nobody, prefs, rcsOn, page, removed, after}) {
        added == "" && again == "" && removed == ""
        self.includes("Choose a person") && nobody.includes("Choose a person")
        prefs.dndAllowed.length == 1 && prefs.dndAllowed[0].userId == USER && prefs.dndAllowed[0].name == "Basic Comms basic.comms.spec"
        page.status == 200 && !page.broken
        page.output.includes("Calls that ring through") && page.output.includes("Basic Comms basic.comms.spec")
        // the user's own GroupMe (on unless chat@groupme-self-service is false): not connected, its token form
        page.output.includes("Paste your GroupMe access token") && page.output.includes("Access token")
        // Mesh: the user's radio, its fingerprint, and a code to link another
        page.output.includes("Your radios") && page.output.includes("Spec handheld") && page.output.includes("b1c2 d3e4 f5a6 0000")
        page.output.includes("Get a code")
        // JMP: the user's number, not connected, and where its texts would come from
        page.output.includes("+15550009201") && page.output.includes("Address for JMP") && page.output.includes("Not connected")
        // or at a JID on another server (plans/JMP-Chat2.md JC1): its account's form
        page.output.includes("My JID is on another server") && page.output.includes("Sign in")
        // who on other XMPP servers may write (CHAT_XMPP_REMOTE, federation): contacts by default
        page.output.includes("Messages from other XMPP servers") && page.output.includes("My contacts, and people I have written to")
        prefs.rcsReadReceipts === false && rcsOn === true && after.rcsReadReceipts === false
        page.output.includes("Read receipts to RCS")
        after.dndAllowed.length == 0
    }
})

// plans/archive/Comms-Messaging.md §7.3, Health: System, Push Health (find#PushHealth, PushHealthAdmin) lists each device with
// its counts, a device with pushes of the last day not acknowledged first and marked (its qvt render)
feature("Push Health lists each device with its counts and marks one that acknowledges whose pushes went unacknowledged", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const now = Number(ec.user.nowTimestamp)
        sys(() => {
            if (!ec.entity.find("moqui.security.UserPermission").condition("userPermissionId", "PushHealthAdmin").count())
                ec.entity.makeValue("moqui.security.UserPermission").setAll({userPermissionId: "PushHealthAdmin"}).create()
            if (!ec.entity.find("moqui.security.UserGroupPermission").condition("userGroupId", "ADMIN").condition("userPermissionId", "PushHealthAdmin").count())
                ec.entity.makeValue("moqui.security.UserGroupPermission").setAll({userGroupId: "ADMIN", userPermissionId: "PushHealthAdmin",
                    fromDate: new Date(0)}).create()
            // a phone that acknowledges, and a browser that never acknowledged a push: each with a push of an hour ago unacknowledged
            const devices = [["BC_SPEC_PHONE", "PushFcm", 2], ["BC_SPEC_WEB", "PushWeb", 0]]
            for (const [id, provider, acked] of devices) {
                ec.entity.find("moqui.chat.PushOutbox").condition("webPushSubscriptionId", id).deleteAll()
                ec.entity.find("moqui.security.user.WebPushSubscription").condition("webPushSubscriptionId", id).deleteAll()
                ec.entity.makeValue("moqui.security.user.WebPushSubscription").setAll({webPushSubscriptionId: id, userId: USER,
                    pushProviderEnumId: provider, endpoint: "bc-spec-" + id, endpointHash: "bc-spec-hash-" + id, platform: "android",
                    sentCount: 3, ackedCount: acked, failedCount: 1, lastPushDate: new Date(now - 3600000)}).create()
                ec.entity.makeValue("moqui.chat.PushOutbox").setAll({pushOutboxId: id + "_PUSH", webPushSubscriptionId: id, userId: USER,
                    chatRoomId: "BC_SPEC_ROOM", eventSeq: 1, kindEnumId: "PokMessage", statusId: "PosSent", createdDate: new Date(now - 3600000),
                    sentDate: new Date(now - 3600000)}).create()
            }
        })
        const found = sys(() => call("org.moqui.ui.NotificationServices.find#PushHealth", {}))
        const page = render("component://tools/screen/System.xml", "PushHealth", "qvt", {})
        sys(() => {
            for (const id of ["BC_SPEC_PHONE", "BC_SPEC_WEB"]) {
                ec.entity.find("moqui.chat.PushOutbox").condition("webPushSubscriptionId", id).deleteAll()
                ec.entity.find("moqui.security.user.WebPushSubscription").condition("webPushSubscriptionId", id).deleteAll()
            }
        })
        const list = Array.from(found.deviceList)
        return {device: list.find(device => device.subscriptionId == "BC_SPEC_PHONE"), web: list.find(device => device.subscriptionId == "BC_SPEC_WEB"),
            first: list[0], page}
    },
    then({device, web, first, page}) {
        device.sentCount == 3 && device.ackedCount == 2 && device.failedCount == 1
        device.unackedCount == 1 && device.missedAcks == true && !device.keyed
        // a device that never acknowledged is not alerted on
        web.unackedCount == 1 && web.missedAcks == false && web.acknowledges == false
        first.missedAcks == true
        page.status == 200 && !page.broken
        page.output.includes("Push health") && page.output.includes("Basic Comms basic.comms.spec") && page.output.includes("1 not acknowledged")
    }
})

feature("a hook no app the caller may open declares is unavailable and a hook name that is not one is refused", {
    when() {
        // signed in as no one, who opens no app: every hook has its providers in an app (IronStone declares them all)
        ec.user.logoutUser()
        const none = sys(() => call("org.moqui.ui.ShellServices.call#Providers", {hook: "external-conversation"})) || {}
        let refused = ""
        try {
            sys(() => call("org.moqui.ui.ShellServices.call#Providers", {hook: "not-a-hook"}))
        } catch (err) {
            refused = String(err.message || err)
        }
        refused += ec.message.hasError() ? ec.message.errorsString : ""
        ec.message.clearErrors()
        assert.ok(ec.user.internalLoginUser("john.doe"))
        return {none, refused}
    },
    then({none, refused}) {
        none.unavailable == true
        none.results.length == 0
        refused.includes("not a provider hook")
    }
})

feature("an app that mounts BasicComms shows its screens with its extensions under both mounts, and one Comms in the launcher", {
    when() {
        if (!bossInstalled) return {skip: true}
        // Exercise both mounts with the ordinary app grants, without loading every admin app in shellData.
        assert.ok(ec.user.internalLoginUser("basic.comms.spec"))
        const own = render(root, "Settings/Index", "qvt", {})
        const app = render("component://mr-boss/screen/Comms.xml", "Settings/Index", "qvt", {})
        const shell = JSON.parse(String(ec.screen.makeTest().rootScreen(webroot).render("shellData", {}, null).output || "{}"))
        const appNames = (shell.apps || []).map(found => found.name)
        const inbox =
            sys(() =>
                call("org.moqui.ui.ShellServices.call#Providers", {hook: "inbox-source", parameters: {operation: "accounts"}})
            ) || {}
        const openers = (shell.apps || []).flatMap(found => found.providers?.fileOpeners || [])
        return {own, app, appNames, inbox, openers}
    },
    then({skip, own, app, appNames, inbox, openers}) {
        skip || own.status == 200
        skip || app.status == 200
        // the extension applies by screen location, so through either mount
        skip || own.output.includes("Reading and keys")
        skip || app.output.includes("Reading and keys")
        skip || (appNames.includes("Comms") && !appNames.includes("BasicComms"))
        // a mail file, an event's file and a picture have a screen each to be opened with
        skip || openers.filter(one => one.name === "mail").map(one => [one.url, one.dialog, one.extensions]) ==
            [["/qapps/Comms/Settings/MailAccounts/Import", true, ["eml", "mbox"]]]
        skip || openers.some(one => one.name === "calendar" && one.extensions.includes("ics"))
        skip || openers.filter(one => one.name === "board").map(one => [one.url, one.dialog, one.extensions.includes("heic") && one.extensions.includes("mmd")]) ==
            [["/qapps/Comms/Boards/Board", false, true]]
        skip || inbox.results.map(result => result.sourceId).includes("boss.internal")
        skip || inbox.failedParts.length == 0
    }
})

feature("a phone of one's own is added after a recent sign-in: the page answers who has none with what it asks by, and the terminal says so", {
    when() {
        const previousUser = ec.user.username || "john.doe"
        const phones = () => Number(sys(() => ec.entity.find("moqui.call.SipDevice").condition("userId", USER).count()))
        ec.user.logoutUser()
        ec.user.internalLoginUser("basic.comms.spec")
        const before = phones()
        const out = ec.screen.makeTest().rootScreen(root).render("Settings/PhoneDevices/add", {name: "Desk"}, "post")
        ec.message.clearErrors()
        const asked = {answer: out.jsonObject, header: out.header("X-Moqui-Reauth"), added: phones() - before}
        const terminal = render(root, "Settings/PhoneDevicesTui", "tui", {})
        ec.user.internalLoginUser(previousUser)
        return {asked, terminal}
    },
    then({asked, terminal}) {
        asked.answer.reasonCode == "reauthRequired"
        asked.answer.errors.includes("Confirm it is you")
        asked.header == "required"
        asked.added == 0
        terminal.status == 200 && !terminal.broken
        terminal.output.includes("Confirm it is you")
    }
})

feature("the System Voice screens render in qvt and tui through the System app, and History has Call a number", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const systemRoot = "component://tools/screen/System.xml"
        // a row in each list, so the row dialogs render too
        const voice = (name, parameters) => sys(() => ec.service.sync().name("org.moqui.call.VoiceServices." + name).parameters(parameters).call()) || {}
        const trunk = voice("store#VoiceTrunk", {name: "Render trunk", host: "sip.render.test", emergencyCapable: "Y"}).voiceTrunkId
        const location = voice("store#EmergencyLocation", {name: "Render office", address1: "1 Main St", callbackNumber: "+15550109999"}).emergencyLocationId
        voice("store#PhoneNumber", {phoneNumber: "+15550109999", voiceTrunkId: trunk, routeId: USER, emergencyLocationId: location})
        voice("grant#CallerId", {phoneNumber: "+15550109999", userId: USER})
        voice("store#VoiceUserSetting", {userId: USER, outboundEnabled: "Y"})
        voice("record#AuthFailure", {sourceAddress: "198.51.100.7", username: "render"})
        sys(() => ec.service.sync().name("org.moqui.call.SipDeviceServices.create#SipDevice").parameters({name: "Render phone"}).call())
        // V3: a ring group with a member and a schedule with a holiday
        const handling = (name, parameters) => sys(() => ec.service.sync().name("org.moqui.call.CallHandlingServices." + name).parameters(parameters).call()) || {}
        const group = handling("store#RingGroup", {name: "Render group"})
        handling("store#RingGroupMember", {ringGroupId: group.ringGroupId, userId: USER})
        const hours = handling("store#CommsSchedule", {name: "Render hours", timeZone: "America/Chicago", shared: true})
        handling("store#CommsScheduleRule", {commsScheduleId: hours.commsScheduleId, ruleTypeEnumId: "CsrHoliday", onDate: "2026-12-25", repeatYearly: "Y"})
        ec.message.clearErrors()
        const problems = []
        // V5: an IVR menu with an option and a queue with an agent
        const ivr = (name, parameters) => sys(() => ec.service.sync().name("org.moqui.call.IvrServices." + name).parameters(parameters).call()) || {}
        const menu = ivr("store#IvrMenu", {name: "Render menu"})
        ivr("store#IvrOption", {ivrMenuId: menu.ivrMenuId, digits: "1", targetTypeEnumId: "CtgUser", targetId: USER})
        const queues = (name, parameters) => sys(() => ec.service.sync().name("org.moqui.call.CallQueueServices." + name).parameters(parameters).call()) || {}
        const queue = queues("store#CallQueue", {name: "Render queue"})
        queues("store#CallQueueAgent", {callQueueId: queue.callQueueId, userId: USER})
        ec.message.clearErrors()
        const texts = {Status: "SIP servers", Trunks: "Render trunk", Numbers: "+15550109999", CallerIds: "Let someone call from a number",
            Fraud: "198.51.100.7", Emergency: "Render office", Phones: "Render phone", RingGroups: "Render group", Schedules: "Render hours",
            IvrMenus: "Render menu", Queues: "Render queue", Spam: "bit.ly"}
        for (const [path, text] of Object.entries(texts)) {
            // Spam has no tui template of its own: rendered once, in qvt
            for (const mode of path === "Spam" ? ["qvt"] : ["qvt", "tui"]) {
                const shown = render(systemRoot, "Voice/" + path, mode, {})
                if (shown.status != 200 || shown.broken || !shown.output.includes(text))
                    problems.push(mode + " " + path + ": " + shown.status + " " + shown.errors + " " + shown.output.slice(0, 200))
                // the service takes a limit as plain digits: with a comma in it the form is refused as it was shown
                if (path === "Fraud" && !(shown.output.includes("3600") && !shown.output.includes("3,600"))) problems.push(mode + " Fraud: the block of 3600 seconds is not shown as the service takes it")
            }
        }
        // Reuse these renders with inherited filter context: reset links must really remove it in both modes.
        const historyParameters = {outcome: "voicemail", folder: "trash", heard: "heard", pageIndex: "7"}
        const history = render(root, "Calls/History", "qvt", historyParameters)
        const historyTui = render(root, "Calls/History", "tui", historyParameters)
        const queryOf = url => Object.fromEntries((String(url).split("?")[1] || "").replace(/&amp;/g, "&").split("&").filter(Boolean).map(part => {
            const at = part.indexOf("=")
            return [decodeURIComponent(at < 0 ? part : part.slice(0, at)), decodeURIComponent(at < 0 ? "" : part.slice(at + 1))]
        }))
        const qvtHistoryLinks = Array.from(history.output.matchAll(/<m-link\b[^>]*href="([^"]+)"[^>]*>([\s\S]*?)<\/m-link>/g),
            match => ({text: match[2].replace(/<[^>]*>/g, "").trim(), query: queryOf(match[1])}))
        const tuiHistoryLinks = []
        const collectLinks = node => {
            if (!node || typeof node !== "object") return
            if (node.t === "link") tuiHistoryLinks.push({text: node.text, query: queryOf(node.url)})
            Object.values(node).forEach(collectLinks)
        }
        collectLinks(JSON.parse(historyTui.output))
        const filterLinkProblems = []
        for (const [mode, links] of [["qvt", qvtHistoryLinks], ["tui", tuiHistoryLinks]]) {
            const all = links.filter(link => link.text === "All")
            const overall = all.find(link => !Object.hasOwn(link.query, "outcome"))
            const heardAll = all.find(link => link.query.outcome === "voicemail")
            if (all.length !== 2 || !overall || !heardAll) filterLinkProblems.push(mode + ": both All controls need distinct reset destinations")
            if (overall && ["folder", "heard", "pageIndex"].some(key => Object.hasOwn(overall.query, key))) filterLinkProblems.push(mode + ": overall All retains voicemail filters")
            if (heardAll && (heardAll.query.folder !== "trash" || ["heard", "pageIndex"].some(key => Object.hasOwn(heardAll.query, key)))) filterLinkProblems.push(mode + ": heard All loses the folder or retains the filter/page")
            const inbox = links.find(link => link.text === "Inbox")
            if (!inbox || inbox.query.outcome !== "voicemail" || inbox.query.folder !== "inbox" || inbox.query.heard !== "heard" || Object.hasOwn(inbox.query, "pageIndex")) filterLinkProblems.push(mode + ": Inbox does not leave Trash while retaining the heard filter")
            const unheard = links.find(link => link.text === "Unheard")
            if (!unheard || unheard.query.outcome !== "voicemail" || unheard.query.folder !== "trash" || unheard.query.heard !== "unheard" || Object.hasOwn(unheard.query, "pageIndex")) filterLinkProblems.push(mode + ": Unheard does not reset the page within this folder")
            for (const outcome of ["missed", "placed", "answered"]) {
                const link = links.find(link => link.query.outcome === outcome)
                if (!link || ["folder", "heard", "pageIndex"].some(key => Object.hasOwn(link.query, key))) filterLinkProblems.push(mode + ": " + outcome + " inherits voicemail filters/page")
            }
        }
        // V5: the user's queues (an agent of Render queue), in the browser and the terminal
        ec.user.internalLoginUser("basic.comms.spec")
        const queuesQvt = render(root, "Calls/Queues", "qvt", {})
        const queuesTui = render(root, "Calls/Queues", "tui", {})
        assert.ok(ec.user.internalLoginUser("john.doe"))
        sys(() => {
            ec.entity.find("moqui.call.CallQueueAgent").condition("callQueueId", queue.callQueueId).deleteAll()
            ec.entity.find("moqui.call.CallQueue").condition("callQueueId", queue.callQueueId).deleteAll()
            ec.entity.find("moqui.call.IvrOption").condition("ivrMenuId", menu.ivrMenuId).deleteAll()
            ec.entity.find("moqui.call.IvrMenu").condition("ivrMenuId", menu.ivrMenuId).deleteAll()
        })
        // V3: the user's call handling and the dialer, in the terminal
        const handlingTui = render(root, "Settings/CallHandlingTui", "tui", {})
        const dialerTui = render(root, "Calls/DialerTui", "tui", {text: "Render"})
        return {problems, history, historyTui, filterLinkProblems, handlingTui, dialerTui, queuesQvt, queuesTui}
    },
    then({problems, history, historyTui, filterLinkProblems, handlingTui, dialerTui, queuesQvt, queuesTui}) {
        problems.join("\n") == ""
        filterLinkProblems.join("\n") == ""
        queuesQvt.status == 200
        queuesQvt.output.includes("Render queue")
        queuesTui.output.includes("Render queue")
        !queuesTui.broken
        handlingTui.output.includes("Caller lists")
        !handlingTui.broken
        dialerTui.output.includes("call from the browser")
        !dialerTui.broken
        history.output.includes("Call a number")
        historyTui.output.includes("Call a number")
    }
})

feature("the component calls no Mantle or IronStone service, reads no Mantle entity and names no app component", {
    when() {
        const problems = []
        for (const dir of ["screen", "service", "template", "data"]) {
            const files = []
            const ref = ec.resource.getLocationReference("component://basic-comms/" + dir)
            if (!ref.getExists()) continue
            ref.walkChildTree(files, null)
            for (const file of files) {
                const text = ec.resource.getLocationText(file.location, false) || ""
                const found = text.match(/(mantle|ironstone)\.[a-z.]+\.[A-Z][A-Za-z]+|component:\/\/mr-[a-z]+/g)
                if (found) problems.push(file.location + ": " + Array.from(new Set(found)).join(", "))
            }
        }
        return {problems}
    },
    then({problems}) {
        problems.join("\n") == ""
    }
})

feature("Chat apps gives the XMPP settings, lists the app passwords and offers a new one for XMPP, in qvt and tui", {
    when() {
        ec.user.internalLoginUser("basic.comms.spec")
        sys(() => ec.entity.find("moqui.security.UserAppPassword").condition("userId", USER).deleteAll())
        sys(() => call("org.moqui.impl.UserServices.create#UserAppPassword", {name: "Phone chat", scope: "xmpp"}))
        const served = withConf("xmpp-server@enabled", "true", () => withConf("xmpp-server@domain", "moqui.local", () => ({
            qvt: render(root, "Settings/ChatApps", "qvt", {}),
            tui: render(root, "Settings/ChatApps", "tui", {}),
            settings: sys(() => call("org.moqui.chat.XmppServices.get#ClientSettings", {}))
        })))
        // the terminal renders the sections that show (the qvt page carries both, for the browser to choose); with its
        // switch off XMPP is not set up though a domain is set (plans/archive/Runtime-Config.md §3.2)
        const off = withConf("xmpp-server@enabled", "false", () => withConf("xmpp-server@domain", "moqui.local", () =>
            render(root, "Settings/ChatApps", "tui", {})))
        sys(() => ec.entity.find("moqui.security.UserAppPassword").condition("userId", USER).deleteAll())
        assert.ok(ec.user.internalLoginUser("john.doe"))
        return {served, off}
    },
    then({served, off}) {
        served.qvt.status == 200
        !served.qvt.broken
        served.qvt.output.includes("New app password for XMPP")
        served.qvt.output.includes("basic.comms.spec@moqui.local")
        served.qvt.output.includes("Phone chat")
        served.tui.status == 200
        !served.tui.broken
        served.tui.output.includes("Phone chat")
        served.settings.appPasswordList.length == 1
        served.settings.jid == "basic.comms.spec@moqui.local"
        off.status == 200
        off.output.includes("not set up on this server")
        !off.output.includes("New app password for XMPP")
    }
})


feature("out of office retains user-zone date strings and supplies instants to the static form", {
    expect() {
        const username = "basic.comms.ooo.spec"
        makeUser("BASIC_COMMS_OOO_SPEC", username, false)
        const previousUser = ec.user.username || "john.doe"
        ec.user.internalLoginUser(username)
        ec.user.setTimeZone("America/Chicago")
        const settings = (name, params) => sys(() => call("org.moqui.comms.MailSettingsServices." + name, params || {})) || {}
        let fixtureAccountId = null
        try {
            const account = sys(() => call("org.moqui.mail.EmailClientServices.create#EmailAccount", {
                accountKindEnumId:"EakHosted", emailAddress:"ooo.spec@example.invalid", accountName:"Out of office date fixture", statusId:"EasActive"
            })) || {}
            assert.ok(account.emailAccountId)
            const emailAccountId = account.emailAccountId
            fixtureAccountId = emailAccountId
            const save = (fromDate, thruDate) => settings("store#OutOfOffice", {emailAccountId, enabled:"N", fromDate, thruDate,
                subject:"Date fixture", bodyHtml:"<p>Disabled review reply</p>", replyOncePerDays:"4"})
            assert.equal(save("2026-11-08 09:00", "2026-11-09 09:00").storedCount, 1)
            assert.equal(ec.message.hasError(), false)
            const result = settings("get#OutOfOfficeSettings", {emailAccountId})
            assert.equal(result.reply.fromDate, "2026-11-08 09:00", "existing caller representation is unchanged")
            assert.equal(result.reply.thruDate, "2026-11-09 09:00")
            assert.equal(result.replyTimestamps.fromDate, Date.UTC(2026,10,8,15))
            assert.equal(result.replyTimestamps.thruDate, Date.UTC(2026,10,9,15))
            // Execute the screen's actual mapping without another application render. The host formatter must
            // receive temporal values, not numeric epochs (which it formats as numbers in Standard and TUI).
            const source = ec.resource.getLocationText("component://basic-comms/screen/BasicComms/Settings/OutOfOffice.xml")
            const actions = /<actions>\s*<service-call name="org\.moqui\.comms\.MailSettingsServices\.get#OutOfOfficeSettings"[^>]*\/>\s*<script><!\[CDATA\[([\s\S]*?)\]\]><\/script>/.exec(source)[1]
            const checkFormDates = output => {
                const state = {oooOut:output, oooAccounts:[], hasAccounts:false, selectedAccountId:null,
                    replyForm:{}, statusText:"", isActive:false, hasServer:false, selectedAccount:null, manyAccounts:false}
                runInContext(actions, state)
                assert.equal(ec.l10n.format(state.replyForm.fromDate, "yyyy-MM-dd HH:mm"), output.reply.fromDate)
                assert.equal(ec.l10n.format(state.replyForm.thruDate, "yyyy-MM-dd HH:mm"), output.reply.thruDate)
                for (const name of ["fromDate", "thruDate"]) {
                    if (output.replyTimestamps[name] == null) assert.equal(state.replyForm[name], null)
                    else {
                        assert.ok(state.replyForm[name] instanceof Date, "the screen passes a Date through the host Timestamp bridge")
                        assert.equal(Number(state.replyForm[name]), output.replyTimestamps[name])
                    }
                }
            }
            checkFormDates(result)
            // One screen template and its one actions package, the same boundary used by the static browser client.
            const screen = ec.screen.makeTest().rootScreen(root).renderMode("qvt")
            const page = screen.render("Settings/OutOfOffice", {lastStandalone:"-2",emailAccountId}, null)
            assert.equal(page.status, 200)
            assert.equal(page.errorMessages.length, 0)
            assert.equal(page.header("X-Moqui-Qvt"), "static-template")
            assert.ok(String(page.output).includes("m-date-time"))
            const data = screen.render("Settings/OutOfOffice/actions", {lastStandalone:"-2",emailAccountId}, null)
            assert.equal(data.status, 200)
            assert.equal(data.errorMessages.length, 0)
            const form = data.jsonObject.replyForm
            assert.equal(form.fromDate, String(result.replyTimestamps.fromDate), "static JSON serializes a Timestamp as epoch text")
            assert.equal(form.thruDate, String(result.replyTimestamps.thruDate))
            assert.equal(form.enabled, "N", "the fixture never enables an automatic reply")
            // whether a contact hook answers reaches the screen, which says the contacts audience then means people inside
            assert.equal(typeof result.hasContactHook, "boolean")
            assert.equal(data.jsonObject.hasContactHook, result.hasContactHook)
            assert.ok(String(page.output).includes("No address book is installed for this account"))
            // Local09:00 straddles the fall DST change: it is14:00Z before and15:00Z afterward.
            assert.equal(save("2026-10-31 09:00", "2026-11-02 09:00").storedCount, 1)
            const dst = settings("get#OutOfOfficeSettings", {emailAccountId})
            assert.equal(dst.reply.fromDate, "2026-10-31 09:00")
            assert.equal(dst.reply.thruDate, "2026-11-02 09:00")
            assert.equal(dst.replyTimestamps.fromDate, Date.UTC(2026,9,31,14))
            assert.equal(dst.replyTimestamps.thruDate, Date.UTC(2026,10,2,15))
            checkFormDates(dst)
            assert.equal(save(null, null).storedCount, 1)
            const cleared = settings("get#OutOfOfficeSettings", {emailAccountId})
            assert.equal(cleared.reply.fromDate, "")
            assert.equal(cleared.reply.thruDate, "")
            assert.equal(cleared.replyTimestamps.fromDate, null)
            assert.equal(cleared.replyTimestamps.thruDate, null)
            checkFormDates(cleared)
            // TUI can edit dates and subject, but deliberately omits the read-only HTML fields. Exercise the actual
            // transition's preparation with real services; the one QVT template/actions render above remains enough.
            const prepare = /<transition name="storeReply" method="post">[\s\S]*?<script><!\[CDATA\[([\s\S]*?)\]\]><\/script>/.exec(source)[1]
            const parameters = {emailAccountId, enabled:"N", fromDate:"2026-11-08 09:00", thruDate:"2026-11-09 09:00",
                subject:"Read-only body fixture", replyOncePerDays:"4"}
            assert.equal(settings("store#OutOfOffice", Object.assign({}, parameters, {
                bodyHtml:"<p>Keep <strong>outside</strong> &amp; markup</p>", internalBodyHtml:"<p>Keep inside</p>"
            })).storedCount, 1)
            const original = settings("get#OutOfOfficeSettings", {emailAccountId})
            const prepareAndSave = supplied => {
                const state = {ec:{web:{requestParameters:supplied},service:ec.service,message:ec.message}, emailAccountId,
                    bodyHtml:supplied.bodyHtml ?? null, internalBodyHtml:supplied.internalBodyHtml ?? null}
                sys(() => runInContext(prepare, state))
                assert.equal(ec.message.hasError(), false)
                assert.equal(settings("store#OutOfOffice", Object.assign({}, parameters, supplied, {
                    bodyHtml:state.bodyHtml, internalBodyHtml:state.internalBodyHtml
                })).storedCount, 1)
                return settings("get#OutOfOfficeSettings", {emailAccountId})
            }
            const retained = prepareAndSave({subject:"Subject changed from terminal"})
            assert.equal(retained.reply.bodyHtml, original.reply.bodyHtml)
            assert.equal(retained.reply.internalBodyHtml, original.reply.internalBodyHtml)
            assert.equal(retained.reply.subject, "Subject changed from terminal")
            assert.equal(retained.replyTimestamps.fromDate, Date.UTC(2026,10,8,15))
            assert.equal(retained.replyTimestamps.thruDate, Date.UTC(2026,10,9,15))
            const oneCleared = prepareAndSave({bodyHtml:""})
            assert.equal(oneCleared.reply.bodyHtml, "", "explicit empty body still clears")
            assert.equal(oneCleared.reply.internalBodyHtml, original.reply.internalBodyHtml, "omitted internal HTML stays unchanged")
            const bothCleared = prepareAndSave({bodyHtml:"",internalBodyHtml:""})
            assert.equal(bothCleared.reply.bodyHtml, "")
            assert.equal(bothCleared.reply.internalBodyHtml, "")
        } finally {
            ec.message.clearErrors()
            // the fixture account goes with this run, deleted by its owner while still signed in
            if (fixtureAccountId) removeAccount(fixtureAccountId)
            ec.message.clearErrors()
            ec.user.internalLoginUser(previousUser)
        }
    }
})

feature("the framework's shell counts give the user's unread mail, chat and missed calls, as the shell calls them; another user's are refused", {
    when() {
        ec.user.internalLoginUser("basic.comms.spec")
        // the shell calls the theme's counts service with authorization disabled, for the current user
        const mine = sys(() => ec.service.sync().name("org.moqui.comms.CommsHomeServices.get#ShellCounts").call()) || {}
        let otherErrors = ""
        try {
            ec.service.sync().name("org.moqui.comms.CommsHomeServices.get#ShellCounts").parameter("userId", "EX_JOHN_DOE").call()
            otherErrors = ec.message.errorsString
        } catch (err) {
            otherErrors = String(err.message || err)
        }
        ec.message.clearErrors()
        assert.ok(ec.user.internalLoginUser("john.doe"))
        return {mine, otherErrors}
    },
    then({mine, otherErrors}) {
        Object.keys(mine.counts).sort().join() == "calls,chat,email"
        Object.values(mine.counts).every(value => typeof value == "number")
        mine.failedParts.length == 0
        otherErrors != ""
    }
})

// plans/archive/JMP-Chat.md J7: Settings, JMP account, of a JMP bridge of john's (its commands asked over federation, here off,
// which it says); and System, Voice, Trunks started from JMP's preset (UDP, plain RTP, registering, port 5008)
feature("the JMP account screen says when federation cannot ask JMP, and the Trunks add dialog starts from a profile's preset", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const john = ec.user.userId
        const bridge = "BC_SPEC_JMP"
        sys(() => {
            ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", bridge).deleteAll()
            ec.entity.makeValue("moqui.chat.ChatBridge").setAll({chatBridgeId: bridge, typeEnumId: "CbtSms", adapterName: "sms-jmp",
                name: "JMP spec", ownerUserId: john, statusId: "CbsNotConnected",
                configJson: JSON.stringify({number: "+15550009299", gateway: "cheogram.com"})}).create()
        })
        const account = render(root, "Settings/JmpCommands", "html", {chatBridgeId: bridge})
        const trunks = render("component://tools/screen/System.xml", "Voice/Trunks", "html", {presetProfile: "VppJmp"})
        // the trunk that is saved from it, not in use: the page drawn in place no longer opens the dialog with JMP's settings
        const stored = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").renderMode("tui").render("Voice/Trunks/storeTrunk",
            {name: "Preset trunk", host: "sip.preset.test", providerProfileEnumId: "VppJmp", disabled: "Y"}, "post")
        ec.message.clearErrors()
        sys(() => ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", bridge).deleteAll())
        const saved = sys(() => ec.entity.find("moqui.call.VoiceTrunk").condition("name", "Preset trunk").deleteAll())
        return {account, trunks, stored, saved}
    },
    then({account, trunks, stored, saved}) {
        stored.errorMessages.length == 0 && saved == 1
        JSON.parse(stored.output).screenParameters.presetProfile === ""
        account.status == 200 && !account.broken
        account.output.includes("JMP account") && account.output.includes("could not be listed")
        trunks.status == 200 && !trunks.broken
        trunks.output.includes("starts from JMP") && trunks.output.includes("5008")
    }
})
