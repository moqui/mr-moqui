/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// A page updated in place after a save (moqui.inPlace in js/WebrootVue.qvt.js, docs/ui/Qvt-Client.md, Pages updated in place): the real
// components with a stand-in for the server. Its screen is an order with a form, lines with a form each, an in-place field, dialogs and
// a panel that loads its own data.
spec({ server: false, timeout: 60 })

const PAGE = files.read("test/client/pages/WebrootInPlace.html")

const open = (more) => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(PAGE)
    page.waitFor(() => text("PanelText") === "Open")
    page.evaluate(() => { asked.length = 0; document.querySelectorAll("#app *").forEach((el) => { el.mine = true }); return true })
    return page
}
// what is asked of the server until it is quiet, and nothing of the page was made anew but what the save changed
const pressed = (page, label, count) => {
    page.evaluate((label) => { named(label).click(); return true }, label)
    page.waitFor((count) => asked.length >= count && idle(), { arg: count })
}

feature("a save draws what changed in the page that is shown: one request for it, and the rest stays, with what was typed", {
    when() {
        const page = open()
        page.evaluate(() => { type("Note", "half a note"); type("Line_1", "70"); type("Edit", " Second "); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Second" && !named("Save").disabled)
        const saved = page.evaluate(() => ({ asked: asked.join(), went: went.join(), note: input("Note").value, line: input("Line_1").value, name: input("Edit").value,
            key: vm.activeSubscreens[0].$el.querySelector("#Edit") && moqui.watch.forms().find((form) => form.$attrs.id === "Edit").fields.operationKey,
            made: Array.from(document.querySelectorAll("#app *")).filter((el) => !el.mine && !el.closest(".q-ripple")).map((el) => el.id || el.className || el.tagName).join() }))
        // again at once
        page.evaluate(() => { asked.length = 0; type("Edit", "Third"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Third")
        return { saved, third: page.evaluate(() => ({ note: input("Note").value, name: input("Edit").value })) }
    },
    then({ saved, third }) {
        saved.asked == "POST /save,Order.qvt?orderId=O1&tab=lines,Panel.qvt"
        saved.went == ""
        saved.note == "half a note" && saved.line == "70"
        // what the server made of it, and its next key
        saved.name == "Second"
        saved.key == "k2"
        // the panel loaded its own again
        saved.made == "Panel,PanelText"
        third == { note: "half a note", name: "Third" }
    }
})

feature("a dialog closes after its save and the one asked for opens; what was typed in a row stays with its record; an entry form is empty again", {
    when() {
        const page = open()
        page.evaluate(() => { type("Line_1", "70"); return true })
        page.evaluate(() => { named("Put on hold").click(); return true })
        page.waitFor(() => !!named("Hold it"))
        pressed(page, "Hold it", 3)
        page.waitFor(() => !!document.getElementById("Why"))
        const held = page.evaluate(() => ({ box: text("HeldBox"), status: text("Status"), why: text("Why"), dialogs: document.querySelectorAll(".q-dialog").length, panel: text("PanelText"),
            asked: asked.join(), lines: Array.from(document.querySelectorAll(".tbody input")).map((el) => el.value).join(), button: !!named("Put on hold"), url: vm.currentSearch }))
        page.evaluate(() => { vm.activeContainers.WhyDialog.hide(); asked.length = 0; type("Note", "Called"); return true })
        pressed(page, "Add note", 3)
        page.waitFor(() => input("Note").value === "")
        return { held, went: page.evaluate(() => went.join()) }
    },
    then({ held, went }) {
        held.box == "On hold" && held.status == "Held" && held.why == "Held" && held.panel == "Held"
        held.dialogs == 1
        held.asked == "POST /hold,Order.qvt?orderId=O1&tab=lines&_openDialog=WhyDialog,Panel.qvt"
        // L1 went, so L2 is the first line now
        held.lines == "70,9"
        held.button == false
        held.url == "orderId=O1&tab=lines"
        went == ""
    }
})

feature("a field changed in its place shows what the page says after a later save, also when the page was asked for before", {
    when() {
        const page = open()
        page.evaluate(() => { type("Edit", "Second"); window.hold = new Promise((done) => { window.release = done }); named("Save").click(); return true })
        page.waitFor(() => asked.length === 3)
        // answered while the page is on its way, which shows the day before
        page.evaluate(() => { const due = moqui.webrootVue.activeSubscreens[0].$el.querySelector("#Due"); due.click(); return true })
        page.waitFor(() => !!document.querySelector(".q-popup-edit input"))
        page.evaluate(() => { const el = document.querySelector(".q-popup-edit input"); el.value = "Tuesday"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        page.evaluate(() => { named("Save"); Array.from(document.querySelectorAll(".q-popup-edit button")).pop().click(); return true })
        page.waitFor(() => asked.includes("POST /due"))
        page.evaluate(() => { const go = window.release; window.hold = null; go(); return true })
        page.waitFor(() => idle() && text("Title") === "Second")
        return page.evaluate(() => ({ due: text("Due"), asked: asked.join() }))
    },
    then({ due, asked }) {
        due == "Tuesday, week 2"
        asked == "POST /save,Order.qvt?orderId=O1&tab=lines,Panel.qvt,POST /due,Order.qvt?orderId=O1&tab=lines,Panel.qvt"
    }
})

feature("another record, and a screen that does not say so, go the way of any save; a page that gets no answer stays, and can be saved again", {
    when() {
        const page = open()
        page.allowProblems(/no network|Could not connect|TypeError/)
        const same = page.evaluate(() => ["/apps/Order?orderId=O1", "/apps/Order", "/apps/Order?orderId=O1&lines=20", "/apps/Order?orderId=O1&tab=", "/apps/Order?orderId=O2", "/apps/Orders?orderId=O1", "/apps/Order?orderId=O1&tab=money"]
            .map((url) => { const found = moqui.inPlace.same(vm, vm.currentLinkUrl, url); return found ? moqui.objToSearch(found) : "no" }).join())
        page.evaluate(() => { window.down = true; type("Note", "half a note"); type("Edit", "Second"); return true })
        pressed(page, "Save", 2)
        page.waitFor(() => !named("Save").disabled)
        const down = page.evaluate(() => ({ title: text("Title"), note: input("Note").value, went: went.join() }))
        page.evaluate(() => { window.down = false; window.inPlace = false; vm.activeSubscreens[0].searchUsed = null; vm.activeSubscreens[0].loadActive(); return true })
        page.waitFor(() => idle() && text("Title") === "Second")
        page.evaluate(() => { type("Edit", "Third"); named("Save").click(); return true })
        page.waitFor(() => went.length === 1)
        return { same, down, went: page.evaluate(() => went.join()) }
    },
    then({ same, down, went }) {
        // one named with nothing in it is taken away
        same == "orderId=O1&tab=lines,orderId=O1&tab=lines,orderId=O1&tab=lines&lines=20,orderId=O1,no,no,no"
        down == { title: "First", note: "half a note", went: "" }
        went == "/apps/Order?orderId=O1"
    }
})

// the answers say in screenParameters which parameter they take away (an empty one in the response), as the server does
const TAKEN = PAGE.replace("JSON.stringify(to?{screenUrl:to}:{valueText:order.due})", "JSON.stringify({screenUrl:'/apps/Order?orderId=O1',screenParameters:{orderId:'O1',_openDialog:'',[taken]:''},valueText:order.due})")
    .replace("window.asked=[];", "window.asked=[];window.taken='tab';")

feature("a parameter that the answer takes away goes from the page asked for again and from the address, after a form's save and a field's changed in its place; one it does not name stays", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(TAKEN)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const save = (name, taken) => {
            page.evaluate(({ name, taken }) => { asked.length = 0; window.taken = taken; vm.currentParameters = { orderId: "O1", tab: "lines", asOf: "2026-01-01" }; type("Note", "half a note"); type("Edit", name); named("Save").click(); return true }, { name, taken })
            page.waitFor((name) => text("Title") === name && idle(), { arg: name })
            return page.evaluate(() => [asked.find((one) => one.startsWith("Order")), vm.currentSearch, input("Note").value, went.length].join())
        }
        const form = [save("Second", "asOf"), save("Third", "tab")]
        page.evaluate(() => { asked.length = 0; window.taken = "asOf"; vm.currentParameters = { orderId: "O1", tab: "lines", asOf: "2026-01-01" }; document.querySelector("#Due").click(); return true })
        page.waitFor(() => !!document.querySelector(".q-popup-edit input"))
        page.evaluate(() => { const el = document.querySelector(".q-popup-edit input"); el.value = "Tuesday"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        page.evaluate(() => { Array.from(document.querySelectorAll(".q-popup-edit button")).pop().click(); return true })
        page.waitFor(() => asked.some((one) => one.startsWith("Order")) && idle())
        return { form, field: page.evaluate(() => [asked.find((one) => one.startsWith("Order")), vm.currentSearch, went.length].join()),
            // the peek pane is told in the same way
            url: page.evaluate(() => [moqui.inPlace.asked({ screenUrl: "/apps/Task?id=T1", screenParameters: { id: "T1", asOf: "", _openDialog: "" } }), moqui.inPlace.asked({ screenUrl: "/apps/Task" }), moqui.inPlace.asked({ screenParameters: { asOf: "" } }), moqui.inPlace.asked(null)].join("|")) }
    },
    then({ form, field, url }) {
        form == ["Order.qvt?orderId=O1&tab=lines,orderId=O1&tab=lines,half a note,0", "Order.qvt?orderId=O1&asOf=2026-01-01,orderId=O1&asOf=2026-01-01,half a note,0"]
        field == "Order.qvt?orderId=O1&tab=lines,orderId=O1&tab=lines,0"
        url == "/apps/Task?id=T1&asOf=|/apps/Task||"
    }
})

// a page that shows a link once, after the save that made it
const ONCE = PAGE.replace("return '/apps/Order?orderId=O1';},'/note'", "return '/apps/Order?orderId=O1';},'/link':()=>{order.link='https://x.test/secret';return '/apps/Order?orderId=O1';},'/note'")
    .replace("window.asked=[];", "window.asked=[];window.marked=true;window.once=()=>{const link=order.link;order.link=null;return link?'<div'+(marked?' class=\"m-shown-once\"':'')+'><pre id=\"Link\">'+link+'</pre><q-btn icon=\"content_copy\"></q-btn><input type=\"number\" readonly value=\"12.5\"></div>':'';};")
    .replace("'/apps/Order.qvt':()=>'<h1", "'/apps/Order.qvt':()=>once()+'<m-form id=\"MakeLink\" name=\"MakeLink\" action=\"/link\" v-slot=\"f\"><q-btn type=\"submit\" label=\"Make a link\"></q-btn></m-form><h1")
    // the server says so of that answer alone, as it does of the first after a link whose parameters are kept (menuData)
    .replace("const text=pages[at.pathname]();", "const gives=!!order.link;const text=pages[at.pathname]();")
    .replace("?{'X-Moqui-In-Place':'true'}:{})", "?{'X-Moqui-In-Place':'true','X-Moqui-Watch':gives?'once':'1'}:{})")
    .replace("'m-form',", "'m-watch-layer','m-form',").replace('<m-subscreens-active></m-subscreens-active></div>', '<m-subscreens-active></m-subscreens-active><m-watch-layer></m-watch-layer></div>')
const oncePage = () => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(ONCE)
    page.waitFor(() => text("PanelText") === "Open" && idle())
    page.evaluate(() => { asked.length = 0; window.gates = []; window.offered = () => [Array.from(document.querySelectorAll('[data-watch="once"]')).map((el) => el.textContent).join(), text("Title"), text("Link") || ""]; return true })
    return page
}
const orders = (page, count) => page.waitFor((count) => asked.filter((one) => one.startsWith("Order")).length === count, { arg: count })
// a save whose page is held on its way until its gate opens
const gated = (page, label, count) => {
    page.evaluate((label) => { window.hold = new Promise((done) => gates.push(done)); named(label).click(); return true }, label)
    orders(page, count)
}
const gate = (page, at) => page.evaluate((at) => { gates[at](); return new Promise((done) => setTimeout(() => done(text("Link") || ""), 60)) }, at)

feature("what the page shows only once is drawn though another save crossed it, and offered to be copied as the page of now takes it away; the user's own next save does that without a word", {
    when() {
        const out = {}
        const settled = (page) => { page.waitFor(() => idle() && !text("Link") && text("Title") === "Second" && !!document.querySelector('[data-watch="once"]')); return page.evaluate(() => offered().concat(named("Save").disabled, went.length)) }
        // answered without the page, which is asked for again
        const told = oncePage()
        gated(told, "Make a link", 1)
        told.evaluate(() => { order.name = "Second"; type("Note", "half a note"); moqui.inPlace.saves++; hold = new Promise((done) => gates.push(done)); return true })
        const shown = gate(told, 0)
        orders(told, 2)
        gate(told, 1)
        out.told = [shown].concat(settled(told), told.evaluate(() => input("Note").value))
        // two pages that cross, whichever comes first
        for (const order of [[0, 1], [1, 0]]) {
            const page = oncePage()
            gated(page, "Make a link", 1)
            page.evaluate(() => { type("Edit", "Second"); return true })
            gated(page, "Save", 2)
            const first = gate(page, order[0])
            page.evaluate(() => { hold = new Promise((done) => gates.push(done)); return true })
            const second = gate(page, order[1])
            if (order[0]) gate(page, 2)
            out["crossed" + order[0]] = [first, second].concat(settled(page))
        }
        // a component is told of a change; then the dialog is closed, and what it offered is not offered again
        const page = oncePage()
        pressed(page, "Make a link", 3)
        page.waitFor(() => !!text("Link"))
        page.evaluate(() => { order.name = "Second"; return moqui.inPlace.reload(vm.activeContainers.Panel) })
        out.reload = settled(page)
        page.evaluate(() => { document.querySelector('[data-watch="resolve"]').click(); return true })
        page.waitFor(() => !document.querySelector(".q-dialog"))
        // the user's own save
        page.evaluate(() => { asked.length = 0; return true })
        pressed(page, "Make a link", 3)
        page.waitFor(() => !!text("Link"))
        page.evaluate(() => { asked.length = 0; type("Edit", "Third"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Third")
        out.own = page.evaluate(() => new Promise((done) => setTimeout(() => done(offered()), 60)))
        return out
    },
    then({ told, crossed0, crossed1, reload, own }) {
        const link = "https://x.test/secret"
        // the text and what is in a field, without the name of the button's icon
        const copy = link + "\n12.5"
        told == [link, copy, "Second", "", false, 0, "half a note"]
        crossed0 == [link, "", copy, "Second", "", false, 0]
        crossed1 == ["", link, copy, "Second", "", false, 0]
        reload == [copy, "Second", "", false, 0]
        own == ["", "Third", ""]
    }
})

feature("a page with nothing marked as shown only once is drawn as it is now by every answer, though the server says it is not to be asked for again (X-Moqui-Watch: once)", {
    when() {
        const page = oncePage()
        page.evaluate(() => { marked = false; return true })
        pressed(page, "Make a link", 3)
        page.waitFor(() => !!text("Link"))
        page.evaluate(() => { order.name = "Second"; return moqui.inPlace.reload(vm.activeContainers.Panel) })
        page.waitFor(() => text("Title") === "Second" && idle())
        return { shown: page.evaluate(() => offered()) }
    },
    then({ shown }) {
        shown == ["", "Second", ""]
    }
})

// the screen below a parent that shows the record's name over its tabs
const NESTED = PAGE.replaceAll("/apps/Order", "/apps/Rec/Order").replace("currentPathList:['Order']", "currentPathList:['Rec','Order']")
    .replace("const pages={", "const pages={'/apps/Rec.qvt':()=>plainParent?'<!-- Rec --> <div id=\"tabs\"><m-subscreens-tabs></m-subscreens-tabs><m-subscreens-active></m-subscreens-active></div>':'<h2 id=\"Head\">'+order.name+'</h2><m-subscreens-active></m-subscreens-active>',")
    .replace("window.inPlace=true;", "window.inPlace=true;window.parentToo=true;window.plainParent=false;")
    .replace("inPlace&&at.pathname==='/apps/Rec/Order.qvt'", "(at.pathname==='/apps/Rec.qvt'?parentToo:inPlace)")
    .replace("window.vm=moqui", "app.component('m-subscreens-tabs',{template:'<i></i>'});window.vm=moqui")
const nested = (setup) => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(setup ? NESTED.replace("window.plainParent=false;", "window.plainParent=false;" + setup) : NESTED)
    page.waitFor(() => text("PanelText") === "Open" && idle())
    page.evaluate(() => { asked.length = 0; went.length = 0; type("Note", "half a note"); type("Edit", "Second"); document.querySelector("#Note").mine = true; return true })
    return page
}
feature("a parent that shows the record is drawn in place with its page, asked for at the same time; one of only tabs is not asked for; one that does not say so loads as before", {
    when() {
        const both = nested()
        both.evaluate(() => { window.hold = new Promise((resolve) => { window.go = resolve }); return true })
        both.evaluate(() => { named("Save").click(); return true })
        both.waitFor(() => asked.length >= 4)
        const together = both.evaluate(() => asked.slice().sort().join())
        both.waitFor(() => text("Head") === "Second")
        const first = both.evaluate(() => text("Title"))
        both.evaluate(() => { hold = null; go(); return true })
        both.waitFor(() => text("Title") === "Second" && idle())
        const drawn = both.evaluate(() => [input("Note").value, !!document.querySelector("#Note").mine, vm.activeSubscreens.length, went.length].join())
        const tabs = nested("plainParent=true;")
        pressed(tabs, "Save", 3)
        tabs.waitFor(() => text("Title") === "Second")
        const alone = tabs.evaluate(() => [asked.slice().sort().join(), !!document.querySelector("#Note").mine].join())
        const silent = nested("parentToo=false;")
        silent.evaluate(() => { named("Save").click(); return true })
        silent.waitFor(() => went.length > 0)
        return { together, first, drawn, alone, silent: silent.evaluate(() => went.length) }
    },
    then({ together, first, drawn, alone, silent }) {
        together == "Order.qvt?orderId=O1&tab=lines,POST /save,Panel.qvt,Rec.qvt?orderId=O1&tab=lines"
        first == "First"
        drawn == "half a note,true,2,0"
        alone == "Order.qvt?orderId=O1&tab=lines,POST /save,Panel.qvt,true"
        silent == 1
    }
})

// the menu data's levels, each with the subscreen it opens with
const LEVELS = [{ name: "apps", path: "/apps", defaultSubscreen: "Home" }, { name: "Rec", path: "/apps/Rec", defaultSubscreen: "Order" }, { name: "Order", path: "/apps/Rec/Order" }]
feature("a save on a record's default tab that is answered with the record's own screen is drawn in place, and so where the app does not offer that tab; from another tab, or where a condition may choose another, it is gone to", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(NESTED.replace("return '/apps/Rec/Order?orderId=O1';},'/note'", "return '/apps/Rec?orderId=O1';},'/note'"))
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const same = page.evaluate((levels) => {
            window.levels = levels
            window.found = (change, urls) => { vm.navMenuList = JSON.parse(JSON.stringify(levels)); change(vm.navMenuList); return urls.map((url) => { const params = moqui.inPlace.samePage(vm, url); return params ? moqui.objToSearch(params) : "no" }).join() }
            const own = "/apps/Rec?orderId=O1"
            return { plain: found(() => {}, [own, own + "&tab=", "/apps/Rec/Order?orderId=O1", "/apps/Rec?orderId=O2", "/apps?orderId=O1", "/apps/Other?orderId=O1"]),
                over: found((menu) => { menu[0].defaultSubscreen = "Rec" }, ["/apps?orderId=O1"]),
                conditional: found((menu) => { menu[1].defaultConditional = true }, [own, own + "&tab=lines&_openDialog=Why", own + "&tab=lines&more=1"]),
                another: found((menu) => { menu[1].defaultSubscreen = "Files" }, [own]), extra: found((menu) => { menu[2].path += "/7" }, [own]), none: found((menu) => { menu.length = 0 }, [own]) }
        }, LEVELS)
        page.evaluate(() => { found(() => {}, []); asked.length = 0; type("Note", "half a note"); type("Edit", "Second"); return true })
        pressed(page, "Save", 4)
        page.waitFor(() => text("Title") === "Second" && text("Head") === "Second")
        const drawn = page.evaluate(() => [input("Note").value, went.join(), asked.slice().sort().join()].join("|"))
        page.evaluate(() => { found((menu) => { menu[1].defaultSubscreen = "Files" }, []); type("Edit", "Third"); named("Save").click(); return true })
        page.waitFor(() => went.length > 0)
        // the order's own screen has no place for its default tab
        const bare = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        bare.setContent(PAGE.replace("currentPathList:['Order']", "currentPathList:['Order','Lines']"))
        bare.waitFor(() => text("PanelText") === "Open" && idle())
        bare.evaluate(() => { asked.length = 0; vm.navMenuList = [{ name: "Order", path: "/apps/Order", defaultSubscreen: "Lines" }, { name: "Lines", path: "/apps/Order/Lines" }]; type("Note", "half a note"); type("Edit", "Second"); return true })
        pressed(bare, "Save", 3)
        bare.waitFor(() => text("Title") === "Second" || went.length > 0)
        return { same, drawn, another: page.evaluate(() => went.join()), bare: bare.evaluate(() => [input("Note").value, went.join(), asked.filter((one) => one.startsWith("Order")).length].join("|")) }
    },
    then({ same, drawn, another, bare }) {
        same == { plain: "orderId=O1&tab=lines,orderId=O1,orderId=O1&tab=lines,no,no,no", over: "orderId=O1&tab=lines", conditional: "no,orderId=O1&tab=lines&_openDialog=Why,no", another: "no", extra: "no", none: "no" }
        drawn == "half a note||Order.qvt?orderId=O1&tab=lines,POST /save,Panel.qvt,Rec.qvt?orderId=O1&tab=lines"
        another == "/apps/Rec?orderId=O1"
        bare == "half a note||1"
    }
})

// with a read-only form that has no transition, a drop-down whose options depend on another field, and a container at an address of the record
const DEPENDS = PAGE.replace("'<m-dynamic-container id=\"Panel\"", `'<m-form-link id="Info" action="/apps/Order" :fields-initial="{status:\\''+order.status+'\\',find:\\'\\'}" v-slot="f">'+line('status','Status')+line('find','Find')+'</m-form-link>'+
            '<m-form id="Place" name="Place" action="/place" :fields-initial="{area:\\''+area+'\\',spot:\\''+spot+'\\',way:null,kit:'+(area==='A'?'\\'k1\\'':null)+',phone:\\''+phone+'\\'}" v-slot="f">'+line('area','Area')+
                '<m-text-line name="phone" id="Phone" label="Phone" mask="(###) ###-####" v-model="f.fields.phone"></m-text-line>'+
                '<m-drop-down name="kit" id="Kit" required-manual-select label="Kit" v-model="f.fields.kit" :fields="f.fields" :options="[{value:\\'k1\\',label:\\'Kit 1\\'},{value:\\'k2\\',label:\\'Kit 2\\'}]"></m-drop-down>'+
                '<m-drop-down name="way" id="Way" label="Way" v-model="f.fields.way" :fields="f.fields" :options="[{value:\\'air\\',label:\\'By air\\'},{value:\\'sea\\',label:\\'By sea\\'}]"></m-drop-down>'+
                '<m-drop-down name="spot" id="Spot" allow-empty label="Spot" v-model="f.fields.spot" :fields="f.fields" :options="[{value:\\''+spot+'\\',label:\\'Spot '+spot+'\\'}]" options-url="/spots" :depends-on="{area:\\'area\\'}"></m-drop-down></m-form>'+
            '<m-form id="Yard" name="Yard" action="/yard" :fields-initial="{gate:'+(gate?'\\''+gate+'\\'':null)+',dock:null}" v-slot="f">'+['gate','dock'].map((name)=>'<m-drop-down name="'+name+'" id="'+name+'" allow-empty label="'+name+'" v-model="f.fields.'+name+'" :fields="f.fields" :options="['+(gate?'{value:\\''+gate+'\\',label:\\'Gate '+gate+'\\'}':'')+']" options-url="/gates" server-search></m-drop-down>').join('')+'</m-form>'+
            '<m-dynamic-container id="Area" url="/apps/Area?area='+area+'"></m-dynamic-container>'+'<m-dynamic-container id="Panel"`)
    .replace("window.asked=[];", "window.asked=[];window.area='A';window.spot='a1';window.gate='g1';window.phone='8015551237';")
    .replace("'/apps/Panel.qvt':", "'/apps/Area.qvt':()=>'<i id=\"AreaText\">Area '+new URL(asked[asked.length-1],'http://x/').searchParams.get('area')+'</i>','/apps/Panel.qvt':")
    .replace("'/save':()=>{", "'/save':()=>{area='B';spot='b2';gate='';phone='8015551234';order.status='Moved';")
    .replace("window.body=init.body instanceof", "if(at.pathname==='/gates')return new Response(JSON.stringify([{value:'g1',label:'Gate g1'},{value:'g2',label:'Gate g2'}]),{headers:{'Content-Type':'application/json'}});if(at.pathname==='/spots'){asked.push('spots');return new Response(JSON.stringify(area==='B'?[{value:'b1',label:'Spot b1'},{value:'b2',label:'Spot b2'}]:[{value:'a1',label:'Spot a1'}]),{headers:{'Content-Type':'application/json'}});}window.body=init.body instanceof")
    .replace("['m-form',", "['m-form','m-form-link','m-drop-down',")
feature("what is stored comes to a form without a transition too, with what is typed in it kept; a field another depends on neither clears it nor has its options asked for over those of the page; no option of a value that is gone stays, but the one the user chose; a masked text is not taken for a change; a container goes to the record's new address", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(DEPENDS)
        page.waitFor(() => text("AreaText") === "Area A" && idle())
        page.locator("#dock").click()
        page.waitFor(() => !!Array.from(document.querySelectorAll(".q-menu .q-item")).find((el) => el.textContent.includes("Gate g2")))
        page.evaluate(() => { Array.from(document.querySelectorAll(".q-menu .q-item")).find((el) => el.textContent.includes("Gate g2")).click(); return true })
        page.waitFor(() => !document.querySelector(".q-menu"))
        page.evaluate(() => { const el = document.querySelector('#Info input[name="find"]'); el.value = "what I look for"; el.dispatchEvent(new Event("input", { bubbles: true })); named("Save").click(); return true })
        page.waitFor(() => text("AreaText") === "Area B" && idle())
        page.evaluate(() => new Promise((resolve) => setTimeout(() => resolve(true), 60)))
        return page.evaluate(() => {
            const options = {}
            const look = (node) => { if (!node) return; if (node.component) { const { proxy, type } = node.component; if (type.name === "mDropDown") options[proxy.name] = proxy.curOptions.map((option) => option.value).join(); look(node.component.subTree) }
                else if (Array.isArray(node.children)) node.children.forEach(look) }
            look(vm.$.subTree)
            const place = moqui.watch.forms().find((form) => form.$attrs.id === "Place")
            return { status: document.querySelector('#Info input[name="status"]').value, find: document.querySelector('#Info input[name="find"]').value,
                place: place.fields.area + place.fields.spot + place.fields.way, phone: [place.fields.phone, document.querySelector("#Phone").value, moqui.watch.typedNames(place).join()].join("|"), shown: document.querySelector("#Place").innerText.includes("Spot b2"),
                options, asks: asked.filter((one) => one === "spots").length, wrong: [String(place.fields.kit), document.querySelectorAll("#Place .q-field--error").length].join(), dock: document.querySelector("#Yard").innerText.includes("Gate g2") }
        })
    },
    then({ status, find, place, phone, shown, options, asks, dock, wrong }) {
        status == "Moved" && find == "what I look for"
        // the first option, which it had before too
        place == "Bb2air" && shown == true
        // a masked text is what is stored, not as it is shown
        phone == "8015551234|(801) 555-1234|"
        // one that the page has emptied is not wrong before the user was in it
        wrong == "null,0"
        options == { kit: "k1,k2", way: "air,sea", spot: "b2", gate: "", dock: "g2" }
        asks == 0
        dock == true
    }
})

// a container whose screen says what it was asked with, drawn in place or made anew
feature("a container goes on from the address a link gave it, drawn in place as made anew: also when it is read again, and with a parameter less", {
    when() {
        const run = (isPlaced) => {
            const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
            page.setContent(PAGE.replace("inPlace&&at.pathname==='/apps/Order.qvt'", (isPlaced ? "" : "false&&") + "at.pathname==='/apps/Panel.qvt'")
                .replace("'<i id=\"PanelText\">'+order.status+'</i>'", "'<i id=\"PanelText\">'+asked[asked.length-1]+'</i><input id=\"Box\">'"))
            page.waitFor(() => text("PanelText") === "Panel.qvt" && idle())
            const found = page.evaluate(() => {
                const panel = vm.activeContainers.Panel, box = document.getElementById("Box"), out = []
                const wait = (left = 100) => new Promise((resolve) => setTimeout(resolve, 10)).then(() => (left && !(idle() && asked.length) ? wait(left - 1) : new Promise((resolve) => setTimeout(resolve, 30))))
                const step = (run) => () => { asked.length = 0; run(); return wait().then(() => { out.push([asked.join(), text("PanelText"), panel.curUrl, panel.shownUrl].join(" ")) }) }
                return step(() => panel.load("/apps/Panel?list=all"))().then(() => { out.box = box.isConnected }).then(step(() => panel.reload())).then(step(() => panel.load("/apps/Panel?list=all&page=2"))).then(step(() => panel.load("/apps/Panel?list=all")))
                    .then(step(() => panel.reload())).then(step(() => panel.load("/apps/Panel?list=mine"))).then(step(() => panel.load("/apps/Panel"))).then(step(() => panel.reload())).then(() => ({ out: out.slice(), box: out.box }))
            })
            page.close()
            return found
        }
        return { placed: run(true), anew: run(false) }
    },
    then({ placed, anew }) {
        const [all, two, mine, none] = ["?list=all", "?list=all&page=2", "?list=mine", ""].map((search) => ["Panel.qvt" + search, "Panel.qvt" + search, "/apps/Panel" + search, "/apps/Panel" + search].join(" "))
        anew.out == [all, all, two, all, all, mine, none, none]
        placed.out == anew.out
        // what is in it stays only where it is drawn in place
        [placed.box, anew.box] == [true, false]
    }
})

// a page and its panel, each with a script that draws something of the data once
const DRAWS = PAGE.replace("'<m-dynamic-container id=\"Panel\"", `'<u id="Chart"></u><m-container-dialog id="ChartDialog" button-text="Chart"><p>Closed</p>'+(order.chart===false?'':'<script>document.getElementById("Chart").textContent="'+order.lines.length+' lines"<\\/script>')+'</m-container-dialog>'+
        '<m-dynamic-container id="Panel"`)
    .replace("'<i id=\"PanelText\">'+order.status+'</i>'", `'<i id="PanelText">'+order.status+'</i><m-form id="Ask" name="Ask" action="/note" :fields-initial="{ask:\\'\\'}" v-slot="f">'+line('ask','Ask')+'</m-form><u id="Small"></u>'+(order.small?'<m-script>document.getElementById("Small").textContent="'+order.small+'"</m-script>':'')`)
    .replace("at.pathname==='/apps/Order.qvt'?{", "at.pathname!=='/none'?{").replace("['m-form',", "['m-form','m-script',")
feature("a page or a container whose script is another now is made anew, so that it draws what is there now, with what was typed kept; with the script as it was it is drawn in place", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(DRAWS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(() => {
            const wait = (left = 100) => new Promise((resolve) => setTimeout(resolve, 10)).then(() => (left && !idle() ? wait(left - 1) : new Promise((resolve) => setTimeout(resolve, 60))))
            const now = () => [text("Title"), text("Chart"), text("Small"), input("Note").value, input("Ask").value, input("Edit").value].join("|")
            const save = (name) => { type("Edit", name); named("Save").click(); return wait() }
            const out = {}
            let [title, small] = [null, null]
            const marks = () => { title = document.getElementById("Title"); small = document.getElementById("Small") }
            const stay = () => [title.isConnected, small.isConnected].join()
            // the script is in a closed dialog, which does not run it
            document.getElementById("Chart").textContent = "a chart"
            type("Note", "half a note"); type("Ask", "half a question"); marks()
            return save("Second").then(() => { out.same = now() + " " + stay(); order.lines.pop(); order.small = "7"; marks(); return save("Third") })
                .then(() => { out.other = now() + " " + stay(); marks(); order.small = "8"; asked.length = 0; vm.activeContainers.Panel.reload(); return wait() })
                .then(() => { out.panel = now() + " " + stay() + " " + asked.join(); marks(); order.chart = false; return save("Fourth") }).then(() => { out.gone = now() + " " + stay(); return out })
        })
    },
    then({ same, other, panel, gone }) {
        same == "Second|a chart||half a note|half a question|Second true,true"
        other == "Third||7|half a note|half a question|Third false,false"
        // the panel alone, asked for once
        panel == "Third||8|half a note|half a question|Third true,false Panel.qvt"
        gone == "Fourth||8|half a note|half a question|Fourth false,false"
    }
})

feature("a container that is sent to another record and on from there, or read again, before that record has come: the one shown is not drawn as the other", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(PAGE.replace("inPlace&&at.pathname==='/apps/Order.qvt'", "at.pathname==='/apps/Panel.qvt'").replace("'<i id=\"PanelText\">'+order.status+'</i>'", "'<i id=\"PanelText\">'+asked[asked.length-1]+'</i><input id=\"Box\">'"))
        page.waitFor(() => text("PanelText") === "Panel.qvt" && idle())
        const found = page.evaluate(() => {
            // the answers come as they are let go, in any order
            const own = window.fetch, held = [], panel = vm.activeContainers.Panel, wait = () => new Promise((resolve) => setTimeout(resolve, 30))
            window.fetch = (url, init) => own(url, init).then((answer) => new Promise((resolve) => held.push(() => resolve(answer))))
            const now = (box) => [text("PanelText"), panel.shownUrl, panel.curUrl, box.isConnected].join(" ")
            const run = (first, next, order) => {
                let box
                panel.load(first)
                return wait().then(() => { held.splice(0).forEach((go) => go()); return wait() }).then(() => { box = document.getElementById("Box"); panel.load("/apps/Panel?rec=2"); return wait() }).then(next).then(wait)
                    .then(() => { const [one, two] = held.splice(0); const goes = order === "last" ? [two, one] : [one, two]; goes[0](); return wait().then(() => { const kept = box.isConnected && text("PanelText") !== "Panel.qvt?" + first.split("?")[1]; goes[1](); return wait().then(() => now(box) + " " + kept) }) })
            }
            const on = () => panel.load("/apps/Panel?rec=2&page=2"), again = () => panel.reload()
            return run("/apps/Panel?rec=1", on, "last").then((last) => run("/apps/Panel?rec=3", on, "first").then((first) => run("/apps/Panel?rec=4", again, "last").then((read) => ({ last, first, read }))))
        })
        return { found }
    },
    then({ found }) {
        const at = "?rec=2&page=2"
        found.last == "Panel.qvt" + at + " /apps/Panel" + at + " /apps/Panel" + at + " false false"
        found.first == found.last
        found.read == "Panel.qvt?rec=2 /apps/Panel?rec=2 /apps/Panel?rec=2 false false"
    }
})

// a page and its panel, each with a form of the record that its address names, or of none, and one that is of no record
const RECORDS = PAGE.replace("inPlace&&at.pathname==='/apps/Order.qvt'", "at.pathname!=='/none'")
    .replace("window.asked=[];", "window.asked=[];window.goes={};window.asks=(name)=>{const value=new URLSearchParams(asked[asked.length-1].split('?')[1]||'').get(name);return value?'\\''+value+'\\'':'null';};")
    .replace("'<i id=\"PanelText\">'+order.status+'</i>'", `'<i id="PanelText">'+asked[asked.length-1]+'</i><input id="Box"><m-form id="Ask" name="Ask" action="/note" :fields-initial="{\\'part\\':'+asks('rec')+',\\'operationId\\':\\'o'+(order.key++)+'\\',\\'ask\\':\\'\\'}" v-slot="f">'+line('ask','Ask')+'</m-form>'+
        '<m-form id="Find" name="Find" action="/note" :fields-initial="{\\'list\\':'+asks('list')+',\\'find\\':\\'\\'}" v-slot="f">'+line('find','Find')+line('list','List')+'</m-form>'`)
    .replace(":fields-initial=\"{note:\\'\\'}\"", ":fields-initial=\"{\\'ownerId\\':'+asks('orderId')+',\\'operationId\\':\\'o'+(order.key++)+'\\',\\'note\\':\\'\\'}\"")
    .replace("JSON.stringify(to?{screenUrl:to}:{valueText:order.due})", "JSON.stringify(goes)")
feature("a link or a save that adds a record to the address, or takes it away, puts nothing that was typed for the one in the form of the other: it is offered to be copied; with a filter added, what is typed stays", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(RECORDS)
        page.waitFor(() => text("PanelText") === "Panel.qvt" && idle())
        return page.evaluate(() => {
            const wait = (left = 100) => new Promise((resolve) => setTimeout(resolve, 10)).then(() => (left && !idle() ? wait(left - 1) : new Promise((resolve) => setTimeout(resolve, 60))))
            const { state } = moqui.watch
            // offered sooner than a user is
            moqui.watch.ASK = 20
            const form = (id) => moqui.watch.forms().find((one) => one.$attrs.id === id)
            const offered = () => new Promise((resolve) => setTimeout(resolve, 60)).then(() => { const texts = state.lost.map((one) => one.text).join(); moqui.watch.state.lost = []; moqui.watch.state.conflictShow = false; return texts })
            const out = {}
            // name: what is typed for the record of before, what the forms are of and have then, whether it was drawn in place, and what is offered
            const link = (name, url, again) => () => {
                const box = document.getElementById("Box")
                type("Ask", name); type("Find", "found")
                vm.activeContainers.Panel.load(url)
                if (again) vm.activeContainers.Panel.load(again)
                return wait().then(offered).then((texts) => { out[name] = [form("Ask").fields.part, input("Ask").value, input("Find").value, box.isConnected, texts].join("|") })
            }
            const save = (name, answer) => () => {
                const title = document.getElementById("Title")
                goes = answer; type("Note", name); type("Edit", name); named("Save").click()
                return wait().then(offered).then((texts) => { out[name] = [form("Note").fields.ownerId, input("Note").value, title.isConnected, vm.currentSearch, texts].join("|") })
            }
            const at = "/apps/Order"
            return link("list", "/apps/Panel?list=all")().then(link("one", "/apps/Panel?list=all&rec=1")).then(link("more", "/apps/Panel?list=all&rec=1&page=2")).then(link("none", "/apps/Panel?list=all&rec=&page=2")).then(link("two", "/apps/Panel?list=all&rec=2&page=2", "/apps/Panel?list=all&rec=2&page=2&size=9"))
                .then(save("lines", { screenUrl: at + "?orderId=O1&lines=20" })).then(save("gone", { screenUrl: at, screenParameters: { orderId: "" } })).then(save("new", { screenUrl: at + "?orderId=O5" })).then(() => out)
        })
    },
    then(found) {
        // the filter's own form has it, which says nothing of a record; nor does an operationId, which is made anew in each answer
        found.list == "|list|found|true|"
        found.one == "1||found|false|one"
        found.more == "1|more|found|true|"
        // one that is named with nothing in it is taken away, and made anew as for any other record
        found.none == "|||false|"
        // also when it goes on from there before that has come
        found.two == "2||found|false|two"
        found.lines == "O1|lines|true|orderId=O1&tab=lines&lines=20|"
        found.gone == "||true|tab=lines&lines=20|gone"
        found.new == "O5||true|tab=lines&lines=20&orderId=O5|new"
    }
})

