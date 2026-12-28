// Who else has a record open, as a user may see them, and a chat with them (org.moqui.ui.WatchServices, WatchPeople.js;
// docs/logic/Entity-Watch.md): the names, who edits, whom chat may reach; nobody from outside is shown or answered, one who is
// invisible is not named; and a chat starts only with people who are there now.
// The people there are made up here, as no page is open, and so is who may see the record, which an app's rule answers where
// one is loaded. The rule of organizations, whose names are full ones, is Mantle's (PartyReach.spec.js).
// Run: ./moq test framework --spec WatchPeople
const A = "WATCH_PEOPLE_A"
const B = "WATCH_PEOPLE_B"
const C = "WATCH_PEOPLE_C"
const HIDDEN = "WATCH_PEOPLE_H"
const OUTSIDE = "WATCH_PEOPLE_O"
const USERS = [A, B, C, HIDDEN, OUTSIDE]
const GROUP = "WATCH_PEOPLE_SPEC"
const JOB = "moqui.basic.print.PrintJob"
const RECORD = "WATCH_PEOPLE_1"
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
const shared = {}

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).createOrUpdate()
/** What run answers as the user, with the error it left. */
function as(userId, run) {
    ec.user.internalLoginUser(username(userId))
    let out = {}
    let errors = ""
    try { out = run() || {} } catch (err) { errors = String(err.message || err) }
    errors += ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return Object.assign({}, out, {errors})
}
const people = () => ec.resource.script("component://framework/service/org/moqui/ui/WatchPeople.js")
const at = (userId, more) => Object.assign({userId, tabId: "t" + userId, visible: true, editing: false, read: true}, more)
const everyone = () => [at(A), at(B, {editing: true}), at(B, {tabId: "other"}), at(C), at(HIDDEN, {editing: true}), at(OUTSIDE)]
/** What the app's rule said of each a moment ago. */
const maySee = (userId, visible) => ec.cache.getCache("moqui.watch.record.visible").put([userId, JOB, RECORD].join("|"), {at: Date.now(), visible: visible ? "yes" : "no"})
const seenBy = (userId, watchers) => as(userId, () => people().peopleAt(JOB, RECORD, {watchers}))
const roomOf = (chatRoomId) => sys(() => {
    const members = Array.from(ec.entity.find("moqui.chat.ChatRoomMember").condition("chatRoomId", chatRoomId).list()).map((row) => row.userId).sort()
    return {type: ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", chatRoomId).one()?.roomTypeEnumId, members}
})

spec({
    stepwise: true,
    setupSpec() {
        sys(() => {
            for (const userId of USERS)
                make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "Person " + userId.slice(-1), disabled: "N"})
            make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Watch people spec"})
            make("moqui.security.UserGroup", {userGroupId: GROUP + "_X", description: "Watch people spec, from outside"})
            make("moqui.security.UserStatus", {userId: HIDDEN, statusEnumId: "UpsInvisible"})
            ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                make("moqui.security.ArtifactGroup", {artifactGroupId: GROUP, description: "Watch people spec"})
                make("moqui.security.ArtifactGroupMember", {artifactGroupId: GROUP, artifactName: "org\\.moqui\\.(chat|ui)\\..*", artifactTypeEnumId: "AT_SERVICE",
                    nameIsPattern: "Y", inheritAuthz: "Y"})
                make("moqui.security.ArtifactAuthz", {artifactAuthzId: GROUP, userGroupId: GROUP, artifactGroupId: GROUP, authzTypeEnumId: "AUTHZT_ALWAYS",
                    authzActionEnumId: "AUTHZA_ALL"})
                make("moqui.security.UserGroupPermission", {userGroupId: GROUP + "_X", userPermissionId: "EXTERNAL_USER", fromDate: new Date(Date.now() - 60000)})
            })
            for (const userId of USERS) make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId, fromDate: new Date(Date.now() - 60000)})
            make("moqui.security.UserGroupMember", {userGroupId: GROUP + "_X", userId: OUTSIDE, fromDate: new Date(Date.now() - 60000)})
        })
    },
    setup() { USERS.forEach((userId) => maySee(userId, true)) },
    cleanupSpec() {
        sys(() => ec.entity.find("moqui.chat.ChatUserBlock").condition("userId", "in", USERS).deleteAll())
        ec.user.logoutUser()
    }
})

feature("the others at a record are named, with who edits; one from outside is not shown, one who is invisible not named", {
    when() {
        const seen = seenBy(A, everyone())
        return {
            seen,
            list: seen.people.map((person) => [person.username, person.editing, person.chat, person.userId]),
            // the full name, or where an app says who is of one organization the username
            named: ["Person B", username(B)].includes(seen.people[0]?.name) && seen.people[2]?.name === null,
            alone: seenBy(A, [at(A), at(A, {tabId: "second"}), at(B, {visible: false})]),
            elsewhere: seenBy(A, [at(B), at(C)]),
            outside: as(OUTSIDE, () => ec.service.sync().name("org.moqui.ui.WatchServices.get#People").parameters({recordList: [[JOB, RECORD]]}).call())
        }
    },
    then({seen, list, named, alone, elsewhere, outside}) {
        seen.errors == ""
        list == [[username(B), true, true, B], [username(C), false, true, C], [null, true, false, null]]
        named
        seen.more == 0
        alone.people == []
        // none of the user's own screens is about the record
        elsewhere.people == []
        outside.errors == ""
        outside.recordList == []
    }
})

