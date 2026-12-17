// The panels of a dashboard and where they stand (ReportServices.change#DashboardPanels): panels added, copied, taken out
// and placed in a definition's body, whose layout is an auto grid (a list, shown as wide as fits), a grid (x, y, w and h of
// 24 columns), or rows or tabs of these. Pure: it reads and saves nothing.
const {refused} = ec.resource.script("component://framework/service/org/moqui/Refusals.js")
const COLUMNS = 24
const MAX_PANELS = 100
const given = value => value !== null && value !== undefined && value !== ""
const quoted = text => JSON.stringify(String(text ?? "").replace(/\s+/g, " ").slice(0, 60))
// whether two values are the same, whatever the order of a map's names
const sorted = value => Array.isArray(value) ? value.map(sorted) : value && typeof value === "object" ? Object.fromEntries(Object.keys(value).sort().map(name => [name, sorted(value[name])])) : value
const same = (a, b) => JSON.stringify(sorted(a ?? null)) === JSON.stringify(sorted(b ?? null))
const copyOf = value => JSON.parse(JSON.stringify(value))

const itemsOf = node => {
    if (Array.isArray(node.items)) return node.items
    if (Array.isArray(node.children)) return node.children
    return (node.items = [])
}
const idOf = item => typeof item === "string" ? item : item?.panelId
// what a row's or a tab's item holds: its layout, or the item itself with items of its own
const inner = item => item && typeof item === "object" && !item.panelId ? item.layout || (item.items || item.children ? item : null) : null
// Each list that holds panels, in reading order: {node, section (the titles of the rows and tabs it is in), items}.
function lists(layout, section = []) {
    const items = itemsOf(layout), within = items.filter(inner)
    // rows and tabs hold rows and tabs, and a panel may stand as one of them
    const own = !["rows", "tabs"].includes(layout.type) || items.some(idOf) ? [{node: layout, section, items}] : []
    return [...own, ...within.flatMap(item => lists(inner(item), item.title ? [...section, String(item.title)] : section))]
}
// A panel's place: the list it is in and its position there.
function find(layout, id) {
    for (const list of lists(layout)) {
        const at = list.items.findIndex(item => idOf(item) === id)
        if (at >= 0) return {...list, at}
    }
    return null
}
// A dashboard with no layout shows its panels in an auto grid.
function layoutOf(body) {
    if (!body.layout || typeof body.layout !== "object") body.layout = {type: "autoGrid", items: Object.keys(body.panels).map(panelId => ({panelId}))}
    return body.layout
}
const number = (value, name, least, most) => {
    const n = Number(value)
    if (!Number.isInteger(n) || n < least || n > most) throw refused(`${name} is a whole number from ${least} to ${most}`)
    return n
}
const box = item => ({x: Number(item.x) || 0, y: Number(item.y) || 0, w: Number(item.w) || 12, h: Number(item.h) || 1})
const meets = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
// Whatever stands where `item` was put goes below it, and what is then in the way of that too.
function clear(items, item) {
    const settled = [box(item)]
    const others = items.filter(other => other !== item && idOf(other) && typeof other === "object").sort((a, b) => box(a).y - box(b).y)
    for (const other of others) {
        const at = box(other)
        for (let hit = settled.find(one => meets(one, at)); hit; hit = settled.find(one => meets(one, at))) at.y = hit.y + hit.h
        if (at.y !== box(other).y) other.y = at.y
        settled.push(at)
    }
}

