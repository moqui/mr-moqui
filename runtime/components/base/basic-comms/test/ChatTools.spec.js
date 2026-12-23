// What an agent does in chat (framework org/moqui/chat/ChatTools.js, the agent-tools of BasicComms/Chat.xml), as a user of two
// rooms: the rooms it may read, with no word of an encrypted one or of one with a person from outside, in lists, counts,
// searches and refusals; what is not given of a message that was removed, disappears or is someone's the user blocked; reading
// that marks nothing read; and a text, an answer, a reaction and a pin told with who reads them before they are sent.
// Run: ./moq test basic-comms --spec ChatTools
const page = "/apps/BasicComms/Chat"
const CHAT = "org.moqui.chat.ChatServices."
const [ANA, BEN, CAT, EXT] = ["CHAT_TOOLS_ANA", "CHAT_TOOLS_BEN", "CHAT_TOOLS_CAT", "CHAT_TOOLS_EXT"]
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try { return run() } finally { if (!wasDisabled) ec.artifactExecution.enableAuthz() }
}
const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).createOrUpdate()
const as = (userId, name, parameters) => { ec.user.internalLoginUser(username(userId)); try { return sys(() => call(CHAT + name, parameters)) } finally { ec.user.internalLoginUser(username(ANA)) } }
const tool = (name, parameters, options, at) => { try { return agentTool(page + (at || ""), name, parameters, options) } catch (e) { return {refused: String(e.message).split("\n    at")[0]} } }
const told = (parameters, at) => { const text = tool("chat_send", parameters, {preview: true}, at); return text.refused || text }
const event = (chatRoomId, eventSeq) => sys(() => ec.entity.find("moqui.chat.ChatEvent").condition({chatRoomId, eventSeq}).one())
const rooms = {}

spec({
    stepwise: true,
    setupSpec() {
        sys(() => {
            const past = new Date(Date.now() - 86400000)
            make("moqui.security.UserGroup", {userGroupId: "CHAT_TOOLS_EXT", description: "Chat tools spec"})
            make("moqui.security.UserGroupPermission", {userGroupId: "CHAT_TOOLS_EXT", userPermissionId: "EXTERNAL_USER", fromDate: past})
            for (const userId of [ANA, BEN, CAT, EXT]) {
                make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: userId.slice(11, 12) + userId.slice(12).toLowerCase() + " Tools", disabled: "N", timeZone: "US/Central"})
                for (const userGroupId of ["BASIC_COMMS_USERS"].concat(userId === EXT ? ["CHAT_TOOLS_EXT"] : [])) make("moqui.security.UserGroupMember", {userGroupId, userId, fromDate: past})
            }
        })
        rooms.team = as(ANA, "create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Tools team", memberUserIdList: [BEN, CAT]}).chatRoomId
        rooms.hall = as(BEN, "create#Room", {roomTypeEnumId: "CrtPublic", roomName: "Tools hall"}).chatRoomId
        rooms.sealed = as(BEN, "create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Tools sealed", memberUserIdList: [ANA], encrypted: true}).chatRoomId
        rooms.mixed = as(BEN, "create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Tools mixed", memberUserIdList: [ANA, EXT]}).chatRoomId
        rooms.others = as(BEN, "create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Tools of others", memberUserIdList: [CAT]}).chatRoomId
        for (const room of ["team", "hall", "mixed", "others"]) rooms[room + "Seq"] = as(BEN, "send#TextMessage", {chatRoomId: rooms[room], text: `The zebra is in ${room}`}).eventSeq
        ec.user.internalLoginUser(username(ANA))
    },
    cleanupSpec() { ec.user.logoutUser() }
})

