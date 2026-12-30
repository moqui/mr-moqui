/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The rows of a list while a page is updated in place (moqui.inPlace, moqui.watch; docs/ui/Qvt-Client.md, Pages updated in place): an edit in a
// row, the cursor, the keyboard and what is open in it stay with its record, not with its number. The page is that of WebrootInPlace.spec.js.
spec({ server: false, timeout: 60 })

const PAGE = files.read("test/client/pages/WebrootInPlace.html")
const pause = (page, ms) => page.evaluate((ms) => new Promise((done) => setTimeout(() => done(true), ms)), ms)

// a list whose rows can be reached by the keyboard, each with an in-place edit, a button outside the form that it sends, one that a key of the
// screen presses, and a link that asks first
const LIST = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[['R1','One'],['R2','Two'],['R3','Three']];window.version=1;window.posted=[];")
    .replace("'<m-dynamic-container id=\"Panel\"", `'<div class="table"><div class="tbody">'+rows.map(([id,name],at)=>'<div class="tr" tabindex="'+(at?-1:0)+'"><a href="/apps/Row?rowId='+id+'">'+id+'</a><m-editable id="Pri_'+at+'" label-value="'+name+'" url="/pri" :url-parameters="{rowId:\\''+id+'\\',version:\\''+version+'\\'}" widget-type="text-line"></m-editable><q-btn type="submit" form="Cut_'+at+'" label="Cut '+id+'" data-confirm="Cut this?"></q-btn><q-btn type="submit" form="Cut_'+at+'" class="by-key" data-shortcut-confirm="Do it?"></q-btn><a class="go" href="/apps/Go?rowId='+id+'" data-confirm="Go?" onclick="posted.push(this.getAttribute(\\'href\\'));return false">Go</a></div>').join('')+'</div></div>'+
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
            pause(page, 120)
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
        // the same for a key of the screen and for a link; with its record in the row they go on
        const answered = (press, change) => {
            page.evaluate(() => { posted.length = 0; return true })
            page.evaluate(press)
            page.waitFor(() => !!document.querySelector(".q-dialog"))
            drawn(change)
            page.evaluate(() => { named("Confirm").click(); return true })
            page.waitFor(() => !document.querySelector(".q-dialog"))
            pause(page, 150)
            return page.evaluate(() => posted.join())
        }
        const key = () => { moqui.keymap.press(document.querySelectorAll(".by-key")[1]); return true }
        const go = () => { document.querySelectorAll(".go")[1].click(); return true }
        out.keyMoved = answered(key, () => { rows.shift(); return true })
        out.goMoved = answered(go, () => { rows.unshift(["R0", "New"]); return true })
        out.key = answered(key, () => true)
        out.go = answered(go, () => true)
        return out
    },
    then(out) {
        out.kept == "pri R2 1 mine"
        out.moved == "0,typed,1"
        out.row == "R2 1"
        out.button == "R3 Cut R3 1"
        out.cut == 1
        out.keyMoved == ""
        out.goMoved == ""
        out.key == "cut R2"
        out.go == "/apps/Go?rowId=R2"
    }
})

// rows with a form each, and a list that is one form, both with a text, a drop-down and a date; the rows of the last have no link, only a button that posts
const FIELDS = PAGE.replace("window.asked=[];", "window.asked=[];window.keyed='';window.rows=[['R1','One'],['R2','Two'],['R3','Three']];")
    .replace("'<m-dynamic-container id=\"Panel\"", `(()=>{const field=(tag,name,label,more)=>'<'+tag+' name="'+name+'" label="'+label+'" v-model="f.fields.'+name+'"'+(more||'')+'></'+tag+'>',options=' :options="[{value:\\'A\\',label:\\'Alpha\\'},{value:\\'B\\',label:\\'Beta\\'}]"';
            const cells=(end)=>field('m-text-line','title'+end,'Title')+field('m-drop-down','kind'+end,'Kind',options)+field('m-date-time','due'+end,'Due',' type="date"');
            const first=(id,name,end)=>'fromDate'+end+':\\''+name+'\\',rowId'+end+':\\''+id+'\\',title'+end+':\\''+name+'\\',kind'+end+':\\'\\',due'+end+':\\'\\'';
            return '<div class="table" id="Each"'+(keyed?' data-key-fields="'+keyed+'"':'')+'><div class="tbody">'+rows.map(([id,name],at)=>'<div class="tr"><m-form id="Each_'+at+'" name="Each_'+at+'" action="/row" :fields-initial="{'+first(id,name,'')+'}" v-slot="f">'+cells('')+'</m-form></div>').join('')+'</div></div>'+
                '<m-form id="All" name="All" action="/all" :fields-initial="{_isMulti:\\'true\\','+rows.map(([id,name],at)=>first(id,name,'_'+at)).join()+'}" v-slot="f"><div class="table"><div class="tbody">'+rows.map((one,at)=>'<div class="tr">'+cells('_'+at)+'</div>').join('')+'</div></div></m-form>'+
                '<div class="table" id="Bare"><div class="tbody">'+rows.map(([id],at)=>'<div class="tr" tabindex="'+(at?-1:0)+'"><b>'+id+'</b><m-form id="Bare_actions_'+at+'_cut" name="Bare_actions_'+at+'_cut" action="/cut"><input type="hidden" name="rowId" value="'+id+'"><q-btn type="submit" label="Cut"></q-btn></m-form></div>').join('')+'</div></div>';})()+'<m-dynamic-container id="Panel"`)
    .replace(/\['m-form','m-text-line'.*?\]\.forEach\(/, "Object.keys(moqui.qvt.components).forEach(")
feature("what is typed on in a field of a row goes to its record though the rows moved, also in a list that is one form; a drop-down and a calendar open there are closed; a field whose record is gone loses the focus", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 1000 }, settleAfterAction: false })
        page.setContent(FIELDS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const drawn = (change) => {
            page.evaluate(change)
            page.evaluate(() => { asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
            page.waitFor(() => asked.some((one) => one.startsWith("Order")) && idle())
            pause(page, 120)
        }
        const titles = () => page.evaluate(() => [Array.from(document.querySelectorAll('#Each input[name="title"]')), Array.from(document.querySelectorAll('#All input[name^="title_"]'))].map((all) => all.map((el) => el.value).join()).join("|"))
        const at = (css) => { page.evaluate((css) => { const el = document.querySelector(css); el.focus(); el.setSelectionRange(1, 1); return true }, css) }
        const out = {}
        at('#Each_1 input[name="title"]')
        page.keyboard.type("m")
        drawn(() => { rows.shift(); return true })
        page.keyboard.type("n")
        out.each = titles()
        drawn(() => { rows.unshift(["R0", "New"]); return true })
        at('#All input[name="title_1"]')
        page.keyboard.type("x")
        drawn(() => { rows.shift(); return true })
        page.keyboard.type("y")
        out.all = titles()
        const opens = (css) => { page.evaluate((css) => { document.querySelector(css).click(); return true }, css); page.waitFor(() => !!document.querySelector(".q-menu")); pause(page, 100) }
        const menus = () => page.evaluate(() => document.querySelectorAll(".q-menu").length)
        out.menus = []
        ;["#Each_1 .q-select .q-field__control", '#Each_1 .q-field:has(input[name="due"]) .q-icon', "#All .tr:nth-child(2) .q-select .q-field__control"].forEach((css) => {
            opens(css)
            drawn(() => true)
            out.menus.push(menus())
            drawn(() => { rows.unshift(["N" + rows.length, "New"]); return true })
            out.menus.push(menus())
        })
        page.evaluate(() => { document.querySelectorAll("#Bare .tr")[3].focus(); return true })
        const bare = () => page.evaluate(() => { const el = document.activeElement; return el.matches(".tr") ? el.querySelector("b").textContent : el.tagName })
        const before = bare()
        drawn(() => { rows.shift(); return true })
        out.bare = before === bare()
        at('#Each_0 input[name="title"]')
        drawn(() => { rows.shift(); return true })
        out.gone = bare()
        // two rows with one ID: the one with the cursor goes, and the other is not taken for it, also where that ID is named as the key
        out.twin = ["", "rowId"].map((name) => {
            page.evaluate((name) => { keyed = name; return true }, name)
            drawn(() => { rows.splice(0, rows.length, ["R7", "First"], ["R7", "Second"]); return true })
            at('#Each_0 input[name="title"]')
            drawn(() => { rows.shift(); return true })
            return bare()
        })
        return out
    },
    then(out) {
        out.each == "Tmnwo,Three|Two,Three"
        out.all == "Tmnwo,Three|Txywo,Three"
        out.menus == [1, 0, 1, 0, 1, 0]
        out.bare == true
        out.gone == "BODY"
        out.twin == ["BODY", "BODY"]
    }
})