// a page with a level above it and a panel, all watched, on a clock of its own
const WATCHED = PAGE.replaceAll("/apps/Order", "/apps/Rec/Order").replace("currentPathList:['Order']", "currentPathList:['Rec','Order']")
    .replace("'/apps/Panel.qvt':", "'/apps/Rec.qvt':()=>'<h2 id=\"Over\">'+order.name+'</h2><m-subscreens-active></m-subscreens-active>','/apps/Panel.qvt':")
    .replace("'<i id=\"PanelText\">'+order.status+'</i>'", "'<i id=\"PanelText\">'+order.status+'</i><b>'+order.name+'</b>'")
    .replace("inPlace&&at.pathname==='/apps/Rec/Order.qvt'?{'X-Moqui-In-Place':'true'}:{}", "{'X-Moqui-In-Place':'true','X-Moqui-Watch':'1'}")
    .replace("window.asked=[];", "window.asked=[];window.shift=0;moqui.watch.now=()=>Date.now()+shift;Object.assign(moqui.watch,{LOOK:5,random:()=>0});moqui.watch.begin({userId:'u',notificationEndpoint:'/notws'});")
    .replace("window.vm=moqui.webrootVue=app.mount('#app');", "window.vm=moqui.webrootVue=app.mount('#app');moqui.watch.start(Object.assign(vm,{notificationClient:{send:()=>true,registerListener(){},onState(){},isOpen:()=>true}}));")
