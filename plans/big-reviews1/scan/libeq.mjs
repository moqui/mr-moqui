// The equality harness of the script library sweep (Big-Reviews1 5.2): finds each local definition of a ScriptLib function
// (by its name or an alias) in the server scripts of the components, runs it and the library's function of the same
// meaning over the same inputs, and writes per site whether they answer the same.
//
//     node plans/big-reviews1/scan/libeq.mjs [out.tsv]      (from the repository root; plans/big-reviews1/scriptlib-copies.tsv)
//
// It reads `.js` files under a `service/` directory and the `<script>` bodies of `.xml` files, leaving out `test/`,
// `target/`, `node_modules/` and `libs/` (as `moqui lint --scripts` does for its script-lib-copy rule). A copy runs with the
// names it uses bound to its own file's definitions (the nearest one before it), modules it loads read from their files, and
// a stub `ec` that records what is asked of it: an entity find as its entity, conditions, authorization and cache; a service
// call as its name, parameters and authorization; side effects (a log line, an error frame) in order. Times are read in a
// session zone of Asia/Kolkata while JavaScript's own zone is America/Chicago, so a copy that parses local text itself
// differs; text it does not read itself goes to a model of ec.user.timestampMillis (epoch text, yyyy-MM-dd, and ISO-8601
// with or without an offset). Each input runs in four worlds: a find's row is there, is not, or has every field empty, and
// a call leaves errors or does not.
//
// When in doubt, a copy differs. "equal" means: it declares no more parameters than the library's function (every
// parameter of which some input passes); every answer, side effect and thrown error was the same in every world; and what
// it reads from outside itself is ec, the decimal globals, a constant, the library, or a helper of its file proved equal
// itself (another module, or any other helper, makes it differ). Such a copy can go, imported under its own name
// (`const {textOrNull: text} = lib`). "differs" lists the first reasons, for reading by hand; "never swap" marks a read
// or call that keeps authorization where the library's turns it off, and a denied that throws itself (EntityLib's).
process.env.TZ = "America/Chicago"
import fs from "fs"
import path from "path"

