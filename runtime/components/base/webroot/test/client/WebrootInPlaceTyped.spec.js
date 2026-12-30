/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// What is typed while a page is updated in place (moqui.inPlace, moqui.watch; docs/ui/Qvt-Client.md, Pages updated in place): it goes
// back into the row or the dialog it was typed in, or is offered to be copied. The page is that of WebrootInPlace.spec.js, with rows.
spec({ server: false, timeout: 60 })

const PAGE = files.read("test/client/pages/WebrootInPlace.html")
const pause = (page, ms) => page.evaluate((ms) => new Promise((done) => setTimeout(() => done(true), ms)), ms)
const pressed = (page, label, count) => {
    page.evaluate((label) => { named(label).click(); return true }, label)
    page.waitFor((count) => asked.length >= count && idle(), { arg: count })
}

// rows with a form each, which post what a save changes: a hash, a revision, when it was changed; and show how long ago that was, and a count
const ROWS = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[['R1',4],['R2',4],['R3',4],['',7],['',7]];window.turn=1;window.keyed='';")
    .replace("'<div class=\"tbody\">'+order.lines", `'<div class="tbody"'+(keyed?' data-key-fields="orderId rowId"':'')+'>'+rows.map(([id,left],at)=>'<m-form id="Row_'+at+'" name="Row_'+at+'" action="/note" :fields-initial="{orderId:\\'O1\\',rowId:\\''+id+'\\',hash:\\'h'+turn+'\\',expectedRevision:\\''+turn+'\\',lastChangeDate:\\'179'+turn+'\\',whenText:\\''+turn+' min ago\\',whenText_display:\\''+turn+' min ago\\',left:\\''+left+'\\',left_display:\\''+left+'\\',note:\\'\\'}" v-slot="f">'+line('note','Note')+'</m-form>').join('')+'</div>'+
            '<div class="tbody">'+order.lines`)
feature("what is typed in a row of a list that names its key fields stays with its record though a save changes its hash, its revision and how long ago it was; without them, and in another record or one of two alike, it is not put, but can be copied", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(ROWS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        // the first row goes; the third has another count; the last two are the same but for their place. Then the only row is another
        // record at its place
        const saved = (name, change) => {
            page.evaluate(() => { asked.length = 0; rows.forEach((one, at) => type("Row_" + at, "of " + (one[0] || "none"))); type("Edit", "x"); return true })
            page.evaluate(change)
            page.evaluate((name) => { turn++; type("Edit", name); return true }, name)
            pressed(page, "Save", 3)
            page.waitFor((name) => text("Title") === name, { arg: name })
            return page.evaluate(() => new Promise((done) => setTimeout(() => done([rows.map((one, at) => one[0] + "=" + input("Row_" + at).value).join(), moqui.watch.kept.map((item) => item.mineText).join()]), 60)))
        }
        // the page as it is with other rows; keyed: the server says which are the key fields of a row
        const shown = (name, of, keyed) => {
            page.evaluate(([name, of, keyed]) => { moqui.watch.kept = []; Object.assign(window, { rows: of, keyed }); order.name = name; return moqui.inPlace.reload(vm.activeContainers.Panel) }, [name, of, keyed])
            page.waitFor((name) => text("Title") === name && idle(), { arg: name })
        }
        const first = saved("Second", () => { rows.shift(); rows[1][1] = 3; return true })
        shown("Third", [["R2", 4]], false)
        const other = saved("Fourth", () => { rows[0] = ["R9", 4]; return true })
        shown("Fifth", [["R1", 4], ["R2", 4], ["", 5]], true)
        const keyed = saved("Sixth", () => { rows = [["R7", 4], ["R2", 1], ["", 6]]; return true })
        return { first, other, keyed }
    },
    then({ first, other, keyed }) {
        keyed == ["R7=,R2=of R2,=", "of R1,of none"]
        // another hash and no key fields: they may be other records
        first == ["R2=,R3=,=,=", "of R1,of R2,of R3,of none,of none"]
        other == ["R9=", "of R2"]
    }
})

