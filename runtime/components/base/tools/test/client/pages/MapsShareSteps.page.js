// Render the real sharing controls without mounting GPS, network listeners or an account.
async function browseComponent() {
    const raw = await (await fetch("/files/component/tools/screen/Maps/Browse.qvue")).text()
    const component = Function("module", raw.split("<script>")[1].split("</script>")[0] + ";return module.exports")({})
    return {raw, component}
}

test("a first report that beats the share list reaches only the owner's row", async () => {
    const {component} = await browseComponent()
    const vm = {
        ...component.methods,
        effective: {locationShares: []},
        sending: ["new", "known"],
        sendState: {new: {}, known: {}},
        sendInfo: {new: {startedAt: Date.now()}, known: {startedAt: Date.now()}},
        readNativeSending() {}
    }
    const owner = {role: "owner", shareId: "new", latest: null}
    const known = {...owner, shareId: "known", latest: {latitude: 46, longitude: -122.6}}
    const viewer = {...owner, role: "viewer", shareId: "other"}
    vm.request = async () => ({locationShares: [owner, known, viewer]})
    const reading = vm.refreshShares()
    // The list captured no position. The report answers before the list handler runs.
    vm.showOwnLatest("new", {latitude: 45.5, longitude: -122.6, ageSeconds: 3})
    vm.showOwnLatest("known", {latitude: 45, longitude: -122.6})
    await reading
    const [mine, current, other] = vm.effective.locationShares
    assert.equal(mine.latest?.latitude, 45.5)
    assert.ok(mine.latest.seenAt <= Date.now() - 3000)
    assert.equal(current.latest.latitude, 46)
    assert.equal(other.latest, null)
    // Once listed, a new report updates the row directly. Stopping drops any late reply.
    vm.showOwnLatest("new", {latitude: 45.6, longitude: -122.6})
    assert.equal(vm.effective.locationShares[0].latest.latitude, 45.6)
    vm.sending = []
    delete vm.sendState.new
    vm.showOwnLatest("new", {latitude: 47, longitude: -122.6})
    assert.equal(vm.effective.locationShares[0].latest.latitude, 45.6)
})

test("the owner's page reads a share the phone's service sends again, soon until it has a position", async () => {
    const {component} = await browseComponent()
    const waits = [], clock = window.setTimeout
    let latest = null, sending = ["S1"], reads = 0, answer = "good"
    const vm = {...component.methods, effective: {locationShares: []}, nativeSending: [], sending: [], noteSending() {},
        live: null, liveGone: [], now: Date.now(), nativeLocation: () => ({start() {}, status: async () => sending}),
        sharesNotice: "", sharesRetried: false,
        get locationShares() { return component.computed.locationShares.call(this) },
        get myShares() { return component.computed.myShares.call(this) },
        request: async () => {
            reads++
            if (answer === "none") throw Error("no network")
            return answer === "failed" ? {mineFailed: true, locationShares: []} : {locationShares: [{role: "owner", shareId: "S1", latest}]}
        }}
    // the page's own waits alone, each run by hand
    window.setTimeout = (run, wait) => { waits.push({run, wait}); return 0 }
    const settle = () => new Promise((resolve) => clock(resolve, 0))
    const next = async () => { waits.pop().run(); await settle() }
    // the page's warning of a read that did not answer is expected here
    harness.allowProblems()
    try {
        await vm.refreshShares()
        await settle()
        assert.equal(waits.length, 1)
        assert.ok(waits[0].wait <= 5000, String(waits[0].wait))
        await next()
        // the phone's fix came: the page says so at its next read, and then reads each minute
        latest = {latitude: 45.5, longitude: -122.6, ageSeconds: 1}
        await next()
        assert.ok(vm.ageWords(vm.myShares[0]) !== "No position yet")
        assert.equal(reads, 3)
        assert.equal(waits.length, 1)
        assert.equal(waits[0].wait, 60000)
        // the network is away over several reads: nothing is said, the share stays, and it is read each minute still
        for (answer of ["none", "failed", "none"]) {
            await next()
            assert.equal(vm.sharesNotice, "")
            assert.equal(vm.myShares.length, 1)
            assert.deepEqual(waits.map((one) => one.wait), [60000])
        }
        answer = "good"
        await next()
        assert.equal(reads, 7)
        // the service sends nothing now: nothing is read again
        sending = []
        await next()
        assert.equal(reads, 8)
        assert.equal(waits.length, 0)
        // a read after the owner's own act says that it failed, each time one does, and is tried once more
        for (const time of [1, 2]) {
            answer = "none"
            await vm.refreshShares()
            assert.ok(vm.sharesNotice.includes("trying again"), "time " + time + ": " + vm.sharesNotice)
            answer = "good"
            await next()
            assert.equal(vm.sharesNotice, "")
        }
    } finally { window.setTimeout = clock }
})

