// CC0 1.0 Universal plus a Grant of Patent License.
const {test} = require('node:test')
const assert = require('node:assert/strict')
const vm = require('node:vm')
const fs = require('node:fs')
const source = fs.readFileSync(require.resolve('../../runtime/components/base/webroot/screen/webroot/js/WebrootRum.js'), 'utf8')
function page(level, path = '/tasks/form', config = null) {
    const events = {}, posts = [], timers = new Map()
    let time = 0, serial = 0
    const window = {TextEncoder,
        document: {currentScript: {getAttribute: () => level}, querySelector: () => ({content:'session'}), getElementById: () => config && {textContent: JSON.stringify(config)}},
        location: {href: `https://example.test${path}`, origin: 'https://example.test', pathname: path},
        performance: {timeOrigin: 1000, now: () => time},
        crypto: {getRandomValues: bytes => bytes.fill(++serial)},
        fetch: async (path, o) => { posts.push(JSON.parse(o.body)); return {ok:true} },
        addEventListener: (k, fn) => (events[k] ??= []).push(fn),
        setInterval: () => {}, setTimeout: fn => {timers.set(++serial,fn);return serial}, clearTimeout: i => timers.delete(i)
    }
    vm.runInNewContext(source, {window, globalThis:window, TextEncoder, URL, console})
    return {rum:window.moqui.rum, posts, timers, events, advance:n => time+=n,
        spans() {window.moqui.rum.flush?.();return posts.flatMap(p=>p.resourceSpans[0].scopeSpans[0].spans)}}
}
const id = 'sample:SubmitForm/asend'
test('off creates no listeners, timers or records', () => {
    for (const level of ['off','crash','other']) {
        const p = page(level)
        assert.equal(p.rum.beginTask, undefined)
        assert.deepEqual(p.events,{})
        assert.equal(p.timers.size,0)
        assert.deepEqual(p.spans(),[])
    }
})
test('separate completions, no duplicate after timeout, no arbitrary text', () => {
    const p = page('error')
    assert.equal(p.rum.beginTask('private@example.com'),undefined)
    p.rum.beginTask(id).finish('ok')
    const a=p.rum.beginTask(id), b=p.rum.beginTask(id)
    b.finish('failed','private')
    for(const timeout of p.timers.values()) timeout()
    a.finish('ok')
    const spans=p.spans()
    assert.equal(spans.length,2)
    assert.notEqual(spans[0].spanId, spans[1].spanId)
    assert.match(JSON.stringify(spans),/timeout/)
    assert.doesNotMatch(JSON.stringify(spans),/private|session/)
})
test('split active and blocked time, close pending work on page hide', () => {
    const p=page('interaction'), a=p.rum.beginTask(id)
    a.pointer();p.advance(12);a.ready();p.advance(7);a.step();a.wait();p.advance(4)
    a.finish('ok');a.finish('failed')
    p.rum.beginTask(id)
    p.events.pagehide.forEach(fn=>fn())
    const spans=p.spans()
    assert.equal(spans.length,2)
    const fields=Object.fromEntries(spans[0].attributes.map(({key,value})=>[key,Object.values(value)[0]]))
    assert.equal(fields['moqui.attempt.task'],id)
    assert.equal(fields['moqui.screen.path'],'/tasks/form')
    assert.equal(Number(fields['moqui.wait.ms']),16)
    assert.equal(Number(fields['moqui.active.ms']),7)
    assert.equal(Number(fields['moqui.input.pointer']),1)
    assert.match(JSON.stringify(spans[1]),/abandoned/)
    assert.equal(p.timers.size,0)
})

test('discard closes a task without recording an outcome or leaving a timer', () => {
    const p = page('interaction'), a = p.rum.beginTask(id)
    a.input(); a.discard(); a.finish('ok')
    assert.equal(p.timers.size, 0)
    assert.deepEqual(p.spans(), [])
    const b = p.rum.beginTask(id)
    b.pointer(); b.input(); b.finish('ok')
    const attrs = p.spans()[0].attributes
    assert.equal(Number(attrs.find(x => x.key === 'moqui.input.count').value.intValue), 2)
})

test('a private page has no tasks', () => {
    const config = {clientTelemetry: {privatePaths: ['/apps/village']}}
    assert.equal(page('interaction', '/qapps/village', config).rum.beginTask(id), undefined)
    assert.notEqual(page('interaction', '/qapps/villages', config).rum.beginTask(id), undefined)
})
