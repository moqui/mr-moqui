// The rules of the app gate (docs/tools/Gate.md) that need no server: cron intervals, a component's jobs, the row
// verdicts, the server log's error fingerprints and the asks ledgers. gate.mjs runs the gate; gate.test.mjs tests these.
import {existsSync, readFileSync, readdirSync} from "node:fs"
import {join} from "node:path"

export const round = (value, digits = 0) => Number(value.toFixed(digits))
export const linesOf = text => text.split(/\r?\n/).filter((line, i, all) => line !== "" || i < all.length - 1)

// ===== cron =====

export const DOW_NAMES = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"]
const MONTH_NAMES = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"]

function whole(text, field) {
    if (!/^\d+$/.test(text)) throw new Error(`the gate does not read the cron field ${field}`)
    return Number(text)
}

/** The values of one Quartz cron field, a Set. A day field with L, W or # counts as every day, so that the interval is
 * never too long. */
export function cronField(field, low, high, names = []) {
    const text = names.reduce((out, name, i) => out.replaceAll(name, String(low + i)), field.toUpperCase())
    if (low === 1 && /[LW#]/.test(text)) return cronField("*", low, high)
    const values = new Set()
    for (const part of text.split(",")) {
        const [range, stepText] = part.split("/")
        const step = stepText === undefined ? 1 : whole(stepText, field)
        if (step < 1) throw new Error(`the gate does not read the cron field ${field}`)
        let start = low
        let end = high
        if (range.includes("-")) {
            const ends = range.split("-")
            start = whole(ends[0], field)
            end = whole(ends[1], field)
        } else if (!["*", "?", ""].includes(range)) {
            start = whole(range, field)
            if (stepText === undefined) end = start
        }
        // a range over the end of its field, as FRI-MON
        const span = end < start ? high - low + 1 : 0
        for (let value = start; value <= end + span; value += step) values.add(value > high && span ? value - span : value)
    }
    return new Set([...values].filter(value => value >= low && value <= high))
}

/** The shortest time in seconds between two fires of a Quartz cron expression (sec min hour dom month dow [year]). */
export function cronIntervalSeconds(expression, days = 8) {
    const fields = expression.trim().split(/\s+/)
    if (fields.length < 6) throw new Error(`not a Quartz cron expression: ${expression}`)
    const seconds = [...cronField(fields[0], 0, 59)].sort((a, b) => a - b)
    const minutes = cronField(fields[1], 0, 59)
    const hours = cronField(fields[2], 0, 23)
    const daysOfMonth = cronField(fields[3], 1, 31)
    const months = cronField(fields[4], 1, 12, MONTH_NAMES)
    const daysOfWeek = cronField(fields[5], 1, 7, DOW_NAMES) // Quartz: 1 is Sunday
    const start = Date.UTC(2026, 0, 5)
    let shortest = days * 86400
    let last = null
    for (let minute = 0; minute < days * 1440; minute++) {
        const at = new Date(start + minute * 60000)
        if (!minutes.has(at.getUTCMinutes()) || !hours.has(at.getUTCHours()) || !daysOfMonth.has(at.getUTCDate())) continue
        if (!months.has(at.getUTCMonth() + 1) || !daysOfWeek.has(at.getUTCDay() + 1)) continue
        for (const second of seconds) {
            const fire = minute * 60 + second
            if (last !== null) shortest = Math.min(shortest, fire - last)
            last = fire
        }
    }
    return shortest
}

// ===== a component's XML files =====

const ENTITIES = {amp: "&", lt: "<", gt: ">", quot: '"', apos: "'"}
const decode = text =>
    text.replace(/&(#x[0-9a-f]+|#\d+|\w+);/gi, (all, name) => {
        if (name[0] !== "#") return ENTITIES[name] ?? all
        return String.fromCodePoint(/^#x/i.test(name) ? parseInt(name.slice(2), 16) : Number(name.slice(1)))
    })

/**
 * The elements of an XML document as {tag, attributes, children}, tags with no namespace prefix. Text is left out: the
 * gate reads attributes only. A document whose tags do not match throws.
 */
export function parseXml(source) {
    const root = {tag: "", attributes: {}, children: []}
    const open = [root]
    const token = /<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<\?[\s\S]*?\?>|<!DOCTYPE[^[>]*(?:\[[\s\S]*?\])?[^>]*>|<(\/?)([^\s/>]+)((?:"[^"]*"|'[^']*'|[^"'>])*?)(\/?)>|</g
    for (const [text, close, name, attributeText, selfClosing] of source.matchAll(token)) {
        if (text === "<") throw new Error("not well-formed XML")
        if (!name) continue
        if (close) {
            if (open.length === 1 || open.at(-1).name !== name) throw new Error(`unexpected </${name}>`)
            open.pop()
            continue
        }
        const element = {name, tag: name.split(":").at(-1), attributes: {}, children: []}
        for (const [, key, double, single] of attributeText.matchAll(/([^\s=]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g)) {
            element.attributes[key] = decode(double ?? single)
        }
        open.at(-1).children.push(element)
        if (!selfClosing) open.push(element)
    }
    if (open.length > 1) throw new Error(`<${open.at(-1).name}> is not closed`)
    if (root.children.length !== 1) throw new Error("not one root element")
    return root.children[0]
}

function* elementsOf(element) {
    yield element
    for (const child of element.children) yield* elementsOf(child)
}

/** A component's name and what it depends on, from its component.xml. */
export function componentInfo(dir) {
    const root = parseXml(readFileSync(join(dir, "component.xml"), "utf8"))
    return {
        name: root.attributes.name,
        dependsOn: [...elementsOf(root)].filter(e => e.tag === "depends-on" && e.attributes.name).map(e => e.attributes.name)
    }
}

const JOB_TAGS = ["moqui.service.job.ServiceJob", "ServiceJob"]
const PARAMETER_TAGS = ["moqui.service.job.ServiceJobParameter", "ServiceJobParameter"]

/** The ServiceJobs a component's data files define: [{jobName, serviceName, cronExpression, paused, parameters}]. */
export function componentJobs(componentDir, skipped = () => {}) {
    const jobs = new Map()
    const jobOf = jobName => {
        if (!jobs.has(jobName)) jobs.set(jobName, {jobName, parameters: {}})
        return jobs.get(jobName)
    }
    const dir = join(componentDir, "data")
    const files = existsSync(dir) ? readdirSync(dir).filter(name => name.endsWith(".xml")).sort() : []
    for (const file of files) {
        let root
        try {
            root = parseXml(readFileSync(join(dir, file), "utf8"))
        } catch (err) {
            skipped(join(dir, file), err)
            continue
        }
        for (const {tag, attributes, children} of elementsOf(root)) {
            if (!attributes.jobName) continue
            if (JOB_TAGS.includes(tag)) {
                const job = jobOf(attributes.jobName)
                for (const key of ["serviceName", "cronExpression", "paused", "repeatCount"]) {
                    if (attributes[key] !== undefined) job[key] = attributes[key]
                }
                for (const child of children) {
                    if (child.tag !== "parameters" && !PARAMETER_TAGS.includes(child.tag)) continue
                    const {parameterName, parameterValue} = child.attributes
                    if (parameterName) job.parameters[parameterName] = parameterValue ?? null
                }
            } else if (PARAMETER_TAGS.includes(tag) && attributes.parameterName) {
                jobOf(attributes.jobName).parameters[attributes.parameterName] = attributes.parameterValue ?? null
            }
        }
    }
    return [...jobs.values()].filter(job => job.serviceName)
}

// ===== values and verdicts =====

const sorted = values => values.filter(value => value != null).sort((a, b) => a - b)

/** {median, spread} of the values that are there, each null when there is none. */
export function medianSpread(values) {
    const list = sorted(values)
    if (!list.length) return {median: null, spread: null}
    const middle = list.length >> 1
    return {median: list.length % 2 ? list[middle] : (list[middle - 1] + list[middle]) / 2, spread: list.at(-1) - list[0]}
}

/** The nearest-rank percentile, null of no value. */
export function percentile(values, p) {
    const list = sorted(values)
    return list.length ? list[Math.max(0, Math.ceil((p / 100) * list.length) - 1)] : null
}

/** The most a ratchet row may measure: its value and the noise, max(spreadFactor x spread, minFraction x value). */
function ratchetBound(entry, noise) {
    const allowed = Math.max(noise.spreadFactor * (entry.spread ?? 0), noise.minFraction * Math.abs(entry.value))
    return round(entry.value + allowed, 4)
}

/**
 * Sets pass and ratchet on a row {id, value, limit, rule}: the value within the limit, and within ratchet + noise when
 * the rule has a ratchet. A ratchet rule with no ratchet value marks the row ratchetMissing.
 */
export function judge(row, ratchetRows, standard) {
    const {rule, value, limit} = row
    let pass = value != null && row.error == null
    if (pass && limit != null) pass = typeof limit === "boolean" ? value === limit : value <= limit
    row.ratchet = null
    if (rule.ratchet) {
        const entry = ratchetRows[row.id]
        if (entry) {
            row.ratchet = ratchetBound(entry, {...standard.noise, ...rule.noise})
            pass &&= value <= row.ratchet
        } else {
            row.ratchetMissing = true
        }
    }
    row.pass = pass
    return row
}

// ===== the server log =====

const FINGERPRINT_SUBS = [
    [/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi, "<uuid>"],
    [/\b[0-9a-f]{12,}\b/gi, "<hex>"],
    [/\d+(\.\d+)?/g, "<n>"],
    [/'[^']{0,200}'/g, "'<s>'"],
    [/"[^"]{0,200}"/g, '"<s>"']
]
const LOG_LINE = /^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d+ +(?<level>[A-Z]+) +\[[^\]]*\] +(?<rest>.*)$/

/** A Map of fingerprint to {count, example} of the ERROR lines of a server log. */
export function errorFingerprints(lines) {
    const out = new Map()
    for (const line of lines) {
        const {level, rest} = LOG_LINE.exec(line)?.groups ?? {}
        if (level !== "ERROR") continue
        const key = FINGERPRINT_SUBS.reduce((text, [pattern, to]) => text.replace(pattern, to), rest.slice(0, 400))
        if (!out.has(key)) out.set(key, {count: 0, example: line.trim().slice(0, 500)})
        out.get(key).count++
    }
    return out
}

export const oomLines = lines => lines.filter(line => /out of memory/i.test(line)).map(line => line.trim().slice(0, 500))

/** The highest script heap peak in MiB of the thread that ran the item, from a MOQUI_SCRIPT_STATS_FILE's text (one JSON
 * line per process); null when it has none. */
export function heapPeakMiB(text) {
    let peak = null
    for (const line of linesOf(text)) {
        let threads
        try {
            threads = JSON.parse(line).oxide?.heap_bytes_peak_by_thread ?? []
        } catch {
            continue
        }
        const own = threads.filter(({thread}) => thread === "main" || thread === "moqui-test")
        peak = Math.max(peak ?? 0, ...(own.length ? own : threads).map(thread => thread.peak ?? 0))
    }
    return peak === null ? null : round(peak / 1048576, 2)
}

// ===== the asks ledgers =====

/** Per screen: whether its ledger exists and every row of it has a quote and a source. */
export function asksRows(asksDir, screenIds) {
    return screenIds.map(screen => {
        const id = `asks.${screen}`
        const file = `${screen}.md`
        if (!existsSync(join(asksDir, file))) return {id, value: false, evidence: `no ${file}`}
        const asks = linesOf(readFileSync(join(asksDir, file), "utf8"))
            .filter(line => line.startsWith("| A-"))
            .map(line => line.split(/(?<!\\)\|/).slice(1, -1).map(cell => cell.trim()))
        const bad = asks.filter(cells => cells.length < 6 || !cells[1].startsWith('"') || !cells[2]).map(cells => cells[0])
        const evidence = `${asks.length} asks` + (bad.length ? `; no quote or source: ${bad.join(", ")}` : "")
        return {id, value: asks.length > 0 && !bad.length, evidence}
    })
}

/** {key} in the strings of a JSON value, from the lookups of GatePrepare. */
export function fill(value, lookups = {}) {
    if (typeof value === "string") {
        return Object.entries(lookups).reduce((text, [key, found]) => text.replaceAll(`{${key}}`, () => String(found)), value)
    }
    if (Array.isArray(value)) return value.map(item => fill(item, lookups))
    if (value === null || typeof value !== "object") return value
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, fill(item, lookups)]))
}
