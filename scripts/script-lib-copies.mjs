// The copies of the framework's script library (Big-Reviews1 5.2): finds each local definition of a ScriptLib function (by
// its name or an alias) in the server scripts of the components, runs it and the library's function of the same meaning
// over the same inputs, and writes for each copy whether the library's can take its place. It changes nothing.
//
//     node scripts/script-lib-copies.mjs [out.tsv]      (to standard output with no file; the counts go to standard error)
//
// It reads `.js` files under a `service/` directory and the `<script>` bodies of `.xml` files, leaving out `test/`,
// `target/`, `node_modules/` and `libs/` (as `moqui lint --scripts` does for its script-lib-copy rule). A copy runs with the
// names it uses bound to its own file's definitions (the nearest one before it), modules it loads read from their files, and
// a stub `ec` that records what is asked of it: an entity find as its entity, conditions, authorization and cache; a service
// call as its name, parameters and authorization; side effects (a log line, an error frame) in order. condition(field, value)
// is recorded apart from the entry of a map, and never equal to it: one() applies the first beside a whole key and leaves out
// a map's other fields, so a copy that sets its fields one by one may be the check of an owner. Times are read in a
// session zone of Asia/Kolkata while JavaScript's own zone is America/Chicago, so a copy that parses local text itself
// differs; text it does not read itself goes to a model of ec.user.timestampMillis (epoch text, yyyy-MM-dd, and ISO-8601
// with or without an offset). Each input runs in four worlds: a find's row is there, is not, or has every field empty, and
// a call leaves errors or does not.
//
// The classes, the cautious one when in doubt:
// - equal: it declares no more parameters than the library's function; every answer, side effect and thrown error was the
//   same for every input tried (INPUTS) in every world; and what it reads from outside itself is ec, the decimal globals, a
//   constant, the library, or a copy proved equal itself (of its file or of a module it loads). It can go, imported under its
//   own name (`const {textOrNull: text} = lib`).
// - near: each difference is one of the RULES below, an input no caller gives. Read its callers before it goes.
// - keeps-authorization: a read or a call it makes keeps the caller's authorization. It is never compared with a function
//   that turns authorization off, so the library's function named for it, if any, is a checked one (`call` and `probe` are);
//   what differs starts with the class it has beside that one.
// - stays: it means something else, or the harness cannot tell: also a copy whose source has a find or a call that no run
//   reached, for its authorization was not seen (no library function is named for it).
// A copy with authorization off is likewise never compared with a checked function. `const ms = other.ms`, which takes
// another module's function, is no copy: it goes with that one.
process.env.TZ = "America/Chicago"
import fs from "fs"
import path from "path"
import {fileURLToPath} from "url"

const TOP = path.join(path.dirname(fileURLToPath(import.meta.url)), "..")
const ROOT = path.join(TOP, "runtime/components")
const OUT = process.argv[2]
// the copies `moqui lint --scripts` lets be
const BASELINE = path.join(TOP, "crates/moqui-devkit/script-lint-baseline/library-copies.txt")
const LIBRARY = "component://framework/service/org/moqui/ScriptLib.js"
const SESSION_ZONE = "Asia/Kolkata"
const SESSION_OFFSET = 330 * 60000
const NOW = 1709647629000
// JavaScript's own clock, which a copy that reads it differs by
Date.now = () => NOW + 1

// ----- what is compared: each local name and the library functions it may mean -----
const CANDIDATES = {
    blank: ["blank"],
    text: ["text", "textOrNull", "quantityText"],
    textOrNull: ["textOrNull"],
    dec: ["dec"],
    toMillis: ["toMillis"],
    ms: ["toMillis"],
    millis: ["toMillis"],
    nowMs: ["nowMillis"],
    nowMillis: ["nowMillis"],
    dayKey: ["dayKey"],
    dayText: ["dayText", "dayKey", "calendarDateText"],
    calendarDateText: ["calendarDateText"],
    dayNumber: ["dayNumber"],
    dayNum: ["dayNumber"],
    yes: ["yes"],
    flag: ["yes"],
    truthy: ["yes"],
    likeText: ["likeText"],
    unique: ["unique"],
    find: ["find", "checkedFind"],
    one: ["one", "checkedOne"],
    oneWith: ["oneWith", "checkedOneWith"],
    rows: ["rows", "checkedRows"],
    rowsIn: ["rowsIn", "checkedRowsIn"],
    checkedFind: ["checkedFind"],
    checkedOne: ["checkedOne"],
    checkedOneWith: ["checkedOneWith"],
    checkedRows: ["checkedRows"],
    checkedRowsIn: ["checkedRowsIn"],
    map: ["map"],
    pick: ["pick"],
    active: ["active"],
    rowInEffect: ["rowInEffect"],
    enumText: ["enumText"],
    statusText: ["statusText"],
    refused: ["refusal"],
    refusal: ["refusal"],
    page: ["page"],
    pageList: ["pageList"],
    quantityText: ["quantityText"],
    bytesText: ["bytesText"],
    denied: ["denied"],
    reasonCode: ["reasonCode"],
    check: ["check"],
    errorsError: ["errorsError"],
    call: ["call", "uncheckedCall"],
    probe: ["probe", "uncheckedProbe"],
    checkedCall: ["checkedCall"],
    checkedProbe: ["checkedProbe"],
    uncheckedCall: ["uncheckedCall"],
    uncheckedProbe: ["uncheckedProbe"],
    json: ["json"],
    maskedAddress: ["maskedAddress"],
    maskedAddresses: ["maskedAddresses"]
}

// ----- the differences of a near copy: inputs no caller gives, each with the reason -----
const NOT_TIME = "space pad nulltext false true ttrue TRUE Y y yes on bad dec inner tab tabbed invalidDate array".split(" ")
const NOT_NUMBER = "space pad nulltext false true ttrue TRUE Y y yes on iso day local bad date inner tab tabbed invalidDate array"
const TIMES = ["toMillis", "dayKey", "dayText"]
// inputs that are not of the kind a function is for
const NOT_ITS_KIND = {
    toMillis: NOT_TIME,
    dayKey: NOT_TIME,
    dayText: NOT_TIME,
    active: ["badRow", "badDate"],
    quantityText: NOT_NUMBER.split(" "),
    unique: ["zeros"]
}
const NO_ANSWER = /^(NaN|null|THROW [^|]*)$/
const thrown = answer => answer.startsWith("THROW ")
// each rule by its name in the output: whether a difference (the library's function, the input's name, the two answers) is one
const RULES = {
    // the copy fails on a blank value the library answers for: a caller that gave one would fail today
    "throws on a blank": (_, input, mine, theirs) =>
        ["null", "undef", "empty"].includes(input) && thrown(mine) && !thrown(theirs),
    // text that is no time: the copy's NaN is the library's null, so a caller that tests isNaN must change with it
    "NaN for no time": (name, input, mine) => name === "toMillis" && NOT_TIME.includes(input) && mine === "NaN",
    // words, a flag or a list where a time or a number belongs, 0 or false among ids
    "not of its kind": (name, input) => (NOT_ITS_KIND[name] || []).includes(input),
    // text that is no yyyy-MM-dd day, for which the copy has no answer either (NaN or an error, the library's null)
    "no day": (name, input, mine) => name === "dayNumber" && NO_ANSWER.test(mine),
    // a time as text without an offset: the copy reads it in UTC or the server's zone, the library in the session's
    "no offset": (name, input) => TIMES.includes(name) && ["day", "local"].includes(input),
    // a JavaScript Date: the copy loses its milliseconds or cannot read it
    "a Date": (name, input) => TIMES.includes(name) && input === "date",
    // the copy reads epoch text only: it has no answer for ISO text
    "no ISO text": (name, input, mine) => name === "toMillis" && input === "iso" && NO_ANSWER.test(mine),
    // a time of 0, the first moment of 1970
    "the epoch": (name, input) => TIMES.includes(name) && input === "zero",
    // "" to show: a row's time or number is null, never ""
    "empty text": (name, input) => ["dayKey", "dayText", "quantityText"].includes(name) && input === "empty",
    // the same error, which the library also marks as the refusal it is (a 4xx, not retried)
    "error unmarked": (_, input, mine, theirs) =>
        thrown(mine) && mine === theirs.replace(/(,(moquiRefusal|moquiErrorKind)=\w+)+/, "")
}