// Put the panel `id` where `to` says: beside another (before, after), in a row or tab (section, its title), at x and y of a
// grid with the width w and height h; else at the end of the list it is in, or of the last one.
function put(body, id, to, old) {
    const layout = layoutOf(body)
    const beside = given(to.before) ? to.before : to.after
    let list = null, at = null
    if (given(beside)) {
        if (beside === id) throw refused(`${quoted(id)} cannot stand beside itself`)
        const found = find(layout, String(beside))
        if (!found) throw refused(`There is no panel ${quoted(beside)} in the layout to place it beside`)
        list = found
        at = found.at + (given(to.before) ? 0 : 1)
    } else if (given(to.section)) {
        const all = lists(layout)
        list = all.find(one => one.section.some(title => title.toLowerCase() === String(to.section).toLowerCase()))
        if (!list) throw refused(`There is no row or tab ${quoted(to.section)}; there ${all.some(one => one.section.length) ? "are " + [...new Set(all.flatMap(one => one.section))].map(quoted).join(", ") : "are none"}`)
    } else if (old) {
        list = old
        if (list.node.type !== "grid") at = old.at
    } else {
        const all = lists(layout)
        list = all[all.length - 1]
    }
    // rows or tabs with nothing in them
    if (!list) {
        const items = [], title = layout.type === "tabs" ? "Tab" : "Row"
        itemsOf(layout).push({title, layout: {type: "autoGrid", items}})
        list = {node: layout, section: [title], items}
    }
    const grid = list.node.type === "grid", places = ["x", "y", "w", "h"].filter(key => given(to[key]))
    if (!grid && places.length) throw refused(`${places.join(", ")} are places in a grid, and these panels are in a list: say before or after which panel it goes`)
    const item = {...(old && typeof old.item === "object" ? old.item : {}), panelId: id}
    if (!grid) for (const key of ["x", "y", "w", "h"]) delete item[key]
    list.items.splice(at ?? list.items.length, 0, item)
    if (!grid) return
    const size = old && typeof old.item === "object" && old.item.w ? box(old.item) : {w: 12, h: 1}
    item.w = given(to.w) ? number(to.w, "w", 1, COLUMNS) : size.w
    item.h = given(to.h) ? number(to.h, "h", 1, 20) : size.h
    if (given(to.x) || given(to.y) || !given(beside)) {
        const bottom = Math.max(0, ...list.items.filter(other => other !== item && idOf(other)).map(other => box(other).y + box(other).h))
        const stays = old && old.node === list.node && typeof old.item === "object"
        item.x = given(to.x) ? number(to.x, "x", 0, COLUMNS - 1) : stays ? box(old.item).x : 0
        item.y = given(to.y) ? number(to.y, "y", 0, 1000) : stays ? box(old.item).y : bottom
    } else {
        const other = box(list.items.find(one => idOf(one) === String(beside)))
        const room = other.x + other.w + item.w <= COLUMNS
        if (given(to.before)) { item.x = other.x; item.y = other.y }
        else { item.x = room ? other.x + other.w : other.x; item.y = room ? other.y : other.y + other.h }
    }
    if (item.x + item.w > COLUMNS) throw refused(`A grid has ${COLUMNS} columns: x ${item.x} and w ${item.w} go past them`)
    clear(list.items, item)
}
// Take the panel out of every list, and answer where it stood.
function take(body, id) {
    const layout = layoutOf(body), found = find(layout, id)
    const old = found && {node: found.node, section: found.section, items: found.items, at: found.at, item: found.items[found.at]}
    for (const list of lists(layout)) for (let at = list.items.length - 1; at >= 0; at--) if (idOf(list.items[at]) === id) list.items.splice(at, 1)
    return old
}

