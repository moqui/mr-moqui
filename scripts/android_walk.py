# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""What the Android walks share (scripts/android-md6.py, scripts/android-comms.py): adb on one emulator, each check's
evidence, the app's WebView and a host Chromium over their DevTools sockets, Android's own UI by uiautomator, the network
and the app's process, the lock screen, a ring's screen and a call's media flow.

A walk calls setup() once with its options, then uses `phone` (the app's WebView) and `browser` (a Chromium; a walk with
more makes more Page objects) and the functions here. Each check's evidence (screen.png, logcat.txt, note.txt) goes in
<evidence>/<NN-label>/, and `results` collects each check's result for the walk's summary.
"""
import json
import os
import re
import subprocess
import time
import urllib.request
import xml.etree.ElementTree as ElementTree

import websocket

APP = "org.moqui.mobile"
SHELL = "http://moqui-shell.localhost"
PIN = "1111"


class Failed(Exception):
    pass


class _Config:
    adb = "adb"
    serial = ""
    evidence = "."
    ui_dump = "/sdcard/android-walk-ui.xml"
    started = time.time()
    step_no = 0


config = _Config()
results = []


def setup(adb_path, serial, evidence, ui_dump=None, app=None):
    """The walk's adb, device and evidence directory, and the app's id when it is not APP's (the phone APK's
    org.moqui.phone). Refuses a device that is not an emulator: the walks clear the app's data, turn the network off and
    on, set a screen lock and force Doze."""
    global APP
    if not serial.startswith("emulator-") and os.environ.get("MOQUI_WALK_ANY_DEVICE") != "1" \
            and os.environ.get("MOQUI_MD6_ANY_DEVICE") != "1":
        raise SystemExit(f"{serial} is not an emulator: the walk turns the network off and on, sets and clears a screen "
                         "lock and forces Doze; MOQUI_WALK_ANY_DEVICE=1 (or the older MOQUI_MD6_ANY_DEVICE=1) runs it "
                         "there all the same")
    config.adb, config.serial, config.evidence = adb_path, serial, evidence
    if ui_dump:
        config.ui_dump = ui_dump
    if app:
        APP = app
    config.started = time.time()
    os.makedirs(evidence, exist_ok=True)
    config.step_no = len(os.listdir(evidence))


def say(text):
    print(f"[{time.time() - config.started:7.1f}s] {text}", flush=True)


def fail(text):
    raise Failed(text)


def adb(*command, check=True, timeout=90):
    done = subprocess.run([config.adb, "-s", config.serial, *command], capture_output=True, text=True, errors="replace", timeout=timeout)
    if check and done.returncode != 0:
        fail(f"adb {' '.join(command)}: {done.stderr.strip() or done.stdout.strip()}")
    return done.stdout


def screencap(path):
    with open(path, "wb") as out:
        out.write(subprocess.run([config.adb, "-s", config.serial, "exec-out", "screencap", "-p"], capture_output=True,
                                 timeout=60).stdout)


def keep(label, note, extra=None):
    """The step's evidence: the screen, the logcat since the last step, what the step saw, and `extra` files
    ({name: text or bytes})."""
    config.step_no += 1
    folder = os.path.join(config.evidence, f"{config.step_no:02d}-{label}")
    os.makedirs(folder, exist_ok=True)
    screencap(os.path.join(folder, "screen.png"))
    with open(os.path.join(folder, "logcat.txt"), "w") as out:
        out.write(adb("logcat", "-d", "-v", "threadtime", check=False))
    adb("logcat", "-c", check=False)
    with open(os.path.join(folder, "note.txt"), "w") as out:
        out.write(f"time: {time.strftime('%Y-%m-%dT%H:%M:%S%z')}\n{note}\n")
    for name, content in (extra or {}).items():
        with open(os.path.join(folder, name), "wb" if isinstance(content, bytes) else "w") as out:
            out.write(content)
    return folder


def passed(label, note, extra=None):
    results.append((label, "pass", note))
    say(f"PASS {label}: {note}")
    keep(label, "PASS: " + note, extra)


def differs(label, note, extra=None):
    """A check whose result differs from what the check says: kept and reported; the walk goes on and ends failed."""
    results.append((label, "differs", note))
    say(f"DIFFERS {label}: {note}")
    keep(label, "DIFFERS: " + note, extra)


def run_step(name, fn, keep_going=True):
    adb("logcat", "-c", check=False)
    say(f"== {name}")
    try:
        fn()
    except Failed as err:
        results.append((name, "FAILED", str(err)))
        say(f"FAILED {name}: {err}")
        try:
            keep(f"{name}-failed", f"FAILED: {err}")
        except Exception:  # noqa: BLE001 - the evidence is best effort here
            pass
        if not keep_going:
            raise


def summary():
    for label, result, note in results:
        print(f"  {result.upper():7} {label}: {note[:300]}")
    return [label for label, result, _ in results if result != "pass"]


# ---- DevTools: the app's page and the browsers' ----


class Page:
    """A page over a DevTools socket: the app's WebView (adb forward to its socket) or a host Chromium."""

    def __init__(self, port, phone):
        self.port, self.phone, self.ws, self.next_id = port, phone, None, 0
        self.events = []

    def connect(self):
        deadline = time.time() + 30
        if self.phone:
            pid = ""
            while time.time() < deadline and not pid:
                pid = adb("shell", "pidof", APP, check=False).strip().split(" ")[0]
                if not pid:
                    time.sleep(0.5)
            if not pid:
                fail("the app is not running")
            adb("forward", f"tcp:{self.port}", f"localabstract:webview_devtools_remote_{pid}")
        page = None
        while time.time() < deadline and page is None:
            try:
                pages = json.load(urllib.request.urlopen(f"http://127.0.0.1:{self.port}/json", timeout=5))
                page = next((p for p in pages if p.get("type") == "page"), None)
            except OSError:
                page = None
            if page is None:
                time.sleep(0.5)
        if page is None:
            fail(f"no page on DevTools port {self.port}")
        if self.ws is not None:
            try:
                self.ws.close()
            except Exception:  # noqa: BLE001 - gone already
                pass
        self.ws = websocket.create_connection(page["webSocketDebuggerUrl"], timeout=60, suppress_origin=True)

    def cdp(self, method, **params):
        if self.ws is None:
            self.connect()
        self.next_id += 1
        self.ws.send(json.dumps({"id": self.next_id, "method": method, "params": params}))
        while True:
            message = json.loads(self.ws.recv())
            if message.get("id") == self.next_id:
                return message
            if "method" in message:
                self.events.append(message)
                del self.events[:-500]

    def evaluate(self, expression, retry=True):
        try:
            answer = self.cdp("Runtime.evaluate", expression=expression, returnByValue=True, awaitPromise=True)
        except (websocket.WebSocketException, OSError, ConnectionError):
            if not retry:
                raise
            time.sleep(1)
            self.connect()
            return self.evaluate(expression, False)
        result = answer.get("result", {})
        if "exceptionDetails" in result:
            details = result["exceptionDetails"]
            return {"__error": (details.get("exception") or {}).get("description") or details.get("text")}
        return result.get("result", {}).get("value")

    def insert(self, selector, text):
        """Text typed into the element (focused first), as the keyboard does."""
        focused = self.evaluate(f"(() => {{ const el = document.querySelector({json.dumps(selector)}); if (!el) return false; el.focus(); return true; }})()")
        if not focused:
            fail(f"no {selector} to type into")
        self.cdp("Input.insertText", text=text)

    def wait(self, what, check, timeout):
        """check (an expression, or a function) until truthy; its value. Fails naming what did not happen."""
        deadline = time.time() + timeout
        value = None
        while time.time() < deadline:
            try:
                value = check() if callable(check) else self.evaluate(check)
            except (websocket.WebSocketException, OSError, ConnectionError) as err:
                value = {"__error": str(err)}
                try:
                    self.connect()
                except Failed:
                    pass
            if value and not (isinstance(value, dict) and "__error" in value):
                return value
            time.sleep(0.5)
        fail(f"{what} (in {timeout} s; last: {json.dumps(value)[:400]})")

    def screenshot(self, path):
        import base64
        shot = self.cdp("Page.captureScreenshot", format="png")
        data = shot.get("result", {}).get("data")
        if data:
            with open(path, "wb") as out:
                out.write(base64.b64decode(data))


