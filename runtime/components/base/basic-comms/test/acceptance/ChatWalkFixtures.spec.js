// The users and numbers of Chat's browser walks in the acceptance suite (test/acceptance/client: ChatSendLater, ChatInvites,
// ChatPhoneNumbers, ChatSpam, ChatKeepBottom; plans/archive/Comms-Messaging2.md §1 Tests): chat.walk.a and chat.walk.b, with a password of their own,
// a mail account of chat.walk.a's for Compose's walk (ComposeBack), whose SMTP server is never reached (a draft only), and a phone
// number of chat.walk.a's that texts and takes room texts, on an SMS bridge left disabled (nothing is sent: a
// text out fails, as the walks expect), with a pair room of that number already in chat.walk.a's Spam & blocked, as the
// spam filter leaves one. ./moq accept basic-comms runs this spec on its server's scratch database (the suite's server
// specs); for another server:
//     moqui test basic-comms --acceptance --spec ChatWalkFixtures --db existing
// Each row is made only when it is missing. Not demo data, so no production load reaches it.
const PASSWORD = "Harbor-quartz-42!"
const BRIDGE = "CHAT_WALK_SMS"
const OURS = "+15550007000"
const SPAM = "+15552227001"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}

function ensureUser(username, fullName) {
    const existing = sys(() => ec.entity.find("moqui.security.UserAccount").condition("username", username).one())
    const userId =
        existing != null
            ? existing.userId
            : sys(() =>
                  call("org.moqui.impl.UserServices.create#UserAccount", {
                      username,
                      newPassword: PASSWORD,
                      newPasswordVerify: PASSWORD,
                      userFullName: fullName
                  })
              ).userId
    // BasicComms is opened by BASIC_COMMS_USERS, not ALL_USERS; IronStone's Comms, when installed, by BOSS_USERS
    sys(() => {
        for (const group of ["BASIC_COMMS_USERS", "BOSS_USERS"]) {
            if (ec.entity.find("moqui.security.UserGroup").condition("userGroupId", group).count() == 0) continue
            const found = ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", group)
            if (found.condition("userId", userId).count() > 0) continue
            const member = ec.entity.makeValue("moqui.security.UserGroupMember")
            member.setFields({userGroupId: group, userId, fromDate: ec.user.nowTimestamp}, true, null, null)
            member.create()
        }
    })
    return userId
}

spec({stepwise: true})

feature("the walks' users exist with their password", {
    when() {
        return {a: ensureUser("chat.walk.a", "Chat Walk A"), b: ensureUser("chat.walk.b", "Chat Walk B")}
    },
    then({a, b}) {
        a != null
        b != null
    }
})

feature("chat.walk.a has a number that texts and takes room texts, on a disabled SMS bridge", {
    when() {
        const userId = sys(() => ec.entity.find("moqui.security.UserAccount").condition("username", "chat.walk.a").one()).userId
        sys(() => {
            ec.entity
                .makeValue("moqui.chat.ChatBridge")
                .setFields(
                    {
                        chatBridgeId: BRIDGE,
                        typeEnumId: "CbtSms",
                        adapterName: "sms",
                        name: "Chat walk texts",
                        statusId: "CbsDisabled",
                        configJson: JSON.stringify({apiKey: "walk", apiBaseUrl: "http://127.0.0.1:9"})
                    },
                    true,
                    null,
                    null
                )
                .createOrUpdate()
            ec.entity
                .makeValue("moqui.call.PhoneNumber")
                .setFields(
                    {
                        phoneNumber: OURS,
                        messagingBridgeId: BRIDGE,
                        routeTypeEnumId: "PnrUser",
                        routeId: userId,
                        roomTextsEnabled: "Y",
                        description: "Walk line"
                    },
                    true,
                    null,
                    null
                )
                .createOrUpdate()
            if (ec.entity.find("moqui.call.PhoneNumberUser").condition({phoneNumber: OURS, userId}).count() == 0) {
                ec.entity
                    .makeValue("moqui.call.PhoneNumberUser")
                    .setFields({phoneNumber: OURS, userId, fromDate: new Date(Date.now() - 60000)}, true, null, null)
                    .create()
            }
        })
        ec.user.internalLoginUser("chat.walk.a")
        const numbers = sys(() => call("org.moqui.call.SmsServices.find#MyTextNumbers", {})).numberList || []
        return {numbers: Array.from(numbers).map(row => row.phoneNumber)}
    },
    then({numbers}) {
        numbers.includes(OURS)
    }
})

feature("a pair room of chat.walk.a's number is in their Spam & blocked, as the spam filter leaves one", {
    when() {
        ec.user.internalLoginUser("chat.walk.a")
        const opened = sys(() => call("org.moqui.call.SmsServices.open#PairRoom", {toNumber: SPAM, fromNumber: OURS}))
        const userId = ec.user.userId
        sys(() =>
            call("org.moqui.chat.ChatBlockServices.set#MemberFilters", {
                userId,
                chatRoomIdList: [opened.chatRoomId],
                filterEnumId: "CmfSpam",
                replace: true
            })
        )
        const member = sys(() =>
            ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: opened.chatRoomId, userId}).one()
        )
        return {opened, member}
    },
    then({opened, member}) {
        opened.chatRoomId != null
        member.filterEnumId == "CmfSpam"
    }
})

feature("chat.walk.a has a mail account to write drafts from, whose server is never reached", {
    when() {
        const address = "chat.walk.a@example.com"
        ec.user.internalLoginUser("chat.walk.a")
        const userId = ec.user.userId
        const owned = () =>
            Array.from(
                sys(() => ec.entity.find("moqui.basic.email.EmailAccount").condition({emailAddress: address, ownerUserId: userId}).list())
            )
        if (!owned().length)
            sys(() =>
                call("org.moqui.mail.EmailClientServices.create#EmailAccount", {
                    accountKindEnumId: "EakHosted",
                    emailAddress: address,
                    accountName: "Walk mail",
                    smtpHost: "127.0.0.1",
                    smtpPort: "1",
                    smtpStartTls: "N"
                })
            )
        const account = owned()[0]
        const identities = sys(() =>
            ec.entity.find("moqui.basic.email.EmailIdentity").condition("emailAccountId", account.emailAccountId).count()
        )
        return {identities}
    },
    then({identities}) {
        identities > 0
    }
})
