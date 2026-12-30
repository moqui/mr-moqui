/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// What a page and the containers in it are asked with, as they are drawn in place (moqui.inPlace, moqui.watch; docs/ui/Qvt-Client.md, Pages
// updated in place): links to another record or with a filter, a container that is read again, a script that is another, and when the
// changes of others are looked at then. The page is that of WebrootInPlace.spec.js.
spec({ server: false, timeout: 60 })

const PAGE = files.read("test/client/pages/WebrootInPlace.html")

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
            // a save of the user's own comes of what they do; one that comes without is of the page, which asked for something as it was drawn
            const told = async (news, acted = news.own) => { shift += 61000; if (acted) watch.used(); parts().forEach((part) => watch.tell(part, news)); await quiet() }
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
            // the first may be of what they did last
            for (let times = 3; times; times--) await told({ own: true }, false)
            out.byItself = next()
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
        out.byItself == "15,15,15,0"
    }
})
