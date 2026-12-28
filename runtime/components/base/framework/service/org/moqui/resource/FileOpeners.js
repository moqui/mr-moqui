// The screens the current user may open or import a file with, for a screen drawn on the server (a terminal's): the
// file-opener shell providers of their apps, as moqui.files (WebrootExt.js) has them in the browser. Only within a render,
// as the links are the render's. What an opener does with the file is its screen's own to check (DocumentSources.js fileFor).
const extensionOf = name => /\.([^./\\]+)$/.exec(String(name || ""))?.[1].toLowerCase() || ""

// The openers for a file: fileSource its typed keys, a map or their JSON. Each {name, label, icon, url}, the url with the
// source in it; one for a name, the current app's first, in sequence order.
function openersFor(fileSource, fileName) {
    const extension = extensionOf(fileName)
    if (!fileSource || !extension) return []
    const source = encodeURIComponent(typeof fileSource === "string" ? fileSource : JSON.stringify(fileSource))
    const path = Array.from(sri.getScreenUrlInfo().fullPathNameList || []).map(String)
    const isCurrent = app => app.name === path[1]
    const found = new Map()
    const apps = Array.from(sri.getShellProviders("fileOpeners")?.apps || [])
    for (const app of [...apps.filter(isCurrent), ...apps.filter(app => !isCurrent(app))])
        for (const {name, label, icon, url, extensions, sequence} of app.providers?.fileOpeners || []) {
            if (found.has(name) || !Array.from(extensions).includes(extension)) continue
            found.set(name, {name, label, icon, url: `${url}${url.includes("?") ? "&" : "?"}fileSource=${source}`, sequence: sequence || 0})
        }
    return [...found.values()].sort((a, b) => a.sequence - b.sequence)
}

;({openersFor})
