#!/usr/bin/env python3
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""Acceptance walk of the Android native screen share. See android-screen-share.md for fixture and device setup."""

import argparse
import base64
from datetime import datetime
import json
from pathlib import Path
import re
import subprocess
import time
import urllib.request

from android_screen_receiver import Page, check_frames

APP = "org.moqui.mobile"
CALLER = "Calls Client C"
CALLEE = "Calls Client B"
# The CallClientFixtures users: Android signs in as the callee, Chromium as the caller
CALLEE_USERNAME = "calls.client.b"
CALLER_USERNAME = "calls.client.c"


def adb(serial, *args):
    return subprocess.check_output(["adb", "-s", serial, *args], text=True, timeout=15)


def page_at(port, origin):
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/list", timeout=5) as response:
        pages = [p for p in json.load(response)
                 if p["type"] == "page" and p["url"].startswith(origin + "/")]
    if len(pages) != 1:
        raise RuntimeError(f"Expected one DevTools page for {origin}, found {len(pages)}")
    return Page(pages[0]["webSocketDebuggerUrl"])


def wait_for(page, condition, description):
    return page.evaluate(f"""(async () => {{
        const end = performance.now() + 20000;
        while (performance.now() < end) {{
            const value = ({condition});
            if (value) return value;
            await new Promise(resolve => requestAnimationFrame(resolve));
        }}
        throw Error({json.dumps("Timed out: " + description)} +
            (window.moqui?.call?.state.error ? ': ' + moqui.call.state.error : ''));
    }})()""")


def say(message):
    print(f"{datetime.now().astimezone().isoformat(timespec='seconds')} {message}", flush=True)


def screenshot(page, path):
    shot = page.command("Page.captureScreenshot", format="png", fromSurface=True)
    path.write_bytes(base64.b64decode(shot["data"]))


def device_screenshot(serial, path):
    shot = subprocess.check_output(["adb", "-s", serial, "exec-out", "screencap", "-p"], timeout=15)
    if not shot.startswith(b"\x89PNG\r\n\x1a\n"):
        raise RuntimeError("The device screenshot must be a PNG")
    path.write_bytes(shot)


def poll(port, origin, condition, description, timeout=60):
    """Evaluate condition on the one page at origin until it is truthy. Find the page again each time, because a sign-in
    or a navigation loads it again."""
    end = time.monotonic() + timeout
    last = None
    while time.monotonic() < end:
        page = None
        try:
            page = page_at(port, origin)
            last = page.evaluate(condition)
            if last:
                return last
        except Exception as error:  # the page is not there yet, or it loads again
            last = str(error)
        finally:
            if page is not None:
                page.close()
        time.sleep(0.5)
    raise RuntimeError(f"Timed out: {description} (last: {last})")


def sign_in(args):
    """Sign the app in as the callee with the shell's moquiDesktop.signIn, and Chromium in as the caller with the Login
    screen's login transition. Then wait until both call stores know their user."""
    say(f"Sign Android in as {CALLEE_USERNAME} at {args.app_server}")
    poll(args.app_devtools, args.app_origin,
         "!!(window.moquiDesktop?.signIn && document.querySelector('.m-shell-sign-in, .q-layout'))",
         "the shell's sign-in bridge")
    account = {"server": args.app_server, "username": CALLEE_USERNAME, "password": args.password,
               "deviceMode": "personal"}
    phone = page_at(args.app_devtools, args.app_origin)
    try:
        signed = phone.evaluate(f"""moquiDesktop.signIn({json.dumps(account)}).then(
            () => 'ok', error => 'error: ' + (error?.message || error))""")
    except Exception as error:  # the shell can load again before the promise settles; the poll below checks it
        signed = f"unknown: {error}"
    finally:
        phone.close()
    if signed.startswith("error"):
        raise RuntimeError(f"Android sign-in as {CALLEE_USERNAME}: {signed}")

    say(f"Sign Chromium in as {CALLER_USERNAME}")
    poll(args.browser_devtools, args.browser_origin, "document.readyState === 'complete'", "the Chromium page loaded")
    form = {"username": CALLER_USERNAME, "password": args.password}
    browser = page_at(args.browser_devtools, args.browser_origin)
    try:
        browser.evaluate(f"""fetch('/Login/login', {{method: 'POST', body: new URLSearchParams({json.dumps(form)})}})
            .then(response => response.status)""")
        browser.command("Page.navigate", url=args.browser_origin + "/qapps/BasicComms/Calls")
    finally:
        browser.close()

    for label, port, origin in (("Android", args.app_devtools, args.app_origin),
                                ("Chromium", args.browser_devtools, args.browser_origin)):
        poll(port, origin, "!!window.moqui?.call?.me", f"{label} signed in, with its call store")


