/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The views of a list (m-list-views) on a page that is updated in place (moqui.inPlace; docs/ui/Qvt-Client.md, Pages updated in place, The
// changes of the lanes and of a tree). The page is that of WebrootInPlace.spec.js, with a list.
spec({ server: false, timeout: 60 })

const PAGE = files.read("test/client/pages/WebrootInPlace.html")
const pressed = (page, label, count) => {
    page.evaluate((label) => { named(label).click(); return true }, label)
    page.waitFor((count) => asked.length >= count && idle(), { arg: count })
}

// a list with a board, a calendar and a tree on the page. The server writes the rows of the view it shows (shown); a cell of a card has the
// order's name, which no value of the row tells of. The rows of a view are asked of the page's address, those of the board and the calendar
// that are not on its page of /all, and a move waits for held[n]() while holding.
const VIEWS = PAGE.replace("'<m-dynamic-container id=\"Panel\"", "taskList()+'<m-dynamic-container id=\"Panel\"")
    .replace("window.asked=[];", `window.asked=[];window.shown='board';window.held=[];window.holding=false;window.apart=false;window.rowsUrl='/apps/Order';
    window.tasks=[{id:'T1',name:'One',stage:'todo',at:'2026-12-01 09:00:00'},{id:'T2',name:'Two',stage:'todo',at:'2026-12-02 09:00:00'},{id:'T3',name:'Three',stage:'todo',at:'2026-12-03 09:00:00',far:true}];
    const lit=(value)=>JSON.stringify(value).replace(/"/g,'&quot;');
    const slots=(view)=>tasks.filter((task)=>!task.far).map((task,at)=>'<template v-slot:'+({board:'card',calendar:'card',tree:'tree'})[view]+'_'+at+'="slot"><div class="td"><b class="cell" data-task="'+task.id+'">'+task.name+' of '+order.name+'</b>'+
        '<m-form id="Card_'+at+'" name="Card_'+at+'" action="/note" :fields-initial="{taskId:\\''+task.id+'\\',remark:\\'\\'}" v-slot="f"><m-text-line name="remark" label="Remark" v-model="f.fields.remark"></m-text-line></m-form></div></template>').join('');
    const settings=()=>' :rows="'+lit(tasks.filter((task)=>!task.far))+'" :board="'+lit({groupField:'stage',titleField:'name',keyFields:['id'],transition:'/move',columns:[{value:'todo',label:'To do'},{value:'done',label:'Done'}],allRows:apart,rowsUrl:apart?'/all':null})+
        '" :calendar="'+lit({startField:'at',titleField:'name',keyFields:['id'],transition:'/move',createTransition:'/create',rangeFind:apart,rangeUrl:apart?'/all':null})+'" :tree="'+lit({parentField:'up',keyFields:['id'],columns:[{fields:['name'],label:'Name'}],rollups:[],transition:'/move',parentParameter:'up'})+'"';
    window.taskList=()=>'<m-list-views id="Tasks_views" form-name="Tasks" form-location="/T#T" :views="[&quot;list&quot;,&quot;board&quot;,&quot;calendar&quot;,&quot;tree&quot;]" shown="'+shown+'" chosen="'+shown+'" rows-url="'+rowsUrl+'" rows-form="Tasks" :peek="{url:&quot;/apps/Task&quot;,keyField:&quot;id&quot;}"'+settings()+'>'+
        '<p id="ListText">'+tasks.map((task)=>task.name).join()+'</p>'+(shown==='list'?'':slots(shown))+'</m-list-views>';
    window.taskRows=(view)=>'<m-list-view-rows view="'+view+'"'+settings()+'>'+slots(view)+'</m-list-view-rows>';`)
    .replace("'/apps/Order.qvt':()=>", "'/apps/Order.qvt':()=>/moquiListRows/.test(asked[asked.length-1])?taskRows(asked[asked.length-1].split('Tasks.')[1]):")
    .replace("'/apps/Panel.qvt':", "'/apps/Task.qvt':()=>{const task=tasks.find((one)=>asked[asked.length-1].includes('id='+one.id));return '<i id=\"TaskName\">'+task.name+'</i><m-form id=\"Task\" name=\"Task\" action=\"/task\" :fields-initial=\"{id:\\''+task.id+'\\',name:\\''+task.name+'\\'}\" v-slot=\"f\">'+line('name','Name')+'<q-btn type=\"submit\" label=\"Save task\"></q-btn></m-form>';},'/apps/Panel.qvt':")
    .replace("inPlace&&at.pathname==='/apps/Order.qvt'", "at.pathname!=='/apps/Panel.qvt'")
    .replace("const answers={", "const answers={'/task':()=>{const id=window.body.get('id');tasks.find((one)=>one.id===id).name=window.body.get('name');return '/apps/Task?id='+id;},'/create':()=>{tasks.push({id:'T4',name:window.body.get('name'),stage:'todo',at:'2026-12-04 09:00:00'});return '/apps/Order?orderId=O1';},")
    .replace("const answers={", "const answers={'/move':()=>{const task=tasks.find((one)=>one.id===window.body.get('id'));if(window.body.get('stage'))task.stage=window.body.get('stage');return null;},")
    .replace("window.body=init.body instanceof", "if(at.pathname==='/all'){asked.push('all');return new Response(JSON.stringify(tasks.map(({far,...task})=>task)),{headers:{'Content-Type':'application/json'}});}if(at.pathname==='/move'&&holding)await new Promise((done)=>held.push(done));window.body=init.body instanceof")
    .replace(/\['m-form','m-text-line'.*?\]\.forEach\(/, "Object.keys(moqui.qvt.components).forEach(")
    .replace("window.vm=moqui", `window.board=()=>Array.from(document.querySelectorAll('.m-board-col'),(col)=>col.dataset.value+':'+Array.from(col.querySelectorAll('.m-board-card'),(card)=>card.textContent.trim().replace('Remark','')).join()).join(' ');
    window.list=()=>{let found=null;const look=(node)=>{if(!node||found)return;if(node.component){if(node.component.type.name==='mListViews')found=node.component.proxy;else look(node.component.subTree);}else if(Array.isArray(node.children))node.children.forEach(look);if(node.dynamicChildren)node.dynamicChildren.forEach(look);};look(vm.$.subTree);return found;};window.vm=moqui`)
const viewsPage = (setup) => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(VIEWS.replace("window.rowsUrl='/apps/Order';", "window.rowsUrl='/apps/Order';" + (setup || "")))
    page.waitFor(() => text("PanelText") === "Open" && idle() && !!list())
    page.evaluate(() => { asked.length = 0; return true })
    return page
}
const remark = (page, id, value) => page.evaluate(([id, value]) => {
    const el = document.querySelector(`.cell[data-task="${id}"]`).parentElement.querySelector("input")
    if (value !== null) { el.focus(); el.value = value; el.dispatchEvent(new Event("input", { bubbles: true })) }
    return el.value
}, [id, value === undefined ? null : value])

feature("a save while a board shows draws the page in place: its cards have what is stored, also with the rows as they were, and keep what is typed in them", {
    when() {
        const page = viewsPage()
        const before = page.evaluate(() => { document.querySelector(".m-board").mine = true; return board() })
        remark(page, "T2", "half a remark")
        page.evaluate(() => { type("Edit", "Second"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Second")
        const same = page.evaluate(() => [asked.join(), board(), !!document.querySelector(".m-board").mine, went.length])
        same.push(remark(page, "T2"))
        // the first card is moved, and the cards are read again for an edit; it goes from the page: the second has its number then
        page.evaluate(() => { asked.length = 0; order.name = "Moved"; list().moveCard(0, "done"); return true })
        page.waitFor(() => asked.includes("POST /move") && !list().posts)
        page.evaluate(() => { list().rowsChanged("list"); return true })
        page.waitFor(() => idle() && board().includes("Two of Moved"))
        same.push(remark(page, "T2"))
        page.evaluate(() => { asked.length = 0; tasks.shift(); type("Edit", "Third"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Third")
        const gone = page.evaluate(() => [asked.join(), board()]).concat(remark(page, "T2"))
        // the cursor is in the second as another card comes before it
        remark(page, "T2", "half")
        page.evaluate(() => { asked.length = 0; order.name = "Fourth"; tasks.unshift({ id: "T0", name: "Zero", stage: "todo", at: "" }); moqui.inPlace.reload(vm.activeContainers.Panel); return true })
        page.waitFor(() => text("Title") === "Fourth" && idle())
        page.evaluate(() => new Promise((done) => setTimeout(() => done(true), 50)))
        const cursor = page.evaluate(() => { const card = document.activeElement.closest(".m-board-card"); return [board(), card && card.querySelector(".cell").dataset.task, document.activeElement.value] })
        return { before, same, gone, cursor }
    },
    then({ before, same, gone, cursor }) {
        cursor == ["todo:Zero of Fourth,Two of Fourth done:", "T2", "half"]
        before == "todo:One of First,Two of First done:"
        same == ["POST /save,Order.qvt?orderId=O1&tab=lines,Panel.qvt", "todo:One of Second,Two of Second done:", true, 0, "half a remark", "half a remark"]
        gone == ["POST /save,Order.qvt?orderId=O1&tab=lines,Panel.qvt", "todo:Two of Third done:", "half a remark"]
    }
})

feature("a view whose rows were read on their own is read again when the page was drawn in place: a tree, and a board, whose cards are their records' and not their numbers'", {
    when() {
        const page = viewsPage("window.shown='list';")
        const seen = []
        for (const view of ["tree", "board"]) {
            page.evaluate((view) => { list().setView(view); return true }, view)
            page.waitFor((view) => document.getElementById("Tasks_views").dataset.view === view && idle(), { arg: view })
            remark(page, "T2", "half a remark")
            page.evaluate((view) => { asked.length = 0; type("Edit", "After " + view); return true }, view)
            pressed(page, "Save", 4)
            page.waitFor((view) => idle() && Array.from(document.querySelectorAll(".cell")).every((el) => el.textContent.endsWith("After " + view)), { arg: view })
            seen.push(page.evaluate(() => asked.slice(1).map((one) => one.replace(/\?.*(Tasks)|\?.*/, " $1").trim()).join()), remark(page, "T2"))
        }
        // the cells of a card stay while a dialog is open: with their record, not with its number
        page.evaluate(() => { asked.length = 0; named("Why").click(); tasks.unshift({ id: "T0", name: "Zero", stage: "todo" }); type("Edit", "Below"); return true })
        pressed(page, "Save", 4)
        page.waitFor(() => document.querySelectorAll(".m-board-card").length === 3)
        const cards = page.evaluate(() => Array.from(document.querySelectorAll(".m-board-card"), (card) => list().boardItems[card.dataset.index].row.id + " " + card.querySelector(".cell").dataset.task).join())
        return { seen, cards }
    },
    then({ seen, cards }) {
        cards == "T0 T0,T1 T1,T2 T2"
        seen == ["Order.qvt,Panel.qvt,Order.qvt Tasks.tree", "half a remark", "Order.qvt,Panel.qvt,Order.qvt Tasks.board", "half a remark"]
    }
})

feature("a card moved while the page is on its way stays where it was put, and the page is asked for again", {
    when() {
        const page = viewsPage()
        page.evaluate(() => { window.hold = new Promise((done) => { window.release = done }); type("Edit", "Second"); named("Save").click(); return true })
        page.waitFor(() => asked.includes("Order.qvt?orderId=O1&tab=lines"))
        page.evaluate(() => { holding = true; list().moveCard(0, "done"); return true })
        page.waitFor(() => held.length === 1)
        // the page's answer, from before the move, comes before that of the move
        page.evaluate(() => { const go = release; hold = null; go(); return new Promise((done) => setTimeout(() => done(true), 80)) })
        const waits = page.evaluate(() => [text("Title"), board()])
        page.evaluate(() => { holding = false; held[0](); return true })
        page.waitFor(() => idle() && text("Title") === "Second")
        return { waits, moved: page.evaluate(() => [asked.filter((one) => one.startsWith("Order")).length, board()]) }
    },
    then({ waits, moved }) {
        waits == ["First", "todo:Two of First done:One of First"]
        moved == [2, "todo:Two of Second done:One of Second"]
    }
})

feature("a page on its way is drawn after a drag whose end does not come: its view was left, the button was let go elsewhere, or it lasts too long", {
    when() {
        const page = viewsPage()
        page.waitFor(() => (list().sortables || []).length === 2)
        const seen = []
        const save = (name, setup) => {
            page.evaluate(setup)
            page.evaluate((name) => { asked.length = 0; type("Edit", name); return true }, name)
            page.evaluate(() => { named("Save").click(); return true })
            page.waitFor((name) => text("Title") === name && idle(), { arg: name, timeout: 5 })
            seen.push(name)
        }
        save("Left", () => {
            const [first] = list().sortables
            first.options.onStart({ item: document.querySelector(".m-board-card"), from: first.el })
            list().setView("tree")
            return true
        })
        page.waitFor(() => !!document.querySelector(".m-list-tree"))
        const press = () => {
            list().setView("calendar")
            list().onEventDown({ button: 0, clientX: 5, clientY: 5, target: document.body, currentTarget: document.body }, list().events[0], "move")
            return true
        }
        page.evaluate(press)
        save("Elsewhere", () => { window.dispatchEvent(new PointerEvent("pointermove", { pointerType: "mouse", buttons: 0 })); return true })
        page.evaluate(() => { moqui.inPlace.WAIT = 150; return true })
        page.evaluate(press)
        save("Long", () => true)
        return { seen, waited: page.evaluate(() => list().underWay()) }
    },
    then({ seen, waited }) {
        seen == ["Left", "Elsewhere", "Long"]
        waited == false
    }
})

feature("a row moved in a tree while the page is on its way does not hold it up until the user leaves the field they are in: a move that is saved is in the page asked for again, one that waits for the list's rows goes on from the page's, which is read again with it", {
    when() {
        const out = {}
        for (const by of ["told", "saved"]) {
            const page = viewsPage("window.rowsUrl='';")
            page.evaluate(() => { list().setView("tree"); return true })
            page.waitFor(() => !!list().$refs.tree && list().$refs.tree.whole)
            page.evaluate((by) => {
                window.hold = new Promise((done) => { window.release = done })
                order.name = "Second"
                if (by === "told") moqui.inPlace.reload(vm.activeContainers.Panel); else { type("Edit", "Second"); named("Save").click() }
                return true
            }, by)
            page.waitFor(() => asked.some((one) => one.startsWith("Order")))
            page.evaluate(() => { hold = null; holding = true; type("Note", "half a note"); list().treeChange({ view: "tree", key: "T2", parent: "T1", above: [] }); return true })
            // posted at once, or once the page has the rows after the save
            if (by === "told") page.waitFor(() => held.length === 1)
            page.evaluate(() => { release(); return new Promise((done) => setTimeout(() => done(true), 80)) })
            page.waitFor(() => held.length === 1, { timeout: 5 })
            const waits = page.evaluate(() => { const now = text("Title"); tasks[1].up = "T1"; holding = false; held[0](); return now })
            page.waitFor(() => text("Title") === "Second" && !list().posts, { timeout: 5 })
            out[by] = page.evaluate((waits) => [waits, input("Note").value, document.activeElement === input("Note"), went.join(), asked.filter((one) => one.startsWith("Order")).length, (list().laneQueue ? list().laneQueue.changes : []).length], waits)
        }
        return out
    },
    then({ told, saved }) {
        told == ["First", "half a note", true, "", 2, 0]
        // the page is read again with the move
        saved == ["Second", "half a note", true, "", 2, 0]
    }
})

feature("the rows a board and a calendar ask for apart are read again with the page, a row moved there does not go back meanwhile, and the open card of an event stays with its event", {
    when() {
        const page = viewsPage("window.apart=true;")
        page.waitFor(() => board().includes("Three"))
        page.evaluate(() => { list().moveCard(list().boardItems.find((item) => item.row.id === "T3").index, "done"); return true })
        page.waitFor(() => asked.includes("POST /move") && !list().posts)
        page.evaluate(() => { window.boards = []; new MutationObserver(() => boards.push(board())).observe(document.querySelector(".m-board"), { childList: true, subtree: true, characterData: true }); asked.length = 0; type("Edit", "Second"); return true })
        pressed(page, "Save", 4)
        page.waitFor(() => text("Title") === "Second")
        const cards = page.evaluate(() => [asked.filter((one) => one === "all").length, board(), boards.length > 0 && boards.every((one) => one.endsWith("done:Three"))])
        page.evaluate(() => { list().setView("calendar"); list().calMode = "list"; list().anchor = Math.floor(Date.UTC(2026, 11, 1) / 86400000); return true })
        page.waitFor(() => document.querySelectorAll(".m-cal-agenda-item").length === 3)
        page.evaluate(() => { document.querySelectorAll(".m-cal-agenda-item")[1].click(); return true })
        page.waitFor(() => !!document.querySelector(".m-cal-pop .cell"))
        remark(page, "T2", "half a remark")
        // the first event is gone, so this one has its number
        page.evaluate(() => { asked.length = 0; tasks.shift(); type("Edit", "Third"); return true })
        pressed(page, "Save", 4)
        page.waitFor(() => text("Title") === "Third" && document.querySelectorAll(".m-cal-agenda-item").length === 2)
        return { cards, open: page.evaluate(() => [document.querySelector(".m-cal-pop .cell").textContent, document.querySelectorAll(".q-menu").length]).concat(remark(page, "T2")) }
    },
    then({ cards, open }) {
        cards == [1, "todo:One of Second,Two of Second done:Three", true]
        open == ["Two of Third", 1, "half a remark"]
    }
})

feature("a save in the pane beside a board draws the page and the pane in place, and one in a calendar's quick create closes it and shows the event", {
    when() {
        const page = viewsPage()
        page.setViewport(1400, 900)
        page.evaluate(() => { list().setPeek(true); list().peekSelect("T2"); return true })
        page.waitFor(() => text("TaskName") === "Two" && idle())
        remark(page, "T1", "half a remark")
        page.evaluate(() => { document.querySelector("#Task").mine = true; type("Task", "Renamed"); return true })
        pressed(page, "Save task", 4)
        page.waitFor(() => text("TaskName") === "Renamed" && board().includes("Renamed") && idle())
        const pane = page.evaluate(() => [board(), !!document.querySelector("#Task").mine, went.length]).concat(remark(page, "T1"))
        page.evaluate(() => { list().setView("calendar"); list().calMode = "list"; list().openCreate({ zone: "month", start: Date.UTC(2026, 11, 4) / 60000, end: Date.UTC(2026, 11, 5) / 60000 }, null); return true })
        page.waitFor(() => !!document.querySelector(".q-dialog input[name=name]"))
        page.evaluate(() => { const el = document.querySelector(".q-dialog input[name=name]"); el.value = "New one"; el.dispatchEvent(new Event("input", { bubbles: true })); named("Create").click(); return true })
        page.waitFor(() => idle() && !document.querySelector(".q-dialog") && Array.from(document.querySelectorAll(".m-cal-agenda-item")).some((el) => el.textContent.includes("New one")))
        return { pane, went: page.evaluate(() => went.length) }
    },
    then({ pane, went }) {
        pane == ["todo:One of First,Renamed of First done:", true, 0, "half a remark"]
        went == 0
    }
})

// The same with lanes in place of the board and the others. Each change of the order needs the version there is (a hash of a file) and makes
// another; the status says how many there were. The address gets what is in added with the answer of a save.
const LANES = VIEWS.replace("[&quot;list&quot;,&quot;board&quot;,&quot;calendar&quot;,&quot;tree&quot;]", "[&quot;list&quot;,&quot;lanes&quot;]")
    .replace("window.shown='board';", "window.shown='lanes';window.version=1;window.moves=[];window.added='';").replace("tree:'tree'})[view]", "tree:'tree',lanes:'lane'})[view]")
    .replace("const settings=()=>'", "const settings=()=>' :lanes=\"'+lit({laneField:'stage',titleField:'name',keyFields:['id'],transition:'/move',createTransition:'/create',columns:[{value:'todo',label:'To do'},{value:'done',label:'Done'},{value:'hold',label:'On hold'}],parameters:{version}})+'\"")
    .replace("taskList()+'", `taskList()+'<m-dynamic-dialog id="Add" url="/apps/Add?version='+version+'" button-text="Add one"></m-dynamic-dialog>'+'`)
    .replace("'/apps/Task.qvt':", "'/apps/Add.qvt':()=>'<i id=\"AddVersion\">'+asked[asked.length-1].split('version=')[1]+'</i>','/apps/Task.qvt':")
    .replace("orderId:\\'O1\\',name:\\''", "orderId:\\'O1\\',version:\\''+version+'\\',name:\\''")
    .replace('action="/hold"', "action=\"/hold\" :fields-initial=\"{version:\\''+version+'\\'}\"")
    .replace("'/save':()=>{", "'/save':()=>{if(window.body.get('version')!==String(version))return {errors:['Changed meanwhile']};version++;").replace("return '/apps/Order?orderId=O1';},'/note'", "return '/apps/Order?orderId=O1'+added;},'/note'")
    .replace("'/move':()=>{const task=", "'/move':()=>{const body=window.body;moves.push([body.get('id'),body.get('stage'),body.get('previousSiblingId'),body.get('version')].join(':'));if(body.get('version')!==String(version))return {errors:['Changed meanwhile']};version++;order.status='After '+moves.length;const from=tasks.findIndex((one)=>one.id===body.get('id')),[one]=tasks.splice(from,1);tasks.splice(tasks.findIndex((other)=>other.id===body.get('previousSiblingId'))+1,0,one);const task=")
    .replace("const to=answers[at.pathname]();", "const to=answers[at.pathname]();if(to&&to.errors)return new Response(JSON.stringify(to),{headers:{'Content-Type':'application/json'}});")
    .replace("window.vm=moqui", "Object.assign(moqui.laneTimes,window.times||{PAUSE:150,SOON:50});window.steps=()=>Array.from(document.querySelectorAll('[data-lane-step]'),(card)=>card.dataset.laneStep+':'+card.dataset.lane).join(' ');window.put=(key,lane,at)=>{list().$refs.lanes.place(key,lane,at);return true;};window.vm=moqui")
const lanesPage = (setup) => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(LANES.replace("window.rowsUrl='/apps/Order';", "window.rowsUrl='/apps/Order';" + (setup || "")))
    page.waitFor(() => text("PanelText") === "Open" && idle() && !!list())
    page.evaluate(() => { list().setView("lanes"); return true })
    page.waitFor(() => !!steps())
    page.evaluate(() => { asked.length = 0; document.querySelector(".m-list-lanes").mine = true; return true })
    return page
}

feature("a save while lanes show draws the page in place, with a parameter more in its address; the steps moved meanwhile stay where they were put and are saved in turn, each from the rows and the version there are then, and the page follows them though the user is in a field", {
    when() {
        const out = {}
        // the rows of the lanes are read on their own, or come only with the page
        for (const by of ["rows", "page"]) {
            const page = lanesPage(by === "rows" ? "" : "window.rowsUrl='';")
            remark(page, "T2", "half a remark")
            page.evaluate(() => { added = "&rootId=R1"; window.hold = new Promise((done) => { window.release = done }); type("Edit", "Second"); named("Save").click(); return true })
            page.waitFor(() => asked.some((one) => one.startsWith("Order")))
            page.evaluate(() => { put("T1", "done", 2); put("T2", "hold", 0); type("Note", "half a note"); return true })
            const waits = page.evaluate(() => [text("Title"), steps(), moves.length].join())
            page.evaluate(() => { hold = null; release(); return true })
            page.waitFor(() => text("Status") === "After 2" && idle() && !list().laneQueue.changes.length, { timeout: 5 })
            out[by] = page.evaluate((waits) => [waits, steps(), moves.join(" "), document.querySelector(".m-list-lanes").mine === true, went.join(), input("Note").value, document.activeElement === input("Note"), vm.currentParameters.rootId, document.body.innerText.includes("not saved")], waits).concat(remark(page, "T2"))
        }
        return out
    },
    then({ rows, page }) {
        rows == ["First,T2:hold T1:done,0", "T2:hold T1:done", "T1:done:T2:2 T2:hold::3", true, "", "half a note", true, "R1", false, "half a remark"]
        page == rows
    }
})

feature("a form refused for the version from before a move has the present one once the page is drawn in place, with what was typed in it, and is sent again", {
    when() {
        const page = lanesPage()
        page.allowProblems(/Changed meanwhile/)
        page.evaluate(() => { type("Edit", "Mine"); moqui.watch.typedAt = Date.now() + 60000; return put("T1", "done", 2) })
        page.waitFor(() => moves.length === 1 && !list().laneQueue.changes.length)
        page.evaluate(() => { named("Save").click(); return true })
        page.waitFor(() => asked.filter((one) => one === "POST /save").length === 1 && document.body.innerText.includes("Changed meanwhile"))
        page.evaluate(() => { moqui.watch.typedAt = 0; return true })
        page.waitFor(() => text("Status") === "After 1" && idle(), { timeout: 5 })
        const again = page.evaluate(() => [input("Edit").value, document.querySelector(".m-list-lanes").mine === true, went.join()].join())
        page.evaluate(() => { named("Save").click(); return true })
        page.waitFor(() => text("Title") === "Mine", { timeout: 5 })
        return { again, steps: page.evaluate(() => steps()) }
    },
    then({ again, steps }) {
        again == "Mine,true,"
        steps == "T2:todo T1:done"
    }
})

feature("a dialog beside the list opened while a step is saved has the version from after it: the page is drawn at once for it, and the dialog stays", {
    when() {
        const page = lanesPage("window.holding=true;window.times={PAUSE:60000,SOON:50};")
        page.evaluate(() => { put("T1", "done", 2); named("Add one").click(); return true })
        page.waitFor(() => held.length === 1 && !!document.querySelector(".q-dialog"))
        const before = page.evaluate(() => asked.filter((one) => one.startsWith("Add")).length)
        page.evaluate(() => { held[0](); return true })
        page.waitFor(() => !!document.querySelector(".q-dialog #AddVersion"), { timeout: 5 })
        return { before, after: page.evaluate(() => [text("AddVersion"), text("Status"), document.querySelectorAll(".q-dialog").length, asked.filter((one) => one.startsWith("Add")).length, steps()]) }
    },
    then({ before, after }) {
        before == 0
        after == ["2", "After 1", 1, 1, "T2:todo T1:done"]
    }
})

feature("a dialog of the page that is open keeps the version it was opened with, though the page is drawn under it for a move and has what another person saved meanwhile", {
    when() {
        const page = lanesPage("window.holding=true;window.shown='list';")
        const hold = () => page.evaluate(() => { const form = moqui.screenForms.find((one) => one.$el.isConnected && one.$attrs.name === "Hold"); return form && form.fields.version })
        remark(page, "T2", "half a remark")
        page.evaluate(() => { put("T1", "done", 2); named("Put on hold").click(); return true })
        page.waitFor(() => held.length === 1 && !!document.querySelector(".q-dialog"))
        const opened = hold()
        // the move is saved, and then what somebody else did
        page.evaluate(() => { held[0](); return true })
        page.waitFor(() => moves.length === 1 && !list().laneQueue.changes.length)
        page.evaluate(() => { version = 7; order.status = "Theirs"; order.name = "Now"; return true })
        page.waitFor(() => text("Status") === "Theirs" && idle(), { timeout: 5 })
        const open = hold()
        // the cards are made anew once the dialog is closed, long after the page was drawn
        page.evaluate(() => { moqui.watch.now = () => Date.now() + 10000; return true })
        page.press("Escape")
        page.waitFor(() => document.querySelector('.cell[data-task="T2"]').textContent === "Two of Now", { timeout: 5 })
        return { opened, open, steps: page.evaluate(() => steps()), typed: remark(page, "T2") }
    },
    then({ opened, open, steps, typed }) {
        opened == "1"
        open == "1"
        steps == "T2:todo T1:done"
        typed == "half a remark"
    }
})

feature("a step added in the lanes' own dialog shows in the page drawn in place, and the step it was put after has the focus", {
    when() {
        const page = lanesPage()
        page.evaluate(() => { list().$refs.lanes.openCreate("todo", "T2"); return true })
        page.waitFor(() => !!document.querySelector(".q-dialog input[name=name]"))
        page.evaluate(() => { const el = document.querySelector(".q-dialog input[name=name]"); el.value = "New one"; el.dispatchEvent(new Event("input", { bubbles: true })); el.closest(".q-dialog").querySelector("button[type=submit]").click(); return true })
        page.waitFor(() => steps().includes("T4") && idle() && !document.querySelector(".q-dialog") && !!document.activeElement.dataset.laneStep, { timeout: 5 })
        return { shown: page.evaluate(() => [steps(), document.activeElement.dataset.laneStep, document.querySelector(".m-list-lanes").mine === true, went.length]) }
    },
    then({ shown }) {
        shown == ["T1:todo T2:todo T4:todo", "T2", true, 0]
    }
})
