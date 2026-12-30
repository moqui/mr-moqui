// Was js/WebrootVue.qvt.views.test.js.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.
spec({ server: false, timeout: 60 })

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootVue.qvt.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVue.qvt.views.page.js",
})

// From WebrootVue.qvt.htmlview.spec.js, merged here to share a spec run.
// Was js/WebrootVue.qvt.htmlview.test.js.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootVue.qvt.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVue.qvt.htmlview.page.js",
})

// The rows of a view (docs/ui/Qvt-Client.md, "The rows of a view"): the page has the list, and a view's rows come when it is picked. A
// request for rows waits for answers[n](html), and a save, while window.hold, for held[n]().
const viewsPage = () => {
    const page = browser.newPage({ settleAfterAction: false })
    page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css">
        <style>.q-icon{width:1em;overflow:hidden}</style></head><body><div id="app">
            <m-list-views v-if="here" ref="views" id="Items_views" form-name="Items" form-location="/Items#Items" :views="['list','board','tree']"
                    :rows="[{id:'I1',name:'One',stage:'todo'},{id:'I2',name:'Two',stage:'todo'}]"
                    :board="{groupField:'stage',titleField:'name',keyFields:['id'],transition:'/apps/x/move',columns:[{value:'todo',label:'To do'},{value:'done',label:'Done'}]}"
                    :tree="{parentField:'parentId',keyFields:['id'],columns:[{fields:['name'],label:'Name'}],rollups:[]}"
                    :reload="() => { reloads++; }" shown="list" chosen="list" rows-url="/apps/x/Items" rows-form="Items">
                <m-checkbox-set :key="reloads" :checkbox-count="2" :checkbox-values="['I1','I2']" checkbox-parameter="ids" v-slot="set">
                    <q-checkbox v-for="n in 2" :key="n" v-model="set.checkboxStates[n - 1]" :label="'Row ' + n" :class="'pick-' + n"></q-checkbox></m-checkbox-set>
                <m-editable id="Edit" url="/apps/x/edit" parameter-name="name" widget-type="text-line" label-value="One"></m-editable>
                <m-form v-if="pane" name="Pane" action="/x" :fields-initial="{note:''}" v-slot="formProps">
                    <m-text-line name="note" label="Note" v-model="formProps.fields.note" :fields="formProps.fields"></m-text-line></m-form>
            </m-list-views>
            <m-list-views v-if="two" id="Others_views" form-name="Others" form-location="/Items#Others" :views="['list','board']" :rows="[]" :board="{groupField:'stage',columns:[]}"
                shown="board" chosen="board" rows-url="/apps/x/Items" rows-form="Others"></m-list-views>
        </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
        <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
        window.sent=[]; window.answers=[]; window.links=[]; window.held=[]; window.hold=false; window.signals=[];
        const json={'Content-Type':'application/json'};
        window.fetch=(url,init)=>{const [path,query]=String(url).split('?');const params=Object.fromEntries(new URLSearchParams(query||(path.endsWith('.qvt')&&init.body)||''));
            sent.push({path,params,method:init.method});
            const saved=()=>new Response('{}',{status:200,headers:json});
            if(!path.endsWith('.qvt')) return hold?new Promise((done)=>held.push(()=>done(saved()))):Promise.resolve(saved());
            signals.push(init.signal);
            return new Promise((done)=>answers.push((text)=>done(text?new Response(text,{status:200,headers:{'Content-Type':'text/html','X-Moqui-Qvt':'merged-fragment','X-Moqui-Watch':'1'}})
                :new Response(JSON.stringify({errorCode:404,errors:'The list is gone'}),{status:404,headers:json}))));};
        // the cards of the names, a row's title and a cell only the server's slot has
        window.cards=(names)=>'<m-list-view-rows view="board" :rows="['+names.map((name)=>"{id:'"+name+"',name:'"+name+"',stage:'todo'}").join(',')+
            ']" :board="{groupField:\\'stage\\',titleField:\\'name\\',keyFields:[\\'id\\'],transition:\\'/apps/x/move\\',columns:[{value:\\'todo\\',label:\\'To do\\'},{value:\\'done\\',label:\\'Done\\'}]}">'+
            names.map((name,index)=>'<template v-slot:card_'+index+'><b>'+name+' cell</b></template>').join('')+'</m-list-view-rows>';
        window.tree='<m-list-view-rows view="tree" :rows="[]" :tree="{parentField:\\'parentId\\',keyFields:[\\'id\\'],columns:[{fields:[\\'name\\'],label:\\'Name\\'}],rollups:[]}"></m-list-view-rows>';
        window.look=()=>{const views=document.getElementById('Items_views');return {view:views.dataset.view,
            cards:Array.from(views.querySelectorAll('.m-board-col .m-board-card'),(card)=>card.textContent.trim()),busy:!!views.querySelector('[aria-busy=true]'),
            said:views.querySelector('.m-list-views-said').textContent,chip:(/[0-9]+ selected in the list/.exec(views.textContent)||[''])[0],
            focus:(document.activeElement.closest('button')||{}).id};};
        history.replaceState=(state,title,url)=>{links.push(url);};
        const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,reloads:0,here:true,two:false,pane:false,currentParameters:{view:'list',stage:'open'}};},
            computed:{currentLinkUrl(){return '/qapps/x/Items?'+new URLSearchParams(this.currentParameters);}},methods:{getCsrfToken(){},addNotify(){}}});
        app.use(Quasar);Object.keys(moqui.qvt.components).forEach((name)=>app.component(name,moqui.qvt.components[name]));
        window.vm=moqui.webrootVue=app.mount('#app');
        </script></body></html>`)
    page.waitFor(() => !!(window.vm && document.getElementById("Items_views_board")))
    return page
}

feature("a list's other view is read when it is picked, and the view before it stays until then and when that fails", {
    expect() {
        const page = viewsPage()
        const look = () => page.evaluate(() => look())
        page.locator(".pick-2").click()

        // the list stays until the board's rows are here; a row added since the page is in them
        page.locator("#Items_views_board").click()
        page.waitFor(() => answers.length === 1)
        assert.deepEqual(page.evaluate(() => sent[0]), { path: "/apps/x/Items.qvt", params: { view: "list", stage: "open", moquiListRows: "Items.board" }, method: "GET" })
        const waiting = look()
        assert.deepEqual([waiting.view, waiting.busy, waiting.cards], ["list", true, []])
        page.evaluate(() => { answers[0](cards(["One", "Two", "New"])); return true })
        page.waitFor(() => look().view === "board" && look().cards.length === 3)
        assert.deepEqual(look(), { view: "board", cards: ["One cell", "Two cell", "New cell"], busy: false, said: "Board view", chip: "1 selected in the list",
            focus: "Items_views_board" })
        assert.deepEqual(page.evaluate(() => [links, vm.loading]), [["/qapps/x/Items?view=board&stage=open"], 0])

        // a view that fails: the board stays and the reason shows
        page.allowProblems(/^notification: warning The list is gone at/)
        page.locator("#Items_views_tree").click()
        page.waitFor(() => answers.length === 2)
        page.evaluate(() => { answers[1](null); return true })
        page.waitFor(() => document.body.textContent.includes("The list is gone") && !look().busy)
        assert.deepEqual([look().view, look().cards.length, page.evaluate(() => links.length)], ["board", 3, 1])

        // the rows are kept from view to view, and read again once a row was edited or a card moved; the selection is cleared where it is told
        page.locator("#Items_views_list").click()
        page.locator("#Items_views_board").click()
        page.waitFor(() => look().view === "board")
        assert.equal(page.evaluate(() => sent.length), 2)
        page.locator(".m-list-views-selected .q-chip__icon--remove").click()
        page.waitFor(() => look().chip === "" && look().focus === "Items_views_board")
        assert.equal(page.evaluate(() => document.querySelectorAll("[aria-checked=true]").length), 0)
        page.locator("#Items_views_list").click()
        page.locator("#Edit").click()
        page.locator(".q-popup-edit input").fill("Edited")
        page.keyboard.press("Enter")
        page.waitFor(() => document.getElementById("Edit").textContent === "Edited")
        page.locator("#Items_views_board").click()
        page.waitFor(() => answers.length === 3)
        page.evaluate(() => { answers[2](cards(["Edited"])); return true })
        page.waitFor(() => look().view === "board" && look().cards.join() === "Edited cell")
        page.evaluate(() => { vm.$refs.views.moveCard(0, "done"); return true })
        page.waitFor(() => vm.$refs.views.changes === 2)
        assert.equal(look().view, "board")
        page.locator("#Items_views_list").click()
        page.waitFor(() => look().view === "list" && vm.reloads === 1)
        page.locator("#Items_views_board").click()
        page.waitFor(() => answers.length === 4)
        // another view picked while one is read: the one picked last
        page.locator("#Items_views_tree").click()
        page.waitFor(() => answers.length === 5)
        page.evaluate(() => { answers[3](cards(["Late"])); answers[4](tree); return true })
        page.waitFor(() => look().view === "tree")
        assert.deepEqual(look().cards, [])
    },
})

feature("the rows of a view read on their own are read again when Entity Watch tells of a change to them", {
    expect() {
        const page = viewsPage()
        // nothing to answer, which expect would take for a condition not met
        const run = (fn) => { page.evaluate(fn) }
        run(() => moqui.loadScript("/js/WebrootWatch.js", null, () => !!moqui.watch))
        page.waitFor(() => !!moqui.watch)
        run(() => {
            Object.assign(moqui.watch, { on: true, tab: "t", random: () => 0, LOOK: 20 })
            window.parts = () => Array.from(moqui.watch.parts.values())
            window.told = () => { const part = parts()[0]; part.step = 0; moqui.watch.tell(part, { scope: part.id, load: part.load, changed: true, records: [] }, 0) }
        })
        page.locator("#Items_views_board").click()
        page.waitFor(() => answers.length === 1)
        run(() => answers[0](cards(["One"])))
        page.waitFor(() => look().view === "board" && parts().length === 1 && parts()[0].live)

        // looked for, then offered and not put in unasked; taken, the rows are read again and the cards stay until they are here
        run(() => told())
        page.waitFor(() => answers.length === 2)
        run(() => answers[1](cards(["One", "Two"])))
        page.waitFor(() => moqui.watch.state.lists === 1)
        assert.deepEqual(page.evaluate(() => look().cards), ["One cell"])
        run(() => moqui.watch.apply({ lists: true }))
        page.waitFor(() => answers.length === 3)
        assert.deepEqual(page.evaluate(() => look().cards), ["One cell"])
        run(() => answers[2](cards(["One", "Two"])))
        page.waitFor(() => look().cards.length === 2)

        // while the list shows nothing is asked; picked again, the board is read anew
        page.locator("#Items_views_list").click()
        page.waitFor(() => look().view === "list")
        run(() => told())
        page.waitFor(() => parts().length === 0)
        assert.equal(page.evaluate(() => answers.length), 3)
        page.locator("#Items_views_board").click()
        page.waitFor(() => answers.length === 4)
        // told of a change while the list still shows and the rows are on their way: they are watched all the same
        assert.equal(page.evaluate(() => parts().length), 1)
        run(() => parts()[0].vm.watchTake())

        // a card with a form, and one below the list as its pane has: only the card's is made anew with the rows, and only its text
        // is kept; a stamp a form would send is read again without a word
        const dialog = (stamp) => `<m-list-view-rows view="board" :rows="[{id:'I1',name:'One',stage:'todo'}]" :board="{groupField:'stage',titleField:'name',keyFields:['id'],` +
            `columns:[{value:'todo',label:'To do'}]}"><template v-slot:card_0><b>One cell</b><m-form name="Card" action="/x" :fields-initial="{note:'',stamp:'${stamp}'}" v-slot="formProps">` +
            `<m-text-line name="note" label="Note" v-model="formProps.fields.note" :fields="formProps.fields"></m-text-line></m-form></template></m-list-view-rows>`
        run(() => { answers[3](cards(["Two"])) })
        page.waitFor(() => look().cards.length === 1 && parts().length === 1 && parts()[0].live)
        run(() => told())
        page.waitFor(() => answers.length === 5)
        page.evaluate((text) => { answers[4](text); return true }, dialog("1"))
        page.waitFor(() => moqui.watch.state.lists === 1)
        run(() => moqui.watch.apply({ lists: true }))
        page.waitFor(() => answers.length === 6)
        page.evaluate((text) => { answers[5](text); return true }, dialog("1"))
        page.waitFor(() => !!document.querySelector(".m-board-card input[name=note]") && parts()[0].live)
        run(() => { vm.pane = true })
        run(() => { window.write = (text) => moqui.watch.forms().forEach((form) => { form.watchTouched_ = true; form.fields.note = text }) })
        page.waitFor(() => moqui.watch.forms().length === 2)
        run(() => { write("typed") })
        assert.deepEqual(page.evaluate(() => moqui.watch.keepOf(parts()[0]).map((item) => item.formName)), ["Card"])
        run(() => { write("") })
        run(() => told())
        page.waitFor(() => answers.length === 7)
        page.evaluate((text) => { answers[6](text); return true }, dialog("2"))
        page.waitFor(() => answers.length === 8)
        assert.equal(page.evaluate(() => moqui.watch.state.lists), 0)
        run(() => { answers[7](cards(["Two"])) })

        // gone with the list
        page.waitFor(() => look().cards.join() === "Two cell" && parts().length === 1)
        run(() => { vm.here = false })
        page.waitFor(() => parts().length === 0)
    },
})

