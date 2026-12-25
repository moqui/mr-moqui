// The one presentation stage of a live call. Changes serialize on the same session row as
// admission and departure. Each media node receives the committed revision and fences older ones.
const boards = ec.resource.script('component://framework/service/org/moqui/call/CallBoards.js')
const empty = () => ({kind:null, callLegId:null, requests:[]})
function read(session) {
    if (!session.stageStateJson) return empty()
    try {
        const stage = JSON.parse(session.stageStateJson)
        if (stage && typeof stage === 'object' && Array.isArray(stage.requests)) return stage
    } catch (_) { /* logged below */ }
    // one unreadable stage must not stop the call: it is logged and treated as nobody presenting
    ec.logger.error(`Call ${session.callSessionId} has an unreadable stage, treated as empty: ${String(session.stageStateJson).slice(0, 200)}`)
    return empty()
}
/**
 * The presenter's stage (kind browser, plans/archive/Assist-Presenter.md §2.4) was taken or stopped: its session is told after
 * the commit, so it pauses (its acts would not be seen).
 */
function lostBrowser(session, before, after, reason) {
    if (before.kind !== 'browser' || !before.callLegId || after.callLegId === before.callLegId) return
    ec.service.special().name('org.moqui.agent.PresenterServices.stageLost#Presenter')
        .parameters({callLegId: before.callLegId, reason, byLegId: after.callLegId || null}).registerOnCommit()
}
function store(session, stage) {
    if (stage.requested) for (const key of Object.keys(stage.requested)) if (!stage.requests.includes(key)) delete stage.requested[key]
    const value = stage.callLegId || stage.requests.length ? JSON.stringify(stage) : null
    if ((session.stageStateJson || null) === value) return false
    const old = read(session)
    // another presenter stopped: a presenter paused for it may take the stage back, which its hosts are told
    if (old.callLegId && old.kind !== 'browser' && !stage.callLegId) {
        ec.service.special().name('org.moqui.agent.PresenterServices.stageFreed#Presenter')
            .parameters({callSessionId: session.callSessionId}).registerOnCommit()
    }
    if (old.wikiPageId && old.wikiPageId !== stage.wikiPageId) boards.close(session,old.wikiPageId)
    session.set('stageStateJson', value)
    return true
}
function leave(session, legId) {
    const stage = read(session)
    stage.requests = stage.requests.filter(id => id !== legId)
    if (stage.callLegId === legId) return store(session, Object.assign(empty(), {requests:stage.requests}))
    return store(session, stage)
}
/**
 * The presenter's call tab takes the stage (kind browser), as the host who started the presenter approved: in any mode,
 * Hosts mode too, but never over another presenter, which it waits for. False when it did not take it.
 */
function presentFor(session, legId) {
    const stage = read(session)
    if (stage.callLegId && stage.callLegId !== legId) return false
    if (stage.kind === 'browser' && stage.callLegId === legId) return true
    present(session, stage, legId, 'browser', null)
    stage.requests = stage.requests.filter(id => id !== legId)
    store(session, stage)
    return true
}
function present(session,stage,leg,kind,pageId) {
    if (stage.kind !== kind || stage.callLegId !== leg) {
        // the presenter's tab sends follow frames for its content tab's screens as a follow presenter does
        if (kind === 'follow' || kind === 'browser') stage.followEpoch = Number(session.revision || 0) + 1
        else delete stage.followEpoch
        delete stage.inkMode
        delete stage.inkEmbedded
        if (kind === 'screen' || kind === 'browser') stage.inkEpoch = Number(session.revision || 0) + 1
        else delete stage.inkEpoch
        delete stage.assistLook
        const look = kind === 'screen' ? lookOf(session, leg) : null
        if (look) stage.assistLook = look
    }
    let data={}
    if (kind==='board') {
        data=boards.open(session,pageId,leg)
        if (!data) return false
    }
    for (const key of ['wikiPageId','memberCanEdit','guestCanEdit']) delete stage[key]
    Object.assign(stage,data,{kind,callLegId:leg})
    return true
}
function recurring(session,leg,pageId) {
    const stage=read(session)
    return present(session,stage,leg,'board',pageId) && store(session,stage)
}
function end(session) { return store(session, empty()) }
/** Close the call's open boards that userId may not read, one on the stage too; true when the stage changed. */
function closeUnreadable(session, userId) {
    const stage = read(session)
    let staged = false
    for (const {wikiPageId} of ec.entity.find('moqui.call.CallBoard').condition({callSessionId:session.callSessionId, closedDate:null})
        .disableAuthz().list()) {
        if (boards.readable(wikiPageId, userId)) continue
        boards.close(session, wikiPageId)
        if (stage.wikiPageId === wikiPageId) staged = true
    }
    return staged && store(session, Object.assign(empty(), {requests:stage.requests, requested:stage.requested}))
}
/**
 * A leg's page connected again (a reload, a new socket): its screen share is gone with the old page, so its screen stage
 * ends. The presenter's call tab keeps its capture and takes its stage back once bound (Calls.js bindLeg, rebound#Presenter).
 */