// rows as they are given, the names in ctl with a control, each a form of its own (Row_0) and again all in one form (All)
const GIVEN = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[];window.ctl=['note'];window.links=[];window.keyed='';window.first=(one)=>JSON.stringify(one).replace(/\"/g,'&quot;');")
    .replace("'<div class=\"tbody\">'+order.lines", `'<div'+(keyed?' data-key-fields="'+keyed+'"':'')+'>'+rows.map((one,at)=>'<m-form id="Row_'+at+'" name="Row_'+at+'" action="/note" :fields-initial="'+first(Object.assign({note:''},one))+'" v-slot="f">'+ctl.map((n)=>line(n,n)).join('')+
            (links.length?'<form class="m-link-form">'+links.map((n)=>'<input type="hidden" name="'+n+'" value="'+one[n]+'">').join('')+'</form>':'')+'</m-form>').join('')+
            '<m-form id="All" name="All" action="/note" :fields-initial="'+first(Object.assign({_isMulti:'true'},...rows.map((one,at)=>Object.fromEntries(Object.entries(Object.assign({note:''},one)).map(([k,v])=>[k+'_'+at,v])))))+'" v-slot="f">'+rows.map((one,at)=>ctl.map((n)=>line(n+'_'+at,n)).join('')).join('')+'</m-form></div>'+
            '<div class="tbody">'+order.lines`)
// what was typed in the rows that were (its place there), by the rows that are now, and what is offered: [was, now, in, offered, key fields, names with a control, names in the
// form of a link in the row]
const ROW_CASES = {
    "another record that differs in its revision alone": [[{ postId: "P1", revision: "5" }], [{ postId: "P1", revision: "6" }], "-", "0"],
    "another that differs in its hash alone": [[{ repo: "R", commitHash: "a" }], [{ repo: "R", commitHash: "b" }], "-", "0"],
    "two rows of two hashes in the other order": [[{ repo: "R", commitHash: "a" }, { repo: "R", commitHash: "b" }], [{ repo: "R", commitHash: "b" }, { repo: "R", commitHash: "a" }], "1,0", ""],
    "a new row like it before it": [[{ orderId: "O1", productId: "A", lineRevision: "1" }], [{ orderId: "O1", productId: "A", lineRevision: "9" }, { orderId: "O1", productId: "A", lineRevision: "2" }], "-,-", "0"],
    "a new row that is the same but for its place": [[{ orderId: "O1", productId: "A" }], [{ orderId: "O1", productId: "A" }, { orderId: "O1", productId: "A" }], "-,-", "0"],
    "a row without its id, then a record that has one": [[{ orderId: "O1", lineId: "" }], [{ orderId: "O1", lineId: "L7" }], "-", "0"],
    "the row to add with, after a record was added": [[{ itemId: "I1" }, { itemId: "" }], [{ itemId: "I1" }, { itemId: "I2" }, { itemId: "" }], "0,-,1", ""],
    "a record's row that went, before the row to add with": [[{ itemId: "I1" }, { itemId: "" }], [{ itemId: "" }], "1", "0"],
    "another value than the row had": [[{ orderId: "O1" }], [{ orderId: "O1", lineId: "L7" }], "-", "0"],
    "a key that the user sees in a control": [[{ orderId: "O1", code: "X" }], [{ orderId: "O1", code: "Y" }], "-", "0", "code", ["note", "code"]],
    "the same, in two rows": [[{ orderId: "O1", code: "X" }], [{ orderId: "O1", code: "X" }, { orderId: "O1", code: "X" }], "-,-", "0", "code", ["note", "code"]],
    "the same record by its key fields, with another hash and at another place": [[{ lineId: "L1", hash: "a" }], [{ lineId: "L2", hash: "b" }, { lineId: "L1", hash: "b" }], "-,0", "", "lineId"],
    "the same where a link of the row (Remove) posts them in a form of its own": [[{ lineId: "L1", hash: "a" }], [{ lineId: "L2", hash: "b" }, { lineId: "L1", hash: "b" }], "-,0", "", "lineId", ["note"], ["lineId", "hash"]],
    "two rows with those key fields": [[{ lineId: "L1", hash: "a" }], [{ lineId: "L1", hash: "b" }, { lineId: "L1", hash: "c" }], "-,-", "0", "lineId"]
}
feature("what is typed in a row goes back by itself only into the one row that is known to be the same record, in a form for each row and in one for the whole list; else it is offered to be copied", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(GIVEN)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async (cases) => {
            const wrong = []
            let turn = 0
            // what is to be shown is read before it is
            moqui.watch.ASK = 60000
            const drawn = async () => { const name = "Turn " + ++turn; order.name = name; moqui.inPlace.reload(vm.activeContainers.Panel); while (text("Title") !== name || !idle()) await new Promise((done) => setTimeout(done, 5)); await new Promise((done) => setTimeout(done, 20)) }
            const input = (kind, at) => document.querySelector(kind === "each" ? "#Row_" + at + ' input[name="note"]' : '#All input[name="note_' + at + '"]')
            for (const [name, [was, now, into, offered, key, controls, posted]] of Object.entries(cases)) for (const kind of ["each", "all"]) {
                Object.assign(window, { rows: was, keyed: key || "", ctl: controls || ["note"], links: posted || [] })
                await drawn()
                moqui.watch.kept = []
                was.forEach((row, at) => { const el = input(kind, at); el.focus(); el.value = String(at); el.dispatchEvent(new Event("input", { bubbles: true })) })
                rows = now
                await drawn()
                const found = [now.map((row, at) => input(kind, at).value || "-").join(), moqui.watch.kept.map((item) => item.mineText).join(), moqui.watch.state.conflicts.length].join(" | ")
                if (found !== [into, offered, 0].join(" | ")) wrong.push(name + ", " + kind + ": " + found)
            }
            return { wrong, turn }
        }, ROW_CASES)
    },
    then({ wrong, turn }) {
        wrong == []
        turn == 56
    }
})

