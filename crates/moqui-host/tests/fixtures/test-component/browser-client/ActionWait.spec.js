// Observe the client's idle check without timing the browser. Both pages get the same real input.
spec({server: false})

feature("only an opted-in offline page skips idle checks after input", {
    expect() {
        for (const explicit of [true, false]) {
            const page = browser.newPage(explicit ? {settleAfterAction: false} : {})
            page.setContent(`<!doctype html><button id="act">Act</button><script>
                window.reads = 0; window.presses = [];
                window.moqui = { webrootVue: { get loading() { reads++; return 0; } } };
                document.querySelector('button').onclick = event => presses.push(event.isTrusted);
            </script>`)
            const reads = () => page.evaluate(() => window.reads)
            const before = reads()
            assert.ok(before > 0, "navigation settles")
            page.locator("#act").click()
            const afterClick = reads()
            assert.equal(afterClick === before, explicit)
            page.keyboard.press("Enter")
            const afterKey = reads()
            assert.equal(afterKey === afterClick, explicit)
            assert.deepEqual(
                page.evaluate(() => window.presses),
                [true, true]
            )
            page.settle()
            assert.ok(reads() > afterKey, "explicit settle still checks for idle")
        }
    }
})