// ----- values: decimals, rows, finds and service calls that record what was asked -----
class Dec {
    constructor(text) {
        this.text = text
    }
    toString() {
        return this.text
    }
    toNumber() {
        return Number(this.text)
    }
    valueOf() {
        throw new Error("decimal valueOf is not supported")
    }
    compare(other) {
        return Math.sign(Number(this.text) - Number(String(other)))
    }
    eq(other) {
        return Number(this.text) === Number(String(other))
    }
    isZero() {
        return Number(this.text) === 0
    }
    add(other) {
        return new Dec(String(Number(this.text) + Number(String(other))))
    }
    subtract(other) {
        return new Dec(String(Number(this.text) - Number(String(other))))
    }
    multiply(other) {
        return new Dec(String(Number(this.text) * Number(String(other))))
    }
    negate() {
        return new Dec(String(-Number(this.text)))
    }
    abs() {
        return new Dec(String(Math.abs(Number(this.text))))
    }
}
const numericText = value => typeof value === "string" && /^\s*[-+]?(\d+\.?\d*|\.\d+)([eE][-+]?\d+)?\s*$/.test(value)
function toDecimal(value) {
    if (value instanceof Dec) return value
    if (typeof value === "number" && Number.isFinite(value)) return new Dec(String(value))
    if (numericText(value)) return new Dec(value.trim())
    throw new Error("toDecimal takes a decimal, a number or numeric text")
}
function toNumber(value) {
    if (value == null || value === "") return null
    if (value instanceof Dec) return value.toNumber()
    if (typeof value === "number") return value
    if (numericText(value)) return Number(value)
    throw new Error("toNumber takes a decimal, a number or numeric text")
}
const basicConvert = (value, type) => (type === "Boolean" ? value === true || /^(true|y)$/i.test(String(value)) : value)

let effects = []
// how the finds and calls of a run stand: "on" and "off", and "around" when ec.artifactExecution turned authorization off
let authorizations = new Set()
// a copy that loops on what it is given would record without end: it fails instead
const effect = text => {
    if (effects.length > 200) throw new Error("too many calls")
    effects.push(text.length > 240 ? text.slice(0, 240) + "…" : text)
}

// The world each input runs in, once each: a find's row is there, is not, or has every field empty; a call leaves
// errors or does not.
const WORLDS = [
    {name: "row", rows: "full", errors: false},
    {name: "no row", rows: "none", errors: false},
    {name: "empty row", rows: "empty", errors: false},
    {name: "errors", rows: "full", errors: true}
]
let world = WORLDS[0]

// a row of a find: each field is the text of where it came from ("" in the world of empty rows)
const rowOf = from =>
    new Proxy(
        {},
        {
            get(_, field) {
                if (field === "getMap") return () => ({row: from})
                if (typeof field !== "string" || field === "then" || field === "toJSON") return undefined
                return world.rows === "empty" ? "" : from + "." + field
            }
        }
    )
class Find {
    constructor(entity, given = false) {
        this.entity = String(entity)
        // an input's own find, which says nothing of the copy it is given to
        this.given = given
        this.conditions = []
        this.authz = true
        this.cache = null
        this.other = []
    }
    // As the host keeps them (docs/dev/JS-Core-API.md, EntityFind): each is ANDed, one set on its own replaces those of its
    // field but a comparison's, and null adds none.
    condition(field, operator, value) {
        const add = (name, form, text) => {
            if (!this.conditions.some(each => each.text === text)) this.conditions.push({name, form, text})
        }
        if (arguments.length >= 3) add(field, "compared", `${field} ${operator} ${shown(value)}`)
        else if (arguments.length === 2) {
            this.conditions = this.conditions.filter(each => each.name !== field || each.form === "compared")
            add(field, "own", `${field}(own)=${shown(operator)}`)
        } else if (field != null && typeof field === "object" && !(field instanceof Find)) {
            for (const [name, item] of Object.entries(field)) add(name, "map", name + "=" + shown(item))
        } else if (field != null) this.other.push("condition(" + shown(field) + ")")
        return this
    }
    disableAuthz() {
        this.authz = false
        return this
    }
    useCache(on) {
        // Enumeration and StatusItem are cache="true": a find without useCache uses the cache already
        const cached = ["moqui.basic.Enumeration", "moqui.basic.StatusItem"].includes(this.entity)
        this.cache = cached && on === true ? null : shown(on)
        return this
    }
    sig() {
        if (!this.given) authorizations.add(this.authz ? "on" : "off")
        const conditions = this.conditions
            .map(each => each.text)
            .sort()
            .join(",")
        return `find(${this.entity}){${conditions}}${this.authz ? "" : "[authz off]"}${this.cache == null ? "" : "[cache " + this.cache + "]"}${this.other.join("")}`
    }
    one() {
        effect(this.sig() + ".one")
        return world.rows === "none" ? null : rowOf(this.sig() + ".one")
    }
    list() {
        effect(this.sig() + ".list")
        return world.rows === "none" ? [] : [rowOf(this.sig() + ".list[0]")]
    }
    count() {
        effect(this.sig() + ".count")
        return world.rows === "none" ? 0 : 1
    }
}
for (const name of [
    "orderBy",
    "orderByKey",
    "conditionDate",
    "selectField",
    "selectFields",
    "limit",
    "offset",
    "forUpdate",
    "forNoKeyUpdate",
    "distinct",
    "ignoreCase",
    "having"
])
    Find.prototype[name] = function (...args) {
        this.other.push("." + name + "(" + args.map(shown).join(",") + ")")
        return this
    }
class Service {
    constructor() {
        this.parts = {}
        this.values = {}
        this.authz = true
    }
    name(name) {
        this.parts.name = String(name)
        return this
    }
    // each adds to those given before, null none
    parameters(parameters) {
        if (typeof parameters === "function") this.parts.context = shown(parameters)
        else if (typeof parameters === "object") Object.assign(this.values, parameters)
        return this
    }
    parameter(name, value) {
        this.values[name] = value
        return this
    }
    disableAuthz() {
        this.authz = false
        return this
    }
    requireNewTransaction(on) {
        this.parts.newTransaction = shown(on)
        return this
    }
    ignorePreviousError(on) {
        this.parts.ignorePreviousError = shown(on)
        return this
    }
    call() {
        const {name, ...options} = this.parts
        const sig = `service(${Object.entries({name, parameters: shown(this.values), ...options})
            .map(([key, value]) => key + "=" + value)
            .join(",")})${this.authz ? "" : "[authz off]"}`
        authorizations.add(this.authz ? "on" : "off")
        effect(sig)
        return {out: sig}
    }
}
// the other options, none of which the library's calls use
for (const name of [
    "throwOnError",
    "optional",
    "softValidate",
    "multi",
    "generic",
    "distribute",
    "ignoreTransaction",
    "transactionTimeout",
    "useTransactionCache",
    "noRememberParameters"
])
    Service.prototype[name] = function (on) {
        this.parts[name] = shown(on)
        return this
    }