feature("while a menu of a card is open its cells stay as they are, whole, with their record, also when another is at its place by then", {
    expect() {
        const page = viewsPage()
        const run = (fn) => { page.evaluate(fn) }
        run(() => moqui.loadScript("/js/WebrootWatch.js", null, () => !!moqui.watch))
        page.waitFor(() => !!moqui.watch)
        run(() => { Object.assign(moqui.watch, { on: true, tab: "t", random: () => 0, LOOK: 20 }) })
        page.locator("#Items_views_board").click()
        page.waitFor(() => answers.length === 1)
        run(() => answers[0](cards(["One"])))
        page.waitFor(() => look().cards.join() === "One cell")
        run(() => { const menu = document.createElement("div"); menu.className = "q-menu"; menu.id = "Open"; document.body.appendChild(menu) })
        run(() => { moqui.watch.apply({ lists: true }); Array.from(moqui.watch.parts.values())[0].vm.watchTake() })
        page.waitFor(() => answers.length === 2)
        page.evaluate(() => { document.querySelector(".m-board-card").firstElementChild.mine = true; return true })
        run(() => answers[1](cards(["Two", "One"])))
        page.waitFor(() => look().cards.length === 2)
        const mine = () => page.evaluate(() => look().cards.join() + " " + Array.from(document.querySelectorAll(".m-board-card"), (card) => !!card.firstElementChild.mine).join())
        page.evaluate(() => new Promise((done) => setTimeout(() => done(true), 700)))
        const open = mine()
        run(() => document.getElementById("Open").remove())
        page.waitFor(() => !Array.from(document.querySelectorAll(".m-board-card")).some((card) => card.firstElementChild.mine))
        assert.deepEqual([open, mine()], ["Two cell,One cell false,true", "Two cell,One cell false,false"])
    },
})

