// The framework's refusals, as errors to throw: each is marked (ec.message.errorMark), so a web answer with one is a 4xx
// a client does not try again, never the 500 of a fault (docs/dev/JS-Core-API.md, ec.message; Big-Reviews1 2.5). A text
// "CODE: message" keeps its code in error.reason too, which a caller that sorts refusals by code reads (Readiness.js).
// `moqui lint --scripts` reports a new Error("PERMISSION_DENIED...") thrown without the mark.
const reasonOf = text => /^([A-Z][A-Z0-9_]+): /.exec(text)?.[1] ?? null
function marked(errorClass, text) {
    const reason = reasonOf(String(text))
    return Object.assign(new Error(String(text)), ec.message.errorMark(errorClass), reason ? {reason} : {})
}
// A caller without the right: a 403 (`throw denied("PERMISSION_DENIED: ADMIN_OVERVIEW_VIEW is required")`).
const denied = text => marked("unauthorized", text)
// Anything else refused (a key no registration has, a request that cannot be done): a 400.
const refused = text => marked("refusal", text)
;({denied, refused})
