/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// What is open over a page while it is updated in place (moqui.inPlace, moqui.watch; docs/ui/Qvt-Client.md, Pages updated in place): a dialog,
// a menu or a question is never of another record or version than the one it was opened for. The page is that of WebrootInPlace.spec.js.
spec({ server: false, timeout: 60 })

const PAGE = files.read("test/client/pages/WebrootInPlace.html")
const pause = (page, ms) => page.evaluate((ms) => new Promise((done) => setTimeout(() => done(true), ms)), ms)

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
            pause(page, 250)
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

// each row has a menu with a link that posts, a dialog that loads a screen of its own, and a button that asks before it posts
const MENUS = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[['R1','One'],['R2','Two']];window.version=1;window.posted=[];")
    .replace("'<m-dynamic-container id=\"Panel\"", `rows.map(([id],at)=>{const link=(name,label,more)=>'<m-form id="'+name+'_'+at+'" name="'+name+'_'+at+'" action="/'+name.toLowerCase()+'"><input type="hidden" name="rowId" value="'+id+'"><input type="hidden" name="version" value="'+version+'"><q-btn type="submit" label="'+label+' '+id+'"'+(more||'')+'></q-btn></m-form>';
            return '<div class="tr"><q-btn-dropdown label="More '+id+'"><div>'+link('Pause','Pause')+'</div></q-btn-dropdown><m-dynamic-dialog id="Own_'+at+'" url="/apps/Row?rowId='+id+'&version='+version+'" button-text="Open '+id+'"></m-dynamic-dialog>'+link('Drop','Drop',' data-confirm="Drop this?"')+'</div>';}).join('')+'<m-dynamic-container id="Panel"`)
    .replace("'/apps/Panel.qvt':", "'/apps/Row.qvt':()=>'<m-form id=\"Own\" name=\"Own\" action=\"/own\" :fields-initial=\"{note:\\'\\'}\" v-slot=\"f\">'+line('note','Note')+'</m-form>','/apps/Panel.qvt':")
    .replace("'/hold':()=>{", "'/pause':()=>{posted.push('pause '+window.body.get('rowId')+' '+window.body.get('version'));return '/apps/Order?orderId=O1';},'/drop':()=>{posted.push('drop '+window.body.get('rowId'));return '/apps/Order?orderId=O1';},'/hold':()=>{")
    .replace(/\['m-form','m-text-line'.*?\]\.forEach\(/, "document.addEventListener('click',moqui.qvt.onConfirmClick,true);Object.keys(moqui.qvt.components).forEach(")
feature("an open menu of a row, a dialog of a row that loads its own screen, and a question asked before a link posts are never of another record after the page is drawn in place: they close, what was typed is offered, and what was agreed to is sent only for what was asked", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(MENUS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const click = (label, there) => { page.evaluate((label) => { named(label).click(); return true }, label); page.waitFor((there) => !!document.querySelector(there), { arg: there }); pause(page, 100) }
        const drawn = (change) => {
            page.evaluate(change)
            page.evaluate(() => { asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
            page.waitFor(() => asked.some((one) => one.startsWith("Order")) && idle())
            pause(page, 250)
            return page.evaluate(() => [document.querySelectorAll(".q-menu").length, document.querySelectorAll(".q-dialog").length, moqui.watch.state.lost.map((one) => one.text).join()].join())
        }
        const out = {}
        click("More R1", ".q-menu form")
        out.menuSame = drawn(() => true)
        out.menuMoved = drawn(() => { rows.unshift(["R0", "New"]); return true })
        click("More R1", ".q-menu form")
        out.menuVersion = drawn(() => { version = 2; return true })
        click("Open R1", ".q-dialog input[name=note]")
        page.evaluate(() => { const el = document.querySelector(".q-dialog input[name=note]"); el.focus(); el.value = "own"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        out.ownSame = drawn(() => { version = 3; return true })
        out.ownMoved = drawn(() => { rows.shift(); return true })
        page.evaluate(() => { moqui.watch.state.lost = []; moqui.watch.state.conflictShow = false; return true })
        page.waitFor(() => !document.querySelector(".q-dialog"))
        // the question is answered after the rows moved: nothing is sent; asked again and agreed to, it is
        click("Drop R1", ".q-dialog")
        drawn(() => { rows.unshift(["R0", "New"]); return true })
        const agree = () => { page.evaluate(() => { named("Confirm").click(); return true }); page.waitFor(() => !document.querySelector(".q-dialog")); pause(page, 200) }
        agree()
        out.asked = page.evaluate(() => posted.join() + "|" + document.body.innerText.includes("This page was changed after you opened the dialog."))
        click("Drop R1", ".q-dialog")
        agree()
        out.again = page.evaluate(() => posted.join())
        return out
    },
    then(out) {
        out.menuSame == "1,0,"
        out.menuMoved == "0,0,"
        out.menuVersion == "0,0,"
        out.ownSame == "0,1,"
        out.ownMoved == "0,0,own"
        out.asked == "|true"
        out.again == "drop R1"
    }
})

// a list whose rows can be reached by the keyboard, each with an in-place edit and a button outside the form that it sends
const LIST = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[['R1','One'],['R2','Two'],['R3','Three']];window.version=1;window.posted=[];")
    .replace("'<m-dynamic-container id=\"Panel\"", `'<div class="table"><div class="tbody">'+rows.map(([id,name],at)=>'<div class="tr" tabindex="'+(at?-1:0)+'"><a href="/apps/Row?rowId='+id+'">'+id+'</a><m-editable id="Pri_'+at+'" label-value="'+name+'" url="/pri" :url-parameters="{rowId:\\''+id+'\\',version:\\''+version+'\\'}" widget-type="text-line"></m-editable><q-btn type="submit" form="Cut_'+at+'" label="Cut '+id+'" data-confirm="Cut this?"></q-btn></div>').join('')+'</div></div>'+
        rows.map(([id],at)=>'<m-form id="Cut_'+at+'" name="Cut_'+at+'" action="/cut"><input type="hidden" name="rowId" value="'+id+'"></m-form>').join('')+'<m-dynamic-container id="Panel"`)
    .replace("'/hold':()=>{", "'/pri':()=>{posted.push('pri '+window.body.get('rowId')+' '+window.body.get('version')+' '+window.body.get('value'));return '/apps/Order?orderId=O1';},'/cut':()=>{posted.push('cut '+window.body.get('rowId'));return '/apps/Order?orderId=O1';},'/hold':()=>{")
    .replace("['m-form','m-text-line'", "document.addEventListener('click',moqui.qvt.onConfirmClick,true);['m-form','m-text-line'")
feature("an in-place edit of a row saves what it was opened for or closes and offers what was typed; the keyboard's row and a button with the focus stay with their record; a question about a button outside its form is of that form", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(LIST)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const drawn = (change) => {
            page.evaluate(change)
            page.evaluate(() => { asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
            page.waitFor(() => asked.some((one) => one.startsWith("Order")) && idle())
            pause(page, 250)
        }
        const edit = (at, value) => {
            page.evaluate((at) => { document.getElementById("Pri_" + at).click(); return true }, at)
            page.waitFor(() => !!document.querySelector(".q-popup-edit input"))
            page.evaluate((value) => { const el = document.querySelector(".q-popup-edit input"); el.focus(); el.value = value; el.dispatchEvent(new Event("input", { bubbles: true })); return true }, value)
        }
        const out = {}
        edit(1, "mine")
        drawn(() => { version = 2; return true })
        page.evaluate(() => { named("Save") && Array.from(document.querySelectorAll(".q-popup-edit button")).find((el) => el.textContent.includes("Save")).click(); return true })
        page.waitFor(() => posted.length === 1 && idle() && !document.querySelector(".q-popup-edit"))
        out.kept = page.evaluate(() => posted.join())
        edit(1, "typed")
        drawn(() => { rows.shift(); return true })
        out.moved = page.evaluate(() => [document.querySelectorAll(".q-popup-edit").length, moqui.watch.state.once.join(), posted.length].join())
        page.evaluate(() => { moqui.watch.state.once = []; moqui.watch.state.conflictShow = false; return true })
        const row = (at) => page.evaluate((at) => { document.querySelectorAll(".tbody .tr[tabindex]")[at].focus(); return true }, at)
        const focused = () => page.evaluate(() => { const el = document.activeElement; const row = el.closest(".tr"); return (row ? row.querySelector("a").textContent + (el === row ? "" : " " + el.textContent.trim()) + " " + document.querySelectorAll('.tbody .tr[tabindex="0"]').length : "none") })
        row(0)
        drawn(() => { rows.unshift(["R0", "New"]); return true })
        out.row = focused()
        page.evaluate(() => { named("Cut R3").focus(); return true })
        drawn(() => { rows.unshift(["RA", "Newer"]); return true })
        out.button = focused()
        page.evaluate(() => { named("Cut R3").click(); return true })
        page.waitFor(() => !!document.querySelector(".q-dialog"))
        pause(page, 100)
        drawn(() => { rows.shift(); return true })
        page.evaluate(() => { named("Confirm").click(); return true })
        page.waitFor(() => !document.querySelector(".q-dialog"))
        pause(page, 150)
        out.cut = page.evaluate(() => posted.length)
        return out
    },
    then(out) {
        out.kept == "pri R2 1 mine"
        out.moved == "0,typed,1"
        out.row == "R2 1"
        out.button == "R3 Cut R3 1"
        out.cut == 1
    }
})
