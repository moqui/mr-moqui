// Tests of the gate's rules: node --test scripts/gate/gate.test.mjs (./moq verify-js runs them).
import assert from "node:assert/strict"
import {mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from "node:fs"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {test} from "node:test"
import * as rules from "./rules.mjs"

const STANDARD = JSON.parse(readFileSync(new URL("standard.json", import.meta.url), "utf8"))

function scratch(t) {
    const dir = mkdtempSync(join(tmpdir(), "moq-gate-"))
    t.after(() => rmSync(dir, {recursive: true, force: true}))
    return dir
}

test("a cron expression's shortest interval", () => {
    const interval = rules.cronIntervalSeconds
    assert.equal(interval("0 7 * * * ?"), 3600)
    assert.equal(interval("0 0/3 * * * ?"), 180)
    assert.equal(interval("0 1/10 * * * ?"), 600)
    assert.equal(interval("0/20 * * * * ?"), 20)
    // hours 2, 7, 12, 17, 22: the shortest gap is 22:40 to 02:40
    assert.equal(interval("0 40 2/5 * * ?"), 4 * 3600)
    assert.equal(interval("0 30 6 * * ?"), 86400)
    assert.equal(interval("0 0 6 ? * MON"), 7 * 86400)
    assert.throws(() => interval("0 0 6"), /not a Quartz cron expression/)
    assert.throws(() => interval("0 x 6 * * ?"), /does not read the cron field x/)
    // the last day of the month, the second Friday: at least a day apart
    assert.equal(interval("0 0 6 L * ?"), 86400)
    assert.equal(interval("0 0 6 ? * FRI#2"), 86400)
})

test("cron fields: steps, lists, names and a range over the end", () => {
    assert.deepEqual(rules.cronField("2/5", 0, 23), new Set([2, 7, 12, 17, 22]))
    assert.deepEqual(rules.cronField("1-3,9", 0, 59), new Set([1, 2, 3, 9]))
    assert.deepEqual(rules.cronField("MON-FRI", 1, 7, rules.DOW_NAMES), new Set([2, 3, 4, 5, 6]))
    assert.deepEqual(rules.cronField("FRI-MON", 1, 7, rules.DOW_NAMES), new Set([6, 7, 1, 2]))
})

test("XML: attributes, prefixes, comments and CDATA; tags that do not match are refused", () => {
    const root = rules.parseXml(`<?xml version="1.0"?><!-- <x a="1"> --><a:b c='1 > 0' d="&lt;&#65;&amp;lt;"><![CDATA[<e>]]><f/></a:b>`)
    assert.equal(root.tag, "b")
    assert.deepEqual(root.attributes, {c: "1 > 0", d: "<A&lt;"})
    assert.deepEqual(root.children.map(child => child.tag), ["f"])
    for (const bad of ["<a><b></a></b>", "<a>", "</a>", "<a", ""]) assert.throws(() => rules.parseXml(bad), bad)
})

test("a component's jobs, with their parameters, from its data files", t => {
    const dir = scratch(t)
    mkdirSync(join(dir, "data"))
    writeFileSync(join(dir, "data", "Bad.xml"), "<a><b></a>")
    writeFileSync(
        join(dir, "data", "Jobs.xml"),
        `<entity-facade-xml type="seed">
  <moqui.service.job.ServiceJob jobName="a_job" serviceName="a.B.run#C" cronExpression="0 0/3 * * * ?" paused="N">
    <parameters parameterName="limit" parameterValue="5"/>
  </moqui.service.job.ServiceJob>
  <moqui.service.job.ServiceJobParameter jobName="a_job" parameterName="mode" parameterValue="x"/>
  <moqui.service.job.ServiceJob jobName="no_service"/>
</entity-facade-xml>`
    )
    const skipped = []
    const jobs = rules.componentJobs(dir, path => skipped.push(path))
    assert.deepEqual(skipped, [join(dir, "data", "Bad.xml")])
    assert.deepEqual(jobs, [
        {
            jobName: "a_job",
            parameters: {limit: "5", mode: "x"},
            serviceName: "a.B.run#C",
            cronExpression: "0 0/3 * * * ?",
            paused: "N"
        }
    ])
    assert.deepEqual(rules.componentJobs(scratch(t)), [])
})

function verdict(ruleId, value, {ratchet = {}, ...more} = {}) {
    const rule = STANDARD.rows.find(row => row.id === ruleId)
    return rules.judge({id: "x", rule, value, limit: rule.limit, ...more}, ratchet, STANDARD)
}

test("a value within its limit passes; a missing value or an error fails", () => {
    assert.equal(verdict("lcp", 2400).pass, true)
    assert.equal(verdict("lcp", 2600).pass, false)
    assert.equal(verdict("lcp", null).pass, false)
    assert.equal(verdict("lcp", 100, {error: "timeout"}).pass, false)
    assert.equal(verdict("asks.ledger", true).pass, true)
    assert.equal(verdict("asks.ledger", false).pass, false)
})

test("a ratchet row fails over the ratchet and its noise, and over the limit whatever the ratchet", () => {
    // noise = max(2 x spread, 5% of the value): 100 + max(2 x 10, 5) = 120
    const wide = {ratchet: {x: {value: 100, spread: 10}}}
    assert.equal(verdict("service.p95", 120, wide).pass, true)
    assert.equal(verdict("service.p95", 121, wide).pass, false)
    // a small spread: the 5% floor, 100 + 5
    const narrow = {ratchet: {x: {value: 100, spread: 1}}}
    assert.equal(verdict("service.p95", 105, narrow).ratchet, 105)
    assert.equal(verdict("service.p95", 106, narrow).pass, false)
    assert.equal(verdict("service.p95", 600, {ratchet: {x: {value: 900, spread: 0}}}).pass, false)
    // the heap's noise is 10%
    const heap = {ratchet: {x: {value: 20, spread: 0}}}
    assert.equal(verdict("heap.peak", 22, heap).pass, true)
    assert.equal(verdict("heap.peak", 22.1, heap).pass, false)
    const missing = verdict("service.p95", 10)
    assert.deepEqual([missing.pass, missing.ratchetMissing], [true, true])
})

test("percentiles, medians and spreads", () => {
    const values = Array.from({length: 20}, (_, i) => i + 1)
    assert.equal(rules.percentile(values, 95), 19)
    assert.equal(rules.percentile(values, 50), 10)
    assert.equal(rules.percentile([], 95), null)
    assert.deepEqual(rules.medianSpread([10, 9, null, 2]), {median: 9, spread: 8})
    assert.deepEqual(rules.medianSpread([4, 1]), {median: 2.5, spread: 3})
    assert.deepEqual(rules.medianSpread([null]), {median: null, spread: null})
})

test("the server log's error fingerprints and out of memory lines", () => {
    const lines = [
        "2026-11-18 22:08:34.360 ERROR [moqui-job-1] a.Svc - Story 123 failed: 'abc'",
        "2026-11-18 22:08:35.001 ERROR [moqui-job-2] a.Svc - Story 456 failed: 'xyz'",
        "2026-11-18 22:08:35.002 INFO  [main] a.Svc - fine",
        "2026-11-18 22:08:35.003 ERROR  [main] script  JavaScript heap out of memory at 64 MiB",
        "                                                  |     at <anonymous> (/x/Svc.xml:3)"
    ]
    const found = rules.errorFingerprints(lines)
    assert.equal(found.size, 2)
    assert.equal(found.get("a.Svc - Story <n> failed: '<s>'").count, 2)
    assert.equal(rules.oomLines(lines).length, 1)
})

test("the heap peak is the item's own thread's, of every process", () => {
    const line = threads => JSON.stringify({oxide: {heap_bytes_peak_by_thread: threads}})
    const one = line([{thread: "main", peak: 3 * 1048576}, {thread: "moqui-worker-1", peak: 9 * 1048576}])
    assert.equal(rules.heapPeakMiB(`${one}\nnot JSON\n${line([{thread: "moqui-test", peak: 5.5 * 1048576}])}\n`), 5.5)
    assert.equal(rules.heapPeakMiB(""), null)
})

test("each ask of a walked screen's ledger has a quote and a source", t => {
    const dir = scratch(t)
    writeFileSync(
        join(dir, "home.md"),
        '| Id | Quote | Source | Ask | Check | Status |\n| A-1 | "make it \\| fast" | chat 2026-11-02 | fast | lcp | open |\n'
    )
    writeFileSync(join(dir, "bad.md"), "| A-1 | no quote | | x | y | z |\n")
    const rows = rules.asksRows(dir, ["home", "bad", "none"])
    assert.deepEqual(rows.map(row => [row.id, row.value]), [["asks.home", true], ["asks.bad", false], ["asks.none", false]])
})

test("lookups fill the strings of a request", () => {
    const filled = rules.fill({path: "/Order?id={id}", list: ["{id}", 5], none: null}, {id: 'a"$&'})
    assert.deepEqual(filled, {path: '/Order?id=a"$&', list: ['a"$&', 5], none: null})
})
