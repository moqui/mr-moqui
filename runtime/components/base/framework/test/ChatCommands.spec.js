// Chat commands (plans/archive/Chat-Mesh.md §4.5, docs/tools/Chat-Commands.md; ChatCommandServices, chat_command.rs): a
// user's room with the node, opened by open#NodeRoom; registered commands (help, status) from any local session, with
// the node's answers kept out of the room's snippet; the command line's service and js closed to a line sent with no
// HTTP request (as from XMPP, an API key or a scheduled send), and run, audited once each, when queue#NodeLine found
// the place rule met (the hook's commandLinePlace, which a spec has no browser request to earn: it calls
// handle#NodeLine as the commit hook does); an entity with an encrypted field withheld from any origin; the command
// line refused to a user without SSH_SHELL and a registered command without its permission; a forwarded message never
// run; a line that came in through a bridge whose adapter does not verify its sender refused. The place rule itself is
// the host's access::check (access_tests.rs); the sender rule, the cut and the parsing are
// crates/moqui-core/src/service/chat_command_tests.rs. Run: ./moq test framework --spec ChatCommands
const CMD = "org.moqui.chat.ChatCommandServices."
const CHAT = "org.moqui.chat.ChatServices."
const NODE = "_NODE_"
const PLAIN = "CHAT_CMD_PLAIN"
const NONE = "CHAT_CMD_NONE"
const GROUP = "CHAT_CMD_SPEC"
const BRIDGE = "CHAT_CMD_SPEC_BRIDGE"
const REFUSED = "That is not available here."

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function as(username, name, parameters) {
    ec.user.internalLoginUser(username)
    let out = {}
    let thrown = ""
    try {
        out = ec.service.sync().name(name).parameters(parameters || {}).call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const html = (line) => "<p>" + line.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;") + "</p>"
// the node's answers in the room after message `after`, once the commit hook ran
function answers(room, after) {
    ec.factory.waitWorkerPoolEmpty(50)
    return sys(() => Array.from(ec.entity.find("moqui.chat.ChatEvent").condition("chatRoomId", room).condition("senderUserId", NODE)
        .orderBy("eventSeq").list()).filter(row => Number(row.eventSeq) > after).map(row => String(row.bodyText || "")))
}
// a line from a local session with no HTTP request, and the node's answer to it
function say(username, room, line) {
    const sent = as(username, CHAT + "send#Message", {chatRoomId: room, body: html(line)})
    return answers(room, Number(sent.eventSeq || 0)).join("\n") || "(no answer: " + sent.errors + ")"
}
// a line of userId's whose request met the place rule: the message as send#Message stores it (append#Event, so no hook is
// queued), then the commit hook's call with commandLinePlace, as queue#NodeLine passes it from such a request
function sayHere(userId, room, line) {
    const out = sys(() => ec.service.sync().name(CHAT + "append#Event").parameters({chatRoomId: room, eventTypeEnumId: "CetMessage",
        senderUserId: userId, content: {body: html(line), mentions: [], attachments: [], records: []}, bodyText: line}).call() || {})
    sys(() => ec.service.sync().name(CMD + "handle#NodeLine").parameters({chatRoomId: room, eventSeq: out.eventSeq, commandLinePlace: true}).call())
    ec.message.clearErrors()
    return answers(room, Number(out.eventSeq || 0)).join("\n")
}
const shared = {}

spec({
    stepwise: true,
    setupSpec() {
        // on whatever the test instance's purpose: the command line's switch, as the prompt reads it
        setConf("terminal@command-line", "true")
        sys(() => {
            const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).createOrUpdate()
            make("moqui.security.UserAccount", {userId: PLAIN, username: "chat.cmd.plain", userFullName: "Plain Commander", disabled: "N"})
            make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Chat commands spec"})
            ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                make("moqui.security.ArtifactGroup", {artifactGroupId: GROUP, description: "Chat commands spec"})
                make("moqui.security.ArtifactGroupMember", {artifactGroupId: GROUP, artifactName: "org\\.moqui\\.chat\\.ChatServices\\..*",
                    artifactTypeEnumId: "AT_SERVICE", nameIsPattern: "Y", inheritAuthz: "Y"})
                make("moqui.security.ArtifactAuthz", {artifactAuthzId: GROUP, userGroupId: GROUP, artifactGroupId: GROUP, authzTypeEnumId: "AUTHZT_ALWAYS",
                    authzActionEnumId: "AUTHZA_ALL"})
                make("moqui.security.UserGroupPermission", {userGroupId: GROUP, userPermissionId: "CHAT_COMMAND", fromDate: new Date(Date.now() - 60000)})
                make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: PLAIN, fromDate: new Date(Date.now() - 60000)})
                make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: "EX_JOHN_DOE", fromDate: new Date(Date.now() - 60000)})
                // a user of chat with no CHAT_COMMAND: the chat services only
                make("moqui.security.UserAccount", {userId: NONE, username: "chat.cmd.none", userFullName: "No Commands", disabled: "N"})
                make("moqui.security.UserGroup", {userGroupId: GROUP + "_NONE", description: "Chat commands spec, no commands"})
                make("moqui.security.ArtifactAuthz", {artifactAuthzId: GROUP + "_NONE", userGroupId: GROUP + "_NONE", artifactGroupId: GROUP,
                    authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL"})
                make("moqui.security.UserGroupMember", {userGroupId: GROUP + "_NONE", userId: NONE, fromDate: new Date(Date.now() - 60000)})
            })
            // a bridge with no adapter in this build: its sender is not verified
            make("moqui.chat.ChatBridge", {chatBridgeId: BRIDGE, typeEnumId: "CbtSms", adapterName: "chat-command-spec-missing",
                name: "Spec unverified line", statusId: "CbsDisabled"})
        })
    },
    cleanupSpec() { ec.user.logoutUser() }
})

