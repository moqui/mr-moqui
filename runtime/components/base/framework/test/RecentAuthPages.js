// The pages that send an operation that asks for a recent sign-in, found from the sources, for the rule of RecentAuthOperations
// that each says so (recent-auth). A service asks when its code calls UserSecurityChecks.assertRecentAuth(), in its own actions or
// in the function of the script module it runs, or when it calls a service that does; a transition asks by the same. It reads
// names as text, so a service whose name is put together as it runs is not found. What only an entity's rule asks for (a grant, a
// bank account, a setting) is not found either: whether a write of one asks is the rule's to say.
const ASK = /UserSecurityChecks\s*\.assertRecentAuth\(\)/
const quoted = /["'`]([\w.]+\.\w+#\w+)["'`]/g
const module = /["'](component:\/\/[^"']+\.js)["']/g
const direct = /script\(\s*["'](component:\/\/[^"']+\.js)["']\s*\)\s*\.(\w+)\(/g
const operation = /\.execute\(\s*["'](\w+)["']/g
const withoutComments = text =>
    text.replace(/<!--[\s\S]*?-->/g, "")
        .replace(/<description>[\s\S]*?<\/description>/g, "")
        .replace(/(^|\s)\/\/.*$/gm, "$1")

// what read gives for each file, of its text without the comments (unless `strip` is false) and as it is, one file at a time: the sources of every component at once are more than a script's memory
function eachFile(directories, wanted, read, strip = true) {
    const results = []
    const walk = (directory, path) => {
        for (const child of Array.from(directory.getDirectoryEntries())) {
            const location = path + "/" + child.getFileName()
            if (child.isDirectory()) {
                if (!/\/(?:css|js|libs|node_modules)$/.test(location)) walk(child, location)
            } else if (wanted.test(location)) {
                const whole = child.getText()
                results.push(...read(location, strip ? withoutComments(whole) : whole, whole))
            }
        }
    }
    for (const component of Object.keys(ec.factory.getComponentBaseLocations()))
        for (const name of directories) {
            const top = ec.resource.getLocationReference("component://" + component + "/" + name)
            if (top.getExists()) walk(top, "component://" + component + "/" + name)
        }
    return results
}

// The pieces of code, each with its key: a service's name, or a module's location and one of its functions; what it calls; and
// whether it asks by itself.
function unit(key, text, own) {
    const calls = Array.from(text.matchAll(quoted), found => found[1])
    for (const [, location, method] of text.matchAll(direct)) calls.push(location + " " + method)
    // execute('operation') of a module named here, in the call or in a field before it
    const names = Array.from(text.matchAll(operation), found => found[1])
    if (names.length) for (const [, location] of text.matchAll(module)) for (const name of names) calls.push(location + " " + name)
    return {key, calls: Array.from(new Set(calls.concat(own || []))), asks: ASK.test(text)}
}
function servicesOf(location, text) {
    const path = location.replace(/^component:\/\/[^/]+\/service\//, "").replace(/\.xml$/, "").replaceAll("/", ".")
    const element = /<service\s[^>]*?verb="(\w+)"(?:\s[^>]*?noun="(\w+)")?[\s\S]*?(?:<\/service>|(?=<service\s))/g
    return Array.from(text.matchAll(element), found => unit(path + "." + found[1] + "#" + (found[2] || ""), found[0]))
}
// a module's functions are written at the start of a line; an operation is a function's name, or the key a table gives it
function functionsOf(location, text) {
    const starts = Array.from(text.matchAll(/^(?:async )?(?:function (\w+)|(?:const|let) (\w+) =)/gm))
    const pieces = starts.map((found, index) => [found[1] || found[2], text.slice(found.index, starts[index + 1]?.index ?? text.length)])
    const names = new Set(pieces.map(([name]) => name))
    // those of the module's own functions that are among these words
    const own = (words, self) => words.filter(word => word !== self && names.has(word)).map(word => location + " " + word)
    const units = pieces.map(([name, body]) =>
        unit(location + " " + name, body, own(Array.from(body.matchAll(/(?:^|[^.\w])(\w+)\(/g), found => found[1]), name)))
    for (const [, key, body] of text.matchAll(/^ {4}(\w+): (.*)$/gm))
        if (!names.has(key)) units.push(unit(location + " " + key, body, own(body.match(/\w+/g) || [])))
    return units
}
// the keys of the pieces that ask, by themselves or by what they call
function asking(units) {
    const asks = new Set(units.filter(found => found.asks).map(found => found.key))
    for (let before = -1; before !== asks.size; ) {
        before = asks.size
        for (const found of units) if (!asks.has(found.key) && found.calls.some(call => asks.has(call))) asks.add(found.key)
    }
    return asks
}

const kids = (node, name) => Array.from(node.children(name) || [])
const all = (node, name) => Array.from(node.descendants(name) || [])
// a screen's forms and links to a transition that asks, without recent-auth
function silent(location, text, asks) {
    // most screens call nothing that asks: their text says so before it is parsed
    const whole = unit(location, text)
    if (!whole.asks && !whole.calls.some(call => asks.has(call))) return []
    const root = MNode.parseText(location, text)
    if (root?.name !== "screen") return []
    const sendsAsked = node => {
        const found = unit(node.attribute("name"), node.toString())
        return found.asks || found.calls.some(call => asks.has(call))
    }
    const asked = kids(root, "transition").filter(sendsAsked).map(node => node.attribute("name"))
    if (!asked.length) return []
    const senders = ["form-single", "form-list", "link"].flatMap(name => all(root, name))
    return asked.flatMap(name => {
        const sent = senders.filter(node => (node.attribute("transition") || node.attribute("url")) === name)
        return sent.filter(node => !node.attribute("recent-auth"))
            .map(node => location + "#" + (node.attribute("name") || node.attribute("text")) + " sends " + name)
            .concat(sent.length ? [] : [location + " has no form or link for " + name])
    })
}

// The services and functions that ask. The files that ask by themselves are taken apart, then those that name what asks, until no
// other does: what a piece calls is named in its file, so the rest cannot ask, and most files are only looked through for names.
function asksOf() {
    const files = eachFile(["service", "template"], /\.(xml|js)$/, (location, text, whole) => {
        const names = new Set(Array.from(whole.matchAll(quoted), found => found[1]))
        for (const [, module_] of whole.matchAll(module)) names.add(module_)
        return [{location, names, asks: ASK.test(whole)}]
    }, false)
    const units = []
    let asks = new Set()
    for (let next = files.filter(file => file.asks); next.length; ) {
        for (const file of next) {
            const text = withoutComments(ec.resource.getLocationText(file.location, false))
            units.push(...(file.location.endsWith(".js") ? functionsOf : servicesOf)(file.location, text))
            file.taken = true
        }
        asks = asking(units)
        // a service's name, or the location of a function's module
        const asked = Array.from(new Set(Array.from(asks, key => key.split(" ")[0])))
        next = files.filter(file => !file.taken && asked.some(name => file.names.has(name)))
    }
    return asks
}
// the pages of every component, each file read once: what silent says of it, and what `also(location, text)` says of a screen's file
const pageProblems = (asks, also) => eachFile(["screen", "template"], /\.xml$/, (location, text, whole) =>
    silent(location, text, asks).concat(/^component:\/\/[^/]+\/screen\//.test(location) ? also(location, whole) : []))

;({asksOf, pageProblems, servicesOf, asking, silent})
