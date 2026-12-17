// Who reads a saved report definition (a dashboard, a CalcGrid document), for the card of an agent's tool that changes it
// (org.moqui.agent.AgentServices.get#DocumentReaders): its owner and the members of the one group it is shared with
// (crates/moqui-report/src/definitions.rs `readable`). Asked with a definition the engine gave the current user, so it
// names these to one who may read it.
const {find} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const short = text => { const line = String(text ?? "").replace(/\s+/g, " ").trim(); return line.length > 60 ? line.slice(0, 59) + "…" : line }
function nameOf(userId) {
    const user = find("moqui.security.UserAccount", {userId}).one()
    return short(user?.userFullName || user?.username || userId)
}
function readersOf(definition) {
    const title = short(definition.title || definition.id)
    if (definition.readOnly) return {title, readers: "everyone who opens it: it comes with the application", outsideList: []}
    const owner = definition.ownerId === ec.user.userId ? "you" : nameOf(definition.ownerId)
    const groupId = definition.userGroupId
    if (!groupId) return {title, readers: owner === "you" ? "only you" : owner, outsideList: []}
    if (groupId === "ALL_USERS") return {title, readers: "every user", outsideList: []}
    const group = find("moqui.security.UserGroup", {userGroupId: groupId}).one()
    const others = find("moqui.security.UserGroupMember", {userGroupId: groupId}).conditionDate("fromDate", "thruDate", null).list().map(member => member.userId).filter(id => id !== ec.user.userId && id !== definition.ownerId)
    const people = [...new Set(others)]
    return {title, readers: `${owner} and the group ${short(group?.description || groupId)}${people.length ? ` (${people.slice(0, 5).map(nameOf).join(", ")}${people.length > 5 ? ` and ${people.length - 5} more` : ""})` : ""}`, outsideList: []}
}
;({readersOf})