feature("after the user's own save, their Apply or a link of theirs another person's change is looked at at once again in what was drawn for it, though the page stays, as in one made anew; it is looked at ever later as others' changes go on", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(WATCHED)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async () => {
            const { watch } = moqui, wait = (ms) => new Promise((done) => setTimeout(done, ms))
            const quiet = async () => { do await wait(15); while (!idle() || watch.checking || moqui.formsSending.size) }
            const parts = () => [vm.activeSubscreens[1], vm.activeSubscreens[0], vm.activeContainers.Panel].map((one) => one.watchPart_)
            // the rows that a list of the page read on its own, which stay the same part
            const list = watch.part({ watchPart_: null }, "list", watch.forms().find((form) => form.$attrs.id === "Note"))
            list.live = true
            // in how many seconds a change of another person would be looked at, in the page, the level above it, the panel and the list
            const next = () => parts().concat(list).map((part) => {
                watch.tell(part, { changed: true })
                const seconds = Math.round((part.due - watch.now()) / 1000)
                Object.assign(part, { told: null, due: 0 })
                return seconds
            }).join()
            const told = async (news) => { shift += 61000; parts().forEach((part) => watch.tell(part, news)); await quiet() }
            const others = async (times) => { for (; times; times--) { order.name = "Theirs " + shift; await told({ changed: true }) } Object.assign(list, { step: 2, checkedAt: watch.now() }) }
            const out = { loaded: next() }
            await others(2)
            out.others = next()
            type("Edit", "Mine"); named("Save").click()
            await quiet()
            out.saved = next()
            // the server tells of that save too
            await told({ own: true }); await told({ own: true })
            out.own = next()
            // a line is gone in which something was typed, as in the note
            type("Note", "half a note"); type("Line_0", "70"); order.lines.shift()
            await others(1)
            out.one = next()
            const theirs = order.name
            watch.apply({})
            await quiet()
            out.taken = [text("Over"), text("Title"), document.querySelector("#PanelText + b").textContent].map((name) => name === theirs).join()
            out.left = [parts().some((part) => part.pending), !!watch.state.notice, input("Note").value].join()
            await wait(watch.ASK + 30)
            out.lost = watch.state.lost.map((one) => one.text).join()
            out.applied = next()
            // two lines alike: what is typed in one of them cannot be kept, which is said before it is given up
            order.lines = [["L9", "5"], ["L9", "5"]]
            type("Edit", "Mine again"); named("Save").click()
            await quiet()
            type("Line_0", "80")
            await others(1)
            watch.apply({})
            out.blocked = watch.state.notice.blocked.join()
            watch.apply({ anyway: true })
            await quiet()
            await others(2)
            vm.activeContainers.Panel.load("/apps/Panel?list=all")
            await quiet()
            out.link = next()
            // for a change that a component is told of, which is no act of the user's
            moqui.inPlace.reload(vm.activeContainers.Panel)
            await quiet()
            out.reload = next()
            return out
        })
    },
    then(out) {
        out.loaded == "0,0,0,0"
        out.others == "15,15,15,15"
        [out.saved, out.own] == ["0,0,0,0", "0,0,0,0"]
        out.one == "5,5,5,15"
        // one Apply takes what changed in each of them, with what was typed kept or offered once
        out.taken == "true,true,true"
        out.left == "false,false,half a note"
        out.lost == "70"
        out.blocked == "80"
        out.applied == "0,0,0,0"
        out.link == "15,15,0,15"
        out.reload == "0,0,0,15"
    }
})

