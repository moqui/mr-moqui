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

// The rows of a view (docs/ui/Qvt-Client.md, "The rows of a view"): the page has the list, and a view's rows come when it is picked.
feature("a list's other view is read when it is picked, and the view before it stays until then and when that fails", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css">
            <style>.q-icon{width:1em;overflow:hidden}</style></head><body><div id="app">
                <m-list-views ref="views" id="Items_views" form-name="Items" form-location="/Items#Items" :views="['list','board','tree']"
                        :rows="[{id:'I1',name:'One',stage:'todo'},{id:'I2',name:'Two',stage:'todo'}]"
                        :board="{groupField:'stage',titleField:'name',keyFields:['id'],transition:'/apps/x/move',columns:[{value:'todo',label:'To do'},{value:'done',label:'Done'}]}"
                        :tree="{parentField:'parentId',keyFields:['id'],columns:[{fields:['name'],label:'Name'}],rollups:[]}"
                        :reload="() => { reloads++; }" shown="list" chosen="list" rows-url="/apps/x/Items" rows-form="Items">
                    <m-checkbox-set :checkbox-count="2" :checkbox-values="['I1','I2']" checkbox-parameter="ids" v-slot="set">
                        <q-checkbox v-for="n in 2" :key="n" v-model="set.checkboxStates[n - 1]" :label="'Row ' + n" :class="'pick-' + n"></q-checkbox></m-checkbox-set>
                    <m-editable id="Edit" url="/apps/x/edit" parameter-name="name" widget-type="text-line" label-value="One"></m-editable>
                </m-list-views>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.sent=[]; window.answers=[]; window.links=[];
            const json={'Content-Type':'application/json'};
            window.fetch=(url,init)=>{const [path,query]=String(url).split('?');const params=Object.fromEntries(new URLSearchParams(query||''));
                sent.push({path,params});
                if(!path.endsWith('.qvt')) return Promise.resolve(new Response('{}',{status:200,headers:json}));
                return new Promise((done)=>answers.push((text)=>done(text?new Response(text,{status:200,headers:{'Content-Type':'text/html','X-Moqui-Qvt':'merged-fragment'}})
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
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,reloads:0,currentParameters:{view:'list',stage:'open'}};},
                computed:{currentLinkUrl(){return '/qapps/x/Items?'+new URLSearchParams(this.currentParameters);}},methods:{getCsrfToken(){},addNotify(){}}});
            app.use(Quasar);Object.keys(moqui.qvt.components).forEach((name)=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        const look = () => page.evaluate(() => look())
        page.waitFor(() => !!(window.vm && document.getElementById("Items_views_board")))
        page.locator(".pick-2").click()

        // the list stays until the board's rows are here; a row added since the page is in them
        page.locator("#Items_views_board").click()
        page.waitFor(() => answers.length === 1)
        assert.deepEqual(page.evaluate(() => sent[0]), { path: "/apps/x/Items.qvt", params: { view: "list", stage: "open", moquiListRows: "Items.board" } })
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
