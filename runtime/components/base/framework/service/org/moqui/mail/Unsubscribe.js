// How a message says to leave its list, by its List-Unsubscribe headers (RFC 2369, RFC 8058): one reader for what the Inbox
// offers (EmailClientServices.get#Thread) and what unsubscribe#Message does.

const headerValue = (headers, name) => {
    let found = null
    for (const line of String(headers || "").split(/\r?\n/)) {
        if (found != null) {
            if (!/^[ \t]/.test(line)) break
            found += " " + line.trim()
            continue
        }
        const colon = line.indexOf(":")
        if (colon > 0 && line.substring(0, colon).trim().toLowerCase() === name.toLowerCase())
            found = line.substring(colon + 1).trim()
    }
    return found
}

const decode = text => {
    try {
        return decodeURIComponent(text)
    } catch (err) {
        return text
    }
}

// A line that a list's address may ask for: a few words, and the tokens (words of more than 40 characters) that some lists
// know a member by. Not one with a character that nobody sees or that turns the text around it.
const MAX_LINE = 1000
const MAX_WORDS = 100
const fits = line =>
    line.length <= MAX_LINE &&
    !/[\p{C}\p{Zl}\p{Zp}]/u.test(line) &&
    line
        .split(" ")
        .filter(word => word.length <= 40)
        .join(" ").length <= MAX_WORDS

// The message a mailto address asks for, as {to, subject, body}, or null for one that is not sent: to more than one address,
// or with a subject that does not fit. A body that does not fit is "unsubscribe", as one that is not given.
const mailOf = mailto => {
    const [target, query] = mailto.substring(7).split("?")
    const params = {}
    for (const pair of String(query || "").split("&")) {
        const eq = pair.indexOf("=")
        if (eq > 0)
            params[decode(pair.substring(0, eq)).toLowerCase()] = decode(
                pair.substring(eq + 1).replace(/\+/g, " ")
            ).trim()
    }
    const to = decode(target).trim()
    if (to.length > 254 || !/^[^\s\p{C},;:<>()"\\@]+@[^\s\p{C},;:<>()"\\@]+$/u.test(to)) return null
    const subject = params.subject || "unsubscribe"
    if (!fits(subject)) return null
    const body = params.body || "unsubscribe"
    return {to, subject, body: fits(body) ? body : "unsubscribe"}
}

// {oneClick: the https address for a one-click POST, mail: mailOf's message, url: the list's own page}, each null when the
// message does not offer it, and method: the first of them, as oneClick, mailto or url. Null without the header.
function waysOf(headers) {
    const value = headerValue(headers, "List-Unsubscribe")
    if (!value) return null
    // the addresses in angle brackets, in the order given
    const addresses = (value.slice(0, 8000).match(/<[^>]+>/g) || []).map(entry => entry.slice(1, -1).replace(/\s+/g, ""))
    const https = addresses.find(address => /^https:\/\//i.test(address)) || null
    const mailto = addresses.find(address => /^mailto:/i.test(address))
    const post = /List-Unsubscribe\s*=\s*One-Click/i.test(headerValue(headers, "List-Unsubscribe-Post") || "")
    const ways = {
        oneClick: post ? https : null,
        mail: mailto ? mailOf(mailto) : null,
        url: https || addresses.find(address => /^http:\/\//i.test(address)) || null
    }
    ways.method = ways.oneClick ? "oneClick" : ways.mail ? "mailto" : ways.url ? "url" : null
    return ways
}
;({waysOf})