feature("a list made anew from the page's first answer is at the view the user picked since", {
    expect() {
        const page = viewsPage()
        // nothing to answer, which expect would take for a condition not met
        const run = (fn) => { page.evaluate(fn) }
        // the page was asked for with view=list, which chosen says; its parameters have the view picked by now
        run(() => { vm.here = false; vm.currentParameters = { view: "board", stage: "open" } })
        page.waitFor(() => !document.getElementById("Items_views"))
        run(() => { vm.here = true })
        page.waitFor(() => answers.length === 1)
        assert.equal(page.evaluate(() => sent[0].params.moquiListRows), "Items.board")
    },
})

feature("a change saved after another view was picked is in that view, and pressing the shown view ends the read of another", {
    expect() {
        const page = viewsPage()
        // the features above click with the mouse, which takes its time
        const pick = (name) => page.evaluate((name) => { const button = document.getElementById("Items_views_" + name); button.focus(); button.click(); return true }, name)
        const answer = (count, view) => {
            page.waitFor((count) => answers.length === count, { arg: count })
            page.evaluate(({ count, view }) => { answers[count - 1](view === "tree" ? tree : cards(["One"])); return true }, { count, view })
            page.waitFor((view) => look().view === view && !look().busy, { arg: view })
        }
        const move = () => page.evaluate(() => { held.length = 0; hold = true; vm.$refs.views.moveCard(0, "done"); return true })
        const saved = () => page.evaluate(() => { hold = false; held[0](); return true })
        const last = () => page.evaluate(() => sent[sent.length - 1])

        // a card moved, then the list picked: read again once the move is saved, and its selection is gone with its rows
        page.locator(".pick-2").click()
        pick("board")
        answer(1, "board")
        move()
        pick("list")
        page.waitFor(() => look().view === "list")
        assert.equal(page.evaluate(() => vm.reloads), 0)
        saved()
        page.waitFor(() => vm.reloads === 1)
        pick("board")
        answer(2, "board")
        assert.equal(page.evaluate(() => look().chip), "")

        // a view never read waits for the move, so its rows have it
        move()
        pick("tree")
        // a view that did not wait is asked for as it is picked
        page.evaluate(() => new Promise((done) => setTimeout(() => done(true), 30)))
        assert.equal(page.evaluate(() => answers.length), 2)
        saved()
        answer(3, "tree")
        // one already read shows at once, and is read again once the move is saved
        pick("board")
        answer(4, "board")
        pick("tree")
        answer(4, "tree")
        pick("board")
        move()
        pick("tree")
        page.waitFor(() => look().view === "tree" && !look().busy)
        saved()
        answer(5, "tree")
        // a value edited in the list while the board is read, and saved before its rows come: they are read once more
        pick("list")
        pick("board")
        page.waitFor(() => answers.length === 6)
        page.locator("#Edit").click()
        page.locator(".q-popup-edit input").fill("Edited")
        page.keyboard.press("Enter")
        page.waitFor(() => document.getElementById("Edit").textContent === "Edited")
        page.evaluate(() => { answers[5](cards(["One"])); return true })
        answer(7, "board")
        pick("tree")
        answer(8, "tree")

        // the shown view pressed while another is read: the read ends, and nothing of the other is kept
        const kept = () => page.evaluate(() => [sessionStorage.getItem("moqui.LIST_VIEW_/Items#Items"), links.length, vm.loading])
        const before = kept()
        page.evaluate(() => { vm.$refs.views.rowsChanged("tree"); return true })
        pick("board")
        page.waitFor(() => answers.length === 9)
        pick("tree")
        page.waitFor(() => signals[8].aborted && !look().busy)
        page.evaluate(() => { answers[8](cards(["Late"])); return new Promise((done) => setTimeout(() => done(true), 30)) })
        assert.equal(page.evaluate(() => look().view), "tree")
        assert.deepEqual([kept(), before[0]], [before, "tree"])

        // a find longer than an address may be is posted
        page.evaluate(() => { vm.currentParameters = { view: "tree", stage: "x".repeat(9000) }; return true })
        pick("board")
        answer(10, "board")
        assert.deepEqual([last().method, last().path, last().params.moquiListRows, last().params.stage.length], ["POST", "/apps/x/Items.qvt", "Items.board", 9000])

        // with another list on the page the view goes in a parameter of this list's own
        page.evaluate(() => { vm.currentParameters = { view: "board" }; vm.two = true; return true })
        page.waitFor(() => !!document.getElementById("Others_views"))
        pick("list")
        page.waitFor(() => look().view === "list")
        assert.equal(page.evaluate(() => links[links.length - 1]), "/qapps/x/Items?view=board&Items_view=list")

        // the page left while a view is read: the request ends, and the loading bar with it
        page.evaluate(() => { vm.$refs.views.rowsChanged("list"); return true })
        pick("tree")
        page.waitFor(() => answers.length === 11 && vm.loading === 1)
        page.evaluate(() => { vm.here = false; return true })
        page.waitFor(() => signals[10].aborted && vm.loading === 0)
    },
})