// a press by pointer: the browser gives the click to the element that was pressed, whichever record it is of by then
const PRESSED = FIELDS.replace("window.asked=[];", "window.asked=[];window.posted=[];").replace("'/hold':()=>{", "'/cut':()=>{posted.push(window.body.get('rowId'));return '/apps/Order?orderId=O1';},'/hold':()=>{")
feature("a page is not drawn in place while a button in it is pressed, by pointer or key, so the click goes to the record that was pressed; one that was held for longer than the page waits does nothing", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 1000 }, settleAfterAction: false })
        page.setContent(PRESSED)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async () => {
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            const shown = () => Array.from(document.querySelectorAll("#Bare .tr b"), (el) => el.textContent).join()
            const button = (at) => document.querySelectorAll("#Bare .tr button")[at]
            const point = (el, name) => el.dispatchEvent(new PointerEvent(name, { bubbles: true, cancelable: true, pointerType: "mouse" }))
            const click = (el) => el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail: 1 }))
            const key = (el, name) => el.dispatchEvent(new KeyboardEvent(name, { bubbles: true, cancelable: true, key: " ", code: "Space", keyCode: 32 }))
            const out = {}
            const step = async (name, end, begin = (el) => point(el, "pointerdown"), gone = 0) => {
                rows.splice(0, rows.length, ["R1", "One"], ["R2", "Two"], ["R3", "Three"], ["R4", "Four"])
                moqui.inPlace.reload(vm.activeContainers.Panel)
                for (let left = 100; left && !(idle() && shown() === "R1,R2,R3,R4"); left--) await wait(10)
                await wait(30)
                posted.length = 0
                const el = button(1)
                begin(el)
                rows.splice(gone, 1)
                const left = rows.map(([id]) => id).join()
                moqui.inPlace.reload(vm.activeContainers.Panel)
                await wait(200)
                const during = shown()
                await end(el)
                await wait(60)
                const after = posted.join()
                for (let at = 100; at && shown() !== left; at--) await wait(10)
                out[name] = [during, after, shown()].join(" ")
            }
            await step("pressed", async (el) => { point(el, "pointerup"); await wait(5); click(el) })
            await step("scrolled", async (el) => { point(el, "pointercancel") })
            await step("noClick", async (el) => { point(el, "pointerup") })
            // the focus goes with a row that moves, and stays on the button where the row that was pressed is gone
            const byKey = [(el) => key(el, "keyup"), (el) => { el.focus(); key(el, "keydown") }, 1]
            await step("key", ...byKey)
            await step("left", async (el) => { point(el, "pointerup"); await wait(5); click(el) }, (el) => { point(el, "pointerdown"); window.dispatchEvent(new Event("blur")) })
            moqui.inPlace.PRESS = 60
            await step("held", async (el) => { point(el, "pointerup"); await wait(5); click(el) })
            await step("heldKey", ...byKey)
            point(button(1), "pointerdown"); point(button(1), "pointerup"); click(button(1))
            await wait(60)
            out.next = posted.join()
            return out
        })
    },
    then(out) {
        out.pressed == "R1,R2,R3,R4 R2 R2,R3,R4"
        out.scrolled == "R1,R2,R3,R4  R2,R3,R4"
        out.noClick == "R1,R2,R3,R4  R2,R3,R4"
        out.key == "R1,R2,R3,R4 R2 R1,R3,R4"
        out.left == "R2,R3,R4  R2,R3,R4"
        out.held == "R2,R3,R4  R2,R3,R4"
        out.heldKey == "R1,R3,R4  R1,R3,R4"
        out.next == "R3"
    }
})

