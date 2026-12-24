// The reader the source rules on transition methods share (OWASP ASVS 3.5.3 and 4.1.4): the framework's TransitionMethods.spec.js,
// dev-aide's and mr-marble's. It reads the text of screens: each transition with its method, and under a screen's own name what
// it runs as it is loaded, and what of those a GET reaches that names a service of a writing verb, runs a job or writes a record.
// test#, export# and download# are not taken for reads: a test signs in to another server, or sets what it tests active again.
// What it cannot see: a write inside a service whose verb reads or in another file (a script module, a .qvue or .tui.json, an
// included script); a service whose name comes whole from a parameter or a field, or from a constant of another file; a method
// called by a computed name (row["delete"]()) or passed uncalled; a write to the session; and a read that takes long.
const READS = /^(?:calculate|check|compare|count|decorate|estimate|evaluate|explain|find|get|list|lookup|parse|preview|query|read|render|scan|score|search|show|suggest|validate|versions)#/
const TRANSITION = /<transition\s((?:[^>"']|"[^"]*"|'[^']*')*?)(?:\/>|>([^]*?)<\/transition>)/g
const WRITING = [/<(entity-(?:create|update|delete|store|set|delete-by-condition))\b/g, /\.(createOrUpdate|deleteAll|create|store|update|delete)\s*(?:\?\.)?\(\s*\)/g,
    /\.(createBulk|updateAll|deleteRelated|deleteWithRelated|setVector|runSqlUpdateConf|sqlUpdate|setPreference|internalLoginUser|login\w+|logout\w+|viewEmailMessage|handle\w+RestCall)\s*(?:\?\.)?\(/g,
    /\.(put(?:Text|Bytes|Stream|Upload|Content)|makeChangeSet|restoreVersion|writeZip|writeTarGz|deleteDocument|deleteMatching|startRun)\s*(?:\?\.)?\(/g,
    /\.service\s*\.(job|special)\(/g, /\bec\.cache\s*\.(clear\w*)\(/g, /\bgetCache\([^)]*\)\s*\??\.\s*(clear|put\w*|remove\w*|getAndRemove)\(/g]
// a service's name as a string begins it, in an attribute, a script or a template string: whole (a.BServices.store#Row), after a
// constant or a ${} ("store#Row", `${SERVICES}.store#Row`), before one ("store#" + noun); or its verb apart from its noun:
// .name("store", noun), verb + "#Row". A name in a constant is found where the constant is made
const SERVICE = /["'`](?:(?:[\w.]|\$\{[^}]*\})*[.}])?([a-z]\w*)#([\w.]*)|\.name\(\s*["'`](\w+)["'`]\s*,\s*(?:["'`]([\w.]+))?|\+\s*["'`]#([A-Z]\w*)["'`]/g
const writesOf = (body, computes) => {
    const services = Array.from(body.replace(/&quot;/g, '"').matchAll(SERVICE))
        .map(([, verb, noun, apart, of, alone]) => (alone ? `?#${alone}` : `${verb || apart}#${noun || of || ""}`)).filter((name) => !READS.test(name) && !computes.includes(name))
    return Array.from(new Set(services.concat(WRITING.flatMap((pattern) => Array.from(body.matchAll(pattern)).map(([, name]) => name))))).sort()
}
// a screen's transitions, and under its own name what it runs as it is loaded
const read = (path, text) => {
    const xml = text.replace(/<!--[^]*?-->/g, "")
    return Array.from(xml.matchAll(TRANSITION)).map(([, attributes, body]) => ({
        name: `${path}#${/\bname="([^"]*)"/.exec(attributes)?.[1]}`, method: /\bmethod="([^"]*)"/.exec(attributes)?.[1], body: body || "",
    })).concat({ name: path, method: "get", body: xml.replace(TRANSITION, "") })
}
// the transitions with no method, and what the GETs write but for the services in computes, which only compute though their
// verb does not say so
const found = (all, computes = []) => ({
    undeclared: all.filter(({ method }) => !["get", "post", "put", "patch", "delete", "any"].includes(method)).map(({ name }) => name),
    writing: all.filter(({ method }) => method === "get" || method === "any")
        .flatMap(({ name, body }) => writesOf(body, computes).map((write) => `${name}: ${write}`)),
})
// every screen under the directories (component/directory) that are there
const screensOf = (directories) => {
    const all = []
    const walk = (ref, path) => {
        for (const child of Array.from(ref.getDirectoryEntries())) {
            const name = `${path}/${child.getFileName()}`
            if (name.endsWith(".xml")) all.push(...read(name, child.getText()))
            // a screen's own sources are not in the built libraries beside webroot's
            else if (child.isDirectory() && !/\/(?:css|js|libs)$/.test(name)) walk(child, name)
        }
    }
    for (const directory of directories) {
        const ref = ec.resource.getLocationReference(`component://${directory}`)
        if (ref.getExists()) walk(ref, directory)
    }
    return all
}
// what found answers for the directories, against writesOnGet, a map of a transition or page to the writes reviewed for it:
// unreviewed are writes it does not name, gone the ones it names that are no more
const review = (directories, writesOnGet, computes) => {
    const all = screensOf(directories)
    const { undeclared, writing } = found(all, computes)
    const reviewed = Object.entries(writesOnGet).flatMap(([name, writes]) => writes.map((write) => `${name}: ${write}`))
    return { count: all.length, undeclared, unreviewed: writing.filter((line) => !reviewed.includes(line)),
        gone: reviewed.filter((line) => !writing.includes(line)) }
}
;({ read, found, review })
