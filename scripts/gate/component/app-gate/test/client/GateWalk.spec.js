// The gate's browser walk (docs/tools/Gate.md): each screen of the app on one device profile, loaded cold in a page of
// its own, `runs` times. In each page: web vitals from PerformanceObserver after the network is quiet plus settleMs,
// the image budget, horizontal overflow, the page's errors and 5xx answers, and the timed actions of the screen.
// The runner gives the request as JSON in MOQUI_TEST_GATE (params.gate) and reads <out>/walk-<profile>.json.
// The spec does not pass or fail on the limits: the runner applies them.

const COLLECT = `(() => {
    if (window.__gate) return
    const g = window.__gate = { lcp: null, fcp: null, cls: 0, longTasks: [], events: [], jsErrors: [], input: null,
        span: null, measures: [] }
    const observe = (type, fn, opts) => { try { new PerformanceObserver(l => l.getEntries().forEach(fn)).observe({ type, buffered: true, ...opts }) } catch (e) {} }
    observe("largest-contentful-paint", e => { g.lcp = e.renderTime || e.loadTime || e.startTime })
    observe("paint", e => { if (e.name === "first-contentful-paint") g.fcp = e.startTime })
    let win = 0, first = 0, last = 0
    observe("layout-shift", e => {
        if (e.hadRecentInput) return
        if (win && e.startTime - last < 1000 && e.startTime - first < 5000) { win += e.value } else { win = e.value; first = e.startTime }
        last = e.startTime
        if (win > g.cls) g.cls = win
    })
    observe("longtask", e => g.longTasks.push([e.startTime, e.duration]))
    observe("event", e => { if (e.interactionId) g.events.push([e.startTime, e.duration, e.name]) }, { durationThreshold: 16 })
    observe("measure", e => g.measures.push([e.name, e.startTime, e.duration]))
    addEventListener("error", e => g.jsErrors.push("error: " + (e.message || e.type)))
    addEventListener("unhandledrejection", e => g.jsErrors.push("unhandledrejection: " + String(e.reason && (e.reason.message || e.reason))))
    for (const type of ["pointerdown", "keydown", "click"]) {
        addEventListener(type, e => { if (g.input === null) g.input = e.timeStamp }, { capture: true })
    }
    // an action's span: from the first input after arm() to the first frame where its condition holds
    g.arm = (until, timeoutMs) => {
        g.input = null; g.span = null
        let before = false
        try { before = !!(0, eval)(until) } catch (e) {}
        if (before) { g.span = { error: "the until condition already holds before the input" }; return }
        const end = performance.now() + timeoutMs
        const tick = () => {
            if (g.input !== null) {
                let ok = false
                try { ok = !!(0, eval)(until) } catch (e) {}
                if (ok) { g.span = { ms: performance.now() - g.input, inputAt: g.input }; return }
            }
            if (performance.now() > end) { g.span = { error: "timeout: " + until }; return }
            requestAnimationFrame(tick)
        }
        requestAnimationFrame(tick)
    }
})()`

// Values read in the page once it is quiet. The image rule takes DPR per side (decoded area / (CSS area x DPR^2));
// `ratioLiteral` is decoded area / (CSS area x DPR), as a check of the other reading.
const READ = () => {
    const g = window.__gate
    const nav = performance.getEntriesByType("navigation")[0]
    const fcp = g.fcp ?? 0
    const tbt = g.longTasks.filter(([start]) => start >= fcp).reduce((sum, [, d]) => sum + Math.max(0, d - 50), 0)
    const dpr = devicePixelRatio, vw = innerWidth, vh = innerHeight
    const images = []
    let firstScreenPixels = 0, missingDimensions = 0
    for (const img of document.images) {
        const style = getComputedStyle(img)
        if (!(img.getAttribute("width") && img.getAttribute("height")) && style.aspectRatio === "auto") missingDimensions++
        if (!img.complete || !img.naturalWidth) continue
        const r = img.getBoundingClientRect()
        const decoded = img.naturalWidth * img.naturalHeight
        if (r.right > 0 && r.bottom > 0 && r.left < vw && r.top < vh) firstScreenPixels += decoded
        if (r.width < 1 || r.height < 1 || style.visibility === "hidden") continue
        images.push({ src: img.currentSrc.slice(0, 300), natural: [img.naturalWidth, img.naturalHeight],
            css: [Math.round(r.width), Math.round(r.height)], ratio: decoded / (r.width * r.height * dpr * dpr),
            ratioLiteral: decoded / (r.width * r.height * dpr) })
    }
    images.sort((a, b) => b.ratio - a.ratio)
    const requests = performance.getEntriesByType("resource")
        .filter(e => ["fetch", "xmlhttprequest"].includes(e.initiatorType) && e.name.startsWith(location.origin))
        .map(e => new URL(e.name).pathname + new URL(e.name).search)
    return {
        url: location.href, ttfb: nav ? nav.responseStart : null, fcp: g.fcp, lcp: g.lcp, cls: g.cls, tbt,
        overflowPx: Math.max(0, document.documentElement.scrollWidth - innerWidth), dpr, viewport: [vw, vh],
        image: { worstRatio: images.length ? images[0].ratio : 0, worstRatioLiteral: images.length ? Math.max(...images.map(i => i.ratioLiteral)) : 0,
            worst: images.slice(0, 3), firstScreenMP: firstScreenPixels / 1e6, missingDimensions, count: document.images.length },
        jsErrors: g.jsErrors.slice(), measures: g.measures.slice(), requests,
    }
}

