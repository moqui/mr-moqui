#!/usr/bin/env python3
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""Check a native screen leg in a browser call over its DevTools page websocket."""

import argparse
import json
import time

import websocket


class Page:
    def __init__(self, url):
        self.socket = websocket.create_connection(url, timeout=40, suppress_origin=True)
        self.message_id = 0

    def close(self):
        self.socket.close()

    def command(self, method, **params):
        self.message_id += 1
        self.socket.send(json.dumps({"id": self.message_id, "method": method, "params": params}))
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            response = json.loads(self.socket.recv())
            if response.get("id") == self.message_id:
                if "error" in response:
                    raise RuntimeError(f"{method}: {response['error']}")
                return response["result"]
        raise RuntimeError(f"{method}: no response")

    def evaluate(self, expression):
        result = self.command("Runtime.evaluate", expression=expression, awaitPromise=True,
                              returnByValue=True, userGesture=True)
        if "exceptionDetails" in result:
            exception = result["exceptionDetails"]
            raise RuntimeError(exception.get("exception", {}).get("description", exception["text"]))
        return result["result"].get("value")


# Check the receiver for the native share's exact leg. Camera statistics cannot pass this check.
# Take the baseline inside each probe so rotation must show fresh progress on the same leg.
FRAMES = r"""async ({leg, encrypted, orientation}) => {
    const call = moqui.call;
    const end = performance.now() + 20000;
    let baseline, keyBaseline, last, activeTrack;
    let rendered = 0, callback;
    const video = document.createElement('video');
    video.muted = true;
    video.playsInline = true;
    video.style.cssText = 'position:fixed;left:0;top:0;width:1px;height:1px;opacity:0.01';
    document.body.appendChild(video);
    const onFrame = () => { rendered++; callback = video.requestVideoFrameCallback(onFrame); };
    try {
        callback = video.requestVideoFrameCallback(onFrame);
        while (performance.now() < end) {
            const stream = call.state.remotes[leg]?.screen;
            const track = stream?.getVideoTracks().find(t => t.readyState === 'live');
            const receiver = call.pc?.getReceivers().find(r => r.track === track);
            if (receiver && call.state.stage.callLegId === leg) {
                if (activeTrack !== track) {
                    activeTrack = track;
                    baseline = keyBaseline = undefined;
                    rendered = 0;
                    video.srcObject = new MediaStream([track]);
                    await video.play();
                }
                const stats = await receiver.getStats();
                let decoded = 0;
                stats.forEach(s => {
                    if (s.type === 'inbound-rtp' && s.kind === 'video') decoded += s.framesDecoded || 0;
                });
                const keys = moqui.callKeys?.state;
                const received = keys?.frames?.[leg]?.received;
                baseline ??= decoded;
                keyBaseline ??= received ?? 0;
                const {videoWidth: width, videoHeight: height} = video;
                last = {leg, decoded, baseline, rendered, width, height,
                        received: received ?? null, keyBaseline, keyError: keys?.error || null};
                const shape = !orientation || (orientation === 'portrait' ? height > width : width > height);
                if (decoded > baseline && rendered > 0 && width > 0 && height > 0 && shape &&
                    (!encrypted || (keys.active && received > keyBaseline && !keys.error))) return last;
            }
            await new Promise(resolve => requestAnimationFrame(resolve));
        }
        throw Error('No matching screen frame progress: ' + JSON.stringify(last || {leg, orientation}));
    } finally {
        if (callback !== undefined) video.cancelVideoFrameCallback(callback);
        video.srcObject = null;
        video.remove();
    }
}"""


def check_frames(page, leg, encrypted=False, orientation=None):
    params = json.dumps({"leg": leg, "encrypted": encrypted, "orientation": orientation})
    return page.evaluate(f"({FRAMES})({params})")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("websocket_url")
    parser.add_argument("leg")
    parser.add_argument("--encrypted", action="store_true")
    parser.add_argument("--orientation", choices=("portrait", "landscape"))
    args = parser.parse_args()
    page = Page(args.websocket_url)
    try:
        print(json.dumps(check_frames(page, args.leg, args.encrypted, args.orientation)))
    finally:
        page.close()


if __name__ == "__main__":
    main()