// what anything else of ec gives: a value named by its path, which records its calls
function recorder(trace) {
    if (trace.length > 240) trace = trace.slice(0, 240) + "…"
    const target = function () {}
    return new Proxy(target, {
        get(_, key) {
            if (key === Symbol.toPrimitive || key === "toString" || key === "valueOf") return () => trace
            if (key === "__trace") return trace
            if (key === "then" || typeof key === "symbol") return undefined
            if (key === "length") return 0
            return recorder(trace + "." + key)
        },
        apply(_, __, args) {
            const called = trace + "(" + args.map(shown).join(",") + ")"
            if (trace === "ec.artifactExecution.disableAuthz") authorizations.add("around")
            effect(called)
            return recorder(called)
        }
    })
}

// ----- times: the session's zone is SESSION_ZONE -----
function timestampMillis(value) {
    if (value == null || value === "") return null
    if (value instanceof Date) return Number.isFinite(value.getTime()) ? value.getTime() : null
    if (typeof value === "number") return Number.isFinite(value) ? value : null
    // what the model does not know (a decimal, a boolean, an object, text with white space around it) answers a value of
    // its own, so a copy that passes it where the library passes something else differs
    if (typeof value !== "string" || value !== value.trim()) return "timestampMillis(" + shown(value) + ")"
    const text = value
    if (/^-?\d+$/.test(text)) return Number(text)
    const match = /^(\d{4})-(\d{2})-(\d{2})(?:[ T](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,3}))?)?)?(Z|[+-]\d{2}:?\d{2})?$/.exec(text)
    if (!match) return null
    const [, y, mo, d, h = "0", mi = "0", s = "0", ms = "0", zone] = match
    const wall = Date.UTC(+y, +mo - 1, +d, +h, +mi, +s, +ms.padEnd(3, "0"))
    if (!zone) return wall - SESSION_OFFSET
    if (zone === "Z") return wall
    const sign = zone[0] === "-" ? -1 : 1
    const digits = zone.slice(1).replace(":", "")
    return wall - sign * (Number(digits.slice(0, 2)) * 60 + Number(digits.slice(2))) * 60000
}
const MONTHS = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December"
]
const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]
function formatted(value, pattern, locale, zone) {
    if (value == null || value === "") return ""
    const text = String(pattern ?? "")
    if (/^[#0,.]+$/.test(text)) {
        const number = value instanceof Dec ? value.toNumber() : Number(String(value))
        if (!Number.isFinite(number)) throw new Error("format: not a number")
        const fraction = text.split(".")[1] || ""
        return new Intl.NumberFormat("en-US", {
            useGrouping: text.includes(","),
            minimumFractionDigits: (fraction.match(/0/g) || []).length,
            maximumFractionDigits: fraction.length
        }).format(number)
    }
    const millis = value instanceof Date ? value.getTime() : timestampMillis(value)
    if (millis == null || !Number.isFinite(millis)) throw new Error("format: not a time")
    const offset = zone === "UTC" || zone === "GMT" ? 0 : zone ? null : SESSION_OFFSET
    if (offset == null) return `format(${millis},${text},${zone})`
    const wall = new Date(millis + offset)
    const parts = {
        yyyy: String(wall.getUTCFullYear()),
        yy: String(wall.getUTCFullYear()).slice(-2),
        MMMM: MONTHS[wall.getUTCMonth()],
        MMM: MONTHS[wall.getUTCMonth()].slice(0, 3),
        MM: String(wall.getUTCMonth() + 1).padStart(2, "0"),
        M: String(wall.getUTCMonth() + 1),
        dd: String(wall.getUTCDate()).padStart(2, "0"),
        d: String(wall.getUTCDate()),
        EEEE: DAYS[wall.getUTCDay()],
        EEE: DAYS[wall.getUTCDay()].slice(0, 3),
        HH: String(wall.getUTCHours()).padStart(2, "0"),
        H: String(wall.getUTCHours()),
        hh: String(wall.getUTCHours() % 12 || 12).padStart(2, "0"),
        h: String(wall.getUTCHours() % 12 || 12),
        mm: String(wall.getUTCMinutes()).padStart(2, "0"),
        ss: String(wall.getUTCSeconds()).padStart(2, "0"),
        a: wall.getUTCHours() < 12 ? "AM" : "PM"
    }
    const pattern2 = text || "yyyy-MM-dd HH:mm"
    let out = ""
    for (let at = 0; at < pattern2.length;) {
        if (pattern2[at] === "'") {
            const end = pattern2.indexOf("'", at + 1)
            out += pattern2.slice(at + 1, end < 0 ? undefined : end)
            at = end < 0 ? pattern2.length : end + 1
            continue
        }
        const token = [
            "yyyy",
            "yy",
            "MMMM",
            "MMM",
            "MM",
            "M",
            "dd",
            "d",
            "EEEE",
            "EEE",
            "HH",
            "H",
            "hh",
            "h",
            "mm",
            "ss",
            "a"
        ].find(name => pattern2.startsWith(name, at))
        if (token) {
            out += parts[token]
            at += token.length
        } else if (/[A-Za-z]/.test(pattern2[at])) return `format(${millis},${text})`
        else out += pattern2[at++]
    }
    return out
}

function makeEc() {
    const ec = recorder("ec")
    const user = recorder("ec.user")
    const l10n = recorder("ec.l10n")
    const message = recorder("ec.message")
    const fixed = {
        entity: new Proxy(
            {find: entity => new Find(entity)},
            {get: (target, key) => (key in target ? target[key] : recorder("ec.entity")[key])}
        ),
        service: new Proxy(
            {sync: () => new Service()},
            {get: (target, key) => (key in target ? target[key] : recorder("ec.service")[key])}
        ),
        user: new Proxy(
            {
                nowTimestamp: String(NOW),
                timestampMillis,
                getNowCalendar: () => new Date(NOW),
                userId: "SPEC_USER",
                timeZone: SESSION_ZONE
            },
            {get: (target, key) => (key in target ? target[key] : user[key])}
        ),
        l10n: new Proxy(
            {format: formatted, localize: text => text},
            {get: (target, key) => (key in target ? target[key] : l10n[key])}
        ),
        message: new Proxy(
            {
                hasError: () => world.errors,
                getErrorsString: () => (world.errors ? "SPEC_ERROR: the call failed" : ""),
                errorMark: kind => ({moquiRefusal: true, ...(kind ? {moquiErrorKind: kind} : {})})
            },
            {get: (target, key) => (key in target ? target[key] : message[key])}
        ),
        resource: new Proxy(
            {
                script: location => tracked(String(location))
            },
            {get: (target, key) => (key in target ? target[key] : recorder("ec.resource")[key])}
        )
    }
    return new Proxy(ec, {get: (target, key) => (key in fixed ? fixed[key] : target[key])})
}
const EC = makeEc()
const HOST = {ec: EC, toDecimal, toNumber, basicConvert, context: {}, L: text => text}

// ----- answers, shown the same way for the copy and the library -----
function shown(value, depth = 0) {
    if (depth > 4) return "…"
    if (value === null) return "null"
    if (value === undefined) return "undef"
    if (value instanceof Dec) return "D" + value.text
    if (value instanceof Date) return "Date(" + value.getTime() + ")"
    if (value instanceof Find) return value.sig()
    if (typeof value === "function") return value.__trace ?? "fn"
    if (typeof value === "number") return Number.isNaN(value) ? "NaN" : String(value)
    if (typeof value === "string") return JSON.stringify(value)
    if (typeof value !== "object") return String(value)
    if (value instanceof Error) {
        const marks = ["reason", "moquiRefusal", "moquiErrorKind"].filter(key => value[key] != null)
        return "Error(" + JSON.stringify(value.message) + marks.map(key => "," + key + "=" + value[key]).join("") + ")"
    }
    if (Array.isArray(value)) return "[" + value.map(item => shown(item, depth + 1)).join(",") + "]"
    return (
        "{" +
        Object.keys(value)
            .sort()
            .map(key => key + ":" + shown(value[key], depth + 1))
            .join(",") +
        "}"
    )
}
// an input's lists and finds anew for each run, so one run does not change the next one's
const fresh = args => args.map(arg => (arg instanceof Find ? new Find(arg.entity, true) : Array.isArray(arg) ? arg.slice() : arg))
function run(fn, given) {
    effects = []
    const args = fresh(given)
    let answer
    try {
        answer = shown(fn(...args))
    } catch (error) {
        // the error's marks too: a refusal and a fault are different answers
        const marks = error instanceof Error ? ["reason", "moquiRefusal", "moquiErrorKind"].filter(key => error[key] != null) : []
        answer =
            "THROW " +
            (error instanceof Error
                ? error.message.slice(0, 60) + marks.map(key => "," + key + "=" + error[key]).join("")
                : shown(error))
    }
    return effects.length ? answer + " | " + effects.join("; ") : answer
}

// ----- the inputs, by the library function's meaning -----
const D = new Date(1709647629123)
const VALUES = {
    null: null,
    undef: undefined,
    empty: "",
    space: " ",
    pad: " a ",
    nulltext: "null",
    zero: 0,
    one: 1,
    false: false,
    true: true,
    ttrue: "true",
    TRUE: "TRUE",
    Y: "Y",
    y: "y",
    yes: "yes",
    on: "on",
    t1: "1",
    epoch: "1709647629000",
    iso: "2026-01-02T03:04:05Z",
    day: "2026-01-02",
    local: "2026-01-02 03:04:05",
    bad: "xyz",
    neg: "-5",
    dec: new Dec("1.50"),
    date: D,
    inner: " a  b ",
    tab: "\t",
    tabbed: "\ta\t",
    invalidDate: new Date(NaN),
    array: ["Y"]
}
const single = Object.fromEntries(Object.entries(VALUES).map(([name, value]) => [name, [value]]))
const at = offset => String(NOW + offset)
const effective = [
    {fromDate: at(-60000), thruDate: null, id: "a"},
    {fromDate: at(-1000), thruDate: at(60000), id: "b"},
    {fromDate: at(1000), thruDate: null, id: "c"},
    {fromDate: null, thruDate: at(0), id: "d"}
]
const list45 = Array.from({length: 45}, (_, index) => index)
const INPUTS = {
    single,
    dayNumber: {...single, march: ["2026-03-05"], leap: ["2024-02-29"]},
    ids: {null: [null], undef: [undefined], empty: [""], id: ["ID_A"]},
    unique: {
        ids: [["b", "a", "b"]],
        blanks: [[null, "a", undefined]],
        emptyText: [["", "a"]],
        zeros: [["a", 0, 0, false]],
        one: [["x"]],
        none: [[]],
        null: [null]
    },
    quantityText: {...single, fraction: ["1234.56789"], small: [new Dec("-0.25")]},
    nowMillis: {now: []},
    find: {map: ["app.Thing", {thingId: "T1"}], none: ["app.Thing"], nullMap: ["app.Thing", null]},
    one: {map: ["app.Thing", {thingId: "T1"}], nullMap: ["app.Thing", null]},
    rows: {map: ["app.Thing", {typeId: "X"}], none: ["app.Thing"], nullMap: ["app.Thing", null]},
    rowsIn: {
        two: ["app.Thing", "thingId", ["T1", "T2"]],
        repeated: ["app.Thing", "thingId", ["T1", "T2", "T1", "T3"]],
        conditions: ["app.Thing", "thingId", ["T1", "T2", "T3"], {typeId: "X"}],
        none: ["app.Thing", "thingId", []],
        nullMap: ["app.Thing", "thingId", ["T1", "T2"], null]
    },
    oneWith: {match: ["app.Thing", {thingId: "T1"}, {ownerId: "O1"}]},
    map: {null: [null], plain: [{a: 1}], row: [rowOf("row")]},
    pick: {row: [{a: 1, b: null, c: 3}, ["a", "b", "d"]], blanks: [{a: "", b: undefined, c: 0}, ["a", "b", "c", "d"]]},
    active: {
        open: [{fromDate: null, thruDate: null}],
        started: [{fromDate: at(-1000), thruDate: null}],
        later: [{fromDate: at(1000)}],
        ended: [{thruDate: at(0)}],
        atDate: [{fromDate: at(1000)}, at(2000)],
        // no date is now, where a copy may take it for 1970: a caller's date can be a row's empty field
        nullDate: [{fromDate: at(-1000), thruDate: null}, null],
        emptyDate: [{fromDate: at(-1000), thruDate: null}, ""],
        badRow: [{fromDate: "xyz"}],
        badDate: [{fromDate: null}, "xyz"]
    },
    rowInEffect: {
        latest: [effective],
        none: [[effective[2], effective[3]]],
        ranked: [effective, at(0), row => (row.id === "b" ? 1 : 0)],
        atDate: [effective, at(2000), () => 0],
        nullDate: [effective, null],
        emptyDate: [effective, ""]
    },
    refusal: {two: ["CODE", "Reason"], extra: ["CODE", "Reason", {rowCount: 0}], nullExtra: ["CODE", "Reason", null]},
    page: {
        second: [new Find("app.Thing"), {pageSize: 10, pageIndex: 1}, "items", 45],
        defaults: [new Find("app.Thing"), {}, "records", 5],
        options: [new Find("app.Thing"), {pageNoLimit: "true"}, "items", 45, {pageSize: 25, noLimitCap: 40}],
        pageSize: [new Find("app.Thing"), {}, "items", 45, {pageSize: 25}]
    },
    pageList: {
        last: [list45, {pageSize: 10, pageIndex: 9}, "items"],
        defaults: [list45, {}, "items"],
        options: [list45, {}, "items", {pageSize: 25, pageIndex: 1}]
    },
    maskedAddress: {
        ...single,
        email: ["jonathan@example.com"],
        more: ["jonathan@example.com", true],
        phone: ["+1 801 555 0123"],
        phoneMore: ["+1 801 555 0123", true]
    },
    maskedAddresses: {
        none: [[]],
        alike: [["jon@example.com", "joe@example.com", "ann@example.com"]],
        same: [["+18015550123", "+18015550123"]]
    },
    denied: {text: ["PERMISSION_DENIED: X is required"]},
    reasonCode: {
        null: [null],
        reason: [{reason: "R_ONE"}],
        message: [new Error("CODE_X: m")],
        lower: [{message: "lower: x"}],
        text: ["CODE_Y: text"],
        wrapped: [new Error("Wrapped: CODE_X: m")],
        unspaced: [new Error("CODE_X:m")]
    },
    check: {
        passes: [() => true],
        coded: [
            () => {
                throw new Error("CODE_Y: z")
            }
        ],
        plain: [
            () => {
                throw new Error("plain")
            }
        ]
    },
    errorsError: {none: []},
    call: {params: ["app.Svc.do#Thing", {a: 1}], none: ["app.Svc.do#Thing"], nullMap: ["app.Svc.do#Thing", null]},
    probe: {params: ["app.Svc.do#Thing", {a: 1}], nullMap: ["app.Svc.do#Thing", null]},
    json: {
        null: [null],
        empty: [""],
        one: ["1"],
        map: ['{"a":1}'],
        bad: ["bad"],
        space: [" "],
        fallback: ["bad", "fb"],
        emptyFallback: ["", []]
    }
}
const INPUT_OF = {
    dayNumber: "dayNumber",
    enumText: "ids",
    statusText: "ids",
    unique: "unique",
    quantityText: "quantityText",
    nowMillis: "nowMillis",
    find: "find",
    one: "one",
    rows: "rows",
    rowsIn: "rowsIn",
    oneWith: "oneWith",
    map: "map",
    pick: "pick",
    active: "active",
    rowInEffect: "rowInEffect",
    refusal: "refusal",
    page: "page",
    pageList: "pageList",
    denied: "denied",
    reasonCode: "reasonCode",
    check: "check",
    errorsError: "errorsError",
    call: "call",
    probe: "probe",
    json: "json",
    maskedAddress: "maskedAddress",
    maskedAddresses: "maskedAddresses",
    checkedFind: "find",
    checkedOne: "one",
    checkedOneWith: "oneWith",
    checkedRows: "rows",
    checkedRowsIn: "rowsIn",
    checkedCall: "call",
    uncheckedCall: "call",
    checkedProbe: "probe",
    uncheckedProbe: "probe"
}

// ----- reading source: the end of a statement, minding strings, templates, regular expressions and comments -----
const unescapeXml = text =>
    text
        .replace(/&lt;/g, "<")
        .replace(/&gt;/g, ">")
        .replace(/&quot;/g, '"')
        .replace(/&apos;/g, "'")
        .replace(/&amp;/g, "&")
// the index after the string, template, comment or regular expression that starts at `at`, or -1 when none does
function skipToken(text, at, regexAllowed) {
    const char = text[at]
    if (char === '"' || char === "'") {
        let index = at + 1
        while (index < text.length && text[index] !== char && text[index] !== "\n") index += text[index] === "\\" ? 2 : 1
        return index + 1
    }
    if (char === "`") {
        let index = at + 1
        while (index < text.length && text[index] !== "`") {
            if (text[index] === "\\") index += 2
            else if (text[index] === "$" && text[index + 1] === "{") index = scanTo(text, index + 2, "}") + 1
            else index++
        }
        return index + 1
    }
    if (char === "/" && text[at + 1] === "/") {
        const end = text.indexOf("\n", at)
        return end < 0 ? text.length : end
    }
    if (char === "/" && text[at + 1] === "*") {
        const end = text.indexOf("*/", at + 2)
        return end < 0 ? text.length : end + 2
    }
    if (char === "/" && regexAllowed) {
        let index = at + 1
        let inClass = false
        while (index < text.length && text[index] !== "\n") {
            if (text[index] === "\\") index += 2
            else if (text[index] === "[") ((inClass = true), index++)
            else if (text[index] === "]") ((inClass = false), index++)
            else if (text[index] === "/" && !inClass) break
            else index++
        }
        index++
        while (/[a-z]/.test(text[index] || "")) index++
        return index
    }
    return -1
}
const regexAfter = previous =>
    !previous || /[(,=:[!&|?{};+\-*%<>~^]$/.test(previous) || /\b(return|typeof|case|in|of)$/.test(previous)
// the index of the first of the characters `close` at depth 0 from `at`
function scanTo(text, at, close) {
    let depth = 0
    let previous = ""
    for (let index = at; index < text.length;) {
        const skipped = skipToken(text, index, regexAfter(previous.trimEnd()))
        if (skipped >= 0) {
            index = skipped
            previous += "x"
            continue
        }
        const char = text[index]
        if (depth === 0 && close.includes(char)) return index
        if ("([{".includes(char)) depth++
        else if (")]}".includes(char)) depth--
        if (!/\s/.test(char)) previous = (previous + char).slice(-12)
        else previous += char
        index++
    }
    return text.length
}
// the end of an expression that starts at `at`: a ; or , at depth 0, a closer of the enclosing block, or a line break at
// depth 0 after which the expression does not go on
function expressionEnd(text, at) {
    let depth = 0
    let previous = ""
    for (let index = at; index < text.length;) {
        const skipped = skipToken(text, index, regexAfter(previous.trimEnd()))
        if (skipped >= 0) {
            index = skipped
            previous += "x"
            continue
        }
        const char = text[index]
        if (depth === 0 && (char === ";" || char === ",")) return index
        if (depth === 0 && ")]}".includes(char)) return index
        if (depth === 0 && char === "\n") {
            const before = previous.trimEnd()
            const rest = text.slice(index).trimStart()
            const goesOn = /(=>|[=?:&|+\-*/(,.]|\b(return|new|typeof|of|in))$/.test(before)
            const continues = /^(\?\?|\?|:|\.|&&|\|\||\+|-(?!-)|\*|\/(?!\/)|=>|\)|\])/.test(rest)
            if (!goesOn && !continues) return index
        }
        if ("([{".includes(char)) depth++
        else if (")]}".includes(char)) depth--
        if (!/\s/.test(char)) previous = (previous + char).slice(-12)
        else previous += char
        index++
    }
    return text.length
}
// the brace depth at `at`, counted from the start of the script part
function depthAt(text, from, at) {
    let depth = 0
    let previous = ""
    for (let index = from; index < at;) {
        const skipped = skipToken(text, index, regexAfter(previous.trimEnd()))
        if (skipped >= 0) {
            index = skipped
            previous += "x"
            continue
        }
        const char = text[index]
        if (char === "{") depth++
        else if (char === "}") depth--
        if (!/\s/.test(char)) previous = (previous + char).slice(-12)
        index++
    }
    return depth
}

// ----- the definitions of a file -----
// every `const|let|var name = value`, `function name(...)`, and `const {a, b: c} = value`, in each script part
// the `{...}` blocks of a script, as [start, end] in it
function blocks(source) {
    const found = []
    const open = []
    let previous = ""
    for (let index = 0; index < source.length;) {
        const skipped = skipToken(source, index, regexAfter(previous.trimEnd()))
        if (skipped >= 0) {
            index = skipped
            previous += "x"
            continue
        }
        const char = source[index]
        if (char === "{") open.push(index)
        else if (char === "}" && open.length) found.push([open.pop(), index])
        if (!/\s/.test(char)) previous = (previous + char).slice(-12)
        index++
    }
    for (const start of open) found.push([start, source.length])
    return found
}
// the innermost block that holds `at`, else the whole script
function scopeAt(ranges, at, length) {
    let best = [0, length]
    for (const [start, end] of ranges) if (start < at && at < end && start >= best[0]) best = [start, end]
    return best
}

// Each definition has its script (`part`, a <script> body of an XML file or the whole .js file), its index there (`at`)
// and the block that holds it (`scope`): a name used by a definition is bound to one of the same script whose block
// holds it, the innermost, then the nearest before.
function definitions(file, text, xml) {
    const parts = []
    const sources = []
    if (xml) {
        const rx = /<script\b[^>]*>([\s\S]*?)<\/script>/g
        let match
        while ((match = rx.exec(text)))
            parts.push({start: match.index + match[0].indexOf(">") + 1, end: match.index + match[0].length - 9})
    } else parts.push({start: 0, end: text.length})
    const found = []
    for (const [partIndex, part] of parts.entries()) {
        const body = text.slice(part.start, part.end)
        const source = xml ? unescapeXml(body.replace(/<!\[CDATA\[/g, "         ").replace(/\]\]>/g, "   ")) : body
        const ranges = blocks(source)
        sources.push(source)
        const place = at => ({part: partIndex, at, scope: scopeAt(ranges, at, source.length)})
        const rx =
            /(^|[^\w$.])(?:(const|let|var)\s+(?:([A-Za-z_$][\w$]*)|(\{[^}=]*\}))\s*=(?!=)|(async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)\s*\()/g
        let match
        let depth = 0
        let counted = 0
        const firstLine = text.slice(0, part.start).split("\n").length
        let lines = 0
        while ((match = rx.exec(source))) {
            const at = match.index + match[1].length
            if (at < counted) continue
            depth += depthAt(source, counted, at)
            for (let index = counted; index < at; index++) if (source[index] === "\n") lines++
            counted = at
            const line = firstLine + lines
            if (match[6]) {
                const open = scanTo(source, at + match[0].length - match[1].length, ")")
                const brace = source.indexOf("{", open)
                const end = scanTo(source, brace + 1, "}") + 1
                found.push({
                    file,
                    line,
                    depth,
                    name: match[6],
                    kind: "function",
                    code: source.slice(at, end),
                    offset: part.start + at,
                    ...place(at)
                })
            } else {
                const init = at + match[0].length - match[1].length
                const end = expressionEnd(source, init)
                const code = source.slice(init, end).trim()
                if (match[3]) {
                    found.push({file, line, depth, name: match[3], kind: "value", code, offset: part.start + at, ...place(at)})
                    // the other names of `const a = 1, b = 2`
                    for (let comma = end; source[comma] === ",";) {
                        const next = /^((?:\s|\/\/.*|\/\*[\s\S]*?\*\/)*)([A-Za-z_$][\w$]*)\s*(=(?!=))?/.exec(
                            source.slice(comma + 1)
                        )
                        if (!next) break
                        const nameAt = comma + 1 + next[1].length
                        const from = comma + 1 + next[0].length
                        comma = next[3] ? expressionEnd(source, from) : from
                        if (next[3])
                            found.push({
                                file,
                                line: line + source.slice(at, nameAt).split("\n").length - 1,
                                depth,
                                name: next[2],
                                kind: "value",
                                code: source.slice(from, comma).trim(),
                                offset: part.start + nameAt,
                                ...place(nameAt)
                            })
                    }
                } else
                    for (const piece of match[4].slice(1, -1).split(",")) {
                        const [key, alias] = piece.split(":").map(item => item.trim().split("=")[0].trim())
                        if (key)
                            found.push({
                                file,
                                line,
                                depth,
                                name: alias || key,
                                kind: "take",
                                key,
                                code,
                                offset: part.start + at,
                                ...place(at)
                            })
                    }
            }
        }
    }
    return {defs: found, sources}
}

// ----- the calls of a copy -----
// the script with its strings and comments blanked, each character in its place
function masked(source) {
    let out = ""
    let previous = ""
    for (let index = 0; index < source.length;) {
        const skipped = skipToken(source, index, regexAfter(previous.trimEnd()))
        // a template keeps its text, whose ${...} may call
        if (skipped >= 0) {
            const token = source.slice(index, skipped)
            out += source[index] === "`" ? token : token.replace(/[^\n]/g, " ")
            index = skipped
            previous += "x"
            continue
        }
        out += source[index]
        if (!/\s/.test(source[index])) previous = (previous + source[index]).slice(-12)
        else previous += source[index]
        index++
    }
    return out
}
function argumentCount(source, open) {
    let count = 0
    for (let at = open + 1; at < source.length;) {
        // to the comma or the closer, over any line breaks and without the comments before it
        const end = scanTo(source, at, ",)")
        const argument = source.slice(at, end).replace(/^(?:\s|\/\/.*|\/\*[\s\S]*?\*\/)+/, "")
        if (argument.startsWith("...")) return null
        if (argument) count++
        if (source[end] !== ",") return count
        at = end + 1
    }
    return null
}
// How many arguments the calls of a copy give: of its own script, and of the other modules when its file gives it to them.
// {counts, unknown}: unknown when it is passed on as a value or called with a spread list.
function callsOf(file, def) {
    if (def.calls) return def.calls
    const calls = {counts: new Set(), unknown: false}
    const source = file.sources[def.part]
    const mask = (file.masks[def.part] ??= masked(source))
    const name = def.name.replace(/\$/g, "\\$")
    const add = (text, open) => {
        const count = argumentCount(text, open)
        if (count == null) calls.unknown = true
        else calls.counts.add(count)
    }
    const given = file.file.endsWith(".js") ? Math.max(mask.lastIndexOf("\n;({"), mask.lastIndexOf("\n({")) : -1
    let shared = false
    for (const match of mask.matchAll(new RegExp(`(?<![\\w$.]|\\.\\s*)${name}(?![\\w$])(\\s*\\()?`, "g"))) {
        const at = match.index
        if (at === def.at || boundTo(file, def.name, {part: def.part, at}) !== def) continue
        if (/\b(const|let|var|function)\s*$/.test(mask.slice(Math.max(0, at - 12), at))) continue
        if (given >= 0 && at > given) shared = true
        else if (match[1]) add(source, at + match[0].length - 1)
        // a key of a map ({name: ...}) or a declaration's own name is no use of it
        else if (!/^\s*(:|=(?![=>]))/.test(mask.slice(at + def.name.length))) calls.unknown = true
    }
    if (shared) {
        const module = "/" + path.basename(file.file)
        for (const other of allFiles()) {
            if (other === file || !other.text.includes(module)) continue
            for (const [index, text] of other.sources.entries()) {
                const mask = (other.masks[index] ??= masked(text))
                for (const match of mask.matchAll(new RegExp(`(?<![\\w$])${name}\\s*\\(`, "g")))
                    add(text, match.index + match[0].length - 1)
            }
        }
    }
    return (def.calls = calls)
}

// ----- evaluation: a definition with the names it uses bound to its file's definitions -----
const memo = new Map()
const evaluating = new Set()
// the names a copy's runs read from outside it, each with the definition it was (none for a host name or a free one)
let accessed = null
// the definition a name is bound to where it is used, null for none
function boundTo(file, name, from) {
    // the same script's definitions whose block holds the user, the innermost block first, then the nearest before it
    const defs = file.defs.filter(
        def => def.name === name && def.part === from.part && def.scope[0] <= from.at && from.at <= def.scope[1]
    )
    if (!defs.length) return null
    const inner = Math.max(...defs.map(def => def.scope[0]))
    const scoped = defs.filter(def => def.scope[0] === inner)
    const before = scoped.filter(def => def.at < from.at)
    return before.length ? before[before.length - 1] : scoped[0]
}
function resolve(file, name, from) {
    if (name in HOST) {
        accessed?.push({name, def: null})
        return HOST[name]
    }
    const def = boundTo(file, name, from)
    accessed?.push({name, def})
    return def ? evaluate(file, def) : recorder("free:" + name)
}
function scopeOf(file, from) {
    return new Proxy(
        {},
        {
            has: (_, name) => typeof name === "string" && !(name in globalThis),
            get: (_, name) => (name === Symbol.unscopables ? undefined : resolve(file, name, from))
        }
    )
}
function evaluate(file, def) {
    const key = def.file + "@" + def.offset + ":" + def.name
    if (memo.has(key)) return memo.get(key)
    if (evaluating.has(key)) return recorder("cycle:" + def.name)
    evaluating.add(key)
    // what making a definition reads is not what a copy that uses it reads when it runs: the names a run reads are
    // judged by their values, so the first run to make a definition must not take its reads (the answer would depend
    // on which copy of the file is judged first); nor is what it asks of ec
    const kept = {accessed, effects, authorizations}
    accessed = null
    effects = []
    authorizations = new Set()
    let value
    try {
        const scope = scopeOf(file, def)
        const code = def.kind === "function" ? "(" + def.code + ")" : "(" + def.code + "\n)"
        const made = new Function("__scope", "with (__scope) { return " + code + " }")(scope)
        value = def.kind === "take" ? made?.[def.key] : made
    } catch (error) {
        value = recorder("unevaluated:" + def.name)
    }
    ;({accessed, effects, authorizations} = kept)
    evaluating.delete(key)
    memo.set(key, value)
    return value
}

// a module by its location, its last statement given back
const components = new Map()
function componentDirs() {
    if (components.size) return components
    for (const set of fs.readdirSync(ROOT)) {
        const dir = path.join(ROOT, set)
        if (!fs.statSync(dir).isDirectory()) continue
        for (const name of fs.readdirSync(dir)) {
            const component = path.join(dir, name)
            if (fs.existsSync(path.join(component, "component.xml")) || fs.existsSync(path.join(component, "service")))
                components.set(name, component)
        }
    }
    return components
}
const modules = new Map()
function moduleFile(location) {
    const match = /^component:\/\/([^/]+)\/(.+)$/.exec(location)
    const dir = match && componentDirs().get(match[1])
    return dir ? path.join(dir, match[2]) : null
}
function loadModule(location) {
    if (modules.has(location)) return modules.get(location)
    const full = moduleFile(location)
    let value = recorder("module:" + location)
    modules.set(location, value)
    if (full && fs.existsSync(full)) {
        const text = fs.readFileSync(full, "utf8")
        const last = Math.max(text.lastIndexOf("\n;({"), text.lastIndexOf("\n({"))
        if (last >= 0) {
            const body = text.slice(0, last) + "\nreturn " + text.slice(last + 1).replace(/^;/, "")
            try {
                const scope = new Proxy(
                    {},
                    {
                        has: (_, name) => typeof name === "string" && !(name in globalThis) && name in HOST,
                        get: (_, name) => (name === Symbol.unscopables ? undefined : HOST[name])
                    }
                )
                const saved = effects
                value = new Function("__scope", "with (__scope) {\n" + body + "\n}")(scope)
                effects = saved
            } catch (error) {
                value = recorder("module:" + location)
            }
        }
    }
    modules.set(location, value)
    return value
}
// a module as a script has it: what it takes of the module is noted, to be judged as the module's own copy
const trackedModules = new Map()
const isTracked = new WeakSet()
// the module a function was first taken from, and its name there
const owners = new WeakMap()
function tracked(location) {
    const module = loadModule(location)
    if (location === LIBRARY || typeof module !== "object" || !module) {
        if (location !== LIBRARY) accessed?.push({name: "ec.resource.script", def: null})
        return module
    }
    if (!trackedModules.has(location)) {
        const proxy = new Proxy(module, {
            get(target, key) {
                const value = target[key]
                if (typeof key === "string" && typeof value === "function") {
                    if (!owners.has(value)) owners.set(value, {name: key, location})
                    accessed?.push({name: key, location})
                }
                return value
            }
        })
        isTracked.add(proxy)
        trackedModules.set(location, proxy)
    }
    return trackedModules.get(location)
}

// ----- the sites -----
function walk(dir, out, seen, depth = 0) {
    let real
    try {
        real = fs.realpathSync(dir)
    } catch {
        return
    }
    if (seen.has(real)) return
    seen.add(real)
    for (const name of fs.readdirSync(dir)) {
        // a component's test/ (the components of the test set are read)
        if (name.startsWith(".") || ["target", "node_modules", "libs", "dist"].includes(name) || (name === "test" && depth >= 2))
            continue
        const full = path.join(dir, name)
        let stat
        try {
            stat = fs.statSync(full)
        } catch {
            continue
        }
        if (stat.isDirectory()) walk(full, out, seen, depth + 1)
        else if (
            stat.size < 1 << 20 &&
            (full.endsWith(".xml") || (full.endsWith(".js") && full.split(path.sep).includes("service")))
        )
            out.push(full)
    }
}

const library = loadModule(LIBRARY)
if (typeof library?.blank !== "function") throw new Error("ScriptLib.js did not load: " + shown(library))
// the library, and Refusals.js whose denied it gives
const libraryFiles = ["ScriptLib.js", "Refusals.js"].map(name =>
    path.resolve(componentDirs().get("framework"), "service/org/moqui", name)
)
const files = []
walk(ROOT, files, new Set())
files.sort()
// a file with its definitions, null for one with no script
const read = new Map()
function fileOf(full) {
    if (read.has(full)) return read.get(full)
    const text = fs.readFileSync(full, "utf8")
    const xml = full.endsWith(".xml")
    const site = path.relative(ROOT, full)
    const file = xml && !text.includes("<script") ? null : {file: site, text, masks: [], ...definitions(site, text, xml)}
    read.set(full, file)
    return file
}
const allFiles = () => files.map(fileOf).filter(Boolean)
// how many parameters a function's source declares
function parameterCount(source) {
    let text = String(source)
        .trim()
        .replace(/^async\s+/, "")
    let list
    if (/^function\b/.test(text)) {
        const open = text.indexOf("(")
        list = text.slice(open + 1, scanTo(text, open + 1, ")"))
    } else if (text.startsWith("(")) list = text.slice(1, scanTo(text, 1, ")"))
    else return /^[A-Za-z_$][\w$]*\s*=>/.test(text) ? 1 : -1
    let count = 0
    for (let at = 0; at < list.length;) {
        const end = scanTo(list, at, ",")
        if (list.slice(at, end).trim()) count++
        at = end + 1
    }
    return count
}
// the library's functions: each one's parameters, and an input that passes all of them
const libraryParameters = {}
for (const [name, fn] of Object.entries(library)) {
    if (typeof fn !== "function") continue
    libraryParameters[name] = parameterCount(fn.toString())
    const inputs = Object.values(INPUTS[INPUT_OF[name] || "single"])
    if (!inputs.some(args => args.length === libraryParameters[name]))
        throw new Error(`no input passes all ${libraryParameters[name]} parameters of ${name}`)
}
// host names a copy may read: the library's own (ec, the decimal globals)
const ALLOWED_HOST = new Set(["ec", "toDecimal", "toNumber", "basicConvert"])

// the functions that turn authorization off, and those that keep it
const UNCHECKED = new Set([
    "find",
    "one",
    "oneWith",
    "rows",
    "rowsIn",
    "enumText",
    "statusText",
    "uncheckedCall",
    "uncheckedProbe"
])
const CHECKED = new Set(["call", "probe", ...Object.keys(library).filter(name => name.startsWith("checked"))])
const CLASSES = ["equal", "near", "stays"]

// a find or a service call in a source, over line breaks too
const ASKS = /\bec\s*\.\s*(entity\s*\.\s*find|service\s*\.\s*a?sync)/
// The class of a definition beside the library's functions its name may mean, and what differs (the header has the classes).
const verdicts = new Map()
function judge(file, def) {
    const key = def.file + "@" + def.offset + ":" + def.name
    if (verdicts.has(key)) return verdicts.get(key)
    verdicts.set(key, {result: "stays", candidate: "", detail: "depends on itself"})
    const verdict = judged(file, def)
    verdicts.set(key, verdict)
    return verdict
}
function judged(file, def) {
    const candidates = Object.hasOwn(CANDIDATES, def.name) ? CANDIDATES[def.name] : null
    if (!candidates || def.kind === "take") return {result: "stays", candidate: "", detail: "not a library function"}
    const local = evaluate(file, def)
    if (typeof local !== "function" || local.__trace) return {result: "not run", candidate: "", detail: "not run"}
    const compared = candidates.map(candidate => compare(file, def, local, candidate))
    const authorization = new Set(compared.flatMap(each => [...each.authorization]))
    // a find or a call in the source that no run reached (each threw or refused its input before): on or off, nobody saw
    if (!authorization.size && compared.some(each => each.asks))
        return {result: "stays", candidate: "", detail: "authorization not seen: no run reached its find or call"}
    // authorization turned off around a read is off, but in a way of its own: no library function takes its place
    const keeps = authorization.has("on") && !authorization.has("around")
    const fits = compared.filter(
        ({candidate}) =>
            !(authorization.has("on") && UNCHECKED.has(candidate)) && !(authorization.has("off") && CHECKED.has(candidate))
    )
    fits.sort((a, b) => CLASSES.indexOf(a.result) - CLASSES.indexOf(b.result) || a.differences.length - b.differences.length)
    const best = fits[0]
    const result = best && !authorization.has("around") ? best.result : "stays"
    let detail
    if (!best) detail = "no library function of its meaning " + (keeps ? "keeps" : "turns off") + " authorization"
    else if (authorization.has("around")) detail = "turns authorization off around the read, with ec.artifactExecution"
    else detail = described(best, result)
    if (!keeps) return {result, candidate: authorization.has("around") ? "" : best?.candidate || "", detail}
    return {
        result: "keeps-authorization",
        beside: result,
        candidate: best?.candidate || "",
        detail: result + ": " + (detail || "the same")
    }
}

// a copy beside one library function: each difference with the rule that makes it one no caller sees, if any
function compare(file, def, local, candidate) {
    const differences = []
    const differ = (text, rule = null, input = "") => {
        if (!differences.some(each => each.text === text)) differences.push({text, rule, input})
    }
    const declared = parameterCount(def.code)
    if (declared < 0 || declared > libraryParameters[candidate])
        differ(`takes ${declared < 0 ? "unread" : declared} parameters, the library's ${libraryParameters[candidate]}`)
    const saved = accessed
    accessed = []
    authorizations = new Set()
    const authorization = new Set()
    let agreed = false
    for (const each of WORLDS) {
        world = each
        for (const [input, args] of Object.entries(INPUTS[INPUT_OF[candidate] || "single"])) {
            authorizations = authorization
            const mine = run(local, args)
            authorizations = new Set()
            const theirs = run(library[candidate], args)
            if (mine === theirs) {
                agreed = true
                continue
            }
            let rule = Object.keys(RULES).find(name => RULES[name](candidate, input, mine, theirs))
            if (!rule) {
                const calls = callsOf(file, def)
                if (!calls.unknown && calls.counts.size && !calls.counts.has(args.length)) rule = "arguments no call gives"
            }
            differ(`${input} (${each.name}): ${mine.slice(0, 80)} ≠ ${theirs.slice(0, 80)}`, rule, input)
        }
    }
    if (!agreed) differ("answers no input as the library does")
    world = WORLDS[0]
    const reads = accessed
    accessed = saved
    const asks = [def, ...reads.map(each => each.def)].some(each => each && ASKS.test(each.code))
    for (const {name, def: used, location} of reads) {
        if (location) {
            taken(loadModule(location)[name])
            continue
        }
        if (!used) {
            if (!ALLOWED_HOST.has(name)) differ(`reads ${name}, which the library does not`)
            continue
        }
        if (used === def) continue
        const value = evaluate(file, used)
        if (value === null || ["string", "number", "boolean", "undefined"].includes(typeof value)) continue
        // the library itself, or one of its functions (after the sweep has swapped a file's helper)
        if (value === library || Object.values(library).includes(value)) continue
        if (owners.has(value)) {
            taken(value)
            continue
        }
        // a module, whose functions are judged where they are taken, and a function that only loads one
        if (isTracked.has(value) || /^\(\)\s*=>\s*ec\.resource\.script\([^()]*\)$/.test(used.code)) continue
        helper(judge(file, used), `its file's ${name}`)
    }
    // another module's function, judged in its file
    function taken(value) {
        if (Object.values(library).includes(value)) return
        const {name, location} = owners.get(value)
        const owner = fileOf(moduleFile(location))
        const theirs = owner.defs.filter(each => each.name === name && each.depth === 0).pop()
        helper(theirs ? judge(owner, theirs) : null, `${name} of ${path.basename(location)}`)
    }
    function helper(verdict, name) {
        const result = verdict?.beside || verdict?.result
        if (result === "near") differ(`calls ${name}, a near copy`, "a near copy", name)
        else if (result !== "equal") differ(`calls ${name}, not a proved copy`)
    }
    const result = !differences.length ? "equal" : differences.every(({rule}) => rule) ? "near" : "stays"
    return {candidate, result, differences, authorization, asks}
}

// what differs: of a near copy each rule with its inputs, of another the first differences no rule covers
function described({differences}, result) {
    if (result === "near") {
        const inputs = {}
        for (const {rule, input} of differences) (inputs[rule] ??= new Set()).add(input)
        return Object.entries(inputs)
            .map(([rule, names]) => {
                const all = [...names]
                return `${rule}: ${all.slice(0, 5).join(" ")}${all.length > 5 ? ` and ${all.length - 5} more` : ""}`
            })
            .join("; ")
    }
    const open = differences.filter(({rule}) => !rule).map(({text}) => text)
    return open.length ? `${open.length} differ; ` + open.slice(0, 2).join(" ‖ ") : ""
}

const baseline = new Set((fs.existsSync(BASELINE) ? fs.readFileSync(BASELINE, "utf8") : "").split("\n"))
// a component of a set kept in a repository of its own, else the framework's
const repositoryOf = site => {
    const [set, component] = site.split(path.sep)
    return fs.existsSync(path.join(ROOT, set, component, ".git")) ? component : "mr-moqui"
}
const rows = []
for (const full of files) {
    if (libraryFiles.includes(path.resolve(full))) continue
    const file = fileOf(full)
    if (!file) continue
    for (const def of file.defs) {
        if (!Object.hasOwn(CANDIDATES, def.name) || def.kind === "take") continue
        // another module's function under a name of its own: it goes with that one
        if (def.kind === "value" && /^(\w+(\(\))?|ec\.resource\.script\([^()]*\))\.\w+$/.test(def.code)) continue
        const verdict = judge(file, def)
        if (
            verdict.result === "not run" &&
            def.kind !== "function" &&
            !/^(async\s+)?(function\b|[A-Za-z_$][\w$]*\s*=>|\([^()]*\)\s*=>)/.test(def.code)
        )
            continue
        rows.push([
            repositoryOf(def.file),
            def.file,
            def.name,
            def.line,
            verdict.result,
            verdict.candidate,
            verdict.detail.replace(/[\t\n]/g, " "),
            baseline.has(def.file + " " + def.name) ? "yes" : ""
        ])
    }
}

const header = ["repository", "file", "name", "line", "class", "library", "differs", "baseline"]
const table = [header, ...rows].map(row => row.join("\t")).join("\n") + "\n"
if (OUT) fs.writeFileSync(OUT, table)
else process.stdout.write(table)

// the counts of each name, the commonest first
const classes = ["equal", "near", "keeps-authorization", "stays", "not run"]
const counts = {}
for (const row of rows) for (const name of [row[2], "all"]) (counts[name] ??= classes.map(() => 0))[classes.indexOf(row[4])]++
const sum = name => counts[name].reduce((total, count) => total + count, 0)
console.error(
    `${files.length} files read; ${rows.length} copies, ${rows.filter(row => row[7]).length} of them in the lint's baseline`
)
console.error("name".padEnd(18), ...classes.map(name => name.padStart(name.length + 2)))
for (const name of Object.keys(counts).sort((a, b) => sum(b) - sum(a)))
    console.error(name.padEnd(18), ...classes.map((each, index) => String(counts[name][index]).padStart(each.length + 2)))