test("Extend tells the app that sends the share, once the server took the new end", async () => {
    const {component} = await browseComponent()
    const told = []
    const notify = moqui.notifyMessages
    moqui.notifyMessages = () => {}
    const vm = {...component.methods, refreshShares() {}, untilText: () => "later",
        nativeLocation: () => ({start() {}, extended: (shareId) => told.push(shareId)})}
    vm.request = async () => ({applied: false, reason: "Not changed"})
    await vm.extendShare({shareId: "S1"}, 1)
    assert.equal(told.length, 0)
    vm.request = async (name, options) => {
        assert.equal(name, "extendShare")
        return {applied: true, thruDate: Number(options.params.thruDate)}
    }
    await vm.extendShare({shareId: "S1"}, 1)
    assert.equal(told.join(), "S1")
    // an app from before asks at the end that was agreed to
    vm.nativeLocation = () => ({start() {}})
    await vm.extendShare({shareId: "S1"}, 1)
    moqui.notifyMessages = notify
})

for (const dark of [false,true]) test("Review before sharing in "+(dark?"dark":"light")+" mode",async()=>{
    const {raw, component} = await browseComponent()
    const dialog=raw.slice(raw.indexOf('<div id="MapsShareDialog">'),raw.lastIndexOf('</m-dialog>'))
    const bar=raw.slice(raw.indexOf('<div class="row items-center q-mx-sm q-mb-xs" id="MapsLocationStatus">'),raw.indexOf('<div v-if="geoError'))
    const root=document.createElement("div")
    root.style.cssText="width:360px;padding:10px;background:"+(dark?"#121212;color:white":"white;color:#202124")
    document.body.append(root)
    let posts=0,permissions=0,opened=null
    const external=[]
    const app=Vue.createApp({data:component.data,computed:component.computed,template:bar+dialog,
        methods:{...component.methods,sentHere:()=>true,sentFromText:()=>"This device",request:async name=>{assert.equal(name,"shareTargets");return {rooms:[],groups:[]}},
            nativeLocation(){return {allow(){permissions++;return false}}},postShare(){posts++},
            // sending itself (the fixes, the tab's storage) is Browse's other spec's
            storeSending(){},noteSending(){},watchFixes(){},freshFix(){}}})
    app.use(Quasar,{config:{dark}})
    app.component("m-text-line",{template:"<div></div>"})
    const vm=app.mount(root),get=s=>root.querySelector(s)
    try{
        await vm.openShare()
        vm.shareForm.users=[{value:"demo",label:"Sample person"}]
        await Vue.nextTick()
        assert.ok(!get("#MapsShareCreate") && !get("#MapsSharePrecision"))
        await vm.createShare()
        assert.equal(permissions,0)
        get("#MapsShareNext").click();await Vue.nextTick()
        vm.shareForm.precision="LspApproximate"
        assert.ok(get("#MapsShareUntil") && !get("#MapsShareCreate"))
        get("#MapsShareNext").click();await Vue.nextTick()
        assert.ok(get("#MapsShareReview").textContent.includes("Sample person"))
        assert.ok(get("#MapsShareReview").textContent.includes("Approximate"))
        assert.ok(vm.shareEnd>Date.now())
        vm.sending=["example"]
        vm.sendInfo={example:{approximate:true,whomText:"Sample person",thruDate:vm.shareEnd}}
        await Vue.nextTick()
        const luminance=color=>{
            const channels=color.match(/\d+/g).slice(0,3).map(n=>n/255).map(c=>c<=.04045?c/12.92:((c+.055)/1.055)**2.4)
            return channels[0]*.2126+channels[1]*.7152+channels[2]*.0722
        }
        assert.ok(get("[data-maps-sharing]").textContent.includes("Approximate"))
        for(const id of ["MapsShareCreate","MapsShareLocation","MapsShareBack","stop"]){
            const el=id==="stop"?get("[data-maps-stop]"):get("#"+id),rect=el.getBoundingClientRect()
            assert.ok(rect.width>=44 && rect.height>=44,id)
            const style=getComputedStyle(el),fg=luminance(style.color)
            const bg=luminance(getComputedStyle(id==="MapsShareBack"?root:el).backgroundColor)
            assert.ok((Math.max(fg,bg)+.05)/(Math.min(fg,bg)+.05)>=4.5,id+" contrast")
        }
        assert.ok(root.scrollWidth<=root.clientWidth+1,String(root.scrollWidth))
        get("#MapsShareBack").click();await Vue.nextTick()
        assert.equal(vm.shareStep,2)
        assert.equal(permissions,0)
        assert.equal(posts,0)
        // a share until stopped says so in its banner before the shares are read again
        vm.startSending("example",{approximate:true,ongoing:true,whomText:"Sample person"})
        await Vue.nextTick()
        assert.ok(get("[data-maps-sharing]").textContent.includes("until you stop"),get("[data-maps-sharing]").textContent)
        // Directions: the Android app's maps app by geo:, or the build's own walking directions when it has them
        const point={position:{lat:1,lon:2},label:"Test"}
        window.moquiDesktop={openExternal:url=>{external.push(url);return Promise.resolve()},location:{}}
        vm.directions(point)
        assert.equal(external.join(),"geo:1.000000,2.000000?q=1.000000,2.000000(Test)")
        window.walkToSharedPoint=given=>{opened=given}
        vm.directions(point)
        assert.equal(opened.label,"Test")
        assert.equal(external.length,1)
    }finally{app.unmount();root.remove();delete window.walkToSharedPoint;delete window.moquiDesktop}
})