phone = Page(None, True)
browser = Page(None, False)


def vm(name):
    """The expression of the first Vue component named `name` in the page (its proxy), or null."""
    return f"""(() => {{ const find = (vnode) => {{ if (!vnode) return null; const c = vnode.component;
        if (c && c.type && c.type.name === {json.dumps(name)}) return c.proxy;
        if (c) return find(c.subTree);
        if (vnode.suspense) return find(vnode.suspense.activeBranch);
        return Array.isArray(vnode.children) ? vnode.children.map(find).find(Boolean) || null : null; }};
        return window.moqui && moqui.webrootVue ? find(moqui.webrootVue.$.subTree) : null; }})()"""


# ---- Android's own UI ----


def screen_nodes():
    # the last dump removed first: a dump that fails ("could not get idle state") must not leave the screen before it
    adb("shell", "rm", "-f", config.ui_dump, check=False)
    adb("shell", "uiautomator", "dump", config.ui_dump, check=False)
    raw = adb("exec-out", "cat", config.ui_dump, check=False)
    try:
        root = ElementTree.fromstring(raw[raw.index("<"):] if "<" in raw else "<hierarchy/>")
    except ElementTree.ParseError:
        return []
    nodes = []
    for node in root.iter("node"):
        bounds = re.findall(r"\d+", node.get("bounds", ""))
        if len(bounds) != 4:
            continue
        x1, y1, x2, y2 = (int(b) for b in bounds)
        nodes.append({"text": node.get("text", ""), "desc": node.get("content-desc", ""), "id": node.get("resource-id", ""),
                      "package": node.get("package", ""), "enabled": node.get("enabled") == "true",
                      "class": node.get("class", ""), "x": (x1 + x2) // 2, "y": (y1 + y2) // 2,
                      "bounds": (x1, y1, x2, y2)})
    return nodes


