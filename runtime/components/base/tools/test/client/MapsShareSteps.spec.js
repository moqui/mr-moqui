spec({server:false})
browser.runInPage({
    styles:["/libs/quasar/quasar.prod.css"],
    scripts:["/libs/vue/vue.global.prod.js","/libs/quasar/quasar.umd.prod.js","/js/MoquiLib.js"],
    test:"/files/component/tools/test/client/pages/MapsShareSteps.page.js"
})