feature("where a document is edited together one is told the others' names, not an email address nor who is invisible", {
    when() {
        const mail = "watch.people.mail@example.com"
        sys(() => make("moqui.security.UserAccount", {userId: C, username: mail}))
        const names = (userId) => as(userId, () => ec.service.sync().name("org.moqui.ui.WatchServices.get#UserNames")
            .parameters({userIdList: [B, C, HIDDEN, OUTSIDE, "NOBODY"]}).call())
        const [inside, outside] = [names(A), names(OUTSIDE)]
        sys(() => make("moqui.security.UserAccount", {userId: C, username: username(C)}))
        return {inside, outside: outside.nameMap, errors: outside.errors,
            // the full name, or where an app says who is of one organization the username
            named: ["Person B", username(B)].includes(inside.nameMap[B]) && ["Person C", null].includes(inside.nameMap[C])}
    },
    then({inside, outside, errors, named}) {
        inside.errors == ""
        named
        inside.nameMap[HIDDEN] === null
        inside.nameMap.NOBODY === undefined
        errors == ""
        outside == {[B]: username(B), [C]: null, [HIDDEN]: null, [OUTSIDE]: username(OUTSIDE)}
    }
})

feature("in a room one is also told with whom one may start a chat, which nobody invisible is and no user that does not exist", {
    when() {
        const ask = (userId, chat) => as(userId, () => ec.service.sync().name("org.moqui.ui.WatchServices.get#UserNames")
            .parameters({userIdList: [B, HIDDEN, "NOBODY"], chat}).call())
        const [inside, outside, without] = [ask(A, true), ask(OUTSIDE, true), ask(A, false)]
        // a block keeps the two apart, whichever of them made it
        const block = (verb) => as(B, () => ec.service.sync().name("org.moqui.chat.ChatBlockServices." + verb + "#ChatUser").parameters({blockedUserId: A}).call())
        block("block")
        const apart = [ask(A, true), ask(B, true)].map((one) => one.apartUserIdList)
        const other = as(B, () => ec.service.sync().name("org.moqui.ui.WatchServices.get#UserNames").parameters({userIdList: [A], chat: true}).call())
        block("unblock")
        return {inside, outside: outside.chatUserIdList, without: without.chatUserIdList, apart, other: other.apartUserIdList}
    },
    then({inside, outside, without, apart, other}) {
        apart == [[B], []]
        other == [A]
        inside.apartUserIdList == []
        inside.usernameMap == {[B]: username(B), [HIDDEN]: null}
        inside.errors == ""
        inside.chatUserIdList.includes(B)
        !inside.chatUserIdList.includes(HIDDEN)
        !inside.chatUserIdList.includes("NOBODY")
        // one from outside reaches only the people of their own rooms
        outside == []
        without == null
    }
})

feature("one the app does not let see the record, or not any more, sees nobody", {
    when() {
        maySee(C, false)
        return {refused: seenBy(C, everyone()).people}
    },
    then({refused}) {
        refused == []
    }
})

feature("where the app has no rule for a type of record the user's own page that read it is what counts, and what it refuses it refuses", {
    when() {
        const KIND = "moqui.basic.Enumeration"
        const theme = {screenThemeId: "DEFAULT_QUASAR", sequenceNum: 0}
        sys(() => make("moqui.screen.ScreenThemeResource", Object.assign({resourceTypeEnumId: "STRT_RECORD_VISIBLE_SERVICE",
            resourceValue: "org.moqui.trashtest.TrashTestServices.check#Visible"}, theme)))
        try {
            const seen = (entity, id, watchers) => as(A, () => people().peopleAt(entity, id, {watchers: watchers || everyone()}))
            const found = [[JOB, "OPEN_WATCH"], [JOB, "SHUT_WATCH"], [KIND, "SHUT_WATCH"]].map(([entity, id]) => seen(entity, id))
            return {
                found: found.map((one) => one.people.length),
                errors: found.map((one) => one.errors).join(""),
                // no page of theirs is about it
                elsewhere: seen(KIND, "SHUT_WATCH", [at(B), at(C)]).people.length,
                // a page that names a record which was kept from its user shows nobody, and is shown to nobody; a rule goes before it
                hidden: seen(KIND, "SHUT_WATCH", [at(A, {read: false}), at(B), at(C)]).people.length,
                hiddenOther: seen(KIND, "SHUT_WATCH", [at(A, {read: false}), at(A), at(B, {read: false}), at(C)]).people.map((one) => one.username),
                ruled: seen(JOB, "OPEN_WATCH", [at(A, {read: false}), at(B, {read: false})]).people.length,
                room: roomOf(as(A, () => people().chat({recordEntityName: KIND, recordId: "SHUT_WATCH"}, everyone())).chatRoomId)
            }
        } finally {
            sys(() => ec.entity.find("moqui.screen.ScreenThemeResource").condition(theme).deleteAll())
        }
    },
    then({found, errors, elsewhere, hidden, hiddenOther, ruled, room}) {
        found == [3, 0, 3]
        errors == ""
        elsewhere == 0
        hidden == 0
        hiddenOther == [username(C)]
        ruled == 1
        // no room of the record, which is for those the app lets see it
        room == {type: "CrtPrivate", members: [A, B, C]}
    }
})