// each row has a link, and dialogs that hide nothing of the row's record: a form that shows its key in a field to read, one that is sent to an
// address of its own, and a text
const SHOWN = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[['R1','One'],['R2','Two']];")
    .replace("'<m-dynamic-container id=\"Panel\"", `'<div class="tbody">'+rows.map(([id,name],at)=>{
            const dialog=(of,body)=>'<m-container-dialog id="'+of+'_'+at+'" button-text="'+of+' '+id+'">'+body+'</m-container-dialog>';
            const form=(of,to,values,body)=>dialog(of,'<m-form id="'+of+'Form_'+at+'" name="'+of+'Form_'+at+'" action="'+to+'" :fields-initial="{'+values+'note:\\'\\'}" v-slot="f">'+body+line('note','Note')+'</m-form>');
            return '<div class="tr"><a href="/apps/Row?rowId='+id+'">'+name+'</a>'+form('File','/file','file:\\''+id+'\\',','<q-input readonly name="file" v-model="f.fields.file"></q-input>')+form('To','/to'+id,'','')+dialog('Text','<p class="q-pa-md">'+name+'</p>')+'</div>';}).join('')+'</div><m-dynamic-container id="Panel"`)
feature("a dialog of a row whose key is only shown in it, whose form is sent to an address of the row, or that has a text alone closes when the page is drawn in place with another record in that row, and stays with its own", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(SHOWN)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const drawn = (change) => {
            page.evaluate(change)
            page.evaluate(() => { asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
            page.waitFor(() => asked.some((one) => one.startsWith("Order")) && idle())
            pause(page, 200)
            return page.evaluate(() => vm.$root && Object.values(vm.activeContainers).filter((one) => one.isShown === true).length)
        }
        const kept = ["File", "To", "Text"].map((of) => {
            page.evaluate((of) => { named(of + " R1").click(); return true }, of)
            page.waitFor(() => !!document.querySelector(".q-dialog"))
            const same = drawn(() => true)
            const moved = drawn(() => { rows.unshift(["R0", "New"]); return true })
            page.waitFor(() => !document.querySelector(".q-dialog"))
            drawn(() => { rows.shift(); return true })
            return [of, same, moved].join(" ")
        }).join()
        return { kept }
    },
    then({ kept }) { kept == "File 1 0,To 1 0,Text 1 0" }
})