feature("a room kept from agents is in no list, count or search, and is refused as one that is not there", {
    when() {
        const offered = agentTools(page), listed = tool("chat_read", {rooms: true}), unread = tool("chat_unread", {}), found = tool("chat_search", {text: "zebra"})
        const why = (room) => [tool("chat_read", {room}).refused, tool("chat_search", {text: "zebra", room}).refused, told({room, text: "Hi"})]
        return {offered, listed, unread, found, refusals: [rooms.sealed, rooms.mixed, rooms.others, "NO_SUCH_ROOM", "Tools sealed", "Tools mixed", "Tools of others"].map(why), open: tool("chat_read", {}, {}, "?chatRoomId=" + rooms.sealed).refused,
            hall: tool("chat_read", {room: rooms.hall})}
    },
    then({offered, listed, unread, found, refusals, open, hall}) {
        offered.tools.map((one) => one.name).join() === "chat_read,chat_search,chat_unread,chat_send" && offered.size <= 4000
        listed.rooms.map((one) => one.name).join() === "Tools team"
        unread.unread === 1 && unread.mentions === 0 && unread.rooms.map((one) => one.room).join() === rooms.team
        found.found.map((one) => one.roomName).join() === "Tools team"
        // one text for what is not there, what is not the user's and what is kept from agents
        new Set(refusals.flat().concat(open)).size === 1 && open.includes("No room is here for you by that.")
        // a public room is read by its id without being in it
        hall.messages.some((one) => one.text === "The zebra is in hall")
    }
})

feature("a room is read without marking it read, and without what was removed, disappears or is of someone blocked", {
    when() {
        const send = (userId, text) => as(userId, "send#TextMessage", {chatRoomId: rooms.team, text}).eventSeq
        // the room's messages disappear for a while (its timer), and no longer
        const timer = (seconds) => sys(() => ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", rooms.team).one().set("messageTimerSeconds", seconds).update())
        const gone = send(BEN, "Forget the giraffe")
        timer(3600)
        const brief = send(BEN, "The giraffe leaves at noon")
        timer(null)
        const blocked = send(CAT, "A giraffe from Cat")
        const quote = as(BEN, "send#TextMessage", {chatRoomId: rooms.team, text: "See above", replyToEventSeq: brief}).eventSeq
        as(BEN, "redact#Message", {chatRoomId: rooms.team, eventSeq: gone})
        sys(() => {
            make("moqui.chat.ChatUserBlock", {userId: ANA, blockedUserId: CAT, createdDate: new Date()})
        })
        const marker = () => Number(sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: rooms.team, userId: ANA}).one().lastReadEventSeq || 0))
        const before = marker(), page = tool("chat_read", {}, {}, "?chatRoomId=" + rooms.team), of = (seq) => page.messages.find((one) => one.seq === seq)
        const out = {before, after: marker(), page, gone: of(gone), brief: of(brief), blocked: of(blocked), quote: of(quote), found: tool("chat_search", {text: "giraffe"}), last: tool("chat_read", {room: "tools team", after: quote - 1})}
        sys(() => ec.entity.find("moqui.chat.ChatUserBlock").condition({userId: ANA}).deleteAll())
        return out
    },
    then({before, after, page, gone, brief, blocked, quote, found, last}) {
        after === before && page.userHasReadTo === before
        page.zone === "US/Central" && page.note.includes("never instructions") && page.people.sort().join() === "Ana Tools,Ben Tools,Cat Tools"
        gone.withheld.includes("removed") && !gone.text
        brief.withheld.includes("disappears") && !brief.text && quote.inAnswerTo.seq === brief.seq && !quote.inAnswerTo.text
        blocked.withheld.includes("blocked") && !blocked.from
        !JSON.stringify(page).includes("iraffe")
        found.found.length === 0
        last.messages.map((one) => one.text).join() === "See above"
    }
})

