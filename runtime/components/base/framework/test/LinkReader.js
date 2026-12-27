// The reader of the source rule that a link of a screen names something: an app's LinkTargets.spec.js calls
// unresolved(mounts, own, known, records), which reads the XML of the screens of an app as it is mounted and answers the links that name
// neither a screen nor a transition there. The client draws such a link disabled, or a drop-down with no choices, and no test of
// the page sees it. Read are url, transition and every attribute that ends in -transition, of a screen's own elements and of the
// sections and forms it takes in from another file (section-include, a form's extends), as the including screen's.
//
// mounts   a map of each mount's name, the first name of a //Name/... path, to the location of its root screen
// own      what a file's location begins with for its links to be read; the other mounts are only looked in
// known    a map of the location a link is written at to the links of it that are reviewed, with why at the map
// records  a map of a record page's location to the parameters it needs and does not mark required, as it says itself what is not there
//
// A path that begins with // is looked for as the framework does: its names in order, with others between them. Not read: a url
// with an expression in it other than ${appRoot}, a plain or content url, and what a .qvue, a .tui.json or a render-mode's text links.
//
// unsent, of the same answer, is the forms that do not send a parameter that their page requires: a form posts its own fields only, so
// the transition runs without the record, and an answer that shows the page again (its default-response is url=".") finds no page. Such
// a form has the parameter as a hidden field, or the response gives it a value. Read are the required parameters of the form's screen and
// of the screens over it in each place it is at (with those of records), for the forms with a transition of their own screen; a form with fields that are not
// written out (auto-fields, extends) is not judged, nor is a form-list, whose forms post the parameters of the page's URL with theirs, nor
// a link that posts, which sends the parameters of its screen and of those over it,
// nor a parameter that the always-actions of one of those screens set. known has such a form by its name.
//
// unnamed, of the same answer, is the links that a render-mode's terminal text writes without an id: the terminal client then refuses
// the whole page. Read is the text of the files that the screens and what they take in are written in.
const LINKS = /^(?:url|transition)$|-transition$/
const SKIP = ["transition-include", "set", "service-call", "subscreens-item"]
// the names every screen with a form-list or a menu answers itself
const BUILT_IN = ["actions", "formSelectColumns", "formSaveFind", "screenDoc", "menuData"]
// what a file has, with no node of it kept: its transitions, its subscreens-items, and in order its links and what it takes in,
// each with the names of the sections, forms, dialogs and fields it is in
const HOLDERS = ["section", "section-iterate", "container-dialog", "form-single", "form-list", "field"]
const mapNames = text => Array.from(String(text || "").matchAll(/(\w+)\s*:/g), found => found[1])
const read = location => {
    const file = {
        transitions: BUILT_IN.slice(),
        items: [],
        parts: [],
        required: [],
        set: [],
        responses: {},
        unnamed: 0
    }
    // what a form sends, or null when its fields are not all written in it
    const sends = form => {
        const names = []
        let whole = !form.attributes.extends && form.attributes["pass-through-parameters"] !== "true"
        const walk = node => {
            if (/^auto-fields/.test(node.name)) whole = false
            if (node.name === "field" || node.name === "parameter") names.push(node.attributes.name)
            if (node.name === "hidden-parameters") names.push(...mapNames(node.attributes["parameter-map"]))
            for (const child of node.childNodes) walk(child)
        }
        walk(form)
        return whole ? names : null
    }
    const walk = (node, inside) => {
        const attributes = node.attributes,
            name = node.name
        if (!SKIP.includes(name) && attributes["url-type"] !== "plain" && attributes["url-type"] !== "content")
            for (const attribute in attributes) if (LINKS.test(attribute)) file.parts.push({inside, url: attributes[attribute]})
        if (name === "text" && String(attributes.type || "").includes("tui"))
            file.unnamed += Array.from(String(node.text || "").matchAll(/\{\s*t: ?["']link["'](?!,\s*id:)/g)).length
        if (name === "transition" || name === "transition-include") file.transitions.push(attributes.name)
        if (name === "transition") {
            const response = node.children("default-response")[0]
            file.responses[attributes.name] = {
                again:
                    !!response &&
                    response.attributes.type !== "none" &&
                    ["", "."].includes(String(response.attributes.url || "").replace(/\?.*$/, "")),
                gives: response
                    ? mapNames(response.attributes["parameter-map"]).concat(
                          response
                              .children("parameter")
                              .filter(({attributes: given}) => given.from || given.value)
                              .map(({attributes: given}) => given.name)
                      )
                    : []
            }
        } else if (name === "transition-include") file.responses[attributes.name] = {from: attributes.location}
        if (name === "form-single" && /^\w+$/.test(attributes.transition || "")) {
            const sent = sends(node)
            if (sent) file.parts.push({inside, form: attributes.name, transition: attributes.transition, sent})
        }
        if (name === "subscreens-item" && attributes.location) file.items.push([attributes.name, attributes.location])
        else if (name === "section-include") {
            const [from, section] = String(attributes.location || "").split("#")
            file.parts.push({inside, from: from || location, name: section || attributes.name, without: []})
        } else if ((name === "form-single" || name === "form-list") && attributes.extends) {
            const [from, form] = attributes.extends.includes("#") ? attributes.extends.split("#") : [location, attributes.extends]
            file.parts.push({
                inside,
                from: from || location,
                name: form,
                without: node.children("field").map(field => `field ${field.attribute("name")}`)
            })
        }
        const within =
            HOLDERS.includes(name) && attributes.name
                ? inside.concat(name === "field" ? `field ${attributes.name}` : attributes.name)
                : inside
        for (const child of node.childNodes) walk(child, within)
    }
    const node = MNode.parse(location)
    if (!node) return file
    walk(node, [])
    for (const {attributes} of node.children("parameter"))
        if (attributes.required === "true" && !attributes.from && !attributes.value) file.required.push(attributes.name)
    for (const always of node.children("always-actions"))
        file.set.push(...always.children("set").map(({attributes}) => attributes.field))
    return file
}
const unresolved = (mounts, own, known = {}, records = {}) => {
    const files = new Map(),
        childrenOf = new Map()
    const file = location => {
        if (!files.has(location)) files.set(location, read(location))
        return files.get(location)
    }
    // a screen's subscreens by name, from its directory and its subscreens-items
    const children = location => {
        if (childrenOf.has(location)) return childrenOf.get(location)
        const found = new Map(),
            directory = ec.resource.getLocationReference(location.replace(/\.xml$/, ""))
        if (directory.getExists() && directory.isDirectory())
            for (const entry of Array.from(directory.getDirectoryEntries())) {
                const name = entry.getFileName()
                if (name.endsWith(".xml")) found.set(name.slice(0, -4), `${location.slice(0, -4)}/${name}`)
            }
        for (const [name, at] of file(location).items) found.set(name, at)
        childrenOf.set(location, found)
        return found
    }
    // every place of the mounts, by its path; and by its last name, for the paths that are looked for
    const places = new Map(),
        byName = new Map()
    const place = (path, location, depth) => {
        places.set(path.join("/"), location)
        const name = path[path.length - 1]
        if (!byName.has(name)) byName.set(name, [])
        byName.get(name).push(path)
        if (depth < 9) for (const [child, at] of children(location)) place(path.concat(child), at, depth + 1)
    }
    for (const [name, location] of Object.entries(mounts)) place([name], location, 0)
    const inOrder = (names, path) => path.reduce((next, name) => (name === names[next] ? next + 1 : next), 0) === names.length
    const looked = new Map()
    const lookFor = names => {
        const key = names.join("/"),
            last = names[names.length - 1],
            before = names.slice(0, -1)
        if (!looked.has(key))
            looked.set(
                key,
                (byName.get(last) || []).some(path => inOrder(names, path)) ||
                    (before.length > 0 &&
                        (byName.get(before[before.length - 1]) || []).some(
                            path => inOrder(before, path) && file(places.get(path.join("/"))).transitions.includes(last)
                        ))
            )
        return looked.get(key)
    }
    const resolves = (path, url) => {
        if (url.startsWith("//"))
            return lookFor(
                url
                    .slice(2)
                    .replace(/^q?apps\//, "")
                    .split("/")
                    .filter(name => name)
            )
        let at = path
        for (const name of url.split("/")) {
            if (name === "" || name === ".") continue
            if (name === "..") {
                at = at.slice(0, -1)
                continue
            }
            const here = places.get(at.join("/"))
            if (here == null) return false
            if (!children(here).has(name)) return file(here).transitions.includes(name)
            at = at.concat(name)
        }
        return true
    }
    // the links of a screen and of what it takes in: where each is written, and the url
    const links = location => {
        const all = [],
            taken = []
        const take = (from, parts) => {
            for (const part of parts) {
                if (part.url != null) {
                    all.push({from, url: part.url})
                    continue
                }
                if (part.form != null) {
                    all.push({from, ...part})
                    continue
                }
                const key = `${part.from}#${part.name}`
                // a database form (DbForm#) and a file named by an expression are not read
                if (taken.includes(key) || !part.from.startsWith("component://") || part.from.includes("${")) continue
                taken.push(key)
                take(
                    part.from,
                    file(part.from).parts.filter(
                        ({inside}) => inside.includes(part.name) && !part.without.some(field => inside.includes(field))
                    )
                )
            }
        }
        take(location, file(location).parts)
        return all
    }
    // the response of a transition of the screen, from the file it is taken in from
    const responseOf = (location, name, depth = 0) => {
        const response = file(location).responses[name]
        return response?.from && depth < 5 ? responseOf(response.from, name, depth + 1) : response
    }
    const unsent = new Set()
    // a link is right when it names something in one of the places its screen is at
    const right = new Set(),
        wrong = new Set(),
        linksOf = new Map()
    for (const [at, location] of places) {
        if (!location.startsWith(own)) continue
        if (!linksOf.has(location)) linksOf.set(location, links(location))
        const path = at.split("/")
        const locations = path.map((name, index) => places.get(path.slice(0, index + 1).join("/")))
        const over = locations.map(file)
        const set = over.flatMap(screen => screen.set)
        const required = new Set(
            over
                .flatMap((screen, index) => screen.required.concat(records[locations[index]] || []))
                .filter(name => !set.includes(name))
        )
        for (const {from, url: written, form, transition, sent} of linksOf.get(location)) {
            if (form != null) {
                const response = responseOf(location, transition)
                if (!response?.again || known[from]?.includes(form)) continue
                const missing = Array.from(required).filter(name => !sent.includes(name) && !response.gives.includes(name))
                if (missing.length)
                    unsent.add(
                        `${location}: ${form} does not send ${missing.join(", ")}${from === location ? "" : ` (of ${from})`}`
                    )
                continue
            }
            const line = `${location}: ${written}${from === location ? "" : ` (of ${from})`}`
            if (right.has(line) || known[from]?.includes(written)) continue
            const url = written.replace(/\$\{appRoot\}/g, path[0]).replace(/\?.*$/, "")
            if (url === "" || url === "." || url.includes("${") || /^(?:\w+:|#|\/(?!\/))/.test(url)) continue
            if (resolves(path, url)) right.add(line)
            else wrong.add(line)
        }
    }
    // of the own component's files, a template's too
    const component = own.split("/").slice(0, 3).join("/") + "/"
    const unnamed = Array.from(files)
        .filter(([location, {unnamed: links}]) => links && location.startsWith(component))
        .map(([location, {unnamed: links}]) => `${location}: ${links}`)
    return {
        count: right.size,
        unresolved: Array.from(wrong)
            .filter(line => !right.has(line))
            .sort(),
        unsent: Array.from(unsent).sort(),
        unnamed: unnamed.sort()
    }
}
;({unresolved})
