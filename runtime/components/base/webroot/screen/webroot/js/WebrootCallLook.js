/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// moqui.callLook: the sharer's page gives Assist one picture of the screen it shares in a call, when someone in the call asked
// Assist about it (docs/ai/Assist.md, A shared screen). WebrootCall.js loads it with the first request. The server asks this
// page alone, bound to the call, the share and the run that waits; the picture goes back by the call screen's transition
// answerAssistLook, once. Nothing runs between requests: the track gets one reader, for one frame.
//
// While a host lets Assist watch and it talks with someone (Watching a call), the media server asks one page at a time for
// pictures: look.watch sends one a second over the call's socket until look.rest, or until its user refuses.
(function (root) {
    "use strict";
    const moqui = root.moqui;
    /** The long side of the picture: the most a model takes (moqui-llm images STORED_SIDE). */
    const MAX_SIDE = 2576;
    /** A PNG past this is sent as a JPEG. */
    const MAX_PNG = 6000000;
    /** How long each way to a frame may take: the run waits ten seconds. */
    const WAIT = 3500;

    /** The long side of a picture while Assist watches, and the most its JPEG has (moqui-host rtc/watch.rs). */
    const WATCH_SIDE = { screen: 1280, camera: 640 };
    const WATCH_MOST = 90000;

    const look = moqui.callLook = { wait: WAIT, every: 1000 };

    function within(promise, millis) {
        let timer = null;
        return Promise.race([promise, new Promise((resolve, reject) => {
            timer = setTimeout(() => reject(new Error("no frame came")), millis);
        })]).finally(() => clearTimeout(timer));
    }

    // An image of the track's frame now. ImageCapture gives one in a tab that is out of sight too; a video element, where
    // there is none, may not.
    async function grabbed(track) {
        const capture = new root.ImageCapture(track);
        const bitmap = await within(capture.grabFrame(), look.wait);
        return { source: bitmap, width: bitmap.width, height: bitmap.height, done: () => bitmap.close?.() };
    }
    async function played(track) {
        const video = root.document.createElement("video");
        video.muted = true;
        video.playsInline = true;
        const done = () => { video.pause(); video.srcObject = null; };
        try {
            const ready = new Promise((resolve) => video.addEventListener("loadeddata", resolve, { once: true }));
            video.srcObject = new root.MediaStream([track]);
            await within(Promise.all([ready, video.play()]), look.wait);
            return { source: video, width: video.videoWidth, height: video.videoHeight, done };
        } catch (err) {
            done();
            throw err;
        }
    }

    /** One frame of a live video track as a PNG (a JPEG when that is large), its long side at most MAX_SIDE. */
    look.frameOf = async (track) => {
        let frame = null;
        if (root.ImageCapture) frame = await grabbed(track).catch(() => null);
        if (!frame) frame = await played(track);
        try {
            if (!frame.width || !frame.height) throw new Error("the frame is empty");
            const scale = Math.min(1, MAX_SIDE / Math.max(frame.width, frame.height));
            const canvas = root.document.createElement("canvas");
            canvas.width = Math.max(1, Math.round(frame.width * scale));
            canvas.height = Math.max(1, Math.round(frame.height * scale));
            canvas.getContext("2d").drawImage(frame.source, 0, 0, canvas.width, canvas.height);
            const blob = (type, quality) => new Promise((resolve) => canvas.toBlob(resolve, type, quality));
            let picture = await blob("image/png");
            if (picture && picture.size > MAX_PNG) picture = await blob("image/jpeg", 0.9);
            if (!picture) throw new Error("the picture could not be made");
            return picture;
        } finally {
            frame.done();
        }
    };

    // Why this page gives no picture now: its user turned it off, or the share is not here any more
    function kept(call, frame) {
        const { state } = call, track = call.screenStream?.getVideoTracks()[0];
        if (state.lookOff || state.stage.assistLook !== "on") return "off";
        if (frame.callSessionId !== state.current || state.stage.kind !== "screen" || state.stage.callLegId !== state.legId || !track ||
            track.readyState !== "live" || !track.enabled) return "gone";
        return null;
    }

    // Its frame now as a JPEG in base64, small enough for a frame of the call's socket; none when it does not get there
    async function small(track, side) {
        const frame = (root.ImageCapture ? await grabbed(track).catch(() => null) : null) || await played(track);
        try {
            const canvas = root.document.createElement("canvas");
            for (const [scale, quality] of [[1, 0.75], [1, 0.5], [0.6, 0.5], [0.4, 0.4]]) {
                const to = Math.min(1, side * scale / Math.max(frame.width, frame.height, 1));
                canvas.width = Math.max(1, Math.round(frame.width * to));
                canvas.height = Math.max(1, Math.round(frame.height * to));
                canvas.getContext("2d").drawImage(frame.source, 0, 0, canvas.width, canvas.height);
                const url = canvas.toDataURL("image/jpeg", quality), data = url.slice(url.indexOf(",") + 1);
                if (url.startsWith("data:image/jpeg") && data.length * 3 / 4 <= WATCH_MOST) return data;
            }
            return null;
        } finally {
            frame.done();
        }
    }

    // The track Assist may see of this page now; none when its user refused, or it is off
    function watchable(what) {
        const call = moqui.call, { state } = call;
        if (!state.captions.assistWatch || !state.captions.myWatch || state.captions.watched !== what || (what === "camera" && state.cameraOff)) return null;
        const track = (what === "screen" ? call.screenStream : state.localStream)?.getVideoTracks()[0];
        return track && track.readyState === "live" && track.enabled ? track : null;
    }

    let round = 0;
    /** Pictures of `what` (screen or camera), one each look.every, until look.rest. */
    look.watch = async (what) => {
        const mine = ++round, call = moqui.call, id = call.state.current, legId = call.state.legId;
        while (mine === round && call.state.current === id && call.state.legId === legId) {
            const track = watchable(what);
            if (track) {
                const jpeg = await small(track, WATCH_SIDE[what]).catch(() => null);
                // refused, turned off or asked no more while it was made: it never leaves the page
                if (jpeg && mine === round && watchable(what) === track) call.send({ rtc: "assistPicture", callSessionId: id, callLegId: legId, what, jpeg });
            }
            await new Promise((resolve) => setTimeout(resolve, look.every));
        }
    };
    look.rest = () => { round++; };

    /** Answer a request of the server's (the rtc frame assistLook, action ask). */
    look.answer = async (frame) => {
        const call = moqui.call, form = new FormData();
        form.append("runId", frame.runId);
        form.append("requestId", frame.requestId);
        let problem = kept(call, frame), picture = null;
        if (!problem) {
            try {
                picture = await look.frameOf(call.screenStream.getVideoTracks()[0]);
                // turned off, or stopped, while it was made: it never leaves the page
                problem = kept(call, frame);
            } catch (err) {
                console.warn("call: no picture of the share", err);
                problem = kept(call, frame) || (root.document.visibilityState === "hidden" ? "hidden" : "failed");
            }
        }
        if (problem) form.append("problem", problem);
        else form.append("frameFile", picture, picture.type === "image/jpeg" ? "share.jpg" : "share.png");
        if (moqui.sessionToken) form.append("moquiSessionToken", moqui.sessionToken);
        const json = await call.request("answerAssistLook", form, "POST", true);
        return { problem, taken: !!json.taken };
    };
})(window);
