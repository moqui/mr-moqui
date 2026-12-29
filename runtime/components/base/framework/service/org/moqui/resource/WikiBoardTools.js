// CC0 plus patent grant. What the tools of a whiteboard's screens do (board_read, board_draw, board_change), as the user
// and on the board as it is now: the live one when people have it open. The shapes are WikiBoardDraw.js's. A change reads
// the board, works out its elements and writes them all at once (CollabServices.edit#CollabBoard); when someone changed one
// of them in between it is worked out anew, so nothing is written over.

const COLLAB = 'org.moqui.resource.CollabServices.'
const {denied, refused} = ec.resource.script('component://framework/service/org/moqui/Refusals.js')
const {board, fileText, short, given, idOf} = ec.resource.script('component://framework/service/org/moqui/resource/WikiBoardDraw.js')
const call = (name, parameters) => ec.service.sync().name(name).parameters(parameters).disableAuthz().call() || {}
const {find} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const failed = () => { if (ec.message.hasError()) { const why = ec.message.errorsString; ec.message.clearErrors(); throw refused(why) } }
const count = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`
const named = (id, text) => text ? `"${short(text, 40)}"` : idOf(id)

// The user's leg in a live call that has the board open and lets them do more there than the wiki does: a board on a call's
// stage is seen and drawn on by those in the call, whoever may open its page.
function legOf(wikiPageId, edit) {
    const access = call('org.moqui.resource.WikiServices.get#WikiPageAccess', {wikiPageId})
    ec.message.clearErrors()
    if (access.canView && (!edit || access.canUpdate && !access.readOnly)) return {}
    for (const shown of find('moqui.call.CallBoard', {wikiPageId, closedDate: null}).list()) {
        const people = find('moqui.call.CallParticipant', {callSessionId: shown.callSessionId, userId: ec.user.userId, admissionStatusId: 'CasAdmitted'}).list()
        for (const person of people) for (const leg of find('moqui.call.CallLeg', {callParticipantId: person.callParticipantId, statusId: 'ClsAnswered'}).list()) {
            const place = {callSessionId: shown.callSessionId, callLegId: leg.callLegId}
            const grant = call('org.moqui.call.MeetingBoardServices.get#MeetingBoardGrant', {wikiPageId, userId: ec.user.userId, ...place})
            ec.message.clearErrors()
            if (edit ? grant.canEdit : grant.canView) return place
        }
    }
    return {}
}
function open(wikiPageId, edit) {
    if (!wikiPageId) throw refused('wikiPageId is required: the id of the board\'s page')
    const leg = legOf(wikiPageId, edit)
    const read = call(COLLAB + 'get#CollabBoard', {documentKey: 'WikiPage:' + wikiPageId, ...leg})
    failed()
    if (edit && !read.canEdit) throw denied('You may look at this board and not change it')
    return {leg, board: board(read.scene)}
}
// Work out a change of the board and write it; again when someone changed a part of it meanwhile.
function write(wikiPageId, work) {
    for (let turn = 0; turn < 4; turn++) {
        const at = open(wikiPageId, true), made = work(at.board)
        if (!made.elements.length) return made
        const out = call(COLLAB + 'edit#CollabBoard', {documentKey: 'WikiPage:' + wikiPageId, elementList: made.elements, ...at.leg})
        failed()
        if (!out.changedIdList?.length) return made
    }
    throw refused('Others are changing these shapes just now: read the board and try again')
}

function read({wikiPageId, frame, ids}) {
    return open(wikiPageId).board.describe({frame, ids: Array.from(ids || [])})
}
const overlapsOf = made => made.overlaps.length ? {overlaps: made.overlaps, hint: 'Put these right with board_change, or tell the user.'} : {}
const plan = p => ({items: Array.from(p.items || []), links: Array.from(p.links || []), frame: p.frame, direction: p.direction})
// Shapes of Mermaid come as {source, shapes} once the user's page turned it into them (agent-tool mermaid), else as its text.
function drawing(p) {
    if (!given(p.mermaid)) return b => b.draw(plan(p))
    if (!p.mermaid.shapes) throw refused('Mermaid is turned into shapes by the user\'s open page, and none follows this conversation: give items and links instead')
    if (p.items?.length || p.links?.length) throw refused('Give mermaid, or items and links, not both')
    return b => b.trace(p.mermaid, p.frame)
}
function draw(p) {
    const made = write(p.wikiPageId, drawing(p))
    const out = {at: made.at, shapes: made.shapes, arrows: made.arrows, ...(made.frame ? {frame: made.frame} : {}), ...(Object.keys(made.ids).length ? {idsMade: made.ids} : {}), ...overlapsOf(made)}
    return {...out, inverse: made.inverse}
}
function change(p) {
    const made = write(p.wikiPageId, b => b.change(Array.from(p.changes || [])))
    return {changed: made.changed, ...(made.alsoDeleted.length ? {alsoDeleted: made.alsoDeleted} : {}), ...overlapsOf(made), inverse: made.inverse}
}
function takeBack(wikiPageId, inverse) {
    const made = write(wikiPageId, b => b.takeBack(inverse))
    if (made.left.length) ec.message.addMessage('Left as they are, since someone changed them: ' + made.left.map(l => named(l.id, l.text)).join(', '))
    return {undone: made.elements.length}
}

// In words what a call would do, for the card its user approves: worked out on the board as it is, so what cannot be done
// is told before anyone is asked. With the words go the names of the parameters that they tell whole ({words, tells}).
const previewDraw = p => wordsOfDraw(p, open(p.wikiPageId, true).board)
const previewChange = p => wordsOfChange(p, open(p.wikiPageId, true).board)
const MAX_SAID = 24
// whether a text stands whole where it is cut at `max`
const fits = (text, max) => !given(text) || short(text, max) === String(text).trim()
const some = parts => parts.slice(0, MAX_SAID).join(', ') + (parts.length > MAX_SAID ? ` and ${parts.length - MAX_SAID} more` : '')
const place = p => [...(given(p.x) || given(p.y) ? [`at ${p.x ?? 'its x'}, ${p.y ?? 'its y'}`] : []), ...(given(p.width) || given(p.height) ? [`${p.width ?? 'its width'} by ${p.height ?? 'its height'}`] : [])]
// a shape of a call and how it is to be, as: "Ship" (a diamond, green, with a link to /apps/x)
function wordsOfItem(item) {
    const how = [...(given(item.shape) && item.shape !== 'rectangle' ? [String(item.shape)] : []), ...(given(item.color) ? [String(item.color)] : []), ...place(item), ...(given(item.link) ? [`with a link to ${short(item.link, 120)}`] : [])]
    return (given(item.text) ? `"${short(item.text, 60)}"` : 'one with no text') + (how.length ? ` (${how.join(', ')})` : '')
}
function wordsOfDraw(p, b) {
    const asked = plan(p), made = drawing(p)(b)
    // its source is not told: the card has it under Details
    if (given(p.mermaid)) return {tells: fits(p.frame, 60) ? ['frame'] : [], words: `Draws a Mermaid diagram of ${count(made.shapes.length, 'shape')} and ${count(made.arrows.length, 'line')} in the new frame "${short(p.frame || 'Mermaid', 60)}".`}
    // an arrow goes from and to a shape of the call by its text, or one on the board by what is in it
    const end = id => { const item = asked.items.find(one => given(one.id) && String(one.id) === String(id)); if (item) return given(item.text) ? `"${short(item.text, 40)}"` : short(id, 40); const e = b.find(id, 'link'); return named(e.id, b.textOf(e)) }
    const arrow = link => `${end(link.from)} to ${end(link.to)}` + (given(link.text) || given(link.color) || String(link.dashed) === 'true' ? ` (${[...(given(link.text) ? [`"${short(link.text, 60)}"`] : []), ...(given(link.color) ? [String(link.color)] : []), ...(String(link.dashed) === 'true' ? ['dashed'] : [])].join(', ')})` : '')
    const lines = [...(asked.items.length ? [`Draws ${count(asked.items.length, 'shape')}: ${some(asked.items.map(wordsOfItem))}.`] : []), ...(asked.links.length ? [`Draws ${count(made.arrows.length, 'arrow')}: ${some(asked.links.map(arrow))}.`] : [])]
    lines.push((made.frame ? `In the ${made.newFrame ? 'new ' : ''}frame "${short(p.frame, 60)}"` : 'In free room') + (given(p.direction) ? `, laid out to go ${short(p.direction, 10)}.` : '.'))
    const tells = [...(asked.items.length <= MAX_SAID && asked.items.every(item => fits(item.text, 60) && fits(item.link, 120)) ? ['items'] : []), ...(asked.links.length <= MAX_SAID && asked.links.every(link => fits(link.text, 60)) ? ['links'] : []), ...(fits(p.frame, 60) ? ['frame'] : []), 'direction']
    return {words: [...lines, ...made.overlaps].join('\n'), tells}
}
function wordsOfChange(p, b) {
    const changes = Array.from(p.changes || [])
    const lines = changes.map((c, i) => {
        const e = b.find(c.id, `change ${i + 1}`), name = `${e.type} ${named(e.id, b.textOf(e))}`
        if (String(c.delete) === 'true') return `Deletes the ${name}${e.type === 'frame' ? ' with what is in it' : ''}`
        const does = [...(given(c.x) || given(c.y) ? ['moves it to ' + place({x: c.x, y: c.y})[0].slice(3)] : []), ...(given(c.dx) || given(c.dy) ? [`moves it by ${c.dx ?? 0}, ${c.dy ?? 0}`] : []), ...(given(c.text) ? [`its text to "${short(c.text, 80)}"`] : c.text === '' ? ['takes its text out'] : []),
            ...(given(c.width) || given(c.height) ? ['its size to ' + place({width: c.width, height: c.height})[0]] : []), ...(given(c.color) ? [`its color to ${c.color}`] : []),
            ...(given(c.link) ? [`its link to ${short(c.link, 120)}`] : c.link === '' ? ['takes its link out'] : []), ...(given(c.frame) ? [`puts it in the frame ${short(c.frame, 60)}`] : c.frame === '' ? ['takes it out of its frame'] : [])]
        return `Changes the ${name}: ${does.join(', ')}`
    })
    const made = b.change(changes)
    if (made.alsoDeleted.length) lines.push(`Deletes ${count(made.alsoDeleted.length, 'more part')} that hung on those`)
    const whole = lines.length <= 40 && changes.every(c => fits(c.text, 80) && fits(c.link, 120) && fits(c.frame, 60))
    return {words: [...lines.slice(0, 40), ...(lines.length > 40 ? [`and ${lines.length - 40} more`] : []), ...made.overlaps].join('\n'), tells: whole ? ['changes'] : []}
}

// A board kept as a file (Dev AIDE's): its text after a call's shapes or changes, made by the same rules, and what that does in
// words. `text` is null for a board that is not there yet.
function redraw(text, p, schemes) {
    const scene = text ? JSON.parse(text) : {type: 'excalidraw', elements: []}
    const changing = p.changes && p.changes.length
    const {words} = changing ? wordsOfChange(p, board(scene, schemes)) : wordsOfDraw(p, board(scene, schemes))
    const made = changing ? board(scene, schemes).change(Array.from(p.changes)) : drawing(p)(board(scene, schemes))
    return {text: fileText(scene, made.elements), words, overlaps: made.overlaps}
}
// A board's text in words, as board_read tells it.
const describe = (text, {frame, ids}) => board(text ? JSON.parse(text) : {elements: []}).describe({frame, ids: Array.from(ids || [])})

// A new board in a space, or in the user's own notes, and the screen that shows it.
function create({wikiSpaceId, pageName}) {
    const made = call('org.moqui.resource.WikiServices.create#WikiBoard', {wikiSpaceId: wikiSpaceId || null, pageName})
    failed()
    const root = ec.resource.script('component://framework/service/org/moqui/ui/CommsLinks.js').appRoot().replace(/^\/qapps\//, '/apps/')
    return {wikiPageId: made.wikiPageId, screen: `${root}/Boards/Board?wikiPageId=${encodeURIComponent(made.wikiPageId)}`}
}

// Who sees a wiki page, for the card of an agent's tool that changes it (AgentServices.get#DocumentReaders).
function readers(wikiPageId) {
    const page = find('moqui.resource.wiki.WikiPage', {wikiPageId}).one()
    const sees = page && call('org.moqui.resource.WikiServices.get#WikiPageAccess', {wikiPageId}).canView
    const may = sees || page && legOf(wikiPageId).callLegId
    ec.message.clearErrors()
    if (!may) { ec.message.addError(ec.l10n.localize('Page not found')); return {} }
    const space = find('moqui.resource.wiki.WikiSpace', {wikiSpaceId: page.wikiSpaceId}).one()
    const title = String(page.pagePath || '').split('/').pop() || space?.description || page.wikiSpaceId
    // one whom only a call lets see it is told no more than that: who is in its space or its room is not theirs to know
    if (!sees) return {title, readers: 'those in the call that shows it', outsideList: []}
    const people = ids => {
        const others = [...new Set(ids)].filter(id => id !== ec.user.userId)
        const names = others.slice(0, 5).map(id => { const user = find('moqui.security.UserAccount', {userId: id}).one(); return user?.userFullName || user?.username || id })
        return others.length > 5 ? `${names.join(', ')} and ${others.length - 5} more` : names.join(', ')
    }
    const said = []
    const room = find('moqui.chat.ChatRoom', {wikiSpaceId: page.wikiSpaceId}).one()
    if (room) {
        const members = find('moqui.chat.ChatRoomMember', {chatRoomId: room.chatRoomId, leftDate: null}).list().map(m => m.userId).filter(Boolean)
        const others = people(members)
        said.push(others ? `${others} in the room ${short(room.roomName || 'of the chat', 60)}` : `only you in the room ${short(room.roomName || 'of the chat', 60)}`)
        if (room.visibilityEnumId && room.visibilityEnumId !== 'CrvMembers') said.push('everyone else who may read the room')
    } else {
        // a page is seen by those its space lets in, and one restricted by those of them it names
        const rows = entity => find(entity, entity.endsWith('PageUser') ? {wikiPageId} : {wikiSpaceId: page.wikiSpaceId}).list().filter(u => u.allowView === 'Y' || u.allowAdmin === 'Y').map(u => u.userId)
        const limited = [...(space?.restrictView === 'Y' ? [rows('moqui.resource.wiki.WikiSpaceUser')] : []), ...(page.restrictView === 'Y' ? [rows('moqui.resource.wiki.WikiPageUser')] : [])]
        if (!limited.length) said.push(`every user, in the space ${short(space?.description || page.wikiSpaceId, 60)}`)
        else {
            const others = people(limited.reduce((a, b) => a.filter(id => b.includes(id))))
            said.push(others || 'only you')
            said.push('administrators')
        }
    }
    // a public site shows a page's published version, which a change leaves as it is
    const outsideList = []
    for (const shown of find('moqui.call.CallBoard', {wikiPageId, closedDate: null}).list()) {
        const session = find('moqui.call.CallSession', {callSessionId: shown.callSessionId}).one()
        if (session && session.statusId !== 'CssEnded') said.push('those in the call that shows it')
    }
    return {title, readers: [...new Set(said)].join(', and '), outsideList}
}
;({read, draw, change, takeBack, previewDraw, previewChange, redraw, describe, create, readers})