// a form that adds a page of a space, whose pages are fetched for the space, and one that adds to a list, of which there is none yet
const ADDS = PAGE.replace("'<m-dynamic-container id=\"Panel\"", `'<m-form id="Add" name="Add" action="/note" :fields-initial="{space:null,page:null}" v-slot="f">'+
                '<m-drop-down name="space" id="space" label="Space" v-model="f.fields.space" :fields="f.fields" :options="[{value:\\'S1\\',label:\\'One\\'},{value:\\'S2\\',label:\\'Two\\'}]"></m-drop-down>'+
                '<m-drop-down name="page" id="page" label="Page" v-model="f.fields.page" :fields="f.fields" :options="[]" options-url="/pages" options-load-init :depends-on="{space:\\'space\\'}"></m-drop-down><q-btn type="submit" label="Add page"></q-btn></m-form>'+
            '<m-form id="Number" name="Number" action="/number" :fields-initial="{list:null}" v-slot="f"><m-drop-down name="list" id="list" label="List" v-model="f.fields.list" :fields="f.fields" :options="['+lists.map((one)=>'{value:\\''+one+'\\',label:\\'List '+one+'\\'}').join()+']"></m-drop-down></m-form>'+
            '<m-dynamic-container id="Panel"`)
    .replace("window.asked=[];", "window.asked=[];window.lists=[];")
    .replace("'/save':()=>{", "'/save':()=>{lists=['L1','L2'];")
    .replace("window.body=init.body instanceof", "if(at.pathname==='/pages'){const space=new URLSearchParams(init.body).get('space')||(init.body.get&&init.body.get('space'));return new Response(JSON.stringify([{value:space+'a',label:'Page a'},{value:space+'b',label:'Page b'}]),{headers:{'Content-Type':'application/json'}});}window.body=init.body instanceof")
    .replace("['m-form',", "['m-form','m-drop-down',")
