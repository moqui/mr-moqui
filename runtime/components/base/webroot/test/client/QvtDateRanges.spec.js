// The qvt range widgets in the page: m-date-period's period labels and m-time-range's quick and typed ranges.
spec({ server: false, timeout: 60 })

function mount() {
    const page = browser.newPage({settleAfterAction: false})
    page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"><link rel="stylesheet" href="/css/WebrootVue.qvt.css"></head><body><div id="app">
        <m-date-period id="date-find" name="changedDate" label="Date" :fields="fields"></m-date-period>
        <form id="window-form"><m-time-range id="window" name="window" label="Window" :fields="fields" form="window-form"></m-time-range></form>
        </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
        <script src="/js/MoquiLib.js"></script><script src="/js/MoquiL10n.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
        Quasar.QMenu.props.transitionDuration.default=0;
        const app=Vue.createApp({data(){return {fields:{changedDate_period:'day',changedDate_poffset:'0',changedDate_pdate:'2026-11-04',
            from:'now-24h',thru:'now'}};}});
        app.use(Quasar);['m-date-period','m-date-time','m-time-range'].forEach(name=>app.component(name,moqui.qvt.components[name]));
        window.vm=app.mount('#app');
        </script></body></html>`)
    page.waitFor(() => window.vm && document.querySelector('[aria-label="Choose a period for Date"]'))
    return page
}

feature("a period reads as the range it names, each offset as the range it gives, with the server's dates", {
    expect() {
        const page = mount()
        const periodButtonText = () => page.locator('button[aria-label="Choose a period for Date"] .block').evaluate(el => el.textContent.trim())
        assert.equal(periodButtonText(), 'Today')
        page.evaluate(() => { vm.fields.changedDate_period = '30d'; vm.fields.changedDate_poffset = '-3'; return true })
        page.waitFor(() => document.querySelector('button[aria-label="Choose a period for Date"] .block').textContent.trim() === 'Last 90 Days')
        page.locator('button[aria-label="Choose a period for Date"]').press('Enter')
        page.waitFor(() => document.querySelector('.m-date-period-options'))
        page.locator('.m-date-period-options .q-select').nth(1).click()
        page.waitFor(() => document.querySelectorAll('.q-menu .q-item').length >= 9)
        assert.deepEqual(page.evaluate(() => Array.from(document.querySelectorAll('.q-menu .q-item')).map(node => node.textContent.trim())),
            ['Next 30 Days', 'Last 30 Days', 'Next 60 Days', 'Last 60 Days', 'Next 90 Days', 'Last 90 Days', 'Last 120 Days', 'Last 180 Days', 'Last 360 Days'])
        // the browser's range is the server's (crates/moqui-entity/src/period.rs), the last date inclusive
        assert.deepEqual(page.evaluate(() => [['30d', '-3'], ['month', '-3'], ['months', '-3'], ['weeks', '-1'], ['week', '0'], ['quarter', '-1'],
            ['year', '1'], ['7r', '0'], ['7d', '0'], ['day', '-1']].map(([period, offset]) => moqui.periodRange(period, offset, '2026-10-14').join(' '))),
            ['2026-07-17 2026-10-14', '2026-07-01 2026-07-31', '2026-08-01 2026-10-31', '2026-10-11 2026-10-17', '2026-10-11 2026-10-17',
                '2026-07-01 2026-09-30', '2027-01-01 2027-12-31', '2026-10-07 2026-10-21', '2026-10-14 2026-10-20', '2026-10-13 2026-10-13'])
    },
})

feature("a time range is named by its quick range, set by one, and takes typed date math; its two texts post by name", {
    expect() {
        const page = mount()
        const windowText = () => page.locator('#window').evaluate(el => el.textContent.trim())
        assert.equal(windowText(), 'Last 24 hours')
        page.locator('.m-time-range .q-field').click()
        page.waitFor(() => document.querySelector('.m-time-range-menu'))
        page.evaluate(() => { Array.from(document.querySelectorAll('.m-time-range-quick .q-item')).find(node => node.textContent.trim() === 'Last 7 days').click(); return true })
        page.waitFor(() => !document.querySelector('.m-time-range-menu') && document.getElementById('window').textContent.trim() === 'Last 7 days')
        assert.deepEqual(page.evaluate(() => [vm.fields.from, vm.fields.thru]), ['now-7d', 'now'])
        page.locator('.m-time-range .q-field').click()
        page.waitFor(() => document.querySelector('.m-time-range-menu'))
        page.locator('.m-time-range-from input').fill('now-3d')
        page.locator('.m-time-range-thru input').fill('2026-11-04')
        page.locator('.m-time-range-apply').click()
        page.waitFor(() => !document.querySelector('.m-time-range-menu'))
        assert.equal(windowText(), 'now-3d – 2026-11-04')
        assert.deepEqual(page.evaluate(() => { const data = new FormData(document.getElementById('window-form')); return [data.get('from'), data.get('thru')]; }),
            ['now-3d', '2026-11-04'])
    },
})
