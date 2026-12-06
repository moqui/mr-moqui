// The qvt field components with Quasar, in the page: what a field's own props check before its form submits.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.
spec({ server: false, timeout: 60 })

// BOSS PR-UI-042: required on a drop-down reached its search input, which is empty once an option is chosen, so the
// browser refused a completed form. Required now checks the selected value.
feature("a required drop-down refuses an empty choice and submits a chosen one", {
    expect() {
        const page = browser.newPage()
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <m-form action="/staff" :fields-initial="{projectId:''}" v-slot="form">
                <m-drop-down id="staff-project" name="projectId" label="Project" required required-manual-select v-model="form.fields.projectId"
                    :options="[{value:'SUPP',label:'Support'},{value:'IRON',label:'IronStone'}]"></m-drop-down>
                <q-btn id="staff-submit" type="submit" label="Request"></q-btn>
            </m-form>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.requests=[];
            const realFetch=window.fetch;window.fetch=async(url,init)=>{
                if(String(url)==='/staff'){requests.push(Object.fromEntries(init.body.entries()));return new Response(JSON.stringify({messageInfos:['Requested']}),{status:200});}
                return realFetch(url,init);
            };
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'fixture-token',loading:0};},
                methods:{getCsrfToken(){},addNotify(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-drop-down'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => window.vm && document.querySelector('#staff-submit'))
        assert.equal(page.evaluate(() => document.querySelectorAll('#app input[required]').length), 0, 'no native required on the search input')
        page.locator('#staff-submit').click()
        page.waitFor(() => document.body.textContent.includes('Please select an option'))
        assert.equal(page.evaluate(() => requests.length), 0, 'an empty choice is refused')
        page.locator('#staff-project').click()
        page.locator('.q-menu').getByText('Support', {exact: true}).click()
        page.locator('#staff-submit').click()
        page.waitFor(() => requests.length === 1)
        assert.equal(page.evaluate(() => requests[0].projectId), 'SUPP')
    },
})
