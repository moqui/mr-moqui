/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The server sizes the shapes an agent draws on a whiteboard from a table of its fonts' widths (WikiBoardDraw.js, and
// excalidraw/widths.json of ./moq build-js). The browser that shows them must measure the same. The table has no kerning,
// so words of pairs such as Ta and AV are up to 5% narrower there: their shape is a little wide, never too small.
let page
spec({
    server: false,
    setupSpec() {
        page = browser.newPage()
    }
})

feature("the server's measure of a board's text is the browser's, within 2%", {
    expect() {
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/excalidraw/editor.css"></head><body><div id="app" style="height:300px"></div>
            <script>window.EXCALIDRAW_ASSET_PATH = "/libs/excalidraw/"</script><script src="/libs/excalidraw/editor.js"></script></body></html>`)
        page.waitFor(() => !!window.MoquiBoardEditor)
        const source = files.read("service/org/moqui/resource/WikiBoardDraw.js")
        const off = page.evaluate(async (source) => {
            const E = MoquiBoardEditor
            const texts = ["Receive order", "Check the stock", "Verify total: tax & duty", "iiiillll....||", "0123456789 $%&@", "Größe für çà è œ", "Заказ получен", "The quick brown fox jumps over the lazy dog"]
            const table = await (await fetch("/libs/excalidraw/widths.json")).text()
            const ec = {resource: {getLocationReference: () => ({getText: () => table})}, logger: {warn() {}}}
            const draw = new Function("ec", "return eval(arguments[1])")(ec, source)
            // the editor registers its fonts as it starts
            await new Promise(done => E.createRoot(document.getElementById("app")).render(E.h(E.Excalidraw, {excalidrawAPI: done})))
            for (let i = 0; i < 200 && !(await document.fonts.load('20px Virgil', "a")).length; i++) await new Promise(done => setTimeout(done, 10))
            const off = []
            for (const [family, name] of Object.entries({1: "Virgil", 2: "Helvetica", 3: "Cascadia", 5: "Excalifont", 6: "Nunito", 7: "Lilita One", 8: "Comic Shanns"})) for (const text of texts) {
                // a script the font has no letters of is drawn by the system's
                if (["Lilita One", "Comic Shanns"].includes(name) && /[а-я]/.test(text)) continue
                const faces = await document.fonts.load('20px "' + name + '"', text)
                // A system fallback may happen to measure like Arimo on one machine and differ on another.
                if (name === "Helvetica" && !faces.length) throw new Error("No bundled face for legacy Helvetica text: " + text)
                const [shown] = E.convertToExcalidrawElements([{type: "text", x: 0, y: 0, text, fontSize: 20, fontFamily: Number(family)}])
                const {width, height} = draw.measure(text, 20, Number(family))
                if (Math.abs(width - shown.width) > shown.width * 0.02 || Math.abs(height - shown.height) > 0.5) off.push([name, text, Math.round(width), Math.round(shown.width), height, shown.height])
            }
            return off
        }, source)
        assert.deepEqual(off, [])
    }
})
