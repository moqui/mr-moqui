// The XMPP servers an administrator blocks (org.moqui.admin.ConfigurationServices find#XmppBlocks and store#XmppBlock;
// docs/interfaces/XMPP.md, Federation): the moqui.xmpp.XmppRemoteDomain rows, each blocked with its subdomains while it has a
// blockedDate. Whether one holds is decided by those who read the rows (XmppFederation.js at once, each node's streams within
// seconds, and the edge node the server federates through, which has a copy). Lifting a block keeps the row with its comment.
const lib = ec.resource.script("component://framework/service/org/moqui/admin/ConfigurationLib.js")
const {find, one, text, refused, iso} = lib
const DOMAIN = "moqui.xmpp.XmppRemoteDomain"
const VIEW = "ADMIN_CONNECTION_VIEW"
const MANAGE = "ADMIN_CONNECTION_MANAGE"
const domainName = /^(?!.{254})[\p{L}\p{N}]([\p{L}\p{M}\p{N}-]{0,62})(\.[\p{L}\p{N}][\p{L}\p{M}\p{N}-]{0,62})*$/u

const setting = selector => text(ec.factory.getConfValue(selector)).toLowerCase()
// This server's own domains: the users', the rooms' and the uploads'.
function ownDomains() {
    const domain = setting("xmpp-server@domain")
    if (!domain) return []
    return [
        domain,
        setting("xmpp-server@rooms-domain") || "rooms." + domain,
        setting("xmpp-server@upload-domain") || "upload." + domain
    ]
}

function findXmppBlocks() {
    lib.requireView(VIEW, MANAGE)
    return {
        serverList: Array.from(find(DOMAIN).orderBy("remoteDomain").list()).map(row => ({
            remoteDomain: row.remoteDomain,
            blocked: !!row.blockedDate,
            blockedDate: iso(row.blockedDate),
            comments: row.comments || ""
        })),
        canManage: ec.user.hasPermission(MANAGE),
        federates: setting("xmpp-server@enabled") === "true" && setting("xmpp-server@s2s-enabled") === "true"
    }
}

function storeXmppBlock(p) {
    lib.requireManage(MANAGE)
    const remoteDomain = text(p.remoteDomain).toLowerCase().replace(/\.$/, "")
    if (!domainName.test(remoteDomain))
        return refused("DOMAIN_INVALID", ec.l10n.localize("Give a server's domain, such as chat.example.com, with no user name or port"))
    if (ownDomains().includes(remoteDomain))
        return refused("OWN_DOMAIN", ec.l10n.localize("That is a domain of this server"))
    const existing = one(DOMAIN, {remoteDomain})
    const blocked = p.blocked !== false
    if (!existing && !blocked) return refused("NOT_LISTED", ec.l10n.localize("That server is not in the list"))
    const fields = {remoteDomain, blockedDate: blocked ? (existing?.blockedDate ?? ec.user.nowTimestamp) : null}
    if (p.comments !== null && p.comments !== undefined)
        fields.comments = lib.plainText(p.comments, ec.l10n.localize("The comment")) || null
    lib.write(DOMAIN, fields, !existing)
    return {applied: true, remoteDomain, blocked}
}

const operations = {findXmppBlocks, storeXmppBlock}
;({
    execute: (op, parameters) => {
        if (!Object.hasOwn(operations, op)) throw new Error("Unknown XMPP block operation " + op)
        return operations[op](parameters)
    }
})
