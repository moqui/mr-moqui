// The mount of a screen that another app shows under its own root (docs/ui/Qvt-Client.md, "Parts and words of a mounted
// screen"). An app that mounts screens of basic-comms or of another component, and shows less of them or says it in other
// words, has its root set a map in its always-actions, so that the screens' transitions read it too:
//
//     mountPolicy = {hide: ["contactDirectory", ...], words: {WeInPlanning: "To do", ...}}
//
//     hide   the parts of its mounted screens that the app leaves out. A screen names its parts where it asks for them
//     words  the app's own words, English as every text of a screen is, by the key the screen asks for: for a status its
//            statusId. They are shown in the user's language
//
// Every other root that mounts a screen which reads the map sets it to null, so a request parameter never supplies one.
// The map is data only, never authority: it hides and renames, and never shows a person what the screen would not. A
// hidden part's service still decides by itself.
//
// state() answers {mounted, hide, words} for a screen's actions and the setup data of a .qvue: hide is {part: true}, words
// {key: text}, both empty with no policy, so that a condition reads as !mount.hide.contactDirectory. word(key, own) is the
// mount's word for the key, else own, and named(rows, keyName, textName) the rows with textName said in the mount's word for the
// key each has in keyName, for a list that a service answers. This module is the one reader of the map.

// A value that is not a map (a request parameter under a root that set none) is no policy.
const mapIn = value => (value !== null && typeof value === "object" && !Array.isArray(value) ? value : {})
const textIn = value => (typeof value === "string" && value.trim() !== "" ? value : null)

function policy() {
    const value = ec.context.get("mountPolicy")
    return value !== null && typeof value === "object" ? value : null
}

function state() {
    const given = policy()
    const hide = {}
    for (const part of Array.from(mapIn(given).hide || [])) if (textIn(part)) hide[part] = true
    const words = {}
    for (const [key, text] of Object.entries(mapIn(mapIn(given).words))) if (textIn(text)) words[key] = ec.l10n.localize(text)
    return {mounted: given !== null, hide, words}
}

function word(key, own) {
    const {words} = state()
    return Object.hasOwn(words, key) ? words[key] : own
}

function named(rows, keyName, textName) {
    const {words} = state()
    return Object.keys(words).length === 0
        ? rows
        : Array.from(rows || [], row => (Object.hasOwn(words, row[keyName]) ? {...row, [textName]: words[row[keyName]]} : row))
}

;({state, word, named})
