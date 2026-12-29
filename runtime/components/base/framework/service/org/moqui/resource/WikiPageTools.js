// CC0 plus patent grant. What the tools of a wiki page do for agents (page_read, page_edit: framework/screen/AgentPageTools.xml for
// the screens, CollabServices read#Page and change#Page for agents outside), as the user and on the page as it is now: the live
// document when people have it open. CollabServices.edit#CollabPage makes the changes, all or none.

const COLLAB = 'org.moqui.resource.CollabServices.'
const {refused} = ec.resource.script('component://framework/service/org/moqui/Refusals.js')
const {find} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
// what went wrong is in the messages, which the caller reads or clears
const run = (name, parameters) => ec.service.sync().name(name).parameters(parameters).disableAuthz().call() || {}
const failed = () => { if (ec.message.hasError()) { const why = ec.message.errorsString; ec.message.clearErrors(); throw refused(why) } }
const given = value => value !== null && value !== undefined
const short = (text, max) => { const line = String(text ?? '').replace(/\s+/g, ' ').trim(); return line.length > max ? line.slice(0, max - 1) + '…' : line }
// past this a page is told by its headings, to be read by its sections
const MOST = 60000
// both texts of an edit are kept with its call for Take back, no larger than this together
const INVERSE_MOST = 200000
// one that is not there and one the user may not read are told alike
const NONE = 'There is no such page, or you may not read it: name it by its id, or as SPACE/Parent/Page'

/**
 * Whether agents are kept from the pages of a space: those of a chat room they do not read, and for the user of a remote chat
 * member all but those of the rooms of its open turns (docs/ai/MCP.md "Remote chat members"). An edit's answer has text of the
 * page too, so it is asked as a read.
 */
function keptFromAgents(wikiSpaceId) {
    const room = find('moqui.chat.ChatRoom', {wikiSpaceId}).selectField('chatRoomId').one()
    if (!room) return run('org.moqui.agent.RemoteAgentServices.get#TurnRooms', {}).remoteMember !== false
    const {hiddenRoomIdList} = run('org.moqui.chat.ChatServices.find#AgentHiddenRooms', {chatRoomIdList: [room.chatRoomId]})
    return !hiddenRoomIdList || hiddenRoomIdList.length > 0
}