def node_with(nodes, pattern, **match):
    regex = re.compile(pattern, re.I)
    for node in nodes:
        if (regex.search(node["text"]) or regex.search(node["desc"])) and all(node.get(k) == v for k, v in match.items()):
            return node
    return None


def tap(node):
    adb("shell", "input", "tap", str(node["x"]), str(node["y"]))


def wait_node(what, pattern, timeout, **match):
    deadline = time.time() + timeout
    while time.time() < deadline:
        node = node_with(screen_nodes(), pattern, **match)
        if node:
            return node
        time.sleep(0.5)
    fail(f"{what}: no {pattern!r} on the screen in {timeout} s")


def foreground_app():
    focus = adb("shell", "dumpsys", "window", check=False)
    found = re.search(r"mCurrentFocus=Window\{[^ ]+ [^ ]+ ([^/ }]+)", focus)
    return found.group(1) if found else ""


def focus_window():
    found = re.search(r"mCurrentFocus=Window\{[^ ]+ [^ ]+ ([^ }]+)", adb("shell", "dumpsys", "window", check=False))
    return found.group(1) if found else ""


# ---- the network, the app's process ----


def default_network():
    active = adb("shell", "dumpsys", "connectivity", check=False)
    line = next((line for line in active.splitlines() if "Active default network" in line), "")
    return line.split(":", 1)[-1].strip() or "?"


def radio(on, relay_mode_file=None):
    """The phone offline (airplane mode, Wi-Fi and data off, and a relay's connections cut when it has one: `adb
    reverse` would otherwise still carry the app's connection) or online again; waits for Android to say so."""
    def relay(mode):
        if relay_mode_file:
            with open(relay_mode_file, "w") as out:
                out.write(mode)
    if on:
        adb("shell", "cmd", "connectivity", "airplane-mode", "disable", check=False)
        adb("shell", "svc", "wifi", "enable", check=False)
        adb("shell", "svc", "data", "enable", check=False)
        relay("pass")
    else:
        relay("cut")
        adb("shell", "cmd", "connectivity", "airplane-mode", "enable", check=False)
        adb("shell", "svc", "wifi", "disable", check=False)
        adb("shell", "svc", "data", "disable", check=False)
    deadline = time.time() + 30
    while time.time() < deadline and (default_network() == "none") == on:
        time.sleep(0.5)
    time.sleep(1)
    return default_network()


def app_pid():
    return adb("shell", "pidof", APP, check=False).strip()


def swipe_away():
    """The app swiped away from the recent apps, as a person ends it; its process waited for (Android ends it with the
    task when no foreground service keeps it)."""
    adb("shell", "input", "keyevent", "KEYCODE_APP_SWITCH")
    time.sleep(1.5)
    adb("shell", "input", "swipe", "540", "1300", "540", "150", "200")
    time.sleep(1)
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    deadline = time.time() + 15
    while time.time() < deadline and app_pid():
        time.sleep(0.5)
    return not app_pid()


def kill_app():
    """The app's process ended at once (`run-as kill -9`), as Android ends it."""
    pid = app_pid()
    if pid:
        adb("shell", "run-as", APP, "kill", "-9", pid, check=False)
    deadline = time.time() + 10
    while time.time() < deadline and app_pid() == pid and pid:
        time.sleep(0.3)
    return pid


def start_app():
    out = adb("shell", "am", "start", "-W", "-n", f"{APP}/org.moqui.mobile.MainActivity")
    time.sleep(2)
    phone.connect()
    return out


def restart(what):
    """Swiped away and opened again: the shell's document ready."""
    gone = swipe_away()
    if not gone:
        say(f"{what}: the process was still there after the swipe; ended with kill -9")
        kill_app()
        time.sleep(1)
    start_app()
    phone.wait("the shell after the restart", "!!(window.moquiDesktop && moqui.webrootVue && document.querySelector('.q-layout'))", 60)
    return gone


# ---- the shell ----


def to_shell():
    """Back to the shell when a server page shows (its button back to the app)."""
    if phone.evaluate("location.origin") != SHELL:
        phone.evaluate("moquiDesktop.backToShell().then(() => true, () => false)")
        time.sleep(2)
        phone.connect()
        phone.wait("the shell again", f"location.origin === '{SHELL}' && !!(window.moqui && moqui.webrootVue)", 30)


