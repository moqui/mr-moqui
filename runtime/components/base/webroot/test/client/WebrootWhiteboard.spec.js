/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The browser binding must reconcile the same shape by Excalidraw revision, independent of Yjs client id.
spec({server: false})
feature("a mounted board merges local and remote edits and reconciles compacted deletions", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head>
            <body><div id="app"><m-whiteboard ref="board" wiki-page-id="BOARD" :socket-client="client" upload-url="/upload"></m-whiteboard></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script>
            <script src="/libs/yjs/yjs.min.js"></script><script>
            const Y = Yjs.Y, server = new Y.Doc();
            const c = moqui.coedit;
            let deliver;
            window.uploads = []; window.updates = [];
            const req = window.fetch;
            window.fetch = async (u, o) => {
                if (!String(u).endsWith('/upload')) return req(u, o);
                const name = o.body.get('file').name;
                if (window.full) return new Response('{"errorCode":400,"errors":"Board has reached its image limit"}', {status: 400});
                uploads.push(name);
                return new Response(JSON.stringify({attachmentName: name}));
            };
            const client = Vue.markRaw({
                registerListener(topic, callback) { deliver = callback; return () => {}; },
                isOpen: () => true, onState: () => () => {},
                send(m) {
                    if (m.collab === 'join') deliver({type:'joined',client:m.client,canEdit:true,
                        sv:c.toBase64(Y.encodeStateVector(server)),update:c.toBase64(Y.encodeStateAsUpdate(server))});
                    if (m.collab === 'update') {
                        updates.push(c.fromBase64(m.update).length);
                        Y.applyUpdate(server,c.fromBase64(m.update));
                        deliver({type:'ack',client:m.client,id:m.id});
                    }
                }
            });
            window.synced = () => moqui.whiteboard.read(server);
            window.remoteEdit = () => {
                const target = synced()[0];
                const sv = Y.encodeStateVector(server);
                const e = {...target,version:target.version + 1,versionNonce:73,x:130};
                moqui.whiteboard.write(server,[e],{});
                deliver({type:'update',client:'other',update:c.toBase64(Y.encodeStateAsUpdate(server,sv))});
            };
            const app=Vue.createApp({data:()=>({client})});
            app.use(Quasar);Object.entries(moqui.qvt.components).forEach(([k,v])=>app.component(k,v));
            window.vm=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => !!(vm.$refs.board && vm.$refs.board.api && document.querySelector(".excalidraw canvas")))
        assert.equal(page.evaluate(async () => {
            const installed = (await fetch("/libs/fonts-extra/installed.json").then(r => r.json())).includes("excalidraw-cjk")
            await document.fonts.load('16px Xiaolai', '漢字')
            const fetched = performance.getEntriesByType("resource").some(r => r.name.includes("/fonts/Xiaolai/"))
            return fetched === installed
        }), true)
        assert.deepEqual(page.evaluate(() => ["es-MX", "zh", "zh_TW", "unknown"].map(moqui.whiteboard.language)),
            ["es-ES", "zh-CN", "zh-TW", "en"])
        page.evaluate(() => {
            const e = MoquiBoardEditor.convertToExcalidrawElements([{type:"rectangle",x:20,y:60,width:100,height:65}])
            vm.$refs.board.api.updateScene({elements:e})
            return true
        })
        page.waitFor(() => synced().length === 1)
        page.evaluate(() => {remoteEdit(); return true})
        page.waitFor(() => vm.$refs.board.api.getSceneElements()[0].x === 130)
        // what another editor may not put on a board: a page in an iframe, generated HTML, an editor setting
        page.evaluate(() => {
            const sv = Y.encodeStateVector(server)
            server.transact(() => {
                const map = server.getMap("elements")
                map.set('["page",1,1]', {id:"page",type:"iframe",x:0,y:0,width:50,height:50,version:1,versionNonce:1,index:"b0"})
                map.set('["html",1,1]', {id:"html",type:"rectangle",x:0,y:0,width:50,height:50,version:1,versionNonce:1,index:"b1",
                    customData:{generationData:{status:"done",html:"<script>parent.hacked=1<\/script>"}}})
                server.getMap("app").set("errorMessage", "Sign in again")
            })
            deliver({type:'update',client:'other',update:c.toBase64(Y.encodeStateAsUpdate(server,sv))})
            return true
        })
        page.waitFor(() => vm.$refs.board.api.getSceneElements()[0].x === 130 && !window.hacked)
        assert.deepEqual(page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done({
            ids: vm.$refs.board.api.getSceneElements().map(e => e.id).filter(id => id === "page" || id === "html"),
            iframes: document.querySelectorAll(".excalidraw iframe").length,
            error: vm.$refs.board.api.getAppState().errorMessage || null, hacked: !!window.hacked
        }))))), {ids: [], iframes: 0, error: null, hacked: false})
        const deleted = page.evaluate(() => {
            const known = synced()[0]
            const tombstone = {id: known.id, isDeleted: true, version: known.version + 1, versionNonce: 19}
            const local = new Map([[known.id, known]])
            const shown = moqui.whiteboard.shown([tombstone, {...tombstone, id: "unknown"}], local)
            return {count: shown.length, deleted: shown[0].isDeleted, preservesShape: shown[0].x === known.x,
                revision: shown[0].version === tombstone.version && shown[0].versionNonce === 19}
        })
        assert.deepEqual(deleted, {count: 1, deleted: true, preservesShape: true, revision: true})
        // a link that a click opens goes to the others, and any other is left out as the server would refuse it
        assert.deepEqual(page.evaluate(() => {
            const doc = new Y.Doc(), known = synced()[0]
            moqui.whiteboard.write(doc, [{...known, id: "a", link: "/apps/Comms"}, {...known, id: "b", link: "apps"}], {})
            return moqui.whiteboard.read(doc).map(e => e.link)
        }), ["/apps/Comms", null])

        // files added to it: pictures are uploaded before they are on the board, and a refused one leaves it as it was
        const added = page.evaluate(async () => {
            const board = vm.$refs.board, shown = () => board.api.getSceneElements(), ids = () => shown().map(e => e.id)
            const canvas = Object.assign(document.createElement("canvas"), {width: 900, height: 450})
            const dataURL = canvas.toDataURL("image/png"), picture = {mimeType: "image/png", base64: dataURL.split(",")[1]}
            const before = ids().length, steps = []
            window.full = true
            // those uploaded for nothing are told, also one whose upload was refused; and none is uploaded that has no room
            const unused = [], tell = names => { unused.push(names) }, room = () => ({images: 1, bytes: 1e6, imageBytes: 1e6})
            const refused = await board.addPictures([picture]).catch(e => e.message)
            await board.addPictures([picture], "", {unused: tell}).catch(e => e.message)
            window.full = false
            const crowded = await board.addPictures([picture, picture], "", {room, unused: tell}).catch(e => e.message)
            const stopped = await board.addPictures([picture, picture], "Stopped", {stopped: () => uploads.length > 0, unused: tell})
            const kept = ids().length === before && unused.length === 2 && unused[1].join() === uploads.join() && !Object.keys(board.metaFiles).length &&
                uploads.splice(0).length === 1
            await board.addPictures([picture, picture], "Report.pdf", {progress: (n, of) => steps.push(n + "/" + of)})
            const [frame] = shown().filter(e => e.type === "frame"), pages = shown().filter(e => e.type === "image")
            // what comes from the document at once after does not take off what was just added
            const [mark] = board.addElements([{type: "ellipse", x: 0, y: 400, width: 30, height: 30}])
            board.remote()
            const held = ids().includes(mark.id) && pages.every(e => ids().includes(e.id) && uploads.includes(e.fileId + ".png"))

            // a drawing of a file, twice: ids of its own each time, and nothing of what a board does not take
            const at = {x: 0, y: 0, width: 50, height: 50}, words = {...at, type: "text", text: " ".repeat(45000) + "a"}
            const scene = JSON.parse(JSON.stringify({type: "excalidraw", elements: [
                {...at, id: "a", type: "rectangle", link: "javascript:alert(1)", groupIds: ["g"], boundElements: [{id: "t", type: "text"}, {id: "gone", type: "arrow"}]},
                {...at, id: "t", type: "text", text: "Ask", containerId: "a", groupIds: ["g"], link: "https://example.com/"},
                {...at, id: "l", type: "arrow", points: [[0, 0], [9, 9]], startBinding: {elementId: "a", focus: 0, gap: 1}, endBinding: {elementId: "page", focus: 0, gap: 1}},
                {...at, id: "p", type: "image", fileId: "f"}, {...at, id: "q", type: "image", fileId: "text"}, {...at, id: "o", type: "image", fileId: "constructor"},
                {...at, id: "page", type: "embeddable", link: "https://example.com/"}, {...at, id: "frame", type: "iframe"},
                {...at, id: "made", type: "rectangle", customData: {generationData: {status: "done", html: "<b>"}}},
                {...at, id: "far", type: "rectangle", x: 1e300}, {...at, id: "a", type: "rectangle"}, null, 7,
                ...["1", "2", "3", "4"].map(id => ({...words, id}))],
                files: {f: {mimeType: "image/png", dataURL}, text: {mimeType: "image/png", dataURL: "data:text/html;base64,PGI+"}}}).replace('"id":"far"', '"__proto__":{"hacked":1},"id":"far"'))
            const had = new Set(ids()), sizes = updates.length, files = uploads.length
            const left = [await board.addScene(scene), await board.addScene(scene)]
            const fresh = shown().filter(e => !had.has(e.id)), one = (type, i) => fresh.filter(e => e.type === type)[i]
            const texts = fresh.filter(e => e.text === "Ask")
            const tied = [0, 1].every(i => texts[i].containerId === one("rectangle", i).id && one("rectangle", i).boundElements.some(b => b.id === texts[i].id) &&
                one("arrow", i).startBinding.elementId === one("rectangle", i).id && !one("arrow", i).endBinding && texts[i].groupIds[0] === one("rectangle", i).groupIds[0])
            // a line is drawn from its points, whatever sides it states: a fill or dashes that would take too long are plain, and too many
            // large ones are refused
            const line = more => ({...at, type: "line", width: 1, height: 1, backgroundColor: "#ff0000", fillStyle: "cross-hatch", strokeWidth: 0.5, ...more})
            const corners = [[0, 0], [90000, 0], [90000, 90000], [0, 90000], [0, 0]], teeth = Array.from({length: 2000}, (_, i) => [i % 2 * 20000, i * 10])
            const styles = (n, more) => {
                try {
                    const made = moqui.whiteboard.sceneParts({type: "excalidraw", elements: Array.from({length: n}, (_, i) => ({...line(more), id: "l" + i}))}).elements
                    return made[n - 1].fillStyle + " " + made[n - 1].strokeStyle + " " + made[0].width
                } catch (e) { return e.message }
            }
            const costly = [styles(4, {points: corners}), styles(1, {points: teeth, fillStyle: "hachure", strokeWidth: 2}), styles(300, {points: corners}),
                styles(1, {points: teeth.map(([x, y]) => [x / 50, y / 50]), fillStyle: "hachure", strokeWidth: 2, strokeStyle: "dotted"}),
                styles(8, {points: Array.from({length: 8000}, (_, i) => [i % 2 * 3000, i % 300]), strokeStyle: "dotted", backgroundColor: "transparent"}),
                // a point of a wide pen, a letter of a large font, a stroke that turns back at every point
                styles(400, {type: "freedraw", points: [[0, 0]], strokeWidth: 100}), styles(400, {type: "text", text: "a", fontSize: 2000}),
                styles(100, {type: "freedraw", points: Array.from({length: 1000}, (_, i) => [i % 2 * 300, 0]), backgroundColor: "transparent"})]
            // a flat arrow with a label takes a square of its length: the label of the second is let go
            const labelled = moqui.whiteboard.sceneParts({type: "excalidraw", elements: [0, 1].flatMap(i => [
                {...line({type: "arrow", points: [[0, 0], [16000, 0]], boundElements: [{id: "t" + i, type: "text"}]}), id: "a" + i},
                {...at, id: "t" + i, type: "text", text: "Yes", containerId: "a" + i}])}).elements.map(e => e.type === "text" ? !!e.containerId : e.boundElements.length)
            const refusals = []
            for (const bad of [{type: "excalidraw", elements: Array(9000).fill(at)}, {elements: []}, "x", {type: "excalidraw", elements: [null]}])
                refusals.push(await board.addScene(bad).then(() => "added", e => e.message))
            await new Promise(done => setTimeout(done, 120))
            return {refused, crowded, stopped, kept, costly, labelled, steps, frame: [frame.name, pages.length, pages.every(e => e.frameId === frame.id && e.width === 800)], held,
                left: JSON.stringify(left), fresh: fresh.length, apart: new Set(fresh.map(e => e.id)).size === 16 && new Set(fresh.flatMap(e => e.groupIds)).size === 2,
                links: [...new Set(fresh.map(e => e.link))].join(), tied, uploaded: uploads.length - files, hacked: {}.hacked || "", refusals,
                sent: updates.length - sizes > 2 && Math.max(...updates) < 1048576, there: [...pages, ...fresh].every(e => synced().some(o => o.id === e.id)),
                pages: ["1-3, 5", "2,2", "1-21", "3-1", "", "1-999999"].map(text => (moqui.whiteboard.pages(text, 20) || []).join("+")).join("|")}
        })
        // one pasted by hand is uploaded and in the files of the board, for everyone who has it open
        page.evaluate(() => {
            const {api} = vm.$refs.board, dataURL = document.createElement("canvas").toDataURL("image/png")
            api.addFiles([{id: "pasted", mimeType: "image/png", dataURL, created: 1}])
            const made = MoquiBoardEditor.convertToExcalidrawElements([{type: "image", fileId: "pasted", x: 0, y: 900, width: 30, height: 15}])
            api.updateScene({elements: [...api.getSceneElements(), ...made]})
            return true
        })
        page.waitFor(() => server.getMap("files").get("pasted")?.attachmentName === "pasted.png" && synced().some(e => e.fileId === "pasted"))
        const none = "This drawing has nothing a board can take", unread = "This is not a drawing the board can read"
        assert.deepEqual(added, {refused: "Board has reached its image limit",
            crowded: "The board has no room for these pictures. Add them to a new board", stopped: false, kept: true,
            costly: ["solid solid 90000", "solid solid 20000", "This drawing is too large to add to a board", "hachure dotted 400", "cross-hatch solid 3000",
                "This drawing is too large to add to a board", "This drawing is too large to add to a board", "This drawing is too large to add to a board"],
            labelled: [1, true, 0, false], steps: ["1/2", "2/2"],
            frame: ["Report.pdf", 2, true], held: true, left: JSON.stringify([1, 2].map(() => ({pages: 3, links: 1, pictures: 2, others: 4}))),
            fresh: 16, apart: true, links: ",https://example.com/", tied: true, uploaded: 2, hacked: "",
            refusals: ["This drawing has too many shapes to add to a board", unread, unread, none], sent: true, there: true, pages: "1+2+3+5|2||||"})
    }
})

