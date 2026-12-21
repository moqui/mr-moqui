// The map screen's local logic needs neither a database nor a browser.
spec({database: false})

function browse() {
    const source = ec.resource.getLocationText("component://tools/screen/Maps/Browse.qvue").split("<script>")[1].split("</script>")[0]
    const helpers = ec.resource.getLocationText("component://webroot/screen/webroot/js/MoquiLib.js")
    const component = runInContext(`
        const module = {exports: {}}
        const window = {innerWidth: 390, innerHeight: 844}
        const globalThis = window;
        ${helpers}
        const moqui = module.exports
        moqui.t = text => text;
        ${source}
        module.exports
    `, {})
    return Object.assign(component.data(), component.methods, {computed: component.computed})
}

feature("Latitude and longitude stay local, including zero, the date line and out-of-range pairs", {
    expect() {
        const vm = browse()
        vm.query = "0, -105.25"
        vm.runSearch()
        vm.view.center[0] == -105.25
        vm.view.center[1] == 0
        vm.query = "-90, +180"
        vm.runSearch()
        vm.marker.lat == -90
        vm.marker.lon == 180
        vm.query = "90.01, -181"
        vm.runSearch()
        !!vm.searchNote
        vm.marker.lat == -90
        vm.marker.lon == 180
        vm.openTab("explore")
        vm.panel == "details"
        vm.view.center[0] == 180
    }
})

feature("A live room choice never includes a previously selected person or guest link", {
    expect() {
        const vm = browse()
        vm.shareForm.users = [{value: "other"}]
        vm.shareForm.link = true
        vm.shareForm.room = {value: "r1"}
        const audience = vm.computed.shareAudience.call(vm)
        audience.length == 1
        audience[0].audienceTypeEnumId == "LsaChatRoom"
        audience[0].chatRoomId == "r1"
        vm.accuracyWords({position: {}, accuracy: 11.9}) == "±12 m"
        vm.accuracyWords({position: {}, accuracy: 11.9, approximate: true}) == ""
    }
})

feature("Map fills the phone down to the controls and keeps a usable canvas under notices", {
    expect() {
        const vm = browse()
        const map = {offsetHeight: 677, querySelector: () => ({offsetHeight: 586})}
        vm.$refs = {
            mapHolder: {getBoundingClientRect: () => ({top: 107}), querySelector: () => map},
            dock: {offsetHeight: 56}
        }
        vm.measure()
        vm.phone == true
        vm.mapPx == 681
        vm.canvasPx == 590
        map.offsetHeight = 1200
        vm.measure()
        vm.mapPx == 681
        vm.canvasPx == 160
    }
})

feature("Offline maps starts from the visible area without including a query or selected person", {
    expect() {
        const vm = browse()
        vm.screenPath = "/qapps/maps/Browse"
        vm.query = "private"
        vm.lastView = {extent: [-71.2, 42.2, -70.9, 42.5]}
        vm.offlineUrl() == "/qapps/maps/Offline?west=-71.200000&south=42.200000&east=-70.900000&north=42.500000"
        vm.lastView = null
        vm.offlineUrl() == "/qapps/maps/Offline"
    }
})