feature("after a save in place a form that adds has the first option again, also of those that were fetched, and so has a drop-down that gets its first options with the page", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(ADDS)
        const has = (page_) => page.waitFor((page_) => { const { fields } = moqui.watch.forms().find((form) => form.$attrs.id === "Add"); return idle() && fields.page === page_ && !named("Add page").disabled }, { arg: page_ })
        const fields = () => page.evaluate(() => Object.fromEntries(["Add", "Number"].map((id) => { const form = moqui.watch.forms().find((one) => one.$attrs.id === id); return [id, JSON.stringify(form.fields) + moqui.watch.typedNames(form).join()] })))
        page.waitFor(() => text("PanelText") === "Open")
        has("S1a")
        const first = fields()
        // a page the user chose
        page.evaluate(() => { moqui.watch.forms().find((form) => form.$attrs.id === "Add").fields.page = "S1b"; return true })
        page.evaluate(() => { asked.length = 0; return true })
        pressed(page, "Add page", 3)
        has("S1a")
        const again = fields()
        page.evaluate(() => { asked.length = 0; type("Edit", "Second"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Second")
        has("S1a")
        return { first, again, saved: fields() }
    },
    then({ first, again, saved }) {
        first == { Add: '{"space":"S1","page":"S1a"}', Number: '{"list":null}' }
        again == first
        saved == { Add: '{"space":"S1","page":"S1a"}', Number: '{"list":"L1"}' }
    }
})

// a list that is one form (transition on the form-list), its rows by number, and a form whose record has a version only while it is open
const MULTI = PAGE.replace("'<div class=\"tbody\">'+order.lines", `'<m-form id="Stamp" name="Stamp" action="/stamp" :fields-initial="{orderId:\\'O1\\''+(order.held?'':',lastUpdatedStamp:\\'5\\'')+'}" v-slot="f">'+line('orderId','Order')+'</m-form>'+
            '<m-form id="All" name="All" action="/all" :fields-initial="{_isMulti:\\'true\\''+order.lines.map(([id,count],at)=>',lineId_'+at+':\\''+id+'\\',count_'+at+':\\''+count+'\\'').join('')+'}" v-slot="f"><div class="tbody">'+
                order.lines.map(([id,count],at)=>'<div class="tr">'+line('count_'+at,'Count '+at)+'</div>').join('')+'</div><q-btn type="submit" label="Save all"></q-btn></m-form>'+
            '<div class="tbody">'+order.lines`)
    .replace("const answers={", "const answers={'/all':()=>{window.sent=Object.fromEntries(window.body.entries());return '/apps/Order?orderId=O1';},")
feature("a row that left a list is not posted by a later save, nor a field its form no longer has; what was typed goes with its row, and what was typed in the row that left can be copied", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(MULTI)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const form = (id) => page.evaluate((id) => { const { fields } = moqui.watch.forms().find((form) => form.$attrs.id === id); return Object.keys(fields).sort().map((name) => name + "=" + fields[name]).join() }, id)
        const typeCount = (at, value) => page.evaluate(([at, value]) => { const el = document.querySelector('#All input[name="count_' + at + '"]'); el.focus(); el.value = value; el.dispatchEvent(new Event("input", { bubbles: true })); return true }, [at, value])
        // the first line goes (its hold answers so), what was typed is of the first and the third
        typeCount(0, "50")
        typeCount(2, "90")
        page.evaluate(() => { named("Put on hold").click(); return true })
        page.waitFor(() => !!named("Hold it"))
        pressed(page, "Hold it", 3)
        page.waitFor(() => text("HeldBox") === "On hold" && document.querySelectorAll('#All input[name^="count_"]').length === 2)
        page.evaluate(() => new Promise((resolve) => setTimeout(() => resolve(true), 60)))
        const [all, stamp] = [form("All"), form("Stamp")]
        const waits = page.evaluate(() => moqui.watch.kept.map((item) => item.mineText).join())
        pressed(page, "Save all", 5)
        return { all, stamp, waits, sent: page.evaluate(() => Object.keys(sent).filter((name) => /_\d$/.test(name)).sort().map((name) => name + "=" + sent[name]).join()) }
    },
    then({ all, stamp, waits, sent }) {
        all == "_isMulti=true,count_0=7,count_1=90,lineId_0=L2,lineId_1=L3"
        stamp == "orderId=O1"
        waits == "50"
        sent == "count_0=7,count_1=90,lineId_0=L2,lineId_1=L3"
    }
})