class Walk:
    def __init__(self, args, phone, browser):
        self.args = args
        self.phone = phone
        self.browser = browser

    def record(self, name, result=None):
        say(f"{name} {json.dumps(result) if result is not None else ''}".rstrip())
        screenshot(self.browser, self.args.out / f"{name}.png")
        device_screenshot(self.args.serial, self.args.out / f"{name}-android.png")

    def rotate(self, orientation):
        rotation = {"portrait": "0", "landscape": "1"}[orientation]
        say(f"Rotate Android to {orientation}")
        adb(self.args.serial, "shell", "cmd", "window", "user-rotation", "lock", rotation)

    def projection(self, active):
        projection = adb(self.args.serial, "shell", "dumpsys", "media_projection")
        if (APP in projection) != active:
            raise RuntimeError(f"Expected Android media projection active={active}")

    def user(self, page, label):
        return page.evaluate(f"""(async () => {{
            const label = {json.dumps(label)};
            const response = await moqui.request('/apps/BasicComms/Calls/searchUsers',
                {{params: {{term: label}}}});
            return response.json?.find(u => u.label?.includes(label))?.value;
        }})()""")

    def call(self, encrypted):
        say("Start encrypted call" if encrypted else "Start clear call")
        result = self.browser.evaluate(f"""moqui.call.startCall({{
            calleeUserIdList: {json.dumps(self.phone.evaluate("moqui.call.me"))}, video: false,
            requireE2ee: {json.dumps(encrypted)}}}).then(started => ({{
                id: started.callSessionId, mode: started.call?.encryptionMode,
                reason: started.reasonCode, errors: started.errors
            }}))""")
        if not result.get("id") or (result.get("mode") == "e2ee-sframe") != encrypted:
            raise RuntimeError(f"Unexpected call start result: {result}")
        call_id = json.dumps(result["id"])
        wait_for(self.phone, f"moqui.call.state.calls[{call_id}]?.myLegStatus === 'offered'",
                 "Android receives the call")
        answer = self.phone.evaluate(f"""moqui.call.answer({call_id}, false).then(
            result => ({{leg: result.callLegId, reason: result.reasonCode, errors: result.errors}}))""")
        if not answer.get("leg"):
            raise RuntimeError(f"Android could not answer: {answer}")
        for label, page in (("Android", self.phone), ("Chromium", self.browser)):
            keys = " && moqui.callKeys.state.active" if encrypted else ""
            try:
                wait_for(page, f"moqui.call.state.phase === 'connected' && moqui.call.state.current === {call_id}{keys}",
                         f"{label} call connected with the requested encryption mode")
            except (RuntimeError, OSError):
                say(f"{label} connection state: " + json.dumps(page.evaluate("""({
                    phase: moqui.call.state.phase,
                    connection: moqui.call.pc?.connectionState,
                    ice: moqui.call.pc?.iceConnectionState,
                    gathering: moqui.call.pc?.iceGatheringState
                })""")))
                raise
        return call_id

    def share(self, name, encrypted=False):
        say("Start Android native share")
        self.phone.evaluate("void moqui.call.shareNative()")
        sealed = json.dumps(encrypted)
        leg = wait_for(self.phone, f"moqui.call.native?.sealed === {sealed} && moqui.call.native.legId",
                       "native screen leg created")
        self.projection(True)
        self.record(name, check_frames(self.browser, leg, encrypted, "portrait"))
        return leg

    def stopped(self, leg, call_id, name):
        leg_id = json.dumps(leg)
        wait_for(self.phone, "!moqui.call.native", "Android released the native leg")
        wait_for(self.browser, f"""!moqui.call.state.remotes[{leg_id}]?.screen &&
            moqui.call.state.stage.callLegId !== {leg_id} &&
            moqui.call.state.current === {call_id}""", "browser removed the screen and reached the expected call state")
        state = self.phone.evaluate("moquiDesktop.screenStatus().then(s => s.capture?.state)")
        if state not in {"idle", "ended"}:
            raise RuntimeError(f"Android capture remains in state {state}")
        self.projection(False)
        self.record(name)

    def run(self):
        call_id = self.call(False)
        leg = self.share("01-clear-portrait")
        self.rotate("landscape")
        self.record("02-landscape", check_frames(self.browser, leg, orientation="landscape"))
        self.rotate("portrait")
        self.record("03-portrait-again", check_frames(self.browser, leg, orientation="portrait"))
        say("Stop the share in the call")
        self.phone.evaluate("moqui.call.stopShare()")
        self.stopped(leg, call_id, "04-stop")
        leg = self.share("05-share-before-leave")
        say("Leave the call while sharing")
        self.phone.evaluate("moqui.call.leave()")
        self.stopped(leg, "null", "06-leave")
        for label, page in (("Android", self.phone), ("Chromium", self.browser)):
            say(f"Prepare the {label} crypto device")
            ready = page.evaluate("""moqui.callKeys.prepare().then(
                device => ({ready: !!(device.cryptoDeviceId && device.scriptTransform)}),
                error => ({reason: error.reasonCode, message: error.message}))""")
            if not ready.get("ready"):
                raise RuntimeError(f"{label} crypto device not ready: {ready}")
        call_id = self.call(True)
        leg = self.share("07-encrypted-portrait", encrypted=True)
        self.phone.evaluate("moqui.call.stopShare()")
        self.stopped(leg, call_id, "08-encrypted-stop")
        self.phone.evaluate("moqui.call.leave()")
        self.stopped(leg, "null", "09-encrypted-leave")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--app-devtools", type=int, required=True)
    parser.add_argument("--browser-devtools", type=int, required=True)
    parser.add_argument("--app-origin", default="http://moqui-shell.localhost")
    parser.add_argument("--browser-origin", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--sign-in", action="store_true",
                        help="sign the app and Chromium in as the two fixture users first (needs --password)")
    parser.add_argument("--app-server", help="the server URL the app signs in to (default: --browser-origin)")
    parser.add_argument("--password", help="the fixture users' password, for --sign-in")
    args = parser.parse_args()
    if not re.fullmatch(r"emulator-\d+", args.serial):
        parser.error("This walk requires an Android emulator")
    if not re.fullmatch(r"http://(?:localhost|127\.0\.0\.1):\d+", args.browser_origin):
        parser.error("Use a loopback browser origin for the disposable fixture")
    if args.sign_in and not args.password:
        parser.error("--sign-in needs --password")
    args.app_server = args.app_server or args.browser_origin
    args.out.mkdir(parents=True)
    phone = browser = None
    consent = False
    rotation = None
    try:
        if args.sign_in:
            sign_in(args)
        phone = page_at(args.app_devtools, args.app_origin)
        browser = page_at(args.browser_devtools, args.browser_origin)
        for label, page in (("Android", phone), ("Chromium", browser)):
            wait_for(page, "!!window.moqui?.call?.me && !moqui.call.offline()", "call store is online")
            if page.evaluate("!!moqui.call.state.current"):
                raise RuntimeError("Start the walk with no active call")
            supported = page.evaluate("!!moqui.callKeys?.supported()")
            say(f"{label} supports encrypted calls: {supported}")
        if not phone.evaluate("!!(window.moquiDesktop?.screenStart && moquiDesktop.screenKey)"):
            raise RuntimeError("The Android WebView lacks the native screen bridge")
        walk = Walk(args, phone, browser)
        if (walk.user(browser, CALLEE) != phone.evaluate("moqui.call.me") or
                walk.user(phone, CALLER) != browser.evaluate("moqui.call.me")):
            raise RuntimeError("Sign Android and Chromium in as the two call fixture users")
        walk.projection(False)
        mode = adb(args.serial, "shell", "appops", "get", APP, "PROJECT_MEDIA")
        previous = re.search(r"PROJECT_MEDIA:\s*(\w+)", mode)
        previous_mode = previous[1] if previous else "default"
        if previous_mode not in {"allow", "ignore", "deny", "default", "foreground"}:
            raise RuntimeError("Unknown PROJECT_MEDIA mode")
        say("Allow PROJECT_MEDIA for the Android fixture")
        adb(args.serial, "shell", "appops", "set", APP, "PROJECT_MEDIA", "allow")
        consent = True
        previous_rotation = adb(args.serial, "shell", "cmd", "window", "user-rotation").split()
        if previous_rotation[:1] == ["free"]:
            rotation = ["free"]
        elif len(previous_rotation) == 2 and previous_rotation[0] == "lock" and previous_rotation[1] in {"0", "1", "2", "3"}:
            rotation = previous_rotation
        else:
            raise RuntimeError(f"Unknown user rotation: {previous_rotation}")
        walk.rotate("portrait")
        walk.run()
        device_screenshot(args.serial, args.out / "last.png")
    except (Exception, KeyboardInterrupt):
        if browser:
            try:
                screenshot(browser, args.out / "failure.png")
            except Exception as error:
                say(f"Browser failure screenshot unavailable: {error}")
        try:
            device_screenshot(args.serial, args.out / "failure-android.png")
        except Exception as error:
            say(f"Android failure screenshot unavailable: {error}")
        raise
    finally:
        try:
            if consent:
                for label, page in (("Android", phone), ("Chromium", browser)):
                    if page is not None:
                        try:
                            page.evaluate("moqui.call.leave()")
                        except Exception as error:
                            say(f"{label} call cleanup failed: {error}")
                adb(args.serial, "shell", "appops", "set", APP, "PROJECT_MEDIA", previous_mode)
        finally:
            try:
                if rotation is not None:
                    adb(args.serial, "shell", "cmd", "window", "user-rotation", *rotation)
            finally:
                for page in (phone, browser):
                    if page is not None:
                        page.close()
    say("PASS android-screen-share")


if __name__ == "__main__":
    main()