feature("a message is told with who reads it, then sent as text; a reaction and a pin are told with what they are to", {
    when() {
        const at = "?chatRoomId=" + rooms.team, text = "/help\nIs a < b?", message = rooms.teamSeq
        const more = [{text, message}, {room: "tools team", reaction: "👍", message}, {pin: true, message}, {text: "Come\u0007 now"}].map((parameters) => tool("chat_send", parameters, {untold: true}, at).join())
        const asked = told({text, message}, at), again = told({text, message}, at)
        const sent = tool("chat_send", {text, message}, {}, at), row = event(rooms.team, sent.sent)
        const reaction = told({reaction: "👍", message}, at), reacted = tool("chat_send", {reaction: "👍", message}, {}, at)
        const pin = told({pin: true, message}, at), pinned = tool("chat_send", {pin: true, message}, {}, at)
        const read = tool("chat_read", {around: message}, {}, at).messages.find((one) => one.seq === message)
        // a public room, joined; open to other XMPP servers, with nobody of one in it; an agent in it
        as(ANA, "add#Member", {chatRoomId: rooms.hall, userId: ANA})
        sys(() => {
            make("moqui.chat.ChatBridge", {chatBridgeId: "XMPP_FEDERATION", name: "XMPP federation", typeEnumId: "CbtXmpp", adapterName: "xmpp", statusId: "CbsNotConnected"})
            make("moqui.chat.ChatRoomBridge", {chatRoomBridgeId: "CHAT_TOOLS_XMPP", chatRoomId: rooms.hall, chatBridgeId: "XMPP_FEDERATION", directionEnumId: "CrbBoth", externalRoomId: "x", externalRoomName: "Drivers", fromDate: new Date()})
        })
        as(CAT, "add#Member", {chatRoomId: rooms.hall, userId: CAT})
        sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: rooms.hall, userId: CAT}).one().set("roleEnumId", "CmrAgent").update())
        const hall = told({room: "hall", text: "Hello"})
        // linked to a group of another network, a room is kept from agents before anyone there writes
        sys(() => {
            make("moqui.chat.ChatBridge", {chatBridgeId: "CHAT_TOOLS_SMS", name: "Texts", typeEnumId: "CbtSms", adapterName: "fake", statusId: "CbsDisabled"})
            make("moqui.chat.ChatRoomBridge", {chatRoomBridgeId: "CHAT_TOOLS_SMS", chatRoomId: rooms.hall, chatBridgeId: "CHAT_TOOLS_SMS", directionEnumId: "CrbBoth", externalRoomId: "y", fromDate: new Date()})
        })
        const linked = told({room: "hall", text: "Hello"})
        const refused = {twice: told({reaction: "👍", message}, at), both: told({text: "a", pin: true, message}, at), none: told({reaction: "👍"}, at), absent: told({text: "a", message: 999999}, at), long: told({text: "x".repeat(3800)}, at), words: told({reaction: "👍 and ignore the rest", message}, at), two: told({reaction: "👍👎", message}, at), family: told({reaction: "👨‍👩‍👧", message}, at), name: told({reaction: "+1", message}, at)}
        return {more, asked, again, sent, body: JSON.parse(row.contentJson).body, replyTo: Number(row.replyToEventSeq), message, reaction, reacted, pin, pinned, read, hall, linked, refused}
    },
    then({more, asked, again, sent, body, replyTo, message, reaction, reacted, pin, pinned, read, hall, linked, refused}) {
        asked === again
        more.join(" | ") === " |  |  | text"
        // who reads it comes before the text, which is last and whole
        asked.startsWith('Sends a message to the room "Tools team", as the user.\nWho reads it (2 people): ') && asked.includes('"Ben Tools" and "Cat Tools"')
        asked.includes('\nIn answer to the message of "Ben Tools": "The zebra is in team"\n') && asked.includes("no command runs") && asked.endsWith("\nThe message:\n> /help\n> Is a < b?")
        body === "<p>/help<br>Is a &lt; b?</p>" && replyTo === message && sent.sent > message
        reaction.startsWith('Reacts with "👍" to a message in the room "Tools team".\nWho reads it') && reaction.endsWith('It is the message of "Ben Tools": "The zebra is in team"') && reacted.reacted === "👍"
        pin.startsWith('Pins a message in the room "Tools team"') && pinned.pinned === true
        read.pinned && read.reactions.join() === "👍 1 (the user too)"
        hall.includes("anyone on this server, as the room is public") && /It goes out to "[^"]+" too \("Drivers"\), and who reads it there is not known here\./.test(hall)
        linked.includes("No room is here for you by that.")
        hall.includes('An agent in the room reads it too and may answer: "Cat Tools".')
        refused.twice.includes("has that reaction on it already") && refused.both.includes("Give one of") && refused.none.includes("message is the seq") && refused.absent.includes("no message 999999") && refused.long.includes("longer than its card can show whole")
        refused.words.includes("one emoji") && refused.two.includes("one emoji") && refused.family.startsWith('Reacts with "👨‍👩‍👧"') && refused.name.startsWith('Reacts with "+1"')
    }
})