// the record layout: an alert that comes before its body as a hint after it goes, none with an id
const RECORD = PAGE.replace(`'<m-dynamic-container id="Panel" url="/apps/Panel"></m-dynamic-container>'`, `(order.held?'<div class="alert">Held</div>':'')+'<div class="row m-record-body"><div class="m-record-main"><p contenteditable="true"></p><m-dynamic-container id="Panel" url="/apps/Panel"></m-dynamic-container></div></div>'+(order.held?'':'<i>Not held</i>')`)
feature("the body of a record stays, with what is typed in it, when a save puts an alert before it", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(RECORD)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        page.evaluate(() => { window.body0 = document.querySelector(".m-record-body"); document.querySelector("[contenteditable]").textContent = "half a comment"; named("Put on hold").click(); return true })
        page.waitFor(() => !!named("Hold it"))
        pressed(page, "Hold it", 3)
        page.waitFor(() => !!document.querySelector(".alert"))
        return page.evaluate(() => ({ same: document.querySelector(".m-record-body") === body0, typed: document.querySelector("[contenteditable]").textContent, after: document.querySelector(".alert").nextElementSibling === body0 }))
    },
    then({ same, typed, after }) {
        typed == "half a comment"
        same == true
        after == true
    }
})

feature("a component that changed something itself has the page drawn in place (moqui.inPlace.reload) and its dialog closed, not one that the address once opened; loaded where that cannot be", {
    when() {
        const page = open()
        page.evaluate(() => { type("Note", "half a note"); named("Put on hold").click(); return true })
        page.waitFor(() => !!named("Hold it"))
        const inPlace = page.evaluate(() => {
            order.name = "Second"
            vm.currentParameters = { ...vm.currentParameters, _openDialog: "WhyDialog" }
            return moqui.inPlace.reload(moqui.watch.forms().find((form) => form.$attrs.id === "Hold"))
        })
        page.waitFor(() => text("Title") === "Second" && idle() && !document.querySelector(".q-dialog"))
        const drawn = page.evaluate(() => [asked.join(), input("Note").value, went.length].join(" "))
        const loads = page.evaluate(() => { vm.bodyParameters = { find: "x" }; return moqui.inPlace.reload(vm) || went.join() })
        // the root of a page without the shell has no address of its own
        const bare = page.evaluate(() => moqui.inPlace.reload({ $root: { reloadSubscreens() { went.push("bare") } } }) || went.join())
        return { inPlace, drawn, loads, bare }
    },
    then({ inPlace, drawn, loads, bare }) {
        inPlace == true
        drawn == "Order.qvt?orderId=O1&tab=lines,Panel.qvt half a note 0"
        loads == "page"
        bare == "page,bare"
    }
})