feature("a chat is started with one of them or with all, and with nobody who is not there or whom chat may not reach", {
    when() {
        as(C, () => ec.service.sync().name("org.moqui.chat.ChatBlockServices.block#ChatUser").parameters({blockedUserId: A}).call())
        const chat = (more, watchers) => as(A, () => people().chat(Object.assign({recordEntityName: JOB, recordId: RECORD}, more), watchers))
        const one = chat({userId: B}, everyone())
        const all = chat({}, everyone())
        const blocked = chat({userId: C}, everyone())
        const gone = chat({userId: B}, [at(A)])
        // named by the caller, but no page is open
        const claimed = as(A, () => ec.service.sync().name("org.moqui.ui.WatchServices.open#PeopleChat")
            .parameters({recordEntityName: JOB, recordId: RECORD, userId: B, watchers: everyone()}).call())
        return {one, room: roomOf(one.chatRoomId), all, blocked, gone, claimed, blockedSeen: seenBy(A, everyone()).people.map((person) => person.chat)}
    },
    then({one, room, all, blocked, gone, claimed, blockedSeen}) {
        one.errors == ""
        room == {type: "CrtDirect", members: [A, B]}
        // the one who can be reached is the only one: their direct room
        all.chatRoomId == one.chatRoomId
        blocked.errors.includes("does not have this open")
        blocked.chatRoomId == null
        gone.errors.includes("does not have this open")
        claimed.errors != ""
        claimed.chatRoomId == null
        blockedSeen == [true, false, false]
    }
})

feature("a chat with several is a room of theirs, and those who come later are added to a room of the record", {
    when() {
        sys(() => ec.entity.find("moqui.chat.ChatUserBlock").condition("userId", "in", USERS).deleteAll())
        const all = as(A, () => people().chat({recordEntityName: JOB, recordId: RECORD}, everyone()))
        return {all, room: roomOf(all.chatRoomId)}
    },
    then({all, room}) {
        all.errors == ""
        room.members == [A, B, C]
    }
})

feature("an agent at a page is among the people there, with whom it works for as each may be told, until it is done", {
    when() {
        const PAGE = "moqui.resource.wiki.WikiPage"
        sys(() => {
            const row = (agentKey, userId, more) => make("moqui.resource.CollabDocumentAgent", Object.assign({documentKey: "WikiPage:" + RECORD, agentKey, userId,
                agentName: "Dev", sectionHeading: "Tasks", thruDate: new Date(Date.now() + 60000)}, more))
            row("wp1", B)
            row("wp2", A)
            row("wp3", C, {thruDate: new Date(Date.now() - 1000)})
        })
        ec.cache.getCache("moqui.watch.record.visible").put([A, PAGE, RECORD].join("|"), {at: Date.now(), visible: "yes"})
        const watchers = [at(A), ...["wp1", "wp2", "wp3"].map((key) => ({userId: `agent:${key}:part`, visible: true, editing: key !== "wp2"}))]
        const more = Array.from({length: 11}, (_, n) => `WATCH_PEOPLE_M${n}`)
        sys(() => more.forEach((userId) => make("moqui.security.UserAccount", {userId, username: username(userId), disabled: "N"})))
        const many = as(A, () => people().peopleAt(PAGE, RECORD, {watchers: watchers.concat(more.map((userId) => at(userId)))}))
        return {seen: as(A, () => people().peopleAt(PAGE, RECORD, {watchers})), many: [many.people.filter((one) => one.agent).length, many.people.length, many.more]}
    },
    then({seen, many}) {
        // they are not cut off, nor counted, with the people
        many == [2, 12, 1]
        // not the one that is done; the one that wrote nothing lately edits no more
        seen.people.map((one) => [one.agent, one.section, one.editing, one.own]).sort((a, b) => a[3] - b[3]) == [["Dev", "Tasks", true, false], ["Dev", "Tasks", false, true]]
        ["Person B", username(B)].includes(seen.people.find((one) => !one.own).name)
        seen.people.every((one) => !one.userId && !one.chat)
    }
})
