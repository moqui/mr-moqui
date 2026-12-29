// Expand a wiki board reference where markdown accepts wiki links. Look up only previously indexed
// targets visible to this reader. Other links keep the markdown renderer's normal behavior.
function expandBoards(text, pageId) {
    if (!pageId || !text.includes('[[')) return text
    const call = (verb, params) => ec.service.sync().name('org.moqui.resource.WikiServices.' + verb).parameters(params).call()
    const links = call('get#WikiPageLinks', {wikiPageId:pageId}).linkList || []
    const targets = new Map(links.filter(link => link.found && link.linkTarget.startsWith('wiki:'))
        .map(link => [link.linkTarget, link.toWikiPageId]))
    const boards = new Map()
    let commsRoot = null
    let fence = ''
    return text.split('\n').map(line => {
        const delimiter = line.match(/^ {0,3}(`{3,}|~{3,})/)
        if (delimiter) {
            const token = delimiter[1]
            if (!fence) fence = token
            else if (token[0] === fence[0] && token.length >= fence.length) fence = ''
            return line
        }
        if (fence) return line
        return line.split(/(`[^`]*`)/).map((part,index) => index % 2 ? part :
            part.replace(/\[\[([^\]|\n]+)(?:\|([^\]\n]+))?\]\]/g, (original,path,label) => {
                const id = targets.get('wiki:' + path.trim())
                if (!id) return original
                if (!boards.has(id)) {
                    const info = call('get#WikiPageInfo', {wikiPageId:id})
                    boards.set(id,info.wikiType === 'excalidraw' ? info : null)
                }
                const board = boards.get(id)
                if (!board) return original
                commsRoot ??= ec.resource.script('component://framework/service/org/moqui/ui/CommsLinks.js').appRoot()
                const url = commsRoot + '/Boards/Board'
                const query = '?wikiPageId=' + encodeURIComponent(id)
                const title = WebUtilities.encodeHtml(label || board.pageName)
                const preview = (board.attachmentList || []).some(a => a.filename === '_board.svg')
                    ? '<img alt="" src="' + url + '/image' + query + '&amp;filename=_board.svg"> ' : ''
                return '<a href="' + url + query + '">' + preview + title + '</a>'
            })).join('')
    }).join('\n')
}
// After a version is saved, the board's files its scene no longer shows go, so a board's attachments do not grow
// with every image ever placed on it (board@max-total-image-bytes caps them). Kept: the previews (_board*.svg), a
// meeting snapshot's capture.png, and a file written in the last graceMillis (ten minutes), whose element may not have reached the
// saved scene yet. An older version that showed a removed image shows it no more. Out: the names removed; a file that
// will not delete is logged and the others go on.
const previewName = /^_board.*\.svg$/
// the attachments that the images on a board show
const shownFiles = scene => {
    const files = scene?.files || {}
    return new Set((Array.isArray(scene?.elements) ? scene.elements : [])
        .filter(e => e && !e.isDeleted && e.type === 'image' && files[e.fileId]?.attachmentName)
        .map(e => files[e.fileId].attachmentName))
}
function pruneFiles(wikiPageId, versionName, graceMillis = 600000) {
    const info = ec.service.sync().name('org.moqui.resource.WikiServices.get#WikiPageInfo').parameters({wikiPageId}).disableAuthz().call() || {}
    if (info.wikiType !== 'excalidraw' || !info.pageReference) return []
    let scene
    try { scene = JSON.parse(info.pageReference.getText(versionName || null)) }
    catch (e) { ec.logger.warn('Board ' + wikiPageId + ' version ' + versionName + ' is not a scene; its files are kept: ' + e); return [] }
    const shown = shownFiles(scene)
    const since = Number(ec.user.nowTimestamp) - graceMillis
    // when the file was written: its time, else (a database file) its current version's
    const written = file => Number(file.lastModified || 0) ||
        Number(file.resourceReference.supportsVersion() ? file.resourceReference.getCurrentVersion()?.getVersionDate() || 0 : 0) ||
        Number(ec.user.nowTimestamp)
    const removed = []
    for (const file of Array.from(info.attachmentList || [])) {
        const name = String(file.filename)
        if (shown.has(name) || previewName.test(name) || name === 'capture.png' || (graceMillis > 0 && written(file) > since)) continue
        try { file.resourceReference.delete(); removed.push(name) }
        catch (e) { ec.logger.error('Could not remove board file ' + name + ' of page ' + wikiPageId + ': ' + e) }
    }
    return removed
}
// What upload#WikiPageAttachment has left for a board: {images, bytes, imageBytes}, how many images more, their bytes together and those
// of one. So a page asks before it uploads the first of many.
function imageRoom(wikiPageId) {
    const info = ec.service.sync().name('org.moqui.resource.WikiServices.get#WikiPageInfo').parameters({wikiPageId}).disableAuthz().call() || {}
    if (info.wikiType !== 'excalidraw') return null
    const images = Array.from(info.attachmentList || []).filter(file => !previewName.test(String(file.filename)))
    const limit = name => Number(ec.factory.getConfValue('board@' + name))
    return {images: Math.max(0, limit('max-images') - images.length), imageBytes: limit('max-image-bytes'),
        bytes: Math.max(0, limit('max-total-image-bytes') - images.reduce((sum, file) => sum + Number(file.resourceReference.getSize() || 0), 0))}
}
// Removes images that were uploaded for a board and not put on it (an Add that was stopped or refused), for a user who may change
// it. One the board shows, as it is now, stays, as do its previews. Out: the names removed.
function removeUnused(wikiPageId, names) {
    const board = ec.service.sync().name('org.moqui.resource.CollabServices.get#CollabBoard').parameters({documentKey: 'WikiPage:' + wikiPageId}).disableAuthz().call()
    if (ec.message.hasError() || !board?.canEdit) return []
    const shown = shownFiles(JSON.parse(board.scene)), asked = new Set(names)
    const info = ec.service.sync().name('org.moqui.resource.WikiServices.get#WikiPageInfo').parameters({wikiPageId}).disableAuthz().call() || {}
    const removed = []
    // the right was asked above: that of the board
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        for (const file of Array.from(info.attachmentList || [])) {
            const name = String(file.filename)
            if (!asked.has(name) || shown.has(name) || previewName.test(name) || name === 'capture.png') continue
            try { file.resourceReference.delete(); removed.push(name) }
            catch (e) { ec.logger.error('Could not remove board file ' + name + ' of page ' + wikiPageId + ': ' + e) }
        }
    } finally { if (!wasDisabled) ec.artifactExecution.enableAuthz() }
    return removed
}
;({expandBoards, pruneFiles, imageRoom, removeUnused})
