// A call recording exported as one video and played in Chromium (plans/archive/Media.md §2.4 and §3, M4's "done when"): on the
// recording of test/acceptance/RecordingExportFixtures (three people, two periods, a screen share in the second),
// john.doe asks Recordings for Export video; the media helper composes it (WebM, VP9 and Opus, 1280 x 720) and it is
// saved to his Files, the page showing its progress and then its Download. The page then fetches the file, plays it in
// a video element, decodes its sound with Web Audio, and reads its frames by seeking and drawing them to a canvas:
// Ann's tile and the large screen share where they should be, Bob's card before he joins and in his gap, his picture
// between, Cy (a microphone and no camera) heard and given no tile, and the drift between sound and picture measured where each period's flash meets its tone.
// Needs a binary with the media feature and the real media helper (moqui-gpl-helper with compose; point
// moqui_conf__media__helper_command at it), and Chromium.
// Run: ./moq accept basic-comms --spec RecordingExportWalk
let page = null

/** Measured in the page: the exported file played and read. */
function measure(page, url) {
    return page.evaluate(async url => {
        const response = await fetch(url, {credentials: "same-origin"})
        const bytes = await response.arrayBuffer()
        const video = document.createElement("video")
        video.muted = true
        video.playsInline = true
        video.src = URL.createObjectURL(new Blob([bytes], {type: "video/webm"}))
        document.body.appendChild(video)
        await new Promise((ok, fail) => {
            video.onloadeddata = ok
            video.onerror = () => fail(new Error("the export does not load: " + (video.error && video.error.message)))
        })
        // it plays: time goes on
        await video.play()
        await new Promise(ok => setTimeout(ok, 700))
        const played = video.currentTime
        video.pause()
        // the sound decoded
        const context = new OfflineAudioContext(1, 48000, 48000)
        const audio = await context.decodeAudioData(bytes.slice(0))
        const samples = audio.getChannelData(0)
        const toneAfter = from => {
            for (let i = Math.floor(from * audio.sampleRate); i < samples.length; i++) if (Math.abs(samples[i]) > 0.25) return i / audio.sampleRate
            return null
        }
        // the frames: seek, draw, read a rectangle's brightness
        const canvas = document.createElement("canvas")
        canvas.width = video.videoWidth
        canvas.height = video.videoHeight
        const g = canvas.getContext("2d", {willReadFrequently: true})
        const seek = at => new Promise(ok => {
            video.onseeked = () => ok()
            video.currentTime = at
        })
        const brightness = async (at, [x, y, w, h]) => {
            await seek(at)
            g.drawImage(video, 0, 0, canvas.width, canvas.height)
            const data = g.getImageData(x, y, w, h).data
            let sum = 0
            for (let i = 0; i < data.length; i += 4) sum += 0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2]
            return Math.round(sum / (data.length / 4))
        }
        const flashAfter = async (from, to, rect) => {
            for (let at = from; at <= to; at += 1 / 30) if (await brightness(at + 0.002, rect) > 200) return at
            return null
        }
        // period 1 is a grid of two 640 x 720 tiles (Ann and Bob; Cy, with no camera, is heard in the mix and has no
        // tile); period 2 the share large (1024 wide) and the cameras in a strip (256 x 360 each)
        const ann = [200, 250, 240, 160], bobCard = [930, 300, 60, 60], bob = [740, 200, 440, 200]
        const screen = [200, 200, 600, 300], annStrip = [1060, 120, 180, 100]
        const result = {
            width: video.videoWidth, height: video.videoHeight, duration: video.duration, audioDuration: audio.duration, played,
            canPlay: video.canPlayType('video/webm; codecs="vp9, opus"'),
            ann: await brightness(1.0, ann), bobBefore: await brightness(0.2, bobCard), bobIn: await brightness(1.2, bob),
            bobGap: await brightness(4.0, bobCard), bobBack: await brightness(5.5, bob),
            screen: await brightness(7.0, screen), annInStrip: await brightness(7.0, annStrip),
            flash1: await flashAfter(1.6, 2.6, ann), tone1: toneAfter(1.6),
            flash2: await flashAfter(7.1, 8.1, annStrip), tone2: toneAfter(7.1),
        }
        video.remove()
        return result
    }, url)
}

spec({
    requires: ["media"],
    setupSpec() {
        page = browser.newPage({user: "john.doe", timeout: 60})
        // the people of a recording with no photo of their own answer 404, as in the other walks
        page.allowProblems(/userPhoto\?userId=/)
    }
})

feature("the three-person recording with a screen share exports to WebM and plays in Chromium with sound and picture together", {
    when() {
        page.goto("/qapps/BasicComms/Calls/Recordings")
        // the recording whose people are the three, in whatever order the list names them
        page.waitFor(() => Array.from(document.querySelectorAll(".m-call-recordings .q-item"))
            .some(item => ["Ann Lee", "Bob Ray", "Cy Moss"].every(name => item.innerText.includes(name))), {timeout: 30})
        page.evaluate(() => Array.from(document.querySelectorAll(".m-call-recordings .q-item"))
            .find(item => ["Ann Lee", "Bob Ray", "Cy Moss"].every(name => item.innerText.includes(name))).click())
        page.settle()
        page.getByRole("button", {name: "Export video"}).first().click()
        // the progress, then the saved file
        page.waitFor(() => /Saved to your Files ·|The export failed|not available/i.test(document.body.innerText), {timeout: 300})
        const text = page.text()
        const url = page.evaluate(() => (Array.from(document.querySelectorAll("a")).map(a => a.href).find(h => h.includes("exportFile")) || null))
        const measured = url ? measure(page, url) : null
        if (measured) log.warn("RecordingExportWalk measured: " + JSON.stringify(measured))
        return {text, url, measured}
    },
    then({text, url, measured}) {
        text.includes("Saved to your Files")
        url != null
        measured.width == 1280
        measured.height == 720
        measured.canPlay != ""
        measured.played > 0.3
        Math.abs(measured.duration - 10) < 0.25
        Math.abs(measured.audioDuration - 10) < 0.25
        // Ann's grey camera; Bob's card (its lighter circle and white initials) before he joins and in his gap, his
        // grey picture between
        Math.abs(measured.ann - 70) < 15
        measured.bobBefore > 130
        Math.abs(measured.bobIn - 110) < 15
        measured.bobGap > 130
        Math.abs(measured.bobBack - 110) < 15
        // the share large, Ann in the strip
        Math.abs(measured.screen - 180) < 15
        Math.abs(measured.annInStrip - 70) < 15
        // sound and picture: each flash within a frame and a half (50 ms) of its tone
        Math.abs(measured.flash1 - measured.tone1) < 0.05
        Math.abs(measured.flash2 - measured.tone2) < 0.05
    }
})