// how the resources of agents outside name a page: the space and the path, each part encoded, and a space alone for its root page
const ADDRESS = 'moqui://wiki/'
function placeOf(address) {
    try { return address.slice(ADDRESS.length).replace(/[?#].*$/, '').split('/').map(decodeURIComponent).join('/') } catch (e) { return '' }
}
/** The page named by its id, as space/path or by its address, that agents may read. */
function pageOf(named) {
    const said = String(named ?? '').trim()
    const address = said.startsWith(ADDRESS)
    const name = address ? placeOf(said) : said
    let page = name && !address ? find('moqui.resource.wiki.WikiPage', {wikiPageId: name}).one() : null
    const at = name.includes('/') || !address ? name.indexOf('/') : name.length
    if (!page && at > 0) {
        const id = run('org.moqui.resource.WikiServices.get#WikiPageId', {wikiSpaceId: name.slice(0, at), pagePath: name.slice(at + 1)}).wikiPageId
        ec.message.clearErrors()
        page = id ? find('moqui.resource.wiki.WikiPage', {wikiPageId: id}).one() : null
    }
    if (!page) throw refused(NONE)
    const access = run('org.moqui.resource.WikiServices.get#WikiPageAccess', {wikiPageId: page.wikiPageId})
    ec.message.clearErrors()
    const kept = !access.canView || keptFromAgents(page.wikiSpaceId)
    ec.message.clearErrors()
    if (kept) throw refused(NONE)
    return {wikiPageId: page.wikiPageId, key: 'WikiPage:' + page.wikiPageId, title: String(page.pagePath || '').split('/').pop() || page.wikiSpaceId}
}

const namesOf = ids => ids.length ? run('org.moqui.ui.WatchServices.get#UserNames', {userIdList: [...new Set(ids.map(String))]}).nameMap || {} : {}
const agentName = (one, names) => `${one.agent} for ${names[one.userId] || 'someone'}`

/** Who else is at work on the page (get#CollabPage): the people whose own changes are in no version yet, and the agents. */
function others(now) {
    const agents = Array.from(now.agentList || []).filter(one => !one.own)
    const people = Array.from(now.editorIdList || []).map(String).filter(id => id !== ec.user.userId)
    const names = namesOf([...people, ...agents.map(one => one.userId)])
    const out = {}
    if (people.length) out.people_editing = people.map(id => names[id] || 'someone')
    if (agents.length) out.agents = agents.map(one => ({agent: agentName(one, names), section: one.section,
        ...(one.taken ? {works_on_it_until: ec.l10n.format(one.untilDate, "yyyy-MM-dd'T'HH:mm:ssXXX")} : {})}))
    return out
}

const bare = name => String(name ?? '').trim().replace(/^#+\s*/, '')
const revisionsOf = parts => Object.fromEntries(parts.map(part => [part.section, part.revision]))
const whole = part => String(part.heading ?? '') + part.text

function read(p) {
    const page = pageOf(p.wikiPageId ?? p.page)
    const now = run(COLLAB + 'get#CollabPage', {documentKey: page.key})
    failed()
    let parts = Array.from(now.sectionList || [])
    const wanted = Array.from(p.sections || []).map(bare)
    const out = {page: page.wikiPageId, title: page.title, may_edit: now.canEdit === true}
    if (now.markdown === false) out.note = 'This page is not Markdown, so page_edit does not change it'
    if (wanted.length) {
        const missing = wanted.filter(name => !parts.some(part => part.section === name))
        parts = parts.filter(part => wanted.includes(part.section))
        if (missing.length) out.not_there = missing
    }
    const text = wanted.length ? parts.map(whole).join('\n') : String(now.text ?? '')
    const from = Math.max(0, Math.floor(Number(p.from)) || 0)
    if (text.length > MOST && !from && !wanted.length && parts.length > 1) {
        out.note = 'The page is long: read it by its sections'
        out.sections = parts.map(part => ({section: part.section, level: part.level, characters: part.text.length}))
        return {...out, ...others(now)}
    }
    let end = Math.min(text.length, from + MOST)
    if (end < text.length) {
        // not within a character that is two of them
        if (/[\uD800-\uDBFF]/.test(text[end - 1])) end--
        out.note = `This is a part: read on with from ${end}, of ${text.length} characters`
    }
    return {...out, text: text.slice(from, end), revisions: revisionsOf(parts), ...others(now)}
}

function ask(page, p, more) {
    const changeList = Array.from(p.changes || [])
    if (!changeList.length && !given(p.working_on)) throw refused('Give changes, or working_on')
    const out = run(COLLAB + 'edit#CollabPage', {documentKey: page.key, changeList, workingOn: p.working_on ?? null, workingMinutes: p.minutes || null, ...more})
    failed()
    return out
}
// what an edit that was not made is told: why, and the sections it is of as they are now
function movedOf(out) {
    const parts = Array.from(out.sectionList || []), moved = Array.from(out.movedList)
    const names = new Set(moved.map(one => bare(one.section)).filter(Boolean))
    const now = parts.filter(part => names.has(part.section))
    return {written: false, why: moved.map(one => `change ${one.change}${one.section ? ` (${bare(one.section)})` : ''}: ${one.why}`),
        ...(now.length ? {now: now.map(part => ({section: part.section, revision: part.revision, text: part.text}))} : {}),
        hint: now.length === names.size && now.length ? 'Make your changes anew on these' : 'Read the page again and make your changes anew'}
}
// a screen's tool is approved for the page its call names, and runs for no other: by the id, not by a path
function pageById(p) {
    const page = pageOf(p.wikiPageId)
    if (page.wikiPageId !== p.wikiPageId) throw refused(`Give wikiPageId as ${page.wikiPageId}, the id of that page`)
    return page
}
function edit(p) {
    const page = given(p.wikiPageId) ? pageById(p) : pageOf(p.page)
    const out = ask(page, p, {})
    if (out.movedList) return movedOf(out)
    const changed = Array.from(out.changedSectionList || [])
    const removed = Array.from(out.removedSectionList || [])
    const parts = Array.from(out.sectionList || []).filter(part => changed.includes(part.section))
    const taken = Array.from(out.agentList || []).filter(one => !one.own && one.taken && (changed.includes(one.section) || removed.includes(one.section)))
    const answer = {written: true, page: page.wikiPageId, changed, ...(removed.length ? {removed} : {}), revisions: revisionsOf(parts)}
    const names = namesOf(taken.map(one => one.userId))
    if (taken.length) answer.warning = `Others said they work on what you changed: ${taken.map(one => `${agentName(one, names)} on "${one.section}"`).join(', ')}. Leave it to them, or tell them`
    if (!given(out.beforeText) || out.beforeText.length + out.text.length > INVERSE_MOST) return p.wikiPageId ? {...answer, inverse: null} : answer
    // the texts for Take back, which only a screen's tool keeps
    return p.wikiPageId ? {...answer, inverse: {before: out.beforeText, after: out.text}} : answer
}

function takeBack(wikiPageId, inverse) {
    const page = pageOf(wikiPageId)
    if (!inverse) throw refused('This change is too large to take back: restore an earlier version of the page')
    const out = run(COLLAB + 'edit#CollabPage', {documentKey: page.key, takeBack: {before: inverse.before, after: inverse.after}})
    failed()
    const left = Array.from(out.leftList || [])
    if (left.length) ec.message.addMessage('Left as they are, since someone changed them: ' + left.map(lines => `"${short(lines, 60)}"`).join(', '))
    return {undone: Array.from(out.changedSectionList || []).length + Array.from(out.removedSectionList || []).length}
}

// In words what a call would do, for the card its user approves: tried on the page as it is, so what cannot be done is told
// before anyone is asked. With the words go the names of the parameters that they tell whole ({words, tells}).
const SAID = 3500
const quoted = text => /\n/.test(String(text).trim()) ? '\n' + String(text).trim().split('\n').map(line => '    ' + line).join('\n') : `"${String(text).trim()}"`
function wordsOf(change) {
    const where = given(change.section) && String(change.section).trim() ? `"${short(bare(change.section), 80)}"` : null
    if (given(change.find)) return String(change.replace ?? '') === '' ? `Takes out${where ? ` of ${where}` : ''}: ${quoted(change.find)}`
        : `Replaces${where ? ` in ${where}` : ''}: ${quoted(change.find)}\nwith: ${quoted(change.replace)}`
    if (given(change.insert)) return `Adds at the ${change.at === 'start' ? 'start' : 'end'} of ${where || 'the page'}: ${quoted(change.insert)}`
    if (String(change.delete) === 'true') return `Deletes ${where ? `the section ${where}` : 'what is before the first heading'}`
    return `Replaces what is ${where ? `in the section ${where}` : 'before the first heading'} with: ${quoted(change.text)}`
}
function preview(p) {
    const page = pageById(p)
    const out = ask(page, p, {previewOnly: true})
    if (out.movedList) throw refused(movedOf(out).why.join('; ') + '. Read the page again and make the changes anew')
    const changes = Array.from(p.changes || [])
    const lines = changes.map(wordsOf)
    if (given(p.working_on)) lines.push(String(p.working_on).trim() ? `Tells the others that Assist works on "${short(bare(p.working_on), 80)}"${p.minutes ? ` for ${p.minutes} minutes` : ''}.` : 'Tells the others that Assist is done with its section.')
    const words = lines.join('\n\n')
    const cut = words.length > SAID
    return {words: cut ? words.slice(0, SAID) + '…' : words, tells: ['working_on', 'minutes', ...(cut ? [] : ['changes'])]}
}
;({read, edit, takeBack, preview})
