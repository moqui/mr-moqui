// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The JIDs of this server's users, as the XMPP server names them (docs/interfaces/XMPP.md "Addresses";
// crates/moqui-xmpp/src/jids.rs escape_node and unescape_node): username@domain, the username in lower case with the
// characters a localpart cannot hold escaped as XEP-0106 has them (an email address as a username is
// jane\40example.com@domain). Called through ec.resource.script(...).execute(op, parameters):
// - localJid {username}: {jid}, or {} while this server has no XMPP domain.
// - usernameOf {localpart}: {username}, the escapes undone, in lower case.
// - localUser {jid}: {userId, username} of the account a bare JID of this server's domain names, or {} for another
//   domain's JID or one that names no account (the sign-in's lookup, XmppServices get#Account).

const ESCAPES = [
    [" ", "\\20"],
    ['"', "\\22"],
    ["&", "\\26"],
    ["'", "\\27"],
    ["/", "\\2f"],
    [":", "\\3a"],
    ["<", "\\3c"],
    [">", "\\3e"],
    ["@", "\\40"],
    ["\\", "\\5c"]
]

/** This server's XMPP domain for users, in lower case; empty when none is set. */
function domain() {
    return String(ec.factory.getConfValue("xmpp-server@domain") || "")
        .trim()
        .toLowerCase()
}

/** The localpart of a username. */
function escapeNode(username) {
    let out = ""
    for (const ch of String(username || "")
        .trim()
        .toLowerCase()) {
        const found = ESCAPES.find(([plain]) => plain === ch)
        out += found ? found[1] : ch
    }
    return out
}

/** The username of a localpart, in lower case. */
function unescapeNode(localpart) {
    return String(localpart || "")
        .replace(/\\([0-9a-f]{2})/gi, (whole, code) => {
            const found = ESCAPES.find(([, escaped]) => escaped.slice(1) === code.toLowerCase())
            return found ? found[0] : whole
        })
        .toLowerCase()
}

function localJid(p) {
    const at = domain()
    return at && p.username ? {jid: escapeNode(p.username) + "@" + at} : {}
}

function localUser(p) {
    const at = domain()
    const bare = String(p.jid || "")
        .trim()
        .toLowerCase()
        .split("/")[0]
    const split = bare.lastIndexOf("@")
    if (!at || split <= 0 || bare.slice(split + 1) !== at) return {}
    const found =
        ec.service
            .sync()
            .name("org.moqui.chat.XmppServices.get#Account")
            .parameter("username", unescapeNode(bare.slice(0, split)))
            .disableAuthz()
            .call() || {}
    return found.userId ? {userId: found.userId, username: found.username} : {}
}

const operations = {
    localJid,
    localUser,
    usernameOf: p => ({username: unescapeNode(p.localpart)})
}

function execute(op, parameters) {
    if (!operations[op]) throw new Error("Unknown XMPP JID operation " + op)
    return operations[op](parameters || {}) || {}
}

;({execute})