const VALID_ID = /^[A-Za-z0-9_.:-]{1,80}$/
function newId(panels, wanted) {
    const base = String(wanted || "panel").toLowerCase().replace(/[^a-z0-9_.:-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 60) || "panel"
    let id = base
    for (let n = 2; panels[id]; n++) id = `${base}-${n}`
    return id
}
// The body after `changes`, and the panels each is of: {body, done: [{do, id, of}]}. A change is a map of do and
//   add:    panel (as a definition holds one), id (one is made of its title without it) and a place;
//   copy:   id, the panel copied, newId, and a place (after the original without one);
//   remove: id;
//   place:  id and a place.
function change(from, changes) {
    const body = copyOf(from || {})
    if (!body.panels || typeof body.panels !== "object" || Array.isArray(body.panels)) body.panels = {}
    layoutOf(body)
    const done = []
    const panelOf = (id, what) => {
        if (!given(id) || !Object.hasOwn(body.panels, String(id))) throw refused(`${what}: the dashboard has no panel ${quoted(id)}`)
        return String(id)
    }
    const free = (id, what) => {
        if (!VALID_ID.test(id)) throw refused(`${what}: a panel's id has letters, digits, _ . : and -, at most 80`)
        if (Object.hasOwn(body.panels, id)) throw refused(`${what}: there is a panel ${quoted(id)} already`)
        if (Object.keys(body.panels).length >= MAX_PANELS) throw refused(`A dashboard has at most ${MAX_PANELS} panels`)
        return id
    }
    Array.from(changes || []).forEach((one, i) => {
        const what = `change ${i + 1}`
        if (one.do === "add") {
            if (!one.panel || typeof one.panel !== "object") throw refused(`${what}: panel is the panel to add`)
            const id = free(given(one.id) ? String(one.id) : newId(body.panels, one.panel.title || one.panel.panelRef), what)
            body.panels[id] = copyOf(one.panel)
            put(body, id, one, null)
            done.push({do: "add", id})
        } else if (one.do === "copy") {
            const of = panelOf(one.id, what)
            let id = given(one.newId) ? String(one.newId) : `${of.slice(0, 70)}-copy`
            if (!given(one.newId)) while (Object.hasOwn(body.panels, id)) id += "-copy"
            free(id, what)
            body.panels[id] = copyOf(body.panels[of])
            if (body.panels[id].title) body.panels[id].title += " (copy)"
            const placed = ["before", "after", "section", "x", "y"].some(key => given(one[key])), stands = find(layoutOf(body), of)
            if (placed || !stands) put(body, id, one, null)
            else if (stands.node.type === "grid") {
                // below everything, as wide as the original
                const item = {...(typeof stands.items[stands.at] === "object" ? stands.items[stands.at] : {}), panelId: id}
                item.y = Math.max(0, ...stands.items.filter(idOf).map(other => box(other).y + box(other).h))
                stands.items.splice(stands.at + 1, 0, item)
            } else {
                const item = stands.items[stands.at]
                stands.items.splice(stands.at + 1, 0, typeof item === "string" ? id : {...item, panelId: id, ...(given(item.title) ? {title: `${item.title} (copy)`} : {})})
            }
            done.push({do: "copy", id, of})
        } else if (one.do === "remove") {
            const id = panelOf(one.id, what)
            delete body.panels[id]
            take(body, id)
            done.push({do: "remove", id})
        } else if (one.do === "place") {
            const id = panelOf(one.id, what)
            if (!["before", "after", "section", "x", "y", "w", "h"].some(key => given(one[key]))) throw refused(`${what}: say where: before or after a panel, in a section, or x, y, w and h of a grid`)
            put(body, id, one, take(body, id))
            done.push({do: "place", id})
        } else throw refused(`${what}: do is add, copy, remove or place`)
    })
    if (!done.length) throw refused("Nothing to change: give changes")
    return {body, done}
}

// Where each panel stands, in words: its row or tab, and its place in a grid or its number in a list.
function places(body) {
    const out = {}
    if (!body.panels || !body.layout) return out
    for (const {node, section, items} of lists(body.layout)) items.forEach((item, at) => {
        const id = idOf(item)
        if (!id || out[id]) return
        const b = box(item)
        out[id] = [...section.map(title => `in ${quoted(title)}`), node.type === "grid" ? `x ${b.x} y ${b.y} w ${b.w} h ${b.h}` : `number ${at + 1}`].join(", ")
    })
    return out
}

// The body `now` with the change that made `after` of `before` set back, but for what was changed since: {body, left (the ids
// of panels left as they are), moved (whether places are left)}.
function setBack(now, before, after) {
    const body = copyOf(now), was = before.panels || {}, made = after.panels || {}, left = []
    if (!body.panels) body.panels = {}
    const layoutStands = same(now.layout, after.layout)
    for (const id of Object.keys(made)) if (!Object.hasOwn(was, id) && Object.hasOwn(body.panels, id)) {
        if (same(body.panels[id], made[id])) { delete body.panels[id]; if (!layoutStands) take(body, id) } else left.push(id)
    }
    const back = Object.keys(was).filter(id => !Object.hasOwn(made, id))
    for (const id of back) if (!Object.hasOwn(body.panels, id)) body.panels[id] = was[id]; else left.push(id)
    let moved = false
    if (layoutStands && !left.length) {
        if (before.layout) body.layout = before.layout; else delete body.layout
    } else {
        for (const id of back) if (!left.includes(id) && !find(layoutOf(body), id)) {
            const stood = find(before.layout || {items: []}, id)
            const list = stood && lists(layoutOf(body)).find(one => same(one.section, stood.section) && one.node.type === stood.node.type)
            if (list) list.items.splice(Math.min(stood.at, list.items.length), 0, stood.items[stood.at]); else put(body, id, {}, null)
        }
        const stood = places(before), stand = places(after), standNow = places(now)
        moved = Object.keys(stand).some(id => given(stood[id]) && stood[id] !== stand[id] && standNow[id] !== stood[id])
    }
    return {body, left, moved}
}

;({change, places, setBack, same})