function rebound(session, legId) {
    const stage = read(session)
    if (!['screen', 'browser'].includes(stage.kind) || stage.callLegId !== legId) return false
    return store(session, Object.assign(empty(), {requests:stage.requests, requested:stage.requested}))
}

const one = (entity, fields) => ec.entity.find('moqui.call.' + entity).condition(fields).disableAuthz().one()
function personOf(legId) {
    const leg = one('CallLeg', {callLegId:legId})
    return leg?.statusId === 'ClsAnswered' ? one('CallParticipant', {callParticipantId:leg.callParticipantId}) : null
}
/**
 * Whether Assist may look at what a leg shares (docs/ai/Assist.md, A shared screen): null unless a host let it and the share
 * is of someone signed in, from their own page (a phone's share and a guest's are never looked at); else on, or off when
 * that person turned it off in this call, on whatever page.
 */
function lookOf(session, legId) {
    const captions = one('CallCaptions', {callSessionId:session.callSessionId})
    if (captions?.assistOn !== 'Y' || captions.assistLookOn !== 'Y') return null
    const person = personOf(legId)
    if (!person?.userId || person.identityKindEnumId === 'CikGuest' || person.roleEnumId === 'CprGuest' ||
        one('CallLeg', {callLegId:legId})?.legTypeEnumId !== 'CltWeb') return null
    return person.assistLookOff === 'Y' ? 'off' : 'on'
}
/** Whether Assist may look changed: the share on the stage says so to everyone. */
function lookChanged(session) {
    const stage = read(session)
    const look = stage.kind === 'screen' && stage.callLegId ? lookOf(session, stage.callLegId) : null
    if (look) stage.assistLook = look
    else delete stage.assistLook
    return store(session, stage)
}
function setMode(session, mode) {
    const stage = read(session)
    stage.requests = []
    // the presenter's stage stays: a host put it there (plans/archive/Assist-Presenter.md §2.4)
    if (mode !== 'CsmAnyone' && stage.callLegId && stage.kind !== 'browser' && personOf(stage.callLegId)?.roleEnumId !== 'CprHost') return end(session)
    return store(session, stage)
}