// a page that is a .qvue below the parent with the record's name and its dialog; the page's component is given as the server's would be loaded
const QVUE = NESTED.replace("window.plainParent=false;", "window.plainParent=false;window.refreshed=0;window.withMethod=true;")
    .replace("'</h2><m-subscreens-active>", "'</h2><m-container-dialog id=\"NameDialog\" button-text=\"Rename\"><m-form id=\"Name\" name=\"Name\" action=\"/save\" :fields-initial=\"{name:\\''+order.name+'\\'}\" v-slot=\"f\">'+line('name','Name')+'<q-btn type=\"submit\" label=\"Save name\"></q-btn></m-form></m-container-dialog><m-subscreens-active>")
    .replace("const app=Vue.createApp", `const load=moqui.loadComponent;moqui.loadComponent=(info,done,...more)=>{if(info.path!=='/apps/Rec/Order')return load(info,done,...more);
        asked.push('Board');done(Vue.markRaw({template:'<p id="PanelText">Open</p><m-form id="Edit" name="Edit" action="/save" :fields-initial="{name:own}" v-slot="f"><m-text-line name="name" label="Name" v-model="f.fields.name"></m-text-line><q-btn type="submit" label="Save"></q-btn></m-form><b id="Own">{{own}}</b><input id="Mine"><m-dynamic-container id="Files" url="/apps/Panel"></m-dynamic-container>',
            data:()=>({own:order.name}),methods:withMethod?{shellRefresh(){refreshed++;this.own=order.name;}}:{}}));};const app=Vue.createApp`)
const qvuePage = (setup) => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(QVUE.replace("window.withMethod=true;", setup || "window.withMethod=true;"))
    page.waitFor(() => text("PanelText") === "Open" && text("Head") === "First" && idle())
    page.evaluate(() => { asked.length = 0; went.length = 0; document.getElementById("Mine").value = "half a text"; named("Rename").click(); return true })
    page.waitFor(() => !!named("Save name"))
    page.evaluate(() => { type("Name", "Second"); return true })
    return page
}
feature("a save of a parent's dialog draws the parent in place and has a .qvue page read its data once, by its shellRefresh(), and the containers in it theirs, and so does a save of its own; a page without that loads", {
    when() {
        const page = qvuePage()
        pressed(page, "Save name", 2)
        page.waitFor(() => text("Head") === "Second" && !document.querySelector(".q-dialog"))
        const parent = page.evaluate(() => [asked.join(), refreshed, document.getElementById("Mine").value, text("Own"), went.length])
        page.evaluate(() => { asked.length = 0; type("Edit", "Third"); return true })
        pressed(page, "Save", 2)
        page.waitFor(() => text("Head") === "Third" && !named("Save").disabled)
        const own = page.evaluate(() => [asked.join(), refreshed, document.getElementById("Mine").value, went.length])
        const plain = qvuePage("window.withMethod=false;")
        plain.evaluate(() => { named("Save name").click(); return true })
        plain.waitFor(() => went.length > 0)
        return { parent, own, plain: plain.evaluate(() => went.join()) }
    },
    then({ parent, own, plain }) {
        parent == ["POST /save,Rec.qvt?orderId=O1&tab=lines,Panel.qvt", 1, "half a text", "Second", 0]
        own == ["POST /save,Rec.qvt?orderId=O1&tab=lines,Panel.qvt", 2, "half a text", 0]
        plain == "/apps/Rec/Order?orderId=O1"
    }
})

