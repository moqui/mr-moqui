/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The shapes a tool draws on a whiteboard, made on the server (WikiBoardDraw.js): whole elements with each text inside its
// shape and each arrow bound at both ends, a flow laid out with nothing on anything else, and a call taken back but for
// what someone changed since. BoardTextWidths.spec.js (client) holds the measure of a text to the browser's.
spec({database: false})
const {board} = ec.resource.script("component://framework/service/org/moqui/resource/WikiBoardDraw.js")
const empty = {type: "excalidraw", elements: []}
// the scene after a tool's elements are written, as the board renders it: a tombstone of each that is deleted
const write = (scene, elements) => {
    const all = new Map(scene.elements.map(e => [e.id, e]))
    for (const e of elements) all.set(e.id, e)
    const deleted = [...(scene.deleted || []).filter(e => !all.has(e.id)), ...[...all.values()].filter(e => e.isDeleted).map(({id, type}) => ({id, type}))]
    return {...scene, elements: [...all.values()].filter(e => !e.isDeleted), deleted}
}
const flow = {frame: "Order process", items: [
    {id: "check", text: "Check the stock of everything on the order"}, {id: "stock", shape: "diamond", text: "In stock?"}, {id: "ship", text: "Ship", color: "green"},
    {id: "back", text: "Order it from the supplier"}, {shape: "ellipse", text: "Done"}],
    links: [{from: "check", to: "stock"}, {from: "stock", to: "ship", text: "yes"}, {from: "stock", to: "back", text: "no"}, {from: "back", to: "check", text: "when it came"}, {from: "ship", to: "Done"}]}
const byId = scene => Object.fromEntries(scene.elements.map(e => [e.id, e]))

feature("a flow is laid out in a frame with its words in its shapes and its arrows at them", {
    expect() {
        const drawn = board(empty).draw(flow), at = byId(write(empty, drawn.elements))
        assert.deepEqual([drawn.newFrame, drawn.overlaps, drawn.shapes], [true, [], ["check", "stock", "ship", "back", "done"]])
        const out = []
        for (const e of drawn.elements) {
            const holder = at[e.containerId]
            if (holder && holder.type !== "arrow") {
                if (!holder.boundElements.some(b => b.id === e.id) || e.x < holder.x || e.y < holder.y || e.x + e.width > holder.x + holder.width || e.y + e.height > holder.y + holder.height) out.push(e.id)
            }
            if (e.type !== "arrow") continue
            const ends = [[e.startBinding, e.points[0]], [e.endBinding, e.points.at(-1)]]
            for (const [bound, point] of ends) {
                const shape = at[bound.elementId], x = e.x + point[0], y = e.y + point[1]
                // at the edge, and the shape knows of it
                const dx = Math.max(shape.x - x, 0, x - shape.x - shape.width), dy = Math.max(shape.y - y, 0, y - shape.y - shape.height)
                if (!shape.boundElements.some(b => b.id === e.id) || Math.hypot(dx, dy) > 6) out.push(e.id)
            }
            if (e.points.some((p, i) => i && p[0] !== e.points[i - 1][0] && p[1] !== e.points[i - 1][1])) out.push(e.id + " is not of right angles")
        }
        assert.deepEqual(out, [])
        assert.equal(at["check-text"].text.includes("\n") && at["check-text"].originalText === flow.items[0].text, true)
        assert.equal(drawn.elements.every(e => e.id === "order-process" || e.frameId === "order-process"), true)
        // what is there is told with its ids, its words and its links, and no text of a shape as a shape of its own
        const told = board(write(empty, drawn.elements)).describe()
        assert.equal(/ {2}ship rectangle "Ship" \S+ \S+ green\n/.test(told) && told.includes('stock-to-back arrow: stock -> back "no"') && !told.includes("check-text"), true)
    }
})

feature("an addition goes in free room, and what stands on something is told", {
    expect() {
        const scene = write(empty, board(empty).draw(flow).elements)
        const more = board(scene).draw({items: [{id: "stock", shape: "note", text: "Who checks at night?"}], links: [{from: "stock", to: "ship"}]})
        assert.deepEqual([more.ids, more.overlaps, more.shapes], [{stock: "stock-2"}, [], ["stock-2"]])
        const ship = byId(scene).ship
        const onIt = board(scene).draw({items: [{text: "Here", x: ship.x + 10, y: ship.y + 10}]})
        assert.equal(onIt.overlaps.some(o => o.startsWith("ship")) && onIt.overlaps.some(o => o.includes("is not of it")), true)
        for (const [bad, why] of [[{links: [{from: "ship", to: "nowhere"}]}, /no "nowhere" on the board/], [{items: [{shape: "cloud"}]}, /cloud is no shape/],
            [{items: [{text: "a", x: 3}]}, /both x and y/], [{items: [{text: "a", color: "mud"}]}, /mud is no color/], [{}, /nothing to draw/]]) {
            assert.throws(() => board(scene).draw(bad), why)
        }
    }
})