function change(p, engine) {
    const session = engine.lockSession(p.callSessionId)
    const actor = personOf(p.callLegId)
    if (!session || session.statusId === 'CssEnded' || !actor || actor.callSessionId !== p.callSessionId ||
            actor.admissionStatusId !== 'CasAdmitted') return engine.refuse('notJoined', 'Join the call before presenting')
    if (p.credential) {
        if (engine.guestOf(p.credential)?.participant?.callParticipantId !== actor.callParticipantId)
            return engine.refuse('notAllowed', 'This guest cannot present for that leg')
    } else if (!ec.user.userId || actor.userId !== ec.user.userId) {
        return engine.refuse('notAllowed', 'This is another participant’s leg')
    }
    if (!one('CallConnection', {callLegId:p.callLegId, generation:p.generation, statusId:'CcsActive'}))
        return engine.refuse('staleGeneration', 'Join the call on this connection first')
    const mode = session.shareModeEnumId || 'CsmAnyone', stage = read(session), before = read(session)
    const host = actor.roleEnumId === 'CprHost'
    const leg = p.callLegId, target = p.targetLegId || leg
    if (p.action === 'ask' || p.action === 'take') {
        if (p.kind === 'board' && (!actor.userId || !boards.readable(p.wikiPageId,actor.userId)))
            return engine.refuse('notFound','Board not found')
        // the same members whose pages may follow (Calls.js bindLeg memberScreen)
        if (p.kind === 'follow' && (p.credential || !actor.userId || actor.identityKindEnumId !== 'CikLocal' ||
                one('CallLeg',{callLegId:leg})?.legTypeEnumId !== 'CltWeb')) return engine.refuse('notAllowed','Only a member can present an application screen')
        if (!['board','screen','follow'].includes(p.kind || 'screen')) return engine.refuse('badRequest', 'Unknown presentation type')
        if (mode === 'CsmHosts' && !host) return engine.refuse('notAllowed', 'Only hosts may present')
        if (mode === 'CsmAsk' && !host && stage.callLegId !== leg) {
            if (!stage.requests.includes(leg)) stage.requests.push(leg)
            stage.requested = Object.assign(stage.requested || {},{[leg]:{kind:p.kind || 'screen',wikiPageId:p.kind === 'board' ? p.wikiPageId : null}})
        } else {
            if (stage.callLegId && stage.callLegId !== leg && !host) {
                if (personOf(stage.callLegId)?.roleEnumId === 'CprHost') return engine.refuse('notAllowed', 'Only a host may take over from a host')
                if (p.action !== 'take') return engine.refuse('takeoverRequired', 'Confirm who you want to take over from')
                if (p.previousLegId !== stage.callLegId) return engine.refuse('stageChanged', 'The presenter changed')
            }
            if (!present(session,stage,leg,p.kind || 'screen',p.wikiPageId)) return engine.refuse('notFound','Board not found')
            stage.requests = stage.requests.filter(id => id !== leg)
        }
    } else if (p.action === 'approve') {
        if (!host) return engine.refuse('notAllowed', 'Only hosts may approve a presentation')
        const presenter = personOf(target)
        if (!stage.requests.includes(target) || !presenter || presenter.callSessionId !== session.callSessionId ||
                presenter.admissionStatusId !== 'CasAdmitted') return engine.refuse('stageChanged', 'The request has ended')
        const req=stage.requested?.[target] || {kind:'screen'}
        if (!present(session,stage,target,req.kind,req.wikiPageId)) return engine.refuse('notFound','Board not found')
        stage.requests = stage.requests.filter(id => id !== target)
    } else if (p.action === 'inkMode' || p.action === 'inkSurface') {
        if (!['screen', 'browser'].includes(stage.kind) || (stage.callLegId !== leg && (!host || p.action === 'inkSurface')))
            return engine.refuse('notAllowed','Only the presenter or a host may manage share annotation')
        if (p.action === 'inkMode') {
            if (!['off','hosts','everyone'].includes(p.mode)) return engine.refuse('badRequest','Unknown drawing permission')
            stage.inkMode = p.mode
        } else {
            stage.inkEmbedded = p.embedded === true
        }
    } else if (p.action === 'assistLook') {
        // one's own choice, at any time, for all one shares in the call: kept with the person, so a page loaded again, another
        // device and the next share have it. Nobody sets another's, a host neither.
        if (!['on','off'].includes(p.mode)) return engine.refuse('badRequest','Unknown choice')
        actor.set('assistLookOff', p.mode === 'off' ? 'Y' : null)
        actor.update()
        if (stage.assistLook && personOf(stage.callLegId)?.callParticipantId === actor.callParticipantId) stage.assistLook = p.mode
    } else if (p.action === 'lower') {
        if (target !== leg && !host) return engine.refuse('notAllowed', 'Only a host may dismiss another request')
        stage.requests = stage.requests.filter(id => id !== target)
    } else if (p.action === 'stop') {
        if (!host && stage.callLegId !== leg) return engine.refuse('notAllowed', 'Only the presenter or host may stop a presentation')
        if (p.previousLegId && p.previousLegId !== stage.callLegId) return engine.refuse('stageChanged', 'The presenter changed')
        present(session,stage,null,null,null)
    } else {
        return engine.refuse('badRequest', 'Unknown stage action')
    }
    let current = stage
    lostBrowser(session, before, stage, p.action)
    if (store(session, stage)) {
        // bump drops the legs that left, and publishes the stage itself when that changed it
        const published = engine.bump(session)
        session.update()
        current = read(session)
        if (!published) engine.mediaControl(session, {action:'stage', stage:current, revision:Number(session.revision), shareModeEnumId:mode})
    }
    return {stage:current, stageRevision:Number(session.revision), shareModeEnumId:mode}
}
;({read, end, closeUnreadable, leave, rebound, setMode, change, recurring, presentFor, lookChanged})