const ROOT = "runtime/components"
const OUT = process.argv[2] || "plans/big-reviews1/scriptlib-copies.tsv"
const LIBRARY = "component://framework/service/org/moqui/ScriptLib.js"
const SESSION_ZONE = "Asia/Kolkata"
const SESSION_OFFSET = 330 * 60000
const NOW = 1709647629000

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
    find: ["find"],
    one: ["one"],
    oneWith: ["oneWith"],
    rows: ["rows"],
    rowsIn: ["rowsIn"],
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
    call: ["call"],
    probe: ["probe"],
    json: ["json"]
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
    constructor(entity) {
        this.entity = String(entity)
        this.conditions = {}
        this.authz = true
        this.cache = null
        this.other = []
    }
    condition(field, operator, value) {
        if (field != null && typeof field === "object" && !(field instanceof Find)) {
            for (const [name, item] of Object.entries(field)) this.conditions[name] = shown(item)
        } else if (arguments.length === 2) this.conditions[field] = shown(operator)
        else if (arguments.length >= 3) this.conditions[field] = operator + ":" + shown(value)
        else this.other.push("condition(" + shown(field) + ")")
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
        const conditions = Object.keys(this.conditions)
            .sort()
            .map(name => name + "=" + this.conditions[name])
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
for (const name of ["orderBy", "selectField", "selectFields", "limit", "offset", "forUpdate", "distinct", "ignoreCase", "having"])
    Find.prototype[name] = function (...args) {
        this.other.push("." + name + "(" + args.map(shown).join(",") + ")")
        return this
    }
class Service {
    constructor() {
        this.parts = {}
        this.authz = true
    }
    name(name) {
        this.parts.name = String(name)
        return this
    }
    parameters(parameters) {
        this.parts.parameters = shown(parameters)
        return this
    }
    parameter(name, value) {
        this.parts["parameter " + name] = shown(value)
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
        const sig = `service(${Object.entries(this.parts)
            .map(([key, value]) => key + "=" + value)
            .join(",")})${this.authz ? "" : "[authz off]"}`
        effect(sig)
        return {out: sig}
    }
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
    for (let at = 0; at < pattern2.length; ) {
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
                script: location => {
                    // a copy that loads a module calls more than the library's own calls
                    accessed?.push({name: "ec.resource.script", def: null})
                    return loadModule(String(location))
                }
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
function run(fn, args) {
    effects = []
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
    unique: {mixed: [[null, "", "a", "b", "a", 0, 0, undefined]], one: [["x"]], none: [[]], null: [null]},
    nowMillis: {now: []},
    find: {map: ["app.Thing", {thingId: "T1"}], none: ["app.Thing"]},
    one: {map: ["app.Thing", {thingId: "T1"}]},
    rows: {map: ["app.Thing", {typeId: "X"}], none: ["app.Thing"]},
    rowsIn: {
        two: ["app.Thing", "thingId", ["T1", "T2"]],
        repeated: ["app.Thing", "thingId", ["T1", "T2", "T1", "T3"]],
        conditions: ["app.Thing", "thingId", ["T1", "T2", "T3"], {typeId: "X"}],
        none: ["app.Thing", "thingId", []]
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
        badRow: [{fromDate: "xyz"}],
        badDate: [{fromDate: null}, "xyz"]
    },
    rowInEffect: {
        latest: [effective],
        none: [[effective[2], effective[3]]],
        ranked: [effective, at(0), row => (row.id === "b" ? 1 : 0)],
        atDate: [effective, at(2000), () => 0]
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
    call: {params: ["app.Svc.do#Thing", {a: 1}], none: ["app.Svc.do#Thing"]},
    probe: {params: ["app.Svc.do#Thing", {a: 1}]},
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
    json: "json"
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
            else if (text[index] === "[") (inClass = true), index++
            else if (text[index] === "]") (inClass = false), index++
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
// the index of the closer `close` at depth 0 from `at`
function scanTo(text, at, close) {
    let depth = 0
    let previous = ""
    for (let index = at; index < text.length; ) {
        const skipped = skipToken(text, index, regexAfter(previous.trimEnd()))
        if (skipped >= 0) {
            index = skipped
            previous += "x"
            continue
        }
        const char = text[index]
        if (char === close && depth === 0) return index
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
    for (let index = at; index < text.length; ) {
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
    for (let index = from; index < at; ) {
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
    for (let index = 0; index < source.length; ) {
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
                if (match[3])
                    found.push({file, line, depth, name: match[3], kind: "value", code, offset: part.start + at, ...place(at)})
                else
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
    return found
}

// ----- evaluation: a definition with the names it uses bound to its file's definitions -----
const memo = new Map()
const evaluating = new Set()
// the names a copy's runs read from outside it, each with the definition it was (none for a host name or a free one)
let accessed = null
function resolve(file, name, from) {
    if (name in HOST) {
        accessed?.push({name, def: null})
        return HOST[name]
    }
    // the same script's definitions whose block holds the user, the innermost block first, then the nearest before it
    const defs = file.defs.filter(
        def => def.name === name && def.part === from.part && def.scope[0] <= from.at && from.at <= def.scope[1]
    )
    if (!defs.length) {
        accessed?.push({name, def: null})
        return recorder("free:" + name)
    }
    const inner = Math.max(...defs.map(def => def.scope[0]))
    const scoped = defs.filter(def => def.scope[0] === inner)
    const before = scoped.filter(def => def.at < from.at)
    const def = before.length ? before[before.length - 1] : scoped[0]
    accessed?.push({name, def})
    return evaluate(file, def)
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
    // on which copy of the file is judged first)
    const reading = accessed
    accessed = null
    let value
    try {
        const scope = scopeOf(file, def)
        const code = def.kind === "function" ? "(" + def.code + ")" : "(" + def.code + "\n)"
        const made = new Function("__scope", "with (__scope) { return " + code + " }")(scope)
        value = def.kind === "take" ? made?.[def.key] : made
    } catch (error) {
        value = recorder("unevaluated:" + def.name)
    }
    accessed = reading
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
function loadModule(location) {
    if (modules.has(location)) return modules.get(location)
    const match = /^component:\/\/([^/]+)\/(.+)$/.exec(location)
    const dir = match && componentDirs().get(match[1])
    let value = recorder("module:" + location)
    modules.set(location, value)
    if (dir && fs.existsSync(path.join(dir, match[2]))) {
        const text = fs.readFileSync(path.join(dir, match[2]), "utf8")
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
    for (let at = 0; at < list.length; ) {
        const end = expressionEnd(list, at)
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

// The verdict on a definition: equal to a library function (every input in every world answers the same, it declares no
// more parameters, and what it reads from outside is a host name the library uses, a constant, or a copy proved equal
// itself), or the reasons it differs. When in doubt, it differs.
const verdicts = new Map()
function judge(file, def) {
    const key = def.file + "@" + def.offset + ":" + def.name
    if (verdicts.has(key)) return verdicts.get(key)
    verdicts.set(key, {result: "differs", candidate: null, detail: "depends on itself"})
    const candidates = Object.hasOwn(CANDIDATES, def.name) ? CANDIDATES[def.name] : null
    const local = evaluate(file, def)
    let verdict
    if (!candidates || def.kind === "take") verdict = {result: "differs", candidate: null, detail: "not a library function"}
    else if (typeof local !== "function" || local.__trace) verdict = {result: "unparsed", candidate: candidates[0], detail: ""}
    else {
        let best = null
        const declared = parameterCount(def.code)
        for (const candidate of candidates) {
            const differences = []
            const notes = new Set()
            if (declared < 0 || declared > libraryParameters[candidate])
                differences.push(
                    `takes ${declared < 0 ? "unread" : declared} parameters, the library's ${libraryParameters[candidate]}`
                )
            const saved = accessed
            accessed = []
            for (const each of WORLDS) {
                world = each
                for (const [input, args] of Object.entries(INPUTS[INPUT_OF[candidate] || "single"])) {
                    const mine = run(local, args)
                    const theirs = run(library[candidate], args)
                    if (mine === theirs) continue
                    differences.push(`${input} (${each.name}): ${mine.slice(0, 80)} ≠ ${theirs.slice(0, 80)}`)
                    if (/(find|service)\(/.test(mine) && !/authz off/.test(mine) && /authz off/.test(theirs))
                        notes.add("keeps authorization: never swap")
                    if (candidate === "denied" && mine.startsWith("THROW") && !theirs.startsWith("THROW"))
                        notes.add("throws where the library's gives the error to throw (EntityLib style): never swap")
                }
            }
            world = WORLDS[0]
            const reads = accessed
            accessed = saved
            for (const {name, def: used} of reads) {
                if (!used) {
                    if (!ALLOWED_HOST.has(name)) differences.push(`reads ${name}, which the library does not`)
                    continue
                }
                if (used === def) continue
                const value = evaluate(file, used)
                if (value === null || ["string", "number", "boolean", "undefined"].includes(typeof value)) continue
                // the library itself, or one of its functions (after the sweep has swapped a file's helper)
                if (value === library || Object.values(library).includes(value)) continue
                const dependency = judge(file, used)
                if (dependency.result !== "equal") differences.push(`calls its file's ${name}, not a proved copy`)
            }
            const unique = [...new Set(differences)]
            if (!best || unique.length < best.differences.length) best = {candidate, differences: unique, notes: [...notes]}
            if (!unique.length) break
        }
        if (!best.differences.length)
            verdict = {
                result: "equal",
                candidate: best.candidate,
                alias: best.candidate === def.name ? `{${def.name}}` : `{${best.candidate}: ${def.name}}`
            }
        else {
            const detail = best.notes
                .concat(`${best.differences.length} differ; ` + best.differences.slice(0, 2).join(" ‖ "))
                .join("; ")
            verdict = {result: "differs", candidate: best.candidate, detail: detail.replace(/[\t\n]/g, " ")}
        }
    }
    verdicts.set(key, verdict)
    return verdict
}

const rows = []
for (const full of files) {
    if (libraryFiles.includes(path.resolve(full))) continue
    const text = fs.readFileSync(full, "utf8")
    const xml = full.endsWith(".xml")
    if (xml && !text.includes("<script")) continue
    const site = path.relative(ROOT, full)
    const file = {defs: definitions(site, text, xml)}
    for (const def of file.defs) {
        const candidates = Object.hasOwn(CANDIDATES, def.name) ? CANDIDATES[def.name] : null
        if (!candidates || def.kind === "take") continue
        const where = `${site}:${def.line}`
        const scope = def.depth === 0 ? "top" : "nested"
        const verdict = judge(file, def)
        if (verdict.result === "unparsed") {
            if (def.kind === "function" || /^(async\s+)?(function\b|[A-Za-z_$][\w$]*\s*=>|\([^()]*\)\s*=>)/.test(def.code))
                rows.push(["unparsed", where, def.name, candidates[0], "", scope, ""])
            continue
        }
        rows.push([verdict.result, where, def.name, verdict.candidate, verdict.alias || "", scope, verdict.detail || ""])
    }
}

const counts = {}
for (const [result, , name] of rows) {
    counts[name] = counts[name] || {equal: 0, differs: 0, unparsed: 0}
    counts[name][result]++
}
const total = {equal: 0, differs: 0, unparsed: 0}
for (const row of rows) total[row[0]]++
const header = [
    "# The local copies of ScriptLib functions and whether each answers as the library's (Big-Reviews1 5.2).",
    "# Written by plans/big-reviews1/scan/libeq.mjs; run it again on the tree the sweep starts from.",
    `# ${files.length} files read; ${rows.length} copies: ${total.equal} equal, ${total.differs} differ, ${total.unparsed} not run.`,
    "# equal: the copy can go, imported as `const <import> = lib` (its file's other names unchanged). differs: read by hand.",
    "# scope: top (the file's or script's top level) or nested (inside a function: the import goes there or at the top).",
    "# A copy that calls its file's helper or another module differs; once the sweep swaps that helper for the library's,",
    "# a run on the new tree can prove it.",
    "result\tsite\tlocal\tlibrary\timport\tscope\tdetail"
]
fs.writeFileSync(OUT, header.concat(rows.map(row => row.join("\t"))).join("\n") + "\n")
console.log(header[2].slice(2))
for (const name of Object.keys(counts).sort(
    (a, b) => counts[b].equal + counts[b].differs - (counts[a].equal + counts[a].differs)
))
    console.log(
        name.padEnd(18),
        "equal",
        String(counts[name].equal).padStart(4),
        " differs",
        String(counts[name].differs).padStart(4),
        " not run",
        counts[name].unparsed
    )