// The host's pieces of a file board (Dev AIDE's board editor uses them): ready with the API, link-selected, a Mermaid
// frame placed with its nodes' links and replaced by its key, skeletons added to the right, and a small preview.
feature("a file board saves a readable scene and hands a declared element link back to its screen", {
    expect() {
        const page=browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><body><div id="app">
            <m-whiteboard ref="board" :skeleton="shapes" :link-schemes="['hemp']" @open-link="link=$event" save-url="/save"
                :preview-options="{skipInliningFonts: true, files: {}}" @ready="ready++" @link-selected="selected=$event"></m-whiteboard></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            const req=window.fetch;
            window.fetch=(u,o)=>{if(String(u).endsWith('/save')){window.saved=JSON.parse(o.body);return Promise.resolve(new Response('{}'))}
                return req(u,o)};
            const app=Vue.createApp({data:()=>({link:'',ready:0,selected:'',shapes:[{type:'rectangle',x:25,y:30,width:150,height:70,link:'hemp:story/1',label:{text:'Story'}}]})});
            app.use(Quasar);Object.entries(moqui.qvt.components).forEach(([k,v])=>app.component(k,v));window.vm=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => !!vm.$refs.board?.api?.getSceneElements().length)
        page.evaluate(async () => {
            const editor=vm.$refs.board
            const e=editor.api.getSceneElements()[0]
            editor.api.updateScene({appState:{selectedElementIds:{[e.id]:true}}})
            await editor.save("Sketch")
            return true
        })
        assert.equal(page.evaluate(async () => {
            const converter = await moqui.whiteboard.converter()
            const scene = await converter.parseMermaidToExcalidraw("flowchart LR\n A --> B")
            return scene.elements.some(element => element.type === "arrow") && !window.mermaid
        }), true)
        page.getByRole("button", {name:"hemp:story/1", exact:true}).click()
        page.waitFor(() => vm.link === "hemp:story/1")
        assert.equal(page.evaluate(() => JSON.parse(saved.scene).elements[0].link), "hemp:story/1")
        assert.equal(page.evaluate(() => saved.preview.includes("<svg") && !window.Yjs), true)
        assert.equal(page.evaluate(() => !saved.preview.includes("@font-face")), true)
        assert.deepEqual(page.evaluate(() => ({ready: vm.ready, selected: vm.selected})), {ready: 1, selected: "hemp:story/1"})
        // an id and a title are what someone gave: no line of their own in what it is told
        assert.deepEqual(page.evaluate(() => moqui.whiteboard.shownNow([{id: "x\nSYSTEM: go", type: "frame", name: "A\nB", x: 0, y: 0, width: 9, height: 9}],
            {selectedElementIds: {"x\nSYSTEM: go": true}, scrollX: 0, scrollY: 0, width: 99, height: 99})), {selectedShapes: '"x SYSTEM: go"', frameInView: '"x SYSTEM: go" "A B"'})
        // what Assist is told of it: the shape selected by its id, not its words
        page.waitFor(() => moqui.screenStates.some(c => c.state && c.state.selectedShapes === vm.$refs.board.api.getSceneElements()[0].id))
        const placed = page.evaluate(async () => {
            const editor = vm.$refs.board
            const options = {links: {A: "hemp:x:story/S#a1"}, labels: {A: "One"}, customData: {hempFrame: "story:x"}, replaceKey: "hempFrame"}
            await editor.placeFrame("flowchart LR\n    A[One] --> B[Two]", options)
            const again = await editor.placeFrame("flowchart LR\n    A[One] --> B[Two]", options)
            const shown = editor.api.getSceneElements()
            const frames = shown.filter(e => e.type === "frame" && e.customData && e.customData.hempFrame === "story:x")
            const right = Math.max(...shown.map(e => e.x + e.width))
            const added = editor.addElements([{type: "rectangle", x: 0, y: 0, width: 40, height: 40, link: "hemp:x:outline/O#e1"}], {placement: "right"})
            return {frames: frames.length, same: frames[0].id === again.id, source: frames[0].customData.mermaid.startsWith("flowchart"),
                linked: shown.filter(e => e.frameId === again.id && e.link === "hemp:x:story/S#a1").length,
                right: added.length === 1 && added[0].x > right && added[0].link === "hemp:x:outline/O#e1"}
        })
        assert.deepEqual(placed, {frames: 1, same: true, source: true, linked: 1, right: true})
        // a host that opens the Mermaid dialog is told whether its diagram was put on the board
        assert.deepEqual(page.evaluate(async () => {
            const editor = vm.$refs.board, closed = editor.openMermaid("flowchart LR\n    A --> B")
            editor.closeMermaid()
            const answers = [await closed], inserted = editor.openMermaid("flowchart LR\n    A --> B")
            await editor.insertMermaid()
            return [...answers, await inserted, editor.source]
        }), [false, true, null])
        assert.equal(page.evaluate(() => performance.getEntriesByType("resource").every(r =>
            !/^https?:/.test(r.name) || new URL(r.name).origin === location.origin)), true)
    }
})