// what Excalidraw's converter makes of `flowchart LR; A[Receive]-->B((Backorders))`, cut down
feature("shapes of Mermaid are placed as they are, in a frame that keeps their source", {
    expect() {
        const scene = write(empty, board(empty).draw(flow).elements)
        const shapes = [{type: "arrow", start: {id: "A"}, end: {id: "B"}, points: [[0, 0], [80, 0]], x: 100, y: 30, label: {text: "late"}},
            {type: "rectangle", id: "A", x: 0, y: 0, width: 100, height: 60, backgroundColor: "#ffffff", strokeColor: "red;}", label: {text: "Receive"}},
            {type: "ellipse", id: "B", x: 180, y: 0, width: 60, height: 60, label: {text: "Backorders"}}]
        const made = board(scene).trace({source: "flowchart LR", shapes}, "Late orders"), at = byId(write(scene, made.elements)), frame = at["late-orders"]
        assert.deepEqual([made.shapes, frame.customData.mermaid, at.arrow.startBinding.elementId, at.arrow.endBinding.elementId, at.A.strokeColor], [["A", "B"], "flowchart LR", "A", "B", "#1e1e1e"])
        assert.equal(at["B-text"].text === "Backorders" && at.B.width > 60 && at.B.x - at.A.x - 100 < 80 && frame.x >= 700, true)
        assert.throws(() => board(scene).trace({source: "x", shapes: [{type: "image", x: 0, y: 0}]}), /does not take from Mermaid/)
    }
})

feature("a change moves what hangs on a shape, and is taken back but for what someone changed since", {
    expect() {
        const scene = write(empty, board(empty).draw(flow).elements), lines = s => board(s).describe().split("\n").sort(), was = lines(scene)
        const made = board(scene).change([{id: "ship", dx: 100, dy: 40, text: "Ship by carrier"}, {id: "back", delete: true}, {id: "stock-to-ship", text: "all of it"}])
        assert.deepEqual([made.changed, made.alsoDeleted.sort()], [["ship", "back", "stock-to-ship"], ["back-to-check", "stock-to-back"]])
        const after = write(scene, made.elements), now = byId(after), tie = now["stock-to-ship"]
        assert.equal(now.ship.x === byId(scene).ship.x + 100 && Math.abs(tie.x + tie.points.at(-1)[0] - now.ship.x - now.ship.width / 2) < now.ship.width, true)
        assert.equal(now["ship-text"].text.replace(/\s/g, " ") === "Ship by carrier" && now["ship-text"].x > now.ship.x, true)
        assert.deepEqual(lines(write(after, board(after).takeBack(made.inverse).elements)), was)
        // someone renamed ship since: it stays as they have it, and the rest goes back
        const theirs = write(after, [{...now["ship-text"], text: "Send", originalText: "Send"}])
        const undo = board(theirs).takeBack(made.inverse), back = board(write(theirs, undo.elements)).describe()
        assert.deepEqual([undo.left, back.includes('"Send"'), back.includes("back rectangle")], [[{id: "ship", text: "Send"}], true, true])
        // a drawing taken back leaves the shape that someone tied an arrow of theirs to
        const drawn = board(empty).draw(flow)
        const tied = write(empty, drawn.elements.map(e => e.id === "done" ? {...e, boundElements: [...e.boundElements, {id: "mine", type: "arrow"}]} : e))
        const rest = write({...tied, elements: [...tied.elements, {id: "mine", type: "arrow", x: 0, y: 0, points: [[0, 0], [9, 9]], startBinding: {elementId: "done"}}]}, [])
        const gone = board(rest).takeBack(drawn.inverse)
        assert.deepEqual([gone.left.map(l => l.id), write(rest, gone.elements).elements.map(e => e.id).sort()], [["done"], ["done", "done-text", "mine"]])
        assert.throws(() => board(write(scene, [{...byId(scene).ship, locked: true}])).change([{id: "ship", dx: 5}]), /is locked/)
    }
})