def shell_go(path):
    to_shell()
    phone.evaluate(f"moqui.webrootVue.setUrl({json.dumps(path)})")
    time.sleep(1.5)


def shell_state():
    return phone.evaluate("moquiDesktop.state().then((s) => ({ current: s.current, accounts: (s.accounts || []).map((a) => ({ id: a.id, server: a.server, signedIn: a.signedIn !== false })) }))")


def switch_to(account_id):
    """The shell's account switch (a server page shows the shell first: its button back to the app, as the account
    menu is the shell's; one webview on Android)."""
    to_shell()
    phone.evaluate(f"moquiDesktop.switchAccount({json.dumps(account_id)}).then(() => true, (e) => 'error: ' + String(e && (e.message || e)))")
    time.sleep(3)
    phone.connect()
    phone.wait("the shell of the account switched to", f"location.origin === '{SHELL}' && !!(window.moqui && moqui.webrootVue) && moquiDesktop.state().then((s) => s.current === {json.dumps(account_id)})", 60)


def push_json():
    raw = adb("shell", "run-as", APP, "cat", "client/push.json", check=False)
    try:
        return json.loads(raw)
    except ValueError:
        return {"__raw": raw[:300]}


# ---- the lock screen, a ring, a call ----


def locked():
    return "isKeyguardShowing=true" in adb("shell", "dumpsys", "window", check=False)


def lock_phone():
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    time.sleep(1)
    adb("shell", "input", "keyevent", "KEYCODE_SLEEP")
    time.sleep(3)


def unlock_phone(pin=PIN):
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    time.sleep(1)
    adb("shell", "wm", "dismiss-keyguard", check=False)
    time.sleep(1.5)
    if pin:
        adb("shell", "input", "text", pin)
        adb("shell", "input", "keyevent", "KEYCODE_ENTER")
    time.sleep(2)


def ring_screen(timeout):
    """The ring's Answer and Decline on the screen (IncomingCallActivity, or the call notification): seconds waited."""
    start = time.time()
    while time.time() - start < timeout:
        nodes = screen_nodes()
        if node_with(nodes, r"^Answer$", package=APP) and node_with(nodes, r"^Decline$", package=APP):
            return time.time() - start, nodes
        time.sleep(0.3)
    return None, []


def ring_gone(timeout):
    start = time.time()
    while time.time() - start < timeout:
        if not node_with(screen_nodes(), r"^Answer$", package=APP):
            return time.time() - start
        time.sleep(0.5)
    return None


def call_stats(page):
    return page.evaluate("""(async () => { const pcs = [moqui.call.pc].filter(Boolean); const out = { phase: moqui.call.state.phase, in: {}, out: {},
        e2ee: !!(moqui.callKeys && moqui.callKeys.state && moqui.callKeys.state.active),
        mode: (moqui.call.state.calls[moqui.call.state.current] || {}).encryptionMode || null,
        noDecrypt: /frames do not decrypt/i.test(document.body.innerText) };
        for (const pc of pcs) { (await pc.getStats()).forEach((s) => {
            if (s.type === 'inbound-rtp') out.in[s.kind] = (out.in[s.kind] || 0) + (s.bytesReceived || 0);
            if (s.type === 'outbound-rtp') out.out[s.kind] = (out.out[s.kind] || 0) + (s.bytesSent || 0); }); }
        return out; })()""")


def flow(pages, seconds=3):
    """Each page's bytes in and out over `seconds` ({name: Page}). Fails naming the page whose call stats did not read
    (no call there, or its page gone)."""
    a = {name: call_stats(page) for name, page in pages.items()}
    time.sleep(seconds)
    b = {name: call_stats(page) for name, page in pages.items()}
    out = {}
    for side in a:
        for got in (a[side], b[side]):
            if not isinstance(got, dict) or "__error" in got:
                fail(f"the call's stats on the {side}'s page did not read: {json.dumps(got)[:300]}")
        out[side] = {"phase": b[side]["phase"], "e2ee": b[side]["e2ee"], "mode": b[side]["mode"], "noDecrypt": b[side]["noDecrypt"],
                     "in": {k: v - a[side]["in"].get(k, 0) for k, v in b[side]["in"].items()},
                     "out": {k: v - a[side]["out"].get(k, 0) for k, v in b[side]["out"].items()}}
    return out


def telecom_calls():
    """Telecom's calls of the app (`dumpsys telecom`): each call's state lines."""
    dump = adb("shell", "dumpsys", "telecom", check=False)
    return [line.strip() for line in dump.splitlines() if re.search(r"^\s*Call id=|state=", line) and "TC@" in line][:20]