// rows with a dialog that loads a screen, at the addresses given
const DIALOGS = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[];window.keyed='';")
    .replace("'<div class=\"tbody\">'+order.lines", `'<div'+(keyed?' data-key-fields="'+keyed+'"':'')+'>'+rows.map((one,at)=>'<m-dynamic-dialog id="EditRow_'+at+'" url="/apps/Row?'+one.replace(/&/g,'&amp;')+'" button-text="Edit"></m-dynamic-dialog>').join('')+'</div>'+
            '<div class="tbody">'+order.lines`)
    .replace("const pages={", `const pages={'/apps/Row.qvt':()=>'<m-form id="RowEdit" name="RowEdit" action="/note" :fields-initial="{note:\\'\\'}" v-slot="f">'+line('note','Note')+'</m-form>',`)
    .replace("'m-dynamic-container','m-subscreens-active'", "'m-dynamic-container','m-dynamic-dialog','m-subscreens-active'")
// the rows that were, with text typed in the dialog of one, and the rows of the page that takes its place: the row whose dialog is open with it, or none
const DIALOG_CASES = {
    "the same address at another place": [["postId=P1&revision=5", "postId=P2&revision=5"], 0, ["postId=P0&revision=5", "postId=P1&revision=5"], 1],
    "another revision, which may be another record": [["postId=P1&revision=5"], 0, ["postId=P1&revision=6"], "none"],
    "another hash of a row whose key fields are in it": [["postId=P1&hash=a"], 0, ["postId=P2&hash=b", "postId=P1&hash=b"], 1, "postId"],
    "a key field that is not in it": [["postId=P1&hash=a"], 0, ["postId=P1&hash=b"], "none", "postId lineId"],
    "a revision that is a key field": [["postId=P1&revision=5"], 0, ["postId=P1&revision=6"], "none", "postId revision"],
    "two alike in the page that comes": [["postId=P1&hash=a"], 0, ["postId=P1&hash=b", "postId=P1&hash=c"], "none", "postId"],
    "two alike in the page that goes": [["postId=P1", "postId=P1"], 1, ["postId=P1"], "none"]
}
feature("what is typed in a dialog of a row goes back by itself, in the dialog open again, only where that is known to be of the same record; else it is offered to be copied", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(DIALOGS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async (cases) => {
            const wrong = []
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            const until = async (fn) => { for (let turn = 0; turn < 300 && !fn(); turn++) await wait(5); return fn() }
            const level = vm.activeSubscreens[0]
            const note = () => document.querySelector('form#RowEdit input[name="note"], #RowEdit input[name="note"]')
            moqui.watch.ASK = 60000
            // the page made anew, not in place
            const load = async (of, key) => { Object.assign(window, { rows: of, keyed: key || "" }); level.searchUsed = null; const was = level.useKey; level.loadActive(); await until(() => level.useKey !== was && idle()); await wait(30) }
            window.inPlace = false
            for (const [name, [was, at, now, into, key]] of Object.entries(cases)) {
                await load(was, key)
                moqui.watch.kept = []
                const dialog = vm.activeContainers["EditRow_" + at]
                dialog.isShown = true
                if (!await until(note)) { wrong.push(name + ": no dialog"); continue }
                note().focus(); note().value = "typed"; note().dispatchEvent(new Event("input", { bubbles: true }))
                await wait(10)
                let loads = true
                moqui.watch.keepWhile(() => loads, () => true, [moqui.watch.dialogKey(dialog)])
                await load(now, key)
                await wait(60)
                loads = false
                const open = now.map((row, one) => one).filter((one) => vm.activeContainers["EditRow_" + one].isShown).map((one) => one + (note() && note().value === "typed" ? "" : " without the text")).join() || "none"
                const offered = moqui.watch.kept.map((item) => item.mineText).join()
                if (open !== String(into) || offered !== (into === "none" ? "typed" : "")) wrong.push(name + ": in " + open + ", offered " + offered)
            }
            return { wrong }
        }, DIALOG_CASES)
    },
    then({ wrong }) {
        wrong == []
    }
})

