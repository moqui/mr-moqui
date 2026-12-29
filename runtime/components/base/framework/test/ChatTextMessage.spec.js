// A plain-text message (ChatServices.send#TextMessage), the chat_post tool an MCP client calls (docs/ai/Connect-Claude.md):
// the text escaped with its paragraphs and lines kept, a thread reply, and refused in an encrypted room and to a
// non-member. The rule for an agent (a room with people from outside) is find#AgentHiddenRooms's: here for a room linked to
// another network's group, and with an MCP call in crates/moqui-llm/src/mcp/tests.rs.
// Run: ./moq test framework --spec ChatTextMessage
const A = "CHAT_TXT_A"
const B = "CHAT_TXT_B"
const C = "CHAT_TXT_C"
const USERS = [A, B, C]
const CHAT = "org.moqui.chat.ChatServices."
const GROUP = "CHAT_TXT_SPEC"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
function as(userId, name, parameters) {
    ec.user.internalLoginUser(username(userId))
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
const make = (entity, fields) => sys(() => ec.entity.makeValue(entity).setFields(fields, true, null, null).createOrUpdate())
const row = (entity, fields) => sys(() => ec.entity.find(entity).condition(fields).one())
const room = (userId, fields) => as(userId, CHAT + "create#Room", Object.assign({roomTypeEnumId: "CrtPrivate"}, fields)).chatRoomId
const shared = {}

spec({
    stepwise: true,
    setupSpec() {
        sys(() => {
            for (const userId of USERS) {
                if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() === 0) {
                    ec.entity.makeValue("moqui.security.UserAccount").setFields({userId, username: username(userId), userFullName: "Txt " + userId.slice(9),
                        disabled: "N"}, true, null, null).create()
                }
            }
        })
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Chat text messages spec"})
        ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
            make("moqui.security.ArtifactGroup", {artifactGroupId: GROUP, description: "Chat text messages spec"})
            make("moqui.security.ArtifactGroupMember", {artifactGroupId: GROUP, artifactName: "org\\.moqui\\.chat\\..*", artifactTypeEnumId: "AT_SERVICE",
                nameIsPattern: "Y", inheritAuthz: "Y"})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: GROUP, userGroupId: GROUP, artifactGroupId: GROUP, authzTypeEnumId: "AUTHZT_ALWAYS",
                authzActionEnumId: "AUTHZA_ALL"})
        })
        for (const userId of USERS) make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId, fromDate: new Date(Date.now() - 86400000)})
        shared.team = room(A, {roomName: "Txt team", memberUserIdList: [B]})
    },
    cleanupSpec() {
        ec.user.logoutUser()
    }
})

feature("plain text is escaped with its paragraphs and lines kept, threads; an encrypted room and a non-member are refused", {
    when() {
        const sent = as(A, CHAT + "send#TextMessage", {chatRoomId: shared.team, text: "  Is a < b & \"c\" > d?\nYes.\n\n\nSecond <b>part</b>  "})
        const reply = as(B, CHAT + "send#TextMessage", {chatRoomId: shared.team, text: "Agreed", threadRootEventSeq: sent.eventSeq})
        const blank = as(A, CHAT + "send#TextMessage", {chatRoomId: shared.team, text: " \n\n "})
        const sealed = as(A, CHAT + "send#TextMessage", {chatRoomId: room(A, {roomName: "Txt sealed", memberUserIdList: [B], encrypted: true}), text: "hi"})
        const outsider = as(C, CHAT + "send#TextMessage", {chatRoomId: shared.team, text: "hi"})
        return {sent, reply, blank, sealed, outsider,
            body: row("moqui.chat.ChatEvent", {chatRoomId: shared.team, eventSeq: sent.eventSeq}).contentJson,
            replyRow: row("moqui.chat.ChatEvent", {chatRoomId: shared.team, eventSeq: reply.eventSeq})}
    },
    then({sent, reply, blank, sealed, outsider, body, replyRow}) {
        sent.errors == ""
        // send#Message's cleaning writes the escaped quotes back as quotes, which text may hold
        JSON.parse(body).body == "<p>Is a &lt; b &amp; \"c\" &gt; d?<br>Yes.</p><p>Second &lt;b&gt;part&lt;/b&gt;</p>"
        reply.errors == ""
        Number(replyRow.threadRootEventSeq) == Number(sent.eventSeq)
        blank.errors.includes("A message needs some text")
        sealed.reasonCode == "encryptedRoom"
        outsider.errors != ""
        outsider.eventSeq == null
    }
})

feature("a room linked to another network's group has people from outside from the link on, before one writes; its other rooms do not", {
    when() {
        const bridge = "CHAT_TXT_BRIDGE"
        make("moqui.chat.ChatBridge", {chatBridgeId: bridge, typeEnumId: "CbtGroupMe", ownerUserId: A})
        const link = (name, fields) => {
            const chatRoomId = room(A, {roomName: "Txt " + name, memberUserIdList: [B]})
            make("moqui.chat.ChatRoomBridge", Object.assign({chatRoomBridgeId: "CHAT_TXT_" + name, chatRoomId, chatBridgeId: bridge,
                externalRoomId: "txt-" + name, directionEnumId: "CrbBoth", fromDate: new Date()}, fields))
            return chatRoomId
        }
        const linked = link("LINKED", {})
        const ended = link("ENDED", {thruDate: new Date()})
        // one member's own link: a radio of B's that follows the room
        const followed = link("FOLLOWED", {memberChatActorId: row("moqui.chat.ChatRoomMember", {chatRoomId: linked, userId: B}).chatActorId})
        const reasons = sys(() => ec.service.sync().name(CHAT + "find#AgentHiddenRooms").parameters({chatRoomIdList: [shared.team, linked, ended, followed],
            forAgent: true, forRead: false}).call()).reasonByRoom
        return {linked, reasons}
    },
    then({linked, reasons}) {
        reasons[linked] == "externalMembers"
        Object.keys(reasons).join() == linked
    }
})