feature("a user allowed commands opens their room with the node, the same room each time", {
    when() {
        const opened = as("john.doe", CMD + "open#NodeRoom", {})
        const again = as("john.doe", CMD + "open#NodeRoom", {})
        const plain = as("chat.cmd.plain", CMD + "open#NodeRoom", {})
        const members = sys(() => Array.from(ec.entity.find("moqui.chat.ChatRoomMember").condition("chatRoomId", opened.chatRoomId).list())
            .map(row => row.userId).sort())
        const room = sys(() => ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", opened.chatRoomId).one())
        shared.room = opened.chatRoomId
        shared.plainRoom = plain.chatRoomId
        return {opened, again, plain, members, room}
    },
    then({opened, again, plain, members, room}) {
        opened.errors == ""
        opened.chatRoomId != null
        again.chatRoomId == opened.chatRoomId
        again.created === false
        plain.errors == ""
        plain.chatRoomId != opened.chatRoomId
        members.join(",") == ["EX_JOHN_DOE", NODE].sort().join(",")
        room.roomTypeEnumId == "CrtDirect"
    }
})

const auditOf = (room) => sys(() => Array.from(ec.entity.find("moqui.terminal.TerminalSession").condition("kind", "chat")
    .condition("label", "chat room " + room).list()).map(row => ({commandLine: String(row.commandLine), username: row.username,
    clientIp: row.clientIp, exitStatus: Number(row.exitStatus)})))

feature("registered commands from any session; the command line closed to a line sent with no HTTP request; answers kept out of snippets", {
    when() {
        const help = say("john.doe", shared.room, "help")
        const status = say("john.doe", shared.room, "status")
        const js = say("john.doe", shared.room, "js 6 * 7")
        const shell = say("john.doe", shared.room, "sh")
        const unknown = say("john.doe", shared.room, "frobnicate now")
        const room = sys(() => ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", shared.room).one())
        const last = sys(() => ec.entity.find("moqui.chat.ChatEvent").condition("chatRoomId", shared.room).condition("senderUserId", NODE)
            .orderBy("-eventSeq").limit(1).list()[0])
        const audit = auditOf(shared.room)
        // the room followed from another network: a line of a local session and its answer stay here
        const linked = sys(() => {
            const mapping = ec.entity.makeValue("moqui.chat.ChatRoomBridge")
            mapping.setSequencedIdPrimary()
            mapping.setFields({chatRoomId: shared.room, chatBridgeId: BRIDGE, externalRoomId: "follow:spec", directionEnumId: "CrbBoth",
                fromDate: new Date()}, true, null, null).create()
            return mapping
        })
        say("john.doe", shared.room, "status")
        const sent = sys(() => {
            const count = ec.entity.find("moqui.chat.ChatBridgeDelivery").condition("chatRoomId", shared.room).count()
            linked.delete()
            return Number(count)
        })
        return {help, status, js, shell, unknown, snippet: room.lastMessageSnippet, content: JSON.parse(last.contentJson || "{}"),
            audit, sent}
    },
    then({help, status, js, shell, unknown, snippet, content, audit, sent}) {
        sent === 0
        help.includes("status: the server, the instance, and you")
        help.includes("jobs [failed]")
        !help.includes("service <name> [json]")
        status.includes("MR-Moqui")
        status.includes("user john.doe")
        js == REFUSED
        shell.includes("sh is not offered in chat")
        unknown.includes("Unknown command frobnicate")
        // what a command read is in the room only: no snippet in the room list, a push or the search index
        snippet == "Command answer"
        content.privateText === true
        audit.some(row => row.commandLine == "js refused: not from a place or a session the command line is open to" && row.exitStatus === 2)
        audit.some(row => row.commandLine == "status" && row.username == "john.doe" && row.clientIp == "chat" && row.exitStatus === 0)
        audit.some(row => row.commandLine == "frobnicate (unknown)")
    }
})

feature("with the place rule met, service and js run as at the prompt, audited once each; an encrypted field is withheld", {
    when() {
        const before = auditOf(shared.room).length
        const help = sayHere("EX_JOHN_DOE", shared.room, "help")
        const service = sayHere("EX_JOHN_DOE", shared.room, 'service org.moqui.chat.ChatCommandServices.find#ChatCommands {"verb": "jobs"}')
        const js = sayHere("EX_JOHN_DOE", shared.room, "js 6 * 7")
        // ChatBridge.configJson is encrypted: no origin gets it in a chat answer
        const sealed = sayHere("EX_JOHN_DOE", shared.room, "entity moqui.chat.ChatBridge")
        // a view that gives no encrypted field is read as any other
        const view = sayHere("EX_JOHN_DOE", shared.room, 'entity moqui.security.UserGroupAndMember {"userId": "EX_JOHN_DOE"}')
        const audit = auditOf(shared.room).slice(before)
        return {help, service, js, sealed, view, audit}
    },
    then({help, service, js, sealed, view, audit}) {
        help.includes("service <name> [json]")
        service.includes("org.moqui.chat.ChatCommandServices.run#Jobs")
        js.trim() == "42"
        sealed == REFUSED
        view.includes("userGroupId")
        // the prompt's audit, of kind chat, one row a command: the service's name and the code's digest, never its
        // arguments or the code
        audit.filter(row => row.commandLine == "service org.moqui.chat.ChatCommandServices.find#ChatCommands" && row.username == "john.doe"
            && row.clientIp == "chat" && row.exitStatus === 0).length == 1
        audit.filter(row => /^js sha256:[0-9a-f]{64}$/.test(row.commandLine)).length == 1
        audit.filter(row => row.commandLine.startsWith("entity moqui.chat.ChatBridge")).map(row => row.commandLine + " " + row.exitStatus).join()
            == "entity moqui.chat.ChatBridge (refused: an encrypted field) 2"
        !audit.some(row => row.commandLine.includes("6 * 7") || row.commandLine.includes("verb"))
    }
})

feature("the command line is refused to a user without SSH_SHELL, and a registered command without its permission", {
    when() {
        const status = say("chat.cmd.plain", shared.plainRoom, "status")
        const js = sayHere(PLAIN, shared.plainRoom, "js 1 + 1")
        const jobs = say("chat.cmd.plain", shared.plainRoom, "jobs")
        const help = say("chat.cmd.plain", shared.plainRoom, "help")
        return {status, js, jobs, help, audit: auditOf(shared.plainRoom)}
    },
    then({status, js, jobs, help, audit}) {
        status.includes("user chat.cmd.plain")
        js == REFUSED
        // the reason that holds for the user, not the place
        audit.some(row => row.commandLine == "js refused: the command line is not open to the user (SSH_SHELL, terminal@command-line)")
        jobs == REFUSED
        help.includes("status")
        !help.includes("jobs")
        !help.includes("service <name>")
    }
})

feature("only the commit hook runs a line, only the server sends a private text, and a room alone opens nothing", {
    when() {
        const line = as("john.doe", CHAT + "send#Message", {chatRoomId: shared.room, body: html("js 6 * 7")})
        ec.factory.waitWorkerPoolEmpty(50)
        const before = answers(shared.room, Number(line.eventSeq)).length
        // a user's call of handle#NodeLine with the place it would like: not authorized, nothing runs
        const forged = as("john.doe", CMD + "handle#NodeLine", {chatRoomId: shared.room, eventSeq: line.eventSeq, commandLinePlace: true})
        const after = answers(shared.room, Number(line.eventSeq)).length
        const privateText = as("john.doe", CHAT + "send#Message", {chatRoomId: shared.room, body: html("help"), privateText: true})
        // a direct room a user with no CHAT_COMMAND makes with the node: refused once, then not answered
        const room = as("chat.cmd.none", CHAT + "create#Room", {roomTypeEnumId: "CrtDirect", memberUserIdList: [NODE]}).chatRoomId
        const first = say("chat.cmd.none", room, "help")
        const second = say("chat.cmd.none", room, "status")
        return {before, forged, after, privateText, first, second}
    },
    then({before, forged, after, privateText, first, second}) {
        // the line itself, sent with no request, was refused the command line by queue#NodeLine's place
        before == 1
        forged.errors.includes("not authorized")
        after == 1
        privateText.errors.includes("A private text is sent by the server")
        first == REFUSED
        second.startsWith("(no answer")
    }
})

feature("a forwarded message is never a command", {
    when() {
        const made = as("john.doe", CHAT + "create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Chat commands forward source"})
        const source = as("john.doe", CHAT + "send#Message", {chatRoomId: made.chatRoomId, body: html("status")})
        const forward = as("john.doe", CHAT + "send#Message", {chatRoomId: shared.room, forwardOfChatRoomId: made.chatRoomId,
            forwardOfEventSeq: source.eventSeq})
        return {made, source, forward, answers: answers(shared.room, Number(forward.eventSeq || 0))}
    },
    then({made, source, forward, answers}) {
        made.errors == ""
        source.errors == ""
        forward.errors == ""
        forward.eventSeq != null
        answers.length == 0
    }
})

feature("a line that came in through a bridge whose adapter does not verify its sender is refused", {
    when() {
        // as the bridge layer posts a registered address's line (CM3): the user's message, with its CeoInbound mapping
        // written in the same transaction, so the commit hook reads it
        const sent = sys(() => {
            const began = ec.transaction.begin(null)
            try {
                const out = ec.service.sync().name(CHAT + "send#Message").parameters({chatRoomId: shared.room, senderUserId: "EX_JOHN_DOE",
                    body: html("status")}).call() || {}
                const external = ec.entity.makeValue("moqui.chat.ChatEventExternal")
                external.setSequencedIdPrimary()
                external.setFields({chatRoomId: shared.room, eventSeq: out.eventSeq, chatBridgeId: BRIDGE, externalRoomId: "spec-node",
                    externalEventId: "spec-line-1", originEnumId: "CeoInbound", originDate: ec.user.nowTimestamp, createdDate: ec.user.nowTimestamp},
                    true, null, null)
                external.create()
                return out
            } finally {
                ec.transaction.commit(began)
            }
        })
        const answer = answers(shared.room, Number(sent.eventSeq || 0)).join("\n")
        const audit = sys(() => Array.from(ec.entity.find("moqui.terminal.TerminalSession").condition("kind", "chat")
            .condition("clientIp", "chat bridge " + BRIDGE).list()).map(row => String(row.commandLine)))
        return {sent, answer, audit}
    },
    then({sent, answer, audit}) {
        sent.eventSeq != null
        answer == REFUSED
        audit.some(line => line.startsWith("refused: a bridge whose adapter does not verify its sender"))
    }
})
