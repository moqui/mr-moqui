// What the example mod (mod/example-yard) does in the page over the town of mr-three. It gets its `api`, which is all that it has of the engine, and imports
// nothing of it (docs/Mods.md of mr-three has each member). All that it puts in is taken out again when the mod goes, so it cleans up nothing itself.
//
// This file is public, as every file below a static mount, and it runs with the rights of whoever has the mod on: it has no secret in it, and what comes from
// somebody else's page (net.on) is a text to show and never markup.

const HOUSE = "exampleyard",
    SOURCE = "exampleyard.hud.open"
/** What one can call to the others in the yard: the number is sent, so that each reads it in their own language, and nobody can send a text of theirs. */
const CHEERS = ["Well sawn!", "Mind your fingers", "Tea is ready"]

/** A stack of planks. level is 0 to 3, by how many are usual: with 0 there is the tidy empty place, here the two trestles alone. */
function planks(mesh, {level}) {
    for (const x of [-0.45, 0.45]) mesh.box(x, 0, 0, 0.08, 0.12, 0.5, ["oakDark", 4])
    for (let row = 0; row < level * 2; row++)
        for (const z of [-0.15, 0.15])
            mesh.box(row % 2 ? 0.04 : -0.03, 0.12 + row * 0.07, z, 1.2, 0.06, 0.26, ["straw", 4.4 + (row % 3) / 2])
}

/** Who stands on the table: a folding rule, half opened. `still` would stand while `moving` sways; it has none. */
const foldingRule = ({build}) => ({
    still: null,
    moving: build.mesh(mesh => {
        mesh.box(0, 0, 0, 0.34, 0.05, 0.2, ["oakDark", 4])
        mesh.beam([-0.02, 0.04, 0], [0.12, 0.5, 0], 0.1, 0.05, ["straw", 6], {up: [0, 0, 1]})
        mesh.beam([0.12, 0.48, 0.03], [-0.08, 0.95, 0.03], 0.1, 0.05, ["straw", 5.4], {up: [0, 0, 1]})
        for (const [x, y] of [[0.12, 0.49], [-0.08, 0.93]]) mesh.box(x, y - 0.035, 0.035, 0.07, 0.07, 0.09, ["brass", 6]) // prettier-ignore
        for (const x of [-0.03, 0.05]) mesh.box(x, 0.72, 0.065, 0.03, 0.04, 0.02, ["ink", 1])
    })
})

/** The part under the small map, which is there in the street and in the rooms. It is a component of Vue, which the page has; `state` is what the functions below change. */
const cardOf = (state, {cheer, open}) => ({
    render() {
        const {h, resolveComponent} = window.Vue,
            t = window.moqui.t,
            button = (label, run) => h(resolveComponent("q-btn"), {flat: true, dense: true, noCaps: true, label, onClick: run})
        return h("div", {class: "column items-start q-pa-xs"}, [
            h("div", t("Open examples: {count}", {count: state.count ?? "–"})),
            button(t("Show them"), open),
            // only who is in the yard hears it, so only there is it offered
            ...(state.isHere
                ? [h("div", t("Call to who is here:")), ...CHEERS.map((text, index) => button(t(text), () => cheer(index)))]
                : [])
        ])
    }
})

export default async function start(api) {
    const state = window.Vue.reactive({count: null, isHere: false}),
        t = window.moqui.t

    // the look that the layout calls "example-yard.planks", and the character "example-yard.rule"
    api.decor.define("planks", {kind: "stack", size: [1.4, 0.7, 0.6], draw: planks})
    api.build.define("cast", "rule", () => foldingRule(api))

    // what a figure does as its person cheers: as a wave, a little longer
    api.figure.emote("cheer", {seconds: 2.5, like: "wave"})
    api.net.on("cheer", ({data, name}) => {
        // from another page: anything may be in it
        const text = CHEERS[data]
        if (text) api.toast(`${name || t("Somebody")}: ${t(text)}`)
    })

    const read = async () => {
        const answer = await api.source(SOURCE),
            [reading] = answer?.readings || []
        state.count = reading && ["ok", "zero"].includes(reading.state) ? reading.value : null
    }
    api.on("space.enter", ({space}) => {
        state.isHere = space === HOUSE
        return read()
    })
    // back from a page, where one of them may have been completed. An answer is kept for some seconds, so a very quick return may still have the old one
    api.on("route", ({isTown}) => isTown && read())
    api.hud.slot(
        "map",
        cardOf(state, {
            cheer: index => api.net.send("cheer", index) || api.toast(t("Nobody hears you: choose first who may see you")),
            open: () => api.open("exampleYard/Work", {isOpen: "Y"})
        })
    )
}