function quiet(page, settleMs) {
    // networkidle: no resource finished in the last 500 ms, at most 30 s; then settleMs more
    page.evaluate(() => new Promise(done => {
        const startedAt = performance.now()
        const tick = () => {
            const ends = performance.getEntriesByType("resource").map(e => e.responseEnd)
            const lastEnd = Math.max(0, ...ends)
            if (performance.now() - lastEnd > 500 || performance.now() - startedAt > 30000) return done(true)
            setTimeout(tick, 100)
        }
        tick()
    }))
    sleep(settleMs)
}

// A screen's `ready` and an action's `wait` are CSS selectors: true once any element they match is shown (a selector
// list can name one element of several screens, and the first match can be a hidden one).
const SHOWN = selector => [...document.querySelectorAll(selector)]
    .some(e => e.getClientRects().length > 0 && getComputedStyle(e).visibility !== "hidden")

function waitShown(page, selector, timeoutMs) {
    page.waitFor(SHOWN, { arg: selector, timeout: timeoutMs / 1000 })
}

function classify(problems) {
    const out = { http5xx: [], http4xx: [], js: [], other: [] }
    for (const p of problems) {
        const m = /^response: (\d{3}) /.exec(p)
        if (m && Number(m[1]) >= 500) out.http5xx.push(p)
        else if (m) out.http4xx.push(p)
        else if (/^(exception|console\.error|console\.assert|log\.error):/.test(p)) out.js.push(p)
        else out.other.push(p)
    }
    return out
}

function runAction(page, action, timeoutMs) {
    for (const step of action.before ?? []) {
        if (step.click) page.click(step.click)
        if (step.wait) waitShown(page, step.wait, step.timeoutMs ?? timeoutMs)
    }
    page.evaluate(([until, t]) => window.__gate.arm(until, t), [action.until, timeoutMs])
    const armed = page.evaluate(() => window.__gate.span)
    if (armed && armed.error) return { error: armed.error }
    const started = Date.now()
    page.click(action.click)
    const span = page.waitFor(() => window.__gate.span, { timeout: timeoutMs / 1000 + 5 })
    const inp = page.evaluate(at => Math.max(0, ...window.__gate.events.filter(([s]) => s >= at - 1).map(([, d]) => d)),
        span.inputAt ?? 0)
    const app = action.measure
        ? page.evaluate(([name, at]) => {
            const m = window.__gate.measures.filter(([n, s]) => n === name && s >= at - 1)
            return m.length ? m[m.length - 1][2] : null
        }, [action.measure, span.inputAt ?? 0])
        : null
    return { ms: app ?? span.ms ?? null, gateMs: span.ms ?? null, appMs: app, inp, error: span.error ?? null,
        wallMs: Date.now() - started }
}

const req = JSON.parse(params.gate ?? "{}")

spec({
    timeout: 3600,
    setupSpec() {
        if (!req.profile) skip("no gate request: run this spec through ./moq gate")
    },
})

feature("walk", {
    timeout: 3600,
    allowPageProblems: true,
    expect() {
        const result = { profile: req.profileName, runs: [] }
        const timeoutMs = req.actionTimeoutMs ?? 30000
        // Sign in once on a page with no throttle: the sign-in is not measured, and the later pages of the user are
        // given its cookies, so a throttled profile does not time out on the form at /Login.
        browser.newPage({ user: req.user, password: req.password, timeout: 60 }).close()
        for (let run = 0; run < (req.runs ?? 3); run++) {
            const screens = []
            for (const screen of req.screens) {
                const page = browser.newPage({ user: req.user, password: req.password, device: req.profile.device,
                    cpuThrottle: req.profile.cpuThrottle, network: req.profile.network, timeout: 60 })
                page.addInitScript(COLLECT)
                const row = { id: screen.id, path: screen.path }
                try {
                    const nav = page.goto(screen.path)
                    row.status = nav.status
                    if (screen.ready) {
                        try {
                            waitShown(page, screen.ready, screen.readyTimeoutMs ?? 30000)
                        } catch (e) {
                            row.error = `not ready: ${screen.ready}`
                        }
                    }
                    quiet(page, req.settleMs ?? 5000)
                    Object.assign(row, page.evaluate(READ))
                    if (run === 0 && req.screenshots) row.screenshot = page.screenshot(`${req.profileName}-${screen.id}`)
                    row.actions = []
                    for (const action of (req.actions ?? []).filter(a => a.screen === screen.id)) {
                        let one
                        try {
                            one = runAction(page, action, action.timeoutMs ?? timeoutMs)
                        } catch (e) {
                            one = { error: String(e.message ?? e).slice(0, 500) }
                        }
                        one.id = action.id
                        if (one.error && run === 0 && req.screenshots) one.screenshot = page.screenshot(`${req.profileName}-${action.id}`)
                        row.actions.push(one)
                        if (action.after === "reload") { page.goto(screen.path); quiet(page, 500) }
                    }
                    row.jsErrors = (row.jsErrors ?? []).concat(page.evaluate(() => window.__gate.jsErrors))
                } catch (e) {
                    row.error = String(e.message ?? e).slice(0, 500)
                }
                row.problems = classify(page.takeProblems())
                page.close()
                screens.push(row)
            }
            result.runs.push({ run, screens })
        }
        output.write(`walk-${req.profileName}.json`, result)
        true
    },
})