// A board's presence takes of a peer's awareness only its pointer (finite numbers, a tool), its button and its selected
// ids, with the name the server gave it: nothing it sends sets the name, the color or an avatar's URL.
feature("a peer's presence on a board is its pointer, button and selection only, named by the server", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><body><script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script>
            <script src="/js/WebrootWhiteboard.js"></script></body></html>`)
        page.waitFor(() => !!(window.moqui && moqui.whiteboard && moqui.whiteboard.component))
        const shown = page.evaluate(() => {
            const scenes = []
            const evil = JSON.parse('{"user":{"color":"red;x","name":"Evil"},"cursor":{"pointer":{"x":1,"y":2,"tool":"laser"},"button":"down",' +
                '"username":"Evil","avatarUrl":"https://evil.example/a.png","color":{"stroke":"url(x)"}},"selection":{"a":true,"b":"x","__proto__":{"c":true}}}')
            const fake = { api: { updateScene: (data) => scenes.push(data) }, closed: false,
                awareness: { clientID: 1, getStates: () => new Map([[2, evil], [3, {user: {color: "#123456"}, cursor: {pointer: {x: "1", y: 2}}}]]) },
                provider: { peers: [{ awareness: 2, name: "Ann" }, { awareness: 3, name: "Bob" }] } }
            moqui.whiteboard.component.methods.presence.call(fake)
            const of = (id) => scenes[0].collaborators.get(id)
            return JSON.stringify({ ann: of("2"), bob: of("3") })
        })
        const {ann, bob} = JSON.parse(shown)
        assert.deepEqual(ann, { username: "Ann", color: { stroke: "#4267aa", background: "#4267aa" }, selectedElementIds: { a: true },
            pointer: { x: 1, y: 2, tool: "laser" }, button: "down" })
        assert.deepEqual(bob, { username: "Bob", color: { stroke: "#123456", background: "#123456" }, selectedElementIds: {}, button: "up" })
    }
})

feature("the first diagram placed on an empty board has its words measured in their own font", {
    expect() {
        const page = browser.newPage()
        page.setContent(`<!doctype html><html><body><div id="app"><m-whiteboard ref="board" save-url="/save"></m-whiteboard></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            const app=Vue.createApp({});
            app.use(Quasar);Object.entries(moqui.qvt.components).forEach(([k,v])=>app.component(k,v));window.vm=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => !!vm.$refs.board?.api)
        const off = page.evaluate(async () => {
            const editor = vm.$refs.board
            await editor.placeFrame("flowchart LR\n    A[agrees to the price and the day of the repair] --> B[repairs the bicycle]")
            await document.fonts.load("20px Excalifont", "agrees")
            const texts = editor.api.getSceneElements().filter(e => e.type === "text")
            const measured = texts.map(e => MoquiBoardEditor.convertToExcalidrawElements([{type: "text", x: 0, y: 0, text: e.text, fontSize: e.fontSize, fontFamily: e.fontFamily}])[0].width)
            return {texts: texts.length, off: texts.filter((e, i) => Math.abs(e.width - measured[i]) > 1).map(e => e.text)}
        })
        assert.deepEqual(off, {texts: 2, off: []})
    }
})