// the page in a shell with Quasar's router (the route the shell gives), a menu and a form of its own that posts the page's address, a dialog with a form, the rows given, and
// where what was typed is offered; a save waits for release(), and is answered with the page and the parameters in added
const SHELL = GIVEN.replace("<m-subscreens-active></m-subscreens-active></div>", "<m-subscreens-active></m-subscreens-active><q-btn label=\"Shell\"><q-menu ref=\"menu\"><b id=\"ShellMenu\">Menu</b></q-menu></q-btn><m-form id=\"Chat\" name=\"Chat\" action=\"/chat\" :fields-initial=\"chatFirst\" v-slot=\"f\"><i id=\"ChatUrl\">{{f.fields.recordUrl+' '+f.fields.body}}</i><m-text-line name=\"body\" v-model=\"f.fields.body\"></m-text-line></m-form><m-watch-layer></m-watch-layer></div>")
    .replace("window.asked=[];", "window.asked=[];window.added='';").replace("computed:{", "computed:{chatFirst(){return {recordUrl:this.currentLinkUrl,body:''};},")
    .replace(/'<m-container-dialog id="WhyDialog" button-text="Why"><p id="Why">'\+order.status\+'<\/p>/, `'<m-container-dialog id="WhyDialog" button-text="Why"><m-form id="Because" name="Because" action="/note" :fields-initial="{because:\\'\\'}" v-slot="f">'+line('because','Because')+'</m-form>`)
    .replace("const answers={", "const answers={'/slow':async()=>{await new Promise((done)=>{window.release=done;});order.name=window.body.get('name');return '/apps/Order?orderId=O1'+added;},")
    .replace("const to=answers", "const to=await answers").replace('id="Edit" name="Edit" action="/save"', 'id="Edit" name="Edit" action="/slow"')
    .replace("const app=Vue.createApp({", "const app=Vue.createApp({created(){moqui.webrootVue=this;},").replace("window.vm=moqui", `app.component('m-watch-layer',moqui.watch.components['m-watch-layer']);const {getRoute}=moqui.qvt.rootOptions({}).methods;
        app.config.globalProperties.$router=moqui.qvt.makeRouter();Object.defineProperty(app.config.globalProperties,'$route',{get:()=>moqui.webrootVue?getRoute.call(moqui.webrootVue):{matched:[],params:{}}});window.vm=moqui`)
feature("a dialog opened while a save is on its way stays open with what is typed in it, and so does a menu, also when the answer adds a parameter to the address; another page closes them, one at the address of before too; a form that posts the address has the one of now", {
    expect() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(SHELL)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const shown = () => page.evaluate(() => [!!document.querySelector("#Because input"), (input("Because") || {}).value, !!text("ShellMenu"), moqui.watch.state.conflictShow, vm.currentLinkUrl].join())
        const saves = (name, added) => {
            page.evaluate(([name, added]) => { window.added = added; window.release = null; type("Edit", name); named("Save").click(); return true }, [name, added])
            page.waitFor(() => !!window.release)
            page.evaluate(() => { if (!vm.activeContainers.WhyDialog.isShown) named("Why").click(); vm.$refs.menu.show(); return true })
            page.waitFor(() => !!document.querySelector("#Because input") && !!text("ShellMenu"))
            page.evaluate((name) => { type("Because", "because of " + name); release(); return true }, name)
            page.waitFor((name) => text("Title") === name && idle(), { arg: name })
            pause(page, 250)
        }
        page.evaluate(() => { type("Chat", "a note"); return true })
        saves("Second", "&pageIndex=0")
        // a form beside the page has the address of now, with what is typed in it
        const chat = page.evaluate(() => text("ChatUrl"))
        const added = shown()
        saves("Third", "&pageIndex=0&view=list")
        const again = shown()
        // the page that had this address first is another one now
        page.evaluate(() => { vm.currentParameters = { orderId: "O1", tab: "lines" }; return true })
        page.waitFor(() => !document.querySelector("#Because input") && !text("ShellMenu"))
        saves("Fourth", "")
        page.evaluate(() => { vm.currentPathList = ["Other"]; return true })
        page.waitFor(() => !document.querySelector("#Because input") && !text("ShellMenu"))
        added == "true,because of Second,true,false,/apps/Order?orderId=O1&tab=lines&pageIndex=0"
        chat == "/apps/Order?orderId=O1&tab=lines&pageIndex=0 a note"
        again == "true,because of Third,true,false,/apps/Order?orderId=O1&tab=lines&pageIndex=0&view=list"
    }
})

// the dialog posts a version, which the server refuses when it is not that of now, and has a field for one that the user sees
const VERSIONS = PAGE.replace("window.asked=[];", "window.asked=[];window.version=1;window.posted=[];window.told=[];window.wrong=null;")
    .replace('<m-form id="Hold" name="Hold" action="/hold" v-slot="f">', `<m-form id="Hold" name="Hold" action="/hold" :fields-initial="{expectedRevision:\\''+version+'\\',planRevision:\\'p'+version+'\\',reason:\\'\\'}" v-slot="f">'+line('reason','Reason')+line('planRevision','Plan')+'`)
    .replace("'/hold':()=>{", "'/hold':()=>{const sent=['expectedRevision','planRevision','reason'].map((name)=>window.body.get(name));posted.push(sent.join());if(wrong)return wrong;if(sent[0]!==String(version))return {errors:['Someone saved a change']};")
    .replace("'/save':()=>{", "'/save':()=>{version++;").replace("JSON.stringify(to?{screenUrl:to}", "JSON.stringify(to&&!to.big?to:to?{screenUrl:to}")
    .replace("window.vm=moqui", "const notified=moqui.notifyMessages;moqui.notifyMessages=(messages,...rest)=>{told.push(...(Array.isArray(messages)?messages:[]).map((one)=>one.message||one));return notified(messages,...rest);};window.vm=moqui")
feature("a form in an open dialog of the page keeps the version it was opened with when the page is drawn with what another person saved: it is refused once, with what was typed kept, and then the user is told to look and it is sent with the one of now", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.allowProblems(/Someone saved a change|Reason is too short/)
        page.setContent(VERSIONS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        // the page of a save is on its way as the dialog is opened, and another person saves
        page.evaluate(() => { window.hold = new Promise((done) => { window.release = done }); type("Edit", "Second"); named("Save").click(); return true })
        page.waitFor(() => asked.some((one) => one.startsWith("Order")))
        page.evaluate(() => { named("Put on hold").click(); return true })
        page.waitFor(() => !!document.querySelector("#Hold input"))
        page.evaluate(() => { type("Hold", "late"); version = 9; order.status = "Theirs"; hold = null; release(); return true })
        page.waitFor(() => text("Title") === "Second" && idle())
        page.evaluate(() => { asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
        page.waitFor(() => text("Status") === "Theirs" && idle())
        const sends = (count, answer) => {
            page.evaluate((answer) => { window.wrong = answer; named("Hold it").click(); return true }, answer)
            page.waitFor((count) => posted.length === count && !moqui.formsSending.size, { arg: count })
            pause(page, 100)
        }
        // refused for what was typed alone: with the same version again
        sends(1, { validationErrors: [{ field: "reason", message: "Reason is too short" }] })
        sends(2, null)
        const told = page.evaluate(() => told.join())
        sends(3, null)
        // the user takes what another person saved (Entity Watch, Refresh) while the dialog is open: that is what they send it for
        page.evaluate(() => { order.held = false; asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
        page.waitFor(() => !!named("Put on hold") && idle())
        page.evaluate(() => { vm.activeContainers.WhyDialog.isShown = false; named("Put on hold").click(); return true })
        page.waitFor(() => !!document.querySelector("#Hold input"))
        page.evaluate(() => {
            version = 20
            const level = vm.activeSubscreens[0]
            const part = { id: "Page", kind: "screen", vm: level, text: "", pending: { what: "page", told: { records: [] }, text: pages["/apps/Order.qvt"](), textAt: 1, result: { headers: new Headers() } } }
            moqui.watch.parts.set("Page", part)
            window.took = moqui.watch.apply()
            moqui.watch.parts.delete("Page")
            return true
        })
        pause(page, 100)
        sends(4, null)
        return { posted: page.evaluate(() => posted), told, took: page.evaluate(() => took) }
    },
    then({ posted, told, took }) {
        posted == ["1,p9,late", "1,p9,late", "9,p9,late", "20,p20,"]
        took == true
        told == "This page was changed after you opened the dialog. Look at it before you send again."
    }
})

// each row has a dialog, known by the number of the row, with a form that has the row's record and one of a link that posts it as an input
const TURNING = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[['R1','One'],['R2','Two']];window.version=1;window.posted=[];")
    .replace("'<m-dynamic-container id=\"Panel\"", `rows.map(([id,name],at)=>'<div class="tr"><m-container-dialog id="RowDialog_'+at+'" button-text="Edit '+id+'"><m-form id="RowForm_'+at+'" name="RowForm_'+at+'" action="/row" :fields-initial="{rowId:\\''+id+'\\',version:\\''+version+'\\',note:\\'\\'}" v-slot="f">'+line('note','Note')+'<q-btn type="submit" label="Save row"></q-btn></m-form></m-container-dialog></div>').join('')+
            '<m-container-dialog id="PlaceDialog" button-text="Place"><m-form id="Place" name="Place" action="/place"><input type="hidden" name="orderRevision" value="'+version+'"><q-btn type="submit" label="Place it"></q-btn></m-form></m-container-dialog>'+'<m-dynamic-container id="Panel"`)
    .replace("'/hold':()=>{", "'/row':()=>{posted.push('row '+window.body.get('rowId')+' '+window.body.get('note'));return '/apps/Order?orderId=O1';},'/place':()=>{posted.push('place '+window.body.get('orderRevision'));return window.body.get('orderRevision')===String(version)?'/apps/Order?orderId=O1':{errors:['Someone saved a change']};},'/hold':()=>{")
    .replace("JSON.stringify(to?{screenUrl:to}", "JSON.stringify(to&&!to.big?to:to?{screenUrl:to}")
feature("an open dialog of a row never becomes another record's when the page is drawn in place and the rows moved: it is closed and what was typed is offered; it stays when its record is there, and a link that posts keeps its version in a dialog", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.allowProblems(/Someone saved a change/)
        page.setContent(TURNING)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const opens = (label) => { page.evaluate((label) => { named(label).click(); return true }, label); page.waitFor(() => !!document.querySelector(".q-dialog form")) }
        const drawn = (change) => {
            page.evaluate(change)
            page.evaluate(() => { asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
            page.waitFor(() => asked.some((one) => one.startsWith("Order")) && idle())
            pause(page, 400)
            return page.evaluate(() => [document.querySelectorAll(".q-dialog form").length, (document.querySelector(".q-dialog input[name=note]") || {}).value, moqui.watch.state.lost.map((one) => one.text).join(), moqui.watch.state.conflicts.length].join())
        }
        opens("Edit R1")
        page.evaluate(() => { const el = document.querySelector(".q-dialog input[name=note]"); el.focus(); el.value = "of one"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        const stays = drawn(() => { version = 2; rows[0][1] = "One, renamed"; return true })
        const moved = drawn(() => { rows.unshift(["R0", "New"]); return true })
        page.evaluate(() => { moqui.watch.state.lost = []; moqui.watch.state.conflictShow = false; return true })
        page.waitFor(() => !document.querySelector(".q-dialog"))
        // with nothing typed it is closed too, as its button would save the other one
        opens("Edit R1")
        const untyped = drawn(() => { rows.shift(); return true })
        const posted = page.evaluate(() => posted.join())
        opens("Place")
        drawn(() => { version = 3; return true })
        const place = (count) => { page.evaluate(() => { named("Place it").click(); return true }); page.waitFor((count) => posted.length === count && !moqui.formsSending.size, { arg: count }); pause(page, 100) }
        place(1)
        place(2)
        return { stays, moved, untyped, posted, placed: page.evaluate(() => posted.join()) }
    },
    then({ stays, moved, untyped, posted, placed }) {
        stays == "1,of one,,0"
        moved == "0,,of one,0"
        untyped == "0,,,0"
        posted == ""
        placed == "place 2,place 3"
    }
})

feature("what has no place on the page after a save is offered at once, with what is offered already, and nobody is said to have changed it", {
    expect() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(SHELL)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const draws = (rows) => {
            page.evaluate(([rows]) => { window.rows = rows; order.name = "Of " + rows.map((one) => one.hash).join(); moqui.inPlace.reload(vm.activeContainers.Panel); return true }, [rows])
            page.waitFor(([rows]) => text("Title") === "Of " + rows.map((one) => one.hash).join() && idle(), { arg: [rows] })
        }
        const lost = () => page.evaluate(() => { const at = document.querySelector(".q-dialog"); return at ? [document.querySelector(".q-dialog .text-h6, .q-dialog .m-dialog-title, .q-dialog [class*=title]").textContent.trim()].concat(Array.from(at.querySelectorAll(".m-watch-text"), (el) => el.textContent.trim())).join(" | ") : "" })
        draws([{ repo: "R", hash: "a" }])
        page.evaluate(() => { const el = document.querySelector('#Row_0 input[name="note"]'); el.focus(); el.value = "one"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        const from = Date.now()
        draws([{ repo: "R", hash: "b" }])
        page.waitFor(() => moqui.watch.state.conflictShow && !!document.querySelector(".q-dialog .m-watch-text"))
        const took = Date.now() - from
        const first = lost()
        page.evaluate(() => { const el = document.querySelector('#Row_0 input[name="note"]'); el.focus(); el.value = "two"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        draws([{ repo: "R", hash: "c" }])
        page.waitFor(() => document.querySelectorAll(".q-dialog .m-watch-text").length > 1)
        const second = lost()
        // what waits for its form waits no longer because of what is kept after it
        const waits = page.evaluate(() => {
            const [watch, timer, clear] = [moqui.watch, window.setTimeout, window.clearTimeout], timers = []
            const typed = (text) => ({ form: { fields: {} }, field: "note", name: "note", formName: "Gone", label: "note", mine: text, mineText: text })
            watch.resolve()
            Object.assign(watch, { kept: [], loads: null, now: () => 1000 })
            window.setTimeout = (run, ms) => timers.push([run, ms])
            window.clearTimeout = () => {}
            try {
                watch.keep([typed("early")])
                watch.now = () => 4000
                watch.keep([typed("late")])
                const [run, ms] = timers[timers.length - 1]
                watch.now = () => 4000 + ms
                run()
                return [ms, watch.state.lost.map((item) => item.text).join(), watch.kept.map((item) => item.mineText).join()].join()
            } finally { Object.assign(window, { setTimeout: timer, clearTimeout: clear }) }
        })
        took < 2500
        waits == "1000,early,late"
        first == "No longer on the page | note: one"
        second == "No longer on the page | note: one | note: two"
    }
})
