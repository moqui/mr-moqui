/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// moqui.callLook: the sharer's page gives Assist one picture of the screen it shares in a call, when someone in the call asked
// Assist about it (docs/ai/Assist.md, A shared screen). WebrootCall.js loads it with the first request. The server asks this
// page alone, bound to the call, the share and the run that waits; the picture goes back by the call screen's transition
// answerAssistLook, once. Nothing runs between requests: the track gets one reader, for one frame.
(function (root) {
    "use strict";
    const moqui = root.moqui;
    /** The long side of the picture: the most a model takes (moqui-llm images STORED_SIDE). */
    const MAX_SIDE = 2576;
    /** A PNG past this is sent as a JPEG. */
    const MAX_PNG = 6000000;
    /** How long each way to a frame may take: the run waits ten seconds. */
    const WAIT = 3500;

    const look = moqui.callLook = { wait: WAIT };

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

    // Why this page gives no picture now: its user turned it off for what they share, or the share is not here any more
    function kept(call, frame) {
        const { state } = call, track = call.screenStream?.getVideoTracks()[0];
        if (state.lookOff || state.stage.assistLook !== "on") return "off";
        if (frame.callSessionId !== state.current || state.stage.kind !== "screen" || state.stage.callLegId !== state.legId || !track ||
            track.readyState !== "live" || !track.enabled) return "gone";
        return null;
    }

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