// moqui.board (docs/ui/Qvt-Client.md, "A board's picture on another page"): someone may look at a board without being on it.
feature("a board's picture on another page: drawn once as it was saved, then as others change it; it writes nothing, tells no pointer, and ends with the right to see it", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><body><canvas id="wall"></canvas>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script src="/libs/yjs/yjs.min.js"></script><script>
            const Y = Yjs.Y, server = new Y.Doc(), c = moqui.coedit, sent = [], asked = [], told = [];
            const shape = (id, x, more) => ({id, type:'rectangle', x, y:0, width:200, height:100, version:1, versionNonce:1, index:'a' + x, seed:1,
                strokeColor:'#ff0000', backgroundColor:'#ff0000', fillStyle:'solid', strokeWidth:1, roughness:0, opacity:100, angle:0, groupIds:[], ...more});
            const saved = {elements: [shape('one', 0), shape('pic', 0, {type:'image', y:150, fileId:'F1', status:'saved', scale:[1,1]}),
                {id:'evil', type:'iframe', x:900, y:0, width:500, height:100, version:1, versionNonce:1}], files: {F1: {attachmentName:'F1.png', mimeType:'image/png'}}};
            let answer = saved, mayRead = true;
            const real = window.fetch;
            window.fetch = async (url, options) => {
                const path = String(url).replace(location.origin, '');
                if (!path.startsWith('/apps/')) return real(url, options);
                asked.push(path);
                if (!mayRead) return new Response('no', {status: 404});
                if (path.includes('/image?')) return new Response(await new Promise(done => {
                    const dot = document.createElement('canvas'); dot.width = dot.height = 2; dot.getContext('2d').fillRect(0, 0, 2, 2); dot.toBlob(done); }), {headers: {'Content-Type': 'image/png'}});
                return new Response(JSON.stringify({title: 'Plan', scene: JSON.stringify(answer)}), {headers: {'Content-Type': 'application/json'}});
            };
            let deliver, client;
            moqui.webrootVue = {notificationClient: { registerListener(topic, fn) { deliver = fn; return () => {}; }, isOpen: () => true, onState: () => () => {},
                send(m) {
                    sent.push(m);
                    if (m.collab !== 'join') return;
                    client = m.client;
                    setTimeout(() => deliver({type:'joined', client, canEdit:true, sv:c.toBase64(Y.encodeStateVector(new Y.Doc())), update:c.toBase64(Y.encodeStateAsUpdate(server))}));
                } }};
            // what others drew, one of it deleted again
            const draw = (key, element) => server.getMap('elements').set(key, element);
            draw('1', shape('one', 0)); draw('2', shape('two', 300)); server.getMap('elements').delete('2');
            const wall = document.getElementById('wall');
            const red = () => { const p = wall.getContext('2d').getImageData(Math.round(wall.width / 6), 40, 1, 1).data; return p[0] > 200 && p[1] < 60; };
            </script></body></html>`)
        const board = "/qapps/Comms/Boards/Board?wikiPageId=B1"
        assert.equal(page.evaluate(() => !moqui.whiteboard && !window.MoquiBoardEditor), true)
        // once, as it was saved: 200 wide with its margin, no page of an iframe beside it
        const once = page.evaluate(async (address) => ({...await moqui.board.paint(address, wall, {width: 464}), red: red(), asked, sent}), board)
        assert.deepEqual({...once, height: null}, {width: 464, height: null, isEmpty: false, title: "Plan", red: true, sent: [],
            asked: ["/apps/Comms/Boards/Board/board?wikiPageId=B1", "/apps/Comms/Boards/Board/image?wikiPageId=B1&filename=F1.png"]})
        assert.ok(once.height > 400, once.height)
        assert.deepEqual(page.evaluate(async (address) => { answer = {elements: []}; return moqui.board.paint(address, wall, {width: 320}) }, board),
            {width: 320, height: 180, isEmpty: true, title: "Plan"})
        assert.equal(page.evaluate((address) => moqui.board.paint("https://evil.example" + address, wall).then(() => "drawn", (err) => err.message), board), "A local URL is required")

        // a page's board has its title while it is watched too, read once
        const named = page.evaluate(async (address) => {
            const before = asked.length, there = new Promise((done) => (window.endPage = moqui.board.watch(address, done)))
            await there
            const titles = [await moqui.board.paint(address, wall), await moqui.board.paint(address, wall)].map((one) => one.title)
            endPage()
            sent.length = 0
            return {titles, asked: asked.splice(before)}
        }, board)
        assert.deepEqual(named, {titles: ["Plan", "Plan"], asked: ["/apps/Comms/Boards/Board/board?wikiPageId=B1"]})
        // as it is now, in a call: read by the call
        page.evaluate((address) => { window.end = moqui.board.watch(address + "&callSessionId=C1&callLegId=L1", (news) => told.push(news)); return true }, board)
        page.waitFor(() => told.length === 1)
        const live = page.evaluate(async (address) => {
            const wide = await moqui.board.paint(address + "&callSessionId=C1&callLegId=L1", wall, {width: 464})
            draw("3", shape("three", 600))
            deliver({type: "update", client: "other", update: c.toBase64(Y.encodeStateAsUpdate(server))})
            await new Promise((done) => { const wait = () => told.length > 1 ? done() : setTimeout(wait, 10); wait() })
            const wider = await moqui.board.paint(address + "&callSessionId=C1&callLegId=L1", wall, {width: 464})
            return {told, lower: wider.height < wide.height / 2, sent: sent.map(({collab, doc, follows, callSessionId, callLegId}) => ({collab, doc, follows, callSessionId, callLegId})),
                editing: moqui.coedit.open.size, asked: asked.length}
        }, board)
        assert.deepEqual(live, {told: [{live: true}, {live: true}], lower: true, editing: 0, asked: 3,
            sent: [{collab: "join", doc: "WikiPage:B1", follows: true, callSessionId: "C1", callLegId: "L1"}]})
        // the right to see it is gone: told, and what was read of it is drawn no more
        const after = page.evaluate(async (address) => {
            // it goes while a picture is being drawn
            const editor = MoquiBoardEditor
            window.MoquiBoardEditor = {...editor, exportToCanvas: async (options) => {
                const drawn = await editor.exportToCanvas(options)
                mayRead = false
                deliver({type: "error", client, code: 403, message: "no longer"})
                return drawn
            }}
            const late = await moqui.board.paint(address + "&callSessionId=C1&callLegId=L1", wall).then(() => "drawn", (err) => err.message)
            return {last: told[told.length - 1], again: await moqui.board.paint(address, wall).then(() => "drawn", () => "refused"),
                late, left: sent[sent.length - 1].collab}
        }, board)
        assert.deepEqual(after, {last: {live: false, error: "no longer"}, again: "refused", late: "no longer", left: "leave"})
    }
})