// components that keep a copy of what they are given or loaded: a tree of nodes, the columns of a list, a find by a period, a list whose
// rows are read at one address, and a record's card
const COPIES = PAGE.replace("'<m-dynamic-container id=\"Panel\"", `'<m-tree-top id="Nodes" items="/nodes" open-path="'+openAt+'"></m-tree-top>'+
            '<m-form-column-config id="Columns" action="/columns" form-location="/T#T" :columns-initial="'+JSON.stringify(columns).replace(/"/g,'&quot;')+'"></m-form-column-config>'+
            '<m-form-link id="Find" action="/apps/Order" :fields-initial="{when_period:\\'7d\\',when_from:'+(from?'\\''+from+'\\'':'null')+',when_thru:null}" v-slot="f"><m-date-period id="When" name="when" label="When" :fields="f.fields"></m-date-period></m-form-link>'+
            '<m-form-list name="Rows" rows="/rows" selection selection-field="id" skip-form><template v-slot:row="r"><div class="td row-name">{{r.fields.name}}</div></template></m-form-list>'+
            '<m-record-card record-entity="Order" record-id="O1" card-url="/card"></m-record-card>'+
            '<m-form id="Add" action="/add" :fields-initial="{product:null,price:null}" v-slot="f"><m-text-line name="product" v-model="f.fields.product"></m-text-line><m-display id="Price" name="price" label="Price" label-wrapper value-url="/price" :depends-on="{product:\\'product\\'}" :fields="f.fields" v-model="f.fields.price" :display="f.fields.price_display"></m-display></m-form>'+'<m-dynamic-container id="Panel"`)
    .replace("window.asked=[];", `window.asked=[];window.openAt='N2';window.from='';window.columns=[{id:'hidden',label:'Not shown',children:[{id:'b',label:'B'}]},{id:'column_1',label:'Column 1',children:[{id:'a',label:'A'}]}];
    window.reads={'/nodes':()=>{const id=window.body.get('treeNodeId');window.openedAt=window.body.get('treeOpenPath');return id==='#'?[{id:'N1',text:'Top '+order.name,children:true},{id:'N2',text:'Shut',children:true}]:[{id:id+'a',text:'Under '+id+' '+order.name,children:false}];},
        '/rows':()=>['x','y'].map((id)=>({id,name:id+' '+order.name})),'/card':()=>({title:'Card '+order.name,id:'O1'}),'/price':()=>{asked.push('price');return {value:'7',label:window.body.get('product')+' for '+order.name};}};`)
    .replace("window.body=init.body instanceof", "if(reads[at.pathname]){window.body=new URLSearchParams(init.body||'');return new Response(JSON.stringify(reads[at.pathname]()),{headers:{'Content-Type':'application/json'}});}window.body=init.body instanceof")
    .replace("const answers={", "const answers={'/columns':()=>{window.sentColumns=Object.fromEntries(window.body.entries());columns=sentColumns.ResetColumns?[columns[0]]:JSON.parse(sentColumns.columnsTree);return '/apps/Order?orderId=O1';},")
    .replace(/\['m-form','m-text-line'.*?\]\.forEach\(/, "Object.keys(moqui.qvt.components).forEach(")
const copies = () => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(COPIES)
    page.waitFor(() => text("PanelText") === "Open" && idle() && !!document.querySelector(".row-name") && document.getElementById("Nodes").innerText.includes("Shut") && document.querySelector(".m-record-card").innerText.includes("First"))
    page.evaluate(() => { window.shownColumns = () => Array.from(document.querySelectorAll("#Columns .q-list"), (el) => Array.from(el.querySelectorAll("[data-column-field]"), (field) => field.dataset.columnField).join("")).join(); return true })
    return page
}
feature("what a tree of nodes, a client's list, a record's card and a price for what is typed have loaded is read again as the page is drawn in place, with the open nodes open and the ticked rows ticked; the node the user picked stays the current one until the page is opened at another", {
    when() {
        const page = copies()
        page.evaluate(() => { document.querySelectorAll("#Nodes li i")[0].click(); document.querySelectorAll("[role=row] .q-checkbox")[2].click(); return true })
        page.waitFor(() => !!document.getElementById("N1a"))
        const price = () => page.evaluate(() => document.getElementById("Price").value + "|" + asked.filter((one) => one === "price").length)
        const prices = [price()]
        page.evaluate(() => { type("Add", "Tea"); return true })
        page.waitFor(() => !!document.getElementById("Price").value)
        prices.push(price())
        page.evaluate(() => { document.getElementById("Nodes").mine = true; document.getElementById("N1a").mine = true; type("Edit", "Second"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => document.getElementById("N1a").innerText.includes("Second") && document.querySelector(".row-name").textContent.includes("Second") && document.querySelector(".m-record-card").innerText.includes("Second"))
        const current = () => page.evaluate(() => document.querySelector("#Nodes .text-success").textContent + "|" + openedAt)
        const at = [current()]
        page.waitFor(() => document.getElementById("Price").value.includes("Second"))
        prices.push(price())
        page.evaluate(() => { document.querySelector("#N1 > span").click(); type("Edit", "Third"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => document.getElementById("N1a").innerText.includes("Third"))
        at.push(current())
        page.evaluate(() => { openAt = "N1a"; type("Edit", "Second"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => document.getElementById("N1a").innerText.includes("Second") && document.querySelector(".row-name").textContent.includes("Second") && document.querySelector(".m-record-card").innerText.includes("Second"))
        at.push(current())
        return page.evaluate(({ at, prices }) => ({ at, prices, typed: document.querySelector('#Add input[name="product"]').value, nodes: document.getElementById("Nodes").innerText.split(/\s*\n\s*/).filter((one) => one).join(), same: !!document.getElementById("N1a").mine,
            rows: Array.from(document.querySelectorAll(".row-name"), (el) => el.textContent + " " + el.closest("[role=row]").getAttribute("aria-selected")).join() }), { at, prices })
    },
    then({ at, prices, typed, nodes, same, rows }) {
        // one with nothing to ask for asks nothing
        prices == ["|0", "Tea for First|1", "Tea for Second|2"]
        typed == "Tea"
        at == ["Shut|N2", "Top Third|N1", "Under N1 Second|N1a"]
        nodes == "Top Second,Under N1 Second,Shut"
        same == true
        rows == "x Second false,y Second true"
    }
})

feature("the columns of a list are those stored after its own save, sent once as one thing, and stay as the user arranged them after another save; a period's find shows the dates it has by now", {
    when() {
        const page = copies()
        const seen = [page.evaluate(() => shownColumns())]
        // arranged, not saved
        page.evaluate(() => { moqui.screenForms.find((form) => form.$attrs.id === "Columns" || form.id === "Columns").$parent.moveToCol(0, 0, 1); from = "2026-12-01"; type("Edit", "Second"); return true })
        const dates = [page.evaluate(() => !!document.getElementById("When_from"))]
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Second")
        seen.push(page.evaluate(() => shownColumns()))
        dates.push(page.evaluate(() => !!document.getElementById("When_from")))
        page.evaluate(() => { asked.length = 0; return true })
        pressed(page, "Save Changes", 3)
        page.waitFor(() => !!window.sentColumns && idle())
        page.evaluate(() => { asked.length = 0; return true })
        pressed(page, "Reset to Default", 3)
        page.waitFor(() => shownColumns() === "")
        return { seen, dates, sent: page.evaluate(() => Object.keys(sentColumns).filter((name) => /Columns|Tree/.test(name)).join()) }
    },
    then({ seen, dates, sent }) {
        seen == ["b,a", ",ab"]
        dates == [false, true]
        sent == "ResetColumns"
    }
})
